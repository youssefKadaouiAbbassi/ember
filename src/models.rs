//! The models ember knows about: files it downloaded and files registered from anywhere on disk.

use crate::gguf;
use crate::paths::{self, AUTO_CTX, Config, ModelEntry};
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind {
    Model,
    Projector,
    Draft,
}

pub fn classify(file_name: &str) -> Kind {
    let n = file_name.to_lowercase();
    if n.contains("mmproj") {
        Kind::Projector
    } else if ["dflash", "dspark", "eagle3", "draft"].iter().any(|t| n.contains(t))
        || n.rsplit('/').next().is_some_and(|f| f.starts_with("mtp-"))
    {
        Kind::Draft
    } else {
        Kind::Model
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).count()
}

fn base_name(file_name: &str) -> &str {
    let n = file_name;
    for prefix in ["mmproj-", "dflash-", "dspark-", "draft-", "eagle3-", "mtp-"] {
        // a name may have letters of several bytes, which cannot be cut anywhere
        if let Some((start, rest)) = n.split_at_checked(prefix.len())
            && start.eq_ignore_ascii_case(prefix)
            && !rest.is_empty()
        {
            return rest;
        }
    }
    n
}

/// From the files next to a model, pick its image projector and its draft model.
/// `files` holds (file name, size in bytes).
pub fn pick_companions(model: &str, files: &[(String, u64)]) -> (Option<String>, Option<String>) {
    let related = |kind: Kind| -> Vec<&(String, u64)> {
        let all: Vec<_> =
            files.iter().filter(|f| f.0.to_lowercase().ends_with(".gguf") && classify(&f.0) == kind).collect();
        // in a folder shared by several models, only take files named after this one
        let named: Vec<_> = all.iter().copied().filter(|f| common_prefix(base_name(&f.0), model) >= 8).collect();
        if named.is_empty() && all.len() == 1 { all } else { named }
    };
    let is_plain_f16 = |n: &str| {
        let n = n.to_lowercase();
        n.contains("f16") && !n.contains("bf16")
    };
    // plain F16 projectors also run well on the CPU, where ember puts them by default
    let projector = related(Kind::Projector)
        .into_iter()
        .max_by_key(|f| (common_prefix(base_name(&f.0), model), is_plain_f16(&f.0)))
        .map(|f| f.0.clone());
    let draft = related(Kind::Draft)
        .into_iter()
        .max_by_key(|f| (common_prefix(base_name(&f.0), model), std::cmp::Reverse(f.1)))
        .map(|f| f.0.clone());
    (projector, draft)
}

/// The image projector and the draft model found in the folder of `model`.
pub fn discover(model: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let Some(dir) = model.parent() else {
        return (None, None);
    };
    let files: Vec<(String, u64)> = std::fs::read_dir(dir).map_or_default(|rd| {
        rd.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok()?.len()))).collect()
    });
    let name = model.file_name().unwrap_or_default().to_string_lossy();
    let (p, d) = pick_companions(&name, &files);
    (p.map(|f| dir.join(f)), d.map(|f| dir.join(f)))
}

/// The image projector and the drafter that switching them on uses.
pub fn companions(model: &ModelEntry) -> (Option<PathBuf>, Option<PathBuf>) {
    let (images, drafter) = discover(&model.path);
    let best = model.best_draft.clone().filter(|f| f.is_file());
    (model.mmproj.clone().or(images), model.draft.clone().or(best).or(drafter))
}

/// The model as it is started: with its own choices, and the defaults where it has none. `images` and
/// `drafter` then say what is on, also for a drafter inside the model.
pub fn as_set(cfg: &Config, model: &ModelEntry) -> ModelEntry {
    with_companions(cfg, model, companions(model))
}

