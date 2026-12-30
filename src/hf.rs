//! Hugging Face: find GGUF models, list a repository's files, download with resume and checksum.

use crate::events::{Cancel, Event};
use crate::models::{self, Kind};
use crate::paths::{self, Config, ModelEntry};
use crate::{download, gguf, http};
use anyhow::{Context, Result, anyhow, bail};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const HUB: &str = "https://huggingface.co";

fn token() -> Option<String> {
    std::env::var("HF_TOKEN").ok().filter(|t| !t.is_empty())
}

/// What Hugging Face says about a model. Its owner writes the card by hand, so anything can be in there.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Page {
    id: String,
    downloads: Option<u64>,
    likes: Option<u64>,
    last_modified: Option<String>,
    created_at: Option<String>,
    trending_score: Option<f64>,
    #[serde(rename = "pipeline_tag")]
    pipeline_tag: Option<String>,
    gated: Option<Gated>,
    gguf: Option<Inside>,
    card_data: Option<Card>,
}

/// `false`, or how access is granted ("auto", "manual").
#[derive(Deserialize)]
#[serde(untagged)]
enum Gated {
    Always(bool),
    AfterAsking(IgnoredAny),
}

#[derive(Deserialize)]
struct Inside {
    architecture: Option<String>,
}

#[derive(Deserialize)]
struct Card {
    base_model: Option<Bases>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Bases {
    One(String),
    Several(Vec<String>),
    Unreadable(IgnoredAny),
}

impl Page {
    /// The repositories it says it was made from.
    fn bases(&self) -> Vec<String> {
        match self.card_data.as_ref().and_then(|card| card.base_model.as_ref()) {
            Some(Bases::One(base)) => vec![base.clone()],
            Some(Bases::Several(bases)) => bases.clone(),
            Some(Bases::Unreadable(_)) | None => Vec::new(),
        }
    }
}

/// A file or folder of a repository.
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    #[serde(default)]
    size: u64,
    lfs: Option<Large>,
}

