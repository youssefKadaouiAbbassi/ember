//! Everything the window knows and every decision it takes. Views read this and call its action
//! functions; they never call the core. Work goes out as `Job`s and comes back as `Msg`s.

use super::core::{ModelInfo, Reading, Snapshot};
use crate::events::{Cancel, Event, Step};
use crate::gpu::Gpu;
use crate::hf::{self, Fit, Pending, Version};
use crate::memory::{self, Part, Segment};
use crate::paths::State;
use crate::run::{Started, Stopped};
use crate::server::{Live, SpeedMeter};
use rune::TextEdit;
use rune_kit::CopyButtonState;
use rune_kit::shell::PaneState;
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
    Running {
        model: String,
        state: Box<State>,
        live: Option<Live>,
        /// Speed of the current answer, or of the last one.
        tps: Option<f64>,
        /// The model spilled into system RAM.
        overflow: bool,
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
    Models,
    Download,
}

/// What is pointed at, where that changes what is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Nothing,
    /// The pointer or the keyboard is on the memory bar: its parts are listed.
    MemoryBar,
    /// A model file is being dragged over the window.
    WindowWithFile,
}

/// What the Download page shows under the paste box.
#[derive(Clone, Debug, PartialEq)]
pub enum Listing {
    Empty,
    Loading { repo: String, file: Option<String> },
    Ready(Offer),
    Failed(String),
}

/// The versions of one model, and what is chosen among them.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub repo: String,
    pub versions: Vec<Version>,
    pub chosen: usize,
    pub images: bool,
    pub drafter: bool,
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

/// The one download, shown in the sidebar.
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
    /// Read the end of the engine's log.
    Log,
    Add(PathBuf),
    SetCompanions {
        model: String,
        images: bool,
        drafter: bool,
    },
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
    Stop,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Snapshot(Box<Snapshot>),
    Reading(Reading),
    Event(Event),
    Started(Box<Started>),
    StartFailed { error: String, log: String },
    Stopped(Stopped),
    Log(String),
    Added(Result<String, String>),
    Listed { repo: String, found: Result<Vec<Version>, String> },
    Transfer(Event),
    Downloaded(Result<String, String>),
    Failed(String),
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
    /// It has not come back yet.
    pending: bool,
}

pub struct AppState {
    pub page: Page,
    /// The model whose page is shown. Read it through `selected`.
    selected: Option<String>,
    /// The sidebar's width, and whether it is open.
    pub sidebar: PaneState,
    /// The copy button beside the address, while it says "copied".
    pub copy: CopyButtonState,
    /// The paste box.
    pub link: TextEdit,
    pub listing: Listing,
    pub transfer: Option<Transfer>,
    /// A model link found on the clipboard, offered under the paste box.
    pub clipboard: Option<String>,
    pub over: Over,
    pub models: Vec<ModelInfo>,
    pub engine: Option<String>,
    pub gpu: Option<Gpu>,
    pub safety_mib: u64,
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
    jobs: JobSink,
    meter: SpeedMeter,
}

