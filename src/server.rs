//! Building the llama-server command line, starting it detached, and stopping it for good.

use crate::engine::Caps;
use crate::events::Cancel;
use crate::fit;
use crate::paths::{self, Kind, ModelEntry, State};
use crate::{flyx, gguf};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Spec {
    /// no speculative decoding
    None,
    /// guesses repeated text from the conversation itself; needs no extra model or memory
    Ngram,
    /// draft model on the GPU
    Draft,
    /// draft model on the CPU
    DraftCpu,
    /// the drafter that is inside the model's own file
    #[value(name = "builtin")]
    #[serde(rename = "builtin")]
    BuiltIn,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Vision {
    /// no image input
    Off,
    /// image projector in system RAM (costs no GPU memory)
    Cpu,
    /// image projector on the GPU
    Gpu,
}

impl Spec {
    /// It guesses with a drafter that has a file of its own.
    pub fn uses_drafter_file(self) -> bool {
        matches!(self, Spec::Draft | Spec::DraftCpu)
    }
}

/// One way of running a model: what ember measures and remembers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub ctx: u32,
    /// KV cache type: f16 (full precision), `q8_0`, `q4_0` ...
    pub kv: String,
    pub spec: Spec,
    pub vision: Vision,
}

impl Settings {
    pub fn label(&self) -> String {
        let spec = match self.spec {
            Spec::None => "",
            Spec::Ngram => " +ngram",
            Spec::Draft => " +draft",
            Spec::DraftCpu => " +draft(cpu)",
            Spec::BuiltIn => " +built-in draft",
        };
        // FLYX chooses that by itself
        let kv = if self.kv == "auto" { String::new() } else { format!(" kv {}", self.kv) };
        format!("ctx {}{kv}{spec}", self.ctx)
    }
}

/// The most context ember takes by itself: more is rarely used and only fills the card.
pub const AUTO_CTX_MAX: u32 = 131_072;

/// Has the engine take as much context as the card has room for, `-c` becoming the least it may
/// take. False when this engine cannot, and the arguments are as they were.
pub fn grow_context(args: &mut Vec<String>, caps: &Caps, model: &gguf::Meta) -> bool {
    let Some(at) = args.iter().position(|a| a == "-c").filter(|_| caps.has("--fit-ctx")) else { return false };
    let Some(train) = model.ctx_train() else { return false };
    args[at] = "--fit-ctx".into();
    if train > AUTO_CTX_MAX {
        // the engine goes up to what the model says it was made for
        args.extend(["--override-kv".into(), format!("{}.context_length=int:{AUTO_CTX_MAX}", model.arch())]);
    }
    true
}

/// The context ember gives by itself to a model of experts that is bigger than the card. More would
/// push out experts: 64K costs `Qwen3.8-35B-A3B` a tenth of its speed.
pub const SHARED_CTX: u32 = 65_536;

/// How a model of experts that is bigger than the card is run. Measured with `Qwen3.8-35B-A3B` as
/// `IQ2_M` on an RTX 4060 Ti with 9 GB free, at 64K of context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Experts {
    /// Nothing special: it is no such model, or it fits.
    Plain,
    /// The experts that the card has no room for are computed in normal RAM: 61 tok/s.
    Split,
    /// All experts are in normal RAM and the card keeps copies of the busy ones: 79 tok/s, and long
    /// prompts are read three times as fast. Without RAM for all of them it is slower than `Split`.
    Cached,
}

impl Experts {
    /// `room` is `None` when the memory of the card is not known.
    pub fn pick(caps: &Caps, meta: &gguf::Meta, size: u64, room: Option<&fit::Room>) -> Experts {
        let shared = |room: &&fit::Room| fit::alone(size, meta.has_experts(), room) == fit::Fit::Shared;
        let Some(room) = room.filter(shared) else { return Experts::Plain };
        // the copies were only measured on an NVIDIA card
        if caps.cuda && caps.has("--moe-cache-fit") && room.holds_all(size) { Experts::Cached } else { Experts::Split }
    }

    /// What to try when the engine would not start this way.
    pub fn simpler(self, caps: &Caps) -> Option<Experts> {
        match self {
            Experts::Cached => Some(Experts::Split),
            Experts::Split if caps.has("--load-mode") => Some(Experts::Plain),
            Experts::Plain | Experts::Split => None,
        }
    }

    fn args(self, caps: &Caps) -> &'static [&'static str] {
        match self {
            // read into memory the card can reach, not left in the file: steadier
            Experts::Split if caps.has("--load-mode") => &["--load-mode", "none"],
            Experts::Plain | Experts::Split => &[],
            // the engine would keep up to 8 GB of old prompts beside the experts
            Experts::Cached if caps.has("--cache-ram") => &["--moe-cache-fit", "--cache-ram", "2048"],
            Experts::Cached => &["--moe-cache-fit"],
        }
    }
}

