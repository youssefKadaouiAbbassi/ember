//! FLYX, the second engine: its command line, its status page, and starting a model with it.

use crate::fit;
use crate::memory::MemoryReport;
use crate::paths::{self, EngineEntry, Kind, ModelEntry};
use crate::run::{Launch, Started};
use crate::server::{self, AUTO_CTX_MAX, Live, SHARED_CTX, Settings, Spec, Vision};
use anyhow::{Result, anyhow};
use serde_json::Value;
use std::ffi::OsString;
use std::path::Path;

/// Normal RAM (GB) it leaves to other programs.
const RAM_KEPT_GB: &str = "4";

fn build_args(m: &ModelEntry, s: &Settings, port: u16, alias: &str, margin_mib: u64) -> Vec<String> {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let mut args: Vec<String> = ["serve", &path(&m.path), "--host", "127.0.0.1", "--port", &port.to_string()]
        .into_iter()
        .chain(["--name", alias, "--ctx", &s.ctx.to_string(), "--sessions", "1"])
        // its own window stays closed, no web page may use it, and it keeps no copy of the chats
        .chain(["--ui", "none", "--no-monitor", "--cors", "none", "--no-request-log", "--no-system-log"])
        .chain(["--ram-reserve", RAM_KEPT_GB])
        .map(String::from)
        .collect();
    #[allow(clippy::cast_precision_loss)] // sizes of a graphics card
    args.extend(["--vram-reserve".into(), format!("{:.2}", margin_mib as f64 / 1024.0)]);
    match (&m.draft, s.spec) {
        (Some(drafter), Spec::Draft) => args.extend(["--drafter-file".into(), path(drafter)]),
        (_, Spec::BuiltIn) => {}
        _ => args.extend(["--drafter".into(), "none".into()]),
    }
    match m.mmproj.as_ref().filter(|_| s.vision != Vision::Off) {
        Some(images) => args.extend(["--mmproj".into(), path(images)]),
        None => args.push("--no-vision".into()),
    }
    args
}

/// It asks nobody anything, and keeps what it notes for itself in ember's folder.
fn env() -> Vec<(&'static str, OsString)> {
    let own = paths::home().join("flyx");
    ["XDG_CACHE_HOME", "XDG_CONFIG_HOME", "LOCALAPPDATA", "APPDATA"]
        .into_iter()
        .map(|name| (name, own.clone().into_os_string()))
        .chain([("HF_HUB_OFFLINE", "1".into()), ("FLYX_LEARN_COSTS", "0".into())])
        .collect()
}

/// What its status page says.
pub fn status(port: u16) -> Option<Value> {
    crate::http::local_json(port, "/v1/telemetry")
}

pub fn live(status: &Value) -> Option<Live> {
    let state = &status["state"];
    let busy = state["running"].as_u64().is_some_and(|n| n > 0);
    let kept = status["memory"]["sessions"].as_array().into_iter().flatten().map(|s| server::count(&s["tokens"])).max();
    let decoded = server::count(&state["generated"]);
    let writing = server::count(&state["prompt_tokens"]).saturating_add(decoded);
    Some(Live {
        ctx: u32::try_from(status["model"]["context"].as_u64()?).ok()?,
        used: if busy { writing } else { kept.unwrap_or(0) },
        decoded,
        busy,
        host_mib: context_mib(status, "host_bytes"),
    })
}

/// The speed of the last finished answer.
pub fn last_speed(status: &Value) -> Option<f64> {
    let at = |answer: &&Value| answer["finished_at"].as_f64().unwrap_or(0.0);
    let last = status["recent"].as_array()?.iter().max_by(|a, b| at(a).total_cmp(&at(b)))?;
    last["decode_tok_s"].as_f64()
}

/// What the chat has on the card (`device_bytes`) or in normal RAM (`host_bytes`), in MiB.
fn context_mib(status: &Value, place: &str) -> u64 {
    let sessions = status["memory"]["sessions"].as_array().into_iter().flatten();
    sessions.filter_map(|s| s[place].as_u64()).sum::<u64>() >> 20
}

/// Why it ended, in its own words.
fn reason(log: &Path) -> Option<String> {
    let text = server::log_tail(log, 40);
    let line = text.lines().rev().find_map(|l| l.strip_prefix("error: "))?;
    // what follows in brackets are details of its inside
    Some(line.split(" (").next().unwrap_or(line).to_string())
}

