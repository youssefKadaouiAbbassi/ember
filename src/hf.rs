//! Hugging Face: find GGUF models, list a repository's files, download with resume and checksum.

use crate::http;
use crate::models::{self, Kind};
use crate::paths::{self, Config, ModelEntry};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::path::PathBuf;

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

fn sort_key(sort: &str) -> &'static str {
    match sort {
        "downloads" => "downloads",
        "recent" => "lastModified",
        _ => "trendingScore",
    }
}

/// Merge result pages, drop duplicates and order by the chosen measure.
pub fn merge_hits(pages: Vec<Vec<Hit>>, sort: &str, limit: usize) -> Vec<Hit> {
    let mut all: Vec<Hit> = Vec::new();
    for hit in pages.into_iter().flatten() {
        if !all.iter().any(|h| h.id == hit.id) {
            all.push(hit);
        }
    }
    match sort_key(sort) {
        "downloads" => all.sort_by_key(|h| std::cmp::Reverse(h.downloads)),
        "lastModified" => all.sort_by(|a, b| b.updated.cmp(&a.updated)),
        _ => all.sort_by(|a, b| b.trending.total_cmp(&a.trending)),
    }
    all.truncate(limit);
    all
}

pub fn search(query: &str, uncensored: bool, sort: &str, limit: usize) -> Result<Vec<Hit>> {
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
            ("sort", sort_key(sort)),
            ("direction", "-1"),
            ("limit", &limit_s),
        ];
        let page = http::get_json_query(&format!("{HUB}/api/models"), &params, token().as_deref())?;
        pages.push(
            page.as_array()
                .map(|a| {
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
                })
                .unwrap_or_default(),
        );
    }
    Ok(merge_hits(pages, sort, limit))
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepoFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

pub fn parse_tree(tree: &Value) -> Vec<RepoFile> {
    tree.as_array()
        .map(|a| {
            a.iter()
                .filter(|f| f["type"] == "file")
                .filter_map(|f| {
                    let path = f["path"].as_str()?.to_string();
                    path.to_lowercase().ends_with(".gguf").then(|| RepoFile {
                        path,
                        size: f["lfs"]["size"].as_u64().or(f["size"].as_u64()).unwrap_or(0),
                        sha256: f["lfs"]["oid"].as_str().map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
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

/// File name without `.gguf` and without a `-00001-of-00003` part suffix.
fn stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = &name[..name.len().saturating_sub(5)];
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
    let wanted: Vec<String> = if let Some(name) = file {
        let hit = files.iter().find(|f| {
            f.path.eq_ignore_ascii_case(name) || f.path.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(name))
        });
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
        1 => Ok(files.iter().filter(|f| stem(&f.path) == wanted[0]).collect()),
        _ => bail!(
            "\"{}\" matches several files, use --file with one of:\n{}",
            quant.unwrap_or(""),
            wanted.iter().map(|s| format!("  {s}.gguf")).collect::<Vec<_>>().join("\n")
        ),
    }
}

/// How a model file of this size sits on a card with `total_mib` of memory.
pub fn fit_hint(size: u64, total_mib: Option<u64>) -> &'static str {
    let Some(total) = total_mib else { return "" };
    let mib = size >> 20;
    // weights, plus context and work buffers, plus what other apps usually hold
    if mib + 2600 <= total {
        "fits the GPU"
    } else if mib + 1200 <= total {
        "tight: fits only with little else on the GPU"
    } else {
        "too big: part would run on the CPU"
    }
}

fn fetch(repo: &str, f: &RepoFile, dir: &std::path::Path) -> Result<PathBuf> {
    let dest = dir.join(f.path.rsplit('/').next().unwrap_or(&f.path));
    if std::fs::metadata(&dest).is_ok_and(|m| m.len() == f.size) {
        eprintln!("  {} is already here", dest.display());
        return Ok(dest);
    }
    let url = format!("{HUB}/{repo}/resolve/main/{}?download=true", f.path);
    let sum = http::download(&url, &dest, token().as_deref())?;
    if let Some(want) = &f.sha256
        && !want.eq_ignore_ascii_case(&sum)
    {
        std::fs::remove_file(&dest).ok();
        bail!("{} arrived damaged (checksum mismatch); it was deleted, run the command again", f.path);
    }
    Ok(dest)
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
    let dir = o.dir.clone().unwrap_or_else(|| paths::models_dir().join(o.repo.replace('/', "--")));
    let names: Vec<(String, u64)> = all.iter().map(|f| (f.path.clone(), f.size)).collect();
    let (proj, draft) = models::pick_companions(main[0].path.rsplit('/').next().unwrap_or(""), &names);
    let by_name = |n: &Option<String>| n.as_ref().and_then(|n| all.iter().find(|f| &f.path == n));

    let total: u64 = main.iter().map(|f| f.size).sum();
    eprintln!("Downloading {} ({}) to {}", stem(&main[0].path), http::human_size(total), dir.display());
    let mut first = None;
    for f in &main {
        let p = fetch(o.repo, f, &dir)?;
        first.get_or_insert(p);
    }
    let got = |want: bool, f: Option<&RepoFile>, what: &str, flag: &str| -> Result<Option<PathBuf>> {
        match (want, f) {
            (true, Some(f)) => Ok(Some(fetch(o.repo, f, &dir)?)),
            (true, None) => {
                eprintln!("This repository has no {what}.");
                Ok(None)
            }
            (false, Some(f)) => {
                eprintln!(
                    "Also available: {what} {} ({}); add {flag} to download it.",
                    f.path,
                    http::human_size(f.size)
                );
                Ok(None)
            }
            (false, None) => Ok(None),
        }
    };
    let proj_path = got(o.vision, by_name(&proj), "image projector", "--vision")?;
    let draft_path = got(o.draft, by_name(&draft), "draft model", "--draft")?;
    models::add(cfg, &first.unwrap(), None, proj_path, draft_path, Some(o.repo.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn fit_hint_for_a_16_gb_card() {
        assert_eq!(fit_hint(12_524_102_336, Some(16376)), "fits the GPU");
        assert_eq!(fit_hint(15_218_454_464, Some(16376)), "tight: fits only with little else on the GPU");
        assert_eq!(fit_hint(16_935_316_192, Some(16376)), "too big: part would run on the CPU");
        assert_eq!(fit_hint(1, None), "");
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
        let out = merge_hits(vec![vec![h("a", 1.0), h("b", 5.0)], vec![h("b", 5.0), h("c", 3.0)]], "trending", 2);
        assert_eq!(out.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
    }
}
