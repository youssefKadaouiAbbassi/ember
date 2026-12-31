//! Starting and stopping a model. Nothing here prints: progress goes out as events, so the
//! command line and the window can each show it their own way.

use crate::engine::Caps;
use crate::events::{Cancel, Event, Step};
use crate::fit::{self, Fit};
use crate::gpu::{self, Gpu};
use crate::paths::{self, Choice, Config, EngineEntry, Kind, ModelEntry, State};
use crate::server::{self, Experts, Settings, Spec, Vision};
use crate::{engine, gguf, memory, models, opencode, tune};
use anyhow::{Context, Result, bail};
use std::cell::Cell;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What to start. Every `None` means "what ember would pick".
#[derive(Clone, Debug, Default)]
pub struct StartRequest {
    pub model: Option<String>,
    pub engine: Option<Choice>,
    pub ctx: Option<u32>,
    pub kv: Option<String>,
    pub spec: Option<Spec>,
    pub vision: Option<Vision>,
    pub port: Option<u16>,
    /// Extra llama-server arguments for this run only.
    pub extra: Vec<String>,
    /// Leave the draft model out even when the measured best uses it.
    pub without_draft: bool,
    /// Start also when there does not seem to be enough memory.
    pub force: bool,
}

#[derive(Clone, Debug)]
pub struct Started {
    pub state: State,
    pub settings: Settings,
    /// The measured result these settings came from, when they came from one.
    pub measured: Option<tune::RunResult>,
    pub gpu_after: Option<Gpu>,
    /// Layers on the GPU / all layers, when the engine reports it.
    pub layers: Option<(u32, u32)>,
    /// System RAM used as overflow GPU memory (Windows only).
    pub shared_mib: Option<u64>,
    pub seconds: f64,
    /// The model took far less GPU memory than its size: it is running on the CPU.
    pub on_cpu: bool,
    /// What there is to say about the engine it runs on, when that was settled just now.
    pub about_engine: Option<String>,
}

impl Started {
    /// That part of the model did not fit on the card, and what helps. `chosen`: somebody chose the context.
    fn left_out(&self, chosen: bool) -> Option<String> {
        let (on_gpu, all) = self.layers.filter(|(on_gpu, all)| on_gpu < all)?;
        let drafts = self.settings.spec == Spec::Draft;
        let lacks = format!("{} of {all} layers were left out", all - on_gpu);
        if chosen {
            return Some(too_much_beside(self.settings.ctx, drafts, &lacks));
        }
        let off = if drafts { ", switch the drafter off" } else { "" };
        Some(format!("Your GPU has no room for it now: {lacks}. Close other programs{off} or pick a smaller version."))
    }
}

/// That a chosen context, with the drafter when it `drafts`, has no room beside a model that has.
pub fn too_much_beside(ctx: u32, drafts: bool, lacks: &str) -> String {
    let (what, off) = if drafts { ("and the drafter do", ", switch the drafter off,") } else { ("does", "") };
    format!(
        "A context of {}K {what} not fit on your GPU beside the model: {lacks}. Choose a smaller context{off} or take Auto.",
        ctx / 1024
    )
}

