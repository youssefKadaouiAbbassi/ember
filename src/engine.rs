//! Engines: llama.cpp `llama-server` builds and FLYX, downloaded from GitHub releases or added from disk.
//! llama.cpp's flags change between builds, so ember reads each build's `--help` and only uses what it has.

use crate::events::{Cancel, Event, Step};
use crate::github::{self, Release};
use crate::paths::{self, Config, EngineEntry, Kind};
use crate::run::now_unix;
use crate::{download, gpu, http, server};
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};

pub const DEFAULT_REPO: &str = "ggml-org/llama.cpp";
const FLYX_REPO: &str = "enwove/flyx";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Os {
    Windows,
    Linux,
    Mac,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

impl Kind {
    /// What people call it.
    pub const fn name(self) -> &'static str {
        match self {
            Kind::Llama => "llama.cpp",
            Kind::Flyx => "FLYX",
        }
    }
    /// The program, without the ending it has on Windows.
    pub fn program(self) -> &'static str {
        match self {
            Kind::Llama => "llama-server",
            Kind::Flyx => "flyx",
        }
    }
    fn repo(self) -> &'static str {
        match self {
            Kind::Llama => DEFAULT_REPO,
            Kind::Flyx => FLYX_REPO,
        }
    }
    fn file_name(self) -> String {
        format!("{}{}", self.program(), std::env::consts::EXE_SUFFIX)
    }
}

/// The archive of a FLYX release for this machine.
pub fn pick_flyx(names: &[String], os: Os) -> Option<Picked> {
    let ending = match os {
        Os::Windows => "-windows-x86_64-cuda13.zip",
        Os::Linux => "-linux-x86_64-cuda13.tar.gz",
        Os::Mac => return None,
    };
    let main = names.iter().find(|n| n.starts_with("flyx-") && n.ends_with(ending))?.clone();
    Some(Picked { main, runtime: None, label: String::new() })
}

#[derive(Debug, PartialEq)]
pub struct Picked {
    pub main: String,
    /// Separate archive with the CUDA runtime libraries, when the release ships one.
    pub runtime: Option<String>,
    pub label: String,
}

fn version_of(name: &str) -> Option<(u32, u32, String)> {
    let rest = &name[name.find("cuda-")? + 5..];
    let text: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut parts = text.trim_end_matches('.').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor, text.trim_end_matches('.').to_string()))
}

/// Choose the release archive for this machine. `cuda` pins a CUDA version such as "12.4";
/// without it the newest one wins.
pub fn pick_assets(names: &[String], os: Os, backend: &str, cuda: Option<&str>) -> Option<Picked> {
    let os_ok = |n: &str| match os {
        Os::Windows => n.contains("-win-"),
        Os::Linux => n.contains("-ubuntu-") || n.contains("-linux-"),
        Os::Mac => n.contains("-macos-"),
    };
    let (cpu, other_cpu) = if os == Os::Mac { ("arm64", "x64") } else { ("x64", "arm64") };
    let base_ok = |n: &str| {
        os_ok(n)
            && n.contains(cpu)
            && (n.to_ascii_lowercase().ends_with(".zip") || n.to_ascii_lowercase().ends_with(".tar.gz"))
            && ![other_cpu, "s390x", "android", "snapdragon", "xcframework"].iter().any(|t| n.contains(t))
    };
    let other_backends = ["cuda", "vulkan", "sycl", "openvino", "rocm", "opencl", "zdnn", "hip", "metal"];
    let mut best: Option<(u32, u32, String, &String)> = None;
    for name in names {
        let n = name.to_lowercase();
        if !base_ok(&n) || n.starts_with("cudart") {
            continue;
        }
        let candidate = match backend {
            "cuda" => match version_of(&n) {
                Some((ma, mi, text)) if cuda.is_none_or(|want| want == text) => Some((ma, mi, text)),
                _ => None,
            },
            // the only build for a Mac runs on its GPU, and its name does not say so
            "metal" => (os == Os::Mac).then(|| (0, 0, String::new())),
            "cpu" => {
                (n.contains("-cpu-") || !other_backends.iter().any(|b| n.contains(b))).then(|| (0, 0, String::new()))
            }
            other => n.contains(other).then(|| (0, 0, String::new())),
        };
        if let Some((ma, mi, text)) = candidate
            && best.as_ref().is_none_or(|b| (ma, mi) > (b.0, b.1))
        {
            best = Some((ma, mi, text, name));
        }
    }
    let (_, _, text, main) = best?;
    let runtime = (backend == "cuda")
        .then(|| {
            names.iter().find(|name| {
                let n = name.to_lowercase();
                n.starts_with("cudart") && base_ok(&n) && version_of(&n).is_some_and(|v| v.2 == text)
            })
        })
        .flatten()
        .cloned();
    Some(Picked { main: main.clone(), runtime, label: format!("{backend}{text}") })
}

