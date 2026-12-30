//! Everything the window knows and every decision it takes. Views read this and call its action
//! functions; they never call the core. Work goes out as `Job`s and comes back as `Msg`s.

use super::core::{Chosen, ModelInfo, Own, Prefs, Reading, Snapshot};
use crate::engine::Newer;
use crate::events::{Cancel, Event, Step};
use crate::gpu::{Gpu, Ram};
use crate::hf::{self, Fit, Pending, Room, Version};
use crate::http::first_line;
pub use crate::http::gb;
use crate::memory::{self, Part, Segment};
use crate::paths::{Choice, Kind, State};
use crate::run::{self, Started, Stopped};
use crate::server::{Live, SpeedMeter};
use crate::update::Release;
use crate::{engine, opencode};
use rune::TextEdit;
use rune_kit::CopyButtonState;
use rune_kit::headless::SelectState;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where jobs go: the app runs each on a worker thread.
pub type JobSink = Arc<dyn Fn(Job) + Send + Sync>;

/// What to do once the engine has stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    Nothing,
    Start(String),
    Quit,
}

/// The one model slot.
#[derive(Clone, Debug)]
pub enum Run {
    Idle,
    Starting {
        model: String,
        step: Step,
        /// Bytes done and in all, while the engine is being fetched.
        progress: Option<(u64, u64)>,
        cancel: Cancel,
        without_draft: bool,
    },
    /// Drafters are being looked for, downloaded and tested: the card is taken.
    Measuring {
        model: String,
        step: Step,
        progress: Option<(u64, u64)>,
        cancel: Cancel,
    },
    Running {
        model: String,
        state: Box<State>,
        live: Option<Live>,
        /// Speed of the current answer, or of the last one.
        tps: Option<f64>,
        /// MiB in system RAM that should be on the card, when that can be read.
        overflow: Option<u64>,
    },
    Stopping {
        model: String,
        then: Then,
    },
    Failed {
        model: String,
        error: String,
        log: String,
        /// The drafter was on, so "Start without the drafter" is worth offering.
        had_draft: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    Switch { from: String, to: String },
    CloseWhileRunning,
    CloseWhileDownloading,
    Remove { model: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The model picker, Start or Stop, and the card's memory.
    Home,
    /// Finding a model on Hugging Face and choosing its version.
    Add,
    /// What counts for all models, and ember itself.
    Settings,
}

/// What lies over the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Nothing,
    /// The options of the selected model.
    Options,
    /// A file is held over the window.
    WindowWithFile,
}

/// What a model is expected to take of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forecast {
    pub mib: u64,
    /// Worked out from the file sizes, because the model never ran here.
    pub estimate: bool,
    /// The context takes what is left, so this is the least.
    pub grows: bool,
    /// Normal RAM it takes beside the card, by design. 0 for a model that fits.
    pub ram_mib: u64,
    /// It never ran here with a part in normal RAM, so that is the least: the engine adds to it.
    pub ram_grows: bool,
}

/// The parts of normal RAM in use, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamStrip {
    pub others: u64,
    pub model: u64,
    pub planned: u64,
    /// `planned` is the least.
    pub grows: bool,
}

/// What a speed is like to work with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Fast,
    Usable,
    Slow,
}

impl Pace {
    /// Of the speed as it is shown, without decimals.
    pub fn of(tps: f64) -> Pace {
        match tps.round() {
            25.0.. => Pace::Fast,
            8.0.. => Pace::Usable,
            _ => Pace::Slow,
        }
    }
    pub fn word(self) -> &'static str {
        match self {
            Pace::Fast => "fast",
            Pace::Usable => "usable",
            Pace::Slow => "slow",
        }
    }
}

/// What a model took of the card the last time it ran, with or without its drafter.
pub struct Taken {
    pub model: String,
    pub drafter: bool,
    pub mib: u64,
    pub ctx: u32,
    /// The part that grows with the context.
    pub context_mib: u64,
}

/// What the Add page knows of the model asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Listing {
    Empty,
    /// `engine` is how far the engine is, in percent, when it had to be fetched first.
    Loading {
        repo: String,
        file: Option<String>,
        engine: Option<u64>,
    },
    Ready(Offer),
    Failed(String),
}

impl Listing {
    fn progress(&mut self, event: &Event) {
        if let (Listing::Loading { engine, .. }, Event::Progress { done, total }) = (self, event) {
            *engine = Some(percent_of(*done, *total)).filter(|percent| *percent < 100);
        }
    }
}

/// The versions of one model, and what is chosen among them.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub repo: String,
    pub versions: Vec<Version>,
    pub chosen: usize,
    pub images: bool,
    pub drafter: bool,
    /// Versions that are too big are listed too.
    pub all: bool,
}

impl Offer {
    pub fn version(&self) -> Option<&Version> {
        self.versions.get(self.chosen)
    }

    /// The chosen version with only the ticked companions.
    fn wanted(&self) -> Option<Pending> {
        let v = self.version()?;
        let version = Version {
            label: v.label.clone(),
            files: v.files.clone(),
            images: v.images.clone().filter(|_| self.images),
            drafter: v.drafter.clone().filter(|_| self.drafter),
            experts: v.experts,
            table: v.table,
        };
        Some(Pending { repo: self.repo.clone(), version })
    }
}

#[derive(Clone, Debug)]
pub enum Phase {
    Active(Cancel),
    /// Cancel was pressed and the download has not ended yet.
    Cancelling,
    /// Cancelled, interrupted or left over from the last time: it can go on from where it is.
    Stopped {
        error: Option<String>,
    },
    /// Registered under this name.
    Done(String),
}

/// The one download, shown under Start.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub what: Pending,
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    /// Bytes per second over the last few seconds.
    pub speed: Option<u64>,
    /// When each recent progress report arrived, oldest first.
    seen: Vec<(Instant, u64)>,
}

impl Transfer {
    pub fn new(what: Pending, phase: Phase, done: u64) -> Transfer {
        Transfer { total: what.total(), what, phase, done, speed: None, seen: Vec::new() }
    }

    fn progress(&mut self, done: u64, now: Instant) {
        const WINDOW: Duration = Duration::from_secs(5);
        self.done = done;
        self.seen.retain(|(at, _)| now.saturating_duration_since(*at) <= WINDOW);
        self.seen.push((now, done));
        if let Some((at, before)) = self.seen.first() {
            let millis = u64::try_from(now.saturating_duration_since(*at).as_millis()).unwrap_or(u64::MAX);
            // too short a stretch gives a figure that jumps about
            if millis >= 1000 {
                self.speed = Some(done.saturating_sub(*before) * 1000 / millis);
            }
        }
    }

    pub fn seconds_left(&self) -> Option<u64> {
        let speed = self.speed.filter(|s| *s > 0)?;
        Some(self.total.saturating_sub(self.done).div_ceil(speed))
    }

