//! Headless tests of the window's logic: a fake core, a recorded job queue, no GPU, no network.

use super::core::{Chosen, Core, ModelInfo, Own, Prefs, Reading, RealCore, Snapshot};
use super::jobs::run_job;
use super::state::{AppState, Dialog, Forecast, Job, Listing, Msg, Next, Over, Pace, Page, Phase, Run, Taken, Update};
use crate::engine::Newer;
use crate::events::{Cancel, Event, Step};
use crate::gpu::{Gpu, Ram};
use crate::hf::{Fit, Pending, RepoFile, Version};
use crate::memory::{MemoryReport, Part};
use crate::paths::{AUTO_CTX, Choice, Defaults, Kind, State};
use crate::run::{Started, Stopped};
use crate::server::{Live, Settings, Spec, Vision};
use crate::update::Release;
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
        own: Chosen::default(),
        name: name.into(),
        file: format!("/m/{name}.gguf"),
        size_bytes: 12_500_000_000,
        memory_bytes: 12_500_000_000,
        images: None,
        drafter: Some("dflash.gguf".into()),
        found_images: None,
        found_drafter: Some("dflash.gguf".into()),
        built_in_drafter: None,
        measured_tps: Some(40.0),
        last_tps: None,
        taken_ram_mib: None,
        experts: false,
        family: None,
        measured_mib: None,
        engine: Choice::Auto,
        race: None,
        drafter_bytes: 1_500_000_000,
        ctx: None,
        auto_ctx: Some(65536),
        max_ctx: Some(131_072),
        missing: false,
        repo: None,
        downloaded: false,
    }
}

fn card(used_mib: u64) -> Gpu {
    Gpu { name: "RTX 4080 SUPER".into(), total_mib: 16380, used_mib, driver: "1".into() }
}

fn engine(model: &str) -> State {
    State {
        kind: Kind::Llama,
        born: None,
        pid: 42,
        port: 9931,
        model: model.into(),
        alias: model.to_lowercase(),
        engine: "b13681".into(),
        ctx: 65536,
        label: "ctx 65536 kv f16 +draft".into(),
        vision: false,
        family: None,
        started_unix: 0,
        log: "/logs/server.log".into(),
        own_mib: Some(14089),
        report: Some(MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) }),
        host_mib: 0,
        ram_mib: 0,
        shares_ram: false,
    }
}

fn snapshot(running: Option<&str>) -> Snapshot {
    Snapshot {
        models: vec![info("A"), info("B")],
        engine: Some("b13681".into()),
        flyx: None,
        gpu: Some(card(if running.is_some() { 15146 } else { 1057 })),
        running: running.map(engine),
        prefs: Prefs { safety_mib: 512, ..Prefs::default() },
        ram: Ram { total_mib: 32 << 10, free_mib: 20 << 10 },
        installed: None,
        pending: None,
    }
}

fn reading(running: Option<&str>, live: Option<Live>, shared_mib: Option<u64>) -> Reading {
    Reading {
        gpu: Some(card(15146)),
        ram: Ram { total_mib: 32 << 10, free_mib: 20 << 10 },
        running: running.map(engine),
        live,
        answered_tps: None,
        shared_mib,
    }
}

fn started(model: &str) -> Box<Started> {
    Box::new(Started {
        about_engine: None,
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
    s.apply(Msg::Snapshot(Box::new(snapshot(None))), now);
    jobs.take();
    (s, jobs, now)
}

fn running(s: &mut AppState, model: &str, now: Instant) {
    s.apply(Msg::Snapshot(Box::new(snapshot(Some(model)))), now);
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
    assert!(matches!(&s.run, Run::Running { model, overflow: None, .. } if model == "A"));
    assert_eq!(s.gpu, Some(card(15146)));
}

#[test]
fn the_engine_is_named_as_soon_as_the_first_start_fetched_it() {
    let (mut s, _, now) = app();
    s.llama.name = None;
    s.press_start("A", false);
    s.apply(Msg::Started(started("A")), now);
    assert_eq!(s.llama.name.as_deref(), Some("b13681"));

    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    jobs.take();
    s.apply(Msg::StartFailed { error: "no".into(), log: String::new() }, now);
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}

#[test]
fn news_about_opencode_does_not_hide_a_warning() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::Started(Box::new(Started { on_cpu: true, layers: None, ..*started("A") })), now);
    s.apply(Msg::Say("It is in opencode.".into()), now);
    let shown = s.notice.unwrap();
    assert!(shown.contains("graphics driver") && shown.ends_with("It is in opencode."), "{shown}");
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
fn a_switch_starts_the_other_model_when_the_first_ended_while_the_question_was_open() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
    jobs.take();
    s.confirm_switch();
    assert_eq!(jobs.starts(), ["B"]);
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
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    assert!(matches!(s.run, Run::Running { .. }));
    s.press_stop();
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.run, Run::Stopping { .. }));
}

#[test]
fn an_engine_that_disappears_becomes_failed_with_the_log() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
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
    s.apply(Msg::Snapshot(Box::new(snap)), now);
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
    s.apply(Msg::Reading(Box::new(reading(Some("A"), live(0), None))), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), live(80), None))), now + Duration::from_secs(2));
    let Run::Running { live: Some(l), tps, .. } = &s.run else { panic!("{:?}", s.run) };
    assert_eq!((l.used, *tps), (3080, Some(40.0)));
}

#[test]
fn an_answer_that_fell_between_two_readings_still_shows_its_speed() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    let idle = Live { ctx: 65536, used: 197, decoded: 0, busy: false };
    let mut late = reading(Some("A"), Some(idle), None);
    late.answered_tps = Some(39.5);
    s.apply(Msg::Reading(Box::new(late)), now);
    assert!(matches!(s.run, Run::Running { tps: Some(t), .. } if (t - 39.5).abs() < 0.01), "{:?}", s.run);
}

#[test]
fn overflow_is_flagged_from_a_reading() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, Some(900)))), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(1..), .. }));
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, Some(100)))), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(0), .. }));
}

#[test]
fn an_engine_started_elsewhere_shows_up_on_the_next_reading() {
    let (mut s, _, now) = app();
    s.apply(Msg::Reading(Box::new(reading(Some("B"), None, None))), now);
    assert!(matches!(&s.run, Run::Running { model, .. } if model == "B"));
}

#[test]
fn a_model_swapped_from_the_command_line_shows_as_the_new_one() {
    let (mut s, _, now) = app();
    let mut loading = reading(Some("A"), None, None);
    if let Some(engine) = &mut loading.running {
        (engine.own_mib, engine.report) = (None, None);
    }
    s.apply(Msg::Reading(Box::new(loading)), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert!(matches!(&s.run, Run::Running { state, .. } if state.own_mib == Some(14089)), "it has loaded since");
    let mut other = reading(Some("B"), None, None);
    if let Some(engine) = &mut other.running {
        engine.pid = 43;
    }
    s.apply(Msg::Reading(Box::new(other)), now);
    assert_eq!(s.active_model(), Some("B"));
}

#[test]
fn a_reading_from_before_the_stop_does_not_bring_the_model_back() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.tick();
    s.press_stop();
    s.apply(Msg::Stopped(stopped()), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert!(matches!(s.run, Run::Idle));
    s.tick();
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert_eq!(s.active_model(), Some("A"), "the next one counts again");
}

#[test]
fn readings_are_not_asked_for_faster_than_they_come_back() {
    let (mut s, jobs, now) = app();
    s.tick();
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
}

#[test]
fn a_stop_that_fails_does_not_leave_the_row_stuck() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    s.apply(Msg::StopFailed("cannot stop the engine".into()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.as_deref() == Some("cannot stop the engine"));
    // the snapshot the job sends next shows what is really there
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    assert!(matches!(s.run, Run::Running { .. }));
}

#[test]
fn something_else_that_fails_during_a_stop_does_not_undo_what_follows_it() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.confirm_switch();
    jobs.take();
    s.apply(Msg::Failed("the config file cannot be written".into()), now);
    assert!(matches!(s.run, Run::Stopping { .. }) && s.notice.is_some());
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["B"]);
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
    s.apply(Msg::Snapshot(Box::new(snap)), now);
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
    assert!(matches!(&jobs.take()[..], [Job::Remove { model, delete_files: false }] if model == "B"));
}

#[test]
fn a_choice_for_one_model_goes_through_a_job() {
    let (mut s, jobs, _) = app();
    s.choose("A", Own::Images(Some(true)));
    assert!(matches!(&jobs.take()[..], [Job::Choose { model, own: Own::Images(Some(true)) }] if model == "A"));
}

#[test]
fn the_running_model_is_shown_first_and_else_the_first_one() {
    let (s, _, _) = app();
    assert_eq!(s.selected(), Some("A"));
    let mut s = AppState::new(Jobs::default().sink());
    assert_eq!(s.selected(), None);
    let now = Instant::now();
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("B")))), now);
    assert_eq!(s.selected(), Some("B"));
    // stopping it does not jump to another page
    s.press_stop();
    s.apply(Msg::Stopped(stopped()), now);
    s.apply(Msg::Snapshot(Box::new(snapshot(None))), now);
    assert_eq!(s.selected(), Some("B"));
}

#[test]
fn a_selection_stays_until_its_model_is_gone() {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.select("B");
    assert_eq!((s.selected(), s.page), (Some("B"), Page::Home));
    running(&mut s, "A", now);
    s.apply(Msg::Snapshot(Box::new(snapshot(None))), now);
    assert_eq!(s.selected(), Some("B"));
    let mut without = snapshot(None);
    without.models.retain(|m| m.name != "B");
    s.apply(Msg::Snapshot(Box::new(without)), now);
    assert_eq!(s.selected(), Some("A"));
}

