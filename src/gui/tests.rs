//! Headless tests of the window's logic: a fake core, a recorded job queue, no GPU, no network.

mod add;
mod files;
mod jobs;
mod running;
mod settings;
mod window;

use super::core::{Chosen, Core, ModelInfo, Own, Prefs, Reading, RealCore, Snapshot};
use super::jobs::run_job;
use super::state::{AppState, Dialog, Forecast, Job, Listing, Msg, Next, Over, Pace, Page, Phase, Run, Taken, Update};
use super::{MIN_SIZE, SIZE, look_due, tick_due};
use super::{scenes, view};
use crate::engine::Newer;
use crate::events::{Cancel, Event, Step};
use crate::fit::Fit;
use crate::gpu::{Gpu, Ram};
use crate::hf::{Pending, RepoFile, Version};
use crate::memory::{MemoryReport, Part};
use crate::paths::{AUTO_CTX, Choice, Defaults, Kind, State};
use crate::run::{Started, Stopped};
use crate::server::{Live, Settings, Spec, Vision};
use crate::update::Release;
use anyhow::{Result, anyhow};
use rune::{Env, Runtime, TextEdit};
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
        ram_beside_mib: None,
        experts: false,
        family: None,
        measured_mib: None,
        engine: Choice::Auto,
        race: None,
        images_bytes: 0,
        drafter_bytes: 1_500_000_000,
        ctx: None,
        auto_ctx: Some(65536),
        max_ctx: Some(131_072),
        missing: false,
        repo: None,
        downloaded: false,
        extra_args: Vec::new(),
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
        drafter: true,
        vision: false,
        family: None,
        started_unix: 0,
        log: "/logs/server.log".into(),
        own_mib: Some(14089),
        report: Some(MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) }),
        host_mib: 0,
        chat_host_mib: 0,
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
        pending: None,
        installed: None,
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
        Ok(Some(Newer { tag: "b2".into(), due: true, unasked: false }))
    }
    fn update_engine(&self, _: Kind, _: bool, on: &dyn Fn(Event)) -> Result<String> {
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

fn window_of(s: AppState, size: (f32, f32)) -> Runtime<AppState> {
    let mut rt = Runtime::new(s, view::root, size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn window(s: AppState) -> Runtime<AppState> {
    window_of(s, SIZE)
}

/// A named screenshot state, with its job queue.
fn scene(name: &str) -> (AppState, Jobs) {
    let jobs = Jobs::default();
    let mut s = AppState::new(jobs.sink());
    let (_, set) = scenes::ALL.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no scene {name}"));
    set(&mut s);
    (s, jobs)
}

#[track_caller]
fn texts(rt: &Runtime<AppState>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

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

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn inside_the_smallest_window(r: [f32; 4]) -> bool {
    r[0] >= -0.5 && r[1] >= -0.5 && r[0] + r[2] <= MIN_SIZE.0 + 0.5 && r[1] + r[3] <= MIN_SIZE.1 + 0.5
}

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