/// The same for who knows its `companions` already.
pub fn with_companions(
    cfg: &Config,
    model: &ModelEntry,
    (images, drafter): (Option<PathBuf>, Option<PathBuf>),
) -> ModelEntry {
    let reads = model.images.unwrap_or(cfg.defaults.images);
    let drafts = model.drafter.unwrap_or(cfg.defaults.drafter);
    ModelEntry {
        mmproj: images.filter(|_| reads),
        draft: drafter.filter(|_| drafts),
        images: Some(reads),
        drafter: Some(drafts),
        engine: Some(model.engine.unwrap_or(cfg.defaults.engine)),
        ctx: model.ctx.or(cfg.defaults.ctx).filter(|ctx| *ctx != AUTO_CTX),
        ..model.clone()
    }
}

/// The choice of a model whose companion was asked for: on, by the default where that does it.
pub fn switched_on(own: Option<bool>, default: bool) -> Option<bool> {
    if own.unwrap_or(default) { own } else { Some(true) }
}

/// A companion that is in the folder and not in use was switched off, or left out of the download.
pub fn keep_off_what_is_off(model: &mut ModelEntry) {
    let (images, drafter) = companions(model);
    if model.mmproj.is_none() && images.is_some() {
        model.images = Some(false);
    }
    if model.draft.is_none() && drafter.is_some() {
        model.drafter = Some(false);
    }
}

/// Once, for a config of an ember up to 0.2.0-alpha.15: what was switched off then stays off.
pub fn settle_old() -> Result<()> {
    if !paths::config_file().is_file() || Config::load()?.settled {
        return Ok(());
    }
    Config::update(|c| {
        c.models.iter_mut().for_each(keep_off_what_is_off);
        c.settled = true;
    })?;
    Ok(())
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

/// Deletes those of `files` that ember downloaded and that none of `models` uses or could switch on.
pub fn delete_unused<'a>(files: impl IntoIterator<Item = &'a PathBuf>, models: &[ModelEntry]) -> Result<()> {
    let kept: Vec<PathBuf> = models
        .iter()
        .flat_map(|m| {
            let (images, drafter) = companions(m);
            parts_of(&m.path).into_iter().chain(images).chain(drafter).chain(m.best_draft.clone())
        })
        .collect();
    for file in files.into_iter().filter(|f| f.starts_with(paths::models_dir()) && !kept.contains(f)) {
        if file.is_file() {
            std::fs::remove_file(file).with_context(|| format!("cannot delete {}", file.display()))?;
        }
        // gone only when nothing else is left in it
        if let Some(dir) = file.parent() {
            std::fs::remove_dir(dir).ok();
        }
    }
    Ok(())
}

/// `stem`, or `stem-2` and so on when a model from another file that still exists has that name.
fn free_name(stem: &str, path: &Path, models: &[ModelEntry]) -> String {
    let taken =
        |name: &str| models.iter().any(|m| m.name.eq_ignore_ascii_case(name) && m.path != path && m.path.is_file());
    let mut name = stem.to_string();
    let mut number = 2;
    while taken(&name) {
        name = format!("{stem}-{number}");
        number += 1;
    }
    name
}