#[test]
fn an_added_model_is_shown() {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.apply(Msg::Added(Ok("B".into())), now);
    assert_eq!((s.selected(), s.page), (Some("B"), Page::Home));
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
    fn link_opencode(&self, running: &State) -> Result<Option<String>> {
        self.call(format!("link {}", running.model));
        Ok(Some("It is in opencode.".into()))
    }
    fn newer(&self) -> Result<Option<Release>> {
        Ok(Some(Release::sample("9.0.0")))
    }
    fn update(&self, to: &Release, on: &dyn Fn(Event)) -> Result<()> {
        self.call(format!("update {}", to.version));
        on(Event::Progress { done: 1, total: 1 });
        Err(anyhow!("the disk is full"))
    }
    fn snapshot(&self) -> Result<Snapshot> {
        self.call("snapshot");
        Ok(snapshot(None))
    }
    fn reading(&self) -> Reading {
        self.call("reading");
        reading(None, None, None)
    }
    fn is_running(&self) -> bool {
        self.start.lock().unwrap().is_some()
    }
    fn fetch_engine_to_see_gpu(&self, on: &dyn Fn(Event)) -> bool {
        on(Event::Progress { done: 43, total: 100 });
        false
    }
    fn add(&self, path: &Path) -> Result<String> {
        self.call(format!("add {}", path.display()));
        Err(anyhow!("not a chat model"))
    }
    fn remember_speed(&self, model: &str, tps: f64) -> Result<()> {
        self.call(format!("speed {model} {tps}"));
        Ok(())
    }
    fn choose(&self, model: &str, own: Own) -> Result<()> {
        self.call(format!("choose {model} {own:?}"));
        Ok(())
    }
    fn set_prefs(&self, prefs: &Prefs) -> Result<()> {
        self.call(format!("prefs {:?}", prefs.vram_cap_mib));
        Ok(())
    }
    fn compare_again(&self, model: &str) -> Result<()> {
        self.call(format!("compare {model}"));
        Ok(())
    }
    fn newer_engine(&self, _: Kind) -> Result<Option<Newer>> {
        Ok(Some(Newer { tag: "b2".into(), due: true }))
    }
    fn update_engine(&self, _: Kind, on: &dyn Fn(Event)) -> Result<String> {
        on(Event::Progress { done: 1, total: 2 });
        Ok("b2-cuda".into())
    }
    fn remove(&self, model: &str, delete_files: bool) -> Result<()> {
        self.call(format!("remove {model} {delete_files}"));
        Ok(())
    }
    fn versions(&self, repo: &str) -> Result<Vec<Version>> {
        self.call(format!("versions {repo}"));
        if repo == REPO { Ok(offered()) } else { Err(anyhow!("{repo} does not exist")) }
    }
    fn download(&self, what: &Pending, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
        self.call(format!("download {}", what.version.label));
        let total = what.total();
        for done in [total / 4, total / 2, total] {
            on(Event::Progress { done, total });
        }
        if cancel.is_cancelled() { Err(anyhow!("cancelled")) } else { Ok("New".into()) }
    }
    fn discard(&self, what: &Pending) -> Result<()> {
        self.call(format!("discard {}", what.version.label));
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
    fn find_drafter(&self, model: &str, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
        self.call(format!("find drafter {model}"));
        on(Event::Step(Step::TestingDrafter { at: 1, of: 2 }));
        if cancel.is_cancelled() { Err(anyhow!("cancelled")) } else { Ok("Found a better drafter.".into()) }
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
        [
            Msg::Event(Event::Step(Step::LoadingModel)),
            Msg::Event(Event::Step(Step::Ready)),
            Msg::Started(_),
            Msg::Say(_),
            Msg::Snapshot(_)
        ]
    ));
    assert_eq!(*core.calls.lock().unwrap(), ["start A true", "link A", "snapshot"]);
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
fn a_cancelled_start_is_not_taken_for_the_end_of_the_next_one() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("starting was cancelled".into()));
    let cancel = Cancel::default();
    cancel.cancel();
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: false, cancel });
    assert!(!msgs.iter().any(|m| matches!(m, Msg::StartFailed { .. } | Msg::Started(_))));
}

#[test]
fn in_the_tray_only_the_engine_is_looked_for() {
    let core = FakeCore::default();
    assert!(matches!(run(&core, Job::Watch)[..], [Msg::Reading(_)]), "gone: the window needs to know");
    *core.start.lock().unwrap() = Some(Ok(started("A")));
    assert!(matches!(run(&core, Job::Watch)[..], [Msg::StillRunning]));
    assert_eq!(*core.calls.lock().unwrap(), ["reading"]);
}

#[test]
fn every_other_job_ends_in_a_message() {
    let core = FakeCore::default();
    assert!(matches!(run(&core, Job::Refresh)[..], [Msg::Snapshot(_)]));
    assert!(matches!(run(&core, Job::Tick)[..], [Msg::Reading(_)]));
    assert!(matches!(run(&core, Job::Stop)[..], [Msg::Stopped(_)]));
    assert!(matches!(&run(&core, Job::Log)[..], [Msg::Log(l)] if l == "last lines"));
    assert!(matches!(&run(&core, Job::Add("/x.gguf".into()))[..], [Msg::Added(Err(e))] if e == "not a chat model"));
    assert!(matches!(run(&core, Job::Remove { model: "A".into(), delete_files: true })[..], [Msg::Snapshot(_)]));
    let choice = Job::Choose { model: "A".into(), own: Own::Drafter(None) };
    assert!(matches!(run(&core, choice)[..], [Msg::Snapshot(_)]));
    let prefs = Prefs { vram_cap_mib: Some(8192), ..Prefs::default() };
    assert!(matches!(run(&core, Job::SetPrefs(prefs))[..], [Msg::Snapshot(_)]));
    let fetched = run(&core, Job::UpdateEngine(Kind::Llama));
    assert!(
        matches!(&fetched[..], [Msg::FetchingEngine(..), Msg::EngineUpdated(_, Ok(_)), Msg::Snapshot(_)]),
        "{fetched:?}"
    );
    assert_eq!(
        core.calls.lock().unwrap()[3..],
        [
            "add /x.gguf",
            "remove A true",
            "snapshot",
            "choose A Drafter(None)",
            "snapshot",
            "prefs Some(8192)",
            "snapshot",
            "snapshot"
        ]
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
    RealCore.remove("Gone", false).unwrap();
    assert_eq!(RealCore.snapshot().unwrap().models, []);
    assert!(RealCore.remove("Gone", false).is_err());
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

    RealCore.choose("Muse-Glimmer-Q4", Own::Images(Some(false))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    let off = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!((off.images, off.drafter), (None, None));
    assert_eq!(off.found_drafter.as_deref(), Some("dflash-Muse-Glimmer-Q4_0.gguf"));

    assert_eq!((off.ctx, off.auto_ctx, off.max_ctx), (None, None, Some(8192)));
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(Some(4096))).unwrap();
    assert_eq!(RealCore.snapshot().unwrap().models[0].ctx, Some(4096));

    RealCore.choose("Muse-Glimmer-Q4", Own::Images(Some(true))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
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

// ---- the views, drawn headless

use super::{scenes, view};
use rune::{Env, Runtime, TextEdit};

const WINDOW: (f32, f32) = (900.0, 620.0);
const SMALLEST: (f32, f32) = (720.0, 520.0);

fn window_of(s: AppState, size: (f32, f32)) -> Runtime<AppState> {
    let mut rt = Runtime::new(s, view::root, size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn window(s: AppState) -> Runtime<AppState> {
    window_of(s, WINDOW)
}

/// A named screenshot state, with its job queue.
fn scene(name: &str) -> (AppState, Jobs) {
    let jobs = Jobs::default();
    let mut s = AppState::new(jobs.sink());
    let (_, set) = scenes::ALL.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no scene {name}"));
    set(&mut s);
    (s, jobs)
}

fn texts(rt: &Runtime<AppState>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

#[track_caller]
fn assert_shows(rt: &Runtime<AppState>, wanted: &str) {
    let all = texts(rt);
    assert!(all.iter().any(|t| t.contains(wanted)), "{wanted:?} is not among {all:#?}");
}

/// `[x, y, width, height]` of a keyed element.
#[track_caller]
fn rect(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("nothing is keyed {key}")).0
}

fn is_disabled(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key) && e.disabled)
}

#[test]
fn the_title_bar_leaves_room_for_the_buttons_of_the_window() {
    let (mut s, _, now) = app();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0-alpha.10")))), now);
    // the smallest window, where it is tightest
    let mut rt = window_of(s, super::MIN_SIZE);
    let at = |rt: &Runtime<AppState>, key| rt.find(key).unwrap().0;
    let (add, name) = (at(&rt, "page:add"), at(&rt, "name"));
    let buttons = 3.0 * rune::Titlebar::CAPTION_BUTTON_WIDTH;
    rt.set_chrome_insets(rune::ChromeInsets::new(0.0, buttons, 48.0));
    rt.invalidate();
    for t in 1..120 {
        rt.frame(f64::from(t) / 60.0);
    }
    assert!((add - at(&rt, "page:add") - buttons).abs() < 1.0);
    assert!((name - at(&rt, "name")).abs() < 1.0, "the name stays in the middle");
    assert!(at(&rt, "update") + 90.0 < at(&rt, "name"), "the update button does not reach the name");
}

#[test]
fn the_context_is_set_in_the_options_and_moves_the_forecast() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(
        s.next_forecast(),
        Some(Forecast { mib: 14089, estimate: false, grows: false, ram_mib: 0, ram_grows: false })
    );
    jobs.take();
    let mut rt = window(s);
    rt.click("options");
    rt.frame(1.0 / 60.0);
    // Auto, 8K, 16K, 32K, 64K, 128K: as far as this model goes
    assert!(rt.find("ctx:5").is_some() && rt.find("ctx:6").is_none());
    rt.click("ctx:5");
    assert!(matches!(&jobs.take()[..], [Job::Choose { model, own: Own::Context(Some(131_072)) }] if model == "A"));
    rt.click("ctx:0");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Context(Some(AUTO_CTX)), .. }]));
    // twice the context: its 929 MiB once more
    rt.state.models[0].ctx = Some(131_072);
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast { mib: 14089 + 929, estimate: true, grows: false, ram_mib: 0, ram_grows: false })
    );
    // never measured: Auto fills what is left, and says so until it has run
    let mut fresh = info("C");
    fresh.auto_ctx = None;
    assert!(rt.state.forecast(&fresh).unwrap().grows);
    fresh.ctx = Some(8192);
    assert!(!rt.state.forecast(&fresh).unwrap().grows);
    running(&mut rt.state, "A", now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Changes count from the next start.");
}

#[test]
fn a_newer_ember_is_offered_and_installs_only_when_pressed() {
    let (s, jobs, now) = app();
    let mut rt = window(s);
    assert!(rt.find("update").is_none());
    rt.state.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(jobs.is_empty());
    rt.click("update");
    rt.state.press_update();
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.0"));
    rt.state.apply(Msg::Updating(Event::Progress { done: 43, total: 100 }), now);
    rt.invalidate();
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "Updating, 43%");
    assert_eq!(rt.state.apply(Msg::UpdateStarted(Ok(())), now), Next::Quit);
}

/// The owner on 2026-12-30: "there should be an auto update button".
#[test]
fn with_automatic_updates_a_newer_ember_installs_itself_when_nobody_is_disturbed() {
    let found = |version: &str| Msg::Looked(Ok(Some(Release::sample(version))));
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.prefs.auto_update = true;
    s.apply(found("9.0.0"), now);
    assert!(jobs.is_empty(), "a model is in use");
    s.run = Run::Idle;
    s.show_page(Page::Add);
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(jobs.is_empty(), "a model is being chosen");
    s.show_page(Page::Home);
    s.picker.open();
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(jobs.is_empty(), "the list of models is open");
    s.picker.close();
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.0"));
    // one that fails is left to the button, a newer one is not
    s.apply(Msg::UpdateStarted(Err("the disk is full".into())), now);
    s.apply(found("9.0.0"), now);
    assert!(jobs.is_empty() && s.can_update());
    s.apply(found("9.0.1"), now);
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.1"));
}

