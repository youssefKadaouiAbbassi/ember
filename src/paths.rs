//! Where ember keeps its files, and the config and state it stores there.

use crate::memory::MemoryReport;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn user_home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| ".".into())
}

/// Lets a test point ember at a folder of its own without touching the process environment,
/// which every test thread shares.
#[cfg(test)]
pub mod test_home {
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local! {
        static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }
    pub fn set(dir: Option<PathBuf>) {
        HOME.with(|h| *h.borrow_mut() = dir);
    }
    pub fn get() -> Option<PathBuf> {
        HOME.with(|h| h.borrow().clone())
    }
}

/// Root of everything ember stores. `EMBER_HOME` overrides the per-user default.
pub fn home() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = test_home::get() {
        return dir;
    }
    if let Some(p) = std::env::var_os("EMBER_HOME") {
        return PathBuf::from(p);
    }
    if cfg!(windows)
        && let Some(p) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(p).join("ember");
    }
    if cfg!(target_os = "macos") {
        return user_home().join("Library").join("Application Support").join("ember");
    }
    if let Some(p) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(p).join("ember");
    }
    user_home().join(".local").join("share").join("ember")
}

pub fn engines_dir() -> PathBuf {
    home().join("engines")
}
pub fn models_dir() -> PathBuf {
    home().join("models")
}
pub fn logs_dir() -> PathBuf {
    home().join("logs")
}
pub fn tune_file(model: &str) -> PathBuf {
    home().join("tune").join(format!("{}.json", slug(model)))
}
pub fn config_file() -> PathBuf {
    home().join("config.json")
}
fn state_file() -> PathBuf {
    home().join("state.json")
}
/// The engines that were stopped because somebody asked for it.
fn stopped_file() -> PathBuf {
    home().join("stopped.json")
}

/// Lowercase letters, digits and dashes only: safe as a file name, an API alias and a config key.
/// Letters of other alphabets become a short code, so that two such names stay two names.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '.' {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() || s.chars().any(|c| !c.is_ascii() && c.is_alphanumeric()) {
        let code = Sha256::digest(s).iter().take(4).fold(0u32, |n, byte| n << 8 | u32::from(*byte));
        return format!("{out}-{code:08x}").trim_start_matches('-').to_string();
    }
    out.to_string()
}

/// The programs that can run a model.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// llama.cpp: opens every model, on every GPU
    #[default]
    Llama,
    /// FLYX: faster with some models, for NVIDIA cards
    Flyx,
}

/// Which of them to use for a model.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// the faster one, found by comparing them once
    #[default]
    Auto,
    /// llama.cpp
    Llama,
    /// FLYX, for NVIDIA cards
    Flyx,
}

impl Choice {
    /// The engine it comes to. `winner` is the one that was faster, when they were compared.
    pub fn kind(self, winner: Option<Kind>) -> Kind {
        match self {
            Choice::Auto => winner.unwrap_or_default(),
            Choice::Llama => Kind::Llama,
            Choice::Flyx => Kind::Flyx,
        }
    }
}

/// How the engines did with a model on this GPU, and with what: when that changes, it says nothing.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Race {
    pub winner: Kind,
    /// The versions that were compared.
    pub flyx: String,
    pub llama: String,
    pub draft: Option<PathBuf>,
    /// The drafters were on.
    pub drafts: bool,
    pub ctx: Option<u32>,
    /// Tokens a second over all prompts, waiting included. None: it did not run.
    pub flyx_tps: Option<f64>,
    pub llama_tps: Option<f64>,
    /// Why there was no comparison, or why the faster one did not win.
    pub why: Option<String>,
}

