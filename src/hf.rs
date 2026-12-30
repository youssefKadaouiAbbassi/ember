//! Hugging Face: find GGUF models, list a repository's files, download with resume and checksum.

use crate::events::{Cancel, Event};
use crate::gpu::{self, Gpu};
use crate::models::{self, Kind};
use crate::paths::{self, Config, ModelEntry};
use crate::{gguf, http};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const HUB: &str = "https://huggingface.co";

fn token() -> Option<String> {
    std::env::var("HF_TOKEN").ok().filter(|t| !t.is_empty())
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub updated: String,
    pub trending: f64,
    pub images: bool,
}

/// Words that model authors use for models with refusals removed.
const UNCENSORED_TERMS: [&str; 3] = ["uncensored", "abliterated", "heretic"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Sort {
    Trending,
    Downloads,
    Recent,
}

impl Sort {
    fn key(self) -> &'static str {
        match self {
            Sort::Trending => "trendingScore",
            Sort::Downloads => "downloads",
            Sort::Recent => "lastModified",
        }
    }
}

/// Merge result pages, drop duplicates and order by the chosen measure.
pub fn merge_hits(pages: Vec<Vec<Hit>>, sort: Sort, limit: usize) -> Vec<Hit> {
    let mut all: Vec<Hit> = Vec::new();
    for hit in pages.into_iter().flatten() {
        if !all.iter().any(|h| h.id == hit.id) {
            all.push(hit);
        }
    }
    match sort {
        Sort::Downloads => all.sort_by_key(|h| std::cmp::Reverse(h.downloads)),
        Sort::Recent => all.sort_by(|a, b| b.updated.cmp(&a.updated)),
        Sort::Trending => all.sort_by(|a, b| b.trending.total_cmp(&a.trending)),
    }
    all.truncate(limit);
    all
}

pub fn search(query: &str, uncensored: bool, sort: Sort, limit: usize) -> Result<Vec<Hit>> {
    let queries: Vec<String> = if uncensored {
        UNCENSORED_TERMS.iter().map(|t| format!("{query} {t}").trim().to_string()).collect()
    } else {
        vec![query.to_string()]
    };
    let mut pages = Vec::new();
    for q in &queries {
        let limit_s = limit.to_string();
        let params = [
            ("search", q.as_str()),
            ("filter", "gguf"),
            ("sort", sort.key()),
            ("direction", "-1"),
            ("limit", &limit_s),
        ];
        let page = http::get_json_query(&format!("{HUB}/api/models"), &params, token().as_deref())?;
        pages.push(page.as_array().map_or_default(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(Hit {
                        id: m["id"].as_str()?.to_string(),
                        downloads: m["downloads"].as_u64().unwrap_or(0),
                        likes: m["likes"].as_u64().unwrap_or(0),
                        updated: m["lastModified"]
                            .as_str()
                            .or(m["createdAt"].as_str())
                            .unwrap_or("")
                            .chars()
                            .take(10)
                            .collect(),
                        trending: m["trendingScore"].as_f64().unwrap_or(0.0),
                        images: m["pipeline_tag"].as_str().is_some_and(|t| t.contains("image")),
                    })
                })
                .collect()
        }));
    }
    Ok(merge_hits(pages, sort, limit))
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RepoFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

pub fn parse_tree(tree: &Value) -> Vec<RepoFile> {
    tree.as_array().map_or_default(|a| {
        a.iter()
            .filter(|f| f["type"] == "file")
            .filter_map(|f| {
                let path = f["path"].as_str()?.to_string();
                // a name that would leave the download folder on Windows is not a file ember fetches
                let safe = !path.contains(['\\', ':']);
                (safe && path.to_lowercase().ends_with(".gguf")).then(|| RepoFile {
                    path,
                    size: f["lfs"]["size"].as_u64().or(f["size"].as_u64()).unwrap_or(0),
                    sha256: f["lfs"]["oid"].as_str().map(str::to_string),
                })
            })
            .collect()
    })
}

pub fn files(repo: &str) -> Result<Vec<RepoFile>> {
    let url = format!("{HUB}/api/models/{repo}/tree/main");
    let tree = http::get_json_query(&url, &[("recursive", "true")], token().as_deref())
        .with_context(|| format!("cannot list {repo} (check the name: owner/repository)"))?;
    let list = parse_tree(&tree);
    if list.is_empty() {
        bail!("{repo} has no GGUF files");
    }
    Ok(list)
}