#[test]
fn nothing_begins_while_ember_updates_itself() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::EngineLooked(Kind::Llama, Ok(Some(Newer { tag: "b2".into(), due: true }))), now);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(matches!(&jobs.take()[..], [Job::Update(_)]));
    s.press_restart();
    s.update_engine(Kind::Llama);
    assert!(jobs.is_empty(), "the setup would cut it off");
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("updating itself")));
}

#[test]
fn a_version_that_was_installed_and_is_still_offered_is_not_installed_again_unasked() {
    let (mut s, jobs, now) = app();
    let prefs = Prefs { auto_update: true, ..Prefs::default() };
    s.apply(Msg::Snapshot(Box::new(Snapshot { prefs, installed: Some("9.0.0".into()), ..snapshot(None) })), now);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    assert!(!jobs.take().iter().any(|job| matches!(job, Job::Update(_))));
}

/// The owner on 2026-12-30: "a dot on the gear icon when an update regardless".
#[test]
fn the_gear_has_a_dot_while_anything_newer_waits() {
    let (s, _, now) = app();
    let mut rt = window(s);
    let mut dot = |msg| {
        rt.state.apply(msg, now);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        rt.find("update-dot").is_some()
    };
    let engine =
        |kind, newer: Option<&str>| Msg::EngineLooked(kind, Ok(newer.map(|tag| Newer { tag: tag.into(), due: false })));
    assert!(!dot(Msg::Looked(Ok(None))));
    for kind in [Kind::Llama, Kind::Flyx] {
        assert!(dot(engine(kind, Some("b2"))));
        assert!(!dot(engine(kind, None)));
    }
    assert!(dot(Msg::Looked(Ok(Some(Release::sample("9.0.0"))))));
}

#[test]
fn an_update_waits_for_an_engine_that_is_being_fetched() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::EngineLooked(Kind::Flyx, Ok(Some(Newer { tag: "v2".into(), due: true }))), now);
    s.update_engine(Kind::Flyx);
    jobs.take();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(jobs.is_empty() && !s.can_update());
}

#[test]
fn a_failed_update_says_why_and_can_be_tried_again() {
    let (mut s, _, now) = app();
    let core = FakeCore::default();
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::LookForUpdate, &|m| sent.lock().unwrap().push(m));
    for msg in sent.lock().unwrap().drain(..) {
        s.apply(msg, now);
    }
    s.press_update();
    run_job(&core, Job::Update(Release::sample("9.0.0")), &|m| sent.lock().unwrap().push(m));
    for msg in sent.into_inner().unwrap() {
        assert_eq!(s.apply(msg, now), Next::Nothing);
    }
    assert_eq!(s.notice.as_deref(), Some("the disk is full"));
    assert_eq!(s.update, Update::Ready(Release::sample("9.0.0")));
}

#[test]
fn an_update_waits_for_a_download_to_end() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    jobs.take();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(jobs.is_empty() && !s.can_update());
}

#[test]
fn the_setup_window_installs_once_and_shows_a_failure() {
    use super::setup::{Phase, SCENES, Setup};
    let mut rt = Runtime::new(
        Setup::new(),
        |s: &Setup, cx: &mut rune::Cx<Setup>| view::setup::root(s, &view::look::kit(cx.system_dark())),
        (440.0, 400.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.click("desktop");
    assert!(rt.state.desktop && rt.find("install").is_some());
    assert!(rt.state.begin() && !rt.state.begin());
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("install").is_none(), "nothing to press while it installs");
    for (name, set) in SCENES {
        rt.state = Setup::new();
        set(&mut rt.state);
        rt.invalidate();
        rt.frame(2.0 / 60.0);
        let shown = rt.find("install").is_some();
        assert_eq!(shown, rt.state.phase != Phase::Installing, "{name}");
    }
    assert!(rt.find("failed").is_some());
}

#[test]
fn the_empty_state_offers_add_and_find() {
    let (s, _) = scene("empty");
    let mut rt = window(s);
    assert_shows(&rt, "Drop a model here");
    assert!(rt.find("add-file:page").is_some() && rt.find("options").is_none());
    rt.click("find-model");
    assert_eq!(rt.state.page, Page::Add);
    rt.frame(1.0 / 60.0);
    rt.click("browse:trending");
    let trending = "https://huggingface.co/models?library=gguf&sort=trending&hardware=rtx-4080-super-16gb";
    assert_eq!(rt.take_url_requests(), [trending]);
    rt.click("browse:best-fitting");
    assert_eq!(rt.take_url_requests(), ["https://localaimoa.com/en/models?cat=text&fit=1&mem=16"]);
    // a card nobody could read filters nothing
    rt.state.gpu = None;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    rt.click("browse:trending-heretic");
    let heretic = "https://huggingface.co/models?library=gguf&sort=trending&search=heretic";
    assert_eq!(rt.take_url_requests(), [heretic]);
}

#[test]
fn tapping_start_sends_one_start_job() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("start:A");
    assert_eq!(jobs.starts(), ["A"]);
}

#[test]
fn the_model_picked_from_the_list_is_the_one_that_starts() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    assert!(rt.find("start:B").is_none());
    rt.click("picker-trigger");
    rt.frame(1.0 / 60.0);
    rt.click("picker-option-B");
    rt.frame(2.0 / 60.0);
    assert!(!rt.state.picker.is_open() && rt.find("start:A").is_none());
    rt.click("start:B");
    assert_eq!(jobs.starts(), ["B"]);
}

#[test]
fn the_switches_change_the_companions_but_not_during_a_start() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    assert!(rt.find("drafter").is_none(), "the options are behind their button");
    rt.click("options");
    rt.frame(1.0 / 60.0);
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { model, own: Own::Drafter(Some(false)) }] if model == "A"));
    let (mut s, jobs) = scene("loading");
    s.toggle_options();
    let mut rt = window(s);
    assert!(is_disabled(&rt, "drafter"));
    rt.click("drafter");
    assert!(jobs.is_empty());
}

#[test]
fn a_running_model_takes_new_options_and_restarts_with_them() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.toggle_options();
    let mut rt = window(s);
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Drafter(Some(false)), .. }]));
    rt.click("restart");
    assert!(matches!(&jobs.take()[..], [Job::Stop]) && rt.state.over == Over::Nothing);
    rt.state.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["A"]);
}

#[test]
fn a_drafter_that_was_left_out_can_be_downloaded_later() {
    let (mut s, jobs, now) = app();
    let m = &mut s.models[0];
    (m.file, m.repo) = ("C:\\ember\\Muse-Q4_K_M.gguf".into(), Some(REPO.into()));
    (m.drafter, m.found_drafter, m.found_images) = (None, None, Some("mmproj-Muse.gguf".into()));
    s.toggle_options();
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    s.apply(Msg::Listed { repo: REPO.into(), found: Err("offline".into()) }, now);
    assert!(s.not_downloaded(&s.models[0]).is_none() && s.notice.is_none());
    s.toggle_options();
    s.toggle_options();
    assert_eq!(jobs.take().len(), 1, "asked again");
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    assert_eq!(s.listing, Listing::Empty, "the Add page is not touched");
    let mut rt = window(s);
    assert!(rt.find("fetch:images").is_none() && rt.find("drafter").is_none());
    rt.click("fetch:drafter");
    let jobs = jobs.take();
    let [Job::Download { what, .. }] = &jobs[..] else { panic!("{jobs:?}") };
    assert_eq!((what.version.label.as_str(), &what.version.images), ("Q4_K_M", &None));
    assert_eq!(what.version.drafter, offered()[1].drafter);
    let transfer = rt.state.transfer.as_ref().unwrap();
    assert_eq!(transfer.done, what.version.size(), "the model itself is there already");
}

#[test]
fn finding_the_best_drafter_holds_the_slot_until_it_is_done() {
    let (mut s, jobs, now) = app();
    s.toggle_options();
    let mut rt = window(s);
    rt.click("find-drafter");
    assert!(matches!(&jobs.take()[..], [Job::FindDrafter { model, .. }] if model == "A"));
    let s = &mut rt.state;
    assert_eq!((s.over, s.is_busy()), (Over::Nothing, true));
    s.press_start("A", false);
    s.find_drafter("A");
    assert!(jobs.is_empty(), "one thing at a time");
    s.apply(Msg::Event(Event::Step(Step::TestingDrafter { at: 2, of: 4 })), now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Testing 2 of 4 on your GPU");
    rt.state.apply(Msg::DrafterFound(Ok("Found a better drafter.".into())), now);
    assert!(matches!(rt.state.run, Run::Idle));
    assert_eq!(rt.state.notice.as_deref(), Some("Found a better drafter."));
}

#[test]
fn stop_ends_the_search_for_a_drafter_and_the_search_reports_it() {
    let (mut s, jobs, _) = app();
    s.find_drafter("A");
    let Some(Job::FindDrafter { model, cancel }) = jobs.take().pop() else { panic!("no search") };
    s.press_stop();
    assert!(cancel.is_cancelled() && matches!(&jobs.take()[..], [Job::Halt]));
    let core = FakeCore::default();
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::FindDrafter { model, cancel }, &|msg| sent.lock().unwrap().push(msg));
    let sent = sent.into_inner().unwrap();
    assert!(matches!(&sent[..], [Msg::Event(_), Msg::Stopped(_), Msg::Snapshot(_)]), "{sent:?}");
}

#[test]
fn stop_pressed_as_the_search_ends_still_stops() {
    let (mut s, jobs, now) = app();
    s.find_drafter("A");
    s.press_stop();
    jobs.take();
    s.apply(Msg::DrafterFound(Ok("Found a better drafter.".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::Stop]), "or it would say Stopping for good");
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle));
}

#[test]
fn a_stop_from_a_terminal_ends_a_start_and_the_window_says_so() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let Some(Job::Start { model, without_draft, cancel }) = jobs.take().pop() else { panic!("no start") };
    cancel.stop_from_elsewhere();
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("it was stopped".into()));
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::Start { model, without_draft, cancel }, &|msg| sent.lock().unwrap().push(msg));
    for msg in sent.into_inner().unwrap() {
        s.apply(msg, now);
    }
    assert!(matches!(&s.run, Run::Failed { error, .. } if error == "it was stopped"), "{:?}", s.run);
}

#[test]
fn closing_the_window_gives_up_the_search_for_a_drafter() {
    let (mut s, jobs, now) = app();
    s.find_drafter("A");
    jobs.take();
    assert!(!s.close_requested(), "it closes once the engine is gone");
    assert!(s.dialog.is_none() && matches!(&jobs.take()[..], [Job::Halt]));
    assert_eq!(s.apply(Msg::Stopped(stopped()), now), Next::Quit);
}

