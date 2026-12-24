//! The seam between the window and ember's core. The window only ever talks to `Core`, so its
//! logic can be tested against a fake one, with no GPU and no network.
#![cfg_attr(not(test), expect(dead_code, reason = "wired to the window with the views, in the next commit"))]

use crate::events::{Cancel, Event};
use crate::gpu::{self, Gpu};
use crate::paths::{self, Config, ModelEntry, State};
use crate::run::{self, StartRequest, Started, Stopped};
use crate::server::{self, Live};
use crate::{models, tune};
use anyhow::{Result, bail};
use std::path::Path;

/// One registered model, as a row shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelInfo {
    pub name: String,
    /// Full path of the model file.
    pub file: String,
    pub size_bytes: u64,
    /// File name of the image projector in use.
    pub images: Option<String>,
    /// File name of the draft model in use.
    pub drafter: Option<String>,
    /// The projector that turning images on would use: the one in use, else the one in the model's folder.
    pub found_images: Option<String>,
    pub found_drafter: Option<String>,
    /// Speed of the best measured result, when the model was measured.
    pub measured_tps: Option<f64>,
    /// The file was moved or deleted.
    pub missing: bool,
}

/// Everything the window shows that changes rarely.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub models: Vec<ModelInfo>,
    pub engine: Option<String>,
    pub gpu: Option<Gpu>,
    pub running: Option<State>,
    pub safety_mib: u64,
}

/// What is read every few seconds.
#[derive(Clone, Debug)]
pub struct Reading {
    pub gpu: Option<Gpu>,
    pub running: Option<State>,
    pub live: Option<Live>,
    pub shared_mib: Option<u64>,
}

pub trait Core: Send + Sync {
    fn snapshot(&self) -> Result<Snapshot>;
    fn reading(&self) -> Reading;
    /// Registers a model file and returns the model's name.
    fn add(&self, path: &Path) -> Result<String>;
    fn set_companions(&self, model: &str, images: bool, drafter: bool) -> Result<()>;
    /// Unregisters a model. Never deletes a file.
    fn remove(&self, model: &str) -> Result<()>;
    fn start(&self, model: &str, without_draft: bool, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started>;
    fn stop(&self) -> Result<Stopped>;
    fn log_tail(&self, lines: usize) -> String;
}

/// ember itself.
pub struct RealCore;

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn info(cfg: &Config, model: &ModelEntry) -> ModelInfo {
    let (found_images, found_drafter) = models::discover(&model.path);
    let measured = tune::TuneFile::load(model);
    let best =
        measured.as_ref().and_then(|t| tune::choose(&t.results, None, cfg.min_ctx).map(|i| t.results[i].gen_tps));
    ModelInfo {
        name: model.name.clone(),
        file: model.path.display().to_string(),
        size_bytes: std::fs::metadata(&model.path).map_or(0, |m| m.len()),
        images: model.mmproj.as_deref().map(file_name),
        drafter: model.draft.as_deref().map(file_name),
        found_images: model.mmproj.clone().or(found_images).as_deref().map(file_name),
        found_drafter: model.draft.clone().or(found_drafter).as_deref().map(file_name),
        measured_tps: best,
        missing: !model.path.is_file(),
    }
}

impl Core for RealCore {
    fn snapshot(&self) -> Result<Snapshot> {
        let cfg = Config::load()?;
        Ok(Snapshot {
            models: cfg.models.iter().map(|m| info(&cfg, m)).collect(),
            gpu: gpu::query(cfg.gpu_index),
            running: server::running(),
            safety_mib: cfg.safety_mib,
            engine: cfg.engine,
        })
    }

    fn reading(&self) -> Reading {
        let gpu_index = Config::load().map_or(0, |c| c.gpu_index);
        let running = server::running();
        Reading {
            gpu: gpu::query(gpu_index),
            live: running.as_ref().and_then(|st| server::live(st.port)),
            shared_mib: running.as_ref().and_then(|st| gpu::shared_mib(st.pid)),
            running,
        }
    }

    fn add(&self, path: &Path) -> Result<String> {
        let mut cfg = Config::load()?;
        Ok(models::add(&mut cfg, path, None, None, None, None)?.name)
    }

    fn set_companions(&self, model: &str, images: bool, drafter: bool) -> Result<()> {
        let cfg = Config::load()?;
        let Some(entry) = cfg.models.iter().find(|m| m.name == model) else {
            bail!("no model named {model}");
        };
        let (found_images, found_drafter) = models::discover(&entry.path);
        Config::update(|c| {
            if let Some(m) = c.models.iter_mut().find(|m| m.name == model) {
                m.mmproj = if images { m.mmproj.take().or(found_images) } else { None };
                m.draft = if drafter { m.draft.take().or(found_drafter) } else { None };
            }
        })?;
        Ok(())
    }

    fn remove(&self, model: &str) -> Result<()> {
        if server::running().is_some_and(|st| st.model == model) {
            bail!("{model} is running; stop it first");
        }
        let mut known = false;
        Config::update(|c| {
            let before = c.models.len();
            c.models.retain(|m| m.name != model);
            known = c.models.len() < before;
            if c.default_model.as_deref() == Some(model) {
                c.default_model = c.models.first().map(|m| m.name.clone());
            }
        })?;
        if !known {
            bail!("no model named {model}");
        }
        Ok(())
    }

    fn start(&self, model: &str, without_draft: bool, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started> {
        let req = StartRequest {
            model: Some(model.to_string()),
            ctx: None,
            kv: None,
            spec: None,
            vision: None,
            port: None,
            extra: Vec::new(),
            without_draft,
        };
        run::start(&req, cancel, on)
    }

    fn stop(&self) -> Result<Stopped> {
        run::stop()
    }

    fn log_tail(&self, lines: usize) -> String {
        server::log_tail(&paths::logs_dir().join("server.log"), lines)
    }
}
