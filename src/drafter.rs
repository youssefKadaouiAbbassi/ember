//! Finds the drafter that suits a model on this GPU: the ones Hugging Face has for it are tried
//! beside the one in use, and the best one stays. No model and no drafter is named here.

use crate::events::{Cancel, Event, Step};
use crate::hf::{self, RepoFile};
use crate::models::{self, Kind};
use crate::paths::{Config, ModelEntry};
use crate::server::{self, Experts, Settings, Spec, Vision};
use crate::tune::{NEAR, RunResult, Runner};
use crate::{download, engine, gguf, gpu, http, run};
use anyhow::{Result, bail};
use std::path::PathBuf;

/// The architectures of the drafters the engine runs, and the words their repositories go by.
const ARCHITECTURES: [&str; 2] = ["dflash", "eagle3"];
const WORDS: [&str; 3] = ["dflash", "dspark", "eagle3"];
/// How many are downloaded and measured.
const TRIED: usize = 3;
/// A drafter that is about as fast must save this much GPU memory to replace the one in use.
const WORTH_MIB: u64 = 100;

/// A drafter on Hugging Face.
#[derive(Debug)]
struct Candidate {
    repo: String,
    file: RepoFile,
}

impl Candidate {
    fn path(&self) -> PathBuf {
        hf::dest_of(&self.file, &hf::folder_of(&self.repo))
    }
}

/// The file to try from one repository. A drafter guesses better the larger it is, but it has to stay
/// small beside its model: the largest up to a tenth of it, else the smallest up to a quarter.
fn choose_file(files: &[RepoFile], model_bytes: u64) -> Option<&RepoFile> {
    let drafters = || files.iter().filter(|f| models::classify(&f.path) == Kind::Draft);
    drafters()
        .filter(|f| f.size <= model_bytes / 10)
        .max_by_key(|f| f.size)
        .or_else(|| drafters().filter(|f| f.size <= model_bytes / 4).min_by_key(|f| f.size))
}

/// The run to keep: among those about as fast as the fastest, the one that takes the least of the
/// card. The first is what is in use now, and stays unless another is clearly better.
fn best(runs: &[RunResult], avail_mib: Option<u64>) -> usize {
    let good = |r: &RunResult| r.usable() && r.full_gpu() != Some(false) && r.fits(avail_mib);
    let fastest = runs.iter().filter(|r| good(r)).map(|r| r.gen_tps).fold(0.0, f64::max);
    let near = |r: &RunResult| good(r) && r.gen_tps >= fastest * NEAR;
    let mib = |i: usize| runs[i].own_vram_mib.unwrap_or(0);
    let Some(winner) = (0..runs.len()).filter(|&i| near(&runs[i])).min_by_key(|&i| mib(i)) else { return 0 };
    let same = near(&runs[0]) && mib(winner) + WORTH_MIB > mib(0);
    if same { 0 } else { winner }
}

/// What the model and its bases are called, up to their size.
fn names(model: &ModelEntry, meta: &gguf::Meta) -> Vec<String> {
    let base = meta.str("general.base_model.0.repo_url").and_then(|url| hf::parse_link(url).ok()).map(|l| l.repo);
    if let Some(repo) = model.repo.clone().or(base) {
        return hf::lineage(&repo);
    }
    // a file from the disk: the page of the most downloaded model of that name tells its base
    let name = hf::family_name(&model.name).to_string();
    let page = hf::search(&name, false, hf::Sort::Downloads, 1).ok().and_then(|hits| hits.into_iter().next());
    let mut names = page.map_or_default(|hit| hf::lineage(&hit.id));
    if !names.contains(&name) {
        names.insert(0, name);
    }
    names
}

/// Is this drafter for one of the models called `names`? None: its page does not say.
fn made_for(bases: &[String], names: &[String]) -> Option<bool> {
    // "LLaMA3.1-8B" and "Llama-3.1-8B" are one model
    let plain = |name: &str| name.to_lowercase().replace(['-', '_', ' '], "");
    let ours: Vec<String> = names.iter().map(|n| plain(n)).collect();
    (!bases.is_empty()).then(|| bases.iter().any(|b| ours.contains(&plain(hf::family_name(b)))))
}