/// What a build of llama-server supports, read from its `--help` text.
#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub help: String,
    /// Made for NVIDIA cards.
    pub cuda: bool,
}

impl Caps {
    pub fn from_help(help: impl Into<String>) -> Caps {
        Caps { help: help.into(), cuda: false }
    }

    pub fn contains(&self, text: &str) -> bool {
        self.help.contains(text)
    }

    /// True when `word` appears as a whole flag or value: `--fit` does not match `--fit-target`.
    pub fn has(&self, word: &str) -> bool {
        let part = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        let mut from = 0;
        while let Some(i) = self.help[from..].find(word) {
            let (start, end) = (from + i, from + i + word.len());
            let before = self.help[..start].chars().next_back();
            let after = self.help[end..].chars().next();
            if !before.is_some_and(part) && !after.is_some_and(part) {
                return true;
            }
            from = end;
        }
        false
    }
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).ok()?.flatten() {
            let p = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(_) if entry.file_name() == name => return Some(p),
                _ => {}
            }
        }
    }
    None
}

fn extract(archive: &Path, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let file = std::fs::File::open(archive)?;
    let name = archive.to_string_lossy();
    if name.ends_with(".zip") {
        zip::ZipArchive::new(file)?.extract(dir)?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(dir)?;
    }
    Ok(())
}

/// Move every file below `from` so it sits next to the server binary.
fn flatten_into(from: &Path, to: &Path) -> Result<()> {
    let mut stack = vec![from.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d)?.flatten() {
            if entry.file_type()?.is_dir() {
                stack.push(entry.path());
            } else {
                let target = to.join(entry.file_name());
                if !target.exists() {
                    std::fs::rename(entry.path(), target)?;
                }
            }
        }
    }
    std::fs::remove_dir_all(from).ok();
    Ok(())
}

fn help_file(server: &Path) -> PathBuf {
    server.with_file_name("ember-help.txt")
}

/// Run `llama-server --help`, which also proves the binary starts on this machine.
fn probe(server: &Path) -> Result<Caps> {
    let out = crate::proc::command(server)
        .arg("--help")
        .output()
        .with_context(|| format!("cannot run {}", server.display()))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !text.contains("--port") {
        bail!(
            "{} did not print its help (exit {:?}). A missing library or an old GPU driver is the usual cause.\n{}",
            server.display(),
            out.status.code(),
            text.lines().rev().take(8).collect::<Vec<_>>().join("\n")
        );
    }
    std::fs::write(help_file(server), &text).ok();
    Ok(Caps::from_help(text))
}

/// What it said the last time, unless it was built anew since.
fn known_help(server: &Path) -> Option<String> {
    let help = help_file(server);
    let changed = |file: &Path| std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let text = std::fs::read_to_string(&help).ok()?;
    (text.contains("--port") && changed(&help) >= changed(server)).then_some(text)
}

/// Whether the engine was built for NVIDIA cards: that part of it is a library beside the program.
fn has_cuda(server: &Path) -> bool {
    let beside = server.parent().and_then(|dir| std::fs::read_dir(dir).ok());
    beside.is_some_and(|files| files.flatten().any(|f| f.file_name().to_string_lossy().contains("ggml-cuda")))
}

pub fn caps(entry: &EngineEntry) -> Result<Caps> {
    let caps = known_help(&entry.server).map_or_else(|| probe(&entry.server), |text| Ok(Caps::from_help(text)))?;
    Ok(Caps { cuda: has_cuda(&entry.server), ..caps })
}

pub struct InstallOpts {
    pub kind: Kind,
    pub repo: String,
    pub tag: Option<String>,
    pub stable: bool,
    /// None: the one for this machine's GPU.
    pub backend: Option<String>,
    pub cuda: Option<String>,
}

impl Default for InstallOpts {
    fn default() -> Self {
        InstallOpts::of(Kind::Llama)
    }
}

