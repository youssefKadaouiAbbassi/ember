//! Which engine runs a model: the one that was chosen, or the faster one on this GPU, found by having both
//! answer the same questions once.

use crate::engine::{self, InstallOpts};
use crate::events::{Cancel, Event, Step};
use crate::http::first_line;
use crate::paths::{Choice, Config, EngineEntry, Kind, Race};
use crate::run::{self, Launch, Started};
use crate::{gpu, server};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// FLYX is young, so it has to be this much faster than llama.cpp to be used.
const EDGE: f64 = 1.25;
/// Normal RAM (MiB) that has to stay free while it runs.
const RAM_LEFT_MIB: u64 = 3072;

/// How an engine did.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Score {
    /// Tokens a second over everything it was asked, waiting for the first word included.
    tps: f64,
    /// It used a tool when the question needed one, as far as that was asked.
    uses_tools: bool,
    /// Free normal RAM at its lowest; 0 when that is not known.
    ram_left_mib: u64,
    /// The context it had room for, in tokens.
    ctx: u32,
}

/// The engine to use, and why the faster one is not it.
fn decide(flyx: &Score, llama: Option<&Score>) -> (Kind, Option<String>) {
    let Some(llama) = llama else { return (Kind::Flyx, Some("llama.cpp cannot run this model".into())) };
    if flyx.tps <= llama.tps * EDGE {
        return (Kind::Llama, (flyx.tps > llama.tps).then(|| "FLYX was only a little faster".into()));
    }
    if llama.uses_tools && !flyx.uses_tools {
        return (Kind::Llama, Some("FLYX was faster, but failed to use a tool".into()));
    }
    if (1..RAM_LEFT_MIB).contains(&flyx.ram_left_mib) {
        return (Kind::Llama, Some("FLYX was faster, but left too little normal RAM".into()));
    }
    // each takes the context it has room for, and speed is not worth losing a good part of that
    if flyx.ctx < llama.ctx / 4 * 3 {
        return (Kind::Llama, Some(format!("FLYX was faster, but had room for only {}K of context", flyx.ctx / 1024)));
    }
    (Kind::Flyx, None)
}

/// What came of it, in words that go after "it uses".
pub fn result(race: &Race) -> String {
    let winner = race.winner.name();
    let (won, lost, other) = match race.winner {
        Kind::Flyx => (race.flyx_tps, race.llama_tps, Kind::Llama),
        Kind::Llama => (race.llama_tps, race.flyx_tps, Kind::Flyx),
    };
    match (&race.why, won, lost) {
        (Some(why), ..) => format!("{winner}, because {why}"),
        (None, Some(won), Some(lost)) => format!("{winner} ({won:.0} tok/s, {} {lost:.0})", other.name()),
        (None, ..) => winner.to_string(),
    }
}

/// Runs `ask`, which waits for the engine. When it has to end, the engine is stopped, which ends it.
fn unless_cancelled<T: Send>(cancel: &Cancel, ask: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let asking = scope.spawn(ask);
        while !asking.is_finished() {
            if cancel.is_cancelled() {
                server::stop_all().ok();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let done = asking.join().map_err(|_| anyhow!("the comparison broke off"))?;
        if cancel.is_cancelled() {
            bail!("the comparison was cancelled");
        }
        done
    })
}

/// Code, plain talk, and a long text to read first: what a coding tool and a chat ask for.
fn questions() -> [(String, u32); 3] {
    let code = "Write a Python LRU cache with per-entry TTL, type hints, docstrings and unit tests. Code only.";
    let talk =
        "I run a small bakery and want to sell online. What should I think about first, and what usually goes wrong?";
    [(code.into(), 500), (talk.into(), 300), (crate::tune::long_prompt(), 250)]
}

fn body(alias: &str, question: &str, most: u32) -> Value {
    json!({
        "model": alias,
        "messages": [{"role": "user", "content": question}],
        "max_tokens": most,
        // the likeliest word every time, so both write about the same
        "temperature": 0,
        "stream": false,
        "chat_template_kwargs": {"enable_thinking": false},
    })
}