/// The drafters worth trying: those made for this model, from the most downloaded repositories.
fn look(model: &ModelEntry, meta: &gguf::Meta, cancel: &Cancel) -> Result<Vec<Candidate>> {
    let names = names(model, meta);
    if cancel.is_cancelled() {
        bail!("the search was cancelled");
    }
    let queries: Vec<String> = names.iter().flat_map(|name| WORDS.map(|word| format!("{name} {word}"))).collect();
    let mut repos: Vec<hf::Found> = Vec::new();
    for found in http::at_once(&queries, |query| hf::of_architecture(query, &ARCHITECTURES))?.into_iter().flatten() {
        if !repos.iter().any(|r| r.repo == found.repo) {
            repos.push(found);
        }
    }
    repos.retain(|r| made_for(&r.bases, &names) != Some(false));
    repos.sort_by_key(|r| std::cmp::Reverse((made_for(&r.bases, &names), r.downloads)));
    let size = hf::size_of(&model.path);
    let in_use = model.draft.as_ref().and_then(|f| std::fs::metadata(f).ok()).map(|m| m.len());
    let mut out: Vec<Candidate> = Vec::new();
    // a repository that cannot be read is one drafter less, not the end of the search
    let open = |found: &hf::Found| -> Result<Option<Candidate>> {
        let Ok(files) = hf::files(&found.repo) else { return Ok(None) };
        let file = choose_file(&files, size).filter(|file| in_use != Some(file.size)).filter(|file| {
            hf::header(&found.repo, file).is_ok_and(|h| h.width().is_some() && h.width() == meta.width())
        });
        Ok(file.map(|file| Candidate { repo: found.repo.clone(), file: file.clone() }))
    };
    for some in repos.chunks(TRIED) {
        if out.len() >= TRIED || cancel.is_cancelled() {
            break;
        }
        for candidate in http::at_once(some, open)?.into_iter().flatten() {
            if !out.iter().any(|c| c.file.size == candidate.file.size) {
                out.push(candidate);
            }
        }
    }
    out.truncate(TRIED);
    Ok(out)
}

