//! Measure-and-keep: run the model under different settings on this GPU, record speed, memory
//! and stability for each, and pick the fastest one that is safe.

use crate::engine::Caps;
use crate::events::Cancel;
use crate::fit;
use crate::memory;
use crate::paths::{self, Config, EngineEntry, ModelEntry};
use crate::server::{self, Experts, Settings, Spec, Vision};
use crate::{gguf, gpu, hf};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RunResult {
    pub settings: Settings,
    pub ok: bool,
    pub error: Option<String>,
    /// Generated tokens per second.
    pub gen_tps: f64,
    /// Prompt tokens read per second.
    pub prompt_tps: f64,
    /// GPU memory the model itself took (MiB), other apps excluded.
    pub own_vram_mib: Option<u64>,
    /// System RAM used as overflow GPU memory (Windows only).
    pub shared_mib: Option<u64>,
    /// The card ran out and Windows moved part of the model to system RAM.
    pub spilled: bool,
    /// Layers on the GPU / all layers, when the engine reports it.
    pub offload: Option<(u32, u32)>,
    pub load_secs: f64,
}

impl RunResult {
    pub fn usable(&self) -> bool {
        self.ok && !self.spilled
    }
    /// True when the memory this run took leaves the safety margin free (or cannot be told).
    pub fn fits(&self, avail_mib: Option<u64>) -> bool {
        match (avail_mib, self.own_vram_mib) {
            (Some(avail), Some(own)) => own <= avail,
            _ => true,
        }
    }
    pub fn full_gpu(&self) -> Option<bool> {
        self.offload.map(|(a, b)| a >= b)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TuneFile {
    pub model_path: PathBuf,
    pub model_size: u64,
    /// The drafter the model had then.
    #[serde(default)]
    pub draft: Option<PathBuf>,
    pub engine: String,
    pub gpu: String,
    pub total_mib: Option<u64>,
    pub base_used_mib: Option<u64>,
    pub tuned_unix: u64,
    pub results: Vec<RunResult>,
}

impl TuneFile {
    pub fn load(model: &ModelEntry) -> Option<TuneFile> {
        let t: TuneFile = paths::load_json(&paths::tune_file(&model.name)).ok()??;
        let size = std::fs::metadata(&model.path).map_or(0, |m| m.len());
        // results for another file under the same name, or with another drafter, are worthless
        let same_drafter = model.draft.is_none() || t.draft == model.draft;
        (t.model_path == model.path && t.model_size == size && same_drafter).then_some(t)
    }
}

/// Speeds within this share of the fastest count as equally fast; context then decides.
pub const NEAR: f64 = 0.90;
/// Speculative decoding must be this much faster than plain decoding to be worth its risk.
const SPEC_EDGE: f64 = 1.05;

/// Pick the result to run with. `avail_mib` is the GPU memory free for the model right now
/// (None when unknown). Among usable results that fit and reach `min_ctx`, the fastest wins;
/// results within 10% of it compete on context size.
pub fn choose(results: &[RunResult], avail_mib: Option<u64>, min_ctx: u32) -> Option<usize> {
    let fits = |r: &RunResult| r.fits(avail_mib);
    let mut pool: Vec<usize> = (0..results.len()).filter(|&i| results[i].usable() && fits(&results[i])).collect();
    if pool.iter().any(|&i| results[i].settings.ctx >= min_ctx) {
        pool.retain(|&i| results[i].settings.ctx >= min_ctx);
    }
    let best = pool.iter().map(|&i| results[i].gen_tps).fold(0.0, f64::max);
    let score = |i: usize| {
        let r = &results[i];
        if r.settings.spec == Spec::None { r.gen_tps * SPEC_EDGE } else { r.gen_tps }
    };
    pool.into_iter().filter(|&i| results[i].gen_tps >= best * NEAR).max_by(|&a, &b| {
        (results[a].settings.ctx, score(a))
            .partial_cmp(&(results[b].settings.ctx, score(b)))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

pub struct Plan {
    pub min_ctx: u32,
    pub max_ctx: u32,
    /// KV cache types to try, in order (first is the reference).
    pub kvs: Vec<String>,
    pub vision: Vision,
    /// Speculative decoding variants to try on top of the best plain result.
    pub specs: Vec<Spec>,
    /// Fewer runs: no half-steps and no CPU draft.
    pub quick: bool,
    /// GPU memory the model may take: card size minus other programs minus the safety margin.
    pub avail_mib: Option<u64>,
}

/// The search itself, independent of how a run is executed. Context doubles from `min_ctx`
/// while speed holds; the next KV type continues where the previous one stopped.
pub fn search(plan: &Plan, mut run: impl FnMut(&Settings) -> RunResult) -> Vec<RunResult> {
    let mut results: Vec<RunResult> = Vec::new();
    let mut best = 0.0f64;
    let mut resume_at = Some(plan.min_ctx);

    for kv in &plan.kvs {
        let Some(mut ctx) = resume_at else { break };
        let (mut last_pass, mut fail) = (None, None);
        loop {
            let s = Settings { ctx, kv: kv.clone(), spec: Spec::None, vision: plan.vision };
            let r = run(&s);
            if r.usable() {
                best = best.max(r.gen_tps);
            }
            let pass = r.usable() && r.gen_tps >= best * NEAR && r.fits(plan.avail_mib);
            let partial = r.usable() && r.full_gpu() == Some(false);
            results.push(r);
            // a model that already needs the CPU at the smallest context gains nothing from more
            if !pass || (partial && ctx == plan.min_ctx) {
                fail = Some(ctx);
                break;
            }
            last_pass = Some(ctx);
            if ctx >= plan.max_ctx {
                break;
            }
            ctx = ctx.saturating_mul(2).min(plan.max_ctx);
        }
        if let (Some(lo), Some(hi), false) = (last_pass, fail, plan.quick) {
            let mid = (lo / 2 + hi / 2) / 1024 * 1024;
            if mid > lo && mid < hi {
                let r = run(&Settings { ctx: mid, kv: kv.clone(), spec: Spec::None, vision: plan.vision });
                if r.usable() {
                    best = best.max(r.gen_tps);
                }
                results.push(r);
            }
        }
        // the next (smaller) KV type starts at the context this one could not hold
        resume_at = fail;
    }

    let pick = choose(&results, plan.avail_mib, plan.min_ctx).or_else(|| choose(&results, None, plan.min_ctx));
    let Some(base) = pick.map(|i| results[i].clone()) else {
        return results;
    };
    for &spec in &plan.specs {
        if plan.quick && spec == Spec::DraftCpu {
            continue;
        }
        let at = |ctx| Settings { ctx, kv: base.settings.kv.clone(), spec, vision: plan.vision };
        if spec != Spec::Draft || base.settings.ctx == plan.min_ctx {
            results.push(run(&at(base.settings.ctx)));
            continue;
        }
        // A GPU draft needs memory of its own. Measure it at the smallest context, then try the
        // largest context where the model and the draft still fit together.
        let small = run(&at(plan.min_ctx));
        let unaided = |r: &&RunResult| r.settings.spec == Spec::None && r.settings.kv == base.settings.kv && r.usable();
        let alone =
            results.iter().filter(unaided).find(|r| r.settings.ctx == plan.min_ctx).and_then(|r| r.own_vram_mib);
        let extra = small.own_vram_mib.zip(alone).map(|(with, without)| with.saturating_sub(without));
        let beside = |r: &&RunResult| match (plan.avail_mib, r.own_vram_mib, extra) {
            (Some(avail), Some(own), Some(extra)) => own + extra <= avail,
            // memory cannot be read: the only other context worth a try is the best plain one
            _ => r.settings.ctx == base.settings.ctx,
        };
        let paid_off = small.usable() && small.full_gpu() != Some(false) && small.gen_tps > base.gen_tps;
        let larger = results
            .iter()
            .filter(unaided)
            .filter(|r| r.settings.ctx > plan.min_ctx && r.settings.ctx <= base.settings.ctx)
            .filter(beside)
            .map(|r| r.settings.ctx)
            .max();
        results.push(small);
        if let (true, Some(ctx)) = (paid_off, larger) {
            results.push(run(&at(ctx)));
        }
    }
    results
}

pub fn long_prompt() -> String {
    let mut s =
        String::from("Here is a Python module. Explain in detail what it does and suggest three improvements.\n\n");
    for i in 0..60 {
        let _ = write!(
            s,
            "def handler_{i}(request, retries={}):\n    \"\"\"Process batch {i} of the ingest queue.\"\"\"\n    return dispatch(request, shard={}, timeout={})\n\n",
            i % 7,
            i * 37 % 101,
            i % 13 + 1
        );
    }
    s
}

#[derive(Default, Clone, Copy)]
pub struct Speed {
    pub gen_tokens: f64,
    pub gen_ms: f64,
    pub prompt_tokens: f64,
    pub prompt_ms: f64,
}

impl Speed {
    pub fn gen_tps(&self) -> f64 {
        if self.gen_ms > 0.0 { self.gen_tokens * 1000.0 / self.gen_ms } else { 0.0 }
    }
    pub fn prompt_tps(&self) -> f64 {
        if self.prompt_ms > 0.0 { self.prompt_tokens * 1000.0 / self.prompt_ms } else { 0.0 }
    }
    fn add(&mut self, o: Speed) {
        self.gen_tokens += o.gen_tokens;
        self.gen_ms += o.gen_ms;
        self.prompt_tokens += o.prompt_tokens;
        self.prompt_ms += o.prompt_ms;
    }
}

/// Timings of one answer: the engine's own numbers when present, the wall clock otherwise.
pub fn speed_of(resp: &Value, wall: Duration) -> Speed {
    let t = &resp["timings"];
    match (t["predicted_n"].as_f64(), t["predicted_ms"].as_f64()) {
        (Some(n), Some(ms)) if ms > 0.0 => Speed {
            gen_tokens: n,
            gen_ms: ms,
            prompt_tokens: t["prompt_n"].as_f64().unwrap_or(0.0),
            prompt_ms: t["prompt_ms"].as_f64().unwrap_or(0.0),
        },
        _ => Speed {
            gen_tokens: resp["usage"]["completion_tokens"].as_f64().unwrap_or(0.0),
            gen_ms: wall.as_secs_f64() * 1000.0,
            prompt_tokens: resp["usage"]["prompt_tokens"].as_f64().unwrap_or(0.0),
            prompt_ms: 0.0,
        },
    }
}

/// `greedy`: the likeliest word every time, so that two runs write the same text.
fn one_chat(port: u16, alias: &str, prompt: &str, max_tokens: u32, seed: u32, greedy: bool) -> Result<Speed> {
    let mut body = json!({
        "model": alias,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tokens,
        "seed": seed,
        "stream": false,
        "cache_prompt": false,
    });
    if greedy {
        body["temperature"] = json!(0);
    }
    let start = Instant::now();
    let resp = server::chat(port, &body, 900)?;
    let measured = speed_of(&resp, start.elapsed());
    if measured.gen_tokens < 1.0 {
        return Err(anyhow!("the model returned no tokens"));
    }
    Ok(measured)
}

/// One request that offers a tool. It must come back without an error, and a tool call in it
/// must carry arguments that are valid JSON.
fn tool_chat(port: u16, alias: &str, seed: u32) -> Result<()> {
    check_tool_calls(&ask_for_a_tool(port, alias, seed)?)
}

/// Whether the model uses a tool for a question that needs it, and calls it correctly.
pub fn uses_a_tool(port: u16, alias: &str) -> bool {
    ask_for_a_tool(port, alias, 7).is_ok_and(|resp| {
        let called = resp["choices"][0]["message"]["tool_calls"].as_array().is_some_and(|calls| !calls.is_empty());
        called && check_tool_calls(&resp).is_ok()
    })
}

fn ask_for_a_tool(port: u16, alias: &str, seed: u32) -> Result<Value> {
    let body = json!({
        "model": alias,
        "messages": [{"role": "user", "content": "What is the weather in Paris right now? Use the tool."}],
        "tools": [{"type": "function", "function": {
            "name": "get_weather",
            "description": "Current weather for a city",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
        }}],
        "max_tokens": 600,
        "seed": seed,
        "stream": false,
        "cache_prompt": false,
    });
    server::chat(port, &body, 900).context("a request with a tool failed")
}

fn check_tool_calls(resp: &Value) -> Result<()> {
    for call in resp["choices"][0]["message"]["tool_calls"].as_array().into_iter().flatten() {
        let args = &call["function"]["arguments"];
        let valid = match args.as_str() {
            Some(text) => serde_json::from_str::<Value>(text).is_ok_and(|v| v.is_object()),
            None => args.is_object(),
        };
        if !valid {
            return Err(anyhow!("the model produced a broken tool call"));
        }
    }
    Ok(())
}

const CODE_PROMPT: &str = "Write a complete Python module that implements an LRU cache with per-entry TTL, with type hints, docstrings and unit tests. Output the code only.";

/// The standard measurement: a code-writing answer and a long prompt. `soak` adds longer
/// generations, which is where an unstable draft model crashes.
pub fn bench(port: u16, alias: &str, soak: bool) -> Result<Speed> {
    one_chat(port, alias, "Say hello.", 8, 1, false)?;
    let mut total = Speed::default();
    total.add(one_chat(port, alias, CODE_PROMPT, 400, 42, false)?);
    total.add(one_chat(port, alias, &long_prompt(), 256, 42, false)?);
    if soak {
        for seed in [7, 8, 9] {
            total.add(one_chat(port, alias, CODE_PROMPT, 700, seed, false)?);
        }
        // coding tools talk to the model through tool calls, and a draft can break those
        for seed in [7, 8] {
            tool_chat(port, alias, seed)?;
        }
    }
    Ok(total)
}

/// A short measurement that is the same work for every drafter of a model, a tool call included.
pub fn compare(port: u16, alias: &str) -> Result<Speed> {
    one_chat(port, alias, "Say hello.", 8, 1, true)?;
    let mut total = Speed::default();
    total.add(one_chat(port, alias, CODE_PROMPT, 500, 42, true)?);
    total.add(one_chat(port, alias, &long_prompt(), 300, 42, true)?);
    tool_chat(port, alias, 7)?;
    Ok(total)
}

pub struct Runner<'a> {
    server: &'a Path,
    caps: &'a Caps,
    model: &'a ModelEntry,
    port: u16,
    safety_mib: u64,
    gpu_index: u32,
    experts: Experts,
    cancel: &'a Cancel,
    /// Only the short measurement, to hold drafters against each other.
    pub short: bool,
}

impl<'a> Runner<'a> {
    pub fn new(
        cfg: &Config,
        engine: &'a EngineEntry,
        caps: &'a Caps,
        model: &'a ModelEntry,
        room: Option<&fit::Room>,
        cancel: &'a Cancel,
    ) -> Result<Runner<'a>> {
        let meta = gguf::read(&model.path)?;
        let experts = Experts::pick(caps, &meta, hf::in_memory(&model.path), room);
        Ok(Runner {
            server: &engine.server,
            caps,
            model,
            port: cfg.port,
            safety_mib: fit::Room::margin_on(room, cfg),
            gpu_index: cfg.gpu_index,
            experts,
            cancel,
            short: false,
        })
    }

    /// Start the model with `s`, measure it, and shut it down again.
    pub fn run(&self, s: &Settings) -> RunResult {
        let mut r = RunResult {
            settings: s.clone(),
            ok: false,
            error: None,
            gen_tps: 0.0,
            prompt_tps: 0.0,
            own_vram_mib: None,
            shared_mib: None,
            spilled: false,
            offload: None,
            load_secs: 0.0,
        };
        if self.cancel.is_cancelled() {
            r.error = Some("stopped".into());
            return r;
        }
        note_part!("  {:<34}", s.label());
        let alias = paths::slug(&self.model.name);
        let args = match server::build_args(self.caps, self.model, s, self.port, &alias, self.safety_mib, self.experts)
        {
            Ok(a) => a,
            Err(e) => {
                note!("skipped: {e}");
                r.error = Some(e.to_string());
                return r;
            }
        };
        let log = paths::logs_dir().join(format!("tune-{}.log", paths::slug(&s.label())));
        let before = gpu::query(self.gpu_index);
        let start = Instant::now();
        let outcome = (|| -> Result<(Speed, gpu::Peaks)> {
            let mut child = server::spawn(self.server, &args, &[], &log, self.gpu_index, false)?;
            let sampler = gpu::Sampler::start(self.gpu_index, child.id());
            let measured = server::wait_ready(&mut child, self.port, &log, Duration::from_mins(15), self.cancel)
                .and_then(|()| {
                    r.load_secs = start.elapsed().as_secs_f64();
                    let speed = if self.short {
                        compare(self.port, &alias)
                    } else {
                        bench(self.port, &alias, matches!(s.spec, Spec::Draft | Spec::DraftCpu))
                    };
                    match child.try_wait() {
                        Ok(Some(status)) => Err(anyhow!("the engine crashed ({status})")),
                        _ => speed,
                    }
                });
            let peaks = sampler.finish();
            if measured.is_err() {
                server::heed_a_stop(child.id(), self.cancel);
            }
            child.kill().ok();
            child.wait().ok();
            Ok((measured?, peaks))
        })();
        let log_text = server::log_text(&log);
        r.offload = server::parse_offload(&log_text);
        self.wait_for_release(before.as_ref());

        match outcome {
            Ok((speed, peaks)) => {
                r.ok = true;
                r.gen_tps = speed.gen_tps();
                r.prompt_tps = speed.prompt_tps();
                r.shared_mib = peaks.shared_mib;
                if let (Some(b), Some(peak)) = (&before, peaks.used_mib) {
                    r.own_vram_mib = Some(peak.saturating_sub(b.used_mib));
                    // without the Windows counter, a card filled to the brim is the only sign
                    let brim = cfg!(windows) && peaks.shared_mib.is_none() && b.total_mib.saturating_sub(peak) < 150;
                    r.spilled = memory::overflow(peaks.shared_mib, memory::parse_host(&log_text)) > 0 || brim;
                }
                let vram = r.own_vram_mib.map_or("? MiB".into(), |m| format!("{m} MiB"));
                let layers = r.offload.map_or(String::new(), |(a, b)| format!("  {a}/{b} layers on GPU"));
                let spill = if r.spilled { "  SPILLED into system RAM" } else { "" };
                note!("{:>6.1} tok/s  prompt {:>5.0} tok/s  {vram}{layers}{spill}", r.gen_tps, r.prompt_tps);
            }
            Err(e) => {
                let msg = e.to_string();
                note!("failed: {}", msg.lines().next().unwrap_or(""));
                r.error = Some(msg);
            }
        }
        r
    }

    /// Give the driver a moment to hand the memory back before the next run measures its baseline.
    fn wait_for_release(&self, before: Option<&gpu::Gpu>) {
        let Some(before) = before else { return };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            match gpu::query(self.gpu_index) {
                Some(now) if now.used_mib > before.used_mib + 200 => std::thread::sleep(Duration::from_millis(300)),
                _ => return,
            }
        }
    }
}

pub fn print_table(results: &[RunResult], chosen: Option<usize>, avail_mib: Option<u64>) {
    note!("\n  {:<34}{:>10}{:>12}{:>12}  note", "settings", "tok/s", "prompt t/s", "GPU MiB");
    for (i, r) in results.iter().enumerate() {
        let note = if Some(i) == chosen {
            "<- kept"
        } else if !r.ok {
            "failed"
        } else if r.spilled {
            "spilled"
        } else if r.full_gpu() == Some(false) {
            "partly on CPU"
        } else if !r.fits(avail_mib) {
            "leaves too little GPU memory free"
        } else {
            ""
        };
        let vram = r.own_vram_mib.map_or("?".into(), |m| m.to_string());
        note!("  {:<34}{:>10.1}{:>12.0}{:>12}  {note}", r.settings.label(), r.gen_tps, r.prompt_tps, vram);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(ctx: u32, kv: &str, spec: Spec, tps: f64, vram: u64) -> RunResult {
        RunResult {
            settings: Settings { ctx, kv: kv.into(), spec, vision: Vision::Off },
            ok: true,
            error: None,
            gen_tps: tps,
            prompt_tps: 1000.0,
            own_vram_mib: Some(vram),
            shared_mib: None,
            spilled: false,
            offload: Some((53, 53)),
            load_secs: 1.0,
        }
    }

    #[test]
    fn prefers_larger_context_among_equally_fast_results() {
        let r = vec![
            res(16384, "f16", Spec::None, 52.0, 13500),
            res(32768, "f16", Spec::None, 51.0, 13900),
            res(65536, "f16", Spec::None, 30.0, 14400),
        ];
        assert_eq!(choose(&r, None, 16384), Some(1));
    }

    #[test]
    fn only_picks_what_fits_right_now_and_never_a_spilled_or_failed_run() {
        let mut r = vec![
            res(16384, "f16", Spec::None, 50.0, 13500),
            res(32768, "f16", Spec::None, 50.0, 13900),
            res(65536, "q8_0", Spec::None, 49.0, 14300),
        ];
        assert_eq!(choose(&r, Some(14000), 16384), Some(1));
        assert_eq!(choose(&r, Some(13000), 16384), None);
        r[2].spilled = true;
        r[1].ok = false;
        assert_eq!(choose(&r, None, 16384), Some(0));
    }

    #[test]
    fn a_draft_must_be_clearly_faster_to_win() {
        let r = vec![res(32768, "f16", Spec::None, 50.0, 13900), res(32768, "f16", Spec::Ngram, 51.0, 13900)];
        assert_eq!(choose(&r, None, 16384), Some(0));
        let r = vec![res(32768, "f16", Spec::None, 50.0, 13900), res(32768, "f16", Spec::Draft, 70.0, 15400)];
        assert_eq!(choose(&r, None, 16384), Some(1));
        // a fast draft at a small context beats a slow large context: speed comes first
        let r = vec![res(65536, "f16", Spec::None, 50.0, 14500), res(16384, "f16", Spec::Draft, 75.0, 15000)];
        assert_eq!(choose(&r, None, 16384), Some(1));
    }

    #[test]
    fn falls_back_below_min_ctx_only_when_nothing_else_works() {
        let r = vec![res(8192, "f16", Spec::None, 60.0, 13000), res(16384, "f16", Spec::None, 20.0, 13900)];
        assert_eq!(choose(&r, None, 16384), Some(1));
        assert_eq!(choose(&r, Some(13500), 16384), Some(0));
    }

    /// A pretend GPU: 14000 MiB for the model, memory grows with context, f16 costs twice `q8_0`,
    /// and whatever does not fit is moved to the CPU and runs slowly.
    fn fake(s: &Settings) -> RunResult {
        let per_k = if s.kv == "f16" { 20 } else { 10 };
        let draft = if s.spec == Spec::Draft { 1600 } else { 0 };
        let need = 12800 + (u64::from(s.ctx) / 1024) * per_k + draft;
        let fits = need <= 14000;
        let mut tps = if fits { 50.0 } else { 18.0 };
        tps *= match s.spec {
            Spec::Draft => 1.5,
            Spec::DraftCpu => 0.8,
            Spec::Ngram | Spec::BuiltIn => 1.02,
            Spec::None => 1.0,
        };
        let mut r = res(s.ctx, &s.kv, s.spec, tps, need.min(14000));
        r.offload = Some((if fits { 53 } else { 40 }, 53));
        r
    }

    #[test]
    fn search_climbs_context_then_switches_kv_type_then_tries_drafts() {
        let plan = Plan {
            min_ctx: 16384,
            max_ctx: 262_144,
            kvs: vec!["f16".into(), "q8_0".into()],
            vision: Vision::Off,
            specs: vec![Spec::Ngram, Spec::Draft, Spec::DraftCpu],
            quick: false,
            avail_mib: None,
        };
        let mut order = Vec::new();
        let results = search(&plan, |s| {
            order.push(s.label());
            fake(s)
        });
        assert_eq!(
            order,
            [
                "ctx 16384 kv f16",
                "ctx 32768 kv f16",
                "ctx 65536 kv f16",  // 14080 MiB: no longer fits
                "ctx 49152 kv f16",  // half-step between the last good and the first bad
                "ctx 65536 kv q8_0", // quantized cache continues where f16 stopped
                "ctx 131072 kv q8_0",
                "ctx 98304 kv q8_0",
                "ctx 98304 kv q8_0 +ngram",
                "ctx 16384 kv q8_0 +draft", // the draft is measured at the smallest context: no gain
                "ctx 98304 kv q8_0 +draft(cpu)",
            ]
        );
        let kept = &results[choose(&results, None, plan.min_ctx).unwrap()];
        assert_eq!(kept.settings.label(), "ctx 98304 kv q8_0");
    }

    #[test]
    fn search_stops_at_once_when_the_smallest_context_already_needs_the_cpu() {
        let plan = Plan {
            min_ctx: 131_072,
            max_ctx: 262_144,
            kvs: vec!["f16".into()],
            vision: Vision::Off,
            specs: vec![],
            quick: true,
            avail_mib: None,
        };
        let mut runs = 0;
        search(&plan, |s| {
            runs += 1;
            fake(s)
        });
        assert_eq!(runs, 1);
    }

    #[test]
    fn search_stops_climbing_where_the_safety_margin_would_be_eaten() {
        // everything stays on the GPU up to 65536, but only 13200 MiB may be taken
        let plan = Plan {
            min_ctx: 16384,
            max_ctx: 131_072,
            kvs: vec!["f16".into()],
            vision: Vision::Off,
            specs: vec![],
            quick: true,
            avail_mib: Some(13200),
        };
        let results = search(&plan, fake);
        let ctxs: Vec<u32> = results.iter().map(|r| r.settings.ctx).collect();
        assert_eq!(ctxs, [16384, 32768]); // 13120 MiB fits, 13440 MiB does not
        assert_eq!(choose(&results, plan.avail_mib, plan.min_ctx), Some(0));
    }

    #[test]
    fn draft_goes_to_the_largest_context_it_fits_beside() {
        // a roomier card: plain runs take 13120..15360 MiB, the draft 1600 MiB more
        let roomy = |s: &Settings| {
            let mut r = fake(s);
            let draft = if s.spec == Spec::Draft { 1600 } else { 0 };
            r.own_vram_mib = Some(12800 + (u64::from(s.ctx) / 1024) * 20 + draft);
            r.gen_tps = if s.spec == Spec::Draft { 75.0 } else { 50.0 };
            r.offload = Some((53, 53));
            r
        };
        let plan = Plan {
            min_ctx: 16384,
            max_ctx: 131_072,
            kvs: vec!["f16".into()],
            vision: Vision::Off,
            specs: vec![Spec::Draft],
            quick: true,
            avail_mib: Some(15500),
        };
        let results = search(&plan, roomy);
        let labels: Vec<String> = results.iter().map(|r| r.settings.label()).collect();
        // 131_072 alone takes 15360; with the draft only 32768 (13440 + 1600) still fits
        assert_eq!(
            labels,
            [
                "ctx 16384 kv f16",
                "ctx 32768 kv f16",
                "ctx 65536 kv f16",
                "ctx 131072 kv f16",
                "ctx 16384 kv f16 +draft",
                "ctx 32768 kv f16 +draft"
            ]
        );
        let kept = &results[choose(&results, plan.avail_mib, plan.min_ctx).unwrap()];
        assert_eq!(kept.settings.label(), "ctx 32768 kv f16 +draft");
    }

    #[test]
    fn a_tool_call_must_carry_valid_json_arguments() {
        let call = |args: Value| json!({"choices": [{"message": {"tool_calls": [{"function": {"name": "get_weather", "arguments": args}}]}}]});
        assert!(check_tool_calls(&call(json!("{\"city\": \"Paris\"}"))).is_ok());
        assert!(check_tool_calls(&call(json!("{\"city\": \"Par"))).is_err());
        assert!(check_tool_calls(&json!({"choices": [{"message": {"content": "Sunny."}}]})).is_ok());
    }

    #[test]
    fn speed_uses_engine_timings_and_falls_back_to_the_clock() {
        let with = json!({"timings": {"predicted_n": 100, "predicted_ms": 2000.0, "prompt_n": 50, "prompt_ms": 100.0}});
        let s = speed_of(&with, Duration::from_secs(9));
        assert_eq!((s.gen_tps(), s.prompt_tps()), (50.0, 500.0));
        let without = json!({"usage": {"completion_tokens": 30}});
        assert!((speed_of(&without, Duration::from_secs(3)).gen_tps() - 10.0).abs() < 1e-9);
    }
}