fn score(port: u16, alias: &str, ctx: u32, tools: bool) -> Result<Score> {
    // the first answer also warms the engine up
    server::chat(port, &body(alias, "Say hello.", 8), 300)?;
    let (mut tokens, mut seconds, mut ram_left_mib) = (0.0, 0.0, u64::MAX);
    for (question, most) in questions() {
        let began = Instant::now();
        let answer = server::chat(port, &body(alias, &question, most), 300)?;
        seconds += began.elapsed().as_secs_f64();
        tokens += answer["usage"]["completion_tokens"].as_f64().unwrap_or(0.0);
        ram_left_mib = ram_left_mib.min(gpu::ram().free_mib);
    }
    if tokens < 1.0 {
        bail!("the model said nothing");
    }
    let uses_tools = tools && crate::tune::uses_a_tool(port, alias);
    Ok(Score { tps: tokens / seconds, uses_tools, ram_left_mib, ctx })
}

impl Launch<'_> {
    /// Starts the model with the engine that was chosen for it, or the faster one.
    pub fn with_the_best_engine(&self) -> Result<Started> {
        let choice = self.req.engine.or(self.m.engine).unwrap_or_default();
        // these are written for llama.cpp
        let extras = !self.req.extra.is_empty() || !self.m.extra_args.is_empty();
        let for_llama = extras || self.req.kv.is_some() || self.req.spec.is_some();
        if choice == Choice::Llama || (choice == Choice::Auto && for_llama) {
            return self.llama();
        }
        if !engine::flyx_runs_on(self.gpu.as_ref()) {
            let why = "FLYX needs an NVIDIA card with driver 580 or newer";
            return if choice == Choice::Flyx { self.llama_because(why) } else { self.llama() };
        }
        let (name, engine) = match self.fetch_flyx() {
            Ok(engine) => engine,
            Err(why) if self.gave_up() => return Err(why),
            Err(why) => return self.llama_because(&format!("FLYX could not be downloaded ({why:#})")),
        };
        let counts = |race: &&Race| race.counts(&self.m, &engine.tag, &self.llama.1.tag);
        if choice == Choice::Flyx && for_llama {
            self.note("Arguments and settings for llama.cpp do not count with FLYX.");
        }
        match self.m.race.as_ref().filter(counts).map(|race| race.winner) {
            winner if choice == Choice::Flyx || winner == Some(Kind::Flyx) => {
                self.or_llama(&engine, self.flyx(&name, &engine))
            }
            Some(_) => self.llama(),
            None => self.compare(&name, &engine),
        }
    }

    /// The whole start was cancelled, and not only the comparison.
    fn gave_up(&self) -> bool {
        self.cancel.is_cancelled() && !self.cancel.take_skip()
    }

    fn fetch_flyx(&self) -> Result<(String, EngineEntry)> {
        if let Some((name, engine)) = self.cfg.engine_of(Kind::Flyx).filter(|(_, e)| e.server.is_file()) {
            return Ok((name.clone(), engine.clone()));
        }
        (self.on)(Event::Step(Step::FetchingEngine));
        let mut cfg = self.cfg.clone();
        let name = engine::install(&mut cfg, &InstallOpts::of(Kind::Flyx), self.cancel, self.on)?;
        let engine = cfg.engines[&name].clone();
        Ok((name, engine))
    }

    fn llama_because(&self, why: &str) -> Result<Started> {
        self.note(&format!("{why}. Using llama.cpp."));
        Ok(Started { about_engine: Some(format!("{why}, so it runs on llama.cpp.")), ..self.llama()? })
    }

    /// Starts llama.cpp when FLYX did not, and remembers that.
    fn or_llama(&self, engine: &EngineEntry, flyx: Result<Started>) -> Result<Started> {
        match flyx {
            Err(why) if !self.cancel.is_cancelled() => {
                let why = in_short(&why);
                self.keep(&self.lost(engine, format!("FLYX did not start: {why}")))?;
                self.llama_because(&format!("FLYX did not start ({why})"))
            }
            other => other,
        }
    }

    /// FLYX did not get as far as being timed.
    fn lost(&self, engine: &EngineEntry, why: String) -> Race {
        Race {
            winner: Kind::Llama,
            flyx: engine.tag.clone(),
            llama: self.llama.1.tag.clone(),
            draft: self.m.draft.clone(),
            drafts: self.m.drafter == Some(true),
            ctx: self.m.ctx,
            flyx_tps: None,
            llama_tps: None,
            why: Some(why),
        }
    }

    fn keep(&self, race: &Race) -> Result<()> {
        Config::edit_model(&self.m.name, |m| m.race = Some(race.clone()))
    }

    /// `tools`: also find out whether it can use one.
    fn timed(&self, at: usize, tools: bool, start: impl FnOnce() -> Result<Started>) -> Result<(Started, Score)> {
        (self.on)(Event::Step(Step::ComparingEngines { at, of: 2 }));
        self.comparing.set(true);
        let started = start();
        self.comparing.set(false);
        let started = started?;
        let (port, alias, ctx) = (self.port, self.alias.as_str(), started.state.ctx);
        let score = unless_cancelled(self.cancel, move || score(port, alias, ctx, tools))
            .inspect_err(|_| self.heed_a_stop(started.state.pid))?;
        self.note(&format!("{}: {:.0} tok/s", started.state.engine, score.tps));
        Ok((started, score))
    }

    /// Both answer the same questions, one after the other. The model is left running on the winner.
    fn compare(&self, name: &str, engine: &EngineEntry) -> Result<Started> {
        self.note("Comparing the two engines with this model. This is done once.");
        let (settings, flyx) = match self.timed(1, true, || self.flyx(name, engine)) {
            Ok((started, score)) => (started.settings, score),
            Err(_) if self.cancel.is_cancelled() => return self.skipped(name, engine),
            Err(why) => return self.refused(engine, &why),
        };
        run::stop()?;
        // that llama.cpp can use tools only matters when FLYX cannot
        let llama = self.timed(2, !flyx.uses_tools, || self.llama());
        if self.cancel.is_cancelled() {
            return self.skipped(name, engine);
        }
        let llama_score = llama.as_ref().ok().map(|(_, score)| score);
        let (winner, why) = decide(&flyx, llama_score);
        let race = Race {
            winner,
            flyx_tps: Some(flyx.tps),
            llama_tps: llama_score.map(|s| s.tps),
            why,
            ..self.lost(engine, String::new())
        };
        self.keep(&race)?;
        // pressed as the last answer came: there is nothing left to skip
        self.cancel.take_skip();
        let started = if let (Kind::Llama, Ok((started, _))) = (winner, llama) {
            started
        } else {
            run::stop()?;
            // the way it was found to start
            self.or_llama(engine, self.load_flyx(name, engine, &settings))?
        };
        let about_engine = started.about_engine.clone().or_else(|| Some(format!("Fastest here: {}.", result(&race))));
        Ok(Started { about_engine, ..started })
    }

    fn refused(&self, engine: &EngineEntry, why: &anyhow::Error) -> Result<Started> {
        run::stop()?;
        self.keep(&self.lost(engine, format!("FLYX cannot run this model: {}", in_short(why))))?;
        self.llama()
    }

    /// The comparison was cancelled, alone or with the whole start.
    fn skipped(&self, name: &str, engine: &EngineEntry) -> Result<Started> {
        if self.gave_up() {
            bail!("starting was cancelled");
        }
        run::stop()?;
        let now = self.lost(engine, "the comparison was skipped".into());
        // it may have won with the versions before these, which is a better guess than none
        if let Some(Race { winner: Kind::Flyx, flyx_tps, llama_tps, why, .. }) = self.m.race.clone() {
            self.keep(&Race { winner: Kind::Flyx, flyx_tps, llama_tps, why, ..now })?;
            return self.or_llama(engine, self.flyx(name, engine));
        }
        self.keep(&now)?;
        self.llama()
    }
}