    /// It is using the network now.
    pub fn is_active(&self) -> bool {
        match self.phase {
            Phase::Active(_) | Phase::Cancelling => true,
            Phase::Stopped { .. } | Phase::Done(_) => false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Job {
    Refresh,
    Tick,
    /// Is the engine still there? Nothing else is read.
    Watch,
    /// Read the end of the engine's log.
    Log,
    Add(PathBuf),
    /// How fast a model answered, for the next time it is shown.
    RememberSpeed {
        model: String,
        tps: f64,
    },
    Choose {
        model: String,
        own: Own,
    },
    SetPrefs(Prefs),
    /// The engines are compared at the model's next start, whatever is known.
    CompareAgain(String),
    LookForEngine(Kind),
    UpdateEngine(Kind),
    Remove {
        model: String,
        delete_files: bool,
    },
    List {
        repo: String,
    },
    Download {
        what: Pending,
        cancel: Cancel,
    },
    Discard(Pending),
    Start {
        model: String,
        without_draft: bool,
        cancel: Cancel,
    },
    /// Measure the drafters there are for a model and keep the best.
    FindDrafter {
        model: String,
        cancel: Cancel,
    },
    /// Ends the engine drafters are tested with. The search it belongs to reports.
    Halt,
    Stop,
    LookForUpdate,
    Update(Release),
}

#[derive(Clone, Debug)]
pub enum Msg {
    /// Something to tell, beside what is shown already.
    Say(String),
    /// The newer ember there is, if any, or why that is not known.
    Looked(Result<Option<Release>, String>),
    /// The same for an engine.
    EngineLooked(Kind, Result<Option<Newer>, String>),
    FetchingEngine(Kind, Event),
    /// The name of the newest engine, or why it could not be had.
    EngineUpdated(Kind, Result<String, String>),
    Updating(Event),
    /// The setup of the newer ember runs, or why it does not.
    UpdateStarted(Result<(), String>),
    Snapshot(Box<Snapshot>),
    /// The answer to `Watch`; a `Reading` when the engine is gone.
    StillRunning,
    Reading(Box<Reading>),
    Event(Event),
    Started(Box<Started>),
    StartFailed {
        error: String,
        log: String,
    },
    /// What came of the search for a better drafter, or why it failed.
    DrafterFound(Result<String, String>),
    Stopped(Stopped),
    /// The engine could not be stopped.
    StopFailed(String),
    Log(String),
    Added(Result<String, String>),
    /// The engine that a list of versions waits for: only it can tell what the card is.
    FetchingFirst(Event),
    Listed {
        repo: String,
        found: Result<Vec<Version>, String>,
    },
    Transfer(Event),
    Downloaded(Result<String, String>),
    Failed(String),
}

/// What is known of a newer version, of ember itself or of an engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update<T> {
    #[default]
    Unknown,
    /// "Check for updates" was pressed and the answer is on its way.
    Looking,
    /// There was nothing newer when ember last looked.
    Newest,
    Ready(T),
    Fetching {
        to: T,
        percent: u64,
    },
}

impl<T> Update<T> {
    /// Takes in what a look found. What to say when the look was asked for and found nothing to offer.
    fn looked(&mut self, found: Result<Option<T>, String>, what: &str) -> Option<String> {
        // ember also looks by itself; then only a newer version is worth a word
        let asked = matches!(self, Update::Looking);
        let words = match &found {
            _ if matches!(self, Update::Fetching { .. }) => return None,
            Ok(Some(_)) => None,
            Ok(None) => Some(format!("{what} is up to date.")),
            Err(why) => Some(format!("Could not look for updates: {}", first_line(why))),
        };
        match found {
            Ok(Some(newer)) => *self = Update::Ready(newer),
            Ok(None) => *self = Update::Newest,
            Err(_) if asked => *self = Update::Unknown,
            Err(_) => {}
        }
        words.filter(|_| asked)
    }
    fn progress(&mut self, event: &Event) {
        if let (Update::Fetching { percent, .. }, Event::Progress { done, total }) = (self, event) {
            *percent = percent_of(*done, *total);
        }
    }
}

impl<T: Clone> Update<T> {
    /// The download failed: it can be tried again.
    fn failed(&mut self) {
        if let Update::Fetching { to, .. } = self {
            *self = Update::Ready(to.clone());
        }
    }
}

/// One of the engines, as far as the window knows it.
#[derive(Default)]
pub struct Engine {
    /// The build in use, once there is one.
    pub name: Option<String>,
    pub update: Update<Newer>,
}

/// What the app must do after a message or a choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    Quit,
    HideToTray,
}

/// The readings asked of the core every few seconds.
#[derive(Default)]
pub struct Ticks {
    /// When the last one was asked for.
    pub asked: Option<Instant>,
    /// When ember last looked for updates.
    pub looked: Option<Instant>,
    /// It has not come back yet.
    pending: bool,
    /// It was asked for before the engine was stopped, so what it says of the engine is old.
    stale: bool,
}

pub struct AppState {
    pub page: Page,
    /// The model in the picker. Read it through `selected`.
    selected: Option<String>,
    /// The list the selected model is picked from.
    pub picker: SelectState,
    /// The copy button beside the address, while it says "copied".
    pub copy: CopyButtonState,
    /// The paste box.
    pub link: TextEdit,
    /// The link last taken from the clipboard: it is not put in the box a second time.
    offered: Option<String>,
    pub listing: Listing,
    pub transfer: Option<Transfer>,
    /// The versions of each repository asked about so far; empty while the answer is on its way.
    known: Vec<(String, Vec<Version>)>,
    /// The link in the paste box came from the clipboard by itself.
    pub copied: bool,
    pub over: Over,
    pub models: Vec<ModelInfo>,
    pub llama: Engine,
    pub flyx: Engine,
    pub gpu: Option<Gpu>,
    pub prefs: Prefs,
    pub ram: Ram,
    /// The model last started here, when a part of it belongs in normal RAM.
    pub shared: Option<String>,
    pub run: Run,
    pub dialog: Option<Dialog>,
    /// One line about the last thing that happened.
    pub notice: Option<String>,
    /// The window is hidden and a tray icon stands for it.
    pub in_tray: bool,
    /// The first snapshot has arrived.
    pub loaded: bool,
    /// The wall clock when the last message arrived, for "up 12 min".
    pub now_unix: u64,
    pub ticks: Ticks,
    pub update: Update<Release>,
    /// The version that was installed last or could not be. Were it installed again without being
    /// asked, a setup that does not work would close and open ember for ever.
    tried: Option<String>,
    jobs: JobSink,
    meter: SpeedMeter,
    /// What each model took of the card in this session, with and without its drafter.
    pub taken: Vec<Taken>,
}

/// How much of the engine spilled into system RAM, when that can be read.
fn spilled(shared_mib: Option<u64>, engine: &State) -> Option<u64> {
    shared_mib.map(|mib| memory::overflow(Some(mib), engine.host_mib))
}

fn percent_of(done: u64, total: u64) -> u64 {
    (done * 100).checked_div(total).unwrap_or(0)
}

/// The version in an engine's name: `b13805` of `b13805-cuda13.5`, `0.4.3` of `flyx-0.4.3`.
pub fn engine_version(kind: Kind, name: &str) -> &str {
    match kind {
        Kind::Llama => name.split('-').next().unwrap_or(name),
        Kind::Flyx => name.strip_prefix("flyx-").unwrap_or(name),
    }
}

/// The engine and its version, for a person.
pub fn engine_words((kind, name): (Kind, &str)) -> String {
    format!("{} {}", kind.name(), engine_version(kind, name)).trim_end().to_string()
}

impl AppState {
    pub fn new(jobs: JobSink) -> AppState {
        AppState {
            page: Page::Home,
            selected: None,
            picker: SelectState::new(),
            copy: CopyButtonState::new(),
            link: TextEdit::new(""),
            offered: None,
            listing: Listing::Empty,
            transfer: None,
            known: Vec::new(),
            copied: false,
            over: Over::Nothing,
            models: Vec::new(),
            llama: Engine::default(),
            flyx: Engine::default(),
            gpu: None,
            prefs: Prefs::default(),
            ram: Ram::default(),
            shared: None,
            run: Run::Idle,
            dialog: None,
            notice: None,
            in_tray: false,
            loaded: false,
            now_unix: 0,
            ticks: Ticks::default(),
            update: Update::Unknown,
            tried: None,
            jobs,
            meter: SpeedMeter::default(),
            taken: Vec::new(),
        }
    }