#[test]
fn a_running_model_has_to_stop_before_drafters_are_measured() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    jobs.take();
    s.find_drafter("A");
    assert!(jobs.is_empty() && matches!(s.run, Run::Running { .. }));
}

#[test]
fn remove_is_among_the_options_of_the_model_and_closes_them() {
    let (mut s, jobs, _) = app();
    s.toggle_options();
    let mut rt = window(s);
    rt.click("remove:A");
    assert!(matches!(&jobs.take()[..], [Job::Remove { model, delete_files: false }] if model == "A"));
    assert_eq!(rt.state.over, Over::Nothing);
}

#[test]
fn a_running_model_shows_speed_context_and_address() {
    let (s, _) = scene("running");
    let rt = window(s);
    assert_shows(&rt, "Running for 12 min");
    assert_shows(&rt, "40.3");
    assert_shows(&rt, "3,120 of 65,536");
    assert_shows(&rt, "http://127.0.0.1:9931/v1");
}

#[test]
fn copy_puts_the_address_on_the_clipboard() {
    let (s, _) = scene("running");
    let mut rt = window(s);
    rt.click("copy-url");
    let copied = rt.take_copy_request().expect("something was copied");
    assert_eq!(copied.content().text(), "http://127.0.0.1:9931/v1");
}

#[test]
fn the_strip_blocks_are_as_wide_as_their_share() {
    let (mut s, _, now) = app();
    let mut snap = snapshot(Some("A"));
    snap.gpu = Some(card(15146));
    if let Some(state) = &mut snap.running {
        state.report = None;
    }
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    // other 1057, model 14089, free 1234 of 16380
    let rt = window(s);
    let share = rect(&rt, "seg:model")[2] / rect(&rt, "strip")[2];
    assert!((share - 14089.0 / 16380.0).abs() < 0.01, "{share}");
    assert_shows(&rt, "1.2 GB free");
    assert_shows(&rt, "of 16.0 GB");
}

#[test]
fn the_memory_band_names_every_part_of_a_running_model() {
    let (s, _) = scene("running");
    let rt = window(s);
    for label in ["Other programs", "Model", "9.2 GB", "Context", "Drafter", "Working memory", "1.3 GB free"] {
        assert_shows(&rt, label);
    }
    assert_shows(&rt, "Nothing spilled into system RAM");
    assert!(rt.find("seg:forecast").is_none(), "what runs is measured, not foretold");
}

#[test]
fn a_model_that_never_ran_shows_an_estimate_and_then_what_it_took() {
    let (s, _, now) = app();
    let mut rt = window(s);
    // 12.5 and 1.5 billion bytes, and 512 MiB of working memory for each
    let mib = (12_500_000_000_u64 >> 20) + (1_500_000_000 >> 20) + 1024;
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast { mib, estimate: true, grows: false, ram_mib: 0, ram_grows: false })
    );
    assert_shows(&rt, "(estimate)");
    let share = rect(&rt, "seg:forecast")[2] / rect(&rt, "strip")[2];
    assert!((share - mib as f32 / 16380.0).abs() < 0.01, "{share}");

    running(&mut rt.state, "A", now);
    assert_eq!(rt.state.next_forecast(), None);
    rt.state.press_stop();
    rt.state.apply(Msg::Stopped(stopped()), now);
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast { mib: 14089, estimate: false, grows: false, ram_mib: 0, ram_grows: false })
    );
    // without its drafter it takes something else, which is not known yet
    rt.state.models[0].drafter = None;
    assert!(rt.state.next_forecast().is_some_and(|f| f.estimate));
}

#[test]
fn a_model_that_needs_more_than_is_free_says_so_and_stays_inside_the_bar() {
    let (mut s, _, _) = app();
    s.gpu = Some(card(9000));
    let rt = window(s);
    assert_shows(&rt, "GB more than is free");
    let (block, strip) = (rect(&rt, "seg:forecast"), rect(&rt, "strip"));
    assert!(block[0] + block[2] <= strip[0] + strip[2] + 0.5);
}

#[test]
fn start_on_another_model_asks_before_it_stops_the_running_one() {
    let (s, jobs) = scene("other-running");
    let mut rt = window(s);
    assert_shows(&rt, "Only one model runs at a time.");
    rt.click("start:gemma-3-4b-it-Q4_K_M");
    assert!(jobs.is_empty());
    assert!(matches!(rt.state.dialog, Some(Dialog::Switch { .. })));
}

#[test]
fn without_a_gpu_reading_the_strip_says_so_and_start_stays_enabled() {
    let (mut s, jobs, _) = app();
    s.gpu = None;
    let mut rt = window(s);
    assert_shows(&rt, "GPU memory cannot be read yet");
    assert!(!is_disabled(&rt, "start:A"));
    rt.click("start:A");
    assert_eq!(jobs.starts(), ["A"]);
}

#[test]
fn a_missing_file_says_so_and_cannot_be_started() {
    let (s, jobs) = scene("missing");
    let missing = s.models.iter().find(|m| m.missing).expect("the scene has a missing file").name.clone();
    let mut rt = window(s);
    assert_shows(&rt, "File missing");
    let start = format!("start:{missing}");
    assert!(is_disabled(&rt, &start));
    rt.click(&start);
    assert!(jobs.is_empty());
}

#[test]
fn a_dropped_gguf_becomes_an_add_job_and_other_files_do_not() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.drop_files(vec![PathBuf::from("/m/notes.txt")], Some((450.0, 300.0)));
    rt.frame(1.0 / 60.0);
    assert!(jobs.is_empty());
    rt.drop_files(vec![PathBuf::from("/m/Zoé/My Models/x.GGUF")], Some((450.0, 300.0)));
    rt.frame(1.0 / 60.0);
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/Zoé/My Models/x.GGUF")));
}

#[test]
fn the_file_dialog_answer_becomes_an_add_job() {
    let (mut s, jobs, _) = app();
    s.open_add();
    let mut rt = window(s);
    rt.click("add-file");
    let (_, options) = rt.file_dialog().expect("the file dialog is open");
    assert_eq!(options.filters, [("GGUF model".to_string(), vec!["gguf".to_string()])]);
    rt.resolve_file_dialog(Some("/m/new.gguf".into())).unwrap();
    rt.frame(1.0 / 60.0);
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/new.gguf")));
}

#[test]
fn the_close_question_buttons_reach_the_state() {
    let (s, _) = scene("close");
    let mut rt = window(s);
    assert_shows(&rt, "A model is running");
    rt.click("dialog:close:keep");
    assert!(rt.state.in_tray && rt.state.dialog.is_none());

    let (s, jobs) = scene("close");
    let mut rt = window(s);
    rt.click("dialog:close:stop");
    assert!(matches!(jobs.take()[..], [Job::Stop]));
}

#[test]
fn the_switch_question_stops_the_running_model() {
    let (s, jobs) = scene("switch");
    let mut rt = window(s);
    rt.click("dialog:switch:ok");
    assert!(matches!(jobs.take()[..], [Job::Stop]) && rt.state.dialog.is_none());
}

#[test]
fn a_failed_model_offers_both_ways_to_start_again() {
    let (s, jobs) = scene("failed");
    let mut rt = window(s);
    assert_shows(&rt, "The engine stopped: ");
    rt.click("retry-no-draft");
    assert!(matches!(&jobs.take()[..], [Job::Start { without_draft: true, .. }]));
    let (s, jobs) = scene("failed");
    let mut rt = window(s);
    rt.click("retry");
    assert!(matches!(&jobs.take()[..], [Job::Start { without_draft: false, .. }]));
}

#[test]
fn the_overflow_banner_stops_the_model() {
    let (s, jobs) = scene("overflow");
    let mut rt = window(s);
    assert_shows(&rt, "0.6 GB of the model overflowed into system RAM. It will be slow and the PC may stutter.");
    rt.click("overflow:stop");
    assert!(matches!(jobs.take()[..], [Job::Stop]));
}

#[test]
fn removing_a_model_says_the_file_stays() {
    let (mut s, jobs, _) = app();
    s.remove("B");
    assert!(matches!(&jobs.take()[..], [Job::Remove { model, delete_files: false }] if model == "B"));
    assert_eq!(s.notice.as_deref(), Some("Removed. The file stays on disk."));
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn inside_the_smallest_window(r: [f32; 4]) -> bool {
    r[0] >= -0.5 && r[1] >= -0.5 && r[0] + r[2] <= SMALLEST.0 + 0.5 && r[1] + r[3] <= SMALLEST.1 + 0.5
}

#[test]
fn a_running_model_fits_the_smallest_window() {
    let (s, _) = scene("running");
    let rt = window_of(s, SMALLEST);
    let first = ["status", "stop", "speed", "context", "address", "copy-url", "strip", "engine"];
    for (i, key) in first.iter().enumerate() {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key} leaves the window");
        for other in &first[i + 1..] {
            assert!(!overlap(rect(&rt, key), rect(&rt, other)), "{key} is over {other}");
        }
    }
    let cut: Vec<String> = rt.elements().into_iter().filter(|e| e.text_cut).filter_map(|e| e.text).collect();
    assert!(cut.is_empty(), "{cut:?}");
    // the version stands beside the name, not in it
    assert!(!texts(&rt).iter().any(|t| t == "Muse-Glimmer-1.5-30B-Uncensored-IQ3_S"));
    assert_shows(&rt, "IQ3_S");
}

#[test]
fn a_download_fits_the_smallest_window_beside_start() {
    let (s, _) = scene("downloading");
    let rt = window_of(s, SMALLEST);
    let keys = [&format!("start:{}", rt.state.selected().unwrap()), "transfer", "strip"];
    for (i, key) in keys.iter().enumerate() {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key}");
        for other in &keys[i + 1..] {
            assert!(!overlap(rect(&rt, key), rect(&rt, other)), "{key} is over {other}");
        }
    }
}

#[test]
fn every_scene_draws_in_both_themes_and_sizes() {
    for (name, _) in scenes::ALL {
        for dark in [true, false] {
            for size in [WINDOW, SMALLEST] {
                let (s, _) = scene(name);
                let mut rt = Runtime::new(s, view::root, size, Env::new(dark, 1.0));
                rt.frame(0.0);
                assert!(["strip", "add", "settings"].iter().any(|key| rt.find(key).is_some()), "{name}");
            }
        }
    }
    assert_eq!(scenes::ALL.len(), 40);
}

#[test]
fn a_tick_is_due_every_two_seconds_only() {
    let last = Instant::now();
    assert!(super::tick_due(None, last));
    assert!(!super::tick_due(Some(last), last + Duration::from_millis(1900)));
    assert!(super::tick_due(Some(last), last + Duration::from_secs(2)));
}

// ---- the Add page

const REPO: &str = "owner/Muse-GGUF";

fn file(path: &str, mib: u64) -> RepoFile {
    RepoFile { path: path.into(), size: mib << 20, sha256: None }
}