/// Register a GGUF file that is already on disk. Nothing is copied.
pub fn add(
    cfg: &mut Config,
    path: &Path,
    name: Option<String>,
    mmproj: Option<PathBuf>,
    draft: Option<PathBuf>,
    repo: Option<String>,
) -> Result<ModelEntry> {
    let path = std::path::absolute(path)?;
    let meta = gguf::read(&path)?;
    if meta.is_projector() || classify(&path.file_name().unwrap_or_default().to_string_lossy()) != Kind::Model {
        bail!("{} is an image projector or a draft model, not a chat model; add the main model file", path.display());
    }
    if !meta.has_chat_template() {
        note!("note: this file carries no chat template; chat may need `--chat-template-file` in its extra_args");
    }
    for extra in [&mmproj, &draft].into_iter().flatten() {
        gguf::read(extra)?;
    }
    let (found_proj, found_draft) = discover(&path);
    let mut made = None;
    *cfg = Config::update(|c| {
        let name = name.unwrap_or_else(|| {
            free_name(&stem(&path.file_name().unwrap_or_default().to_string_lossy()), &path, &c.models)
        });
        let old = c.models.iter().find(|m| m.name.eq_ignore_ascii_case(&name) || m.path == path).cloned();
        let choice = |asked: bool, own: Option<bool>, default| if asked { switched_on(own, default) } else { own };
        let (own_images, own_drafter) = old.as_ref().map_or((None, None), |m| (m.images, m.drafter));
        let images = choice(mmproj.is_some(), own_images, c.defaults.images);
        let drafter = choice(draft.is_some(), own_drafter, c.defaults.drafter);
        let best_draft = old.as_ref().and_then(|m| m.best_draft.clone()).filter(|f| f.is_file());
        let entry = ModelEntry {
            name: name.clone(),
            path: path.clone(),
            mmproj: mmproj.or(found_proj),
            draft: draft.or_else(|| best_draft.clone()).or(found_draft),
            best_draft,
            repo: repo.or_else(|| old.as_ref().and_then(|m| m.repo.clone())),
            ctx: old.as_ref().and_then(|m| m.ctx),
            images,
            drafter,
            engine: old.as_ref().and_then(|m| m.engine),
            race: old.as_ref().and_then(|m| m.race.clone()),
            last_tps: old.as_ref().and_then(|m| m.last_tps),
            last_ram: old.as_ref().and_then(|m| m.last_ram),
            last_ram_beside: old.as_ref().and_then(|m| m.last_ram_beside),
            extra_args: old.map_or_default(|m| m.extra_args),
        };
        c.models.retain(|m| !m.name.eq_ignore_ascii_case(&name) && m.path != path);
        c.models.push(entry.clone());
        if c.default_model.is_none() {
            c.default_model = Some(name);
        }
        made = Some(entry);
    })?;
    made.context("the model was not saved")
}

/// Find a model by name (exact, then unique partial match) or by file path, as it is started.
pub fn resolve(cfg: &mut Config, query: Option<&str>) -> Result<ModelEntry> {
    let entry = find(cfg, query)?;
    Ok(as_set(cfg, &entry))
}