/// Downloads the candidates and returns those that arrived.
fn fetch(found: Vec<Candidate>, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Vec<Candidate>> {
    let total: u64 = found.iter().map(|c| c.file.size).sum();
    let mut before = 0;
    let mut here = Vec::new();
    for c in found {
        on(Event::File(c.path().file_name().unwrap_or_default().to_string_lossy().into_owned()));
        let got = hf::fetch(&c.repo, &c.file, &hf::folder_of(&c.repo), cancel, &|done, _| {
            on(Event::Progress { done: before + done, total });
        });
        before += c.file.size;
        match got {
            Ok(_) => here.push(c),
            Err(e) if cancel.is_cancelled() => return Err(e),
            // the others can still be measured
            Err(_) => {}
        }
    }
    if here.is_empty() {
        bail!("The drafters could not be downloaded. Check the internet connection and the free disk space.");
    }
    Ok(here)
}

fn speed_and_memory(new: &RunResult, old: &RunResult) -> String {
    let memory = match (new.own_vram_mib, old.own_vram_mib.filter(|_| old.usable())) {
        (Some(new), Some(old)) if new + WORTH_MIB <= old => {
            format!(", with {} GB less GPU memory", http::gb(old - new))
        }
        (Some(new), Some(old)) if old + WORTH_MIB <= new => {
            format!(", with {} GB more GPU memory", http::gb(new - old))
        }
        _ => String::new(),
    };
    let before = if old.usable() { format!(" instead of {:.0}", old.gen_tps) } else { String::new() };
    format!("{:.0} tok/s{before}{memory}", new.gen_tps)
}

/// Looks for drafters, measures them beside the one in use and keeps the best. Everything else it
/// downloaded is deleted again, also when it is cancelled. Returns what came of it, in words.
pub fn find(model: Option<&str>, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<String> {
    let mut cfg = Config::load()?;
    if let Some(st) = server::running() {
        bail!("{} is running; stop it first (measuring needs the GPU to itself)", st.model);
    }
    let _turn = run::turn_at_the_card(cancel)?;
    let model = models::resolve(&mut cfg, model)?;
    let meta = gguf::read(&model.path)?;
    on(Event::Step(Step::FindingDrafters));
    let found = look(&model, &meta, cancel)?;
    if found.is_empty() {
        return Ok("Hugging Face has no other drafter that fits this model.".into());
    }
    let downloads: Vec<PathBuf> = found.iter().flat_map(|c| [download::part_of(&c.path()), c.path()]).collect();
    let done = measure(&mut cfg, &model, &meta, found, cancel, on);
    // the one that was kept is in use now, so it stays
    models::delete_unused(downloads.iter().chain(&model.draft), &Config::load()?.models)?;
    done
}

fn measure(
    cfg: &mut Config,
    model: &ModelEntry,
    meta: &gguf::Meta,
    found: Vec<Candidate>,
    cancel: &Cancel,
    on: &dyn Fn(Event),
) -> Result<String> {
    let (_, eng) = engine::active(cfg, cancel, on)?;
    let caps = engine::caps(&eng)?;
    run::need_port(cfg.port)?;
    on(Event::Step(Step::FetchingDrafters));
    let found = fetch(found, cancel, on)?;

    let ctx = u32::try_from(meta.ctx_train().unwrap_or(u64::MAX)).unwrap_or(u32::MAX).min(cfg.min_ctx);
    let card = gpu::query(cfg.gpu_index);
    let room = card.as_ref().map(|g| hf::Room::now(g, cfg));
    let avail = room.as_ref().map(hf::Room::avail);
    let experts = Experts::pick(&caps, meta, hf::in_memory(&model.path), room.as_ref());
    let drafters: Vec<Option<PathBuf>> =
        std::iter::once(model.draft.clone()).chain(found.iter().map(|c| Some(c.path()))).collect();
    let mut runs = Vec::new();
    for (i, drafter) in drafters.iter().enumerate() {
        on(Event::Step(Step::TestingDrafter { at: i + 1, of: drafters.len() }));
        // without a drafter of its own file it runs on the one inside it, when there is one
        let built_in = model.drafter == Some(true) && meta.has_drafter() && caps.has("draft-mtp");
        let spec = match drafter {
            Some(_) => Spec::Draft,
            None if built_in => Spec::BuiltIn,
            None => Spec::None,
        };
        let with = ModelEntry { draft: drafter.clone(), ..model.clone() };
        let runner = Runner {
            server: &eng.server,
            caps: &caps,
            model: &with,
            port: cfg.port,
            safety_mib: hf::Room::margin_on(room.as_ref(), cfg),
            gpu_index: cfg.gpu_index,
            experts,
            cancel,
            short: true,
        };
        runs.push(runner.run(&Settings { ctx, kv: "f16".into(), spec, vision: Vision::Off }));
        if cancel.is_cancelled() {
            bail!("measuring was cancelled");
        }
    }

    if runs.iter().all(|r| !r.usable())
        && let Some(why) = &runs[0].error
    {
        bail!("nothing could be measured: {why}");
    }
    let Some(winner) = best(&runs, avail).checked_sub(1) else {
        let tried = if found.len() == 1 { "1 drafter".into() } else { format!("{} drafters", found.len()) };
        let end = if model.draft.is_some() { "The one you have is the best." } else { "None is worth it on this GPU." };
        return Ok(format!("Tried {tried}. {end}"));
    };
    let kept = &found[winner];
    Config::update(|c| {
        if let Some(m) = c.models.iter_mut().find(|m| m.path == model.path) {
            (m.draft, m.best_draft) = (Some(kept.path()), Some(kept.path()));
            // it was looked for to be used
            m.drafter = models::switched_on(m.drafter, c.defaults.drafter);
        }
    })?;
    let size = http::human_size(kept.file.size);
    Ok(format!("Found a better drafter ({size}): {}.", speed_and_memory(&runs[winner + 1], &runs[0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, mib: u64) -> RepoFile {
        RepoFile { path: path.into(), size: mib << 20, sha256: None }
    }

    #[test]
    fn takes_the_largest_file_that_stays_small_beside_its_model() {
        let model = 11_944 << 20;
        let sizes = [("x-DFlash2-309.gguf", 321), ("x-DFlash2-794.gguf", 806), ("x-DFlash2-BF16.gguf", 3681)];
        let files: Vec<RepoFile> = sizes.iter().map(|(n, s)| file(n, *s)).collect();
        assert_eq!(choose_file(&files, model).unwrap().path, "x-DFlash2-794.gguf");
        // nothing under a tenth: the smallest, unless even that is too much
        let large = [file("x-dflash-Q4.gguf", 1500), file("x-dflash-Q8.gguf", 2900)];
        assert_eq!(choose_file(&large, model).unwrap().path, "x-dflash-Q4.gguf");
        assert!(choose_file(&large[1..], 4000 << 20).is_none());
        assert!(choose_file(&[file("x-Q2_K.gguf", 100)], model).is_none(), "a model, not a drafter");
    }

    #[test]
    fn a_drafter_for_another_model_of_the_same_size_is_left_out() {
        let ours = ["Qwen3-8B".to_string()];
        let page = |base: &str| made_for(&[base.to_string()], &ours);
        assert_eq!(page("Qwen/Qwen3-8B"), Some(true));
        assert_eq!(page("z-lab/Qwen3-8B-DFlash"), Some(true), "made from another drafter");
        assert_eq!(page("deepseek-ai/DeepSeek-R1-0528-Qwen3-8B"), Some(false));
        assert_eq!(made_for(&[], &ours), None);
        let llama = ["Llama-3.1-8B".to_string()];
        assert_eq!(made_for(&["z-lab/LLaMA3.1-8B-Instruct-DFlash-UltraChat".into()], &llama), Some(true));
    }

    fn ran(spec: Spec, tps: f64, mib: u64) -> RunResult {
        RunResult {
            settings: Settings { ctx: 16384, kv: "f16".into(), spec, vision: Vision::Off },
            ok: true,
            error: None,
            gen_tps: tps,
            prompt_tps: 0.0,
            own_vram_mib: Some(mib),
            shared_mib: None,
            spilled: false,
            offload: Some((53, 53)),
            load_secs: 1.0,
        }
    }

    #[test]
    fn keeps_the_fastest_and_among_equals_the_smallest() {
        let now = ran(Spec::Draft, 42.0, 14_181);
        let with = |new: RunResult| best(&[now.clone(), new], Some(15_000));
        assert_eq!(with(ran(Spec::Draft, 47.0, 13_490)), 1, "faster and smaller");
        assert_eq!(with(ran(Spec::Draft, 41.0, 13_490)), 1, "as fast and smaller");
        assert_eq!(with(ran(Spec::Draft, 60.0, 14_900)), 1, "much faster, and it still fits");
        assert_eq!(with(ran(Spec::Draft, 44.0, 14_150)), 0, "no real difference");
        assert_eq!(with(ran(Spec::Draft, 33.0, 13_000)), 0, "smaller but slower");
        assert_eq!(with(ran(Spec::Draft, 60.0, 15_100)), 0, "does not fit");
        assert_eq!(with(RunResult { ok: false, ..ran(Spec::Draft, 60.0, 13_000) }), 0, "it crashed");
        assert_eq!(with(RunResult { offload: Some((40, 53)), ..ran(Spec::Draft, 60.0, 13_000) }), 0);
    }

    #[test]
    fn a_drafter_must_be_worth_its_memory_to_a_model_without_one() {
        let alone = ran(Spec::None, 21.0, 11_974);
        assert_eq!(best(&[alone.clone(), ran(Spec::Draft, 22.0, 12_900)], None), 0);
        assert_eq!(best(&[alone, ran(Spec::Draft, 46.0, 12_900)], None), 1);
        // the one in use does not even load: any that works is better
        let broken = RunResult { ok: false, ..ran(Spec::Draft, 0.0, 0) };
        assert_eq!(best(&[broken, ran(Spec::Draft, 46.0, 12_900)], None), 1);
    }

    #[test]
    fn says_what_changed() {
        let (old, new) = (ran(Spec::Draft, 42.0, 14_181), ran(Spec::Draft, 47.0, 13_490));
        assert_eq!(speed_and_memory(&new, &old), "47 tok/s instead of 42, with 0.7 GB less GPU memory");
        assert_eq!(speed_and_memory(&old, &new), "42 tok/s instead of 47, with 0.7 GB more GPU memory");
        let broken = RunResult { ok: false, ..old };
        assert_eq!(speed_and_memory(&new, &broken), "47 tok/s");
    }
}