    /// The model in the picker.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Picks a model.
    pub fn select(&mut self, model: &str) {
        self.selected = Some(model.to_string());
        self.show_page(Page::Home);
    }

    /// With nothing selected, or a model that is gone: the running model, else the first one.
    fn settle_selection(&mut self) {
        let gone = self
            .selected()
            .is_none_or(|name| self.active_model() != Some(name) && !self.models.iter().any(|m| m.name == name));
        if gone {
            self.selected =
                self.active_model().map(String::from).or_else(|| self.models.first().map(|m| m.name.clone()));
        }
    }

    pub fn point_at(&mut self, what: Over, on: bool) {
        self.over = if on { what } else { Over::Nothing };
    }

    pub fn toggle_options(&mut self) {
        self.point_at(Over::Options, self.over != Over::Options);
        if self.over == Over::Options {
            self.look_for_companions();
        }
    }

    /// Asks once what else there is to download for the model in the picker.
    fn look_for_companions(&mut self) {
        let Some(m) = self.picked().filter(|m| m.found_images.is_none() || m.found_drafter.is_none()) else { return };
        let Some(repo) = m.repo.clone().filter(|repo| !self.known.iter().any(|(known, _)| known == repo)) else {
            return;
        };
        self.known.push((repo.clone(), Vec::new()));
        self.send(Job::List { repo });
    }

    /// The version a downloaded model is, with only the companions that are not on the disk yet.
    pub fn not_downloaded(&self, m: &ModelInfo) -> Option<Version> {
        let file = m.file.rsplit(['/', '\\']).next()?;
        let (_, versions) = self.known.iter().find(|(repo, _)| Some(repo) == m.repo.as_ref())?;
        let is_it = |v: &&Version| v.files.iter().any(|f| f.path.rsplit('/').next() == Some(file));
        let mut version = versions.iter().find(is_it).filter(|_| !m.missing)?.clone();
        version.images = version.images.filter(|_| m.found_images.is_none());
        version.drafter = version.drafter.filter(|_| m.found_drafter.is_none());
        Some(version)
    }

    /// Downloads the image projector or the drafter that was left out, and switches it on.
    pub fn fetch_companion(&mut self, model: &str, drafter: bool) {
        let Some(m) = self.models.iter().find(|m| m.name == model) else { return };
        let Some((repo, mut version)) = m.repo.clone().zip(self.not_downloaded(m)) else { return };
        if drafter {
            version.images = None;
        } else {
            version.drafter = None;
        }
        self.over = Over::Nothing;
        let there = version.size();
        self.request_download(Pending { repo, version }, there);
    }

    /// Looks for a newer ember and a newer engine, without a word when there is none.
    pub fn look_for_updates(&self) {
        // a look clears what is left of an update, so never beside one
        if !matches!(self.update, Update::Fetching { .. }) {
            self.send(Job::LookForUpdate);
        }
        self.send(Job::LookForEngine(Kind::Llama));
        self.send(Job::LookForEngine(Kind::Flyx));
    }

    pub fn engine(&self, kind: Kind) -> &Engine {
        match kind {
            Kind::Llama => &self.llama,
            Kind::Flyx => &self.flyx,
        }
    }
    fn engine_mut(&mut self, kind: Kind) -> &mut Engine {
        match kind {
            Kind::Llama => &mut self.llama,
            Kind::Flyx => &mut self.flyx,
        }
    }

    /// Whether there is a choice of engines on this PC.
    pub fn has_flyx(&self) -> bool {
        engine::flyx_runs_on(self.gpu.as_ref())
    }

    /// The engine that runs, or that the shown model would run on as far as that is known.
    pub fn shown_engine(&self) -> Option<(Kind, &str)> {
        if let Run::Running { state, .. } = &self.run {
            return Some((state.kind, &state.engine));
        }
        let known = |kind| self.engine(kind).name.as_deref().map(|name| (kind, name));
        if let Run::Starting { step: Step::ComparingEngines { at, .. }, .. } = &self.run {
            let kind = if *at == 1 { Kind::Flyx } else { Kind::Llama };
            // one fetched just now has no version here yet
            return known(kind).or(Some((kind, "")));
        }
        let on_flyx = self.has_flyx()
            && self.picked().is_some_and(|m| match m.engine {
                Choice::Flyx => true,
                Choice::Llama => false,
                Choice::Auto => m.race.as_ref().is_some_and(|(winner, _)| *winner == Kind::Flyx),
            });
        known(Kind::Flyx).filter(|_| on_flyx).or_else(|| known(Kind::Llama))
    }

    /// The setup closes ember, so nothing may be under way that this would cut off. A running
    /// model is not: it goes on, and the new ember finds it.
    pub fn can_update(&self) -> bool {
        let fetching = |kind| matches!(self.engine(kind).update, Update::Fetching { .. });
        !self.is_downloading() && !self.is_busy() && !fetching(Kind::Llama) && !fetching(Kind::Flyx)
    }

    /// Something newer waits in the settings, ember or an engine.
    pub fn has_update(&self) -> bool {
        let waits = |kind| matches!(self.engine(kind).update, Update::Ready(_));
        matches!(self.update, Update::Ready(_)) || waits(Kind::Llama) || waits(Kind::Flyx)
    }

    /// With automatic updates on, installs a newer ember as soon as that disturbs nobody: no model
    /// is in use, and nothing is being chosen or typed.
    fn update_unasked(&mut self) {
        let Update::Ready(to) = &self.update else { return };
        let untried = self.tried.as_ref() != Some(&to.version);
        let quiet = matches!(self.run, Run::Idle | Run::Failed { .. })
            && self.page != Page::Add
            && self.over == Over::Nothing
            && self.dialog.is_none()
            && !self.picker.is_open();
        if self.prefs.auto_update && untried && quiet {
            self.press_update();
        }
    }

    pub fn press_update(&mut self) {
        if let Update::Ready(to) = &self.update
            && self.can_update()
        {
            let to = to.clone();
            self.send(Job::Update(to.clone()));
            self.update = Update::Fetching { to, percent: 0 };
        }
    }

    /// ember is about to be replaced: nothing new may begin. Says so.
    fn held_by_update(&mut self) -> bool {
        let held = matches!(self.update, Update::Fetching { .. });
        if held {
            self.notice = Some("ember is updating itself and opens again in a moment.".into());
        }
        held
    }

    fn send(&self, job: Job) {
        (self.jobs)(job);
    }

    /// The model the slot is busy with, whatever it is doing.
    pub fn active_model(&self) -> Option<&str> {
        match &self.run {
            Run::Idle | Run::Failed { .. } => None,
            Run::Starting { model, .. }
            | Run::Measuring { model, .. }
            | Run::Running { model, .. }
            | Run::Stopping { model, .. } => Some(model),
        }
    }

    /// The slot, when it is about this model.
    pub fn slot(&self, name: &str) -> Option<&Run> {
        let owner = match &self.run {
            Run::Idle => None,
            Run::Starting { model, .. }
            | Run::Measuring { model, .. }
            | Run::Running { model, .. }
            | Run::Stopping { model, .. }
            | Run::Failed { model, .. } => Some(model.as_str()),
        };
        (owner == Some(name)).then_some(&self.run)
    }