fn find(cfg: &mut Config, query: Option<&str>) -> Result<ModelEntry> {
    let list = || cfg.models.iter().map(|m| format!("  {}", m.name)).collect::<Vec<_>>().join("\n");
    let Some(q) = query else {
        if let Some(d) = &cfg.default_model
            && let Some(m) = cfg.models.iter().find(|m| &m.name == d)
        {
            return Ok(m.clone());
        }
        return match cfg.models.len() {
            0 => Err(anyhow!("no model yet: `ember add <file.gguf>` or `ember pull <repo>`")),
            1 => Ok(cfg.models[0].clone()),
            _ => Err(anyhow!("several models are registered, name one:\n{}", list())),
        };
    };
    if let Some(m) = cfg.models.iter().find(|m| m.name.eq_ignore_ascii_case(q)) {
        return Ok(m.clone());
    }
    let path = Path::new(q);
    if path.is_file() {
        let abs = std::path::absolute(path)?;
        if let Some(m) = cfg.models.iter().find(|m| m.path == abs) {
            return Ok(m.clone());
        }
        return add(cfg, path, None, None, None, None);
    }
    let ql = q.to_lowercase();
    let hits: Vec<_> = cfg.models.iter().filter(|m| m.name.to_lowercase().contains(&ql)).collect();
    match hits.len() {
        1 => Ok(hits[0].clone()),
        0 => Err(anyhow!("no model matches \"{q}\". Registered:\n{}", list())),
        _ => Err(anyhow!("\"{q}\" matches several models, be more specific:\n{}", list())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(names: &[(&str, u64)]) -> Vec<(String, u64)> {
        names.iter().map(|(n, s)| (n.to_string(), *s)).collect()
    }

    #[test]
    fn finds_projector_and_smallest_draft_for_the_test_model() {
        let files = f(&[
            ("Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf", 13_680_542_176),
            ("Muse-Glimmer-1.5-30B-Uncensored-IQ4_XS.gguf", 15_218_454_464),
            ("mmproj-Muse-Glimmer-1.5-30B-Uncensored-BF16.gguf", 3_852_786_720),
            ("mmproj-Muse-Glimmer-1.5-30B-Uncensored-F16.gguf", 3_849_174_048),
            ("dflash-Muse-Glimmer-1.5-30B-Q8_0.gguf", 2_959_526_912),
            ("dflash-Muse-Glimmer-1.5-30B-Q4_0.gguf", 1_573_620_736),
            ("README.md", 19_064),
        ]);
        let (p, d) = pick_companions("Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf", &files);
        assert_eq!(p.as_deref(), Some("mmproj-Muse-Glimmer-1.5-30B-Uncensored-F16.gguf"));
        assert_eq!(d.as_deref(), Some("dflash-Muse-Glimmer-1.5-30B-Q4_0.gguf"));
    }

    #[test]
    fn ignores_companions_of_other_models_in_a_shared_folder() {
        let files = f(&[
            ("Qwen4-35B-Q4_K_M.gguf", 1),
            ("mmproj-Gemma-5-12B-F16.gguf", 1),
            ("mmproj-Llava-Next-F16.gguf", 1),
            ("dflash-Gemma-5-12B-Q4_0.gguf", 1),
            ("dflash-Other-Q4_0.gguf", 1),
        ]);
        assert_eq!(pick_companions("Qwen4-35B-Q4_K_M.gguf", &files), (None, None));
        // `mtp-` would be cut in the middle of the è
        let accent = [("modèle-draft.gguf".to_string(), 1)];
        assert_eq!(pick_companions("modèle.gguf", &accent).1.as_deref(), Some("modèle-draft.gguf"));
        assert_eq!((base_name("MMPROJ-é.gguf"), base_name("draft-")), ("é.gguf", "draft-"));
        // a lone projector in the model's own folder is taken even when named differently
        let lone = f(&[("model-q4.gguf", 1), ("mmproj-model-f16.gguf", 1)]);
        assert_eq!(pick_companions("model-q4.gguf", &lone).0.as_deref(), Some("mmproj-model-f16.gguf"));
    }

    #[test]
    fn classifies_file_names() {
        assert_eq!(classify("mmproj-X-BF16.gguf"), Kind::Projector);
        assert_eq!(classify("dflash-X-Q4_0.gguf"), Kind::Draft);
        assert_eq!(classify("X-Uncensored-Q3_K_M.gguf"), Kind::Model);
        assert_eq!(classify("sub/mtp-X-Q8_0.gguf"), Kind::Draft);
        assert_eq!(classify("X-with-mtp-Q8_0.gguf"), Kind::Model, "the whole model, its head included");
    }

    #[test]
    fn a_model_in_parts_is_named_without_the_part() {
        let home = std::env::temp_dir().join(format!("ember-parts-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        paths::test_home::set(Some(home.clone()));
        let file = home.join("Qwen4-35B-A3B-AD-IQ3_S-00001-of-00002.gguf");
        std::fs::write(&file, gguf::tests::sample("qwen4exp", 4096)).unwrap();
        let added = add(&mut Config::default(), &file, None, None, None, None);
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
        assert_eq!(added.unwrap().name, "Qwen4-35B-A3B-AD-IQ3_S");
    }

    #[test]
    fn a_second_model_of_the_same_name_gets_a_name_of_its_own() {
        let first = std::env::current_exe().unwrap();
        let known = [ModelEntry { name: "Qwen".into(), path: first.clone(), ..ModelEntry::default() }];
        assert_eq!(free_name("qwen", Path::new("/other/qwen.gguf"), &known), "qwen-2");
        assert_eq!(free_name("Qwen", &first, &known), "Qwen", "the same file again");
        let moved = [ModelEntry { name: "Qwen".into(), path: "/gone/Qwen.gguf".into(), ..ModelEntry::default() }];
        assert_eq!(free_name("Qwen", Path::new("/new/Qwen.gguf"), &moved), "Qwen", "its file was moved");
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
}
