//! The seam between the window and ember's core. The window only ever talks to `Core`, so its
//! logic can be tested against a fake one, with no GPU and no network.

use crate::engine::Newer;
use crate::events::{Cancel, Event};
use crate::gguf;
use crate::gpu::{self, Gpu, Ram};
use crate::hf::{self, Pending, Version};
use crate::paths::{self, Choice, Config, Defaults, Kind, ModelEntry, State};
use crate::run::{self, StartRequest, Started, Stopped};
use crate::server::{self, Live, Spec};
use crate::update::{self, Release};
use crate::{drafter, engine, install, models, opencode, race, tune};
use anyhow::{Result, bail};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One registered model, as a row shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelInfo {
    pub own: Chosen,
    pub name: String,
    /// Full path of the model file.
    pub file: String,
    pub size_bytes: u64,
    /// The part of it that has to be in memory while the model runs. The rest is its word table.
    pub memory_bytes: u64,
    /// File name of the image projector in use.
    pub images: Option<String>,
    /// Its size. It is kept in normal RAM.
    pub images_bytes: u64,
    /// File name of the draft model in use.
    pub drafter: Option<String>,
    /// The projector that turning images on would use: the one in use, else the one in the model's folder.
    pub found_images: Option<String>,
    pub found_drafter: Option<String>,
    /// There is a drafter inside the model's own file, and whether it is on.
    pub built_in_drafter: Option<bool>,
    /// Speed of the best measured result, when the model was measured.
    pub measured_tps: Option<f64>,
    /// How fast it answered last.
    pub last_tps: Option<f64>,
    /// Normal RAM it took before, on the engine it would start on.
    pub taken_ram_mib: Option<u64>,
    /// The same while the card held it whole.
    pub ram_beside_mib: Option<u64>,
    /// See `gguf::Meta::has_experts`.
    pub experts: bool,
    /// Whose model it is, as `opencode::family` names it.
    pub family: Option<String>,
    /// What the model took of the card in that result (MiB), and whether its drafter was on.
    pub measured_mib: Option<(bool, u64)>,
    /// Size of the drafter that is in use or would be used.
    pub drafter_bytes: u64,
    /// The engine it runs on: the user's choice, or the default.
    pub engine: Choice,
    /// What came of comparing the engines with it: the winner, and that in words.
    pub race: Option<(Kind, String)>,
    /// The context the user set, in tokens.
    pub ctx: Option<u32>,
    /// The measured context, which it starts with when none is set. None: as much as fits then.
    pub auto_ctx: Option<u32>,
    /// The most the model was made for, when its file says so.
    pub max_ctx: Option<u32>,
    /// The file was moved or deleted.
    pub missing: bool,
    /// The Hugging Face repository it was downloaded from.
    pub repo: Option<String>,
    /// ember downloaded it into its own folder, so it may delete it again.
    pub downloaded: bool,
    /// Its own engine arguments. With any, ember cannot tell what it needs.
    pub extra_args: Vec<String>,
}

/// What the settings page holds: what counts for all models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub defaults: Defaults,
    /// The most GPU memory a model may take. None: all that is free.
    pub vram_cap_mib: Option<u64>,
    /// What stays free on the card for other programs.
    pub safety_mib: u64,
    /// A newer ember is installed without being asked.
    pub auto_update: bool,
    /// The engines that are updated without being asked.
    pub auto_engines: BTreeSet<Kind>,
    /// Where downloads go. Only shown.
    pub models_dir: PathBuf,
}

/// Which settings of a model are its own and not the default.
#[expect(clippy::struct_excessive_bools, reason = "one for each setting")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub ctx: bool,
    pub images: bool,
    pub drafter: bool,
    pub engine: bool,
}

/// A model's own choice; None goes back to the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    /// In tokens, or `AUTO_CTX`.
    Context(Option<u32>),
    Images(Option<bool>),
    Drafter(Option<bool>),
    Engine(Option<Choice>),
}

/// Everything the window shows that changes rarely.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub models: Vec<ModelInfo>,
    /// The llama.cpp build in use, and the FLYX.
    pub engine: Option<String>,
    pub flyx: Option<String>,
    pub gpu: Option<Gpu>,
    pub running: Option<State>,
    pub prefs: Prefs,
    pub ram: Ram,
    /// A download that was started and never finished, with the bytes that already arrived.
    pub pending: Option<(Pending, u64)>,
    /// The version of ember that was last installed over an older one.
    pub installed: Option<String>,
}