    /// A model that runs but is not registered (started from the command line, then removed):
    /// it still gets a row and a page, so Stop is always there.
    pub fn stray(&self) -> Option<ModelInfo> {
        let name = self.active_model()?;
        if self.models.iter().any(|m| m.name == name) {
            return None;
        }
        Some(ModelInfo {
            name: name.to_string(),
            file: String::new(),
            size_bytes: 0,
            memory_bytes: 0,
            images: None,
            drafter: None,
            found_images: None,
            found_drafter: None,
            built_in_drafter: None,
            measured_tps: None,
            last_tps: None,
            taken_ram_mib: None,
            experts: false,
            family: opencode::family(name, ""),
            measured_mib: None,
            engine: Choice::Auto,
            race: None,
            drafter_bytes: 0,
            ctx: None,
            own: Chosen::default(),
            auto_ctx: None,
            max_ctx: None,
            missing: false,
            repo: None,
            downloaded: false,
        })
    }

    /// The memory strip's blocks, or nothing when the card cannot be read.
    pub fn strip(&self) -> Option<Vec<Segment>> {
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        let (own, report) = match &self.run {
            Run::Running { state, .. } => (state.own_mib, state.report.as_ref()),
            _ => (None, None),
        };
        Some(memory::segments(gpu.total_mib, gpu.used_mib, own, report))
    }

    /// Normal RAM as the band shows it, while a model has or would have a part of it there: what other programs
    /// hold, what the model holds, and what it would take once started.
    pub fn ram_strip(&self) -> Option<RamStrip> {
        let used = self.ram.total_mib.checked_sub(self.ram.free_mib).filter(|_| self.ram.total_mib > 0)?;
        let mut grows = false;
        let (model, planned) = match &self.run {
            Run::Idle | Run::Failed { .. } => {
                let forecast = self.next_forecast().filter(|f| f.ram_mib > 0)?;
                grows = forecast.ram_grows;
                (0, forecast.ram_mib)
            }
            Run::Running { state, .. } if state.shares_ram => (state.ram_mib.min(used), 0),
            Run::Starting { model, .. } | Run::Measuring { model, .. } | Run::Stopping { model, .. }
                if self.shared.as_ref() == Some(model) =>
            {
                (0, 0)
            }
            Run::Running { .. } | Run::Starting { .. } | Run::Measuring { .. } | Run::Stopping { .. } => return None,
        };
        Some(RamStrip { others: used - model, model, planned, grows })
    }

    fn show_running(&mut self, state: State, overflow: Option<u64>) {
        // the first start fetches the engine
        self.engine_mut(state.kind).name = Some(state.engine.clone());
        self.meter = SpeedMeter::default();
        self.remember_taken(&state);
        self.shared = state.shares_ram.then(|| state.model.clone());
        self.run = Run::Running { model: state.model.clone(), state: Box::new(state), live: None, tps: None, overflow };
    }

    /// Takes in a result from the core. `now` is when it arrived.
    pub fn apply(&mut self, msg: Msg, now: Instant) -> Next {
        let next = self.take_in(msg, now);
        self.update_unasked();
        next
    }

    fn take_in(&mut self, msg: Msg, now: Instant) -> Next {
        match msg {
            Msg::Snapshot(snap) => self.snapshot(*snap),
            Msg::Reading(reading) => {
                self.read(*reading, now);
                if self.selected.is_none() {
                    self.settle_selection();
                }
            }
            Msg::Event(event) => {
                if let Run::Starting { step, progress, .. } | Run::Measuring { step, progress, .. } = &mut self.run {
                    match event {
                        Event::Step(to) => (*step, *progress) = (to, None),
                        Event::Progress { done, total } => *progress = Some((done, total)),
                        Event::File(_) | Event::Note(_) => {}
                    }
                }
            }
            Msg::StillRunning => self.ticks.pending = false,
            Msg::Started(started) => self.started(*started),
            Msg::StartFailed { error, log } => {
                if let Run::Starting { model, without_draft, .. } = &self.run {
                    let had_draft =
                        !without_draft && self.models.iter().any(|m| &m.name == model && m.drafter.is_some());
                    self.run = Run::Failed { model: model.clone(), error: first_line(&error), log, had_draft };
                    // the engine may have been fetched before it failed
                    self.send(Job::Refresh);
                }
            }
            Msg::DrafterFound(result) => {
                match self.run {
                    Run::Measuring { .. } => self.run = Run::Idle,
                    // Stop was pressed as the search ended, so the search did not see it
                    Run::Stopping { .. } => self.send(Job::Stop),
                    _ => {}
                }
                self.notice = Some(result.unwrap_or_else(|why| first_line(&why)));
            }
            Msg::Stopped(stopped) => return self.stopped(stopped),
            Msg::Say(words) => {
                self.notice = Some(match self.notice.take() {
                    Some(shown) => format!("{shown} {words}"),
                    None => words,
                });
            }
            Msg::Looked(found) => {
                let words = self.update.looked(found, "ember");
                self.notice = words.or(self.notice.take());
            }
            Msg::EngineLooked(kind, found) => {
                let words = self.engine_mut(kind).update.looked(found, kind.name());
                self.notice = words.or(self.notice.take());
            }
            Msg::FetchingEngine(kind, event) => self.engine_mut(kind).update.progress(&event),
            Msg::EngineUpdated(kind, done) => self.engine_updated(kind, done),
            Msg::Updating(event) => self.update.progress(&event),
            Msg::UpdateStarted(Ok(())) => return Next::Quit,
            Msg::UpdateStarted(Err(why)) => {
                self.notice = Some(first_line(&why));
                self.update.failed();
                if let Update::Ready(to) = &self.update {
                    self.tried = Some(to.version.clone());
                }
            }
            Msg::Log(text) => {
                if let Run::Failed { log, .. } = &mut self.run {
                    *log = text;
                }
            }
            Msg::Added(Ok(name)) => {
                self.notice = Some(format!("Added {name}."));
                self.select(&name);
                self.send(Job::Refresh);
            }
            Msg::Added(Err(text)) | Msg::Failed(text) => self.notice = Some(text),
            Msg::Listed { repo, found } => self.listed(&repo, found),
            Msg::FetchingFirst(event) => self.listing.progress(&event),
            Msg::Transfer(Event::Progress { done, .. }) => {
                if let Some(transfer) = &mut self.transfer {
                    transfer.progress(done, now);
                }
            }
            Msg::Transfer(Event::Step(_) | Event::File(_) | Event::Note(_)) => {}
            Msg::Downloaded(result) => {
                if let Some(transfer) = &mut self.transfer {
                    transfer.speed = None;
                    transfer.seen.clear();
                    transfer.phase = match result {
                        Ok(name) => Phase::Done(name),
                        Err(_) if matches!(transfer.phase, Phase::Cancelling) => Phase::Stopped { error: None },
                        Err(why) => Phase::Stopped { error: Some(first_line(&why)) },
                    };
                }
            }
            Msg::StopFailed(text) => {
                // a stop that failed leaves the slot unknown: the snapshot that follows settles it
                if matches!(self.run, Run::Stopping { .. }) {
                    self.run = Run::Idle;
                }
                self.notice = Some(text);
            }
        }
        Next::Nothing
    }

    fn started(&mut self, started: Started) {
        // pressed Stop meanwhile: the stop that is under way ends this engine too
        if matches!(self.run, Run::Starting { .. }) {
            self.notice = match started.layers {
                Some((on_gpu, all)) if on_gpu < all => Some(format!(
                    "Only {on_gpu} of {all} layers fit on the GPU. The rest runs on the CPU and is slower."
                )),
                _ if started.on_cpu => {
                    Some("The engine did not put the model on the GPU. Update the graphics driver.".into())
                }
                _ => started.about_engine,
            };
            if started.gpu_after.is_some() {
                self.gpu = started.gpu_after;
            }
            let overflow = spilled(started.shared_mib, &started.state);
            self.show_running(started.state, overflow);
        }
    }