impl InstallOpts {
    /// The newest engine of this kind.
    pub fn of(kind: Kind) -> InstallOpts {
        InstallOpts { kind, repo: kind.repo().into(), tag: None, stable: false, backend: None, cuda: None }
    }
    /// The folder and the name of the build `label` of release `tag`.
    fn name(&self, tag: &str, label: &str) -> String {
        if self.kind == Kind::Flyx {
            return format!("flyx-{}", paths::slug(tag.trim_start_matches('v')));
        }
        let owner = self.repo.split('/').next().unwrap_or("");
        let prefix = if self.repo == DEFAULT_REPO { String::new() } else { format!("{}-", paths::slug(owner)) };
        format!("{prefix}{}-{label}", paths::slug(tag))
    }
    fn backend(&self) -> String {
        self.backend.clone().unwrap_or_else(|| gpu::backend().to_string())
    }
    /// The files of `release` for this system.
    fn pick(&self, release: &Release) -> Option<Picked> {
        let names: Vec<String> = release.assets.iter().map(|a| a.name.clone()).collect();
        match self.kind {
            Kind::Llama => pick_assets(&names, Os::current(), &self.backend(), self.cuda.as_deref()),
            Kind::Flyx => pick_flyx(&names, Os::current()),
        }
    }
    /// The newest release that has a build for this system.
    fn newest(&self) -> Result<Release> {
        github::releases(&self.repo)?
            .into_iter()
            .find(|release| self.pick(release).is_some())
            .ok_or_else(|| anyhow!("no recent release of {} has a {} build for this system", self.repo, self.backend()))
    }
}

/// A build that is newer than the one in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newer {
    pub tag: String,
    /// The one in use is old enough to say so outside the settings. llama.cpp publishes dozens of builds
    /// a day, so there is nearly always a newer one.
    pub due: bool,
    /// ember may take it without being asked, when that is switched on.
    pub unasked: bool,
}

/// After this long a newer engine is proposed.
const DUE_SECONDS: u64 = 7 * 24 * 60 * 60;

/// llama.cpp's `b13805` is build 13805, FLYX's `v0.4.3` is a version.
fn number(tag: &str) -> Option<semver::Version> {
    match tag.strip_prefix('b') {
        Some(build) => Some(semver::Version::new(build.parse().ok()?, 0, 0)),
        None => semver::Version::parse(tag.strip_prefix('v')?).ok(),
    }
}

/// Whether `newest` would only go on with what ember picked. An older build, or one for another backend, was
/// chosen by the user, and one that did not run here would not run the next time.
fn goes_on(cfg: &Config, (name, engine): (&str, &EngineEntry), opts: &InstallOpts, newest: &str, label: &str) -> bool {
    let newer_here = |e: &EngineEntry| e.kind == engine.kind && number(&e.tag) > number(&engine.tag);
    name == opts.name(&engine.tag, label)
        && !cfg.engines.values().any(newer_here)
        && cfg.broken_engine.as_ref() != Some(&opts.name(newest, label))
}

fn newer_than(engine: &EngineEntry, newest: &str, now: u64) -> Option<Newer> {
    // llama.cpp has a new build every hour or so, FLYX a version every few weeks
    let due = engine.kind == Kind::Flyx || now.saturating_sub(engine.fetched_unix) >= DUE_SECONDS;
    (newest.starts_with('b') == engine.tag.starts_with('b') && number(newest)? > number(&engine.tag)?).then(|| Newer {
        tag: newest.to_string(),
        due,
        unasked: false,
    })
}

/// Asks GitHub for a build newer than the engine of this kind that is in use.
pub fn newer(cfg: &Config, kind: Kind) -> Result<Option<Newer>> {
    let Some((name, engine)) = cfg.engine_of(kind) else { return Ok(None) };
    if engine.source != kind.repo() {
        bail!("this engine did not come from {}, so ember does not know what is newer", kind.repo());
    }
    let opts = InstallOpts::of(kind);
    let newest = opts.newest()?;
    let label = opts.pick(&newest).map_or_default(|picked| picked.label);
    let found = newer_than(engine, &newest.tag, now_unix());
    Ok(found.map(|n| Newer { unasked: n.due && goes_on(cfg, (name, engine), &opts, &n.tag, &label), ..n }))
}