#[derive(Clone, Debug)]
pub struct Stopped {
    pub killed: Vec<u32>,
    pub before: Option<Gpu>,
    pub after: Option<Gpu>,
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn default_vision(m: &ModelEntry) -> Vision {
    if m.mmproj.is_some() { Vision::Cpu } else { Vision::Off }
}

/// Images may have been switched on or off since the model was measured.
fn vision_now(measured: Vision, m: &ModelEntry) -> Vision {
    if (measured == Vision::Off) == m.mmproj.is_none() { measured } else { default_vision(m) }
}

/// What a model has to have in memory, all its parts together.
fn size_mib(model: &Path) -> u64 {
    models::in_memory(model) >> 20
}

/// True when the model took far less GPU memory than its size: it is running on the CPU.
pub fn gpu_unused(own_mib: u64, model: &Path) -> bool {
    let size_mib = size_mib(model);
    size_mib > 1024 && own_mib < size_mib / 4
}

pub fn port_busy(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok()
}

/// Measuring uses the port of the config.
pub fn need_port(port: u16) -> Result<()> {
    if port_busy(port) {
        bail!("port {port} is in use by another program; change \"port\" in ember's config");
    }
    Ok(())
}

/// The settings to start with: the best measured result that fits right now (the one needing the
/// least memory when none fits), else safe defaults for a model that was never measured.
/// The second value is the measured result the settings were taken from unchanged.
pub fn pick_settings(
    cfg: &Config,
    model: &ModelEntry,
    tuned: Option<&tune::TuneFile>,
    avail: Option<u64>,
    without_draft: bool,
) -> Result<(Settings, Option<tune::RunResult>)> {
    let without_draft = without_draft || model.draft.is_none();
    let Some(tuned) = tuned else {
        let ctx = cfg.min_ctx.min(gguf::read(&model.path)?.ctx_train().unwrap_or(u32::MAX));
        let spec = if without_draft { Spec::None } else { Spec::Draft };
        return Ok((Settings { ctx, kv: "f16".into(), spec, vision: default_vision(model) }, None));
    };
    let plain: Vec<tune::RunResult> =
        tuned.results.iter().filter(|r| !r.settings.spec.uses_drafter_file()).cloned().collect();
    let results = if without_draft && plain.iter().any(tune::RunResult::usable) { &plain } else { &tuned.results };
    let pick = tune::choose(results, avail, cfg.min_ctx).or_else(|| {
        (0..results.len()).filter(|&i| results[i].usable()).min_by_key(|&i| results[i].own_vram_mib.unwrap_or(u64::MAX))
    });
    let Some(best) = pick.map(|i| &results[i]) else {
        bail!("the last `ember tune` found no working settings for {}; run it again", model.name);
    };
    if without_draft && best.settings.spec.uses_drafter_file() {
        // only drafter runs were measured: take that context, drop the drafter
        let plain = Settings {
            ctx: best.settings.ctx,
            kv: best.settings.kv.clone(),
            spec: Spec::None,
            vision: vision_now(best.settings.vision, model),
        };
        return Ok((plain, None));
    }
    let settings = Settings { vision: vision_now(best.settings.vision, model), ..best.settings.clone() };
    Ok((settings, Some(best.clone())))
}

impl StartRequest {
    /// Without a drafter, repeats are still guessed, unless something else was asked for: that costs
    /// no memory and does not slow new text down, and edited code comes many times faster.
    /// `drafter` is false when the one ember picked turned out not to fit; `built_in` is true when the
    /// model has one inside.
    fn guessing(&self, picked: Spec, drafter: bool, built_in: bool, caps: &Caps) -> Spec {
        if self.spec.is_some() {
            return picked;
        }
        match picked {
            Spec::Draft if drafter => Spec::Draft,
            Spec::None | Spec::Draft if built_in && caps.has("draft-mtp") => Spec::BuiltIn,
            Spec::None | Spec::Draft if caps.has("ngram-mod") => Spec::Ngram,
            Spec::Draft => Spec::None,
            other => other,
        }
    }

    /// A drafter or images that are asked for by name are used, also when they are switched off.
    pub fn with_what_it_names(&self, mut m: ModelEntry) -> ModelEntry {
        let (images, drafter) = models::companions(&m);
        if self.spec.is_some_and(Spec::uses_drafter_file) {
            m.draft = m.draft.or(drafter);
        }
        if self.vision.is_some_and(|v| v != Vision::Off) {
            m.mmproj = m.mmproj.or(images);
        }
        m
    }

    /// The user takes over the judgement: with `--force`, or with engine arguments ember cannot weigh.
    fn as_asked(&self, m: &ModelEntry) -> bool {
        self.force || !self.extra.is_empty() || !m.extra_args.is_empty()
    }

    /// How the model fits; an error when it cannot run at all.
    fn fit(&self, m: &ModelEntry, meta: &gguf::Meta, room: &fit::Room) -> Result<Fit> {
        let (size, experts) = (models::in_memory(&m.path), meta.has_experts());
        let fit = fit::alone(size, experts, room);
        if fit == Fit::TooBig && !self.as_asked(m) {
            bail!("{} cannot run now. {}", m.name, fit::too_big(size, experts, room));
        }
        Ok(fit)
    }