    /// Takes in the list of models, the card and what runs or was left half downloaded.
    fn snapshot(&mut self, snap: Snapshot) {
        self.models = snap.models;
        (self.llama.name, self.flyx.name) = (snap.engine, snap.flyx);
        self.gpu = snap.gpu;
        self.prefs = snap.prefs;
        self.ram = snap.ram;
        self.tried = self.tried.take().or(snap.installed);
        self.loaded = true;
        match (&mut self.transfer, snap.pending) {
            (None, Some((what, arrived))) => {
                self.transfer = Some(Transfer::new(what, Phase::Stopped { error: None }, arrived));
            }
            // the last progress reports were skipped: the disk knows how much arrived
            (Some(transfer), Some((what, arrived)))
                if transfer.what == what && matches!(transfer.phase, Phase::Stopped { .. }) =>
            {
                transfer.done = arrived;
            }
            (Some(_), _) | (None, None) => {}
        }
        if let Some(state) = snap.running
            && matches!(self.run, Run::Idle | Run::Failed { .. })
        {
            self.show_running(state, None);
        }
        self.settle_selection();
    }

    /// What other programs hold on the card now, or 2 GB when it cannot be read.
    pub fn others_mib(&self) -> u64 {
        const UNKNOWN: u64 = 2048;
        self.strip().map_or(UNKNOWN, |parts| parts.iter().filter(|s| s.part == Part::Other).map(|s| s.mib).sum())
    }

    /// The card's memory without what other programs hold, up to the limit: what a model can have.
    pub fn card_free_mib(&self) -> Option<u64> {
        self.room().map(|room| room.card)
    }

    pub fn fit_of(&self, version: &Version) -> Option<Fit> {
        Some(hf::fit(version, &self.room()?))
    }

    pub fn best_of(&self, versions: &[Version]) -> Option<usize> {
        hf::best_fit(versions, &self.room()?)
    }

    /// The memory a model can have once the running one is stopped.
    pub fn room(&self) -> Option<Room> {
        let held = if let Run::Running { state, .. } = &self.run { state.ram_mib } else { 0 };
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        let free = gpu.total_mib.saturating_sub(self.others_mib());
        Some(Room::within(free, self.prefs.vram_cap_mib, self.prefs.safety_mib, self.ram.free_mib + held))
    }

    pub fn show_page(&mut self, page: Page) {
        self.page = page;
    }

    /// The Add page starts from what the clipboard holds: `clipboard_read` follows.
    pub fn open_add(&mut self) {
        self.over = Over::Nothing;
        // with no versions on the page, the link looked up last counts as new again
        if !matches!(self.listing, Listing::Ready(_)) {
            self.link = TextEdit::new("");
            self.offered = None;
        }
        self.show_page(Page::Add);
    }

    /// What the clipboard held when the Add page was opened, or when the window came back to it.
    /// A model link is looked up at once, unless it is the one looked up last. False: no link.
    pub fn clipboard_read(&mut self, text: &str) -> bool {
        // a bare "owner/name" could be anything: only a real link counts
        let link = text.trim();
        if !link.contains("://") || hf::parse_link(link).is_err() {
            return false;
        }
        if link != self.link.text && self.offered.as_deref() != Some(link) {
            self.link = TextEdit::new(link);
            self.offered = Some(link.to_string());
            self.look_up();
            self.copied = true;
        }
        true
    }

    /// "Change": back to the paste box, for another model.
    pub fn change_model(&mut self) {
        self.listing = Listing::Empty;
        self.copied = false;
    }

    /// Something was pasted into the box. A whole link or name replaces what was there and is looked
    /// up at once; true when it was.
    pub fn paste_link(&mut self, text: &str) -> bool {
        let link = text.trim();
        let whole = hf::parse_link(link).is_ok();
        if whole {
            self.link = TextEdit::new(link);
            self.look_up();
        }
        whole
    }

    /// Asks for the versions of what is in the paste box.
    pub fn look_up(&mut self) {
        self.copied = false;
        match hf::parse_link(&self.link.text) {
            Ok(link) => {
                self.listing = Listing::Loading { repo: link.repo.clone(), file: link.file, engine: None };
                self.send(Job::List { repo: link.repo });
            }
            Err(why) => self.listing = Listing::Failed(why),
        }
    }

    fn listed(&mut self, repo: &str, found: Result<Vec<Version>, String>) {
        // without an answer it is asked again the next time
        self.known.retain(|(known, _)| known != repo);
        if let Ok(versions) = &found {
            self.known.push((repo.to_string(), versions.clone()));
        }
        // an answer about a model that is no longer the one asked for
        let Listing::Loading { repo: asked, file, .. } = &self.listing else { return };
        if asked != repo {
            return;
        }
        self.listing = match found {
            Ok(versions) => {
                let linked = file
                    .as_ref()
                    .and_then(|f| versions.iter().position(|v| v.files.iter().any(|part| part.path == *f)));
                // versions come largest first: with nothing that fits, the last one is closest to it
                let chosen = linked.or_else(|| self.best_of(&versions)).unwrap_or(versions.len().saturating_sub(1));
                // the version that is chosen is always among those listed
                let all = versions.get(chosen).and_then(|v| self.fit_of(v)).is_none_or(|fit| !fit.runs_well());
                let drafter = versions.get(chosen).is_none_or(|v| self.takes_drafter(v));
                let images = self.prefs.defaults.images;
                Listing::Ready(Offer { repo: repo.to_string(), versions, chosen, images, drafter, all })
            }
            Err(why) => Listing::Failed(why),
        };
    }

    /// The forecast of the selected model, while nothing holds the card.
    pub fn next_forecast(&self) -> Option<Forecast> {
        match self.run {
            Run::Idle | Run::Failed { .. } => self.forecast(self.picked()?),
            Run::Starting { .. } | Run::Measuring { .. } | Run::Running { .. } | Run::Stopping { .. } => None,
        }
    }

    /// The registered model in the picker.
    pub fn picked(&self) -> Option<&ModelInfo> {
        let name = self.selected()?;
        self.models.iter().find(|m| m.name == name)
    }

    /// The order the versions are shown in: the best fit, the others that fit, those that run well with
    /// help from normal RAM and those that are too big, each from large to small.
    pub fn version_order(&self, versions: &[Version]) -> Vec<usize> {
        let best = self.best_of(versions);
        let mut order: Vec<usize> = (0..versions.len()).collect();
        // versions come largest first and the sort keeps that
        order.sort_by_key(|&i| match self.fit_of(&versions[i]) {
            _ if best == Some(i) => 0,
            Some(Fit::WithDrafter | Fit::Fits | Fit::Tight) | None => 1,
            Some(Fit::Shared) => 2,
            Some(Fit::TooBig) => 3,
        });
        order
    }

    /// A version comes with its drafter when the card holds both, or when the card cannot be read;
    /// not when drafters are off for all models.
    pub fn takes_drafter(&self, version: &Version) -> bool {
        self.prefs.defaults.drafter && self.fit_of(version).is_none_or(|fit| fit == Fit::WithDrafter)
    }

    pub fn choose_version(&mut self, index: usize) {
        let Listing::Ready(offer) = &self.listing else { return };
        let Some(drafter) = offer.versions.get(index).map(|v| self.takes_drafter(v)) else { return };
        if let Listing::Ready(offer) = &mut self.listing {
            // pressing the chosen one again keeps what was switched by hand
            if offer.chosen != index {
                offer.drafter = drafter;
            }
            offer.chosen = index;
        }
    }