impl Race {
    /// Whether it still counts for `model` as it is started now, with these versions.
    pub fn counts(&self, model: &ModelEntry, flyx: &str, llama: &str) -> bool {
        // llama.cpp has a new build every few hours, which changes little. Only one that could not run the model
        // may do so now, unless FLYX refused it too or the comparison was skipped
        let same_llama = self.llama == llama || self.llama_tps.is_some() || self.flyx_tps.is_none();
        let same = (&self.draft, Some(self.drafts), self.ctx) == (&model.draft, model.drafter, model.ctx);
        same && self.flyx == flyx && same_llama
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EngineEntry {
    #[serde(default)]
    pub kind: Kind,
    /// Absolute path of the program.
    pub server: PathBuf,
    pub tag: String,
    pub source: String,
    /// When it was downloaded. For one from before this was noted it counts from now.
    #[serde(default = "crate::run::now_unix")]
    pub fetched_unix: u64,
    /// An automatic update brought it, so a later one may delete it.
    #[serde(default)]
    pub unasked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ModelEntry {
    pub name: String,
    pub path: PathBuf,
    pub mmproj: Option<PathBuf>,
    pub draft: Option<PathBuf>,
    /// The drafter that won on this GPU: what switching the drafter on uses, before any beside the model.
    pub best_draft: Option<PathBuf>,
    pub repo: Option<String>,
    /// This model's own choices. None: it follows `Config::defaults`.
    /// Context to start with, in tokens; `AUTO_CTX` for as much as fits.
    pub ctx: Option<u32>,
    /// Read images, with the projector there is for it.
    pub images: Option<bool>,
    /// Use the drafter there is for it.
    pub drafter: Option<bool>,
    pub engine: Option<Choice>,
    pub race: Option<Race>,
    /// How fast it answered last in the window, in tokens a second.
    pub last_tps: Option<f64>,
    /// Normal RAM (MiB) it took when it was last started, and on which engine: they share a model out differently.
    /// While a part of it was there by design.
    pub last_ram: Option<(Kind, u64)>,
    /// The same while the card held it whole: what the engine keeps beside that.
    pub last_ram_beside: Option<(Kind, u64)>,
    /// Extra llama-server arguments always added for this model.
    pub extra_args: Vec<String>,
}

impl ModelEntry {
    /// The context to start with, no more than the model was made for: a default can be.
    pub fn ctx_within(&self, train: Option<u32>) -> Option<u32> {
        self.ctx.map(|ctx| ctx.min(train.unwrap_or(u32::MAX)))
    }
}

/// A model's own choice of "Auto" where the default is a size.
pub const AUTO_CTX: u32 = 0;

/// What every model uses that has no choice of its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Defaults {
    /// In tokens. None: as much as fits.
    pub ctx: Option<u32>,
    pub images: bool,
    pub drafter: bool,
    pub engine: Choice,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults { ctx: None, images: true, drafter: true, engine: Choice::Auto }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// The llama.cpp build in use.
    pub engine: Option<String>,
    /// The FLYX in use, once there is one.
    pub flyx: Option<String>,
    pub engines: BTreeMap<String, EngineEntry>,
    pub models: Vec<ModelEntry>,
    pub default_model: Option<String>,
    pub port: u16,
    /// GPU memory (MiB) that must stay free after the model is loaded.
    pub safety_mib: u64,
    /// The most GPU memory (MiB) a model may take. None: all that is free.
    pub vram_cap_mib: Option<u64>,
    pub defaults: Defaults,
    /// The window installs a newer ember without being asked.
    pub auto_update: bool,
    /// The engines it always keeps at the newest build. Up to alpha.23 this was `auto_engines`, empty unless asked for.
    pub newest_engines: BTreeSet<Kind>,
    /// The version of ember that was last installed over an older one.
    pub installed: Option<String>,
    /// The last engine that was downloaded and did not run here.
    pub broken_engine: Option<String>,
    /// False in a config from before models had defaults to follow: see `models::settle_old`.
    #[serde(default)]
    pub settled: bool,
    /// Smallest context ember accepts when picking settings.
    pub min_ctx: u32,
    pub gpu_index: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            engine: None,
            flyx: None,
            engines: BTreeMap::new(),
            models: Vec::new(),
            default_model: None,
            port: 9931,
            safety_mib: 512,
            vram_cap_mib: None,
            defaults: Defaults::default(),
            auto_update: false,
            newest_engines: [Kind::Llama, Kind::Flyx].into(),
            installed: None,
            broken_engine: None,
            settled: true,
            min_ctx: 16384,
            gpu_index: 0,
        }
    }
}