/// A drafter guesses new text; repeats of what is already in the chat, as when code is edited, are
/// guessed better, and for free, by looking them up. An engine that can does both. Muse `IQ3_S` on an
/// RTX 4060 Ti: 350 tok/s instead of 185 on a file printed again with a change, 50 on new text.
fn with_repeats(caps: &Caps, drafter: &str) -> String {
    let both = caps.has("ngram-mod") && caps.contains("comma-separated list of types of speculative");
    if both { format!("{drafter},ngram-mod") } else { drafter.into() }
}

/// llama.cpp maps the model's file into memory. On Windows it cannot let go of the parts that went to the card
/// (`unmap_fragment` does nothing there), so the whole file would stay in normal RAM beside them. Not for a model
/// with a word table: that is only left on the disk when the file is mapped.
fn keeps_the_file(windows: bool, caps: &Caps, meta: impl FnOnce() -> Option<Arc<gguf::Meta>>) -> bool {
    windows && caps.has("--load-mode") && meta().is_some_and(|meta| !meta.has_table())
}

pub fn build_args(
    caps: &Caps,
    model: &ModelEntry,
    s: &Settings,
    port: u16,
    alias: &str,
    safety_mib: u64,
    experts: Experts,
) -> Result<Vec<String>> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| a.extend(items.iter().map(std::string::ToString::to_string));
    let path = |p: &Path| p.to_string_lossy().into_owned();

    push(&["-m", &path(&model.path), "--host", "127.0.0.1", "--port", &port.to_string()]);
    push(&["--alias", alias, "-c", &s.ctx.to_string(), "-np", "1"]);
    if caps.has("--jinja") {
        push(&["--jinja"]);
    }
    if caps.has("--log-verbosity") {
        // level 4 is where the engine reports how many layers went to the GPU
        push(&["-lv", "4"]);
    }
    if caps.has("--flash-attn") {
        // older builds take the flag alone, newer ones want a value
        if caps.contains("--flash-attn [") { push(&["-fa", "on"]) } else { push(&["-fa"]) }
    }
    if s.kv != "f16" {
        push(&["-ctk", &s.kv, "-ctv", &s.kv]);
    }
    if caps.has("--fit") {
        // llama.cpp keeps every layer on the GPU when it fits and moves the rest to the CPU
        // when it does not, always leaving `safety_mib` free
        push(&["--fit", "on", "--fit-target", &safety_mib.to_string()]);
    } else {
        push(&["-ngl", "99"]);
    }

    if s.vision != Vision::Off {
        let proj = model.mmproj.as_ref().ok_or_else(|| {
            anyhow!("{} has no image projector; add one with `ember add <model> --mmproj <file>`", model.name)
        })?;
        push(&["--mmproj", &path(proj)]);
        if s.vision == Vision::Cpu && caps.has("--no-mmproj-offload") {
            push(&["--no-mmproj-offload"]);
        }
    }

    match s.spec {
        Spec::None => {}
        Spec::Ngram => {
            if !caps.has("ngram-mod") {
                bail!("this engine has no ngram-mod speculative decoding");
            }
            push(&["--spec-type", "ngram-mod"]);
        }
        Spec::BuiltIn => {
            if !caps.has("draft-mtp") {
                bail!("this engine cannot use the drafter inside a model; update it");
            }
            push(&["--spec-type", &with_repeats(caps, "draft-mtp")]);
        }
        Spec::Draft | Spec::DraftCpu => {
            let draft = model.draft.as_ref().ok_or_else(|| {
                anyhow!("{} has no draft model; add one with `ember add <model> --draft <file>`", model.name)
            })?;
            push(&["-md", &path(draft)]);
            // what the file says it is, and its name for the heads that share an architecture
            let arch = gguf::read(draft).map_or_default(|meta| meta.arch().to_string());
            let name = draft.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            let file = format!("{arch} {name}");
            let head = [("eagle3", "draft-eagle3"), ("mtp-", "draft-mtp")];
            if let Some((_, ty)) = head.iter().find(|(part, ty)| file.contains(part) && caps.has(ty)) {
                push(&["--spec-type", &with_repeats(caps, ty)]);
            } else if file.contains("dflash") || file.contains("dspark") {
                // `draft-dflash` runs every DFlash-family draft with the driver its head needs
                let ty = ["draft-dflash", "draft-dflash2"].into_iter().find(|t| caps.has(t));
                let ty = ty.ok_or_else(|| anyhow!("this engine cannot run DFlash draft models; update it"))?;
                push(&["--spec-type", &with_repeats(caps, ty)]);
                if caps.has("--spec-draft-n-max") {
                    push(&["--spec-draft-n-max", "15"]);
                }
            } else if caps.has("draft-simple") {
                push(&["--spec-type", &with_repeats(caps, "draft-simple")]);
            }
            if caps.has("--spec-draft-n-ubatch") {
                // half the usual working memory, at the same speed: Muse `IQ3_S` with its drafter gets
                // 52K of context instead of 35K on a 16 GB card
                push(&["--spec-draft-n-ubatch", "256"]);
            }
            if s.spec == Spec::DraftCpu {
                push(&[if caps.has("--spec-draft-ngl") { "--spec-draft-ngl" } else { "-ngld" }, "0"]);
            }
        }
    }
    push(experts.args(caps));
    if experts == Experts::Plain && keeps_the_file(cfg!(windows), caps, || gguf::read(&model.path).ok()) {
        push(&["--load-mode", "none"]);
    }
    a.extend(model.extra_args.iter().cloned());
    Ok(a)
}