/// An error as part of a sentence.
fn in_short(why: &anyhow::Error) -> String {
    first_line(&format!("{why:#}")).trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::ModelEntry;

    #[test]
    fn flyx_wins_only_when_it_is_clearly_faster_and_as_good() {
        let score = |tps, uses_tools, ram_left_mib| Score { tps, uses_tools, ram_left_mib, ctx: 65_536 };
        let llama = score(62.0, true, 20_000);
        let winner = |flyx: Score| decide(&flyx, Some(&llama)).0;
        assert_eq!(winner(score(102.0, true, 12_000)), Kind::Flyx);
        assert_eq!(winner(score(75.0, true, 12_000)), Kind::Llama, "not by a quarter");
        assert_eq!(winner(score(102.0, false, 12_000)), Kind::Llama, "opencode needs tools");
        assert_eq!(winner(score(102.0, true, 2_000)), Kind::Llama, "the PC would run out of RAM");
        assert_eq!(winner(score(102.0, true, 0)), Kind::Flyx, "not known");
        assert_eq!(decide(&score(102.0, false, 12_000), Some(&score(62.0, false, 0))).0, Kind::Flyx);
        assert_eq!(winner(Score { ctx: 32_768, ..score(102.0, true, 12_000) }), Kind::Llama, "half the context");
        assert_eq!(winner(Score { ctx: 131_072, ..score(102.0, true, 12_000) }), Kind::Flyx);
        assert_eq!(decide(&score(9.0, true, 12_000), None).0, Kind::Flyx, "the only one that runs it");
    }

    #[test]
    fn a_comparison_counts_until_something_in_it_changes() {
        let model = ModelEntry { drafter: Some(true), draft: Some("/m/d.gguf".into()), ..Default::default() };
        let race = Race {
            winner: Kind::Flyx,
            flyx: "v0.4.3".into(),
            llama: "b1".into(),
            draft: model.draft.clone(),
            drafts: true,
            ctx: None,
            flyx_tps: Some(102.4),
            llama_tps: Some(61.7),
            why: None,
        };
        assert!(race.counts(&model, "v0.4.3", "b1"));
        assert!(!race.counts(&model, "v0.4.4", "b1"));
        assert!(race.counts(&model, "v0.4.3", "b2"), "llama.cpp is a new one nearly every day");
        let alone = Race { llama_tps: None, ..race.clone() };
        assert!(!alone.counts(&model, "v0.4.3", "b2"), "a newer llama.cpp may be able to run it");
        assert!(!race.counts(&ModelEntry { ctx: Some(8192), ..model.clone() }, "v0.4.3", "b1"));
        assert!(!race.counts(&ModelEntry { drafter: Some(false), ..model.clone() }, "v0.4.3", "b1"));
        assert_eq!(result(&race), "FLYX (102 tok/s, llama.cpp 62)");
        let refused = Race { winner: Kind::Llama, flyx_tps: None, llama_tps: None, why: Some("x".into()), ..race };
        assert!(refused.counts(&model, "v0.4.3", "b2"), "a newer llama.cpp does not change what FLYX can open");
    }

    #[test]
    fn a_question_ends_when_the_comparison_is_skipped() {
        let home = std::env::temp_dir().join(format!("ember-race-{}", std::process::id()));
        crate::paths::test_home::set(Some(home.clone()));
        let cancel = Cancel::default();
        cancel.skip();
        let asked = unless_cancelled(&cancel, || {
            std::thread::sleep(Duration::from_millis(120));
            Ok(())
        });
        assert!(asked.is_err() && cancel.take_skip() && !cancel.is_cancelled());
        assert!(unless_cancelled(&cancel, || Ok(1)).is_ok());
        cancel.cancel();
        assert!(!cancel.take_skip() && cancel.is_cancelled());
        std::fs::remove_dir_all(home).ok();
        crate::paths::test_home::set(None);
    }
}
