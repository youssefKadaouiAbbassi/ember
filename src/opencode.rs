//! Makes the running model available in opencode (v2 config format): a provider that points at
//! the local server, and an agent that uses it and asks before commands and edits.

use crate::paths;
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Remove `//` and `/* */` comments and trailing commas, leaving strings untouched.
pub fn strip_jsonc(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let (mut in_str, mut escaped) = (false, false);
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            '}' | ']' => {
                let trimmed = out.trim_end().len();
                if out[..trimmed].ends_with(',') {
                    out.replace_range(trimmed - 1..trimmed, "");
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

pub struct Link<'a> {
    pub alias: &'a str,
    pub display: &'a str,
    pub port: u16,
    pub ctx: u32,
    pub vision: bool,
}

/// opencode 1.x and 2.x name their config keys differently.
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Format {
    V1,
    V2,
}

/// "1.19.6" or "opencode v2.6.7" -> the config format that version reads.
pub fn format_of_version(text: &str) -> Option<Format> {
    let digits: String = text.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    match digits.parse::<u32>().ok()? {
        0 | 1 => Some(Format::V1),
        _ => Some(Format::V2),
    }
}

fn section<'a>(obj: &'a mut Map<String, Value>, key: &str) -> Result<&'a mut Map<String, Value>> {
    obj.entry(key)
        .or_insert(json!({}))
        .as_object_mut()
        .with_context(|| format!("\"{key}\" in the opencode config is not an object"))
}

const AGENT_NOTE: &str = "Local model started by ember. Asks before running commands or editing files.";

/// Add (or refresh) ember's provider and agent in an opencode config, leaving the rest alone.
pub fn merge(mut root: Value, link: &Link, format: Format) -> Result<Value> {
    if !root.is_object() {
        bail!("the opencode config is not a JSON object");
    }
    let obj = root.as_object_mut().unwrap();
    obj.entry("$schema").or_insert(json!("https://opencode.ai/config.json"));
    let input: Vec<&str> = if link.vision { vec!["text", "image"] } else { vec!["text"] };
    let limit = json!({ "context": link.ctx, "output": (link.ctx / 4).clamp(1024, 16384) });
    let base_url = format!("http://127.0.0.1:{}/v1", link.port);
    let model_ref = format!("ember/{}", link.alias);
    match format {
        Format::V2 => {
            section(obj, "providers")?.insert(
                "ember".into(),
                json!({
                    "name": "ember (local)",
                    "package": "@opencode/ai/providers/openai-compatible",
                    "settings": { "baseURL": base_url },
                    "models": {
                        link.alias: {
                            "name": link.display,
                            "capabilities": { "tools": true, "input": input, "output": ["text"] },
                            "limit": limit,
                        },
                    },
                }),
            );
            let rule = |action: &str, resource: &str, effect: &str| json!({ "action": action, "resource": resource, "effect": effect });
            section(obj, "agents")?.insert(
                "ember".into(),
                json!({
                    "description": AGENT_NOTE,
                    "mode": "primary",
                    "model": model_ref,
                    // the last matching rule wins: reading is free, everything that changes things asks
                    "permissions": [
                        rule("*", "*", "ask"),
                        rule("read", "*", "allow"),
                        rule("glob", "*", "allow"),
                        rule("grep", "*", "allow"),
                        rule("read", "*.env", "ask"),
                        rule("read", "*.env.*", "ask"),
                        rule("shell", "*", "ask"),
                        rule("edit", "*", "ask"),
                        rule("external_directory", "*", "ask"),
                    ],
                }),
            );
        }
        Format::V1 => {
            section(obj, "provider")?.insert(
                "ember".into(),
                json!({
                    "npm": "@ai-sdk/openai-compatible",
                    "name": "ember (local)",
                    "options": { "baseURL": base_url },
                    "models": {
                        link.alias: {
                            "name": link.display,
                            "tool_call": true,
                            "attachment": link.vision,
                            "modalities": { "input": input, "output": ["text"] },
                            "limit": limit,
                        },
                    },
                }),
            );
            section(obj, "agent")?.insert(
                "ember".into(),
                json!({
                    "description": AGENT_NOTE,
                    "mode": "primary",
                    "model": model_ref,
                    "permission": { "edit": "ask", "bash": "ask", "webfetch": "ask", "external_directory": "ask" },
                }),
            );
        }
    }
    Ok(root)
}