    /// "Runs well" or "All". A chosen version that is no longer listed gives way to the best one.
    pub fn show_all_versions(&mut self, all: bool) {
        let Listing::Ready(offer) = &self.listing else { return };
        let hidden = !all && offer.version().and_then(|v| self.fit_of(v)).is_some_and(|fit| !fit.runs_well());
        let first = self.version_order(&offer.versions).first().copied();
        let chosen = first.filter(|_| hidden).unwrap_or(offer.chosen);
        self.choose_version(chosen);
        if let Listing::Ready(offer) = &mut self.listing {
            offer.all = all;
        }
    }

    pub fn toggle_images(&mut self) {
        if let Listing::Ready(offer) = &mut self.listing {
            offer.images = !offer.images;
        }
    }

    pub fn toggle_drafter(&mut self) {
        if let Listing::Ready(offer) = &mut self.listing {
            offer.drafter = !offer.drafter;
        }
    }

    /// What a version is expected to take, alone or with its drafter.
    pub fn version_mib(version: &Version, drafter: bool) -> u64 {
        let drafter = version.drafter.as_ref().filter(|_| drafter);
        hf::needs_mib(version) + drafter.map_or(0, |d| (d.size >> 20) + hf::WORK_MIB)
    }

    fn remember_taken(&mut self, state: &State) {
        let Some(mib) = state.own_mib else { return };
        let drafter = state.label.contains("+draft");
        self.taken.retain(|t| t.model != state.model || t.drafter != drafter);
        self.taken.push(Taken {
            model: state.model.clone(),
            drafter,
            mib,
            ctx: state.ctx,
            context_mib: state.report.as_ref().map_or(0, |r| r.context),
        });
    }

    /// What a model will take once it is started: what it took before, else an estimate.
    /// How a model on the disk fits, without its drafter.
    pub fn fit_alone_of(&self, m: &ModelInfo) -> Option<Fit> {
        Some(hf::fit_alone(m.memory_bytes, m.experts, &self.room()?))
    }

    pub fn forecast(&self, m: &ModelInfo) -> Option<Forecast> {
        if m.missing || m.file.is_empty() {
            return None;
        }
        let forecast = self.forecast_as_set(m);
        // Auto takes a smaller context, or leaves the drafter out, until the model fits
        let auto = m.ctx.is_none() && self.fit_alone_of(m).is_some_and(Fit::on_card);
        match self.room().filter(|room| auto && forecast.mib > room.card) {
            Some(room) => Some(Forecast { mib: room.avail(), estimate: true, grows: false, ..forecast }),
            None => Some(forecast),
        }
    }

    /// The same if nothing has to give way.
    fn forecast_as_set(&self, m: &ModelInfo) -> Forecast {
        let drafter = m.drafter.is_some();
        let ctx = m.ctx.or(m.auto_ctx);
        let room = self.room().filter(|_| self.fit_alone_of(m) == Some(Fit::Shared));
        // a limit that was lowered since leaves more to normal RAM than it took before
        let ram_mib = room.map_or(0, |room| room.ram_for(m.memory_bytes).max(m.taken_ram_mib.unwrap_or(0)));
        let ram_grows = ram_mib > 0 && m.taken_ram_mib.is_none();
        let taken = self.taken.iter().find(|t| t.model == m.name && t.drafter == drafter).map(|t| {
            // the context's part grows evenly with it, the rest stays
            let context = t.context_mib * u64::from(ctx.unwrap_or(t.ctx)) / u64::from(t.ctx.max(1));
            let mib = t.mib.saturating_sub(t.context_mib) + context;
            Forecast { mib, estimate: ctx != Some(t.ctx), grows: false, ram_mib, ram_grows }
        });
        let tuned = m.measured_mib.filter(|(with, _)| *with == drafter);
        let tuned =
            tuned.map(|(_, mib)| Forecast { mib, estimate: ctx != m.auto_ctx, grows: false, ram_mib, ram_grows });
        taken.or(tuned).unwrap_or_else(|| {
            if let Some(room) = room {
                // the engine fills the card up to the margin
                let mib = room.card.saturating_sub(room.keep);
                return Forecast { mib, estimate: true, grows: false, ram_mib, ram_grows };
            }
            let extra = if drafter { (m.drafter_bytes >> 20) + hf::WORK_MIB } else { 0 };
            Forecast {
                mib: (m.memory_bytes >> 20) + hf::WORK_MIB + extra,
                estimate: true,
                grows: ctx.is_none(),
                ram_mib,
                ram_grows,
            }
        })
    }

    pub fn is_downloading(&self) -> bool {
        self.transfer.as_ref().is_some_and(Transfer::is_active)
    }

    fn begin_download(&mut self, what: Pending, done: u64) {
        let cancel = Cancel::default();
        self.transfer = Some(Transfer::new(what.clone(), Phase::Active(cancel.clone()), done));
        self.send(Job::Download { what, cancel });
    }

    /// Download on the chosen version. One download at a time.
    pub fn press_download(&mut self) {
        if let Listing::Ready(offer) = &self.listing
            && let Some(what) = offer.wanted()
        {
            self.request_download(what, 0);
        }
    }

    /// Starts a download of which `there` bytes are on the disk already.
    fn request_download(&mut self, what: Pending, there: u64) {
        if self.is_downloading() || self.held_by_update() {
            return;
        }
        // it would leave the partial files of the stopped one behind, with no button for them
        match self.transfer.as_ref().map(|t| (t.what == what, t.done, &t.phase)) {
            Some((false, _, Phase::Stopped { .. })) => {
                self.notice = Some("Another download was stopped halfway. Resume or discard it first.".into());
            }
            Some((true, done, _)) => self.begin_download(what, done),
            _ => self.begin_download(what, there),
        }
        // it goes on under Start, where the model will be
        self.show_page(Page::Home);
    }

    pub fn cancel_download(&mut self) {
        if let Some(transfer) = &mut self.transfer
            && let Phase::Active(cancel) = &transfer.phase
        {
            cancel.cancel();
            transfer.phase = Phase::Cancelling;
        }
    }

    pub fn resume_download(&mut self) {
        if self.held_by_update() {
            return;
        }
        if let Some(transfer) = &self.transfer
            && matches!(transfer.phase, Phase::Stopped { .. })
        {
            self.begin_download(transfer.what.clone(), transfer.done);
        }
    }

    /// Gives up a stopped download and its partial files.
    pub fn discard_download(&mut self) {
        if let Some(transfer) = self.transfer.take_if(|t| matches!(t.phase, Phase::Stopped { .. })) {
            self.send(Job::Discard(transfer.what));
        }
    }

    /// The finished download has been seen.
    pub fn dismiss_download(&mut self) {
        self.transfer.take_if(|t| matches!(t.phase, Phase::Done(_)));
    }

    /// Picks the model that was just downloaded.
    pub fn show_downloaded(&mut self) {
        if let Some(Transfer { phase: Phase::Done(name), .. }) = &self.transfer {
            let name = name.clone();
            self.dismiss_download();
            self.select(&name);
        }
    }

    /// Keeps the speed of a finished answer, unless it is about what is known already.
    fn remember_speed(&mut self, busy: bool, answered_tps: Option<f64>) {
        let Some(tps) = answered_tps.filter(|_| !busy) else { return };
        let Run::Running { model, .. } = &self.run else { return };
        let model = model.clone();
        let Some(known) = self.models.iter_mut().find(|m| m.name == model) else { return };
        if known.last_tps.is_none_or(|last| (tps - last).abs() > last / 10.0) {
            known.last_tps = Some(tps);
            self.send(Job::RememberSpeed { model, tps });
        }
    }