/// What is read every few seconds.
#[derive(Clone, Debug)]
pub struct Reading {
    pub gpu: Option<Gpu>,
    pub ram: Ram,
    pub running: Option<State>,
    pub live: Option<Live>,
    /// Speed of the last finished answer, by the engine's own clock.
    pub answered_tps: Option<f64>,
    pub shared_mib: Option<u64>,
}

pub trait Core: Send + Sync {
    fn snapshot(&self) -> Result<Snapshot>;
    fn reading(&self) -> Reading;
    /// Only whether the engine is there: cheap enough to ask for hours.
    fn is_running(&self) -> bool;
    /// A card that only the engine can read tells which versions fit once there is an engine, so it
    /// is fetched before versions are shown. True when it was.
    fn fetch_engine_to_see_gpu(&self, on: &dyn Fn(Event)) -> bool;
    /// Registers a model file and returns the model's name.
    fn add(&self, path: &Path) -> Result<String>;
    /// A choice for one model.
    fn choose(&self, model: &str, own: Own) -> Result<()>;
    /// What counts for all models.
    fn set_prefs(&self, prefs: &Prefs) -> Result<()>;
    /// Forgets which engine was the faster one for a model.
    fn compare_again(&self, model: &str) -> Result<()>;
    /// An engine newer than the one of its kind that is in use.
    fn newer_engine(&self, kind: Kind) -> Result<Option<Newer>>;
    /// Fetches the newest engine of its kind and returns its name. `unasked`: an automatic update.
    fn update_engine(&self, kind: Kind, unasked: bool, on: &dyn Fn(Event)) -> Result<String>;
    fn remember_speed(&self, model: &str, tps: f64) -> Result<()>;
    /// Unregisters a model. Its files are deleted only when asked, and only from ember's own folder.
    fn remove(&self, model: &str, delete_files: bool) -> Result<()>;
    /// The versions of a model on Hugging Face, largest first.
    fn versions(&self, repo: &str) -> Result<Vec<Version>>;
    /// Downloads a version and registers it. Returns the model's name.
    fn download(&self, what: &Pending, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String>;
    fn discard(&self, what: &Pending) -> Result<()>;
    fn start(&self, model: &str, without_draft: bool, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started>;
    /// Looks for a better drafter on Hugging Face and measures it here. What came of it, in words.
    fn find_drafter(&self, model: &str, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String>;
    fn stop(&self) -> Result<Stopped>;
    /// Puts the running model into opencode's list. What there is to say about it, if anything.
    fn link_opencode(&self, running: &State) -> Result<Option<String>>;
    fn log_tail(&self, lines: usize) -> String;
    /// A newer ember that this one can install over itself.
    fn newer(&self) -> Result<Option<Release>>;
    /// Downloads the newer ember and starts its setup. This ember has to end then.
    fn update(&self, to: &Release, on: &dyn Fn(Event)) -> Result<()>;
}

/// ember itself.
pub struct RealCore;

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn info(cfg: &Config, own: &ModelEntry) -> ModelInfo {
    let (found_images, found_drafter) = models::companions(own);
    let model = &models::with_companions(cfg, own, (found_images.clone(), found_drafter.clone()));
    let engine = model.engine.unwrap_or_default();
    // Auto goes to llama.cpp when there are arguments for it
    let race = if model.extra_args.is_empty() {
        model.race.as_ref().filter(|race| counts(cfg, model, race)).map(|r| (r.winner, race::result(r)))
    } else {
        Some((Kind::Llama, format!("{}, because it has arguments of its own", Kind::Llama.name())))
    };
    let on_flyx = engine.kind(race.as_ref().map(|(winner, _)| *winner)) == Kind::Flyx;
    let on_its_engine = |(kind, mib): (Kind, u64)| ((kind == Kind::Flyx) == on_flyx).then_some(mib);
    // measured with llama.cpp
    let measured = tune::TuneFile::load(model).filter(|_| !on_flyx);
    let best = measured.as_ref().and_then(|t| tune::choose(&t.results, None, cfg.min_ctx).map(|i| &t.results[i]));
    let meta = gguf::read(&model.path).ok();
    let meta = meta.as_deref();
    let max_ctx = meta.and_then(gguf::Meta::ctx_train);
    ModelInfo {
        ctx: model.ctx_within(max_ctx),
        own: Chosen {
            ctx: own.ctx.is_some(),
            images: own.images.is_some(),
            drafter: own.drafter.is_some(),
            engine: own.engine.is_some(),
        },
        engine,
        race,
        auto_ctx: best.map(|r| r.settings.ctx),
        max_ctx,
        name: model.name.clone(),
        file: model.path.display().to_string(),
        size_bytes: models::size_of(&model.path),
        memory_bytes: models::in_memory(&model.path),
        images: model.mmproj.as_deref().map(file_name),
        images_bytes: model.mmproj.as_deref().and_then(|f| std::fs::metadata(f).ok()).map_or(0, |m| m.len()),
        drafter: model.draft.as_deref().map(file_name),
        found_images: found_images.as_deref().map(file_name),
        found_drafter: found_drafter.as_deref().map(file_name),
        built_in_drafter: meta.is_some_and(gguf::Meta::has_drafter).then(|| model.drafter == Some(true)),
        measured_tps: best.map(|r| r.gen_tps),
        last_tps: model.last_tps,
        taken_ram_mib: model.last_ram.and_then(on_its_engine),
        ram_beside_mib: model.last_ram_beside.and_then(on_its_engine),
        experts: meta.is_some_and(gguf::Meta::has_experts),
        family: opencode::family(&model.name, meta.map_or("", |m| m.arch())),
        measured_mib: best.and_then(|r| r.own_vram_mib.map(|mib| (r.settings.spec == Spec::Draft, mib))),
        drafter_bytes: found_drafter.and_then(|f| std::fs::metadata(f).ok()).map_or(0, |m| m.len()),
        missing: !model.path.is_file(),
        repo: model.repo.clone().filter(|_| is_ours(model)),
        downloaded: is_ours(model),
        extra_args: model.extra_args.clone(),
    }
}

/// Whether the engines would not be compared again at the next start.
fn counts(cfg: &Config, model: &ModelEntry, race: &paths::Race) -> bool {
    let tag = |kind| cfg.engine_of(kind).map(|(_, engine)| engine.tag.as_str());
    tag(Kind::Flyx).zip(tag(Kind::Llama)).is_some_and(|(flyx, llama)| race.counts(model, flyx, llama))
}

/// ember only ever deletes what it downloaded: files under its own models folder.
fn is_ours(model: &ModelEntry) -> bool {
    model.repo.is_some() && model.path.starts_with(paths::models_dir())
}

/// Deletes a removed model's files, except those another model still uses.
fn delete_files(model: &ModelEntry, others: &[ModelEntry]) -> Result<()> {
    let parts = models::parts_of(&model.path);
    models::delete_unused(parts.iter().chain(&model.mmproj).chain(&model.draft).chain(&model.best_draft), others)
}

impl Core for RealCore {
    fn snapshot(&self) -> Result<Snapshot> {
        let cfg = Config::load()?;
        Ok(Snapshot {
            models: cfg.models.iter().map(|m| info(&cfg, m)).collect(),
            gpu: gpu::query(cfg.gpu_index),
            running: server::running(),
            prefs: Prefs {
                defaults: cfg.defaults,
                vram_cap_mib: cfg.vram_cap_mib,
                safety_mib: cfg.safety_mib,
                auto_update: cfg.auto_update,
                auto_engines: cfg.newest_engines,
                models_dir: paths::models_dir(),
            },
            ram: gpu::ram(),
            pending: Pending::load().map(|p| {
                let arrived = p.arrived();
                (p, arrived)
            }),
            engine: cfg.engine,
            flyx: cfg.flyx,
            installed: cfg.installed,
        })
    }

    fn reading(&self) -> Reading {
        let gpu_index = Config::load().map_or(0, |c| c.gpu_index);
        let running = server::running();
        let (live, answered_tps) = running.as_ref().map_or((None, None), server::now);
        Reading {
            gpu: gpu::glance(gpu_index),
            ram: gpu::ram(),
            live,
            answered_tps,
            shared_mib: running.as_ref().and_then(|st| gpu::shared_mib(st.pid)),
            running,
        }
    }

    fn is_running(&self) -> bool {
        server::running().is_some()
    }

    fn fetch_engine_to_see_gpu(&self, on: &dyn Fn(Event)) -> bool {
        let Ok(mut cfg) = Config::load() else { return false };
        cfg.engine.is_none()
            && gpu::query(cfg.gpu_index).is_none()
            && engine::active(&mut cfg, &Cancel::default(), on).is_ok()
    }

    fn add(&self, path: &Path) -> Result<String> {
        let mut cfg = Config::load()?;
        Ok(models::add(&mut cfg, path, None, None, None, None)?.name)
    }

    fn choose(&self, model: &str, own: Own) -> Result<()> {
        Config::edit_model(model, |m| match own {
            Own::Context(ctx) => m.ctx = ctx,
            Own::Images(on) => m.images = on,
            Own::Drafter(on) => m.drafter = on,
            Own::Engine(engine) => m.engine = engine,
        })
    }

    fn compare_again(&self, model: &str) -> Result<()> {
        Config::edit_model(model, |m| m.race = None)
    }

    fn set_prefs(&self, prefs: &Prefs) -> Result<()> {
        Config::update(|c| {
            c.defaults = prefs.defaults.clone();
            (c.vram_cap_mib, c.safety_mib) = (prefs.vram_cap_mib, prefs.safety_mib);
            c.auto_update = prefs.auto_update;
            c.newest_engines.clone_from(&prefs.auto_engines);
        })?;
        Ok(())
    }

    fn newer_engine(&self, kind: Kind) -> Result<Option<Newer>> {
        engine::newer(&Config::load()?, kind)
    }

    fn update_engine(&self, kind: Kind, unasked: bool, on: &dyn Fn(Event)) -> Result<String> {
        engine::update(kind, unasked, on)
    }

    fn remember_speed(&self, model: &str, tps: f64) -> Result<()> {
        Config::edit_model(model, |m| m.last_tps = Some(tps))
    }

    fn remove(&self, model: &str, delete: bool) -> Result<()> {
        if server::running().is_some_and(|st| st.model == model) {
            bail!("{model} is running; stop it first");
        }
        let mut removed = None;
        let cfg = Config::update(|c| {
            if let Some(at) = c.models.iter().position(|m| m.name == model) {
                removed = Some(c.models.remove(at));
            }
            if c.default_model.as_deref() == Some(model) {
                c.default_model = c.models.first().map(|m| m.name.clone());
            }
        })?;
        let Some(removed) = removed else { bail!("no model named {model}") };
        if delete && is_ours(&removed) {
            delete_files(&removed, &cfg.models)?;
        }
        Ok(())
    }

    fn versions(&self, repo: &str) -> Result<Vec<Version>> {
        hf::list_versions(repo)
    }

    fn download(&self, what: &Pending, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
        Ok(what.run(cancel, on)?.name)
    }

    fn discard(&self, what: &Pending) -> Result<()> {
        what.discard()
    }

    fn start(&self, model: &str, without_draft: bool, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started> {
        let req = StartRequest { model: Some(model.to_string()), without_draft, ..Default::default() };
        run::start(&req, cancel, on)
    }

    fn find_drafter(&self, model: &str, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
        drafter::find(Some(model), cancel, on)
    }

    fn stop(&self) -> Result<Stopped> {
        run::stop()
    }

    fn link_opencode(&self, running: &State) -> Result<Option<String>> {
        if !opencode::link(running)?.is_some_and(|done| done.changed) {
            return Ok(None);
        }
        Ok(Some(format!(
            "{} is in opencode now. Use it with the \"ember\" agent, which asks before it runs or edits anything.",
            running.model
        )))
    }

    fn log_tail(&self, lines: usize) -> String {
        server::log_tail(&paths::logs_dir().join("server.log"), lines)
    }

    fn newer(&self) -> Result<Option<Release>> {
        if !install::runs_installed() {
            bail!("this copy of ember was not installed, so it does not update itself");
        }
        update::check()
    }

    fn update(&self, to: &Release, on: &dyn Fn(Event)) -> Result<()> {
        update::apply(to, &Cancel::default(), on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_with_arguments_of_its_own_is_said_to_stay_on_llama_cpp() {
        let mut model = ModelEntry { name: "m".into(), path: "/nowhere/m.gguf".into(), ..Default::default() };
        let auto = |model: &ModelEntry| info(&Config::default(), model).race;
        assert_eq!(auto(&model), None, "to be compared");
        model.extra_args = vec!["--threads".into(), "8".into()];
        assert_eq!(auto(&model).map(|(winner, _)| winner), Some(Kind::Llama));
    }
}