/// Fetches the newest engine of this kind. After one that nobody asked for, what earlier ones of those brought
/// is deleted, except the engine that was in use until now.
pub fn update(kind: Kind, unasked: bool, on: &dyn Fn(Event)) -> Result<String> {
    let mut cfg = Config::load()?;
    let before = cfg.engine_of(kind).map(|(name, _)| name.clone());
    let name = install(&mut cfg, &InstallOpts::of(kind), &Cancel::default(), on)?;
    if unasked {
        let running = server::running().map(|state| state.engine);
        let kept = [Some(name.clone()), before, running];
        clear_unasked(&mut cfg, kind, &name, &kept)?;
    }
    Ok(name)
}

/// Notes that `new` came unasked, and deletes the others that did, except those `kept`.
fn clear_unasked(cfg: &mut Config, kind: Kind, new: &str, kept: &[Option<String>]) -> Result<()> {
    *cfg = Config::update(|c| {
        if let Some(engine) = c.engines.get_mut(new) {
            engine.unasked = true;
        }
    })?;
    let old = |(name, e): &(&String, &EngineEntry)| {
        e.kind == kind && e.unasked && !kept.iter().flatten().any(|kept| kept == *name)
    };
    let old: Vec<String> = cfg.engines.iter().filter(old).map(|(name, _)| name.clone()).collect();
    old.iter().try_for_each(|name| remove(cfg, name))
}

/// Download a build, unpack it, check that it runs and make it the active engine.
pub fn install(cfg: &mut Config, opts: &InstallOpts, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
    // a start that was cancelled can still be unpacking when the next one gets here, and so can a terminal
    let Some(_turn) = paths::turn_at("engines", &|_| cancel.is_cancelled())? else {
        bail!("the engine download was cancelled");
    };
    let backend = opts.backend();

    let mut tag = opts.tag.clone();
    if tag.is_none() && opts.stable {
        let latest = github::latest(&opts.repo)?;
        // llama.cpp's versioned releases carry only a pointer to the build they were cut from
        tag = Some(match latest.assets.iter().find(|a| a.name == "nightly-tag.txt") {
            Some(pointer) => http::get_text(&pointer.url)?.trim().to_string(),
            None => latest.tag,
        });
    }
    let release = match &tag {
        Some(t) => github::tagged(&opts.repo, t)?,
        None => opts.newest()?,
    };
    let tag = release.tag.clone();
    let picked = opts.pick(&release).ok_or_else(|| {
        anyhow!("release {tag} of {} has no {backend} build for this system (see `--backend`, `--cuda`)", opts.repo)
    })?;
    let name = opts.name(&tag, &picked.label);
    let dir = paths::engines_dir().join(&name);
    let program = opts.kind.file_name();

    let fresh = find_file(&dir, &program).is_none();
    if fresh {
        on(Event::Note(format!("Downloading engine {name} from {}", opts.repo)));
        let fetch = |file: &str, to: &Path| {
            on(Event::File(file.to_string()));
            let asset = release.assets.iter().find(|a| a.name == file).context("the release lost a file")?;
            let progress = |done, total| on(Event::Progress { done, total });
            download::fetch(&asset.url, to, None, asset.sha256(), cancel, &progress)
        };
        // unpacked beside its place and moved there when complete: a start that was cancelled
        // halfway must not leave something that looks like an engine
        let half = paths::engines_dir().join(format!("{name}.partial"));
        std::fs::remove_dir_all(&half).ok();
        let tmp = paths::engines_dir().join("_download");
        let main_archive = tmp.join(&picked.main);
        fetch(&picked.main, &main_archive)?;
        extract(&main_archive, &half).with_context(|| format!("cannot unpack {}", picked.main))?;
        let server = find_file(&half, &program).ok_or_else(|| anyhow!("{} has no {program}", picked.main))?;
        if let Some(rt) = &picked.runtime {
            let rt_archive = tmp.join(rt);
            fetch(rt, &rt_archive)?;
            let rt_dir = half.join("_runtime");
            extract(&rt_archive, &rt_dir).with_context(|| format!("cannot unpack {rt}"))?;
            flatten_into(&rt_dir, server.parent().unwrap_or(&half))?;
        }
        if cancel.is_cancelled() {
            bail!("the engine download was cancelled");
        }
        std::fs::remove_dir_all(&dir).ok();
        std::fs::rename(&half, &dir).with_context(|| format!("cannot write {}", dir.display()))?;
        std::fs::remove_dir_all(&tmp).ok();
    }
    let server = find_file(&dir, &program).context("engine has no server binary")?;
    if opts.kind == Kind::Llama
        && let Err(why) = probe(&server)
    {
        if fresh {
            // it would be found the next time and never fetched again
            std::fs::remove_dir_all(&dir).ok();
            Config::update(|c| c.broken_engine = Some(name))?;
        }
        return Err(why);
    }
    let entry = EngineEntry {
        kind: opts.kind,
        server,
        tag,
        source: opts.repo.clone(),
        fetched_unix: now_unix(),
        unasked: false,
    };
    *cfg = Config::update(|c| {
        c.engines.insert(name.clone(), entry);
        c.use_engine(opts.kind, Some(name.clone()));
    })?;
    Ok(name)
}