fn name_of(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// The repositories a page says it was made from.
fn bases(page: &Value) -> Vec<String> {
    let base = &page["cardData"]["base_model"];
    let several = base.as_array().into_iter().flatten().filter_map(Value::as_str);
    base.as_str().into_iter().chain(several).map(String::from).collect()
}

/// A model's name without what follows its size: finetunes, formats and drafters of one model all
/// share it. `Qwen3-Coder-30B-A3B-Instruct` is `Qwen3-Coder-30B-A3B`.
pub fn family_name(repo: &str) -> &str {
    let name = name_of(repo);
    let is_size = |word: &str| {
        let count = word.strip_suffix(['B', 'b', 'M', 'm']);
        count.is_some_and(|n| n.ends_with(|c: char| c.is_ascii_digit()))
    };
    let mut end = None;
    let mut at = 0;
    for word in name.split(['-', '_']) {
        at += word.len();
        if is_size(word) {
            end = Some(at);
        }
        at += 1;
    }
    end.map_or_else(|| name.trim_end_matches("-GGUF"), |end| &name[..end])
}

/// The family names of a repository and of what it was made from.
pub fn lineage(repo: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut next = Some(repo.to_string());
    for _ in 0..4 {
        let Some(repo) = next.take() else { break };
        // a page that is gone ends the line: what was found before it still counts
        let page = http::get_json(&format!("{HUB}/api/models/{repo}"), token().as_deref()).unwrap_or_default();
        // a renamed repository answers under its new name
        let name = family_name(page["id"].as_str().unwrap_or(&repo)).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
        next = bases(&page).into_iter().next();
    }
    names
}

/// A repository found by `of_architecture`.
#[derive(Debug)]
pub struct Found {
    pub repo: String,
    pub downloads: u64,
    /// What its page says it was made from or for.
    pub bases: Vec<String>,
}

/// Repositories that match `query` and hold a GGUF file of one of these architectures.
pub fn of_architecture(query: &str, architectures: &[&str]) -> Result<Vec<Found>> {
    let params = [
        ("search", query),
        ("filter", "gguf"),
        ("sort", "downloads"),
        ("direction", "-1"),
        ("limit", "30"),
        ("expand[]", "gguf"),
        ("expand[]", "downloads"),
        ("expand[]", "cardData"),
    ];
    let page = http::get_json_query(&format!("{HUB}/api/models"), &params, token().as_deref())?;
    Ok(page.as_array().map_or_default(|a| {
        a.iter()
            .filter(|m| m["gguf"]["architecture"].as_str().is_some_and(|arch| architectures.contains(&arch)))
            .filter_map(|m| {
                Some(Found {
                    repo: m["id"].as_str()?.to_string(),
                    downloads: m["downloads"].as_u64().unwrap_or(0),
                    bases: bases(m),
                })
            })
            .collect()
    }))
}

/// The start of a file's header, read without downloading the file.
pub fn header(repo: &str, f: &RepoFile) -> Result<gguf::Meta> {
    Ok(gguf::parse_start(&http::first_bytes(&url_of(repo, f), 64 << 10, token().as_deref())?))
}

/// Fills in what only the files themselves say. One that cannot be read counts as an ordinary model.
pub fn look_inside(repo: &str, versions: &mut [Version]) {
    // every version is the same model
    let first = versions.first().and_then(|v| v.files.first());
    let Some(meta) = first.and_then(|f| header(repo, f).ok()) else { return };
    let has_table = meta.has_table();
    std::thread::scope(|scope| {
        for version in versions {
            version.experts = meta.has_experts();
            // the start of a lone file does not reach its list of tensors, that of a later part does
            if has_table && let [_, .., last] = &version.files[..] {
                let table = &mut version.table;
                scope.spawn(move || *table = header(repo, last).map_or(0, |h| h.table_bytes(last.size)));
            }
        }
    });
}

/// The folder of a path inside a repository, "" for the top.
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Some repositories keep a second copy of a version in a folder of its own. Of files with one name,
/// those nearest to the top are the version.
fn nearest<'a>(files: impl Iterator<Item = &'a RepoFile>) -> Option<&'a str> {
    let depth = |folder: &&str| folder.split('/').filter(|part| !part.is_empty()).count();
    files.map(|f| folder(&f.path)).min_by_key(depth)
}

/// File name without `.gguf` and without a `-00001-of-00003` part suffix.
pub fn stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.get(..name.len().saturating_sub(5)).unwrap_or(name);
    if let Some(i) = name.rfind("-of-") {
        let (head, tail) = (&name[..i], &name[i + 4..]);
        if let Some(j) = head.rfind('-')
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
            && head[j + 1..].bytes().all(|b| b.is_ascii_digit())
        {
            return head[..j].to_string();
        }
    }
    name.to_string()
}

/// The main model file (all parts of it when split) for a quantization name such as `Q3_K_M`,
/// or for an exact file name.
pub fn select<'a>(files: &'a [RepoFile], quant: Option<&str>, file: Option<&str>) -> Result<Vec<&'a RepoFile>> {
    let mains: Vec<&RepoFile> = files.iter().filter(|f| models::classify(&f.path) == Kind::Model).collect();
    let listing = || {
        let mut stems: Vec<String> = Vec::new();
        for f in &mains {
            let s = stem(&f.path);
            if !stems.contains(&s) {
                stems.push(s);
            }
        }
        stems.iter().map(|s| format!("  {s}")).collect::<Vec<_>>().join("\n")
    };
    let mut within = None;
    let wanted: Vec<String> = if let Some(name) = file {
        let named = |f: &&RepoFile| f.path.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(name));
        let hit = files.iter().find(|f| f.path.eq_ignore_ascii_case(name));
        within = hit.map(|f| folder(&f.path));
        let hit = hit.or_else(|| files.iter().find(named));
        vec![stem(&hit.ok_or_else(|| anyhow!("no file named {name} in this repository"))?.path)]
    } else if let Some(q) = quant {
        let q = q.to_lowercase();
        let mut stems: Vec<String> = Vec::new();
        for f in &mains {
            let s = stem(&f.path);
            let l = s.to_lowercase();
            let boundary = l.len() > q.len() && matches!(l.as_bytes()[l.len() - q.len() - 1], b'-' | b'.' | b'_');
            if l.ends_with(&q) && (boundary || l == q) && !stems.contains(&s) {
                stems.push(s);
            }
        }
        stems
    } else {
        bail!("say which file you want, for example `ember pull <repo> Q4_K_M`. This repository has:\n{}", listing());
    };
    match wanted.len() {
        0 => bail!("nothing matches \"{}\". This repository has:\n{}", quant.unwrap_or(""), listing()),
        1 => {
            let same = || files.iter().filter(|f| stem(&f.path) == wanted[0]);
            let within = within.or_else(|| nearest(same()));
            Ok(same().filter(|f| Some(folder(&f.path)) == within).collect())
        }
        _ => bail!(
            "\"{}\" matches several files, use --file with one of:\n{}",
            quant.unwrap_or(""),
            wanted.iter().map(|s| format!("  {s}.gguf")).collect::<Vec<_>>().join("\n")
        ),
    }
}

/// A path inside a repository as it goes into a URL.
fn url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // writing to a String cannot fail
            write!(out, "%{byte:02X}").ok();
        }
    }
    out
}

fn url_of(repo: &str, f: &RepoFile) -> String {
    format!("{HUB}/{repo}/resolve/main/{}?download=true", url_path(&f.path))
}

pub fn dest_of(f: &RepoFile, dir: &Path) -> PathBuf {
    dir.join(f.path.rsplit('/').next().unwrap_or(&f.path))
}

pub fn part_of(dest: &Path) -> PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

/// Fetches one file, unless it is already there, and checks it against the repository's checksum.
pub fn fetch(repo: &str, f: &RepoFile, dir: &Path, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    let dest = dest_of(f, dir);
    if std::fs::metadata(&dest).is_ok_and(|m| m.len() == f.size) {
        progress(f.size, f.size);
        return Ok(dest);
    }
    http::download(&url_of(repo, f), &dest, token().as_deref(), f.sha256.as_deref(), cancel, progress)?;
    Ok(dest)
}

