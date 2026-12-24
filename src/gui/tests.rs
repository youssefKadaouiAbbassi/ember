//! Headless tests of the window's logic: a fake core, a recorded job queue, no GPU, no network.

use super::core::{Core, ModelInfo, Reading, RealCore, Snapshot};
use super::jobs::run_job;
use super::state::{AppState, Dialog, Job, Msg, Next, Run};
use crate::events::{Cancel, Event, Step};
use crate::gpu::Gpu;
use crate::memory::{MemoryReport, Part};
use crate::paths::State;
use crate::run::{Started, Stopped};
use crate::server::{Live, Settings, Spec, Vision};
use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct Jobs(Arc<Mutex<Vec<Job>>>);

impl Jobs {
    fn sink(&self) -> Arc<dyn Fn(Job) + Send + Sync> {
        let queue = self.0.clone();
        Arc::new(move |job| queue.lock().unwrap().push(job))
    }
    fn take(&self) -> Vec<Job> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
    fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }
    /// The models asked to start, in order; empties the queue.
    fn starts(&self) -> Vec<String> {
        self.take()
            .into_iter()
            .filter_map(|j| match j {
                Job::Start { model, .. } => Some(model),
                _ => None,
            })
            .collect()
    }
}

fn info(name: &str) -> ModelInfo {
    ModelInfo {
        name: name.into(),
        file: format!("/m/{name}.gguf"),
        size_bytes: 12_500_000_000,
        images: None,
        drafter: Some("dflash.gguf".into()),
        found_images: None,
        found_drafter: Some("dflash.gguf".into()),
        measured_tps: Some(40.0),
        missing: false,
    }
}

fn card(used_mib: u64) -> Gpu {
    Gpu { name: "RTX 4080 SUPER".into(), total_mib: 16380, used_mib, driver: "1".into() }
}

fn engine(model: &str) -> State {
    State {
        pid: 42,
        port: 9931,
        model: model.into(),
        alias: model.to_lowercase(),
        engine: "b13681".into(),
        ctx: 65536,
        label: "ctx 65536 kv f16 +draft".into(),
        vision: false,
        args: Vec::new(),
        started_unix: 0,
        log: "/logs/server.log".into(),
        own_mib: Some(14089),
        report: Some(MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) }),
    }
}

fn snapshot(running: Option<&str>) -> Snapshot {
    Snapshot {
        models: vec![info("A"), info("B")],
        engine: Some("b13681".into()),
        gpu: Some(card(if running.is_some() { 15146 } else { 1057 })),
        running: running.map(engine),
        safety_mib: 512,
    }
}

fn reading(running: Option<&str>, live: Option<Live>, shared_mib: Option<u64>) -> Reading {
    Reading { gpu: Some(card(15146)), running: running.map(engine), live, shared_mib }
}

fn started(model: &str) -> Box<Started> {
    Box::new(Started {
        state: engine(model),
        settings: Settings { ctx: 65536, kv: "f16".into(), spec: Spec::Draft, vision: Vision::Off },
        measured: None,
        gpu_after: Some(card(15146)),
        layers: Some((53, 53)),
        shared_mib: None,
        seconds: 15.0,
        on_cpu: false,
    })
}

fn stopped() -> Stopped {
    Stopped { killed: vec![42], before: Some(card(15146)), after: Some(card(1063)) }
}

/// A window that has loaded two models, A and B, with nothing running.
fn app() -> (AppState, Jobs, Instant) {
    let jobs = Jobs::default();
    let mut s = AppState::new(jobs.sink());
    let now = Instant::now();
    s.apply(Msg::Snapshot(snapshot(None)), now);
    jobs.take();
    (s, jobs, now)
}

fn running(s: &mut AppState, model: &str, now: Instant) {
    s.apply(Msg::Snapshot(snapshot(Some(model))), now);
}

fn cancel_of(s: &AppState) -> Cancel {
    match &s.run {
        Run::Starting { cancel, .. } => cancel.clone(),
        other => panic!("not starting: {other:?}"),
    }
}

// ---- starting and stopping

#[test]
fn start_on_an_idle_card_starts_once_even_when_pressed_twice() {
    let (mut s, jobs, _) = app();
    s.press_start("A", false);
    s.press_start("A", false);
    assert_eq!(jobs.starts(), ["A"]);
    assert!(matches!(s.run, Run::Starting { .. }));
}

