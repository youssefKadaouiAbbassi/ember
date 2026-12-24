//! Everything the window knows and every decision it takes. Views read this and call its action
//! functions; they never call the core. Work goes out as `Job`s and comes back as `Msg`s.
#![cfg_attr(not(test), expect(dead_code, reason = "wired to the window with the views, in the next commit"))]

use super::core::{ModelInfo, Reading, Snapshot};
use crate::events::{Cancel, Event, Step};
use crate::gpu::Gpu;
use crate::memory::{self, Segment};
use crate::paths::State;
use crate::run::{Started, Stopped};
use crate::server::{Live, SpeedMeter};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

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
    Remove(String),
    Start {
        model: String,
        without_draft: bool,
        cancel: Cancel,
    },
    Stop,
}

#[derive(Clone, Debug)]
pub enum Msg {
    Snapshot(Snapshot),
    Reading(Reading),
    Event(Event),
    Started(Box<Started>),
    StartFailed { error: String, log: String },
    Stopped(Stopped),
    Log(String),
    Added(Result<String, String>),
    Failed(String),
}

/// What the app must do after a message or a choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    Quit,
    HideToTray,
}

pub struct AppState {
    pub models: Vec<ModelInfo>,
    pub engine: Option<String>,
    pub gpu: Option<Gpu>,
    pub safety_mib: u64,
    pub run: Run,
    pub dialog: Option<Dialog>,
    /// One line about the last thing that happened.
    pub notice: Option<String>,
    /// The model whose row menu is open.
    pub menu: Option<String>,
    /// The window is hidden and a tray icon stands for it.
    pub in_tray: bool,
    /// The first snapshot has arrived.
    pub loaded: bool,
    jobs: JobSink,
    meter: SpeedMeter,
    tick_pending: bool,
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
            models: Vec::new(),
            engine: None,
            gpu: None,
            safety_mib: 0,
            run: Run::Idle,
            dialog: None,
            notice: None,
            menu: None,
            in_tray: false,
            loaded: false,
            jobs,
            meter: SpeedMeter::default(),
            tick_pending: false,
        }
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
            Msg::Snapshot(snap) => {
                self.models = snap.models;
                self.engine = snap.engine;
                self.gpu = snap.gpu;
                self.safety_mib = snap.safety_mib;
                self.loaded = true;
                if let Some(state) = snap.running
                    && matches!(self.run, Run::Idle | Run::Failed { .. })
                {
                    self.show_running(state, false);
                }
            }
            Msg::Reading(reading) => self.read(reading, now),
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
                self.send(Job::Refresh);
            }
            Msg::Added(Err(text)) => self.notice = Some(text),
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

    fn read(&mut self, reading: Reading, now: Instant) {
        self.tick_pending = false;
        self.gpu = reading.gpu;
        match (&mut self.run, reading.running) {
            (Run::Running { live, tps, overflow, .. }, Some(_)) => {
                if let Some(sample) = &reading.live {
                    *tps = self.meter.feed(now, sample);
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

    /// Start on a row. A second press while one start is under way does nothing.
    pub fn press_start(&mut self, model: &str, without_draft: bool) {
        self.menu = None;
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
            Run::Idle | Run::Failed { .. } => true,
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

    pub fn remove(&mut self, model: &str) {
        self.menu = None;
        if self.active_model() == Some(model) {
            self.notice = Some(format!("Stop {model} before removing it."));
            return;
        }
        self.send(Job::Remove(model.to_string()));
    }

    pub fn set_companions(&mut self, model: &str, images: bool, drafter: bool) {
        self.send(Job::SetCompanions { model: model.to_string(), images, drafter });
    }

    pub fn toggle_menu(&mut self, model: &str) {
        self.menu = if self.menu.as_deref() == Some(model) { None } else { Some(model.to_string()) };
    }

    pub fn refresh(&self) {
        self.send(Job::Refresh);
    }

    /// Asks for a fresh reading, unless the last one has not come back yet.
    pub fn tick(&mut self) {
        if !self.tick_pending {
            self.tick_pending = true;
            self.send(Job::Tick);
        }
    }
}