fn fetch_with_meter(repo: &str, f: &RepoFile, dir: &Path) -> Result<PathBuf> {
    let name = f.path.rsplit('/').next().unwrap_or(&f.path);
    let meter = std::cell::RefCell::new(http::Meter::new(name));
    fetch(repo, f, dir, &Cancel::default(), &|done, total| meter.borrow_mut().tick(done, total))
}

/// Bytes of a model on the disk that have to be in memory while it runs.
pub fn in_memory(model: &Path) -> u64 {
    let table = |part: &PathBuf| {
        let size = std::fs::metadata(part).map_or(0, |m| m.len());
        size - gguf::read(part).map_or(0, |meta| meta.table_bytes(size))
    };
    parts_of(model).iter().map(table).sum()
}

/// The files on disk that make up a model: the file itself, or every part of a split one.
pub fn parts_of(model: &Path) -> Vec<PathBuf> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let wanted = stem(&name(model));
    let beside = model.parent().and_then(|dir| std::fs::read_dir(dir).ok());
    beside.map_or_default(|entries| {
        entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf")) && stem(&name(p)) == wanted)
            .collect()
    })
}

/// Bytes of a model on disk, all its parts together.
pub fn size_of(model: &Path) -> u64 {
    parts_of(model).iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
}

pub fn folder_of(repo: &str) -> PathBuf {
    paths::models_dir().join(repo.replace('/', "--"))
}

pub struct PullOpts<'a> {
    pub repo: &'a str,
    pub quant: Option<&'a str>,
    pub file: Option<&'a str>,
    pub vision: bool,
    pub draft: bool,
    pub dir: Option<PathBuf>,
}

/// Download a model (and, when asked, its image projector and draft model) and register it.
pub fn pull(cfg: &mut Config, o: &PullOpts) -> Result<ModelEntry> {
    let all = files(o.repo)?;
    let main = select(&all, o.quant, o.file)?;
    if models::classify(&main[0].path) != Kind::Model {
        bail!("{} goes with a model and does not run alone; pull the model with --vision or --draft", main[0].path);
    }
    let dir = o.dir.clone().unwrap_or_else(|| folder_of(o.repo));
    let names: Vec<(String, u64)> = all.iter().map(|f| (f.path.clone(), f.size)).collect();
    let (proj, draft) = models::pick_companions(main[0].path.rsplit('/').next().unwrap_or(""), &names);
    let by_name = |n: &Option<String>| n.as_ref().and_then(|n| all.iter().find(|f| &f.path == n));

    let total: u64 = main.iter().map(|f| f.size).sum();
    note!("Downloading {} ({}) to {}", stem(&main[0].path), http::human_size(total), dir.display());
    let mut first = None;
    for f in &main {
        let p = fetch_with_meter(o.repo, f, &dir)?;
        first.get_or_insert(p);
    }
    let got = |want: bool, f: Option<&RepoFile>, what: &str, flag: &str| -> Result<Option<PathBuf>> {
        match (want, f) {
            (true, Some(f)) => Ok(Some(fetch_with_meter(o.repo, f, &dir)?)),
            (true, None) => {
                note!("This repository has no {what}.");
                Ok(None)
            }
            (false, Some(f)) => {
                note!("Also available: {what} {} ({}); add {flag} to download it.", f.path, http::human_size(f.size));
                Ok(None)
            }
            (false, None) => Ok(None),
        }
    };
    let proj_path = got(o.vision, by_name(&proj), "image projector", "--vision")?;
    let draft_path = got(o.draft, by_name(&draft), "draft model", "--draft")?;
    let first = first.context("nothing was downloaded")?;
    models::add(cfg, &first, None, proj_path, draft_path, Some(o.repo.to_string()))
}

/// What a pasted link points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// `owner/name`
    pub repo: String,
    /// The one file the link was for.
    pub file: Option<String>,
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten();
        if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads a Hugging Face link (to a model, its file list or one file) or a plain `owner/name`.
/// The error says what is wrong in words for the person who pasted it.
pub fn parse_link(text: &str) -> Result<Link, String> {
    const WANTED: &str = "Paste a Hugging Face link, or a name such as owner/model.";
    let text = text.trim().trim_matches(['"', '<', '>']);
    if text.is_empty() {
        return Err(WANTED.into());
    }
    let bare = text.split_once("://").map_or(text, |(_, rest)| rest);
    let hosted = ["huggingface.co/", "www.huggingface.co/", "hf.co/"]
        .iter()
        .find_map(|host| bare.get(..host.len()).filter(|h| h.eq_ignore_ascii_case(host)).map(|h| &bare[h.len()..]));
    if hosted.is_none() && text.contains("://") {
        return Err(format!("That link is not from Hugging Face. {WANTED}"));
    }
    let path = hosted.unwrap_or(bare);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let named = |p: &str| {
        !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    let [owner, name, rest @ ..] = parts.as_slice() else { return Err(WANTED.into()) };
    if ["datasets", "spaces", "collections", "papers", "docs", "blog"].contains(owner) {
        return Err("That link is not to a model. Open the model's page and paste its link.".into());
    }
    if !named(owner) || !named(name) || (hosted.is_none() && !rest.is_empty()) {
        return Err(WANTED.into());
    }
    let file = match rest {
        ["blob" | "resolve" | "raw", _, file @ ..] if !file.is_empty() => Some(percent_decoded(&file.join("/"))),
        _ => None,
    };
    Ok(Link { repo: format!("{owner}/{name}"), file: file.filter(|f| f.to_lowercase().ends_with(".gguf")) })
}

/// One version (quantisation) of a model, with the files that can come along.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Version {
    /// What tells it apart from the others: `Q4_K_M`.
    pub label: String,
    /// The model file, or every part of a split one.
    pub files: Vec<RepoFile>,
    pub images: Option<RepoFile>,
    pub drafter: Option<RepoFile>,
    /// See `gguf::Meta::has_experts`.
    #[serde(default)]
    pub experts: bool,
    /// Bytes of its word table, which stays on the disk: see `gguf::Meta::table_bytes`.
    #[serde(default)]
    pub table: u64,
}

impl Version {
    /// Bytes of the model that have to be in memory while it runs.
    pub fn in_memory(&self) -> u64 {
        self.size().saturating_sub(self.table)
    }
    /// Bytes of the model itself.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
    /// Everything this version downloads.
    pub fn all(&self) -> impl Iterator<Item = &RepoFile> {
        self.files.iter().chain(&self.images).chain(&self.drafter)
    }
}