/// Three versions for a 16 GB card: too big, fitting alone, fitting with the drafter.
fn offered() -> Vec<Version> {
    [("Q8_0", 24 * 1024), ("Q4_K_M", 12_800), ("IQ3_S", 11 * 1024)]
        .map(|(label, mib)| Version {
            label: label.into(),
            files: vec![file(&format!("Muse-{label}.gguf"), mib)],
            images: Some(file("mmproj-Muse.gguf", 1024)),
            drafter: Some(file("dflash-Muse.gguf", 1536)),
            experts: false,
            table: 0,
        })
        .into()
}

/// A window whose Add page lists the versions of REPO.
fn listed(link: &str) -> (AppState, Jobs, Instant) {
    let (mut s, jobs, now) = app();
    s.show_page(Page::Add);
    s.link = rune::TextEdit::new(link);
    s.look_up();
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    (s, jobs, now)
}

fn chosen(s: &AppState) -> &str {
    match &s.listing {
        Listing::Ready(offer) => &offer.version().unwrap().label,
        other => panic!("no versions: {other:?}"),
    }
}

#[test]
fn a_pasted_model_lists_its_versions_with_the_best_fit_chosen() {
    let (s, _, _) = listed(REPO);
    assert_eq!(chosen(&s), "IQ3_S");
    let fits: Vec<_> = offered().iter().map(|v| s.fit_of(v).unwrap()).collect();
    assert_eq!(fits, [Fit::TooBig, Fit::Fits, Fit::WithDrafter]);
}

#[test]
fn a_link_to_one_file_chooses_its_version() {
    let (s, _, _) = listed("https://huggingface.co/owner/Muse-GGUF/blob/main/Muse-Q8_0.gguf");
    assert_eq!(chosen(&s), "Q8_0");
}

#[test]
fn an_engine_that_has_to_come_first_shows_how_far_it_is() {
    let (mut s, _, now) = app();
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.show_page(Page::Add);
    let sent = Mutex::new(Vec::new());
    run_job(&FakeCore::default(), Job::List { repo: REPO.into() }, &|msg| sent.lock().unwrap().push(msg));
    s.apply(sent.into_inner().unwrap().remove(0), now);
    assert_shows(&window(s), "Fetching the engine first, to see what fits your card: 43%");
}

#[test]
fn an_answer_about_an_earlier_question_is_ignored() {
    let (mut s, _, now) = app();
    s.link = rune::TextEdit::new("owner/second");
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    assert!(matches!(&s.listing, Listing::Loading { repo, .. } if repo == "owner/second"));
    s.apply(Msg::Listed { repo: "owner/second".into(), found: Err("it does not exist".into()) }, now);
    assert_eq!(s.listing, Listing::Failed("it does not exist".into()));
}

#[test]
fn text_that_is_no_model_is_refused_without_a_request() {
    let (mut s, jobs, _) = app();
    s.link = rune::TextEdit::new("https://example.com/a/b");
    s.look_up();
    assert!(matches!(s.listing, Listing::Failed(_)) && jobs.is_empty());
}

#[test]
fn an_unreadable_card_counts_two_gigabytes_for_others_and_judges_nothing() {
    let (mut s, _, _) = app();
    s.gpu = None;
    assert_eq!((s.others_mib(), s.card_free_mib(), s.best_of(&offered())), (2048, None, None));
}

#[test]
fn a_model_link_on_the_clipboard_is_looked_up_at_once_and_nothing_else_is() {
    let (mut s, jobs, now) = app();
    s.open_add();
    for other in ["", "owner/name", "https://example.com/a/b", "a password"] {
        assert!(!s.clipboard_read(other), "{other}");
    }
    assert!(jobs.is_empty());
    let link = " https://huggingface.co/owner/Muse-GGUF\n";
    assert!(s.clipboard_read(link) && s.copied);
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    s.choose_version(1);
    assert!(s.clipboard_read(link) && jobs.is_empty(), "the versions are there already");
    assert_eq!(chosen(&s), "Q4_K_M");
    s.change_model();
    assert!(s.listing == Listing::Empty && !s.copied);
}

#[test]
fn back_goes_one_step_from_the_versions_to_the_paste_box_and_then_to_the_first_page() {
    let (mut s, _, now) = app();
    s.open_add();
    s.clipboard_read("https://huggingface.co/owner/Muse-GGUF");
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    let mut rt = window(s);
    rt.click("page:back");
    assert!(rt.state.page == Page::Add && rt.state.listing == Listing::Empty);
    rt.frame(1.0);
    rt.click("page:back");
    assert_eq!(rt.state.page, Page::Home);
}

#[test]
fn a_download_takes_the_ticked_companions_and_only_one_runs() {
    let (mut s, jobs, _) = listed(REPO);
    s.toggle_drafter();
    s.press_download();
    s.press_download();
    let sent = jobs.take();
    let [Job::Download { what, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert!(what.version.images.is_some() && what.version.drafter.is_none());
    assert_eq!(what.version.label, "IQ3_S");
}

#[test]
fn progress_gives_speed_and_time_left() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    let total = s.transfer.as_ref().unwrap().total;
    let quarter = total / 4;
    s.apply(Msg::Transfer(Event::Progress { done: 0, total }), now);
    s.apply(Msg::Transfer(Event::Progress { done: quarter, total }), now + Duration::from_secs(4));
    let t = s.transfer.as_ref().unwrap();
    assert_eq!((t.done, t.speed, t.seconds_left()), (quarter, Some(quarter / 4), Some(12)));
}

#[test]
fn a_cancelled_download_resumes_where_it_stopped() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    let sent = jobs.take();
    let [Job::Download { what, cancel }] = &sent[..] else { panic!("{sent:?}") };
    s.apply(Msg::Transfer(Event::Progress { done: 1000, total: what.total() }), now);
    s.cancel_download();
    assert!(cancel.is_cancelled() && s.is_downloading());
    s.apply(Msg::Downloaded(Err("cancelled".into())), now);
    assert!(matches!(s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: None }));
    let mut snap = snapshot(None);
    snap.pending = Some((what.clone(), 1500));
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    assert_eq!(s.transfer.as_ref().unwrap().done, 1500, "the disk knows better than the last report");
    s.resume_download();
    assert_eq!(s.transfer.as_ref().unwrap().done, 1500);
    assert!(
        matches!(&jobs.take()[..], [Job::Download { what: again, cancel }] if again == what && !cancel.is_cancelled())
    );
}

#[test]
fn a_stopped_download_is_not_dropped_for_another_one() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    s.cancel_download();
    s.apply(Msg::Downloaded(Err("cancelled".into())), now);
    let first = s.transfer.as_ref().unwrap().what.clone();
    jobs.take();
    let Listing::Ready(offer) = &s.listing else { panic!("the versions are listed") };
    let other = (0..offer.versions.len()).find(|&i| i != offer.chosen).unwrap();
    s.choose_version(other);
    s.press_download();
    assert_eq!(s.transfer.as_ref().unwrap().what, first);
    assert!(jobs.is_empty() && s.notice.is_some());
}

#[test]
fn nothing_new_begins_while_ember_updates_itself() {
    let (mut s, jobs, now) = listed(REPO);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    jobs.take();
    s.press_start("A", false);
    s.press_download();
    assert!(jobs.is_empty() && matches!(s.run, Run::Idle) && s.notice.is_some());
}

#[test]
fn a_clipboard_link_does_not_replace_what_was_typed_since() {
    let (mut s, _, _) = app();
    s.open_add();
    assert!(s.clipboard_read("https://huggingface.co/owner/name"));
    s.change_model();
    s.link = TextEdit::new("other/model");
    s.clipboard_read("https://huggingface.co/owner/name");
    assert_eq!(s.link.text, "other/model");
}

#[test]
fn a_download_that_breaks_says_why_and_can_be_discarded() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    jobs.take();
    s.discard_download();
    assert!(s.is_downloading() && jobs.is_empty(), "a running one is not thrown away");
    s.apply(Msg::Downloaded(Err("the disk is full".into())), now);
    assert!(
        matches!(&s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: Some(e) } if e == "the disk is full")
    );
    s.discard_download();
    assert!(s.transfer.is_none() && matches!(&jobs.take()[..], [Job::Discard(_)]));
}

#[test]
fn a_finished_download_leads_to_the_page_of_its_model() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    s.show_page(Page::Home);
    s.apply(Msg::Downloaded(Ok("Muse-IQ3_S".into())), now);
    assert!(matches!(&s.transfer.as_ref().unwrap().phase, Phase::Done(n) if n == "Muse-IQ3_S"));
    assert!(s.close_requested(), "nothing is downloading any more");
    let mut rt = window(s);
    assert_shows(&rt, "Muse is downloaded.");
    rt.click_by_role("button", "Open");
    let s = &rt.state;
    assert!(s.transfer.is_none() && s.page == Page::Home && s.selected() == Some("Muse-IQ3_S"));
}

#[test]
fn download_leads_back_to_the_first_page_and_its_end_leaves_the_picked_model() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    assert_eq!(s.page, Page::Home);
    s.apply(Msg::Downloaded(Ok("Muse-IQ3_S".into())), now);
    assert_eq!(s.selected(), Some("A"), "Start does not change under the pointer");
    assert!(s.transfer.is_some(), "a toast offers to open it");
}

#[test]
fn a_download_left_over_from_last_time_is_offered_again() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.pending = Some((Pending { repo: REPO.into(), version: offered().remove(2) }, 77));
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    assert!(matches!(s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: None }));
    s.resume_download();
    assert!(matches!(&jobs.take()[..], [Job::Download { .. }]) && s.transfer.as_ref().unwrap().done == 77);
}

#[test]
fn closing_during_a_download_asks_and_quit_cancels_it() {
    let (mut s, jobs, _) = listed(REPO);
    s.press_download();
    let sent = jobs.take();
    assert!(!s.close_requested());
    assert_eq!(s.dialog, Some(Dialog::CloseWhileDownloading));
    s.dismiss_dialog();
    assert!(s.is_downloading());
    assert!(matches!(s.quit_download(), Next::Quit));
    assert!(matches!(&sent[..], [Job::Download { cancel, .. }] if cancel.is_cancelled()));
}

#[test]
fn removing_a_downloaded_model_asks_about_its_files() {
    for delete in [true, false] {
        let (mut s, jobs, _) = app();
        s.models[1].downloaded = true;
        s.remove("B");
        assert!(jobs.is_empty() && s.dialog == Some(Dialog::Remove { model: "B".into() }));
        s.confirm_remove(delete);
        assert!(
            matches!(&jobs.take()[..], [Job::Remove { model, delete_files }] if model == "B" && *delete_files == delete)
        );
    }
}

