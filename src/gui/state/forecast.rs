//! Memory: what is taken, and what a model is expected to take.

use super::{AppState, Run};
use crate::fit::{self, Fit, Parts, Room};
use crate::gui::core::ModelInfo;
use crate::hf::Version;
use crate::memory::{self, Part, Segment};
use crate::paths::{Kind, State};

/// What a model is expected to take of the card.
#[expect(clippy::struct_excessive_bools, reason = "each one is a word in what the window says")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forecast {
    pub mib: u64,
    /// Worked out from the file sizes, because the model never ran here.
    pub estimate: bool,
    /// The context takes what is left, so this is the least.
    pub grows: bool,
    /// Normal RAM it takes beside the card.
    pub ram_mib: u64,
    /// Worked out from the file sizes, because it never ran here this way.
    pub ram_estimate: bool,
    /// A part of the model itself belongs there, by design.
    pub shares_ram: bool,
}

/// The parts of normal RAM in use, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamStrip {
    pub others: u64,
    pub model: u64,
    pub planned: u64,
    /// `planned` was not measured.
    pub estimate: bool,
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

impl AppState {
    /// The memory strip's blocks, or nothing when the card cannot be read.
    pub fn strip(&self) -> Option<Vec<Segment>> {
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        let (own, report) = match &self.run {
            Run::Running { state, .. } => (state.own_mib, state.report.as_ref()),
            _ => (None, None),
        };
        Some(memory::segments(gpu.total_mib, gpu.used_mib, own, report))
    }

    /// Normal RAM as the band shows it: what other programs hold, what the model holds, and what the selected
    /// one would take once started. Nothing where the card takes from the same memory.
    pub fn ram_strip(&self) -> Option<RamStrip> {
        let used = self.ram.total_mib.checked_sub(self.ram.free_mib).filter(|_| self.ram.total_mib > 0)?;
        let model = if let Run::Running { state, .. } = &self.run { state.ram_mib.min(used) } else { 0 };
        let (planned, estimate) = self.next_forecast().map_or((0, false), |f| (f.ram_mib, f.ram_estimate));
        Some(RamStrip { others: used - model, model, planned, estimate })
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
        Some(fit::of(version, &self.room()?))
    }

    pub fn best_of(&self, versions: &[Version]) -> Option<usize> {
        fit::best(versions, &self.room()?)
    }

    /// The memory a model can have once the running one is stopped.
    pub fn room(&self) -> Option<Room> {
        let held = if let Run::Running { state, .. } = &self.run { state.ram_mib } else { 0 };
        let gpu = self.gpu.as_ref().filter(|g| g.total_mib > 0)?;
        let free = gpu.total_mib.saturating_sub(self.others_mib());
        Some(Room::within(free, self.prefs.vram_cap_mib, self.prefs.safety_mib, self.ram.free_mib + held))
    }

    /// The forecast of the selected model, while nothing holds the card.
    pub fn next_forecast(&self) -> Option<Forecast> {
        match self.run {
            Run::Idle | Run::Failed { .. } => self.forecast(self.picked()?),
            Run::Starting { .. } | Run::Measuring { .. } | Run::Running { .. } | Run::Stopping { .. } => None,
        }
    }

    /// What a version is expected to take, alone or with its drafter.
    pub fn version_mib(version: &Version, drafter: bool) -> u64 {
        let drafter = version.drafter.as_ref().filter(|_| drafter);
        fit::needs_mib(version) + drafter.map_or(0, |d| (d.size >> 20) + fit::WORK_MIB)
    }

    pub(super) fn remember_taken(&mut self, state: &State) {
        let Some(mib) = state.own_mib else { return };
        let drafter = state.drafter;
        self.taken.retain(|t| t.model != state.model || t.drafter != drafter);
        self.taken.push(Taken {
            model: state.model.clone(),
            drafter,
            mib,
            ctx: state.ctx,
            context_mib: state.report.as_ref().map_or(0, |r| r.context),
        });
    }

    /// How a model on the disk fits, without its drafter.
    pub fn fit_alone_of(&self, m: &ModelInfo) -> Option<Fit> {
        Some(fit::alone(m.memory_bytes, m.experts, &self.room()?))
    }

    /// What a model will take once it is started: what it took before, else an estimate.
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

    /// The engine that is expected to win while the two were not compared: FLYX with experts. It does not open
    /// every other model.
    fn untried(&self, experts: bool) -> Option<Kind> {
        (experts && self.has_flyx()).then_some(Kind::Flyx)
    }