/// Register a build that is already on disk (a folder or the server binary itself).
pub fn add(cfg: &mut Config, path: &Path, name: Option<String>) -> Result<String> {
    let server = if path.is_dir() {
        let program = Kind::Llama.file_name();
        find_file(path, &program).ok_or_else(|| anyhow!("no {program} under {}", path.display()))?
    } else {
        path.to_path_buf()
    };
    let server = std::path::absolute(&server)?;
    probe(&server)?;
    let name = name.unwrap_or_else(|| {
        paths::slug(&server.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy())
    });
    *cfg = Config::update(|c| {
        let kind = Kind::Llama;
        let entry =
            EngineEntry { kind, server, tag: "local".into(), source: "local".into(), fetched_unix: 0, unasked: false };
        c.engines.insert(name.clone(), entry);
        c.engine = Some(name.clone());
    })?;
    Ok(name)
}

pub fn remove(cfg: &mut Config, name: &str) -> Result<()> {
    let Some(engine) = cfg.engines.get(name) else { bail!("no engine named {name}") };
    let dir = paths::engines_dir().join(name);
    // only the folder of one engine: a name like "" or ".." would reach all of them
    let one = dir.parent() == Some(&paths::engines_dir()) && dir.file_name().is_some_and(|n| n == name);
    if one && engine.server.starts_with(&dir) && dir.is_dir() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("cannot delete {}", dir.display()))?;
    }
    *cfg = Config::update(|c| {
        let Some(gone) = c.engines.remove(name) else { return };
        if c.engine_of(gone.kind).is_none() {
            let other = c.engines.iter().rfind(|(_, e)| e.kind == gone.kind).map(|(name, _)| name.clone());
            c.use_engine(gone.kind, other);
        }
    })?;
    Ok(())
}

/// Whether FLYX can run here: it is made for NVIDIA cards, and needs a driver that knows CUDA 13.
pub fn flyx_runs_on(gpu: Option<&gpu::Gpu>) -> bool {
    const DRIVER: u32 = 580;
    let driver = gpu.and_then(|g| g.driver.split('.').next()?.parse::<u32>().ok());
    cfg!(all(target_arch = "x86_64", not(target_os = "macos"))) && driver.is_some_and(|d| d >= DRIVER)
}