/// The server ember started, if any.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct State {
    pub pid: u32,
    #[serde(default)]
    pub kind: Kind,
    /// When that process started. None: written by an ember up to 0.2.0-alpha.10.
    #[serde(default)]
    pub born: Option<u64>,
    pub port: u16,
    pub model: String,
    pub alias: String,
    pub engine: String,
    pub ctx: u32,
    pub label: String,
    /// It guesses ahead with a drafter that has a file of its own.
    #[serde(default)]
    pub drafter: bool,
    pub vision: bool,
    /// The model's family, for its logo in opencode.
    #[serde(default)]
    pub family: Option<String>,
    pub started_unix: u64,
    pub log: PathBuf,
    /// GPU memory the engine took when it loaded (MiB), other programs excluded.
    #[serde(default)]
    pub own_mib: Option<u64>,
    /// The engine's own account of where that memory went.
    #[serde(default)]
    pub report: Option<MemoryReport>,
    /// Working memory the engine keeps in system RAM on purpose. Windows counts it as shared too.
    #[serde(default)]
    pub host_mib: u64,
    /// The chat's part of that, for an engine that says how large it is later: see `server::Live::host_mib`.
    #[serde(default)]
    pub chat_host_mib: u64,
    /// Normal RAM that went when it was loaded (MiB).
    #[serde(default)]
    pub ram_mib: u64,
    /// It is bigger than the card and part of it is in normal RAM by design.
    #[serde(default)]
    pub shares_ram: bool,
}

pub fn load_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(serde_json::from_str(&s).with_context(|| format!("{} is not valid", path.display()))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    save_text(path, &serde_json::to_string_pretty(value)?)
}

/// Write through a temporary file so a crash never leaves a half-written file. A link stays a
/// link, and who may read the file stays as it was.
pub fn save_text(path: &Path, text: &str) -> Result<()> {
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    // on the disk before it gets its name: a power cut must not leave an empty file
    File::create(&tmp)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all()))
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    if let Ok(old) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, old.permissions())?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

fn lock_file(path: &Path) -> Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    let open = File::options().create(true).write(true).truncate(false).open(path);
    open.with_context(|| format!("cannot write {}", path.display()))
}