    /// The settings to start with, and the measured result they came from, if any.
    fn settings(
        &self,
        cfg: &Config,
        m: &ModelEntry,
        tuned: Option<&tune::TuneFile>,
        avail: Option<u64>,
        train: Option<u32>,
        note: &dyn Fn(&str),
    ) -> Result<(Settings, Option<tune::RunResult>)> {
        if tuned.is_none() {
            note("Not tuned yet: starting with safe defaults. Run `ember tune` once to measure the best settings.");
        }
        let (mut settings, measured) = pick_settings(cfg, m, tuned, avail, self.without_draft)?;
        if measured.as_ref().is_some_and(|r| !r.fits(avail)) {
            note("warning: other programs hold more GPU memory than when this model was tuned;");
            note("         part of it will run on the CPU and be slower. Free GPU memory or run `ember tune` again.");
        }
        self.change(&mut settings, m, train);
        let measured = measured.filter(|r| r.settings == settings);
        Ok((settings, measured))
    }

    /// What was asked for, over what ember picked.
    fn change(&self, settings: &mut Settings, m: &ModelEntry, train: Option<u32>) {
        if let Some(v) = self.ctx.or(m.ctx_within(train)) {
            settings.ctx = v;
        }
        if let Some(v) = &self.kv {
            settings.kv.clone_from(v);
        }
        if let Some(v) = self.spec {
            settings.spec = v;
        }
        if let Some(v) = self.vision {
            settings.vision = v;
        }
    }
}

/// Everything that is known before an engine is started, whichever it is.
pub struct Launch<'a> {
    pub req: &'a StartRequest,
    pub cfg: Config,
    /// llama.cpp is always there: what FLYX cannot open runs on it.
    pub llama: (String, EngineEntry),
    pub m: ModelEntry,
    pub meta: Arc<gguf::Meta>,
    pub gpu: Option<Gpu>,
    pub room: Option<fit::Room>,
    pub fit: Option<Fit>,
    pub port: u16,
    pub alias: String,
    pub log: PathBuf,
    /// The engines are being compared, so a load is only a part of that.
    pub comparing: Cell<bool>,
    pub cancel: &'a Cancel,
    pub on: &'a dyn Fn(Event),
}

/// How many jobs of this ember have the turn or wait for it.
static HERE: AtomicUsize = AtomicUsize::new(0);

struct Here;