/// MiB as GB with one decimal, the way every size is shown.
pub fn gb(mib: u64) -> String {
    format!("{:.1}", mib as f64 / 1024.0)
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

impl AppState {
    pub fn new(jobs: JobSink) -> AppState {
        AppState {
            page: Page::Models,
            selected: None,
            sidebar: PaneState::new(276.0).range(216.0, 360.0),
            copy: CopyButtonState::new(),
            link: TextEdit::new(""),
            listing: Listing::Empty,
            transfer: None,
            clipboard: None,
            over: Over::Nothing,
            models: Vec::new(),
            engine: None,
            gpu: None,
            safety_mib: 0,
            run: Run::Idle,
            dialog: None,
            notice: None,
            in_tray: false,
            loaded: false,
            now_unix: 0,
            ticks: Ticks::default(),
            jobs,
            meter: SpeedMeter::default(),
        }
    }

    /// The model whose page is shown.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Shows a model's page.
    pub fn select(&mut self, model: &str) {
        self.selected = Some(model.to_string());
        self.show_page(Page::Models);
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

    fn send(&self, job: Job) {
        (self.jobs)(job);
    }

    /// The model the slot is busy with, whatever it is doing.
    pub fn active_model(&self) -> Option<&str> {
        match &self.run {
            Run::Idle | Run::Failed { .. } => None,
            Run::Starting { model, .. } | Run::Running { model, .. } | Run::Stopping { model, .. } => Some(model),
        }
    }

    /// The slot, when it is about this model.
    pub fn slot(&self, name: &str) -> Option<&Run> {
        let owner = match &self.run {
            Run::Idle => None,
            Run::Starting { model, .. }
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
            images: None,
            drafter: None,
            found_images: None,
            found_drafter: None,
            measured_tps: None,
            missing: false,
            downloaded: false,
        })
    }

    /// The memory strip's blocks, or nothing when the card cannot be read.
    pub fn strip(&self) -> Option<Vec<Segment>> {
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        let (own, report) = match &self.run {
            Run::Running { state, .. } => (state.own_mib, state.report.as_ref()),
            Run::Idle | Run::Starting { .. } | Run::Stopping { .. } | Run::Failed { .. } => (None, None),
        };
        Some(memory::segments(gpu.total_mib, gpu.used_mib, own, report))
    }

    fn show_running(&mut self, state: State, overflow: bool) {
        self.meter = SpeedMeter::default();
        self.run = Run::Running { model: state.model.clone(), state: Box::new(state), live: None, tps: None, overflow };
    }

    /// Takes in a result from the core. `now` is when it arrived.
    pub fn apply(&mut self, msg: Msg, now: Instant) -> Next {
        match msg {
            Msg::Snapshot(snap) => self.snapshot(*snap),
            Msg::Reading(reading) => {
                self.read(reading, now);
                if self.selected.is_none() {
                    self.settle_selection();
                }
            }
            Msg::Event(event) => {
                if let Run::Starting { step, progress, .. } = &mut self.run {
                    match event {
                        Event::Step(to) => (*step, *progress) = (to, None),
                        Event::Progress { done, total } => *progress = Some((done, total)),
                        Event::File(_) | Event::Note(_) => {}
                    }
                }
            }
            Msg::Started(started) => {
                // pressed Stop meanwhile: the stop that is under way ends this engine too
                if matches!(self.run, Run::Starting { .. }) {
                    self.notice = match started.layers {
                        Some((on_gpu, all)) if on_gpu < all => Some(format!(
                            "Only {on_gpu} of {all} layers fit on the GPU. The rest runs on the CPU and is slower."
                        )),
                        _ if started.on_cpu => {
                            Some("The engine did not put the model on the GPU. Update the NVIDIA driver.".into())
                        }
                        _ => None,
                    };
                    if started.gpu_after.is_some() {
                        self.gpu = started.gpu_after;
                    }
                    self.show_running(started.state, memory::overflowed(started.shared_mib));
                }
            }
            Msg::StartFailed { error, log } => {
                if let Run::Starting { model, without_draft, .. } = &self.run {
                    let had_draft =
                        !without_draft && self.models.iter().any(|m| &m.name == model && m.drafter.is_some());
                    self.run = Run::Failed { model: model.clone(), error: first_line(&error), log, had_draft };
                }
            }
            Msg::Stopped(stopped) => return self.stopped(stopped),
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
            Msg::Added(Err(text)) => self.notice = Some(text),
            Msg::Listed { repo, found } => self.listed(&repo, found),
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
                    // elsewhere a toast offers to open it
                    if self.page == Page::Download {
                        self.show_downloaded();
                    }
                }
            }
            Msg::Failed(text) => {
                // a stop that failed leaves the slot unknown: the snapshot that follows settles it
                if matches!(self.run, Run::Stopping { .. }) {
                    self.run = Run::Idle;
                }
                self.notice = Some(text);
            }
        }
        Next::Nothing
    }

    /// Takes in the list of models, the card and what runs or was left half downloaded.
    fn snapshot(&mut self, snap: Snapshot) {
        self.models = snap.models;
        self.engine = snap.engine;
        self.gpu = snap.gpu;
        self.safety_mib = snap.safety_mib;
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
            self.show_running(state, false);
        }
        self.settle_selection();
    }

    /// What other programs hold on the card now, or 2 GB when it cannot be read.
    pub fn others_mib(&self) -> u64 {
        const UNKNOWN: u64 = 2048;
        self.strip().map_or(UNKNOWN, |parts| parts.iter().filter(|s| s.part == Part::Other).map(|s| s.mib).sum())
    }

    /// The card's memory without what other programs hold: what a model can have.
    pub fn card_free_mib(&self) -> Option<u64> {
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        Some(gpu.total_mib.saturating_sub(self.others_mib()))
    }

    pub fn fit_of(&self, version: &Version) -> Option<Fit> {
        Some(hf::fit(version, self.card_free_mib()?, self.safety_mib))
    }

    pub fn best_of(&self, versions: &[Version]) -> Option<usize> {
        hf::best_fit(versions, self.card_free_mib()?, self.safety_mib)
    }

    pub fn show_page(&mut self, page: Page) {
        self.page = page;
    }

    /// What the clipboard held when the Download page was opened.
    pub fn clipboard_read(&mut self, text: &str) {
        // a bare "owner/name" could be anything: only a real link is offered
        let link = text.trim();
        let offered = link.contains("://") && hf::parse_link(link).is_ok() && link != self.link.text;
        self.clipboard = offered.then(|| link.to_string());
    }

    pub fn use_clipboard(&mut self) {
        if let Some(link) = self.clipboard.take() {
            self.link = TextEdit::new(link);
            self.look_up();
        }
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
        self.clipboard = None;
        match hf::parse_link(&self.link.text) {
            Ok(link) => {
                self.listing = Listing::Loading { repo: link.repo.clone(), file: link.file };
                self.send(Job::List { repo: link.repo });
            }
            Err(why) => self.listing = Listing::Failed(why),
        }
    }

    fn listed(&mut self, repo: &str, found: Result<Vec<Version>, String>) {
        // an answer about a model that is no longer the one asked for
        let Listing::Loading { repo: asked, file } = &self.listing else { return };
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
                Listing::Ready(Offer { repo: repo.to_string(), versions, chosen, images: true, drafter: true })
            }
            Err(why) => Listing::Failed(why),
        };
    }

    /// The order the versions are shown in: the best fit, the others that fit, the tight ones, then
    /// those that are too big, each from large to small.
    pub fn version_order(&self, versions: &[Version]) -> Vec<usize> {
        let best = self.best_of(versions);
        let mut order: Vec<usize> = (0..versions.len()).collect();
        // versions come largest first and the sort keeps that
        order.sort_by_key(|&i| match self.fit_of(&versions[i]) {
            _ if best == Some(i) => 0,
            Some(Fit::WithDrafter | Fit::Fits) | None => 1,
            Some(Fit::Tight) => 2,
            Some(Fit::TooBig) => 3,
        });
        order
    }

    pub fn choose_version(&mut self, index: usize) {
        if let Listing::Ready(offer) = &mut self.listing
            && index < offer.versions.len()
        {
            offer.chosen = index;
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

    /// The chosen version, unless a download is under way or it is the one the strip already shows.
    pub fn downloadable(&self) -> Option<&Offer> {
        let Listing::Ready(offer) = &self.listing else { return None };
        let shown = self.transfer.as_ref().is_some_and(|t| t.is_active() || Some(&t.what) == offer.wanted().as_ref());
        (!shown).then_some(offer)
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
        if self.is_downloading() {
            return;
        }
        if let Listing::Ready(offer) = &self.listing
            && let Some(what) = offer.wanted()
        {
            let done = self.transfer.as_ref().filter(|t| t.what == what).map_or(0, |t| t.done);
            self.begin_download(what, done);
        }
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

    /// Opens the page of the model that was just downloaded.
    pub fn show_downloaded(&mut self) {
        if let Some(Transfer { phase: Phase::Done(name), .. }) = &self.transfer {
            let name = name.clone();
            self.dismiss_download();
            self.select(&name);
        }
    }

    fn read(&mut self, reading: Reading, now: Instant) {
        self.ticks.pending = false;
        self.gpu = reading.gpu;
        match (&mut self.run, reading.running) {
            (Run::Running { live, tps, overflow, .. }, Some(_)) => {
                if let Some(sample) = &reading.live {
                    let sampled = self.meter.feed(now, sample);
                    // a short answer comes and goes between two readings: the engine knows its speed
                    *tps = if sample.busy { sampled } else { reading.answered_tps.or(sampled) };
                }
                *live = reading.live;
                *overflow = memory::overflowed(reading.shared_mib);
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
                self.show_running(state, memory::overflowed(reading.shared_mib));
            }
            (Run::Idle | Run::Failed { .. }, None) | (Run::Starting { .. } | Run::Stopping { .. }, _) => {}
        }
    }

    fn stopped(&mut self, stopped: Stopped) -> Next {
        let Run::Stopping { then, .. } = std::mem::replace(&mut self.run, Run::Idle) else {
            return Next::Nothing;
        };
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
        let cancel = Cancel::default();
        self.notice = None;
        self.run = Run::Starting {
            model: model.to_string(),
            step: if self.engine.is_some() { Step::LoadingModel } else { Step::FetchingEngine },
            progress: None,
            cancel: cancel.clone(),
            without_draft,
        };
        self.send(Job::Start { model: model.to_string(), without_draft, cancel });
    }

    /// The engine is on its way up or down: no other model can start.
    pub fn is_busy(&self) -> bool {
        matches!(self.run, Run::Starting { .. } | Run::Stopping { .. })
    }

    /// Start on a model. A second press while one start is under way does nothing.
    pub fn press_start(&mut self, model: &str, without_draft: bool) {
        match &self.run {
            Run::Idle | Run::Failed { .. } => self.begin_start(model, without_draft),
            Run::Running { model: current, .. } if current != model => {
                self.dialog = Some(Dialog::Switch { from: current.clone(), to: model.to_string() });
            }
            Run::Running { .. } | Run::Starting { .. } | Run::Stopping { .. } => {}
        }
    }

    /// Stops the engine, and whatever comes after it.
    fn begin_stop(&mut self, then: Then) -> bool {
        let model = match &self.run {
            Run::Starting { model, cancel, .. } => {
                cancel.cancel();
                model.clone()
            }
            Run::Running { model, .. } => model.clone(),
            Run::Idle | Run::Stopping { .. } | Run::Failed { .. } => return false,
        };
        self.run = Run::Stopping { model, then };
        self.send(Job::Stop);
        true
    }

    /// Stop is one click, also while the model is still loading.
    pub fn press_stop(&mut self) {
        self.begin_stop(Then::Nothing);
    }

    /// "Stop X and start Y" was accepted.
    pub fn confirm_switch(&mut self) {
        if let Some(Dialog::Switch { to, .. }) = self.dialog.take() {
            self.begin_stop(Then::Start(to));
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
        if self.begin_stop(Then::Quit) {
            return Next::Nothing;
        }
        match &mut self.run {
            Run::Stopping { then, .. } => {
                *then = Then::Quit;
                Next::Nothing
            }
            Run::Idle | Run::Failed { .. } | Run::Starting { .. } | Run::Running { .. } => Next::Quit,
        }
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
            Run::Idle | Run::Starting { .. } | Run::Stopping { .. } | Run::Failed { .. } => None,
        }
    }

    /// Remove on a model. For a file ember downloaded it first asks what becomes of the file.
    pub fn remove(&mut self, model: &str) {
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

    pub fn set_companions(&mut self, model: &str, images: bool, drafter: bool) {
        self.send(Job::SetCompanions { model: model.to_string(), images, drafter });
    }

    pub fn refresh(&self) {
        self.send(Job::Refresh);
    }

    /// Asks for a fresh reading, unless the last one has not come back yet.
    pub fn tick(&mut self) {
        if !self.ticks.pending {
            self.ticks.pending = true;
            self.send(Job::Tick);
        }
    }
}