#[test]
fn download_jobs_report_progress_the_result_and_a_fresh_list() {
    let core = FakeCore::default();
    let what = Pending { repo: REPO.into(), version: offered().remove(2) };
    let msgs = run(&core, Job::Download { what: what.clone(), cancel: Cancel::default() });
    // the middle report came too soon after the first one
    assert!(
        matches!(&msgs[..], [
        Msg::Transfer(Event::Progress { .. }),
        Msg::Transfer(Event::Progress { done, total }),
        Msg::Downloaded(Ok(name)),
        Msg::Snapshot(_)
    ] if done == total && name == "New"),
        "{msgs:?}"
    );
    assert!(
        matches!(&run(&core, Job::List { repo: REPO.into() })[..], [Msg::FetchingFirst(_), Msg::Listed { found: Ok(v), .. }] if v.len() == 3)
    );
    assert!(
        matches!(&run(&core, Job::List { repo: "a/b".into() })[..], [Msg::FetchingFirst(_), Msg::Listed { found: Err(e), .. }] if e == "a/b does not exist")
    );
    assert!(matches!(run(&core, Job::Discard(what))[..], [Msg::Snapshot(_)]));
}

#[test]
fn removing_with_its_files_keeps_what_another_model_uses_and_what_ember_did_not_download() {
    let home = TempHome::new("delete");
    let first = home.model("models/owner--Muse", "Muse-Q4.gguf");
    let second = home.model("models/owner--Muse", "Muse-Q8.gguf");
    let shared = home.model("models/owner--Muse", "mmproj-Muse-F16.gguf");
    let own = home.model("elsewhere", "Mine.gguf");
    for path in [&first, &second, &own] {
        RealCore.add(path).unwrap();
    }
    crate::paths::Config::update(|c| c.models.iter_mut().for_each(|m| m.repo = Some(REPO.into()))).unwrap();
    RealCore.remove("Muse-Q4", true).unwrap();
    assert!(!first.exists() && second.exists() && shared.exists());
    RealCore.remove("Muse-Q8", true).unwrap();
    assert!(!second.exists() && !shared.exists() && !home.0.join("models/owner--Muse").exists());
    RealCore.remove("Mine", true).unwrap();
    assert!(own.exists());
}

#[test]
fn the_download_page_lists_marks_ticks_and_downloads() {
    let (s, jobs, _) = listed(REPO);
    let mut rt = window(s);
    for wanted in ["owner/Muse-GGUF", "Best fit", "leaves", "no drafter", "All 3", "13.5 GB to download"] {
        assert_shows(&rt, wanted);
    }
    assert!(rt.find("version:Q8_0").is_none(), "too big, so only under All");
    rt.click("show:all");
    rt.frame(0.5 / 60.0);
    assert_shows(&rt, "too big");
    assert!(rect(&rt, "version:IQ3_S")[1] < rect(&rt, "version:Q8_0")[1], "the best fit comes first");
    rt.click("with:images");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "12.5 GB to download");
    rt.click("download-start");
    assert!(matches!(&jobs.take()[..], [Job::Download { what, .. }] if what.version.images.is_none()));
}

#[test]
fn a_model_of_experts_bigger_than_the_card_is_offered_and_explained() {
    let mut rt = window_of(scene("versions-experts").0, SMALLEST);
    assert_shows(&rt, "good, uses RAM");
    assert!(rt.find("version:Q8_0").is_none(), "more than this PC has: only under All");
    rt.click("version:Q4_K_M");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Bigger than your GPU, but made for this: it should still be fast.");
    assert_shows(&rt, "of normal RAM.");
    // the same sizes of a model that is not made of experts
    let Listing::Ready(offer) = &mut rt.state.listing else { panic!("versions are listed") };
    offer.versions.iter_mut().for_each(|v| v.experts = false);
    offer.all = true;
    rt.invalidate();
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "Too big for the memory that is free right now.");
}

#[test]
fn the_main_screen_says_what_to_expect_of_a_model() {
    let mut rt = window_of(scene("idle-experts").0, SMALLEST);
    assert_shows(&rt, "of normal RAM. It should still be fast");
    let mut says = |words: &str, change: &dyn Fn(&mut AppState)| {
        change(&mut rt.state);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        assert_shows(&rt, words);
    };
    says("Last time: 4 tok/s, slow. A smaller version will be faster.", &|s| s.models[1].last_tps = Some(4.0));
    says("Close other programs or pick a smaller version.", &|s| {
        s.models[1].last_tps = None;
        s.ram.free_mib = 6 << 10;
    });
    says("Normal RAM is no help: this kind of model would be very slow there.", &|s| {
        s.models[1].experts = false;
        s.ram.free_mib = 20 << 10;
    });
}

#[test]
fn the_speed_of_an_answer_is_kept_and_said_in_words() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    jobs.take();
    let answered = |tps| Msg::Reading(Box::new(Reading { answered_tps: Some(tps), ..reading(Some("A"), None, None) }));
    s.apply(answered(50.0), now);
    assert!(matches!(&jobs.take()[..], [Job::RememberSpeed { model, tps: 50.0 }] if model == "A"));
    s.apply(answered(52.0), now);
    assert!(jobs.take().is_empty(), "about the same");
    s.apply(answered(14.0), now);
    assert_eq!(jobs.take().len(), 1);
    // B was started from the command line: its speed is not A's
    let mut other = reading(Some("B"), None, None);
    other.answered_tps = Some(90.0);
    other.running.as_mut().unwrap().pid += 1;
    s.apply(Msg::Reading(Box::new(other)), now);
    assert!(!jobs.take().iter().any(|job| matches!(job, Job::RememberSpeed { .. })));
    assert_eq!(s.models[0].last_tps, Some(14.0));
    assert_eq!([24.6, 14.0, 7.4].map(Pace::of), [Pace::Fast, Pace::Usable, Pace::Slow]);
}

#[test]
fn versions_that_fit_come_first_and_too_big_ones_last() {
    let (s, _) = scene("versions-drafter");
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    let order: Vec<&str> =
        s.version_order(&offer.versions).into_iter().map(|i| offer.versions[i].label.as_str()).collect();
    assert_eq!(order, ["IQ3_S", "IQ4_XS", "Q3_K_M", "IQ3_XXS", "IQ2_M", "Q8_0", "Q6_K", "Q4_K_M"]);
}

/// The owner's PC on 2026-12-24: 2.5 GB held by other programs, and 20 versions to choose from.
fn versions_beside_busy_programs() -> AppState {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.gpu = Some(Gpu { name: "RTX 4080 SUPER".into(), total_mib: 16380, used_mib: 2590, driver: "591.44".into() });
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    let sizes = [("Q4_K_M", 16_180), ("Q3_K_M", 13_005), ("IQ3_S", 11_944), ("IQ3_XXS", 10_650)];
    let small = (0..16).map(|i| (format!("IQ2_{i}"), 9_400 - i * 100));
    let versions = sizes.map(|(label, mib)| (label.to_string(), mib)).into_iter().chain(small);
    let versions = versions.map(|(label, mib)| Version {
        files: vec![file(&format!("Muse-{label}.gguf"), mib)],
        label,
        images: Some(file("mmproj-Muse.gguf", 3671)),
        drafter: Some(file("dflash-Muse.gguf", 1501)),
        experts: false,
        table: 0,
    });
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(versions.collect()) }, now);
    s
}

#[test]
fn a_version_that_only_fits_alone_is_chosen_without_its_drafter() {
    let mut rt = window(versions_beside_busy_programs());
    assert_eq!(chosen(&rt.state), "IQ3_XXS");
    rt.click("version:Q3_K_M");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Leaves 0.3 GB free of 16.0 GB.");
    assert_shows(&rt, "Without the drafter: there is no safe room for both.");
    rt.click("with:drafter");
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "That is 1.7 GB more than your card has free. It fits without the drafter.");
    rt.click("version:IQ3_XXS");
    rt.frame(3.0 / 60.0);
    let Listing::Ready(offer) = &rt.state.listing else { panic!("versions are listed") };
    assert!(offer.drafter, "back on where it fits");
}

/// A card of 8 GB: the small versions of a model of experts run with normal RAM, and one that is
/// too big says how much RAM it is about.
#[test]
fn a_small_card_offers_what_runs_with_ram_and_says_how_much_is_missing() {
    let rt = window(scene("versions-small-card").0);
    let Listing::Ready(offer) = &rt.state.listing else { panic!("versions are listed") };
    let room = rt.state.room().unwrap();
    let fits = |label: &str| crate::hf::fit(offer.versions.iter().find(|v| v.label == label).unwrap(), &room);
    assert_eq!((fits("IQ2_XXS"), fits("IQ2_XS"), fits("IQ3_S")), (Fit::Shared, Fit::Shared, Fit::TooBig));
    let best = rt.state.best_of(&offer.versions).map(|i| offer.versions[i].label.as_str());
    assert_eq!(best, Some("IQ2_XS"), "the largest that runs well");
    let wanted = "of free normal RAM, and you have 15.6 GB. Close other programs or pick a smaller version.";
    assert!(
        rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.ends_with(wanted))),
        "the reason is not shown"
    );
}

/// The owner's PC, later the same day: a little less room, and `Q2_K` was called the best fit.
#[test]
fn the_best_fit_is_not_a_much_smaller_version_for_the_sake_of_the_drafter() {
    let mut s = versions_beside_busy_programs();
    let mut offered = match &s.listing {
        Listing::Ready(offer) => offer.versions.clone(),
        other => panic!("no versions: {other:?}"),
    };
    offered[4].files[0].size = 10_240 << 20;
    s.gpu.as_mut().unwrap().used_mib = 2830;
    let best = s.best_of(&offered).unwrap();
    assert_eq!((offered[best].label.as_str(), s.takes_drafter(&offered[best])), ("IQ3_S", false));
    assert!(s.takes_drafter(&offered[4]), "a smaller one has room for it");
}

#[test]
fn the_versions_switch_shows_its_words_whole_with_twenty_versions() {
    let rt = window_of(versions_beside_busy_programs(), SMALLEST);
    for words in ["Runs well", "All 20"] {
        let cut = rt.elements().iter().filter(|e| e.text.as_deref() == Some(words)).any(|e| e.text_cut);
        assert_shows(&rt, words);
        assert!(!cut, "{words}");
    }
}

#[test]
fn the_choice_stays_in_reach_in_the_smallest_window() {
    let (s, _) = scene("versions-drafter");
    let mut rt = window_of(s, SMALLEST);
    for key in ["with:images", "with:drafter", "version-bar", "leaves", "download-start", "change-model"] {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key}");
    }
    assert_shows(&rt, "16.7 GB to download");
    assert_shows(&rt, "Leaves 1.0 GB free of 16.0 GB.");
    rt.click("with:drafter");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Leaves 2.9 GB free of 16.0 GB.");
}