/// Start an engine. `alone`: it keeps running after ember exits; otherwise Ctrl+C in the terminal
/// ends it together with ember. It never opens a window of its own.
pub fn spawn(
    server: &Path,
    args: &[String],
    env: &[(&str, OsString)],
    log: &Path,
    gpu_index: u32,
    alone: bool,
) -> Result<Child> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    State::forget_stopped();
    let out = std::fs::File::create(log).with_context(|| format!("cannot write {}", log.display()))?;
    let dir = server.parent().unwrap_or(Path::new("."));
    let shares_terminal = !alone && crate::proc::has_terminal();
    let mut cmd = if shares_terminal { crate::proc::interactive(server) } else { crate::proc::command(server) };
    cmd.args(args).envs(env.iter().cloned()).current_dir(dir).stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
    if gpu_index > 0 {
        // the card whose memory ember reads, numbered the way nvidia-smi does
        cmd.env("CUDA_DEVICE_ORDER", "PCI_BUS_ID").env("CUDA_VISIBLE_DEVICES", gpu_index.to_string());
    }
    #[cfg(windows)]
    if alone {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        keep_own_output_private();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        if alone {
            cmd.process_group(0);
        }
        let mut libs = std::ffi::OsString::from(dir);
        if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
            libs.push(":");
            libs.push(old);
        }
        cmd.env("LD_LIBRARY_PATH", libs);
    }
    cmd.spawn().with_context(|| format!("cannot start {}", server.display()))
}

/// Windows hands a new process every inheritable handle of its parent, ember's own terminal or
/// pipe included. The engine outlives ember, so a program reading ember's output would wait for
/// the engine to exit. Taking the inherit flag off ember's own three handles prevents that; the
/// engine still gets the log file, which `Command` passes on its own.
#[cfg(windows)]
fn keep_own_output_private() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    let own = [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()];
    for handle in own {
        // SAFETY: the handles belong to this process and stay open; a null or invalid one makes
        // the call fail, which changes nothing.
        unsafe {
            SetHandleInformation(handle.cast(), HANDLE_FLAG_INHERIT, 0);
        }
    }
}

