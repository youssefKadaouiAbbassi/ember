//! Makes the running model available in opencode (v2 config format): a provider that points at
//! the local server, and an agent that uses it and asks before commands and edits.

use crate::paths::{self, State};
use anyhow::{Context, Result, bail};
use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub struct Link<'a> {
    pub alias: &'a str,
    pub display: &'a str,
    pub port: u16,
    pub ctx: u32,
    pub vision: bool,
    /// Whose model it is: opencode shows that maker's logo beside it.
    pub family: Option<&'a str>,
}

/// The model families whose maker's logo opencode 2.6.7 knows.
pub const FAMILIES: [&str; 17] = [
    "gemma",
    "qwen",
    "qwq",
    "llama",
    "mistral",
    "ministral",
    "devstral",
    "codestral",
    "magistral",
    "pixtral",
    "deepseek",
    "glm",
    "kimi",
    "minimax",
    "gpt",
    "grok",
    "command",
];

/// The family a model belongs to: the first one its name mentions, else the one its file format is
/// made for. None when neither says.
pub fn family(name: &str, arch: &str) -> Option<String> {
    let find = |text: &str| {
        let text = text.to_lowercase();
        text.split(|c: char| !c.is_alphanumeric()).find_map(|word| {
            // Meta's too, but opencode knows that only after 2.6.7
            if word == "muse" {
                return Some("llama");
            }
            FAMILIES.into_iter().find(|family| word.starts_with(family))
        })
    };
    // many makers use llama's format, so it says nothing
    find(name).or_else(|| find(arch).filter(|_| arch != "llama")).map(str::to_string)
}