#[test]
fn a_start_shows_its_steps_and_then_runs() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::Event(Event::Step(Step::FetchingEngine)), now);
    s.apply(Msg::Event(Event::Progress { done: 50, total: 200 }), now);
    assert!(matches!(s.run, Run::Starting { step: Step::FetchingEngine, progress: Some((50, 200)), .. }));
    s.apply(Msg::Event(Event::Step(Step::LoadingModel)), now);
    assert!(matches!(s.run, Run::Starting { step: Step::LoadingModel, progress: None, .. }));
    s.apply(Msg::Started(started("A")), now);
    assert!(matches!(&s.run, Run::Running { model, overflow: false, .. } if model == "A"));
    assert_eq!(s.gpu, Some(card(15146)));
}

#[test]
fn a_start_that_left_layers_on_the_cpu_says_so() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    let mut partly = started("A");
    partly.layers = Some((41, 53));
    s.apply(Msg::Started(partly), now);
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("41 of 53")), "{:?}", s.notice);
}

#[test]
fn start_on_another_model_asks_then_stops_then_starts() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    assert!(matches!(&s.dialog, Some(Dialog::Switch { from, to }) if from == "A" && to == "B") && jobs.is_empty());
    s.confirm_switch();
    assert!(s.dialog.is_none() && matches!(jobs.take()[..], [Job::Stop]));
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["B"]);
    assert!(matches!(&s.run, Run::Starting { model, .. } if model == "B"));
}

#[test]
fn a_switch_that_is_dismissed_leaves_the_model_running() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.dismiss_dialog();
    assert!(s.dialog.is_none() && jobs.is_empty() && matches!(&s.run, Run::Running { model, .. } if model == "A"));
}

#[test]
fn start_on_the_model_that_already_runs_does_nothing() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("A", false);
    assert!(s.dialog.is_none() && jobs.is_empty());
}

#[test]
fn stop_while_loading_cancels_and_is_not_a_failure() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let cancel = cancel_of(&s);
    s.press_stop();
    assert!(cancel.is_cancelled());
    assert!(matches!(jobs.take()[..], [Job::Start { .. }, Job::Stop]));
    s.apply(Msg::StartFailed { error: "loading was cancelled".into(), log: String::new() }, now);
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.is_some());
}

#[test]
fn a_start_that_finishes_after_stop_was_pressed_does_not_come_back() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.press_stop();
    s.apply(Msg::Started(started("A")), now);
    assert!(matches!(s.run, Run::Stopping { .. }));
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle));
}

#[test]
fn a_failed_start_keeps_the_error_and_the_log_and_offers_no_drafter_retry_only_when_it_was_on() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::StartFailed { error: "the engine stopped while loading\nmore".into(), log: "CUDA error".into() }, now);
    let Run::Failed { model, error, log, had_draft } = &s.run else { panic!("{:?}", s.run) };
    assert_eq!(
        (model.as_str(), error.as_str(), log.as_str(), *had_draft),
        ("A", "the engine stopped while loading", "CUDA error", true)
    );

    s.press_start("A", true);
    s.apply(Msg::StartFailed { error: "again".into(), log: String::new() }, now);
    assert!(matches!(s.run, Run::Failed { had_draft: false, .. }));
}

#[test]
fn an_engine_found_running_at_startup_is_shown_running_and_can_be_stopped() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Snapshot(snapshot(Some("A"))), now);
    assert!(matches!(s.run, Run::Running { .. }));
    s.press_stop();
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.run, Run::Stopping { .. }));
}

#[test]
fn an_engine_that_disappears_becomes_failed_with_the_log() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(reading(None, None, None)), now);
    assert!(matches!(&s.run, Run::Failed { model, had_draft: true, .. } if model == "A"));
    assert!(matches!(jobs.take()[..], [Job::Log]));
    s.apply(Msg::Log("out of memory".into()), now);
    assert!(matches!(&s.run, Run::Failed { log, .. } if log == "out of memory"));
}

#[test]
fn a_missing_file_cannot_be_started() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.models[0].missing = true;
    s.apply(Msg::Snapshot(snap), now);
    s.press_start("A", false);
    assert!(jobs.is_empty() && matches!(s.run, Run::Idle));
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("missing")));
}

#[test]
fn stopping_reports_the_memory_given_back() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Nothing));
    assert_eq!(s.notice.as_deref(), Some("Stopped. 13.8 GB of GPU memory is free again."));
    assert_eq!(s.gpu, Some(card(1063)));
}