/// All an engine wrote so far. Its log is not always clean text.
pub fn log_text(log: &Path) -> String {
    std::fs::read(log).map_or_default(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The last `bytes` of a log, which grows with every answer.
fn log_end(log: &Path, bytes: u64) -> Option<String> {
    let mut file = std::fs::File::open(log).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(bytes);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut end = Vec::new();
    file.take(bytes).read_to_end(&mut end).ok()?;
    Some(String::from_utf8_lossy(&end).into_owned())
}

pub fn log_tail(log: &Path, lines: usize) -> String {
    let text = log_end(log, lines as u64 * 4096).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn healthy(port: u16) -> bool {
    crate::http::local_agent(3)
        .get(&format!("http://127.0.0.1:{port}/health"))
        .call()
        .is_ok_and(|r| r.status().as_u16() == 200)
}

/// Wait until the model is loaded and the server answers, or explain why it did not.
/// Cancelling stops the engine and ends the wait with an error that says so.
pub fn wait_ready(child: &mut Child, port: u16, log: &Path, timeout: Duration, cancel: &Cancel) -> Result<()> {
    let start = Instant::now();
    loop {
        if cancel.is_cancelled() {
            child.kill().ok();
            child.wait().ok();
            bail!("loading was cancelled");
        }
        if let Some(status) = child.try_wait()? {
            bail!(
                "the engine stopped while loading ({status}). Last lines of {}:\n{}",
                log.display(),
                log_tail(log, 25)
            );
        }
        if healthy(port) {
            return Ok(());
        }
        if start.elapsed() > timeout {
            child.kill().ok();
            child.wait().ok();
            bail!("the model did not finish loading within {} s; see {}", timeout.as_secs(), log.display());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// An engine that ended because somebody stopped it, from another window or terminal, did not fail:
/// nothing else is to be tried.
pub fn heed_a_stop(pid: u32, cancel: &Cancel) {
    if !cancel.is_cancelled() && State::was_stopped(pid) {
        cancel.stop_from_elsewhere();
    }
}

/// Collects the engine's exit status whenever it ends. While the window is open the engine is its
/// child, and on Linux a dead child nobody waits for still counts as a process: Stop would wait
/// for it until it gives up.
pub fn reap(mut child: Child) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        child.wait().ok();
    })
}

/// What the running engine says about its one conversation slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Live {
    /// Context size in tokens.
    pub ctx: u32,
    /// Tokens of it in use: the prompt plus what has been written.
    pub used: u32,
    /// Tokens written in the current answer.
    pub decoded: u32,
    /// An answer is being written.
    pub busy: bool,
    /// What the engine keeps of the chat in normal RAM (MiB), as far as it says so. It grows with the chat.
    pub host_mib: u64,
}

/// What an engine keeps in normal RAM on purpose now (MiB): what it did when it had loaded, and what the chat grew by.
pub fn on_purpose(engine: &State, live: Option<&Live>) -> u64 {
    engine.host_mib + live.map_or(0, |live| live.host_mib.saturating_sub(engine.chat_host_mib))
}

/// A count in an engine's answer; 0 when it is not there.
pub fn count(v: &Value) -> u32 {
    u32::try_from(v.as_u64().unwrap_or(0)).unwrap_or(u32::MAX)
}

/// Reads slot 0 of the engine's `/slots` answer.
pub fn parse_slots(v: &Value) -> Option<Live> {
    let slot = v.as_array()?.first()?;
    // one entry per sampled sequence in current builds, a plain object in older ones
    let next = &slot["next_token"];
    let decoded = count(&next.get(0).unwrap_or(next)["n_decoded"]);
    Some(Live {
        ctx: u32::try_from(slot["n_ctx"].as_u64()?).ok()?,
        used: count(&slot["n_prompt_tokens"]).saturating_add(decoded),
        decoded,
        busy: slot["is_processing"].as_bool().unwrap_or(false),
        host_mib: 0,
    })
}
/// Asks the running engine what it does now, and how fast its last answer was. Nothing when it does not
/// answer in 2 s or says something else.
pub fn now(engine: &State) -> (Option<Live>, Option<f64>) {
    match engine.kind {
        Kind::Llama => {
            (crate::http::local_json(engine.port, "/slots").as_ref().and_then(parse_slots), last_speed(&engine.log))
        }
        Kind::Flyx => {
            flyx::status(engine.port).map_or((None, None), |page| (flyx::live(&page), flyx::last_speed(&page)))
        }
    }
}
/// Turns successive `Live` samples into tokens per second.
#[derive(Default)]
pub struct SpeedMeter {
    /// When the last busy sample was taken and how many tokens the answer had then.
    last: Option<(Instant, u32)>,
    speed: Option<f64>,
}

impl SpeedMeter {
    /// The speed of the current answer, or of the last one while the engine is idle.
    pub fn feed(&mut self, at: Instant, live: &Live) -> Option<f64> {
        if !live.busy {
            self.last = None;
            return self.speed;
        }
        if let Some((then, before)) = self.last
            && live.decoded > before
        {
            let secs = at.saturating_duration_since(then).as_secs_f64();
            if secs > 0.0 {
                self.speed = Some(f64::from(live.decoded - before) / secs);
            }
        }
        // no new token (the prompt is still being read) or a new answer: only a new starting point
        self.last = Some((at, live.decoded));
        self.speed
    }
}

/// The speed of the last finished answer, from the engine log's own timing lines.
pub fn parse_last_speed(log_text: &str) -> Option<f64> {
    let line = log_text.lines().rev().find(|l| l.contains(" eval time =") && !l.contains("prompt eval time"))?;
    line.strip_suffix(" tokens per second)")?.rsplit([' ', ',']).next()?.parse().ok()
}

/// The last finished answer's speed, read from the end of the log.
pub fn last_speed(log: &Path) -> Option<f64> {
    parse_last_speed(&log_end(log, 64 * 1024)?)
}

/// "offloaded 53/53 layers to GPU" from the engine log, when it prints it. The first such line
/// is the model's; a draft model loaded after it prints its own.
pub fn parse_offload(log_text: &str) -> Option<(u32, u32)> {
    let line = log_text.lines().find(|l| l.contains("offloaded ") && l.contains(" layers"))?;
    let rest = &line[line.find("offloaded ")? + 10..];
    let (a, b) = rest.split_whitespace().next()?.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// One chat request to the running model.
pub fn chat(port: u16, body: &Value, timeout_secs: u64) -> Result<Value> {
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let mut resp = crate::http::local_agent(timeout_secs)
        .post(&url)
        .send_json(body)
        .context("the model server did not answer (it may have crashed)")?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(64 << 20).read_to_string()?;
    if status != 200 {
        bail!("the model server answered HTTP {status}: {}", text.chars().take(400).collect::<String>());
    }
    serde_json::from_str(&text).context("the model server returned something that is not JSON")
}

fn system_with(pids: Option<&[Pid]>) -> Result<System> {
    let mut sys = System::new().map_err(|e| anyhow!("cannot list processes: {e}"))?;
    match pids {
        Some(p) => sys.refresh_processes(ProcessesToUpdate::Some(p), true),
        None => sys.refresh_processes(ProcessesToUpdate::All, true),
    };
    Ok(sys)
}

fn is_server(exe: Option<&Path>) -> bool {
    exe.and_then(|p| p.file_stem()).is_some_and(|n| {
        let n = n.to_string_lossy();
        [Kind::Llama, Kind::Flyx].iter().any(|kind| n.eq_ignore_ascii_case(kind.program()))
    })
}

/// When a process started, in seconds since 1970. With its number this names one process for good.
pub fn born(pid: u32) -> Option<u64> {
    let pid = Pid::from_u32(pid);
    system_with(Some(&[pid])).ok()?.process(pid).map(sysinfo::Process::start_time)
}

/// Whether `proc` is the engine ember recorded, and not a later process with its number. An engine
/// the user added can have any file name, so its start time decides. None: that cannot be told.
fn is_recorded(proc: &sysinfo::Process, state: &State) -> Option<bool> {
    match state.born {
        Some(born) => Some(proc.start_time().abs_diff(born) <= 2),
        None => proc.exe().map(|exe| is_server(Some(exe))),
    }
}

/// The recorded server, if its process is still alive.
pub fn running() -> Option<State> {
    let state = State::load().ok()??;
    let pid = Pid::from_u32(state.pid);
    let alive = match system_with(Some(&[pid])) {
        // a process whose program cannot be read only counts if the server answers on its port
        Ok(sys) => sys.process(pid).is_some_and(|p| is_recorded(p, &state).unwrap_or_else(|| healthy(state.port))),
        Err(_) => healthy(state.port),
    };
    if !alive {
        State::clear();
        return None;
    }
    Some(state)
}

/// Stop the engine ember started, and those of its own engines a crash left behind. A server
/// the user runs from an engine that was only added is not touched. Returns their PIDs.
pub fn stop_all() -> Result<Vec<u32>> {
    let folder = paths::engines_dir();
    let recorded = State::load().ok().flatten();
    let sys = system_with(None)?;
    let to_end = |(pid, proc): &(&Pid, &sysinfo::Process)| {
        // threads show up as processes on Linux; only act on real ones
        if proc.thread_kind().is_some() {
            return false;
        }
        let exe = proc.exe();
        let ours = is_server(exe) && exe.is_some_and(|e| e.starts_with(&folder));
        ours || recorded.as_ref().is_some_and(|s| s.pid == pid.as_u32() && is_recorded(proc, s) != Some(false))
    };
    let engines: Vec<_> = sys.processes().iter().filter(to_end).collect();
    let pids: Vec<Pid> = engines.iter().map(|(pid, _)| **pid).collect();
    let killed: Vec<u32> = pids.iter().map(|pid| pid.as_u32()).collect();
    if !killed.is_empty() {
        State::note_stopped(&killed);
    }
    for (_, proc) in engines {
        #[cfg(unix)]
        proc.kill_with(sysinfo::Signal::Term);
        #[cfg(not(unix))]
        proc.kill();
    }
    let start = Instant::now();
    while !pids.is_empty() {
        std::thread::sleep(Duration::from_millis(150));
        let sys = system_with(Some(&pids))?;
        let left: Vec<_> = pids.iter().filter_map(|p| sys.process(*p)).collect();
        if left.is_empty() {
            break;
        }
        if start.elapsed() > Duration::from_secs(5) {
            for p in &left {
                p.kill();
            }
        }
        if start.elapsed() > Duration::from_secs(20) {
            break;
        }
    }
    State::clear();
    Ok(killed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "--jinja, --no-jinja\n-lv, --verbosity, --log-verbosity N\n-fa, --flash-attn [on|off|auto]\n-fit, --fit [on|off]\n-fitt, --fit-target MiB\n\
        --mmproj-offload, --no-mmproj-offload\n--spec-type none,draft-simple,draft-dflash,draft-dflash2,ngram-mod\n\
        --spec-draft-n-max N\n--spec-draft-ngl, -ngld, --gpu-layers-draft N\n";

    fn model() -> ModelEntry {
        ModelEntry {
            name: "m".into(),
            path: "/m/model.gguf".into(),
            mmproj: Some("/m/mmproj-model-F16.gguf".into()),
            draft: Some("/m/dflash-model-Q4_0.gguf".into()),
            ..Default::default()
        }
    }

    fn args(caps: &Caps, s: &Settings) -> String {
        build_args(caps, &model(), s, 9931, "m", 512, Experts::Plain).unwrap().join(" ")
    }

    #[test]
    #[cfg(unix)]
    fn an_added_engine_is_stopped_whatever_its_file_is_called() {
        let home = std::env::temp_dir().join(format!("ember-added-engine-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        let child = crate::proc::command("sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        let state = |born| State {
            kind: Kind::Llama,
            pid,
            born,
            port: 1,
            model: "m".into(),
            alias: "m".into(),
            engine: "mine".into(),
            ctx: 1,
            label: String::new(),
            drafter: false,
            vision: false,
            family: None,
            started_unix: 0,
            log: "log".into(),
            own_mib: None,
            report: None,
            host_mib: 0,
            chat_host_mib: 0,
            ram_mib: 0,
            shares_ram: false,
        };
        state(Some(1)).save().unwrap();
        assert!(running().is_none(), "a later process with the same number");
        assert_eq!(stop_all().unwrap(), [0u32; 0]);
        state(born(pid)).save().unwrap();
        assert_eq!(running().map(|s| s.pid), Some(pid));
        let waiting = reap(child);
        assert!(!State::was_stopped(pid));
        assert_eq!(stop_all().unwrap(), [pid]);
        let (cancel, own) = (Cancel::default(), Cancel::default());
        heed_a_stop(pid + 1, &cancel);
        assert!(!cancel.is_cancelled(), "another engine");
        heed_a_stop(pid, &cancel);
        assert!(cancel.stopped_elsewhere() && cancel.is_cancelled() && !cancel.cancelled_here());
        own.cancel();
        heed_a_stop(pid, &own);
        assert!(own.cancelled_here(), "the window's own Stop");
        State::forget_stopped();
        assert!(!State::was_stopped(pid));
        waiting.join().unwrap();
        std::fs::remove_dir_all(home).unwrap();
        paths::test_home::set(None);
    }

    #[test]
    #[cfg(unix)]
    fn a_reaped_child_leaves_the_process_list_once_it_is_killed() {
        let child = crate::proc::command("sleep").arg("60").spawn().unwrap();
        let pid = Pid::from_u32(child.id());
        let listed = || system_with(Some(&[pid])).unwrap().process(pid).is_some();
        let waiting = reap(child);
        system_with(Some(&[pid])).unwrap().process(pid).unwrap().kill();
        waiting.join().unwrap();
        assert!(!listed());
    }

    #[test]
    fn a_drafter_and_repeats_work_together_where_the_engine_can() {
        let s = Settings { ctx: 32768, kv: "f16".into(), spec: Spec::Draft, vision: Vision::Off };
        let caps = Caps::from_help(format!(
            "{HELP}  comma-separated list of types of speculative decoding to use\n--spec-draft-n-ubatch N\n"
        ));
        assert!(args(&caps, &s).contains("--spec-type draft-dflash,ngram-mod "));
        assert!(args(&caps, &s).contains("--spec-draft-n-ubatch 256"));
    }

    #[test]
    fn on_windows_the_model_file_does_not_stay_in_normal_ram() {
        let caps = Caps::from_help("-lm, --load-mode MODE\n");
        let plain = || Some(Arc::new(gguf::Meta::default()));
        assert!(keeps_the_file(true, &caps, plain));
        assert!(!keeps_the_file(false, &caps, plain), "Linux and macOS let go of it");
        assert!(!keeps_the_file(true, &Caps::default(), plain), "an older engine");
        let mut table = gguf::Meta::default();
        table.kv.insert("general.architecture".into(), gguf::Value::Str("qwen4exp".into()));
        table.kv.insert("qwen4exp.ple.layers".into(), gguf::Value::Array(1));
        assert!(!keeps_the_file(true, &caps, || Some(Arc::new(table))), "11 GB would go to normal RAM");
    }

    #[test]
    fn the_drafter_inside_a_model_needs_no_file() {
        let s = Settings { ctx: 32768, kv: "f16".into(), spec: Spec::BuiltIn, vision: Vision::Off };
        let old = Caps::from_help(HELP);
        assert!(build_args(&old, &model(), &s, 9931, "m", 512, Experts::Plain).is_err(), "an older engine");
        let new = args(&Caps::from_help(format!("{HELP}  draft-mtp\n")), &s);
        assert!(new.contains("--spec-type draft-mtp") && !new.contains("-md "), "{new}");
        assert_eq!(serde_json::to_string(&Spec::BuiltIn).unwrap(), "\"builtin\"");
    }

    #[test]
    fn a_model_of_experts_uses_the_ram_there_is() {
        let caps = Caps::from_help("--moe-cache-fit\n--cache-ram N\n-lm, --load-mode MODE\n");
        let cuda = Caps { cuda: true, ..caps.clone() };
        let mut meta = gguf::Meta::default();
        meta.kv.insert("general.architecture".into(), gguf::Value::Str("m".into()));
        let size = 21_713_462_944;
        let pick = |caps: &Caps, meta: &gguf::Meta, size: u64, ram_gb: u64| {
            Experts::pick(caps, meta, size, Some(&fit::Room { card: 15_458, keep: 512, ram: ram_gb << 10, beyond: 0 }))
        };
        assert_eq!(pick(&cuda, &meta, size, 32), Experts::Plain, "no experts");
        meta.kv.insert("m.expert_count".into(), gguf::Value::Int(256));
        assert_eq!(pick(&cuda, &meta, size, 32), Experts::Cached);
        assert_eq!(pick(&cuda, &meta, size, 16), Experts::Split);
        assert_eq!(pick(&caps, &meta, size, 32), Experts::Split, "not an NVIDIA card");
        assert_eq!(pick(&Caps { cuda: true, ..Caps::default() }, &meta, size, 32), Experts::Split, "an older engine");
        assert_eq!(pick(&cuda, &meta, size / 2, 32), Experts::Plain, "it fits");
        assert_eq!(Experts::pick(&cuda, &meta, size, None), Experts::Plain, "a card nothing is known about");
        assert_eq!(Experts::Cached.args(&caps), ["--moe-cache-fit", "--cache-ram", "2048"]);
        assert_eq!(Experts::Split.args(&caps), ["--load-mode", "none"]);
        assert_eq!(Experts::Cached.simpler(&caps), Some(Experts::Split));
        assert_eq!(Experts::Split.simpler(&caps), Some(Experts::Plain));
        assert_eq!(Experts::Split.simpler(&Caps::default()), None, "it would start the same way again");
    }

    #[test]
    fn a_drafter_is_known_by_its_header_whatever_its_name() {
        let file = std::env::temp_dir().join(format!("ember-draft-{}.gguf", std::process::id()));
        std::fs::write(&file, crate::gguf::tests::sample("dflash", 4096)).unwrap();
        let s = Settings { ctx: 8192, kv: "f16".into(), spec: Spec::Draft, vision: Vision::Off };
        let with = ModelEntry { draft: Some(file.clone()), ..model() };
        let line = build_args(&Caps::from_help(HELP), &with, &s, 1, "m", 0, Experts::Plain).unwrap().join(" ");
        std::fs::remove_file(&file).ok();
        assert!(line.contains("--spec-type draft-dflash"), "{line}");
    }

    #[test]
    fn full_command_line_for_a_current_engine() {
        let s = Settings { ctx: 32768, kv: "q8_0".into(), spec: Spec::DraftCpu, vision: Vision::Cpu };
        assert_eq!(
            args(&Caps::from_help(HELP), &s),
            "-m /m/model.gguf --host 127.0.0.1 --port 9931 --alias m -c 32768 -np 1 --jinja -lv 4 -fa on -ctk q8_0 -ctv q8_0 \
             --fit on --fit-target 512 --mmproj /m/mmproj-model-F16.gguf --no-mmproj-offload -md /m/dflash-model-Q4_0.gguf \
             --spec-type draft-dflash --spec-draft-n-max 15 --spec-draft-ngl 0"
        );
    }

    #[test]
    fn old_engine_gets_only_flags_it_knows() {
        let s = Settings { ctx: 8192, kv: "f16".into(), spec: Spec::None, vision: Vision::Off };
        let old = Caps::from_help("-fa, --flash-attn\n-ngl N\n");
        assert_eq!(args(&old, &s), "-m /m/model.gguf --host 127.0.0.1 --port 9931 --alias m -c 8192 -np 1 -fa -ngl 99");
    }

    #[test]
    fn asking_for_what_is_missing_is_an_error() {
        let caps = Caps::from_help(HELP);
        let mut bare = model();
        bare.mmproj = None;
        bare.draft = None;
        let s = |spec, vision| Settings { ctx: 8192, kv: "f16".into(), spec, vision };
        assert!(build_args(&caps, &bare, &s(Spec::None, Vision::Cpu), 1, "m", 0, Experts::Plain).is_err());
        assert!(build_args(&caps, &bare, &s(Spec::Draft, Vision::Off), 1, "m", 0, Experts::Plain).is_err());
        assert!(
            build_args(&Caps::default(), &model(), &s(Spec::Ngram, Vision::Off), 1, "m", 0, Experts::Plain).is_err()
        );
        assert!(
            build_args(&Caps::default(), &model(), &s(Spec::Draft, Vision::Off), 1, "m", 0, Experts::Plain).is_err()
        );
    }

    #[test]
    fn the_context_grows_up_to_a_limit_when_the_engine_can_do_it() {
        let s = Settings { ctx: 16384, kv: "f16".into(), spec: Spec::None, vision: Vision::Off };
        let able = Caps::from_help(format!("{HELP}-fitc, --fit-ctx N\n"));
        let meta = |train| gguf::parse(std::io::Cursor::new(gguf::tests::sample("muse", train))).unwrap();
        let fixed = build_args(&able, &model(), &s, 1, "m", 512, Experts::Plain).unwrap();
        let grown = |caps: &Caps, train| {
            let mut args = fixed.clone();
            (grow_context(&mut args, caps, &meta(train)), args.join(" "))
        };
        let (done, args) = grown(&able, 1 << 20);
        assert!(done && args.contains("--fit-ctx 16384") && !args.contains(" -c "), "{args}");
        assert!(args.ends_with("--override-kv muse.context_length=int:131072"), "{args}");
        assert!(!grown(&able, 32768).1.contains("--override-kv"), "the model's own limit is lower");
        assert_eq!(grown(&Caps::from_help(HELP), 1 << 20), (false, fixed.join(" ")));
    }

    #[test]
    fn a_path_with_spaces_and_accents_stays_one_argument() {
        let mut m = model();
        m.path = "C:/Users/Zoé/My Models/x.gguf".into();
        let s = Settings { ctx: 8192, kv: "f16".into(), spec: Spec::None, vision: Vision::Off };
        let a = build_args(&Caps::from_help(HELP), &m, &s, 9931, "m", 512, Experts::Plain).unwrap();
        assert_eq!(a[0..2], ["-m", "C:/Users/Zoé/My Models/x.gguf"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_cancelled_wait_kills_the_engine_and_says_so() {
        // a stand-in engine that never answers on the port
        let mut child = crate::proc::command("sleep").arg("60").spawn().unwrap();
        let cancel = Cancel::default();
        cancel.cancel();
        let err =
            wait_ready(&mut child, 1, Path::new("/nonexistent.log"), Duration::from_secs(30), &cancel).unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");
        assert!(child.try_wait().unwrap().is_some(), "the engine process is gone");
    }

    fn sample(busy: bool, decoded: u32) -> Live {
        Live { ctx: 16384, used: 217 + decoded, decoded, busy, host_mib: 0 }
    }

    #[test]
    fn reads_context_use_from_a_real_slots_answer() {
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/slots.json")).unwrap();
        assert_eq!(parse_slots(&fixture), Some(Live { ctx: 16384, used: 217, decoded: 0, busy: false, host_mib: 0 }));
    }

    #[test]
    fn a_busy_slot_counts_the_tokens_it_has_written() {
        let v = serde_json::json!([{"n_ctx": 8192, "is_processing": true, "n_prompt_tokens": 100,
            "next_token": [{"n_decoded": 40}]}]);
        assert_eq!(parse_slots(&v), Some(Live { ctx: 8192, used: 140, decoded: 40, busy: true, host_mib: 0 }));
    }

    #[test]
    fn slots_that_are_not_a_list_give_nothing() {
        assert_eq!(parse_slots(&serde_json::json!({"error": "x"})), None);
        assert_eq!(parse_slots(&serde_json::json!([])), None);
    }

    #[test]
    fn the_last_answers_speed_is_read_from_the_log() {
        let log = "I slot print_timing: id  0 | task 1 | prompt eval time =     543.19 ms /   158 tokens (    3.44 ms per token,   290.88 tokens per second)
I slot print_timing: id  0 | task 1 |        eval time =     986.93 ms /    40 tokens (   25.31 ms per token,    39.52 tokens per second)
I srv  update_slots: all slots are idle";
        assert_eq!(parse_last_speed(log), Some(39.52));
        assert_eq!(parse_last_speed(log.lines().next().unwrap()), None, "reading the prompt is not writing");
        assert_eq!(parse_last_speed(""), None);
    }

    #[test]
    fn speed_comes_from_tokens_between_two_busy_samples_and_is_kept_when_idle() {
        let mut m = SpeedMeter::default();
        let t = Instant::now();
        assert_eq!(m.feed(t, &sample(true, 0)), None);
        assert_eq!(m.feed(t + Duration::from_secs(2), &sample(true, 80)), Some(40.0));
        assert_eq!(m.feed(t + Duration::from_secs(4), &sample(false, 80)), Some(40.0));
        // a new answer: new baseline, speed kept
        assert_eq!(m.feed(t + Duration::from_secs(6), &sample(true, 10)), Some(40.0));
        assert_eq!(m.feed(t + Duration::from_secs(8), &sample(true, 70)), Some(30.0));
    }

    #[test]
    fn time_spent_reading_the_prompt_does_not_lower_the_speed() {
        let mut m = SpeedMeter::default();
        let t = Instant::now();
        assert_eq!(m.feed(t, &sample(true, 0)), None);
        assert_eq!(m.feed(t + Duration::from_secs(10), &sample(true, 0)), None);
        assert_eq!(m.feed(t + Duration::from_secs(12), &sample(true, 60)), Some(30.0));
    }

    #[test]
    fn reads_layer_offload_from_the_log() {
        let log = "load_tensors: offloading output layer to GPU\nload_tensors: offloaded 41/53 layers to GPU\nloading draft model\nload_tensors: offloaded 6/6 layers to GPU\nmain: ready";
        assert_eq!(parse_offload(log), Some((41, 53)));
        assert_eq!(parse_offload("nothing here"), None);
    }
}