/// The versions in a repository's file list, largest first.
pub fn versions(files: &[RepoFile]) -> Vec<Version> {
    let names: Vec<(String, u64)> = files.iter().map(|f| (f.path.clone(), f.size)).collect();
    let find = |name: Option<String>| name.and_then(|n| files.iter().find(|f| f.path == n)).cloned();
    let mut stems: Vec<(String, Vec<RepoFile>)> = Vec::new();
    for f in files {
        let lower = f.path.to_lowercase();
        // adapters and calibration data are not models one can run
        if models::classify(&f.path) != Kind::Model || lower.contains("lora") || lower.contains("imatrix") {
            continue;
        }
        let name = stem(&f.path);
        match stems.iter_mut().find(|(s, _)| *s == name) {
            Some((_, parts)) => parts.push(f.clone()),
            None => stems.push((name, vec![f.clone()])),
        }
    }
    let shared = shared_prefix(&stems.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>());
    let mut out: Vec<Version> = stems
        .into_iter()
        .map(|(name, mut parts)| {
            let within = nearest(parts.iter()).unwrap_or_default().to_string();
            parts.retain(|f| folder(&f.path) == within);
            parts.sort_by(|a, b| a.path.cmp(&b.path));
            let (images, drafter) = models::pick_companions(name.as_str(), &names);
            Version {
                label: name[shared..].to_string(),
                files: parts,
                images: find(images),
                drafter: find(drafter),
                experts: false,
                table: 0,
            }
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v.size()));
    out
}

/// How much of the names is the model's own name: up to the last separator they all share.
fn shared_prefix(stems: &[&str]) -> usize {
    let Some(first) = stems.first() else { return 0 };
    if stems.len() == 1 {
        // nothing to compare with: the quantisation is what follows the last dash or dot
        return quant_start(first);
    }
    let same = first
        .char_indices()
        .take_while(|(i, c)| stems.iter().all(|s| s[*i..].starts_with(*c)))
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    first[..same].rfind(['-', '.']).map_or(0, |i| i + 1)
}

/// Where a lone file name's quantisation starts, or 0 when it names none.
fn quant_start(name: &str) -> usize {
    let start = name.rfind(['-', '.']).map_or(0, |i| i + 1);
    let tail = name[start..].to_lowercase();
    let quant = ["q", "iq", "tq", "f", "bf"]
        .iter()
        .any(|p| tail.strip_prefix(p).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit())));
    if quant { start } else { 0 }
}

/// A model's file name as its own name and its quantisation: `gemma-3-4b-it` and `Q4_K_M`.
pub fn split_quant(name: &str) -> (&str, Option<&str>) {
    match quant_start(name) {
        0 => (name, None),
        at => (&name[..at - 1], Some(&name[at..])),
    }
}

/// How a version is expected to sit on the card. An estimate, before anything is downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    WithDrafter,
    Fits,
    /// Only without the safety margin.
    Tight,
    /// Bigger than the card, but made of experts: part of it waits in normal RAM and it stays fast.
    Shared,
    /// Bigger than the card, and normal RAM is no help: too little of it is free, or the model would be
    /// many times slower there. It is not started.
    TooBig,
}

impl Fit {
    /// Worth offering: it answers at a good speed.
    pub fn runs_well(self) -> bool {
        self != Fit::TooBig
    }
    pub fn on_card(self) -> bool {
        matches!(self, Fit::WithDrafter | Fit::Fits | Fit::Tight)
    }
}

/// Normal RAM (MiB) that stays free for everything else on the PC.
const RAM_KEPT_MIB: u64 = 4096;

/// What a split model leaves to normal RAM beyond its overhang (MiB): the card also holds 64K of context
/// and a wider margin. `Qwen3.8-35B-A3B` as `Q4_K_M` took 8,300 where 6,800 did not fit.
const SPLIT_MIB: u64 = 1536;

/// The memory a model can have, in MiB.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Free on the card, and within the limit the user set.
    pub card: u64,
    /// To keep free of that.
    pub keep: u64,
    /// Free normal RAM; 0 when it is not known, or is the card's memory too, as on a Mac.
    pub ram: u64,
    /// Free on the card beyond the limit: no model may take it.
    pub beyond: u64,
}

impl Room {
    pub fn now(card: &Gpu, cfg: &Config) -> Room {
        Room::within(card.free_mib(), cfg.vram_cap_mib, cfg.safety_mib, gpu::ram().free_mib)
    }
    /// `free` on the card, of which a model may have `cap` and has to leave `safety`.
    pub fn within(free: u64, cap: Option<u64>, safety: u64, ram: u64) -> Room {
        let card = cap.map_or(free, |cap| cap.min(free));
        let beyond = free - card;
        Room { card, keep: safety.saturating_sub(beyond), ram, beyond }
    }
    /// What a model may take on the card.
    pub fn avail(&self) -> u64 {
        self.card.saturating_sub(self.keep)
    }
    /// What the engine has to leave free on the card.
    pub fn margin(&self) -> u64 {
        self.beyond + self.keep
    }
    /// The same where the card may not be readable.
    pub fn margin_on(room: Option<&Room>, cfg: &Config) -> u64 {
        room.map_or(cfg.safety_mib, Room::margin)
    }
    fn ram(&self) -> u64 {
        self.ram.saturating_sub(RAM_KEPT_MIB)
    }
    /// What a model of `size` bytes does not find on the card, in MiB.
    fn over(&self, size: u64) -> u64 {
        ((size >> 20) + WORK_MIB + self.keep).saturating_sub(self.card)
    }
    /// There is RAM for all experts, and the card can keep copies of the busy ones.
    pub fn holds_all(&self, size: u64) -> bool {
        size >> 20 <= self.ram()
    }
    /// Normal RAM (MiB) that a model of experts takes.
    pub fn ram_for(&self, size: u64) -> u64 {
        if self.holds_all(size) { size >> 20 } else { self.over(size) + SPLIT_MIB }
    }
    /// Normal RAM (MiB) that has to be free before ember starts a model of experts of `size` bytes.
    pub fn ram_wanted(&self, size: u64) -> u64 {
        self.ram_for(size) + RAM_KEPT_MIB
    }
}

/// The least the engine needs beyond the file for its context and working memory, and what a
/// drafter needs beyond its own file: measured on the test model at 16k context.
pub const WORK_MIB: u64 = 512;