/// The active llama.cpp, installing the newest build first when there is none.
pub fn active(cfg: &mut Config, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<(String, EngineEntry)> {
    if let Some(name) = &cfg.engine
        && let Some(e) = cfg.engines.get(name)
    {
        if !e.server.exists() {
            bail!("engine {name} is missing ({}); run `ember engine install`", e.server.display());
        }
        return Ok((name.clone(), e.clone()));
    }
    on(Event::Note("No engine installed yet.".into()));
    on(Event::Step(Step::FetchingEngine));
    let name = install(cfg, &InstallOpts::default(), cancel, on)?;
    Ok((name.clone(), cfg.engines[&name].clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_build_is_found_and_proposed_once_the_one_in_use_is_a_week_old() {
        let engine = EngineEntry {
            kind: Kind::Llama,
            server: PathBuf::new(),
            tag: "b9999".into(),
            source: DEFAULT_REPO.into(),
            fetched_unix: 1_000_000,
            unasked: false,
        };
        let found = |tag: &str, days: u64| newer_than(&engine, tag, 1_000_000 + days * 86_400).map(|n| n.due);
        assert_eq!(found("b9999", 30), None, "it was just updated");
        assert_eq!(found("b9998", 30), None);
        assert_eq!(found("b10000", 1), Some(false));
        assert_eq!(found("b10000", 7), Some(true));
        assert_eq!(found("v2.0.0", 30), None);
        let flyx = EngineEntry { kind: Kind::Flyx, tag: "v0.4.9".into(), ..engine.clone() };
        assert!(newer_than(&flyx, "v0.4.10", 0).is_some() && newer_than(&flyx, "v0.4.9", 0).is_none());
    }

    fn build(tag: &str) -> EngineEntry {
        let server = paths::engines_dir().join(format!("{tag}-cuda13.5")).join("llama-server");
        let source = DEFAULT_REPO.into();
        EngineEntry { kind: Kind::Llama, server, tag: tag.into(), source, fetched_unix: 0, unasked: true }
    }

    #[test]
    fn an_engine_somebody_chose_by_hand_is_not_updated_unasked() {
        let opts = InstallOpts::of(Kind::Llama);
        let mut cfg = Config::default();
        let mut may = |name: &str, tag: &str, more: &[&str], broken: Option<&str>| {
            cfg.engines = more.iter().map(|tag| (format!("{tag}-cuda13.5"), build(tag))).collect();
            cfg.broken_engine = broken.map(String::from);
            goes_on(&cfg, (name, &build(tag)), &opts, "b30", "cuda13.5")
        };
        assert!(may("b20-cuda13.5", "b20", &["b10", "b20"], None));
        assert!(!may("b20-cuda12.4", "b20", &[], None), "made for an older driver");
        assert!(!may("b10-cuda13.5", "b10", &["b10", "b20"], None), "the user went back to it");
        assert!(!may("b20-cuda13.5", "b20", &[], Some("b30-cuda13.5")), "it did not run here");
    }

    #[test]
    fn engines_that_came_unasked_do_not_pile_up() {
        let home = std::env::temp_dir().join(format!("ember-unasked-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        let name = |tag: &str| format!("{tag}-cuda13.5");
        let mut cfg = Config::update(|c| {
            for tag in ["b1", "b2", "b3", "b4"] {
                std::fs::create_dir_all(build(tag).server.parent().unwrap()).unwrap();
                c.engines.insert(name(tag), EngineEntry { unasked: tag != "b1" && tag != "b4", ..build(tag) });
            }
            c.engine = Some(name("b4"));
        })
        .unwrap();
        clear_unasked(&mut cfg, Kind::Llama, &name("b4"), &[Some(name("b4")), Some(name("b3")), None]).unwrap();
        assert_eq!(cfg.engines.keys().collect::<Vec<_>>(), ["b1-cuda13.5", "b3-cuda13.5", "b4-cuda13.5"]);
        assert!(cfg.engines[&name("b4")].unasked && !paths::engines_dir().join(name("b2")).exists());
        std::fs::remove_dir_all(home).unwrap();
        paths::test_home::set(None);
    }

    #[test]
    fn an_engine_that_was_built_anew_is_asked_again() {
        let dir = std::env::temp_dir().join(format!("ember-built-anew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = dir.join("llama-server");
        let at = |file: &Path, seconds| {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            std::fs::File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
        };
        std::fs::write(&server, "").unwrap();
        std::fs::write(help_file(&server), "--port").unwrap();
        at(&server, 1000);
        at(&help_file(&server), 2000);
        assert!(known_help(&server).is_some());
        at(&server, 3000);
        assert!(known_help(&server).is_none());
        assert!(!has_cuda(&server));
        std::fs::write(dir.join("libggml-cuda.so"), "").unwrap();
        assert!(has_cuda(&server));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn removing_an_engine_deletes_only_its_own_folder() {
        let home = std::env::temp_dir().join(format!("ember-remove-engine-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        let entry = |server| EngineEntry {
            kind: Kind::Llama,
            server,
            tag: "t".into(),
            source: "s".into(),
            fetched_unix: 0,
            unasked: false,
        };
        let own = paths::engines_dir().join("b1-cuda");
        std::fs::create_dir_all(&own).unwrap();
        let mut cfg = Config::update(|c| {
            for name in ["", "..", ".", "b1-cuda"] {
                c.engines.insert(name.into(), entry(own.join("llama-server")));
            }
        })
        .unwrap();
        for name in ["", "..", "."] {
            remove(&mut cfg, name).unwrap();
            assert!(own.is_dir(), "{name:?} deleted another engine");
        }
        remove(&mut cfg, "b1-cuda").unwrap();
        assert!(!own.exists() && paths::engines_dir().is_dir());
        std::fs::remove_dir_all(home).unwrap();
        paths::test_home::set(None);
    }

    fn names() -> Vec<String> {
        [
            "cudart-llama-b13681-bin-ubuntu-cuda-12.8-x64.tar.gz",
            "cudart-llama-b13681-bin-ubuntu-cuda-13.5-arm64.tar.gz",
            "cudart-llama-b13681-bin-ubuntu-cuda-13.5-x64.tar.gz",
            "cudart-llama-bin-win-cuda-12.4-x64.zip",
            "cudart-llama-bin-win-cuda-13.5-arm64.zip",
            "cudart-llama-bin-win-cuda-13.5-x64.zip",
            "llama-b13681-bin-macos-arm64.tar.gz",
            "llama-b13681-bin-ubuntu-26.04-s390x.tar.gz",
            "llama-b13681-bin-ubuntu-cuda-12.8-x64.tar.gz",
            "llama-b13681-bin-ubuntu-cuda-13.5-arm64.tar.gz",
            "llama-b13681-bin-ubuntu-cuda-13.5-x64.tar.gz",
            "llama-b13681-bin-ubuntu-vulkan-x64.tar.gz",
            "llama-b13681-bin-ubuntu-x64.tar.gz",
            "llama-b13681-bin-win-cpu-arm64.zip",
            "llama-b13681-bin-win-cpu-x64.zip",
            "llama-b13681-bin-win-cuda-12.4-x64.zip",
            "llama-b13681-bin-win-cuda-13.5-arm64.zip",
            "llama-b13681-bin-win-cuda-13.5-x64.zip",
            "llama-b13681-bin-win-vulkan-x64.zip",
            "llama-b13681-ui.tar.gz",
        ]
        .iter()
        .map(std::string::ToString::to_string)
        .collect()
    }

    #[test]
    fn picks_newest_cuda_build_with_its_runtime() {
        let p = pick_assets(&names(), Os::Windows, "cuda", None).unwrap();
        assert_eq!(p.main, "llama-b13681-bin-win-cuda-13.5-x64.zip");
        assert_eq!(p.runtime.as_deref(), Some("cudart-llama-bin-win-cuda-13.5-x64.zip"));
        assert_eq!(p.label, "cuda13.5");
        let l = pick_assets(&names(), Os::Linux, "cuda", None).unwrap();
        assert_eq!(l.main, "llama-b13681-bin-ubuntu-cuda-13.5-x64.tar.gz");
        assert_eq!(l.runtime.as_deref(), Some("cudart-llama-b13681-bin-ubuntu-cuda-13.5-x64.tar.gz"));
    }

    #[test]
    fn honours_a_pinned_cuda_version_and_other_backends() {
        let p = pick_assets(&names(), Os::Windows, "cuda", Some("12.4")).unwrap();
        assert_eq!(p.main, "llama-b13681-bin-win-cuda-12.4-x64.zip");
        assert_eq!(p.runtime.as_deref(), Some("cudart-llama-bin-win-cuda-12.4-x64.zip"));
        assert_eq!(pick_assets(&names(), Os::Windows, "cuda", Some("11.7")), None);
        assert_eq!(
            pick_assets(&names(), Os::Windows, "vulkan", None).unwrap().main,
            "llama-b13681-bin-win-vulkan-x64.zip"
        );
        assert_eq!(pick_assets(&names(), Os::Windows, "cpu", None).unwrap().main, "llama-b13681-bin-win-cpu-x64.zip");
        assert_eq!(pick_assets(&names(), Os::Linux, "cpu", None).unwrap().main, "llama-b13681-bin-ubuntu-x64.tar.gz");
        assert_eq!(pick_assets(&names(), Os::Mac, "metal", None).unwrap().main, "llama-b13681-bin-macos-arm64.tar.gz");
        assert_eq!(pick_assets(&names(), Os::Mac, "cuda", None), None);
    }

    #[test]
    fn flags_match_whole_words_only() {
        let c = Caps::from_help(
            "-fit, --fit [on|off]   adjust\n-fitt, --fit-target MiB\n--spec-type none,draft-simple,draft-dflash2,ngram-mod\n--draft, --draft-n N  removed",
        );
        assert!(c.has("--fit"));
        assert!(c.has("--fit-target"));
        assert!(c.has("draft-dflash2"));
        assert!(!c.has("draft-dflash"));
        assert!(c.has("ngram-mod"));
        assert!(!c.has("--fit-ctx"));
        assert!(!Caps::default().has("--fit"));
    }
}