    fn read(&mut self, reading: Reading, now: Instant) {
        self.ticks.pending = false;
        if std::mem::take(&mut self.ticks.stale) {
            return;
        }
        self.gpu = reading.gpu;
        self.ram = reading.ram;
        // another engine may have taken the place of the one that is shown
        let same = |now: &State| matches!(&self.run, Run::Running { state, .. } if state.pid == now.pid);
        if reading.running.as_ref().is_some_and(same) {
            self.remember_speed(reading.live.as_ref().is_some_and(|l| l.busy), reading.answered_tps);
        }
        match (&mut self.run, reading.running) {
            // stopped and started from the command line, or it was still loading when it was seen
            (Run::Running { state, .. }, Some(now)) if now.pid != state.pid || now.own_mib != state.own_mib => {
                let overflow = spilled(reading.shared_mib, &now);
                self.show_running(now, overflow);
            }
            (Run::Running { live, tps, overflow, state, .. }, Some(_)) => {
                if let Some(sample) = &reading.live {
                    let sampled = self.meter.feed(now, sample);
                    // a short answer comes and goes between two readings: the engine knows its speed
                    *tps = if sample.busy { sampled } else { reading.answered_tps.or(sampled) };
                }
                *live = reading.live;
                *overflow = spilled(reading.shared_mib, state);
            }
            (Run::Running { model, state, .. }, None) => {
                self.run = Run::Failed {
                    model: model.clone(),
                    error: "The engine stopped on its own.".into(),
                    log: String::new(),
                    had_draft: state.label.contains("+draft"),
                };
                self.send(Job::Log);
            }
            // started from the command line while the window was open
            (Run::Idle | Run::Failed { .. }, Some(state)) => {
                let overflow = spilled(reading.shared_mib, &state);
                self.show_running(state, overflow);
            }
            (Run::Idle | Run::Failed { .. }, None)
            | (Run::Starting { .. } | Run::Measuring { .. } | Run::Stopping { .. }, _) => {}
        }
    }

    fn stopped(&mut self, stopped: Stopped) -> Next {
        let Run::Stopping { then, .. } = std::mem::replace(&mut self.run, Run::Idle) else {
            return Next::Nothing;
        };
        // a reading that is under way may still have seen the engine
        self.ticks.stale = self.ticks.pending;
        let freed =
            stopped.before.as_ref().zip(stopped.after.as_ref()).map(|(b, a)| b.used_mib.saturating_sub(a.used_mib));
        self.notice = Some(match freed {
            Some(mib) if mib > 0 => format!("Stopped. {} GB of GPU memory is free again.", gb(mib)),
            Some(_) | None => "Stopped.".into(),
        });
        if stopped.after.is_some() {
            self.gpu = stopped.after;
        }
        match then {
            Then::Nothing => Next::Nothing,
            Then::Start(model) => {
                self.begin_start(&model, false);
                Next::Nothing
            }
            Then::Quit => Next::Quit,
        }
    }

    fn begin_start(&mut self, model: &str, without_draft: bool) {
        if self.models.iter().any(|m| m.name == model && m.missing) {
            self.notice = Some(format!("The file of {model} is missing: it was moved or deleted."));
            return;
        }
        let forecast = self.models.iter().find(|m| m.name == model).and_then(|m| self.forecast(m));
        self.shared = forecast.filter(|f| f.ram_mib > 0).map(|_| model.to_string());
        let cancel = Cancel::default();
        self.notice = None;
        self.run = Run::Starting {
            model: model.to_string(),
            step: if self.llama.name.is_some() { Step::LoadingModel } else { Step::FetchingEngine },
            progress: None,
            cancel: cancel.clone(),
            without_draft,
        };
        self.send(Job::Start { model: model.to_string(), without_draft, cancel });
    }

    /// Measuring needs the card to itself, and the network.
    pub fn can_find_drafter(&self) -> bool {
        matches!(self.run, Run::Idle | Run::Failed { .. }) && !self.is_downloading()
    }

    /// Looks for a better drafter. Stop ends it.
    pub fn find_drafter(&mut self, model: &str) {
        if self.held_by_update() || !self.can_find_drafter() {
            return;
        }
        let cancel = Cancel::default();
        self.over = Over::Nothing;
        self.notice = None;
        self.run = Run::Measuring {
            model: model.to_string(),
            step: Step::FindingDrafters,
            progress: None,
            cancel: cancel.clone(),
        };
        self.send(Job::FindDrafter { model: model.to_string(), cancel });
    }

    /// The engine is on its way up or down, or being measured with: no other model can start.
    pub fn is_busy(&self) -> bool {
        matches!(self.run, Run::Starting { .. } | Run::Measuring { .. } | Run::Stopping { .. })
    }

    /// Start on a model. A second press while one start is under way does nothing.
    pub fn press_start(&mut self, model: &str, without_draft: bool) {
        if self.held_by_update() {
            return;
        }
        match &self.run {
            Run::Idle | Run::Failed { .. } => self.begin_start(model, without_draft),
            Run::Running { model: current, .. } if current != model => {
                self.dialog = Some(Dialog::Switch { from: current.clone(), to: model.to_string() });
            }
            Run::Running { .. } | Run::Starting { .. } | Run::Measuring { .. } | Run::Stopping { .. } => {}
        }
    }

    /// Stops the engine, and whatever comes after it.
    fn begin_stop(&mut self, then: Then) -> bool {
        let job = if matches!(self.run, Run::Measuring { .. }) { Job::Halt } else { Job::Stop };
        let model = match &self.run {
            Run::Starting { model, cancel, .. } | Run::Measuring { model, cancel, .. } => {
                cancel.cancel();
                model.clone()
            }
            Run::Running { model, .. } => model.clone(),
            Run::Idle | Run::Stopping { .. } | Run::Failed { .. } => return false,
        };
        self.run = Run::Stopping { model, then };
        self.send(job);
        true
    }

    /// The model starts without waiting for the comparison of the engines.
    pub fn skip_comparison(&mut self) {
        if let Run::Starting { cancel, step, .. } = &mut self.run
            && matches!(step, Step::ComparingEngines { .. })
        {
            cancel.skip();
            *step = Step::LoadingModel;
        }
    }

    pub fn compare_again(&mut self, model: &str) {
        self.send(Job::CompareAgain(model.to_string()));
    }

    /// Stop is one click, also while the model is still loading.
    pub fn press_stop(&mut self) {
        self.begin_stop(Then::Nothing);
    }

    /// Stops the running model and starts it again with the options it has now.
    pub fn press_restart(&mut self) {
        if self.held_by_update() {
            return;
        }
        if let Run::Running { model, .. } = &self.run {
            let model = model.clone();
            self.over = Over::Nothing;
            // a model that works is not stopped for one that would be refused
            match self.models.iter().find(|m| m.name == model).and_then(|m| self.cannot_start(m)) {
                Some(why) => self.notice = Some(format!("It keeps running: it could not start again. {why}")),
                None => {
                    self.begin_stop(Then::Start(model));
                }
            }
        }
    }

    /// "Stop X and start Y" was accepted.
    pub fn confirm_switch(&mut self) {
        let Some(Dialog::Switch { to, .. }) = self.dialog.take() else { return };
        if self.held_by_update() {
            return;
        }
        match &mut self.run {
            Run::Stopping { then, .. } => *then = Then::Start(to),
            // the other one ended by itself while the question was open
            Run::Idle | Run::Failed { .. } => self.begin_start(&to, false),
            Run::Starting { .. } | Run::Running { .. } | Run::Measuring { .. } => {
                self.begin_stop(Then::Start(to));
            }
        }
    }