/// Waits for the turn at a job that only one ember may do at a time, the window and terminals alike.
/// The turn ends when the file is dropped. None: `give_up`, which gets the time waited, said so.
pub fn turn_at(job: &str, give_up: &dyn Fn(Duration) -> bool) -> Result<Option<File>> {
    let file = lock_file(&home().join(format!("{job}.lock")))?;
    let began = Instant::now();
    while let Err(TryLockError::WouldBlock) = file.try_lock() {
        if give_up(began.elapsed()) {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(Some(file))
}

/// Read the newest copy on disk, change it, write it back: a change made from a copy read
/// earlier cannot undo what another part of ember saved since.
fn update_file<T: Default + Serialize + DeserializeOwned>(path: &Path, change: impl FnOnce(&mut T)) -> Result<T> {
    // the window's jobs run side by side, and terminals beside them: one change at a time
    let turn = lock_file(&path.with_extension("lock"))?;
    // a disk that knows no locks still takes the change
    turn.lock().ok();
    let mut value: T = load_json(path)?.unwrap_or_default();
    change(&mut value);
    save_json(path, &value)?;
    Ok(value)
}

impl Config {
    /// The engine of this kind that is in use.
    pub fn engine_of(&self, kind: Kind) -> Option<(&String, &EngineEntry)> {
        let name = match kind {
            Kind::Llama => self.engine.as_ref(),
            Kind::Flyx => self.flyx.as_ref(),
        };
        self.engines.get_key_value(name?)
    }
    pub fn use_engine(&mut self, kind: Kind, name: Option<String>) {
        match kind {
            Kind::Llama => self.engine = name,
            Kind::Flyx => self.flyx = name,
        }
    }
    pub fn load() -> Result<Config> {
        Ok(load_json(&config_file())?.unwrap_or_default())
    }
    /// Apply `change` to the config on disk and return the result.
    pub fn update(change: impl FnOnce(&mut Config)) -> Result<Config> {
        update_file(&config_file(), change)
    }
    /// Changes one model in the config on disk. One that was removed meanwhile stays removed.
    pub fn edit_model(name: &str, change: impl FnOnce(&mut ModelEntry)) -> Result<()> {
        Config::update(|c| {
            if let Some(m) = c.models.iter_mut().find(|m| m.name == name) {
                change(m);
            }
        })?;
        Ok(())
    }
}

impl State {
    pub fn load() -> Result<Option<State>> {
        load_json(&state_file())
    }
    pub fn save(&self) -> Result<()> {
        save_json(&state_file(), self)
    }
    pub fn clear() {
        let _ = std::fs::remove_file(state_file());
    }
    /// Notes, before they end, that these engines did not fail but were stopped.
    pub fn note_stopped(pids: &[u32]) {
        // without the note a start under way takes the stop for a failure, which is no reason not to stop
        save_json(&stopped_file(), &pids).ok();
    }
    pub fn was_stopped(pid: u32) -> bool {
        load_json::<Vec<u32>>(&stopped_file()).ok().flatten().is_some_and(|pids| pids.contains(&pid))
    }
    /// Numbers of processes are used again: older notes say nothing about an engine that starts now.
    pub fn forget_stopped() {
        std::fs::remove_file(stopped_file()).ok();
    }
    /// Forgets the engine with this pid, unless another one was started since.
    pub fn clear_of(pid: u32) {
        if State::load().ok().flatten().is_some_and(|s| s.pid == pid) {
            State::clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_safe_for_files_and_aliases() {
        assert_eq!(slug("Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M"), "muse-glimmer-1.5-30b-uncensored-q3-k-m");
        assert_eq!(slug("  a//b  "), "a-b");
        let (one, other) = (slug("модель-Q4"), slug("другая-Q4"));
        assert!(one.starts_with("q4-") && one != other, "{one} {other}");
        assert!(!slug("模型").is_empty() && !slug("..//").contains('/'));
    }

    #[test]
    fn updates_from_two_stale_copies_both_survive() {
        let dir = std::env::temp_dir().join(format!("ember-paths-test-{}", std::process::id()));
        let file = dir.join("config.json");
        update_file(&file, |c: &mut Config| c.port = 1234).unwrap();
        update_file(&file, |c: &mut Config| c.safety_mib = 777).unwrap();
        let c: Config = load_json(&file).unwrap().unwrap();
        assert_eq!((c.port, c.safety_mib), (1234, 777));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn many_changes_at_once_all_survive() {
        let dir = std::env::temp_dir().join(format!("ember-paths-many-{}", std::process::id()));
        let file = dir.join("config.json");
        std::thread::scope(|scope| {
            for n in 0..8 {
                let file = &file;
                scope.spawn(move || {
                    for _ in 0..5 {
                        update_file(file, |c: &mut Config| {
                            c.models.push(ModelEntry { name: format!("m{n}"), ..Default::default() });
                        })
                        .unwrap();
                    }
                });
            }
        });
        let c: Config = load_json(&file).unwrap().unwrap();
        assert_eq!(c.models.len(), 40);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn one_job_has_one_turn_at_a_time() {
        let dir = std::env::temp_dir().join(format!("ember-turn-{}", std::process::id()));
        test_home::set(Some(dir.clone()));
        let first = turn_at("start", &|_| true).unwrap();
        assert!(first.is_some());
        assert!(turn_at("start", &|waited| waited > Duration::from_millis(150)).unwrap().is_none());
        assert!(turn_at("engines", &|_| true).unwrap().is_some(), "another job");
        drop(first);
        // a program that another test starts at this moment holds a copy of the file until it runs
        assert!(turn_at("start", &|waited| waited > Duration::from_secs(5)).unwrap().is_some());
        test_home::set(None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_state_file_from_0_1_still_loads() {
        let old = r#"{"pid":1,"port":9931,"model":"m","alias":"m","engine":"e","ctx":8192,"label":"l","vision":false,
            "args":[],"started_unix":0,"log":"x"}"#;
        let st: State = serde_json::from_str(old).unwrap();
        assert_eq!((st.own_mib, st.report), (None, None));
    }

    #[test]
    fn old_config_without_new_fields_still_loads() {
        let c: Config = serde_json::from_str(r#"{"port": 1234}"#).unwrap();
        assert_eq!(c.port, 1234);
        assert_eq!(c.min_ctx, 16384);
        assert_eq!(c.safety_mib, 512);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_stays_a_link_and_stays_private() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("ember-link-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, link) = (dir.join("real.json"), dir.join("link.json"));
        std::fs::write(&real, "{}").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        save_json(&link, &7).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "7");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }
}