/// Take ember's entries out of an opencode config again.
pub fn unmerge(mut root: Value) -> Value {
    if let Some(obj) = root.as_object_mut() {
        for key in ["providers", "provider", "agents", "agent"] {
            let now_empty = obj
                .get_mut(key)
                .and_then(Value::as_object_mut)
                .is_some_and(|m| m.remove("ember").is_some() && m.is_empty());
            if now_empty {
                obj.remove(key);
            }
        }
        if obj.get("default_agent") == Some(&json!("ember")) {
            obj.remove("default_agent");
        }
    }
    root
}

/// How opencode may be installed: a real executable, or npm's .cmd wrapper on Windows.
pub fn launcher_names() -> &'static [&'static str] {
    if cfg!(windows) { &["opencode.exe", "opencode.cmd"] } else { &["opencode"] }
}

fn ask_opencode(args: &[&str]) -> Option<String> {
    launcher_names().iter().find_map(|name| {
        let out = Command::new(name).args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

/// The installed opencode's config format, when opencode is on PATH.
pub fn detect_format() -> Option<Format> {
    format_of_version(&ask_opencode(&["--version"])?)
}

/// "config" line of `opencode debug paths` (1.x prints a table, 2.x can print the path alone).
pub fn config_dir_from(paths_output: &str) -> Option<PathBuf> {
    paths_output
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let path = l.strip_prefix("config").map_or(l, str::trim);
            (l.starts_with("config") || !l.contains(' ')).then(|| PathBuf::from(path))
        })
        .find(|p| p.is_absolute())
}

/// opencode's global config folder: asked from opencode itself, else its documented default.
fn config_dir() -> PathBuf {
    ask_opencode(&["debug", "paths"])
        .and_then(|out| config_dir_from(&out))
        .unwrap_or_else(|| paths::user_home().join(".config").join("opencode"))
}

fn config_path(dir: &Path) -> PathBuf {
    let jsonc = dir.join("opencode.jsonc");
    if jsonc.exists() { jsonc } else { dir.join("opencode.json") }
}

pub enum Change<'a> {
    /// Add the provider and the agent; `default` also makes the agent the one opencode opens with.
    Link {
        link: &'a Link<'a>,
        format: Format,
        default: bool,
    },
    Remove,
}