#[derive(Deserialize)]
struct Large {
    oid: String,
    size: u64,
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

impl From<Page> for Hit {
    fn from(page: Page) -> Hit {
        Hit {
            updated: page.last_modified.or(page.created_at).unwrap_or_default().chars().take(10).collect(),
            images: page.pipeline_tag.is_some_and(|tag| tag.contains("image")),
            trending: page.trending_score.unwrap_or(0.0),
            downloads: page.downloads.unwrap_or(0),
            likes: page.likes.unwrap_or(0),
            id: page.id,
        }
    }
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
    let pages = http::at_once(&queries, |q| {
        let limit_s = limit.to_string();
        let params = [
            ("search", q.as_str()),
            ("filter", "gguf"),
            ("sort", sort.key()),
            ("direction", "-1"),
            ("limit", &limit_s),
        ];
        let pages: Vec<Page> = http::get_json(&format!("{HUB}/api/models"), &params, token().as_deref())?;
        Ok(pages.into_iter().map(Hit::from).collect())
    })?;
    Ok(merge_hits(pages, sort, limit))
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RepoFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

impl RepoFile {
    /// Its name without the folders it is in.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// The GGUF files of a repository.
fn models_in(tree: Vec<Entry>) -> Vec<RepoFile> {
    // a name that would leave the download folder on Windows is not a file ember fetches
    let wanted = |path: &str| !path.contains(['\\', ':']) && path.to_lowercase().ends_with(".gguf");
    let files = tree.into_iter().filter(|entry| entry.kind == "file" && wanted(&entry.path));
    files
        .map(|Entry { path, size, lfs, .. }| match lfs {
            Some(large) => RepoFile { path, size: large.size, sha256: Some(large.oid) },
            None => RepoFile { path, size, sha256: None },
        })
        .collect()
}

pub fn files(repo: &str) -> Result<Vec<RepoFile>> {
    let url = format!("{HUB}/api/models/{repo}/tree/main");
    let tree = http::get_json(&url, &[("recursive", "true")], token().as_deref())
        .with_context(|| format!("cannot list {repo} (check the name: owner/repository)"))?;
    let list = models_in(tree);
    if list.is_empty() {
        bail!("{repo} has no GGUF files");
    }
    Ok(list)
}

/// The name of a repository without its owner, and without the word for its file format.
pub fn short_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo).trim_end_matches("-GGUF")
}

/// A model's name without what follows its size: finetunes, formats and drafters of one model all
/// share it. `Qwen3-Coder-30B-A3B-Instruct` is `Qwen3-Coder-30B-A3B`.
pub fn family_name(repo: &str) -> &str {
    let name = short_name(repo);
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
    end.map_or(name, |end| &name[..end])
}

/// The family names of a repository and of what it was made from.
pub fn lineage(repo: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut next = Some(repo.to_string());
    for _ in 0..4 {
        let Some(repo) = next.take() else { break };
        // a page that is gone ends the line: what was found before it still counts
        let page: Page =
            http::get_json(&format!("{HUB}/api/models/{repo}"), &[], token().as_deref()).unwrap_or_default();
        // a renamed repository answers under its new name
        let name = family_name(if page.id.is_empty() { &repo } else { &page.id }).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
        next = page.bases().into_iter().next();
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
    let pages: Vec<Page> = http::get_json(&format!("{HUB}/api/models"), &params, token().as_deref())?;
    let of_one = |page: &Page| {
        let architecture = page.gguf.as_ref().and_then(|inside| inside.architecture.as_deref());
        architecture.is_some_and(|arch| architectures.contains(&arch))
    };
    let found = |page: Page| Found { bases: page.bases(), downloads: page.downloads.unwrap_or(0), repo: page.id };
    Ok(pages.into_iter().filter(of_one).map(found).collect())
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
        let named = |f: &&RepoFile| f.name().eq_ignore_ascii_case(name);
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

/// What stays as it is in the path of an address.
const IN_A_PATH: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b'/');

fn url_of(repo: &str, f: &RepoFile) -> String {
    format!("{HUB}/{repo}/resolve/main/{}?download=true", utf8_percent_encode(&f.path, IN_A_PATH))
}

pub fn dest_of(f: &RepoFile, dir: &Path) -> PathBuf {
    dir.join(f.name())
}

/// Fetches one file, unless it is already there, and checks it against the repository's checksum.
fn fetch(repo: &str, f: &RepoFile, dir: &Path, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    let dest = dest_of(f, dir);
    if std::fs::metadata(&dest).is_ok_and(|m| m.len() == f.size) {
        progress(f.size, f.size);
        return Ok(dest);
    }
    download::fetch(&url_of(repo, f), &dest, token().as_deref(), f.sha256.as_deref(), cancel, progress)?;
    Ok(dest)
}

/// The same for one of several files that count together: `before` bytes of `total` came earlier.
pub fn fetch_among(
    (before, total): (u64, u64),
    repo: &str,
    f: &RepoFile,
    dir: &Path,
    cancel: &Cancel,
    on: &dyn Fn(Event),
) -> Result<PathBuf> {
    on(Event::File(f.name().to_string()));
    fetch(repo, f, dir, cancel, &|done, _| on(Event::Progress { done: before + done, total }))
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
pub fn pull(cfg: &mut Config, o: &PullOpts, on: &dyn Fn(Event)) -> Result<ModelEntry> {
    let all = files(o.repo)?;
    let main = select(&all, o.quant, o.file)?;
    if models::classify(&main[0].path) != Kind::Model {
        bail!("{} goes with a model and does not run alone; pull the model with --vision or --draft", main[0].path);
    }
    let dir = o.dir.clone().unwrap_or_else(|| folder_of(o.repo));
    let names: Vec<(String, u64)> = all.iter().map(|f| (f.path.clone(), f.size)).collect();
    let (proj, draft) = models::pick_companions(main[0].name(), &names);
    let by_name = |n: &Option<String>| n.as_ref().and_then(|n| all.iter().find(|f| &f.path == n));

    let total: u64 = main.iter().map(|f| f.size).sum();
    note!("Downloading {} ({}) to {}", stem(&main[0].path), http::human_size(total), dir.display());
    let bring = |f: &RepoFile| fetch_among((0, f.size), o.repo, f, &dir, &Cancel::default(), on);
    let mut first = None;
    for f in &main {
        let p = bring(f)?;
        first.get_or_insert(p);
    }
    let got = |want: bool, f: Option<&RepoFile>, what: &str, flag: &str| -> Result<Option<PathBuf>> {
        match (want, f) {
            (true, Some(f)) => bring(f).map(Some),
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
        ["blob" | "resolve" | "raw", _, file @ ..] if !file.is_empty() => {
            Some(percent_decode_str(&file.join("/")).decode_utf8_lossy().into_owned())
        }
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
    let info: Page = http::get_json_or_status(&url, &[], token().as_deref())
        .map_err(|_| anyhow!("Hugging Face could not be reached. Check the internet connection."))?
        .map_err(|(status, _)| anyhow!(refusal(repo, status)))?;
    if matches!(info.gated, Some(Gated::AfterAsking(_) | Gated::Always(true))) && token().is_none() {
        bail!("{repo} is gated: its owner only lets people download it after asking on Hugging Face.");
    }
    let tree = http::get_json_or_status(&format!("{url}/tree/main"), &[("recursive", "true")], token().as_deref())
        .map_err(|_| anyhow!("Hugging Face could not be reached. Check the internet connection."))?
        .map_err(|(status, _)| anyhow!(refusal(repo, status)))?;
    let mut found = versions(&models_in(tree));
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
                len(&dest).filter(|n| *n == f.size).or_else(|| len(&download::part_of(&dest))).unwrap_or(0).min(f.size)
            })
            .sum()
    }

    /// Forgets the download and deletes its partial files. Finished files stay.
    pub fn discard(&self) -> Result<()> {
        let dir = folder_of(&self.repo);
        for f in self.version.all() {
            let part = download::part_of(&dest_of(f, &dir));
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
            got.push(fetch_among((before, total), &self.repo, f, &dir, cancel, on)?);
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
        Config::edit_model(&entry.name, |m| m.clone_from(&entry))?;
        std::fs::remove_file(Pending::record()).ok();
        Ok(entry)
    }
}

#[cfg(test)]
pub mod tests {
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
    pub fn muse() -> Vec<Version> {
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
    pub fn qwen4() -> Vec<RepoFile> {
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
    fn a_file_name_that_would_leave_the_folder_is_dropped() {
        let tree = json!([{"type": "file", "path": "..\\..\\x.gguf", "size": 1}, {"type": "file", "path": "C:x.gguf", "size": 1}]);
        assert_eq!(models_in(serde_json::from_value(tree).unwrap()), []);
        assert_eq!(utf8_percent_encode("a b/ü#1.gguf", IN_A_PATH).to_string(), "a%20b/%C3%BC%231.gguf");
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
            models_in(serde_json::from_value(tree).unwrap()),
            [RepoFile { path: "a.gguf".into(), size: 7_205_246_144, sha256: Some("abc".into()) }]
        );
    }

    #[test]
    fn a_page_is_read_whatever_its_owner_wrote() {
        let page = |json| serde_json::from_value::<Page>(json).unwrap();
        assert_eq!(page(json!({"cardData": {"base_model": "a/b"}})).bases(), ["a/b"]);
        assert_eq!(page(json!({"cardData": {"base_model": ["a/b", "c/d"]}})).bases(), ["a/b", "c/d"]);
        for card in [json!(null), json!({}), json!({"base_model": null}), json!({"base_model": {"x": 1}})] {
            assert_eq!(page(json!({"cardData": card})).bases(), [""; 0]);
        }
        assert!(matches!(page(json!({"gated": false})).gated, Some(Gated::Always(false))));
        assert!(matches!(page(json!({"gated": "manual"})).gated, Some(Gated::AfterAsking(_))));
        let hit = Hit::from(page(json!({"id": "a/b", "createdAt": "2026-12-01T10:00:00", "likes": null})));
        assert_eq!((hit.id.as_str(), hit.updated.as_str(), hit.likes), ("a/b", "2026-12-01", 0));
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