impl Here {
    fn new() -> Here {
        HERE.fetch_add(1, Ordering::Relaxed);
        Here
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        HERE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Turn {
    // dropped first: whoever waits sees that it is free before it sees that nobody has it
    _file: File,
    _here: Here,
}

/// The turn at starting or measuring a model. Two at once would both find the card free, and only one of
/// their engines could be stopped again. It ends when the file is dropped, and what is read from the card
/// before it may be old.
pub fn take_the_card(cancel: &Cancel) -> Result<Turn> {
    const PATIENCE: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(10) };
    let here = Here::new();
    // a start of this ember that was cancelled is still ending: it may be unpacking an engine
    let give_up = |waited| cancel.is_cancelled() || (waited > PATIENCE && HERE.load(Ordering::Relaxed) < 2);
    let turn = paths::turn_at("start", &give_up)?
        .context("another ember is starting or measuring a model right now; try again when it is done")?;
    if let Some(st) = server::running() {
        bail!("{} is running; stop it first (`ember stop`)", st.model);
    }
    Ok(Turn { _file: turn, _here: here })
}

/// Start a model and wait until it answers. Installs the default engine first when there is none.
/// Cancelling stops the download or the load and returns an error.
pub fn start(req: &StartRequest, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started> {
    let _turn = take_the_card(cancel)?;
    let started = Launch::prepare(req, cancel, on).and_then(|launch| launch.with_the_best_engine());
    if cancel.stopped_elsewhere() {
        bail!("it was stopped from another window or terminal while it was starting");
    }
    let started = started?;
    let State { model, kind, ram_mib, shares_ram, .. } = &started.state;
    Config::edit_model(model, |m| {
        *(if *shares_ram { &mut m.last_ram } else { &mut m.last_ram_beside }) = Some((*kind, *ram_mib));
    })?;
    on(Event::Step(Step::Ready));
    Ok(started)
}

impl<'a> Launch<'a> {
    fn prepare(req: &'a StartRequest, cancel: &'a Cancel, on: &'a dyn Fn(Event)) -> Result<Launch<'a>> {
        let mut cfg = Config::load()?;
        let m = req.with_what_it_names(models::resolve(&mut cfg, req.model.as_deref())?);
        if !m.path.is_file() {
            bail!("model file is missing: {}", m.path.display());
        }
        let llama = engine::active(&mut cfg, cancel, on)?;
        let port = req.port.unwrap_or(cfg.port);
        if port_busy(port) {
            bail!("port {port} is already in use by another program; pass --port or change \"port\" in ember's config");
        }
        let gpu = gpu::query(cfg.gpu_index);
        let room = gpu.as_ref().map(|g| fit::Room::now(g, &cfg));
        let meta = gguf::read(&m.path)?;
        let fit = room.as_ref().map(|room| req.fit(&m, &meta, room)).transpose()?;
        let (alias, log) = (paths::slug(&m.name), paths::logs_dir().join("server.log"));
        let comparing = Cell::new(false);
        Ok(Launch { req, cfg, llama, m, meta, gpu, room, fit, port, alias, log, comparing, cancel, on })
    }

    pub fn note(&self, text: &str) {
        (self.on)(Event::Note(text.to_string()));
    }

    /// Starts one engine with these arguments and waits until the model is loaded.
    pub fn load(
        &self,
        kind: Kind,
        (name, engine): (&str, &EngineEntry),
        args: &[String],
        env: &[(&str, OsString)],
        settings: Settings,
        measured: Option<tune::RunResult>,
    ) -> Result<Started> {
        if self.cancel.is_cancelled() {
            bail!("starting was cancelled");
        }
        self.note(&format!("Starting {} ({}) on engine {name} ...", self.m.name, settings.label()));
        if !self.comparing.get() {
            (self.on)(Event::Step(Step::LoadingModel));
        }
        let began = Instant::now();
        let free_ram_mib = gpu::ram().free_mib;
        let mut child = server::spawn(&engine.server, args, env, &self.log, self.cfg.gpu_index, true)?;
        let state = State {
            pid: child.id(),
            kind,
            born: server::born(child.id()),
            port: self.port,
            model: self.m.name.clone(),
            alias: self.alias.clone(),
            engine: name.to_string(),
            ctx: settings.ctx,
            label: settings.label(),
            drafter: settings.spec.uses_drafter_file(),
            vision: settings.vision != Vision::Off,
            family: opencode::family(&self.m.name, self.meta.arch()),
            started_unix: now_unix(),
            log: self.log.clone(),
            ..State::default()
        };
        // recorded before the model is loaded, so `ember stop` works even if this wait is interrupted
        state.save()?;
        if let Err(e) = server::wait_ready(&mut child, self.port, &self.log, Duration::from_mins(15), self.cancel) {
            // that engine has ended; another start may have begun since a cancelled one
            State::clear_of(state.pid);
            self.heed_a_stop(state.pid);
            return Err(e);
        }
        server::reap(child);
        let seconds = began.elapsed().as_secs_f64();
        settle(state, settings, measured, (self.gpu.as_ref(), free_ram_mib), self.cfg.gpu_index, &self.m.path, seconds)
    }

    /// An engine that ended because somebody stopped it did not fail: nothing else is to be tried.
    pub fn heed_a_stop(&self, pid: u32) {
        server::heed_a_stop(pid, self.cancel);
    }

    /// The drafter is wanted.
    pub fn drafts(&self) -> bool {
        self.m.drafter == Some(true) && !self.req.without_draft
    }

    /// The model brings its own drafter, and that is wanted.
    pub fn built_in_drafter(&self) -> bool {
        self.drafts() && self.meta.has_drafter()
    }

    /// Starts the model with llama.cpp, with as much on the card as fits.
    pub fn llama(&self) -> Result<Started> {
        let Launch { req, cfg, m, meta, room, .. } = self;
        let caps = engine::caps(&self.llama.1)?;
        let avail = room.as_ref().map(fit::Room::avail);
        let keep = fit::Room::margin_on(room.as_ref(), cfg);
        let tuned = tune::TuneFile::load(m);
        let (settings, measured) =
            req.settings(cfg, m, tuned.as_ref(), avail, meta.ctx_train(), &|text| self.note(text))?;

        let load = |attempt: &Attempt| -> Result<Started> {
            let spec = req.guessing(settings.spec, attempt.drafter, attempt.built_in, &caps);
            let settings = Settings { ctx: attempt.ctx, spec, ..settings.clone() };
            let (port, margin) = (self.port, attempt.margin_mib);
            let mut args = server::build_args(&caps, m, &settings, port, &self.alias, margin, attempt.experts)?;
            let grows = attempt.grows && server::grow_context(&mut args, &caps, meta);
            args.extend(req.extra.iter().cloned());
            let engine = (self.llama.0.as_str(), &self.llama.1);
            let mut started = self.load(Kind::Llama, engine, &args, &[], settings, measured.clone())?;
            started.state.shares_ram = attempt.experts != Experts::Plain;
            if let Some(live) = server::now(&started.state).0.filter(|_| grows) {
                started.settings.ctx = live.ctx;
                started.state.ctx = live.ctx;
                started.state.label = started.settings.label();
            }
            started.state.save()?;
            Ok(started)
        };

        // nobody chose a context and none was measured: it is as large as the card has room for now
        let chosen = req.ctx.or(m.ctx).is_some();
        let mut attempt = Attempt {
            drafter: settings.spec == Spec::Draft && req.spec.is_none(),
            built_in: self.built_in_drafter(),
            ..Attempt::first(settings.ctx, tuned.is_none() && !chosen, keep)
        }
        .sharing(Experts::pick(&caps, meta, models::in_memory(&m.path), room.as_ref()), meta);
        let started = loop {
            let started = match load(&attempt) {
                Err(why) if !self.cancel.is_cancelled() => {
                    attempt = attempt.simpler(&caps).ok_or(why)?;
                    self.note("The engine did not start that way. Trying once more with simpler settings.");
                    continue;
                }
                other => other?,
            };
            let Some(next) = attempt.after(&started, size_mib(&m.path), keep) else {
                break started;
            };
            self.note(attempt.said_before(&next));
            stop()?;
            attempt = next;
        };
        // a model that belongs on the card whole is many times slower otherwise; one of experts only when
        // the context somebody chose is what pushed it off
        let whole = (chosen || !meta.has_experts()) && self.fit.is_some_and(Fit::on_card);
        if let Some(why) = started.left_out(chosen).filter(|_| whole && !req.as_asked(m)) {
            stop()?;
            bail!(why);
        }
        Ok(started)
    }
}

/// Notes what a started engine took and where it put the model.
fn settle(
    mut state: State,
    settings: Settings,
    measured: Option<tune::RunResult>,
    (before, free_ram_mib): (Option<&Gpu>, u64),
    gpu_index: u32,
    model: &Path,
    seconds: f64,
) -> Result<Started> {
    let gpu_after = gpu::query(gpu_index);
    let log_text = server::log_text(&state.log);
    state.report = memory::parse_report(&log_text);
    state.host_mib = memory::parse_host(&log_text);
    // other programs may have given some back while it loaded, so not less than what it holds itself
    state.ram_mib = free_ram_mib.saturating_sub(gpu::ram().free_mib).max(gpu::held_mib(state.pid));
    state.own_mib = if cfg!(target_os = "macos") {
        // the GPU shares the memory with everything else, so a difference says little
        state.report.as_ref().map(memory::MemoryReport::total)
    } else {
        gpu_after.as_ref().zip(before).map(|(a, b)| a.used_mib.saturating_sub(b.used_mib))
    };
    state.save()?;
    Ok(Started {
        on_cpu: state.own_mib.is_some_and(|own| gpu_unused(own, model)),
        shared_mib: gpu::shared_mib(state.pid),
        layers: server::parse_offload(&log_text),
        state,
        settings,
        measured,
        gpu_after,
        seconds,
        about_engine: None,
    })
}

/// GPU memory (MiB) kept free when ember chooses the context: other programs grow while it runs.
const AUTO_MARGIN_MIB: u64 = 1024;

/// How the engine is started, and what to change when that turned out badly.
#[derive(Clone, Debug, PartialEq)]
struct Attempt {
    /// The context, or the least of it when it grows.
    ctx: u32,
    grows: bool,
    margin_mib: u64,
    /// The drafter is on, and ember may switch it off.
    drafter: bool,
    /// The same for the one inside the model, which is used when there is no other.
    built_in: bool,
    experts: Experts,
}

impl Attempt {
    fn first(ctx: u32, grows: bool, safety_mib: u64) -> Attempt {
        Attempt {
            ctx,
            grows,
            margin_mib: if grows { AUTO_MARGIN_MIB.max(safety_mib) } else { safety_mib },
            drafter: false,
            built_in: false,
            experts: Experts::Plain,
        }
    }

    /// What to try when the engine would not start this way.
    fn simpler(&self, caps: &Caps) -> Option<Attempt> {
        if self.built_in && !self.drafter {
            return Some(Attempt { built_in: false, ..self.clone() });
        }
        self.experts.simpler(caps).map(|experts| Attempt { experts, ..self.clone() })
    }

    /// A model of experts that is bigger than the card gets a context by itself that leaves it fast.
    fn sharing(self, experts: Experts, model: &gguf::Meta) -> Attempt {
        if !self.grows || experts == Experts::Plain {
            return Attempt { experts, ..self };
        }
        let train = model.ctx_train().unwrap_or(u32::MAX);
        Attempt { ctx: server::SHARED_CTX.min(train).max(self.ctx), grows: false, experts, ..self }
    }

    fn said_before(&self, next: &Attempt) -> &'static str {
        if self.drafter && !next.drafter {
            "The model does not fit beside its drafter. Starting once more without the drafter."
        } else {
            "That did not fit well. Starting once more with other settings."
        }
    }

    /// What to try after `started`, if anything.
    fn after(&self, started: &Started, model_mib: u64, safety_mib: u64) -> Option<Attempt> {
        let overflow = memory::overflow(started.shared_mib, started.state.host_mib);
        let left_out = started
            .layers
            .map_or(0, |(on_gpu, all)| model_mib * u64::from(all.saturating_sub(on_gpu)) / u64::from(all.max(1)));
        self.next(started.state.ctx, left_out, overflow, safety_mib)
    }

    /// What to try after a start that got `ctx` and left `left_out_mib` of the model to the CPU.
    /// None: it is good, not ours to change, or nothing here would help.
    fn next(&self, ctx: u32, left_out_mib: u64, overflow_mib: u64, safety_mib: u64) -> Option<Attempt> {
        if !self.grows {
            return None;
        }
        if left_out_mib > 0 {
            // the whole model on the card matters more than the wider margin, and than the drafter
            return if left_out_mib <= self.margin_mib.saturating_sub(safety_mib) {
                Some(Attempt { margin_mib: safety_mib, ..self.clone() })
            } else {
                self.drafter.then(|| Attempt { drafter: false, ..self.clone() })
            };
        }
        // once: a context that does not grow is not looked at again
        (overflow_mib > 0 && ctx > self.ctx).then(|| Attempt {
            ctx: (ctx / 2).max(self.ctx),
            grows: false,
            ..self.clone()
        })
    }
}

/// Stop every engine process ember knows of and wait for the card to get its memory back.
/// `killed` is empty when nothing was running.
pub fn stop() -> Result<Stopped> {
    let cfg = Config::load()?;
    let before = gpu::query(cfg.gpu_index);
    let held = State::load().ok().flatten().and_then(|s| s.own_mib).unwrap_or(1000);
    let killed = server::stop_all()?;
    if killed.is_empty() {
        return Ok(Stopped { killed, before: before.clone(), after: before });
    }
    // the driver returns the memory a moment after the process is gone
    let mut after = gpu::query(cfg.gpu_index);
    let start = Instant::now();
    // a Mac does not show it: what its GPU may not have counts as in use all the time
    while cfg!(not(target_os = "macos"))
        && start.elapsed() < Duration::from_secs(5)
        && after.as_ref().zip(before.as_ref()).is_some_and(|(a, b)| a.used_mib + (held / 2).min(500) > b.used_mib)
    {
        std::thread::sleep(Duration::from_millis(300));
        after = gpu::query(cfg.gpu_index);
    }
    Ok(Stopped { killed, before, after })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_waits_for_a_cancelled_one_of_the_same_ember_but_not_long_for_another() {
        let home = std::env::temp_dir().join(format!("ember-turn-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        let ending = take_the_card(&Cancel::default()).unwrap();
        let end = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            drop(ending);
        });
        drop(take_the_card(&Cancel::default()).unwrap());
        end.join().unwrap();
        let theirs = paths::turn_at("start", &|_| true).unwrap();
        assert!(take_the_card(&Cancel::default()).is_err());
        drop(theirs);
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn arguments_of_its_own_let_a_model_start_that_seems_too_big() {
        let file = std::env::temp_dir().join(format!("ember-too-big-{}.gguf", std::process::id()));
        std::fs::write(&file, gguf::tests::sample("llama", 4096)).unwrap();
        let meta = gguf::read(&file).unwrap();
        let none = fit::Room { card: 0, keep: 0, ram: 0, beyond: 0 };
        let mut m = ModelEntry { name: "m".into(), path: file.clone(), ..Default::default() };
        let asked = StartRequest::default();
        assert!(asked.fit(&m, &meta, &none).is_err());
        assert!(StartRequest { force: true, ..Default::default() }.fit(&m, &meta, &none).is_ok());
        m.extra_args = vec!["--n-gpu-layers".into(), "0".into()];
        assert!(asked.fit(&m, &meta, &none).is_ok());
        std::fs::remove_file(&file).ok();
    }

    fn result(spec: Spec, tps: f64) -> tune::RunResult {
        tune::RunResult {
            settings: Settings { ctx: 65536, kv: "f16".into(), spec, vision: Vision::Off },
            ok: true,
            error: None,
            gen_tps: tps,
            prompt_tps: 0.0,
            own_vram_mib: Some(14000),
            shared_mib: None,
            spilled: false,
            offload: None,
            load_secs: 1.0,
        }
    }

    fn tuned(results: Vec<tune::RunResult>) -> tune::TuneFile {
        tune::TuneFile {
            model_path: "/m/model.gguf".into(),
            model_size: 0,
            engine: "e".into(),
            gpu: "g".into(),
            total_mib: Some(16380),
            base_used_mib: Some(300),
            tuned_unix: 0,
            draft: None,
            results,
        }
    }

    fn entry(path: &std::path::Path) -> ModelEntry {
        ModelEntry { name: "m".into(), path: path.into(), draft: Some("/m/draft.gguf".into()), ..Default::default() }
    }

    #[test]
    fn a_model_of_experts_gets_a_context_that_leaves_it_fast() {
        let mut meta = gguf::Meta::default();
        meta.kv.insert("general.architecture".into(), gguf::Value::Str("m".into()));
        meta.kv.insert("m.context_length".into(), gguf::Value::Int(262_144));
        let auto = Attempt::first(16_384, true, 512);
        let shared = auto.clone().sharing(Experts::Cached, &meta);
        assert_eq!((shared.ctx, shared.grows, shared.margin_mib), (65_536, false, 1024));
        assert_eq!(auto.clone().sharing(Experts::Plain, &meta), auto);
        let chosen = Attempt::first(32_768, false, 512).sharing(Experts::Split, &meta);
        assert_eq!(chosen.ctx, 32_768, "the user's own choice");
    }

    #[test]
    fn without_draft_drops_the_drafter_from_a_measured_pick() {
        let cfg = Config::default();
        let m = entry(std::path::Path::new("/m/model.gguf"));
        let t = tuned(vec![result(Spec::Draft, 40.0), result(Spec::None, 21.0)]);
        let (s, r) = pick_settings(&cfg, &m, Some(&t), Some(16000), true).unwrap();
        assert_eq!((s.spec, r.unwrap().gen_tps), (Spec::None, 21.0));
        let (s, r) = pick_settings(&cfg, &m, Some(&t), Some(16000), false).unwrap();
        assert_eq!((s.spec, r.unwrap().gen_tps), (Spec::Draft, 40.0));
    }

    #[test]
    fn images_switched_on_or_off_after_the_measuring_count() {
        let cfg = Config::default();
        let without = entry(std::path::Path::new("/m/model.gguf"));
        let with = ModelEntry { mmproj: Some("/m/mmproj.gguf".into()), ..without.clone() };
        for (measured, model, want) in
            [(Vision::Cpu, &without, Vision::Off), (Vision::Off, &with, Vision::Cpu), (Vision::Gpu, &with, Vision::Gpu)]
        {
            let mut one = result(Spec::None, 20.0);
            one.settings.vision = measured;
            assert_eq!(pick_settings(&cfg, model, Some(&tuned(vec![one])), None, false).unwrap().0.vision, want);
        }
    }

    #[test]
    fn without_draft_and_only_drafter_results_runs_the_pick_plain() {
        let cfg = Config::default();
        let m = entry(std::path::Path::new("/m/model.gguf"));
        let t = tuned(vec![result(Spec::Draft, 40.0), result(Spec::DraftCpu, 30.0)]);
        let (s, r) = pick_settings(&cfg, &m, Some(&t), Some(16000), true).unwrap();
        assert_eq!((s.ctx, s.spec), (65536, Spec::None));
        assert!(r.is_none(), "that combination was never measured");
        // the drafter was switched off after the measuring
        let bare = ModelEntry { draft: None, ..m };
        assert_eq!(pick_settings(&cfg, &bare, Some(&t), Some(16000), false).unwrap().0.spec, Spec::None);
    }

    #[test]
    fn an_untuned_model_gets_safe_defaults() {
        let dir = std::env::temp_dir().join(format!("ember-run-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("muse.gguf");
        std::fs::write(&path, crate::gguf::tests::sample("muse", 8192)).unwrap();
        let cfg = Config { min_ctx: 16384, ..Config::default() };
        let (s, r) = pick_settings(&cfg, &entry(&path), None, Some(16000), false).unwrap();
        assert_eq!((s.ctx, s.kv.as_str(), s.spec, s.vision), (8192, "f16", Spec::Draft, Vision::Off));
        assert!(r.is_none());
        let spec_of = |m: &ModelEntry, without| pick_settings(&cfg, m, None, Some(16000), without).unwrap().0.spec;
        assert_eq!(spec_of(&entry(&path), true), Spec::None);
        assert_eq!(spec_of(&ModelEntry { draft: None, ..entry(&path) }, false), Spec::None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn auto_keeps_a_margin_and_tries_again_when_it_fits_badly() {
        let first = Attempt::first(16384, true, 512);
        assert_eq!(first.margin_mib, 1024);
        assert_eq!(first.next(100_000, 0, 0, 512), None, "it fits");
        // a little on the CPU: the wider margin goes first, when that is enough
        let tight = first.next(16384, 400, 0, 512).unwrap();
        assert_eq!(tight, Attempt { margin_mib: 512, ..first.clone() });
        assert_eq!(tight.next(16384, 200, 0, 512), None);
        assert_eq!(first.next(16384, 4000, 0, 512), None, "loading it twice would not help");
        let drafting = Attempt { drafter: true, ..first.clone() };
        assert_eq!(drafting.next(16384, 1500, 0, 512).unwrap(), first);
        // overflow: half the context, once, and never below the least
        let half = first.next(100_000, 0, 400, 512).unwrap();
        assert_eq!((half.ctx, half.grows), (50_000, false));
        assert_eq!(half.next(50_000, 0, 400, 512), None);
        assert_eq!(first.next(20_000, 0, 400, 512).unwrap().ctx, 16384);
        assert_eq!(first.next(16384, 0, 400, 512), None);
        // a context the user chose is left alone
        assert_eq!(Attempt::first(65536, false, 512).next(65536, 3000, 900, 512), None);
    }

    #[test]
    fn repeats_are_guessed_unless_something_else_was_asked_for() {
        let caps = Caps::from_help("--spec-type none,draft-dflash,ngram-mod");
        let req = |spec| StartRequest { spec, ..Default::default() };
        let pick = |spec, drafter| req(None).guessing(spec, drafter, false, &caps);
        assert_eq!([pick(Spec::None, false), pick(Spec::Draft, true)], [Spec::Ngram, Spec::Draft]);
        assert_eq!(pick(Spec::Draft, false), Spec::Ngram, "its drafter did not fit");
        assert_eq!(pick(Spec::DraftCpu, false), Spec::DraftCpu, "measured as the best");
        assert_eq!(req(None).guessing(Spec::None, false, true, &Caps::default()), Spec::None);
        // the drafter inside the model, unless there is another that fits
        let caps = Caps::from_help("--spec-type none,draft-dflash,draft-mtp,ngram-mod");
        let pick = |spec, drafter| req(None).guessing(spec, drafter, true, &caps);
        assert_eq!([pick(Spec::None, false), pick(Spec::Draft, true)], [Spec::BuiltIn, Spec::Draft]);
        assert_eq!(pick(Spec::Draft, false), Spec::BuiltIn);
        for asked in [Spec::None, Spec::Draft] {
            assert_eq!(req(Some(asked)).guessing(asked, false, true, &caps), asked);
        }
    }

    #[test]
    fn an_engine_that_does_not_start_is_tried_without_what_may_be_too_much_for_it() {
        let caps = Caps::from_help("--load-mode MODE");
        let first = Attempt { built_in: true, experts: Experts::Cached, ..Attempt::first(16384, true, 512) };
        let second = first.simpler(&caps).unwrap();
        assert_eq!((second.built_in, second.experts), (false, Experts::Cached));
        let third = second.simpler(&caps).unwrap();
        assert_eq!(third.experts, Experts::Split);
        assert!(Attempt::first(16384, true, 512).simpler(&caps).is_none());
    }

    #[test]
    fn nothing_usable_in_the_tuning_is_an_error() {
        let mut bad = result(Spec::None, 20.0);
        bad.ok = false;
        let m = entry(std::path::Path::new("/m/model.gguf"));
        assert!(pick_settings(&Config::default(), &m, Some(&tuned(vec![bad])), Some(16000), false).is_err());
    }
}