#[test]
fn stopping_without_a_memory_reading_still_says_stopped() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    s.apply(Msg::Stopped(Stopped { killed: vec![42], before: None, after: None }), now);
    assert_eq!(s.notice.as_deref(), Some("Stopped."));
}

// ---- live figures

#[test]
fn readings_give_context_use_and_speed() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    let live = |decoded| Some(Live { ctx: 65536, used: 3000 + decoded, decoded, busy: true });
    s.apply(Msg::Reading(reading(Some("A"), live(0), None)), now);
    s.apply(Msg::Reading(reading(Some("A"), live(80), None)), now + Duration::from_secs(2));
    let Run::Running { live: Some(l), tps, .. } = &s.run else { panic!("{:?}", s.run) };
    assert_eq!((l.used, *tps), (3080, Some(40.0)));
}

#[test]
fn overflow_is_flagged_from_a_reading() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(reading(Some("A"), None, Some(900))), now);
    assert!(matches!(s.run, Run::Running { overflow: true, .. }));
    s.apply(Msg::Reading(reading(Some("A"), None, Some(100))), now);
    assert!(matches!(s.run, Run::Running { overflow: false, .. }));
}

#[test]
fn an_engine_started_elsewhere_shows_up_on_the_next_reading() {
    let (mut s, _, now) = app();
    s.apply(Msg::Reading(reading(Some("B"), None, None)), now);
    assert!(matches!(&s.run, Run::Running { model, .. } if model == "B"));
}

#[test]
fn readings_are_not_asked_for_faster_than_they_come_back() {
    let (mut s, jobs, now) = app();
    s.tick();
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
    s.apply(Msg::Reading(reading(None, None, None)), now);
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
}

#[test]
fn a_stop_that_fails_does_not_leave_the_row_stuck() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    s.apply(Msg::Failed("cannot stop the engine".into()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.as_deref() == Some("cannot stop the engine"));
    // the snapshot the job sends next shows what is really there
    s.apply(Msg::Snapshot(snapshot(Some("A"))), now);
    assert!(matches!(s.run, Run::Running { .. }));
}

// ---- the memory strip

#[test]
fn the_strip_splits_the_running_engine_and_is_plain_when_idle() {
    let (mut s, _, now) = app();
    let parts = |s: &AppState| s.strip().map(|v| v.iter().map(|x| x.part).collect::<Vec<_>>());
    assert_eq!(parts(&s), Some(vec![Part::Other, Part::Free]));
    running(&mut s, "A", now);
    assert_eq!(
        parts(&s),
        Some(vec![Part::Other, Part::Model, Part::Context, Part::Drafter, Part::Working, Part::Free])
    );
}

#[test]
fn no_gpu_reading_means_no_strip_and_start_still_works() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.gpu = None;
    s.apply(Msg::Snapshot(snap), now);
    assert!(s.strip().is_none());
    s.press_start("A", false);
    assert_eq!(jobs.starts(), ["A"]);
}

// ---- closing

#[test]
fn closing_with_nothing_running_closes_at_once() {
    let (mut s, _, _) = app();
    assert!(s.close_requested());
}

#[test]
fn closing_while_running_asks_and_the_two_answers_differ() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    assert!(!s.close_requested());
    assert!(matches!(s.dialog, Some(Dialog::CloseWhileRunning)));
    assert!(matches!(s.close_choice(true), Next::HideToTray) && s.in_tray && jobs.is_empty());

    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    assert!(!s.close_requested());
    assert!(matches!(s.close_choice(false), Next::Nothing));
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Quit));
}

#[test]
fn closing_while_loading_asks_too_and_quitting_cancels_the_load() {
    let (mut s, _, _) = app();
    s.press_start("A", false);
    let cancel = cancel_of(&s);
    assert!(!s.close_requested());
    s.close_choice(false);
    assert!(cancel.is_cancelled() && matches!(s.run, Run::Stopping { .. }));
}

#[test]
fn tray_stop_stops_then_quits() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.close_requested();
    s.close_choice(true);
    assert!(matches!(s.tray_stop(), Next::Nothing));
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Quit));
}

#[test]
fn tray_stop_with_nothing_left_running_quits_at_once() {
    let (mut s, _, _) = app();
    assert!(matches!(s.tray_stop(), Next::Quit));
}

// ---- adding and removing