    pub fn dismiss_dialog(&mut self) {
        self.dialog = None;
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// The window was asked to close. True: close now. False: a question is shown, or ember
    /// quits by itself once the engine has stopped.
    pub fn close_requested(&mut self) -> bool {
        match &mut self.run {
            Run::Idle | Run::Failed { .. } => {
                let downloading = self.is_downloading();
                if downloading {
                    self.dialog = Some(Dialog::CloseWhileDownloading);
                }
                !downloading
            }
            Run::Starting { .. } | Run::Running { .. } => {
                self.dialog = Some(Dialog::CloseWhileRunning);
                false
            }
            // nothing worth a question is lost: the search can be started again
            Run::Measuring { .. } => {
                self.begin_stop(Then::Quit);
                false
            }
            Run::Stopping { then, .. } => {
                *then = Then::Quit;
                false
            }
        }
    }

    /// The answer to the close question.
    pub fn close_choice(&mut self, keep_running: bool) -> Next {
        self.dialog = None;
        if keep_running {
            self.in_tray = true;
            return Next::HideToTray;
        }
        if self.begin_stop(Then::Quit) { Next::Nothing } else { Next::Quit }
    }

    /// "Quit" to the question about the running download.
    pub fn quit_download(&mut self) -> Next {
        self.dialog = None;
        self.cancel_download();
        Next::Quit
    }

    /// "Stop the model and quit" from the tray icon.
    pub fn tray_stop(&mut self) -> Next {
        if let Run::Stopping { then, .. } = &mut self.run {
            *then = Then::Quit;
            return Next::Nothing;
        }
        self.close_choice(false)
    }

    /// The window is visible again.
    pub fn shown(&mut self) {
        self.in_tray = false;
    }

    pub fn add(&mut self, path: PathBuf) {
        self.send(Job::Add(path));
    }

    /// Files dropped on the window: every model file among them is added.
    pub fn drop_files(&mut self, files: &[PathBuf]) {
        self.over = Over::Nothing;
        for file in files {
            if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf")) {
                self.add(file.clone());
            }
        }
    }

    /// Whole minutes the running model has been up.
    pub fn up_minutes(&self) -> Option<u64> {
        match &self.run {
            Run::Running { state, .. } => Some(self.now_unix.saturating_sub(state.started_unix) / 60),
            _ => None,
        }
    }

    /// Remove on a model. For a file ember downloaded it first asks what becomes of the file.
    pub fn remove(&mut self, model: &str) {
        self.over = Over::Nothing;
        if self.active_model() == Some(model) {
            self.notice = Some(format!("Stop {model} before removing it."));
        } else if self.models.iter().any(|m| m.name == model && m.downloaded && !m.missing) {
            self.dialog = Some(Dialog::Remove { model: model.to_string() });
        } else {
            self.begin_remove(model.to_string(), false);
        }
    }

    pub fn confirm_remove(&mut self, delete_files: bool) {
        if let Some(Dialog::Remove { model }) = self.dialog.take() {
            self.begin_remove(model, delete_files);
        }
    }

    fn begin_remove(&mut self, model: String, delete_files: bool) {
        // a removal that fails replaces this line with its reason
        self.notice = Some(if delete_files {
            format!("Removed {model} and deleted its files.")
        } else {
            "Removed. The file stays on disk.".into()
        });
        self.send(Job::Remove { model, delete_files });
    }

    /// What the file dialog came back with.
    pub fn file_chosen(&mut self, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(path)) => self.add(path),
            Ok(None) => {}
            Err(why) => self.notice = Some(format!("The file dialog could not open: {why}")),
        }
    }

    /// One line for the person, from something the window itself tried.
    pub fn say(&mut self, text: String) {
        self.notice = Some(text);
    }

    /// A choice for one model, or None for the default.
    pub fn choose(&mut self, model: &str, own: Own) {
        self.send(Job::Choose { model: model.to_string(), own });
    }

    /// Changes what counts for all models. `done` is false while a slider is still being dragged.
    pub fn change_prefs(&mut self, change: impl FnOnce(&mut Prefs), done: bool) {
        change(&mut self.prefs);
        if done {
            self.send(Job::SetPrefs(self.prefs.clone()));
        }
    }

    pub fn update_engine(&mut self, kind: Kind) {
        if self.held_by_update() {
            return;
        }
        let engine = self.engine_mut(kind);
        if let Update::Ready(to) = &engine.update {
            engine.update = Update::Fetching { to: to.clone(), percent: 0 };
            self.send(Job::UpdateEngine(kind));
        }
    }

    fn engine_updated(&mut self, kind: Kind, done: Result<String, String>) {
        let update = &mut self.engine_mut(kind).update;
        match done {
            Ok(_) => *update = Update::Newest,
            Err(_) => update.failed(),
        }
        self.notice = Some(match done {
            Ok(name) if matches!(self.run, Run::Running { .. }) => {
                format!("Updated to {}. It counts from the next start.", engine_words((kind, &name)))
            }
            Ok(name) => format!("Updated to {}.", engine_words((kind, &name))),
            Err(why) => format!("{} could not be updated: {}", kind.name(), first_line(&why)),
        });
    }

    /// "Check for updates".
    pub fn press_look_for_update(&mut self) {
        if matches!(self.update, Update::Unknown | Update::Newest) {
            self.update = Update::Looking;
            self.send(Job::LookForUpdate);
        }
    }

    /// The same for an engine.
    pub fn press_look_for_engine(&mut self, kind: Kind) {
        let update = &mut self.engine_mut(kind).update;
        if matches!(update, Update::Unknown | Update::Newest) {
            *update = Update::Looking;
            self.send(Job::LookForEngine(kind));
        }
    }

    /// Why this model cannot be started now, if it cannot.
    pub fn cannot_start(&self, m: &ModelInfo) -> Option<String> {
        let room = self.room()?;
        if self.fit_alone_of(m) == Some(Fit::TooBig) {
            return Some(hf::too_big(m.memory_bytes, m.experts, &room));
        }
        // the model has room, but not with the context and the drafter that were chosen
        let ctx = m.ctx.filter(|_| self.fit_alone_of(m).is_some_and(Fit::on_card))?;
        let lacks = self.forecast(m)?.mib.checked_sub(room.card).filter(|mib| *mib > 0)?;
        Some(run::too_much_beside(ctx, m.drafter.is_some(), &format!("{} GB are missing", gb(lacks))))
    }

    /// The contexts offered for a model: doublings up to what it was made for, and that itself.
    pub fn contexts(m: &ModelInfo) -> Vec<u32> {
        const MOST: u32 = 1 << 18;
        let most = m.max_ctx.unwrap_or(131_072).min(MOST);
        (13..=18).map(|n| 1 << n).filter(|ctx| *ctx < most).chain([most]).collect()
    }

    pub fn refresh(&self) {
        self.send(Job::Refresh);
    }

    /// Asks for a fresh reading, unless the last one has not come back yet.
    pub fn tick(&mut self) {
        self.read_with(Job::Tick);
    }

    /// The same while only the tray icon shows: is the engine still there?
    pub fn watch(&mut self) {
        self.read_with(Job::Watch);
    }

    fn read_with(&mut self, job: Job) {
        if !self.ticks.pending {
            self.ticks.pending = true;
            self.send(job);
        }
    }
}