/// The memory a version needs on the card, in MiB, without the drafter.
pub fn needs_mib(version: &Version) -> u64 {
    (version.in_memory() >> 20) + WORK_MIB
}

/// `free_mib` is the card minus what other programs hold. The image projector is not counted:
/// ember runs it on the CPU.
pub fn fit(version: &Version, room: &Room) -> Fit {
    let drafter = version.drafter.as_ref().map(|d| (d.size >> 20) + WORK_MIB);
    if drafter.is_some_and(|d| needs_mib(version) + d + room.keep <= room.card) {
        return Fit::WithDrafter;
    }
    fit_alone(version.in_memory(), version.experts, room)
}

/// The same for the model without its drafter, from what it has in memory.
pub fn fit_alone(size: u64, experts: bool, room: &Room) -> Fit {
    let alone = (size >> 20) + WORK_MIB;
    if room.over(size) == 0 {
        Fit::Fits
    } else if alone <= room.card {
        Fit::Tight
    } else if experts && room.ram_for(size) <= room.ram() {
        Fit::Shared
    } else {
        Fit::TooBig
    }
}

/// Why a model that is `Fit::TooBig` cannot run, and what helps.
pub fn too_big(size: u64, experts: bool, room: &Room) -> String {
    let gb = |mib| format!("{} GB", http::gb(mib));
    let limit = if room.beyond > 0 { ", raise the GPU memory limit in Settings" } else { "" };
    if experts && room.ram > 0 {
        let (needs, has) = (gb(room.ram_wanted(size)), gb(room.ram));
        return format!(
            "It needs about {needs} of free normal RAM, and you have {has}. Close other programs{limit} or pick a smaller version."
        );
    }
    let ram = if experts { "" } else { " Normal RAM is no help: this kind of model would be very slow there." };
    format!(
        "It needs about {}, and your GPU has {} for it.{ram} Close other programs{limit} or pick a smaller version.",
        gb((size >> 20) + WORK_MIB),
        gb(room.avail())
    )
}

/// The largest version that fits safely. A smaller one that has room for its drafter, and so
/// answers faster, is better only while it is at most an eighth smaller: speed is not worth more
/// quality than that.
pub fn best_fit(versions: &[Version], room: &Room) -> Option<usize> {
    let largest = |wanted: &[Fit]| {
        (0..versions.len()).filter(|&i| wanted.contains(&fit(&versions[i], room))).max_by_key(|&i| versions[i].size())
    };
    let Some(safe) = largest(&[Fit::WithDrafter, Fit::Fits]) else {
        // none on the card alone: a model of experts still runs well with normal RAM
        return largest(&[Fit::Shared]);
    };
    let close = |i: &usize| versions[*i].size() >= versions[safe].size() / 8 * 7;
    largest(&[Fit::WithDrafter]).filter(close).or(Some(safe))
}

/// What Hugging Face says about a model that ember cannot download.
fn refusal(repo: &str, status: u16) -> String {
    match status {
        // it answers 401 for names that do not exist, so as not to give private ones away
        401 | 403 | 404 => format!("There is no public model called {repo} on Hugging Face."),
        429 => "Hugging Face asks for a pause: too many requests. Try again in a few minutes.".into(),
        _ => format!("Hugging Face could not answer (HTTP {status}). Try again later."),
    }
}

/// The versions of a model on Hugging Face. The error is a plain line saying why there are none.
pub fn list_versions(repo: &str) -> Result<Vec<Version>> {
    let url = format!("{HUB}/api/models/{repo}");
    let info = http::get_json_or_status(&url, &[], token().as_deref())
        .map_err(|_| anyhow!("Hugging Face could not be reached. Check the internet connection."))?
        .map_err(|(status, _)| anyhow!(refusal(repo, status)))?;
    // `gated` is false, or how access is granted ("auto", "manual")
    if info["gated"].is_string() && token().is_none() {
        bail!("{repo} is gated: its owner only lets people download it after asking on Hugging Face.");
    }
    let tree = http::get_json_or_status(&format!("{url}/tree/main"), &[("recursive", "true")], token().as_deref())
        .map_err(|_| anyhow!("Hugging Face could not be reached. Check the internet connection."))?
        .map_err(|(status, _)| anyhow!(refusal(repo, status)))?;
    let mut found = versions(&parse_tree(&tree));
    if found.is_empty() {
        bail!("{repo} has no GGUF model files. Look for a repository of the same model with GGUF in its name.");
    }
    look_inside(repo, &mut found);
    Ok(found)
}

/// A download that was started and is not finished: kept on disk so it survives a restart.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Pending {
    pub repo: String,
    pub version: Version,
}

impl Pending {
    fn record() -> PathBuf {
        paths::home().join("download.json")
    }

    pub fn load() -> Option<Pending> {
        paths::load_json(&Pending::record()).ok()?
    }

    pub fn total(&self) -> u64 {
        self.version.all().map(|f| f.size).sum()
    }

    /// Bytes already on disk, finished files and partial ones.
    pub fn arrived(&self) -> u64 {
        let dir = folder_of(&self.repo);
        let len = |path: &Path| std::fs::metadata(path).map(|m| m.len()).ok();
        self.version
            .all()
            .map(|f| {
                let dest = dest_of(f, &dir);
                len(&dest).filter(|n| *n == f.size).or_else(|| len(&part_of(&dest))).unwrap_or(0).min(f.size)
            })
            .sum()
    }

    /// Forgets the download and deletes its partial files. Finished files stay.
    pub fn discard(&self) -> Result<()> {
        let dir = folder_of(&self.repo);
        for f in self.version.all() {
            let part = part_of(&dest_of(f, &dir));
            if part.is_file() {
                std::fs::remove_file(&part).with_context(|| format!("cannot delete {}", part.display()))?;
            }
        }
        std::fs::remove_file(Pending::record()).ok();
        // gone only when nothing else is left in it
        std::fs::remove_dir(&dir).ok();
        Ok(())
    }