#[test]
fn adding_a_projector_shows_the_core_message() {
    let (mut s, jobs, now) = app();
    s.add(PathBuf::from("/m/mmproj-x.gguf"));
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/mmproj-x.gguf")));
    s.apply(Msg::Added(Err("/m/mmproj-x.gguf is an image projector".into())), now);
    assert_eq!(s.notice.as_deref(), Some("/m/mmproj-x.gguf is an image projector"));
}

#[test]
fn a_model_that_was_added_is_announced_and_the_list_reloads() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Added(Ok("C".into())), now);
    assert_eq!(s.notice.as_deref(), Some("Added C."));
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}

#[test]
fn the_running_model_cannot_be_removed_and_a_missing_one_can() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.remove("A");
    assert!(jobs.is_empty() && s.notice.is_some());
    s.remove("B");
    assert!(matches!(&jobs.take()[..], [Job::Remove(m)] if m == "B"));
}

#[test]
fn companions_are_changed_through_a_job() {
    let (mut s, jobs, _) = app();
    s.set_companions("A", true, false);
    assert!(matches!(&jobs.take()[..], [Job::SetCompanions { model, images: true, drafter: false }] if model == "A"));
}

#[test]
fn a_row_menu_opens_closes_and_gives_way_to_another() {
    let (mut s, _, _) = app();
    s.toggle_menu("A");
    assert_eq!(s.menu.as_deref(), Some("A"));
    s.toggle_menu("B");
    assert_eq!(s.menu.as_deref(), Some("B"));
    s.toggle_menu("B");
    assert_eq!(s.menu, None);
}

#[test]
fn a_notice_can_be_dismissed_and_the_list_reloaded() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Failed("the config file is not valid".into()), now);
    assert!(s.notice.is_some());
    s.dismiss_notice();
    assert!(s.notice.is_none());
    s.refresh();
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}

#[test]
fn showing_the_window_again_ends_the_tray_state() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.close_requested();
    s.close_choice(true);
    s.shown();
    assert!(!s.in_tray && matches!(s.run, Run::Running { .. }));
}

// ---- jobs against a fake core

#[derive(Default)]
struct FakeCore {
    start: Mutex<Option<Result<Box<Started>, String>>>,
    calls: Mutex<Vec<String>>,
}

impl FakeCore {
    fn call(&self, what: impl Into<String>) {
        self.calls.lock().unwrap().push(what.into());
    }
}

impl Core for FakeCore {
    fn snapshot(&self) -> Result<Snapshot> {
        self.call("snapshot");
        Ok(snapshot(None))
    }
    fn reading(&self) -> Reading {
        self.call("reading");
        reading(None, None, None)
    }
    fn add(&self, path: &Path) -> Result<String> {
        self.call(format!("add {}", path.display()));
        Err(anyhow!("not a chat model"))
    }
    fn set_companions(&self, model: &str, images: bool, drafter: bool) -> Result<()> {
        self.call(format!("companions {model} {images} {drafter}"));
        Ok(())
    }
    fn remove(&self, model: &str) -> Result<()> {
        self.call(format!("remove {model}"));
        Ok(())
    }
    fn start(&self, model: &str, without_draft: bool, _: &Cancel, on: &dyn Fn(Event)) -> Result<Started> {
        self.call(format!("start {model} {without_draft}"));
        on(Event::Step(Step::LoadingModel));
        match self.start.lock().unwrap().take() {
            Some(Ok(started)) => {
                on(Event::Step(Step::Ready));
                Ok(*started)
            }
            Some(Err(e)) => Err(anyhow!(e)),
            None => Err(anyhow!("no result scripted")),
        }
    }
    fn stop(&self) -> Result<Stopped> {
        self.call("stop");
        Ok(stopped())
    }
    fn log_tail(&self, _: usize) -> String {
        "last lines".into()
    }
}

fn run(core: &FakeCore, job: Job) -> Vec<Msg> {
    let out = Mutex::new(Vec::new());
    run_job(core, job, &|m| out.lock().unwrap().push(m));
    out.into_inner().unwrap()
}

#[test]
fn a_start_job_forwards_events_then_the_result() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Ok(started("A")));
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: true, cancel: Cancel::default() });
    assert!(matches!(
        &msgs[..],
        [Msg::Event(Event::Step(Step::LoadingModel)), Msg::Event(Event::Step(Step::Ready)), Msg::Started(_)]
    ));
    assert_eq!(*core.calls.lock().unwrap(), ["start A true"]);
}

