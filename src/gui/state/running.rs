//! Starting and stopping a model, and what is read from it while it runs.

use super::{AppState, Dialog, Job, Next, Over, Then};
use crate::events::{Cancel, Step};
use crate::fit::{self, Fit};
use crate::gui::core::{ModelInfo, Reading};
use crate::http::gb;
use crate::paths::{Kind, State};
use crate::run::{self, Started, Stopped};
use crate::server::{Live, SpeedMeter};
use crate::{engine, memory, opencode};
use std::time::Instant;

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

/// How much of the engine spilled into system RAM, when that can be read.
pub(super) fn spilled(shared_mib: Option<u64>, engine: &State) -> Option<u64> {
    shared_mib.map(|mib| memory::overflow(Some(mib), engine.host_mib))
}

impl AppState {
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
            && self.picked().is_some_and(|m| m.engine.kind(m.race.as_ref().map(|(winner, _)| *winner)) == Kind::Flyx);
        known(Kind::Flyx).filter(|_| on_flyx).or_else(|| known(Kind::Llama))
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
        Some(ModelInfo { name: name.to_string(), family: opencode::family(name, ""), ..ModelInfo::default() })
    }

    pub(super) fn show_running(&mut self, state: State, overflow: Option<u64>) {
        // the first start fetches the engine
        self.engine_mut(state.kind).name = Some(state.engine.clone());
        self.meter = SpeedMeter::default();
        self.remember_taken(&state);
        self.shared = state.shares_ram.then(|| state.model.clone());
        self.run = Run::Running { model: state.model.clone(), state: Box::new(state), live: None, tps: None, overflow };
    }

    pub(super) fn started(&mut self, started: Started) {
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

    /// Keeps the speed of a finished answer, unless it is about what is known already.
    pub(super) fn remember_speed(&mut self, busy: bool, answered_tps: Option<f64>) {
        let Some(tps) = answered_tps.filter(|_| !busy) else { return };
        let Run::Running { model, .. } = &self.run else { return };
        let model = model.clone();
        let Some(known) = self.models.iter_mut().find(|m| m.name == model) else { return };
        if known.last_tps.is_none_or(|last| (tps - last).abs() > last / 10.0) {
            known.last_tps = Some(tps);
            self.send(Job::RememberSpeed { model, tps });
        }
    }

    pub(super) fn read(&mut self, reading: Reading, now: Instant) {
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
                    had_draft: state.drafter,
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

    pub(super) fn stopped(&mut self, stopped: Stopped) -> Next {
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

    pub(super) fn begin_start(&mut self, model: &str, without_draft: bool) {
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
    pub(super) fn begin_stop(&mut self, then: Then) -> bool {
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

    /// "Stop the model and quit" from the tray icon.
    pub fn tray_stop(&mut self) -> Next {
        if let Run::Stopping { then, .. } = &mut self.run {
            *then = Then::Quit;
            return Next::Nothing;
        }
        self.close_choice(false)
    }

    /// Whole minutes the running model has been up.
    pub fn up_minutes(&self) -> Option<u64> {
        match &self.run {
            Run::Running { state, .. } => Some(self.now_unix.saturating_sub(state.started_unix) / 60),
            _ => None,
        }
    }

    /// Why this model cannot be started now, if it cannot.
    pub fn cannot_start(&self, m: &ModelInfo) -> Option<String> {
        if self.is_busy() {
            // what the model on its way up or down holds cannot be told from other programs now
            return None;
        }
        let room = self.room().filter(|_| m.extra_args.is_empty())?;
        if self.fit_alone_of(m) == Some(Fit::TooBig) {
            return Some(fit::too_big(m.memory_bytes, m.experts, &room));
        }
        // the model has room, but not with the context and the drafter that were chosen
        let ctx = m.ctx.filter(|_| self.fit_alone_of(m).is_some_and(Fit::on_card))?;
        let lacks = self.forecast(m)?.mib.checked_sub(room.card).filter(|mib| *mib > 0)?;
        Some(run::too_much_beside(ctx, m.drafter.is_some(), &format!("{} GB are missing", gb(lacks))))
    }
}
