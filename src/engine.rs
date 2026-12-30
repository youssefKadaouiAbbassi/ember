//! Engines: llama.cpp `llama-server` builds, downloaded from GitHub releases or added from disk.
//! Flags change between builds, so ember reads each build's `--help` and only uses what it has.

use crate::events::{Cancel, Event, Step};
use crate::paths::{self, Config, EngineEntry};
use crate::run::now_unix;
use crate::{gpu, http};
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};

pub const DEFAULT_REPO: &str = "ggml-org/llama.cpp";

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

pub fn server_file_name() -> &'static str {
    if cfg!(windows) { "llama-server.exe" } else { "llama-server" }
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

fn github_json(url: &str) -> Result<serde_json::Value> {
    let token = std::env::var("GITHUB_TOKEN").or_else(|_| std::env::var("GH_TOKEN")).ok();
    http::get_json(url, token.as_deref())
}

/// One file of a release.
struct Asset {
    name: String,
    url: String,
    /// GitHub's own checksum of it; releases from before 2025 have none.
    sha256: Option<String>,
}

fn asset_list(release: &serde_json::Value) -> Vec<Asset> {
    let read = |x: &serde_json::Value| {
        Some(Asset {
            name: x["name"].as_str()?.to_string(),
            url: x["browser_download_url"].as_str()?.to_string(),
            sha256: x["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string),
        })
    };
    release["assets"].as_array().map_or_default(|all| all.iter().filter_map(read).collect())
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

pub fn caps(entry: &EngineEntry) -> Result<Caps> {
    let caps = match std::fs::read_to_string(help_file(&entry.server)) {
        Ok(text) if text.contains("--port") => Caps::from_help(text),
        _ => probe(&entry.server)?,
    };
    Ok(Caps { cuda: entry.server.to_string_lossy().contains("cuda"), ..caps })
}

pub struct InstallOpts {
    pub repo: String,
    pub tag: Option<String>,
    pub stable: bool,
    /// None: the one for this machine's GPU.
    pub backend: Option<String>,
    pub cuda: Option<String>,
}

impl Default for InstallOpts {
    fn default() -> Self {
        InstallOpts { repo: DEFAULT_REPO.into(), tag: None, stable: false, backend: None, cuda: None }
    }
}

impl InstallOpts {
    fn api(&self) -> String {
        format!("https://api.github.com/repos/{}", self.repo)
    }
    fn backend(&self) -> String {
        self.backend.clone().unwrap_or_else(|| gpu::backend().to_string())
    }
    /// The files of `release` for this system, and all it has.
    fn pick(&self, release: &serde_json::Value) -> Option<(Picked, Vec<Asset>)> {
        let assets = asset_list(release);
        let names: Vec<String> = assets.iter().map(|a| a.name.clone()).collect();
        pick_assets(&names, Os::current(), &self.backend(), self.cuda.as_deref()).map(|p| (p, assets))
    }
    /// The newest release that has a build for this system.
    fn newest(&self) -> Result<serde_json::Value> {
        github_json(&format!("{}/releases?per_page=20", self.api()))?
            .as_array()
            .and_then(|list| list.iter().find(|r| self.pick(r).is_some()).cloned())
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
}

/// After this long a newer engine is proposed.
const DUE_SECONDS: u64 = 7 * 24 * 60 * 60;

/// `b13805` is build 13805.
fn build_number(tag: &str) -> Option<u32> {
    tag.strip_prefix('b')?.parse().ok()
}

fn newer_than(engine: &EngineEntry, newest: &str, now: u64) -> Option<Newer> {
    (build_number(newest)? > build_number(&engine.tag)?)
        .then(|| Newer { tag: newest.to_string(), due: now.saturating_sub(engine.fetched_unix) >= DUE_SECONDS })
}

/// Asks GitHub for a build newer than the engine in use.
pub fn newer(cfg: &Config) -> Result<Option<Newer>> {
    let Some(engine) = cfg.engine.as_ref().and_then(|name| cfg.engines.get(name)) else { return Ok(None) };
    if engine.source != DEFAULT_REPO {
        bail!("this engine did not come from {DEFAULT_REPO}, so ember does not know what is newer");
    }
    let newest = InstallOpts::default().newest()?;
    Ok(newer_than(engine, newest["tag_name"].as_str().unwrap_or_default(), now_unix()))
}

/// Download a build, unpack it, check that it runs and make it the active engine.
pub fn install(cfg: &mut Config, opts: &InstallOpts, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
    // a start that was cancelled can still be unpacking when the next one gets here
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let api = opts.api();
    let backend = opts.backend();

    let mut tag = opts.tag.clone();
    if tag.is_none() && opts.stable {
        let latest = github_json(&format!("{api}/releases/latest"))?;
        // llama.cpp's versioned releases carry only a pointer to the build they were cut from
        tag = match asset_list(&latest).into_iter().find(|a| a.name == "nightly-tag.txt") {
            Some(pointer) => {
                let mut resp = http::agent(30).get(&pointer.url).call()?;
                Some(resp.body_mut().read_to_string()?.trim().to_string())
            }
            None => latest["tag_name"].as_str().map(str::to_string),
        };
    }
    let release = match &tag {
        Some(t) => github_json(&format!("{api}/releases/tags/{t}"))?,
        None => opts.newest()?,
    };
    let tag = release["tag_name"].as_str().unwrap_or("unknown").to_string();
    let (picked, assets) = opts.pick(&release).ok_or_else(|| {
        anyhow!("release {tag} of {} has no {backend} build for this system (see `--backend`, `--cuda`)", opts.repo)
    })?;
    let owner = opts.repo.split('/').next().unwrap_or("");
    let prefix = if opts.repo == DEFAULT_REPO { String::new() } else { format!("{}-", paths::slug(owner)) };
    let name = format!("{prefix}{}-{}", paths::slug(&tag), picked.label);
    let dir = paths::engines_dir().join(&name);

    if find_file(&dir, server_file_name()).is_none() {
        on(Event::Note(format!("Downloading engine {name} from {}", opts.repo)));
        let fetch = |file: &str, to: &Path| {
            on(Event::File(file.to_string()));
            let asset = assets.iter().find(|a| a.name == file).context("the release lost a file")?;
            let progress = |done, total| on(Event::Progress { done, total });
            http::download(&asset.url, to, None, asset.sha256.as_deref(), cancel, &progress)
        };
        // unpacked beside its place and moved there when complete: a start that was cancelled
        // halfway must not leave something that looks like an engine
        let half = paths::engines_dir().join(format!("{name}.partial"));
        std::fs::remove_dir_all(&half).ok();
        let tmp = paths::engines_dir().join("_download");
        let main_archive = tmp.join(&picked.main);
        fetch(&picked.main, &main_archive)?;
        extract(&main_archive, &half).with_context(|| format!("cannot unpack {}", picked.main))?;
        let server = find_file(&half, server_file_name())
            .ok_or_else(|| anyhow!("{} has no {}", picked.main, server_file_name()))?;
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
    let server = find_file(&dir, server_file_name()).context("engine has no server binary")?;
    probe(&server)?;
    let entry = EngineEntry { server, tag, source: opts.repo.clone(), fetched_unix: now_unix() };
    *cfg = Config::update(|c| {
        c.engines.insert(name.clone(), entry);
        c.engine = Some(name.clone());
    })?;
    Ok(name)
}

/// Register a build that is already on disk (a folder or the server binary itself).
pub fn add(cfg: &mut Config, path: &Path, name: Option<String>) -> Result<String> {
    let server = if path.is_dir() {
        find_file(path, server_file_name())
            .ok_or_else(|| anyhow!("no {} under {}", server_file_name(), path.display()))?
    } else {
        path.to_path_buf()
    };
    let server = std::path::absolute(&server)?;
    probe(&server)?;
    let name = name.unwrap_or_else(|| {
        paths::slug(&server.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy())
    });
    *cfg = Config::update(|c| {
        c.engines
            .insert(name.clone(), EngineEntry { server, tag: "local".into(), source: "local".into(), fetched_unix: 0 });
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
        c.engines.remove(name);
        if c.engine.as_deref() == Some(name) {
            c.engine = c.engines.keys().next_back().cloned();
        }
    })?;
    Ok(())
}

/// The active engine, installing the newest llama.cpp build first when there is none.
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
            server: PathBuf::new(),
            tag: "b9999".into(),
            source: DEFAULT_REPO.into(),
            fetched_unix: 1_000_000,
        };
        let found = |tag: &str, days: u64| newer_than(&engine, tag, 1_000_000 + days * 86_400).map(|n| n.due);
        assert_eq!(found("b9999", 30), None, "it was just updated");
        assert_eq!(found("b9998", 30), None);
        assert_eq!(found("b10000", 1), Some(false));
        assert_eq!(found("b10000", 7), Some(true));
        assert_eq!(found("v2.0.0", 30), None);
    }

    #[test]
    fn removing_an_engine_deletes_only_its_own_folder() {
        let home = std::env::temp_dir().join(format!("ember-remove-engine-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        let entry = |server| EngineEntry { server, tag: "t".into(), source: "s".into(), fetched_unix: 0 };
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