#[test]
fn hiding_the_versions_that_are_too_big_never_hides_the_chosen_one() {
    let (mut s, _, _) = listed("https://huggingface.co/owner/Muse-GGUF/blob/main/Muse-Q8_0.gguf");
    assert!(matches!(&s.listing, Listing::Ready(offer) if offer.all), "the linked file is too big");
    s.show_all_versions(false);
    assert_eq!(chosen(&s), "IQ3_S");
    s.show_all_versions(true);
    assert_eq!(chosen(&s), "IQ3_S");
}

#[test]
fn a_second_download_waits_for_the_first() {
    let (mut s, _) = scene("downloading");
    s.show_page(Page::Add);
    let rt = window(s);
    assert!(is_disabled(&rt, "download-start"));
    assert_shows(&rt, "Another download is running");
}

#[test]
fn a_notice_never_covers_a_button() {
    let start = "start:Muse-Glimmer-1.5-30B-Uncensored-IQ3_S";
    let screens: [(&str, &[&str]); 3] = [
        ("versions-drafter", &["download-start", "with:images"]),
        ("downloading", &[start, "transfer:cancel"]),
        ("running", &["stop", "copy-url"]),
    ];
    for size in [WINDOW, SMALLEST] {
        for (name, keys) in screens {
            let (mut s, _) = scene(name);
            s.say("Stopped. 13.8 GB of GPU memory is free again.".into());
            let rt = window_of(s, size);
            for key in keys {
                assert!(!overlap(rect(&rt, "notice"), rect(&rt, key)), "{name}: {key}");
            }
        }
    }
}

#[test]
fn pasting_a_name_asks_for_its_versions_at_once_and_other_text_waits() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:add");
    rt.frame(1.0 / 60.0);
    rt.frame(2.0 / 60.0);
    rt.paste("owner/");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.link.text, "owner/");
    assert!(jobs.is_empty() && rt.state.listing == Listing::Empty);
    rt.paste(" owner/Muse-GGUF\n");
    rt.frame(4.0 / 60.0);
    assert_eq!(rt.state.link.text, "owner/Muse-GGUF");
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO), "{:?}", rt.state.listing);
}

#[test]
fn the_download_shows_under_start_and_cancels() {
    let (s, _) = scene("downloading");
    let mut rt = window(s);
    assert_shows(&rt, "Q8_0 · 3.8 of 12.4 GB · 48.3 MB/s · 4 min left");
    rt.click("transfer:cancel");
    assert!(matches!(rt.state.transfer.as_ref().unwrap().phase, Phase::Cancelling));
}

#[test]
fn small_files_are_shown_in_megabytes() {
    let mut small = offered();
    small.truncate(1);
    small[0].files[0].size = 84 << 20;
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(small) }, now);
    assert_shows(&window(s), "84 MB");
}

#[test]
fn a_model_that_cannot_be_listed_says_why() {
    let (s, _) = scene("download-error");
    assert_shows(&window(s), "has no GGUF model files");
}

/// Answers the window's one question about the clipboard. Focus changes and answers arrive with
/// the next frame, at `now` and after it.
#[track_caller]
fn hold_on_the_clipboard(rt: &mut Runtime<AppState>, text: &str, now: f64) {
    rt.frame(now);
    let asked = rt.take_clipboard_read_requests();
    let [request] = &asked[..] else { panic!("{} questions about the clipboard", asked.len()) };
    assert!(rt.complete_clipboard_read(request.id, rune::ClipboardContent::from(text.to_string())));
    rt.frame(now + 0.1);
}

fn leave_and_come_back(rt: &mut Runtime<AppState>, now: f64) {
    rt.window_focus(false);
    rt.frame(now);
    rt.window_focus(true);
}

#[test]
fn a_link_copied_in_the_browser_is_picked_up_when_the_window_comes_back() {
    let link = "https://huggingface.co/owner/Muse-GGUF";
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:add");
    hold_on_the_clipboard(&mut rt, "a password", 1.0);
    assert!(jobs.is_empty() && rt.state.listing == Listing::Empty);
    leave_and_come_back(&mut rt, 2.0);
    hold_on_the_clipboard(&mut rt, link, 3.0);
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    // "Change", and back with the same link still copied: it is not looked up again by itself
    rt.state.change_model();
    leave_and_come_back(&mut rt, 4.0);
    hold_on_the_clipboard(&mut rt, link, 5.0);
    assert!(jobs.is_empty());
    // but "Add a model" pressed anew starts from the clipboard
    rt.state.show_page(Page::Home);
    rt.frame(6.0);
    rt.click("page:add");
    hold_on_the_clipboard(&mut rt, link, 7.0);
    assert_eq!(jobs.take().len(), 1);
}

// ---- the settings page, and what a model follows

#[test]
fn a_model_follows_the_defaults_until_it_has_a_choice_of_its_own() {
    let home = TempHome::new("defaults");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let shown = || RealCore.snapshot().unwrap().models.remove(0);
    let started = || crate::models::resolve(&mut crate::paths::Config::load().unwrap(), None).unwrap();
    assert!(shown().drafter.is_some() && started().draft.is_some());

    let defaults = Defaults { ctx: Some(4096), images: true, drafter: false, engine: Choice::Llama };
    let prefs = Prefs { defaults, vram_cap_mib: Some(8192), safety_mib: 1024, auto_update: true, ..Prefs::default() };
    RealCore.set_prefs(&prefs).unwrap();
    let prefs = RealCore.snapshot().unwrap().prefs;
    assert_eq!((prefs.vram_cap_mib, prefs.safety_mib, prefs.auto_update), (Some(8192), 1024, true));
    assert_eq!((shown().ctx, shown().own.ctx, shown().drafter, shown().own.drafter), (Some(4096), false, None, false));
    assert_eq!((started().ctx, started().draft), (Some(4096), None));

    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(true))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(Some(AUTO_CTX))).unwrap();
    assert!(shown().drafter.is_some() && shown().own.drafter && started().draft.is_some());
    assert_eq!((shown().ctx, shown().own.ctx, started().ctx), (None, true, None));

    // added again, as after a second download: what was chosen stays
    RealCore.add(&file).unwrap();
    assert!(shown().own.ctx && shown().own.drafter);
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(None)).unwrap();
    assert_eq!((shown().ctx, shown().own.ctx), (Some(4096), false));
}

#[test]
fn a_start_that_names_the_drafter_uses_it_although_it_is_off() {
    let home = TempHome::new("named");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    let off = || crate::models::resolve(&mut crate::paths::Config::load().unwrap(), None).unwrap();
    let plain = crate::run::StartRequest::default();
    assert!(plain.with_what_it_names(off()).draft.is_none());
    let named = crate::run::StartRequest { spec: Some(Spec::Draft), ..plain };
    assert!(named.with_what_it_names(off()).draft.is_some());
}

/// `ember add model.gguf --draft file`, which the start with `--spec draft` recommends.
#[test]
fn a_drafter_that_is_asked_for_is_switched_on() {
    let home = TempHome::new("asked-for");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    let drafter = home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let add = |drafter: Option<PathBuf>| {
        let mut cfg = crate::paths::Config::load().unwrap();
        crate::models::add(&mut cfg, &file, None, None, drafter, None).unwrap().drafter
    };
    assert_eq!(add(Some(drafter.clone())), None, "the default does it");
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    assert_eq!(add(None), Some(false));
    assert_eq!(add(Some(drafter.clone())), Some(true));
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
    let defaults = Defaults { drafter: false, ..Defaults::default() };
    RealCore.set_prefs(&Prefs { defaults, ..Prefs::default() }).unwrap();
    assert_eq!(add(Some(drafter)), Some(true), "the default is off");
}

#[test]
fn what_was_switched_off_before_there_were_defaults_stays_off() {
    let home = TempHome::new("old-config");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    home.model("models", "mmproj-Muse-Glimmer-F16.gguf");
    RealCore.add(&file).unwrap();
    // as ember up to 0.2.0-alpha.15 wrote it, with the drafter off
    let path = crate::paths::config_file();
    let mut old: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("settled");
    old["models"][0]["draft"] = serde_json::Value::Null;
    std::fs::write(&path, old.to_string()).unwrap();
    crate::models::settle_old().unwrap();
    let m = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!((m.drafter, m.own.drafter), (None, true));
    assert!(m.images.is_some() && !m.own.images);
    // once only: a later choice is not undone
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
    crate::models::settle_old().unwrap();
    assert!(RealCore.snapshot().unwrap().models[0].drafter.is_some());
}

#[test]
fn the_settings_page_changes_what_counts_for_all_models() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:settings");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Defaults for all models");
    assert_shows(&rt, env!("CARGO_PKG_VERSION"));
    rt.click("default-drafter");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if !p.defaults.drafter && p.defaults.images));
    rt.click("auto-update");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.auto_update));
    rt.click("default-ctx:2");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.ctx == Some(32_768)));
    rt.click("default-ctx:0");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.ctx.is_none()));
    // while the slider moves nothing is written
    rt.state.change_prefs(|p| p.vram_cap_mib = Some(8192), false);
    assert!(jobs.is_empty());
    rt.state.change_prefs(|p| p.vram_cap_mib = Some(8192), true);
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.vram_cap_mib == Some(8192)));
    rt.state.prefs.models_dir = std::env::temp_dir();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    rt.click("open-models");
    assert_eq!(rt.take_path_requests().len(), 1);
    rt.click("update-engine:llama-server");
    rt.click("check-update");
    assert!(matches!(&jobs.take()[..], [Job::LookForEngine(Kind::Llama), Job::LookForUpdate]));
}

/// The owner on 2026-12-30: "The engine part still shows update even tho it was just updated".
#[test]
fn an_engine_update_is_offered_only_while_there_is_a_newer_one() {
    let (mut s, jobs, now) = app();
    s.llama.name = Some("b1-cuda".into());
    let mut rt = window(s);
    let show = |rt: &mut Runtime<AppState>, page, msg| {
        rt.state.show_page(page);
        rt.state.apply(msg, now);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    };
    let newer = |due| Msg::EngineLooked(Kind::Llama, Ok(Some(Newer { tag: "b2".into(), due })));
    // most days there is a newer build: only the settings say so, until the one in use is old
    show(&mut rt, Page::Home, newer(false));
    assert!(rt.find("update-engine").is_none());
    show(&mut rt, Page::Settings, newer(false));
    assert_shows(&rt, "Update to b2");
    show(&mut rt, Page::Home, newer(true));
    rt.click("update-engine");
    rt.state.update_engine(Kind::Llama);
    assert!(matches!(&jobs.take()[..], [Job::UpdateEngine(Kind::Llama)]));
    show(&mut rt, Page::Home, Msg::FetchingEngine(Kind::Llama, Event::Progress { done: 1, total: 2 }));
    assert_shows(&rt, "Updating llama.cpp, 50%");
    // a look that ends meanwhile changes nothing
    show(&mut rt, Page::Settings, newer(true));
    assert_shows(&rt, "Updating, 50%");
    show(&mut rt, Page::Settings, Msg::EngineUpdated(Kind::Llama, Err("offline".into())));
    assert_shows(&rt, "Update to b2");
    rt.state.llama.name = Some("b2-cuda".into());
    show(&mut rt, Page::Settings, Msg::EngineUpdated(Kind::Llama, Ok("b2-cuda".into())));
    assert_shows(&rt, "b2, the newest");
    assert_shows(&rt, "Check for updates");
}