impl Launch<'_> {
    /// Starts the model with FLYX: with as much context as was asked for, or as fits.
    pub fn flyx(&self, name: &str, engine: &EngineEntry) -> Result<Started> {
        let asked = self.req.ctx.or(self.m.ctx_within(self.meta.ctx_train()));
        let train = self.meta.ctx_train().unwrap_or(u32::MAX);
        let most = if self.fit == Some(fit::Fit::Shared) { SHARED_CTX } else { AUTO_CTX_MAX };
        let own = if self.built_in_drafter() { Spec::BuiltIn } else { Spec::None };
        let mut settings = Settings {
            ctx: asked.unwrap_or(most.min(train)),
            kv: "auto".into(),
            spec: if self.drafts() && self.m.draft.is_some() { Spec::Draft } else { own },
            vision: self.req.vision.unwrap_or(crate::run::default_vision(&self.m)),
        };
        loop {
            match self.load_flyx(name, engine, &settings) {
                Err(_) if self.cancel.is_cancelled() => return Err(anyhow!("starting was cancelled")),
                // it does not know every drafter, and wants a context to fit as it is
                Err(_) if settings.spec == Spec::Draft => settings.spec = own,
                Err(why)
                    if asked.is_none()
                        && why.to_string().contains("does not fit")
                        && settings.ctx / 2 >= self.cfg.min_ctx =>
                {
                    settings.ctx /= 2;
                }
                other => return other,
            }
        }
    }

    pub fn load_flyx(&self, name: &str, engine: &EngineEntry, settings: &Settings) -> Result<Started> {
        let margin = fit::Room::margin_on(self.room.as_ref(), &self.cfg);
        let args = build_args(&self.m, settings, self.port, &self.alias, margin);
        let mut started = self
            .load(Kind::Flyx, (name, engine), &args, &env(), settings.clone(), None)
            .map_err(|e| reason(&self.log).map_or(e, |why| anyhow!(why)))?;
        let status = status(self.port);
        let chat = status.as_ref().map_or(0, |status| context_mib(status, "host_bytes"));
        if let Some(status) = status {
            let context = context_mib(&status, "device_bytes");
            started.state.ctx = live(&status).map_or(settings.ctx, |l| l.ctx);
            started.state.report = started.state.own_mib.map(|own| MemoryReport {
                model: own.saturating_sub(context),
                context,
                compute: 0,
                draft: None,
            });
        }
        started.state.shares_ram = self.fit == Some(fit::Fit::Shared);
        // it plans what goes to normal RAM and keeps the card's margin itself: what is there now is on purpose
        let there = started.shared_mib.unwrap_or(started.state.ram_mib);
        (started.state.host_mib, started.state.chat_host_mib) = (there, chat);
        started.state.save()?;
        Ok(started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// From FLYX 0.4.3 with Qwen4 `IQ3_XXS`, while it wrote and after it.
    fn page(running: u32) -> Value {
        let state = if running > 0 {
            json!({"phase": "decode", "running": 1, "prompt_tokens": 36, "generated": 275})
        } else {
            json!({"phase": "idle", "running": 0})
        };
        json!({
            "model": {"context": 65536},
            "state": state,
            "memory": {"sessions": [{"id": 1, "tokens": 739, "device_bytes": 621_106_560, "host_bytes": 284_047_104}]},
            "recent": [{"finished_at": 5.0, "decode_tok_s": 90.0}, {"finished_at": 9.0, "decode_tok_s": 117.6}],
        })
    }

    #[test]
    fn its_status_page_tells_context_speed_and_memory() {
        assert_eq!(live(&page(1)), Some(Live { ctx: 65536, used: 311, decoded: 275, busy: true, host_mib: 270 }));
        assert_eq!(live(&page(0)), Some(Live { ctx: 65536, used: 739, decoded: 0, busy: false, host_mib: 270 }));
        assert_eq!((last_speed(&page(0)), context_mib(&page(0), "device_bytes")), (Some(117.6), 592));
        assert_eq!((live(&json!({})), last_speed(&json!({}))), (None, None));
    }

    #[test]
    fn it_is_started_closed_to_everybody_else() {
        let m = ModelEntry { path: "/m/a.gguf".into(), draft: Some("/m/d.gguf".into()), ..Default::default() };
        let args = |spec| {
            let s = Settings { ctx: 65536, kv: "auto".into(), spec, vision: Vision::Cpu };
            build_args(&m, &s, 9931, "a", 1536).join(" ")
        };
        let with = args(Spec::Draft);
        for part in ["--host 127.0.0.1", "--cors none", "--no-request-log", "--ui none", "--vram-reserve 1.50"] {
            assert!(with.contains(part), "{part}");
        }
        assert!(with.contains("--drafter-file /m/d.gguf") && with.ends_with("--no-vision"), "{with}");
        assert!(args(Spec::None).contains("--drafter none") && !args(Spec::BuiltIn).contains("--drafter"));
    }

    #[test]
    fn it_says_why_it_refuses_a_model() {
        let log = std::env::temp_dir().join(format!("ember-flyx-log-{}", std::process::id()));
        std::fs::write(&log, "flyx-server: loading\nerror: unsupported tokenizer pipeline (pre-tokenizer 'llama4', none)\nflyx-server: m did not load: none served\n").unwrap();
        assert_eq!(reason(&log).as_deref(), Some("unsupported tokenizer pipeline"));
        std::fs::remove_file(log).unwrap();
    }
}