    /// Downloads what is missing and registers the model. Progress counts all files together.
    pub fn run(&self, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<ModelEntry> {
        paths::save_json(&Pending::record(), self)?;
        let dir = folder_of(&self.repo);
        let total = self.total();
        let mut before = 0;
        let mut got = Vec::new();
        for f in self.version.all() {
            on(Event::File(f.path.rsplit('/').next().unwrap_or(&f.path).to_string()));
            got.push(fetch(&self.repo, f, &dir, cancel, &|done, _| {
                on(Event::Progress { done: before + done, total });
            })?);
            before += f.size;
        }
        let first = got.first().context("nothing was downloaded")?;
        let beside = |f: &Option<RepoFile>| f.as_ref().map(|f| dest_of(f, &dir));
        let (images, drafter) = (beside(&self.version.images), beside(&self.version.drafter));
        // what was left out stays as it was, also when its file is in the folder
        let before = Config::load()?.models.into_iter().find(|m| m.path == *first).unwrap_or_default();
        let (images, drafter) = (images.or(before.mmproj), drafter.or(before.draft));
        let mut entry =
            models::add(&mut Config::load()?, first, None, images.clone(), drafter.clone(), Some(self.repo.clone()))?;
        (entry.mmproj, entry.draft) = (images, drafter);
        models::keep_off_what_is_off(&mut entry);
        Config::update(|c| {
            if let Some(m) = c.models.iter_mut().find(|m| m.path == entry.path) {
                m.clone_from(&entry);
            }
        })?;
        std::fs::remove_file(Pending::record()).ok();
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn link(text: &str) -> (String, Option<String>) {
        let link = parse_link(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        (link.repo, link.file)
    }

    #[test]
    fn reads_every_form_of_a_model_link() {
        let repo = "AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF";
        for text in [
            repo.to_string(),
            format!("  {repo}\n"),
            format!("https://huggingface.co/{repo}"),
            format!("http://huggingface.co/{repo}/"),
            format!("huggingface.co/{repo}"),
            format!("https://www.huggingface.co/{repo}"),
            format!("https://hf.co/{repo}"),
            format!("https://huggingface.co/{repo}/tree/main"),
            format!("https://huggingface.co/{repo}?show_file_info=x.gguf#readme"),
            format!("https://huggingface.co/{repo}/discussions/3"),
            format!("https://huggingface.co/{repo}/blob/main/README.md"),
        ] {
            assert_eq!(link(&text), (repo.to_string(), None), "{text}");
        }
        for form in ["blob", "resolve"] {
            let text = format!("https://huggingface.co/{repo}/{form}/main/sub/My%20Model-Q4_K_M.gguf?download=true");
            assert_eq!(link(&text), (repo.to_string(), Some("sub/My Model-Q4_K_M.gguf".into())));
        }
    }

    #[test]
    fn junk_is_refused_with_a_reason() {
        for junk in [
            "",
            "   ",
            "muse",
            "a b/c",
            "owner/",
            "/name",
            "../..",
            "owner/..",
            "a/b/c",
            "https://huggingface.co",
            "https://huggingface.co/models?library=gguf",
            "C:\\Models\\x.gguf",
            "owner/na%6De",
            "é/ü",
            "%",
            "https://",
        ] {
            assert!(parse_link(junk).is_err(), "{junk:?}");
        }
        assert!(parse_link("https://example.com/a/b").unwrap_err().contains("not from Hugging Face"));
        assert!(parse_link("https://huggingface.co.evil.com/a/b").is_err());
        assert!(parse_link("https://huggingface.co/datasets/a/b").unwrap_err().contains("not to a model"));
    }

    #[test]
    fn a_family_name_ends_with_the_size() {
        for (repo, name) in [
            ("Qwen/Qwen3-Coder-30B-A3B-Instruct", "Qwen3-Coder-30B-A3B"),
            ("z-lab/Qwen3-Coder-30B-A3B-DFlash", "Qwen3-Coder-30B-A3B"),
            ("AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF", "Muse-Glimmer-1.5-30B"),
            ("google/gemma-4-31B-it", "gemma-4-31B"),
            ("ggml-org/SmolVLM-256M-Instruct-GGUF", "SmolVLM-256M"),
            ("someone/Nameless-GGUF", "Nameless"),
            ("Plain", "Plain"),
        ] {
            assert_eq!(family_name(repo), name);
        }
    }

    fn sized(path: &str, size: u64) -> RepoFile {
        RepoFile { path: path.into(), size, sha256: None }
    }

    /// The test model's real sizes.
    fn muse() -> Vec<Version> {
        let m = "Muse-Glimmer-1.5-30B-Uncensored";
        versions(&[
            sized(&format!("{m}-IQ3_S.gguf"), 12_524_102_336),
            sized(&format!("{m}-IQ3_XXS.gguf"), 11_142_406_592),
            sized(&format!("{m}-IQ4_XS.gguf"), 15_218_454_464),
            sized(&format!("{m}-LoRA.gguf"), 8_624_800),
            sized(&format!("{m}-Q3_K_M.gguf"), 13_680_542_176),
            sized(&format!("{m}-Q4_K_M.gguf"), 16_935_316_192),
            sized(&format!("{m}-RCO-10650M-IQ3_S_RCO.gguf"), 10_649_952_448),
            sized(&format!("mmproj-{m}-F16.gguf"), 3_849_174_048),
            sized("dflash-Muse-Glimmer-1.5-30B-Q4_0.gguf", 1_573_620_736),
        ])
    }

    #[test]
    fn versions_are_named_by_what_differs_and_sorted_by_size() {
        let all = muse();
        assert_eq!(
            all.iter().map(|v| v.label.as_str()).collect::<Vec<_>>(),
            ["Q4_K_M", "IQ4_XS", "Q3_K_M", "IQ3_S", "IQ3_XXS", "RCO-10650M-IQ3_S_RCO"]
        );
        assert!(all.iter().all(|v| v.images.is_some() && v.drafter.is_some()));
    }

    #[test]
    fn a_split_version_is_one_entry_and_a_lone_one_keeps_a_name() {
        let split = versions(&[sized("q8/M-Q8_0-00002-of-00002.gguf", 5), sized("q8/M-Q8_0-00001-of-00002.gguf", 7)]);
        assert_eq!((split.len(), split[0].size(), split[0].label.as_str()), (1, 12, "Q8_0"));
        assert!(split[0].files[0].path.contains("00001"));
        assert_eq!(versions(&[sized("stories260K.gguf", 1)])[0].label, "stories260K");
        assert_eq!(versions(&[sized("tiny-llama.gguf", 1)])[0].label, "tiny-llama");
        assert_eq!(versions(&[]), []);
        // one name being the start of another leaves neither label empty
        let nested = versions(&[sized("model-a.gguf", 1), sized("model-a-b.gguf", 2)]);
        assert!(nested.iter().all(|v| !v.label.is_empty()), "{nested:?}");
    }

    /// Some of the files of AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF, with their real sizes.
    fn qwen4() -> Vec<RepoFile> {
        let m = "Qwen4-35B-A3B-Uncensored-AD";
        vec![
            sized(&format!("recompute-20261205/gguf/{m}-IQ3_S-00001-of-00002.gguf"), 19_570_000_000),
            sized(&format!("recompute-20261205/gguf/{m}-IQ3_S-00002-of-00002.gguf"), 11_520_258_240),
            sized(&format!("recompute-20261205/gguf/{m}-Q4_K_M.gguf"), 38_540_000_000),
            sized(&format!("{m}-IQ3_S-00001-of-00002.gguf"), 19_570_000_000),
            sized(&format!("{m}-IQ3_S-00002-of-00002.gguf"), 11_520_258_240),
            sized(&format!("{m}-Q4_K_M-00001-of-00002.gguf"), 24_460_000_000),
            sized(&format!("{m}-Q4_K_M-00002-of-00002.gguf"), 14_080_000_000),
        ]
    }

    #[test]
    fn a_second_copy_in_another_folder_is_not_part_of_the_version() {
        let files = qwen4();
        let all = versions(&files);
        let sizes: Vec<_> = all.iter().map(|v| (v.label.as_str(), v.files.len(), v.size())).collect();
        assert_eq!(sizes, [("Q4_K_M", 2, 38_540_000_000), ("IQ3_S", 2, 31_090_258_240)]);
        // `ember pull` takes the same files
        assert_eq!(select(&files, Some("IQ3_S"), None).unwrap(), all[1].files.iter().collect::<Vec<_>>());
        let copy = select(&files, None, Some("recompute-20261205/gguf/Qwen4-35B-A3B-Uncensored-AD-Q4_K_M.gguf"));
        assert_eq!(paths_of(copy.unwrap()), [files[2].path.as_str()], "a file named in full is that one");
    }

    /// A card with this much free, on a PC with 24 GB of free RAM.
    fn room(card_mib: u64) -> Room {
        Room { card: card_mib, keep: 512, ram: 24 << 10, beyond: 0 }
    }

    #[test]
    fn a_model_of_experts_may_be_bigger_than_the_card() {
        let size = 21_713_462_944; // Qwen3.8-35B-A3B Q4_K_M
        let pc = |ram_gb: u64| Room { ram: ram_gb << 10, ..room(15_458) };
        assert_eq!(fit_alone(size, true, &pc(24)), Fit::Shared);
        assert_eq!(fit_alone(size, false, &pc(24)), Fit::TooBig, "it would crawl in normal RAM");
        assert_eq!(fit_alone(size, true, &pc(12)), Fit::Shared);
        assert_eq!(fit_alone(size, true, &pc(11)), Fit::TooBig, "it would take 7.6 GB and leave less than 4");
        assert_eq!(fit_alone(size, true, &pc(0)), Fit::TooBig, "a Mac, or not known");
        assert_eq!(fit_alone(size / 2, true, &pc(24)), Fit::Fits);
        // all of it in RAM when there is room for that, else only what the card cannot take
        assert_eq!((pc(28).ram_for(size), pc(16).ram_for(size)), (20_707, 7_809));
    }

    #[test]
    fn a_limit_is_what_a_model_may_take_of_the_card() {
        let free = 15_458;
        let whole = Room::within(free, None, 512, 0);
        assert_eq!((whole.avail(), whole.margin()), (free - 512, 512));
        // the limit leaves more than enough beside the model: all of it is for the model
        let half = Room::within(free, Some(8192), 512, 0);
        assert_eq!((half.avail(), half.margin()), (8192, free - 8192));
        // a limit just under what is free still keeps the safety margin
        let near = Room::within(free, Some(free - 100), 512, 0);
        assert_eq!((near.avail(), near.margin()), (free - 512, 512));
        // more than there is free
        assert_eq!(Room::within(free, Some(16_384), 512, 0).avail(), free - 512);
    }

    #[test]
    fn what_is_recommended_follows_the_limit() {
        let all = muse();
        let (whole, capped) = (Room::within(15_458, None, 512, 0), Room::within(15_458, Some(13 << 10), 512, 0));
        assert!(all.iter().any(|v| fit(v, &whole).on_card() && !fit(v, &capped).on_card()), "the limit rules one out");
        let best = &all[best_fit(&all, &capped).unwrap()];
        assert!(fit(best, &capped).on_card() && (best.size() >> 20) + WORK_MIB <= 13 << 10, "{}", best.label);
        assert!(too_big(20 << 30, false, &Room::within(15_458, Some(8192), 512, 0)).contains("limit"));
        assert!(!too_big(20 << 30, false, &Room::within(15_458, None, 512, 0)).contains("limit"));
    }

    #[test]
    fn a_word_table_needs_no_memory() {
        let mut all = versions(&qwen4()).into_iter().map(|v| Version { experts: true, ..v }).collect::<Vec<_>>();
        // 15 GB free on the card and 16 GB of normal RAM
        let pc = Room { ram: 16 << 10, ..room(15_458) };
        assert_eq!(all.iter().map(|v| fit(v, &pc)).collect::<Vec<_>>(), [Fit::TooBig, Fit::TooBig]);
        for version in &mut all {
            version.table = version.files[1].size;
        }
        assert_eq!(all.iter().map(|v| fit(v, &pc)).collect::<Vec<_>>(), [Fit::Shared, Fit::Shared]);
        assert_eq!(all[1].size(), 31_090_258_240, "all of it is downloaded");
    }

    #[test]
    fn a_model_on_the_disk_counts_without_its_table() {
        let dir = std::env::temp_dir().join(format!("ember-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("m-Q4-00001-of-00002.gguf");
        std::fs::write(&first, gguf::tests::sample("qwen4exp", 4096)).unwrap();
        let mut second = gguf::tests::sample_with_table(None);
        second.resize(5000, 0);
        std::fs::write(dir.join("m-Q4-00002-of-00002.gguf"), second).unwrap();
        assert_eq!(size_of(&first) - in_memory(&first), 4900);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_fit_labels_and_the_best_fit_follow_the_card() {
        let all = muse();
        // a 16 GB card with 0.9 GB held by other programs
        let free = 16380 - 922;
        assert_eq!(
            all.iter().map(|v| fit(v, &room(free))).collect::<Vec<_>>(),
            [Fit::TooBig, Fit::Tight, Fit::Fits, Fit::WithDrafter, Fit::WithDrafter, Fit::WithDrafter]
        );
        let best = |free| best_fit(&all, &room(free)).map(|i| all[i].label.as_str());
        assert_eq!(best(free), Some("IQ3_S"));
        // less room: the largest alone, not a much smaller one with its drafter; then nothing
        assert_eq!(best(16380 - 2048), Some("Q3_K_M"));
        assert_eq!(best(16380 - 2600), Some("IQ3_XXS"));
        assert_eq!(best(16380 - 2830), Some("IQ3_S"));
        assert_eq!(best(11700), Some("IQ3_XXS"));
        assert_eq!(best(6000), None);
        // no drafter in the repository: the largest that fits alone
        let plain: Vec<Version> = all.iter().cloned().map(|v| Version { drafter: None, ..v }).collect();
        assert_eq!(best_fit(&plain, &room(free)).map(|i| plain[i].label.as_str()), Some("Q3_K_M"));
    }

    #[test]
    fn a_file_name_that_would_leave_the_folder_is_dropped() {
        let tree = json!([{"type": "file", "path": "..\\..\\x.gguf", "size": 1}, {"type": "file", "path": "C:x.gguf", "size": 1}]);
        assert_eq!(parse_tree(&tree), []);
        assert_eq!(url_path("a b/ü#1.gguf"), "a%20b/%C3%BC%231.gguf");
    }

    #[test]
    fn a_pending_download_is_remembered_measured_and_discarded() {
        let home = std::env::temp_dir().join(format!("ember-hf-test-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        paths::test_home::set(Some(home.clone()));
        let version = Version {
            label: "Q4".into(),
            files: vec![sized("a.gguf", 10)],
            images: Some(sized("mmproj.gguf", 4)),
            drafter: None,
            experts: false,
            table: 0,
        };
        let pending = Pending { repo: "o/n".into(), version };
        assert_eq!((pending.total(), pending.arrived()), (14, 0));
        let dir = folder_of("o/n");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.gguf.part"), b"123").unwrap();
        std::fs::write(dir.join("mmproj.gguf"), b"1234").unwrap();
        assert_eq!(pending.arrived(), 7);
        // cancelled before the first byte: the record stays for the next time
        let cancel = Cancel::default();
        cancel.cancel();
        assert!(pending.run(&cancel, &|_| {}).is_err());
        assert_eq!(Pending::load(), Some(pending.clone()));
        pending.discard().unwrap();
        assert!(Pending::load().is_none() && !dir.join("a.gguf.part").exists() && dir.join("mmproj.gguf").exists());
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
    }

    fn rf(path: &str) -> RepoFile {
        RepoFile { path: path.into(), size: 1, sha256: None }
    }

    fn repo() -> Vec<RepoFile> {
        [
            "Muse-Glimmer-1.5-30B-Uncensored-IQ3_S.gguf",
            "Muse-Glimmer-1.5-30B-Uncensored-RCO-10650M-IQ3_S_RCO.gguf",
            "Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf",
            "Muse-Glimmer-1.5-30B-Uncensored-Q4_K_M.gguf",
            "Muse-Glimmer-1.5-30B-Uncensored-LoRA.gguf",
            "mmproj-Muse-Glimmer-1.5-30B-Uncensored-F16.gguf",
            "dflash-Muse-Glimmer-1.5-30B-Q4_0.gguf",
            "big/Model-Q8_0-00001-of-00002.gguf",
            "big/Model-Q8_0-00002-of-00002.gguf",
        ]
        .iter()
        .map(|p| rf(p))
        .collect()
    }

    fn paths_of(v: Vec<&RepoFile>) -> Vec<&str> {
        v.into_iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn selects_by_quant_name_exactly() {
        let r = repo();
        assert_eq!(
            paths_of(select(&r, Some("q3_k_m"), None).unwrap()),
            ["Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf"]
        );
        // IQ3_S must not also match IQ3_S_RCO, and Q4_0 must not match the draft model
        assert_eq!(paths_of(select(&r, Some("IQ3_S"), None).unwrap()), ["Muse-Glimmer-1.5-30B-Uncensored-IQ3_S.gguf"]);
        assert!(select(&r, Some("Q4_0"), None).is_err());
        assert!(select(&r, Some("K_M"), None).unwrap_err().to_string().contains("several"));
        assert!(select(&r, None, None).unwrap_err().to_string().contains("Q4_K_M"));
    }

    #[test]
    fn selects_every_part_of_a_split_model_and_exact_files() {
        let r = repo();
        assert_eq!(paths_of(select(&r, Some("Q8_0"), None).unwrap()).len(), 2);
        assert_eq!(paths_of(select(&r, None, Some("model-q8_0-00002-of-00002.gguf")).unwrap()).len(), 2);
        assert_eq!(stem("x/Model-Q8_0-00001-of-00002.gguf"), "Model-Q8_0");
        assert_eq!(stem("Best-of-2026-Q4_K_M.gguf"), "Best-of-2026-Q4_K_M");
        assert!(select(&r, None, Some("missing.gguf")).is_err());
    }

    #[test]
    fn reads_the_file_list_with_sizes_and_checksums() {
        let tree = json!([
            {"type": "directory", "path": "big"},
            {"type": "file", "path": "README.md", "size": 10},
            {"type": "file", "path": "a.gguf", "size": 135, "lfs": {"oid": "abc", "size": 7_205_246_144u64}},
        ]);
        assert_eq!(
            parse_tree(&tree),
            [RepoFile { path: "a.gguf".into(), size: 7_205_246_144, sha256: Some("abc".into()) }]
        );
    }

    #[test]
    fn merges_search_pages_without_duplicates() {
        let h = |id: &str, t: f64| Hit {
            id: id.into(),
            downloads: 0,
            likes: 0,
            updated: String::new(),
            trending: t,
            images: false,
        };
        let out = merge_hits(vec![vec![h("a", 1.0), h("b", 5.0)], vec![h("b", 5.0), h("c", 3.0)]], Sort::Trending, 2);
        assert_eq!(out.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
    }
}