/// Apply a change to the global opencode config. Returns the file written and whether
/// comments in it were lost (a backup is kept next to it).
pub fn write(change: &Change, dir: Option<PathBuf>) -> Result<(PathBuf, bool)> {
    let path = config_path(&dir.unwrap_or_else(config_dir));
    let (root, lost_comments) = match std::fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let (value, lost) = match serde_json::from_str::<Value>(&text) {
                Ok(v) => (v, false),
                Err(_) => {
                    let v = serde_json::from_str(&strip_jsonc(&text)).with_context(|| {
                        format!("{} is not valid JSON; fix it or move it away first", path.display())
                    })?;
                    (v, text.contains("//") || text.contains("/*"))
                }
            };
            let mut backup = path.clone().into_os_string();
            backup.push(".before-ember");
            std::fs::write(&backup, &text).with_context(|| format!("cannot back up {}", path.display()))?;
            (value, lost)
        }
        _ => (json!({}), false),
    };
    let updated = match change {
        Change::Link { link, format, default } => {
            let mut v = merge(root, link, *format)?;
            if *default {
                v["default_agent"] = json!("ember");
            }
            v
        }
        Change::Remove => unmerge(root),
    };
    paths::save_json(&path, &updated)?;
    Ok((path, lost_comments))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: Link = Link { alias: "muse-q3", display: "Muse Q3", port: 9931, ctx: 32768, vision: true };

    #[test]
    fn strips_comments_and_trailing_commas_but_not_string_content() {
        let src = r#"{
  // default model
  "model": "anthropic/claude", /* inline */
  "url": "http://x/y", "glob": "a/*b*/c", "q": "say \"hi\" // not a comment",
  "list": [1, 2, ],
}"#;
        let v: Value = serde_json::from_str(&strip_jsonc(src)).unwrap();
        assert_eq!(v["url"], "http://x/y");
        assert_eq!(v["glob"], "a/*b*/c");
        assert_eq!(v["q"], "say \"hi\" // not a comment");
        assert_eq!(v["list"], json!([1, 2]));
    }

    #[test]
    fn merge_keeps_the_users_settings_and_adds_provider_and_asking_agent() {
        let existing = json!({
            "model": "anthropic/claude-sonnet-5-5",
            "providers": { "acme": { "name": "Acme" }, "ember": { "stale": true } },
            "agents": { "reviewer": { "mode": "subagent" } },
            "permissions": [{ "action": "shell", "resource": "git status *", "effect": "allow" }],
        });
        let out = merge(existing, &LINK, Format::V2).unwrap();
        assert_eq!(out["model"], "anthropic/claude-sonnet-5-5");
        assert_eq!(out["providers"]["acme"]["name"], "Acme");
        assert_eq!(out["agents"]["reviewer"]["mode"], "subagent");
        assert_eq!(out["permissions"].as_array().unwrap().len(), 1);
        let p = &out["providers"]["ember"];
        assert!(p.get("stale").is_none());
        assert_eq!(p["settings"]["baseURL"], "http://127.0.0.1:9931/v1");
        assert_eq!(p["models"]["muse-q3"]["limit"]["context"], 32768);
        assert_eq!(p["models"]["muse-q3"]["capabilities"]["input"], json!(["text", "image"]));
        let agent = &out["agents"]["ember"];
        assert_eq!(agent["model"], "ember/muse-q3");
        let rules = agent["permissions"].as_array().unwrap();
        let last = |action: &str| {
            rules.iter().rev().find(|r| r["action"] == action && r["resource"] == "*").unwrap()["effect"].clone()
        };
        assert_eq!(last("shell"), "ask");
        assert_eq!(last("edit"), "ask");
        assert!(
            !rules
                .iter()
                .any(|r| r["effect"] == "allow"
                    && (r["action"] == "shell" || r["action"] == "edit" || r["action"] == "*"))
        );
    }

    #[test]
    fn merge_starts_from_nothing_and_refuses_a_broken_config() {
        let out = merge(json!({}), &LINK, Format::V2).unwrap();
        assert_eq!(out["$schema"], "https://opencode.ai/config.json");
        assert!(merge(json!([1, 2]), &LINK, Format::V2).is_err());
        assert!(merge(json!({"providers": "oops"}), &LINK, Format::V2).is_err());
    }

    #[test]
    fn remove_takes_out_only_embers_entries() {
        let user = json!({ "model": "a/b", "providers": { "acme": {} }, "default_agent": "ember" });
        let mut linked = merge(user.clone(), &LINK, Format::V2).unwrap();
        linked["default_agent"] = json!("ember");
        assert_eq!(
            unmerge(linked),
            json!({ "model": "a/b", "providers": { "acme": {} }, "$schema": "https://opencode.ai/config.json" })
        );
        let other_default = json!({ "default_agent": "plan", "agent": { "ember": {} } });
        assert_eq!(unmerge(other_default), json!({ "default_agent": "plan" }));
    }

    #[test]
    fn version_1_gets_its_own_key_names() {
        let existing = json!({ "provider": { "acme": {} }, "permission": { "bash": "allow" } });
        let out = merge(existing, &LINK, Format::V1).unwrap();
        assert!(out.get("providers").is_none() && out.get("agents").is_none());
        assert_eq!(out["provider"]["acme"], json!({}));
        assert_eq!(out["permission"]["bash"], "allow");
        assert_eq!(out["provider"]["ember"]["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(out["provider"]["ember"]["options"]["baseURL"], "http://127.0.0.1:9931/v1");
        assert_eq!(out["agent"]["ember"]["permission"]["bash"], "ask");
        assert_eq!(out["agent"]["ember"]["permission"]["edit"], "ask");
        assert_eq!(out["agent"]["ember"]["model"], "ember/muse-q3");
    }

    #[test]
    fn reads_version_and_config_folder_from_opencode_output() {
        assert_eq!(format_of_version("1.19.6\n"), Some(Format::V1));
        assert_eq!(format_of_version("opencode v2.6.7"), Some(Format::V2));
        assert_eq!(format_of_version("no version here"), None);
        let abs = if cfg!(windows) { "C:\\Users\\me\\.config\\opencode" } else { "/home/me/.config/opencode" };
        let table = format!("home       /home/me\ndata       /x/share\nconfig     {abs}\nstate      /x/state\n");
        assert_eq!(config_dir_from(&table), Some(PathBuf::from(abs)));
        assert_eq!(config_dir_from(&format!("{abs}\n")), Some(PathBuf::from(abs)));
        assert_eq!(config_dir_from("unknown command"), None);
    }
}
