//! Everything the window knows and every decision it takes. Views read this and call its action
//! functions; they never call the core. Work goes out as `Job`s and comes back as `Msg`s.

mod downloads;
mod forecast;
mod running;
mod updates;

use crate::engine::Newer;
use crate::events::{Cancel, Event};
use crate::gpu::{Gpu, Ram};
use crate::gui::core::{ModelInfo, Own, Prefs, Reading, Snapshot};
use crate::hf::{Pending, Version};
use crate::http::first_line;
pub use crate::http::gb;
use crate::paths::Kind;
use crate::run::{Started, Stopped};
use crate::server::SpeedMeter;
use crate::update::Release;
pub use downloads::{Listing, Offer, Phase, Transfer};
pub use forecast::{Forecast, Pace, RamStrip, Taken};
use rune::TextEdit;
use rune_kit::CopyButtonState;
use rune_kit::headless::SelectState;
pub use running::Run;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
pub use updates::{Engine, Update, engine_version, engine_words};

/// Where jobs go: the app runs each on a worker thread.
pub type JobSink = Arc<dyn Fn(Job) + Send + Sync>;

/// What to do once the engine has stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    Nothing,
    Start(String),
    Quit,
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
    UpdateEngine {
        kind: Kind,
        /// An automatic update.
        unasked: bool,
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

fn percent_of(done: u64, total: u64) -> u64 {
    (done * 100).checked_div(total).unwrap_or(0)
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

    fn send(&self, job: Job) {
        (self.jobs)(job);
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
                self.engine_mut(kind).failed = false;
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

    pub fn show_page(&mut self, page: Page) {
        self.page = page;
    }

    /// The registered model in the picker.
    pub fn picked(&self) -> Option<&ModelInfo> {
        let name = self.selected()?;
        self.models.iter().find(|m| m.name == name)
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