#[test]
fn a_failed_start_job_carries_the_log_tail() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("the engine stopped while loading".into()));
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: false, cancel: Cancel::default() });
    assert!(matches!(msgs.last(), Some(Msg::StartFailed { error, log })
        if error == "the engine stopped while loading" && log == "last lines"));
}

#[test]
fn every_other_job_ends_in_a_message() {
    let core = FakeCore::default();
    assert!(matches!(run(&core, Job::Refresh)[..], [Msg::Snapshot(_)]));
    assert!(matches!(run(&core, Job::Tick)[..], [Msg::Reading(_)]));
    assert!(matches!(run(&core, Job::Stop)[..], [Msg::Stopped(_)]));
    assert!(matches!(&run(&core, Job::Log)[..], [Msg::Log(l)] if l == "last lines"));
    assert!(matches!(&run(&core, Job::Add("/x.gguf".into()))[..], [Msg::Added(Err(e))] if e == "not a chat model"));
    assert!(matches!(run(&core, Job::Remove("A".into()))[..], [Msg::Snapshot(_)]));
    let companions = Job::SetCompanions { model: "A".into(), images: false, drafter: true };
    assert!(matches!(run(&core, companions)[..], [Msg::Snapshot(_)]));
    assert_eq!(
        core.calls.lock().unwrap()[3..],
        ["add /x.gguf", "remove A", "snapshot", "companions A false true", "snapshot"]
    );
}

// ---- the real core against a temporary ember folder

struct TempHome(PathBuf);

impl TempHome {
    fn new(name: &str) -> TempHome {
        let dir = std::env::temp_dir().join(format!("ember-gui-test-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        crate::paths::test_home::set(Some(dir.clone()));
        TempHome(dir)
    }
    /// Writes a small valid model file and returns its path.
    fn model(&self, folder: &str, file: &str) -> PathBuf {
        let dir = self.0.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file);
        std::fs::write(&path, crate::gguf::tests::sample("muse", 8192)).unwrap();
        path
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        crate::paths::test_home::set(None);
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn add_keeps_a_path_with_spaces_and_accents() {
    let home = TempHome::new("add");
    let file = home.model("Zoé dir", "My Model.gguf");
    assert_eq!(RealCore.add(&file).unwrap(), "My Model");
    let snap = RealCore.snapshot().unwrap();
    assert_eq!(snap.models.len(), 1);
    assert!(snap.models[0].file.ends_with("My Model.gguf") && snap.models[0].file.contains("Zoé dir"));
    assert!(!snap.models[0].missing && snap.models[0].measured_tps.is_none() && snap.running.is_none());
}

#[test]
fn snapshot_marks_a_deleted_file_missing_and_remove_still_works() {
    let home = TempHome::new("missing");
    let file = home.model("models", "Gone.gguf");
    RealCore.add(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(RealCore.snapshot().unwrap().models[0].missing);
    RealCore.remove("Gone").unwrap();
    assert_eq!(RealCore.snapshot().unwrap().models, []);
    assert!(RealCore.remove("Gone").is_err());
}

#[test]
fn companions_found_next_to_the_model_can_be_turned_off_and_on_again() {
    let home = TempHome::new("companions");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "mmproj-Muse-Glimmer-F16.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let first = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!(first.images.as_deref(), Some("mmproj-Muse-Glimmer-F16.gguf"));
    assert_eq!(first.drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));

    RealCore.set_companions("Muse-Glimmer-Q4", false, false).unwrap();
    let off = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!((off.images, off.drafter), (None, None));
    assert_eq!(off.found_drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));

    RealCore.set_companions("Muse-Glimmer-Q4", true, true).unwrap();
    let on = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!(on.images.as_deref(), Some("mmproj-Muse-Glimmer-F16.gguf"));
    assert_eq!(on.drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));
}

#[test]
fn a_file_that_is_not_a_model_is_refused_with_a_reason() {
    let home = TempHome::new("refuse");
    let projector = home.model("models", "mmproj-Thing-F16.gguf");
    assert!(RealCore.add(&projector).unwrap_err().to_string().contains("image projector"));
    let junk = home.0.join("notes.gguf");
    std::fs::write(&junk, b"not a model").unwrap();
    assert!(RealCore.add(&junk).is_err());
    assert_eq!(RealCore.snapshot().unwrap().models, []);
}