impl<'a> Link<'a> {
    pub fn to(running: &'a State) -> Link<'a> {
        let State { alias, model, port, ctx, vision, family, .. } = running;
        Link { alias, display: model, port: *port, ctx: *ctx, vision: *vision, family: family.as_deref() }
    }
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
    // an entry in the other format would shadow this one
    take_out(&mut root);
    let Some(obj) = root.as_object_mut() else {
        bail!("the opencode config is not a JSON object");
    };
    obj.entry("$schema").or_insert(json!("https://opencode.ai/config.json"));
    let input: Vec<&str> = if link.vision { vec!["text", "image"] } else { vec!["text"] };
    let limit = json!({ "context": link.ctx, "output": (link.ctx / 4).clamp(1024, 16384) });
    let base_url = format!("http://127.0.0.1:{}/v1", link.port);
    let model_ref = format!("ember/{}", link.alias);
    let mut model = match format {
        Format::V2 => json!({
            "name": link.display,
            "capabilities": { "tools": true, "input": input, "output": ["text"] },
            "limit": limit,
        }),
        Format::V1 => json!({
            "name": link.display,
            "tool_call": true,
            "attachment": link.vision,
            "modalities": { "input": input, "output": ["text"] },
            "limit": limit,
        }),
    };
    if let Some(family) = link.family {
        model["family"] = json!(family);
    }
    match format {
        Format::V2 => {
            section(obj, "providers")?.insert(
                "ember".into(),
                json!({
                    "name": "ember (local)",
                    "package": "@opencode/ai/providers/openai-compatible",
                    "settings": { "baseURL": base_url },
                    "models": { link.alias: model },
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
                    "models": { link.alias: model },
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

/// Where opencode keeps providers and agents; which names it reads depends on its version.
const PLACES: [&str; 4] = ["providers", "provider", "agents", "agent"];

fn has_ember(root: &Value) -> bool {
    PLACES.iter().any(|place| root[place].get("ember").is_some())
}

/// Removes ember's provider and agent.
fn take_out(root: &mut Value) {
    let Some(obj) = root.as_object_mut() else { return };
    for place in PLACES {
        let Some(entries) = obj.get_mut(place).and_then(Value::as_object_mut) else { continue };
        if entries.remove("ember").is_some() && entries.is_empty() {
            obj.remove(place);
        }
    }
}

/// Take ember's entries out of an opencode config again.
pub fn unmerge(mut root: Value) -> Value {
    take_out(&mut root);
    if let Some(obj) = root.as_object_mut()
        && obj.get("default_agent") == Some(&json!("ember"))
    {
        obj.remove("default_agent");
    }
    root
}

/// How opencode may be installed: a real executable, or npm's .cmd wrapper on Windows.
pub fn launcher_names() -> &'static [&'static str] {
    if cfg!(windows) { &["opencode.exe", "opencode.cmd"] } else { &["opencode"] }
}

/// The command the desktop app brings along; it is not on PATH.
fn desktop_command() -> Option<PathBuf> {
    let programs = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs");
    Some(programs.join("OpenCode").join("resources").join("opencode-cli.exe"))
}

fn ask_opencode(args: &[&str]) -> Option<String> {
    launcher_names().iter().map(PathBuf::from).chain(desktop_command()).find_map(|name| {
        let out = crate::proc::command(name).args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

/// The installed opencode's config format. None: there is no opencode.
pub fn detect_format() -> Option<Format> {
    ask_opencode(&["--version"]).and_then(|v| format_of_version(&v)).or_else(|| format_of_folder(&default_dir()))
}

/// opencode left its config folder but cannot be asked, as with its desktop app: opencode 2 reads
/// the format of 1 too, so that one is right for both.
fn format_of_folder(dir: &Path) -> Option<Format> {
    dir.is_dir().then_some(Format::V1)
}

fn default_dir() -> PathBuf {
    paths::user_home().join(".config").join("opencode")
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
    ask_opencode(&["debug", "paths"]).and_then(|out| config_dir_from(&out)).unwrap_or_else(default_dir)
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

pub struct Written {
    pub path: PathBuf,
    /// False: everything was in place already and nothing was written.
    pub changed: bool,
}

/// Puts the running model into opencode, when there is an opencode. None: there is not.
pub fn link(running: &State) -> Result<Option<Written>> {
    let Some(format) = detect_format() else { return Ok(None) };
    write(&Change::Link { link: &Link::to(running), format, default: false }, None).map(Some)
}

/// Apply a change to the global opencode config.
pub fn write(change: &Change, dir: Option<PathBuf>) -> Result<Written> {
    let path = config_path(&dir.unwrap_or_else(config_dir));
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(why) => {
            return Err(why).with_context(|| format!("cannot read {}; it was left as it is", path.display()));
        }
    };
    let file = CstRootNode::parse(&text, &JSONC)
        .with_context(|| format!("{} is not valid JSON; fix it or move it away first", path.display()))?;
    let before = file.to_serde_value().unwrap_or_else(|| json!({}));
    let updated = match change {
        Change::Link { link, format, default } => {
            let mut v = merge(before.clone(), link, *format)?;
            if *default {
                v["default_agent"] = json!("ember");
            }
            v
        }
        Change::Remove => unmerge(before.clone()),
    };
    if updated == before {
        return Ok(Written { path, changed: false });
    }
    if let (Some(old), Some(new)) = (before.as_object(), updated.as_object()) {
        rewrite(&file.object_value_or_set(), old, new);
    }
    if file.to_serde_value().as_ref() != Some(&updated) {
        bail!("{} has an entry twice; remove one of them first", path.display());
    }
    // a file ember wrote before is not the user's own: it must not replace their backup
    let backup = path.with_added_extension("before-ember");
    if !text.is_empty() && !backup.exists() && !has_ember(&before) {
        std::fs::write(&backup, &text).with_context(|| format!("cannot back up {}", path.display()))?;
    }
    paths::save_text(&path, &file.to_string())?;
    Ok(Written { path, changed: true })
}

/// JSON as opencode reads it: with comments and trailing commas.
const JSONC: ParseOptions = ParseOptions {
    allow_comments: true,
    allow_trailing_commas: true,
    allow_loose_object_property_names: false,
    allow_missing_commas: false,
    allow_single_quoted_strings: false,
    allow_hexadecimal_numbers: false,
    allow_unary_plus_numbers: false,
    allow_bare_decimal_point_numbers: false,
    allow_non_finite_numbers: false,
    allow_extended_string_escapes: false,
};

/// Changes only what differs between `old`, which is what the file holds, and `new`: the comments and the
/// layout around everything else stay.
fn rewrite(file: &CstObject, old: &Map<String, Value>, new: &Map<String, Value>) {
    for key in old.keys().filter(|key| !new.contains_key(*key)) {
        if let Some(entry) = file.get(key) {
            entry.remove();
        }
    }
    for (key, value) in new {
        match (file.get(key), old.get(key)) {
            (Some(_), Some(was)) if was == value => {}
            (Some(entry), was) => match (entry.object_value(), was.and_then(Value::as_object), value.as_object()) {
                (Some(inner), Some(old), Some(new)) => rewrite(&inner, old, new),
                _ => entry.set_value(as_input(value)),
            },
            (None, _) => {
                file.append(key, as_input(value));
            }
        }
    }
}

fn as_input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(yes) => CstInputValue::Bool(*yes),
        Value::Number(number) => CstInputValue::Number(number.to_string()),
        Value::String(text) => CstInputValue::String(text.clone()),
        Value::Array(all) => CstInputValue::Array(all.iter().map(as_input).collect()),
        Value::Object(all) => CstInputValue::Object(all.iter().map(|(k, v)| (k.clone(), as_input(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: Link =
        Link { alias: "muse-q3", display: "Muse Q3", port: 9931, ctx: 32768, vision: true, family: None };

    #[test]
    fn opencode_is_told_the_family_whose_logo_it_shows() {
        let family = |name, arch| family(name, arch);
        assert_eq!(family("Muse-Glimmer-1.5-30B-Uncensored-IQ3_S", "muse-glimmer").as_deref(), Some("llama"));
        assert_eq!(family("Dolphin3.0-Qwen3-8B-Q4_K_M", "qwen3").as_deref(), Some("qwen"));
        assert_eq!(family("DeepSeek-R1-Distill-Llama-8B", "llama").as_deref(), Some("deepseek"));
        // a fine-tune that does not say what it was made from
        assert_eq!(family("Tiger-12B-v3", "gemma3").as_deref(), Some("gemma"));
        // many makers use llama's architecture
        assert_eq!(family("SmolLM2-135M-Instruct", "llama"), None);
        let link = Link { family: Some("llama"), ..LINK };
        let v2 = merge(json!({}), &link, Format::V2).unwrap();
        assert_eq!(v2["providers"]["ember"]["models"]["muse-q3"]["family"], "llama");
        let v1 = merge(json!({}), &link, Format::V1).unwrap();
        assert_eq!(v1["provider"]["ember"]["models"]["muse-q3"]["family"], "llama");
        let none = merge(json!({}), &LINK, Format::V1).unwrap();
        assert!(none["provider"]["ember"]["models"]["muse-q3"].get("family").is_none());
    }

    #[test]
    fn a_config_that_cannot_be_read_and_the_first_backup_are_left_alone() {
        let dir = std::env::temp_dir().join(format!("ember-opencode-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, backup) = (dir.join("opencode.json"), dir.join("opencode.json.before-ember"));
        let add = || write(&Change::Link { link: &LINK, format: Format::V1, default: false }, Some(dir.clone()));
        let latin1 = b"{ \"username\": \"Zo\xe9\" }";
        std::fs::write(&file, latin1).unwrap();
        assert!(add().is_err());
        assert_eq!(std::fs::read(&file).unwrap(), latin1);

        let own = "{ \"model\": \"a/b\" } // my notes";
        std::fs::write(&file, own).unwrap();
        add().unwrap();
        write(&Change::Remove, Some(dir.clone())).unwrap();
        add().unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), own);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// As the owner of a commented file sees it: only ember's own entries come and go.
    #[test]
    fn comments_and_layout_stay_when_ember_comes_and_goes() {
        let dir = std::env::temp_dir().join(format!("ember-opencode-comments-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("opencode.jsonc");
        let own = r#"{
  "$schema": "https://opencode.ai/config.json",
  // default model
  "model": "anthropic/claude", /* inline */
  "url": "http://x/y", "glob": "a/*b*/c", "q": "say \"hi\" // not a comment",
  "provider": {
    // from work
    "acme": { "name": "Acme" },
  },
  "list": [1, 2, ],
}
"#;
        std::fs::write(&file, own).unwrap();
        let link = |alias| {
            let link = Link { alias, ..LINK };
            write(&Change::Link { link: &link, format: Format::V1, default: true }, Some(dir.clone())).unwrap()
        };
        assert!(link("one").changed && !link("one").changed && link("two").changed);
        let linked = std::fs::read_to_string(&file).unwrap();
        for kept in ["// default model", "/* inline */", "// from work", "\"list\": [1, 2, ]", "// not a comment"] {
            assert!(linked.contains(kept), "{kept} is gone:\n{linked}");
        }
        assert!(linked.contains("\"model\": \"ember/two\"") && !linked.contains("ember/one"), "{linked}");
        write(&Change::Remove, Some(dir.clone())).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), own);
        assert_eq!(std::fs::read_to_string(dir.join("opencode.jsonc.before-ember")).unwrap(), own);

        // two entries of one name: which one counts is not ember's to say
        let twice = r#"{ "provider": { "a": {} }, "provider": { "b": {} } }"#;
        std::fs::write(&file, twice).unwrap();
        let add = Change::Link { link: &LINK, format: Format::V1, default: false };
        assert!(write(&add, Some(dir.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), twice);
        std::fs::remove_dir_all(&dir).unwrap();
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
    fn an_entry_in_the_other_format_is_replaced_and_the_default_agent_stays() {
        let mut old = merge(json!({}), &LINK, Format::V2).unwrap();
        old["default_agent"] = json!("ember");
        let new = merge(old, &Link { alias: "other", ..LINK }, Format::V1).unwrap();
        assert!(new.get("providers").is_none() && new.get("agents").is_none());
        assert_eq!(new["agent"]["ember"]["model"], "ember/other");
        assert_eq!(new["default_agent"], "ember");
    }

    #[test]
    fn linking_writes_once_and_keeps_the_users_own_backup() {
        let dir = std::env::temp_dir().join(format!("ember-opencode-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(format_of_folder(&dir), None, "no opencode here");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(format_of_folder(&dir), Some(Format::V1));
        std::fs::write(dir.join("opencode.json"), "{ \"model\": \"a/b\" } // mine").unwrap();
        let link = |alias| {
            let link = Link { alias, ..LINK };
            write(&Change::Link { link: &link, format: Format::V1, default: false }, Some(dir.clone())).unwrap()
        };
        let first = link("one");
        assert!(first.changed);
        assert!(!link("one").changed);
        assert!(link("two").changed);
        let backup = std::fs::read_to_string(dir.join("opencode.json.before-ember")).unwrap();
        assert!(backup.ends_with("// mine"), "{backup}");
        std::fs::remove_dir_all(&dir).unwrap();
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