    /// The least normal RAM (MiB) a model takes, and whether its word table is a part of that.
    fn ram_least(&self, engine: Kind, parts: &Parts) -> (u64, bool) {
        let images = parts.images >> 20;
        let Some(room) = self.room() else { return (images, false) };
        if engine == Kind::Flyx && self.has_flyx() {
            return room.on_flyx(parts, !cfg!(windows));
        }
        (if parts.off_card { room.ram_for(parts.memory) } else { 0 } + images, false)
    }

    /// The same for a version that is not here yet, with its image projector or without.
    pub fn version_ram(&self, version: &Version, images: bool) -> (u64, bool) {
        let images = version.images.as_ref().filter(|_| images).map_or(0, |file| file.size);
        let off_card = version.experts && self.fit_of(version).is_some_and(|fit| !fit.on_card());
        let parts =
            Parts { memory: version.in_memory(), table: version.table, images, experts: version.experts, off_card };
        self.ram_least(self.prefs.defaults.engine.kind(self.untried(version.experts)), &parts)
    }

    /// The same if nothing has to give way.
    pub(super) fn forecast_as_set(&self, m: &ModelInfo) -> Forecast {
        let drafter = m.drafter.is_some();
        let ctx = m.ctx.or(m.auto_ctx);
        // also when there is too little normal RAM for it now: then the bar shows what is missing
        let off_card = |room: &Room| m.experts && room.ram > 0 && !fit::alone(m.memory_bytes, true, room).on_card();
        let room = self.room().filter(off_card);
        let winner = m.race.as_ref().map(|(winner, _)| *winner);
        let table = m.size_bytes.saturating_sub(m.memory_bytes);
        let parts = Parts {
            memory: m.memory_bytes,
            table,
            images: m.images_bytes,
            experts: m.experts,
            off_card: room.is_some(),
        };
        let engine = m.engine.kind(winner.or(self.untried(m.experts)));
        let on_flyx = engine == Kind::Flyx && self.has_flyx();
        let (least, _) = self.ram_least(engine, &parts);
        let shares_ram = room.is_some() || (on_flyx && m.experts);
        // FLYX takes less than before when there is no room for that now
        let fits = |mib: &u64| !on_flyx || self.room().is_none_or(|room| room.spares(*mib));
        let before = if room.is_some() { m.taken_ram_mib } else { m.ram_beside_mib }.filter(fits);
        // a limit that was lowered since leaves more to normal RAM than it took before
        let ram_mib = before.map_or(least, |before| if room.is_some() { before.max(least) } else { before });
        let ram_estimate = ram_mib > 0 && before.is_none();
        let taken = self.taken.iter().find(|t| t.model == m.name && t.drafter == drafter).map(|t| {
            // the context's part grows evenly with it, the rest stays
            let context = t.context_mib * u64::from(ctx.unwrap_or(t.ctx)) / u64::from(t.ctx.max(1));
            let mib = t.mib.saturating_sub(t.context_mib) + context;
            Forecast { mib, estimate: ctx != Some(t.ctx), grows: false, ram_mib, ram_estimate, shares_ram }
        });
        let tuned = m.measured_mib.filter(|(with, _)| *with == drafter);
        let tuned = tuned.map(|(_, mib)| Forecast {
            mib,
            estimate: ctx != m.auto_ctx,
            grows: false,
            ram_mib,
            ram_estimate,
            shares_ram,
        });
        taken.or(tuned).unwrap_or_else(|| {
            if let Some(room) = room {
                // the engine fills the card up to the margin
                let mib = room.card.saturating_sub(room.keep);
                return Forecast { mib, estimate: true, grows: false, ram_mib, ram_estimate, shares_ram };
            }
            let extra = if drafter { (m.drafter_bytes >> 20) + fit::WORK_MIB } else { 0 };
            Forecast {
                mib: (m.memory_bytes >> 20) + fit::WORK_MIB + extra,
                estimate: true,
                grows: ctx.is_none(),
                ram_mib,
                ram_estimate,
                shares_ram,
            }
        })
    }

    /// The contexts offered for a model: doublings up to what it was made for, and that itself.
    pub fn contexts(m: &ModelInfo) -> Vec<u32> {
        const MOST: u32 = 1 << 18;
        let most = m.max_ctx.unwrap_or(131_072).min(MOST);
        (13..=18).map(|n| 1 << n).filter(|ctx| *ctx < most).chain([most]).collect()
    }
}