#[test]
fn ember_looks_for_updates_every_few_hours_but_not_while_it_updates_itself() {
    let (mut s, jobs, now) = app();
    let hours = |n| Some(now + Duration::from_hours(n));
    assert!(super::look_due(None, now) && !super::look_due(Some(now), hours(5).unwrap()));
    assert!(super::look_due(Some(now), hours(6).unwrap()));
    s.look_for_updates();
    assert!(matches!(
        &jobs.take()[..],
        [Job::LookForUpdate, Job::LookForEngine(Kind::Llama), Job::LookForEngine(Kind::Flyx)]
    ));
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    jobs.take();
    s.look_for_updates();
    assert!(matches!(&jobs.take()[..], [Job::LookForEngine(_), Job::LookForEngine(_)]));
}

#[test]
fn only_a_look_that_was_asked_for_says_that_there_is_nothing_newer() {
    let (mut s, _, now) = app();
    s.apply(Msg::Looked(Err("offline".into())), now);
    s.apply(Msg::Looked(Ok(None)), now);
    assert_eq!(s.notice, None, "ember looked by itself");
    s.press_look_for_update();
    s.apply(Msg::Looked(Ok(None)), now);
    assert_eq!(s.notice.as_deref(), Some("ember is up to date."));
}

#[test]
fn a_model_with_no_room_cannot_be_started_and_the_window_says_why() {
    let (mut s, jobs, _) = app();
    let mut rt = window({
        // plenty of normal RAM, which an ordinary model cannot make use of
        s.ram.free_mib = 64_000;
        s.prefs.vram_cap_mib = Some(4 << 10);
        s
    });
    assert_shows(&rt, "Cannot start");
    assert!(is_disabled(&rt, "start:A"));
    rt.click("start:A");
    assert_eq!(jobs.starts(), Vec::<String>::new());
    assert_shows(&rt, "more than it may take");
    // also while another one runs, which is no reason for a grey button
    running(&mut rt.state, "B", Instant::now());
    rt.state.select("A");
    rt.state.prefs.vram_cap_mib = Some(4 << 10);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(is_disabled(&rt, "start:A"));
    assert_shows(&rt, "Cannot start");
    rt.state.run = Run::Idle;
    rt.state.gpu = Some(card(1057));
    // without the limit there is room
    rt.state.prefs.vram_cap_mib = None;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!is_disabled(&rt, "start:A"));
}

/// The owner on 2026-12-30: "I can still start even when I don't have enough vram".
#[test]
fn a_chosen_context_that_needs_more_than_is_free_cannot_be_started() {
    let (mut s, _, _) = app();
    let m = |ctx| ModelInfo { ctx, measured_mib: None, auto_ctx: None, ..info("A") };
    s.taken = vec![Taken { model: "A".into(), drafter: true, ctx: 65_536, mib: 14_800, context_mib: 1_000 }];
    assert_eq!(s.cannot_start(&m(Some(32_768))), None);
    let why = s.cannot_start(&m(Some(262_144))).unwrap();
    assert!(why.contains("256K and the drafter do not fit") && why.contains("GB are missing"), "{why}");
    // Auto gives way by itself, so nothing is said to be missing
    s.gpu = Some(card(2_500));
    s.taken[0].mib = 15_000;
    assert_eq!(s.cannot_start(&m(None)), None);
    let free = s.card_free_mib().unwrap();
    assert!(s.forecast(&m(None)).unwrap().mib < free);
}

#[test]
fn a_drafter_inside_a_model_has_its_switch_too() {
    let (mut s, jobs, _) = app();
    (s.models[0].drafter, s.models[0].found_drafter) = (None, None);
    s.models[0].built_in_drafter = Some(true);
    s.toggle_options();
    let mut rt = window(s);
    assert_shows(&rt, "Makes answers faster, comes inside this model");
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Drafter(Some(false)), .. }]));
}

#[test]
fn a_download_starts_from_the_defaults() {
    let (mut s, _, now) = app();
    s.prefs.defaults = Defaults { ctx: None, images: false, drafter: false, engine: Choice::Auto };
    s.show_page(Page::Add);
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    assert!(!offer.images && !offer.drafter);
    s.choose_version(2);
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    assert!(!offer.drafter, "it fits, and drafters are off");
}

#[test]
fn a_running_model_is_not_stopped_for_a_start_that_would_be_refused() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.ram.free_mib = 2_000;
    s.prefs.vram_cap_mib = Some(4 << 10);
    s.press_restart();
    assert!(jobs.is_empty() && matches!(s.run, Run::Running { .. }));
    let why = s.notice.unwrap();
    assert!(why.contains("keeps running") && why.contains("and your GPU has 4.0 GB for it"), "{why}");
}

#[test]
fn a_context_that_is_the_most_a_model_can_have_is_among_those_offered() {
    let mut m = info("A");
    m.max_ctx = Some(40_960);
    assert_eq!(AppState::contexts(&m), [8192, 16_384, 32_768, 40_960]);
    m.max_ctx = Some(1 << 20);
    assert_eq!(AppState::contexts(&m).last(), Some(&262_144));
}

/// FLYX runs on NVIDIA cards only, so not on a Mac.
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
mod second_engine {
    use super::*;

    fn with_driver(driver: &str) -> Gpu {
        Gpu { driver: driver.into(), ..card(1057) }
    }

    #[test]
    fn the_engine_is_chosen_for_all_models_and_for_one() {
        let (mut s, jobs, _) = app();
        s.gpu = Some(with_driver("591.44"));
        s.show_page(Page::Settings);
        let mut rt = window(s);
        rt.click("default-engine:2");
        assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.engine == Choice::Flyx));
        rt.state.show_page(Page::Home);
        rt.state.over = Over::Options;
        rt.state.models[0].race = Some((Kind::Flyx, "FLYX, 97 tok/s".into()));
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        rt.click("engine:1");
        assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Engine(Some(Choice::Llama)), .. }]));
        assert_shows(&rt, "Auto uses FLYX, 97 tok/s.");
        rt.click("compare-again");
        assert!(matches!(&jobs.take()[..], [Job::CompareAgain(model)] if model == "A"));
    }

    #[test]
    fn a_pc_that_cannot_run_flyx_shows_no_choice() {
        let (mut s, _, _) = app();
        s.gpu = Some(with_driver("572.16"));
        s.show_page(Page::Settings);
        let rt = window(s);
        assert!(rt.find("default-engine:0").is_none() && rt.find("update-engine:flyx").is_none());
    }

    /// The owner on 2026-12-30: "I don't see a place to update flix".
    #[test]
    fn a_newer_flyx_is_offered_by_itself_and_in_the_settings() {
        let (mut s, jobs, now) = app();
        s.gpu = Some(with_driver("591.44"));
        s.flyx.name = Some("flyx-0.4.3".into());
        let found = Some(Newer { tag: "v0.4.4".into(), due: true });
        s.apply(Msg::EngineLooked(Kind::Flyx, Ok(found)), now);
        let mut rt = window(s);
        assert_shows(&rt, "Update FLYX");
        rt.state.show_page(Page::Settings);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        assert_shows(&rt, "0.4.3");
        rt.click("update-engine:flyx");
        assert!(matches!(&jobs.take()[..], [Job::UpdateEngine(Kind::Flyx)]));
        rt.state.apply(Msg::EngineUpdated(Kind::Flyx, Ok("flyx-0.4.4".into())), now);
        assert_eq!(rt.state.notice.as_deref(), Some("Updated to FLYX 0.4.4."));
        assert_eq!(rt.state.llama.update, Update::Unknown);
    }

    #[test]
    fn the_shown_engine_is_the_one_the_model_runs_on() {
        let (mut s, _, _) = app();
        s.gpu = Some(with_driver("591.44"));
        s.flyx.name = Some("flyx-0.4.3".into());
        assert_eq!(s.shown_engine(), Some((Kind::Llama, "b13681")));
        s.models[0].race = Some((Kind::Flyx, String::new()));
        assert_eq!(s.shown_engine(), Some((Kind::Flyx, "flyx-0.4.3")));
        s.models[0].engine = Choice::Llama;
        assert_eq!(s.shown_engine(), Some((Kind::Llama, "b13681")));
    }
}

#[test]
fn a_comparison_can_be_skipped_and_the_start_goes_on() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let Some(Job::Start { cancel, .. }) = jobs.take().pop() else { panic!("no start") };
    s.skip_comparison();
    assert!(!cancel.is_cancelled(), "nothing is compared yet");
    s.apply(Msg::Event(Event::Step(Step::ComparingEngines { at: 2, of: 2 })), now);
    assert_eq!(s.shown_engine().map(|(kind, _)| kind), Some(Kind::Llama), "the one being timed");
    s.apply(Msg::Event(Event::Step(Step::ComparingEngines { at: 1, of: 2 })), now);
    assert_eq!(s.shown_engine().map(|(kind, _)| kind), Some(Kind::Flyx));
    let mut rt = window(s);
    assert_shows(&rt, "In use");
    rt.click("skip-comparison");
    assert!(cancel.take_skip() && !cancel.is_cancelled());
    assert!(matches!(rt.state.run, Run::Starting { .. }));
}

#[test]
fn normal_ram_has_a_bar_while_a_model_has_a_part_of_it_there() {
    let shows = |rt: &Runtime<AppState>, key: &str| rt.find(key).is_some();
    let show = |name| window(scene(name).0);
    let mut rt = show("idle-experts");
    assert!(shows(&rt, "ram:forecast"));
    assert_shows(&rt, "The model, about");
    let experts = rt.state.selected().unwrap().to_string();
    assert_eq!(rt.state.next_forecast().map(|f| f.ram_mib), Some(13_300), "what it took on FLYX before");
    rt.state.models[1].taken_ram_mib = None;
    let first = rt.state.next_forecast().unwrap();
    assert!(first.ram_grows && first.ram_mib < 13_300, "only the least is known before it ran");
    rt.click(&format!("start:{experts}"));
    assert!(shows(&rt, "ram-strip") && !shows(&rt, "ram:forecast"), "it stays while the model is loaded");

    let rt = show("running-experts");
    let share = rect(&rt, "ram:model")[2] / rect(&rt, "ram-strip")[2];
    assert!((share - 13_300.0 / 32_600.0).abs() < 0.01, "{share}");
    assert!(!shows(&show("running"), "ram-strip") && !shows(&show("idle"), "ram-strip"), "the card holds it whole");
}
