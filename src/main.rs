//! ember: start, stop, tune and download local LLMs on one NVIDIA card.
//! It drives llama.cpp's `llama-server` and keeps nothing running when the model is off.

// What ember prints is its interface. These write to the terminal and ignore a closed pipe.
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($t)*);
    }};
}
macro_rules! note {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($t)*);
    }};
}
macro_rules! note_part {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stderr(), $($t)*);
    }};
}

mod engine;
mod gguf;
mod gpu;
mod gui;
mod hf;
mod http;
mod models;
mod opencode;
mod paths;
mod proc;
mod server;
mod tune;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use paths::{Config, State};
use serde_json::json;
use server::{Settings, Spec, Vision};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Parser)]
#[command(name = "ember", version, about = "Run local LLMs at the best speed your GPU allows", max_term_width = 100)]
struct Cli {
    /// With no command, ember opens its window.
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the window (what `ember` with no arguments does); the arguments go to the window toolkit
    #[command(hide = true)]
    Gui {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Start a model (uses the settings `ember tune` measured, when there are any)
    Start {
        /// Model name, part of it, or a path to a .gguf file (default: the default model)
        model: Option<String>,
        /// Context size in tokens
        #[arg(long)]
        ctx: Option<u32>,
        /// KV cache type: f16, `q8_0`, `q4_0` ...
        #[arg(long)]
        kv: Option<String>,
        /// Speculative decoding
        #[arg(long, value_enum)]
        spec: Option<Spec>,
        /// Image input
        #[arg(long, value_enum)]
        vision: Option<Vision>,
        #[arg(long)]
        port: Option<u16>,
        /// Extra llama-server arguments, after `--`
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Stop the model and free all its memory
    Stop,
    /// Show whether a model is running, and GPU memory
    Status,
    /// Measure settings on this GPU and keep the fastest stable one
    Tune {
        model: Option<String>,
        /// Smallest context worth having (default from config: 16384)
        #[arg(long)]
        min_ctx: Option<u32>,
        /// Largest context to try (default: 131072 or the model's limit)
        #[arg(long)]
        max_ctx: Option<u32>,
        /// KV cache types to compare, comma separated (default: `f16,q8_0`)
        #[arg(long, value_delimiter = ',')]
        kv: Vec<String>,
        /// Image input while measuring (default: cpu when the model has a projector)
        #[arg(long, value_enum)]
        vision: Option<Vision>,
        /// Do not try the draft model
        #[arg(long)]
        no_draft: bool,
        /// Fewer runs, coarser result
        #[arg(long)]
        quick: bool,
    },
    /// Measure the speed of the running model
    Bench,
    /// Ask the running model one question (add images to test image input)
    Ask {
        prompt: String,
        /// Image file to send with the question (repeatable)
        #[arg(long)]
        image: Vec<PathBuf>,
        #[arg(long, default_value_t = 1024)]
        max_tokens: u32,
    },
    /// Set the running model up in opencode (asks before commands and edits)
    Opencode {
        /// Also start opencode in the current folder
        #[arg(long)]
        launch: bool,
        /// Make "ember" the agent opencode opens with (needed for a one-step start on opencode 2.x)
        #[arg(long)]
        default: bool,
        /// Take ember's entries out of the opencode config again
        #[arg(long, conflicts_with_all = ["launch", "default"])]
        remove: bool,
        /// opencode config folder (default: asked from opencode, else ~/.config/opencode)
        #[arg(long)]
        config_dir: Option<PathBuf>,
        /// Config format, when opencode is not on PATH to be asked: v1 for opencode 1.x, v2 for 2.x
        #[arg(long, value_enum)]
        format: Option<opencode::Format>,
    },
    /// Register a .gguf file that is already on disk (nothing is copied)
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Image projector file (found automatically when it sits next to the model)
        #[arg(long)]
        mmproj: Option<PathBuf>,
        /// Draft model file (found automatically when it sits next to the model)
        #[arg(long)]
        draft: Option<PathBuf>,
        /// Make it the default model
        #[arg(long)]
        default: bool,
    },
    /// List registered models
    Models,
    /// Search Hugging Face for GGUF models
    Search {
        query: Vec<String>,
        /// Only models with refusals removed (uncensored, abliterated, heretic)
        #[arg(long, short)]
        uncensored: bool,
        /// trending, downloads or recent
        #[arg(long, default_value = "trending")]
        sort: String,
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// List the GGUF files of a Hugging Face repository, with how they fit this GPU
    Files { repo: String },
    /// Download a model from Hugging Face and register it
    Pull {
        /// owner/repository
        repo: String,
        /// Quantization to take, e.g. `Q4_K_M`
        quant: Option<String>,
        /// Exact file name instead of a quantization
        #[arg(long)]
        file: Option<String>,
        /// Also download the image projector
        #[arg(long)]
        vision: bool,
        /// Also download the draft model
        #[arg(long)]
        draft: bool,
        /// Folder to download into
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Install, list or switch llama.cpp builds
    Engine {
        #[command(subcommand)]
        cmd: EngineCmd,
    },
    /// Show the last lines of the engine log
    Logs {
        #[arg(short = 'n', default_value_t = 40)]
        lines: usize,
    },
}

#[derive(Subcommand)]
enum EngineCmd {
    /// Download a llama.cpp build and make it active (default: the newest build)
    Install {
        /// Build tag, e.g. b13681
        #[arg(long)]
        tag: Option<String>,
        /// Take the last versioned release instead of the newest build
        #[arg(long)]
        stable: bool,
        /// cuda, vulkan or cpu
        #[arg(long, default_value = "cuda")]
        backend: String,
        /// CUDA version of the build, e.g. 12.4 (default: newest)
        #[arg(long)]
        cuda: Option<String>,
        /// GitHub repository to take releases from
        #[arg(long, default_value = engine::DEFAULT_REPO)]
        repo: String,
    },
    /// List installed engines
    List,
    /// Switch the active engine
    Use { name: String },
    /// Register a build that is already on disk (folder or llama-server binary)
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Delete an installed engine
    Remove { name: String },
}

fn main() {
    // let `ember ... | head` end quietly instead of failing on a closed pipe
    #[cfg(unix)]
    // SAFETY: restoring the default SIGPIPE action before any other thread exists.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let result = match Cli::parse().cmd {
        None => {
            gui::console::hide_if_own();
            gui::run(Vec::new())
        }
        Some(Cmd::Gui { args }) => gui::run(args),
        Some(cmd) => run(cmd),
    };
    if let Err(e) = result {
        note!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Start { model, ctx, kv, spec, vision, port, extra } => {
            start(model.as_deref(), ctx, kv, spec, vision, port, extra).map(|_| ())
        }
        Cmd::Stop => stop(),
        Cmd::Status => status(),
        Cmd::Tune { model, min_ctx, max_ctx, kv, vision, no_draft, quick } => {
            tune_cmd(model.as_deref(), min_ctx, max_ctx, kv, vision, no_draft, quick)
        }
        Cmd::Bench => bench(),
        Cmd::Ask { prompt, image, max_tokens } => ask(&prompt, &image, max_tokens),
        Cmd::Opencode { launch, default, remove, config_dir, format } => {
            opencode_cmd(launch, default, remove, config_dir, format)
        }
        Cmd::Add { path, name, mmproj, draft, default } => {
            let mut cfg = Config::load()?;
            let m = models::add(&mut cfg, &path, name, mmproj, draft, None)?;
            if default {
                cfg.default_model = Some(m.name.clone());
                cfg.save()?;
            }
            print_model(&m, cfg.default_model.as_deref() == Some(&m.name));
            Ok(())
        }
        Cmd::Models => {
            let cfg = Config::load()?;
            if cfg.models.is_empty() {
                out!("No models yet: `ember add <file.gguf>` or `ember pull <repo> <quant>`.");
            }
            for m in &cfg.models {
                print_model(m, cfg.default_model.as_deref() == Some(&m.name));
            }
            Ok(())
        }
        Cmd::Search { query, uncensored, sort, limit } => search(&query.join(" "), uncensored, &sort, limit),
        Cmd::Files { repo } => files(&repo),
        Cmd::Pull { repo, quant, file, vision, draft, dir } => {
            let mut cfg = Config::load()?;
            let o = hf::PullOpts { repo: &repo, quant: quant.as_deref(), file: file.as_deref(), vision, draft, dir };
            let m = hf::pull(&mut cfg, &o)?;
            print_model(&m, cfg.default_model.as_deref() == Some(&m.name));
            out!("Next: `ember tune {0}` to measure it, or `ember start {0}`.", m.name);
            Ok(())
        }
        Cmd::Gui { args } => gui::run(args),
        Cmd::Engine { cmd } => engine_cmd(cmd),
        Cmd::Logs { lines } => {
            let log = State::load()?.map_or_else(|| paths::logs_dir().join("server.log"), |s| s.log);
            out!("{}", server::log_tail(&log, lines));
            Ok(())
        }
    }
}

fn print_model(m: &paths::ModelEntry, default: bool) {
    let size = std::fs::metadata(&m.path).map_or_else(|_| "missing!".into(), |md| http::human_size(md.len()));
    out!("{}{}  ({size})", m.name, if default { "  [default]" } else { "" });
    out!("    file:   {}", m.path.display());
    if let Some(p) = &m.mmproj {
        out!("    images: {}", p.display());
    }
    if let Some(d) = &m.draft {
        out!("    draft:  {}", d.display());
    }
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn default_vision(m: &paths::ModelEntry) -> Vision {
    if m.mmproj.is_some() { Vision::Cpu } else { Vision::Off }
}

const GPU_UNUSED: &str = "the engine did not put the model on the GPU. The usual cause is a driver too old for this \
     build: update the NVIDIA driver, or `ember engine install --cuda 12.4`.";

/// True when the model took far less GPU memory than its file size: it is running on the CPU.
fn gpu_unused(own_mib: u64, model: &std::path::Path) -> bool {
    let size_mib = std::fs::metadata(model).map_or(0, |m| m.len() >> 20);
    size_mib > 1024 && own_mib < size_mib / 4
}

fn port_busy(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok()
}

/// The settings to start with: the best measured result that fits right now, else safe defaults.
fn base_settings(
    cfg: &Config,
    m: &paths::ModelEntry,
    avail: Option<u64>,
) -> Result<(Settings, Option<tune::RunResult>)> {
    let Some(t) = tune::TuneFile::load(m) else {
        note!("Not tuned yet: starting with safe defaults. Run `ember tune` once to measure the best settings.");
        let train = gguf::read(&m.path)?.ctx_train().unwrap_or(u64::MAX);
        let ctx = u32::try_from(u64::from(cfg.min_ctx).min(train)).unwrap_or(cfg.min_ctx);
        return Ok((Settings { ctx, kv: "f16".into(), spec: Spec::None, vision: default_vision(m) }, None));
    };
    let pick = tune::choose(&t.results, avail, cfg.min_ctx).or_else(|| {
        note!("warning: other programs hold more GPU memory than when this model was tuned;");
        note!("         part of it will run on the CPU and be slower. Free GPU memory or run `ember tune` again.");
        (0..t.results.len())
            .filter(|&i| t.results[i].usable())
            .min_by_key(|&i| t.results[i].own_vram_mib.unwrap_or(u64::MAX))
    });
    let Some(i) = pick else {
        bail!("the last `ember tune` found no working settings for {}; run it again", m.name);
    };
    Ok((t.results[i].settings.clone(), Some(t.results[i].clone())))
}

fn start(
    model: Option<&str>,
    ctx: Option<u32>,
    kv: Option<String>,
    spec: Option<Spec>,
    vision: Option<Vision>,
    port: Option<u16>,
    extra: Vec<String>,
) -> Result<State> {
    let mut cfg = Config::load()?;
    if let Some(st) = server::running() {
        if model.is_none_or(|q| st.model.to_lowercase().contains(&q.to_lowercase())) {
            out!("{} is already running at http://127.0.0.1:{}/v1", st.model, st.port);
            return Ok(st);
        }
        bail!("{} is running; `ember stop` first", st.model);
    }
    let m = models::resolve(&mut cfg, model)?;
    if !m.path.is_file() {
        bail!("model file is missing: {}", m.path.display());
    }
    let (engine_name, eng) = engine::active(&mut cfg)?;
    let caps = engine::caps(&eng)?;
    let port = port.unwrap_or(cfg.port);
    if port_busy(port) {
        bail!("port {port} is already in use by another program; pass --port or change \"port\" in ember's config");
    }

    let gpu = gpu::query(cfg.gpu_index);
    let avail = gpu.as_ref().map(|g| g.total_mib.saturating_sub(g.used_mib + cfg.safety_mib));
    let overridden = ctx.is_some() || kv.is_some() || spec.is_some() || vision.is_some();
    let (mut settings, measured) = base_settings(&cfg, &m, avail)?;
    if let Some(v) = ctx {
        settings.ctx = v;
    }
    if let Some(v) = kv {
        settings.kv = v;
    }
    if let Some(v) = spec {
        settings.spec = v;
    }
    if let Some(v) = vision {
        settings.vision = v;
    }

    let alias = paths::slug(&m.name);
    let mut args = server::build_args(&caps, &m, &settings, port, &alias, cfg.safety_mib)?;
    args.extend(extra);
    let log = paths::logs_dir().join("server.log");
    note!("Starting {} ({}) on engine {engine_name} ...", m.name, settings.label());
    let began = Instant::now();
    let mut child = server::spawn(&eng.server, &args, &log)?;
    let state = State {
        pid: child.id(),
        port,
        model: m.name.clone(),
        alias,
        engine: engine_name,
        ctx: settings.ctx,
        label: settings.label(),
        vision: settings.vision != Vision::Off,
        args,
        started_unix: now_unix(),
        log: log.clone(),
    };
    // recorded before the model is loaded, so `ember stop` works even if this wait is interrupted
    state.save()?;
    if let Err(e) = server::wait_ready(&mut child, port, &log, Duration::from_mins(15)) {
        server::stop_all().ok();
        return Err(e);
    }

    out!("Running {} in {:.0} s", m.name, began.elapsed().as_secs_f64());
    out!("  settings: {}{}", settings.label(), if state.vision { ", image input on" } else { "" });
    if let (Some(r), false) = (&measured, overridden) {
        out!("  measured: {:.1} tokens/s", r.gen_tps);
    }
    out!("  API:      http://127.0.0.1:{port}/v1   (chat page: http://127.0.0.1:{port})");
    let log_text = std::fs::read(&log).map_or_default(|b| String::from_utf8_lossy(&b).into_owned());
    if let Some((on_gpu, all)) = server::parse_offload(&log_text)
        && on_gpu < all
    {
        out!("  warning:  only {on_gpu} of {all} layers fit on the GPU; the rest runs on the CPU and is slower");
    }
    if let Some(g) = gpu::query(cfg.gpu_index) {
        out!("  GPU:      {} of {} MiB in use", g.used_mib, g.total_mib);
        let own = g.used_mib.saturating_sub(gpu.as_ref().map_or(0, |b| b.used_mib));
        if gpu_unused(own, &m.path) {
            out!("  warning:  {GPU_UNUSED}");
        }
    }
    if gpu::shared_mib(state.pid).is_some_and(|mib| mib > 300) {
        out!(
            "  warning:  the model overflowed into system RAM (shared GPU memory). It will be slow and the PC may stutter."
        );
        out!("            `ember stop`, close GPU-heavy programs, then `ember tune` again.");
    }
    out!("  stop:     ember stop");
    Ok(state)
}

fn stop() -> Result<()> {
    let cfg = Config::load()?;
    let before = gpu::query(cfg.gpu_index);
    let killed = server::stop_all()?;
    if killed.is_empty() {
        out!("Nothing is running.");
        return Ok(());
    }
    // the driver returns the memory a moment after the process is gone
    let mut after = gpu::query(cfg.gpu_index);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5)
        && after.as_ref().zip(before.as_ref()).is_some_and(|(a, b)| a.used_mib + 500 > b.used_mib)
    {
        std::thread::sleep(Duration::from_millis(300));
        after = gpu::query(cfg.gpu_index);
    }
    out!("Stopped ({} process{}).", killed.len(), if killed.len() == 1 { "" } else { "es" });
    if let (Some(b), Some(a)) = (before, after) {
        out!("GPU memory in use: {} -> {} MiB of {}", b.used_mib, a.used_mib, a.total_mib);
    }
    Ok(())
}

fn status() -> Result<()> {
    let cfg = Config::load()?;
    if let Some(st) = server::running() {
        let up = now_unix().saturating_sub(st.started_unix);
        let health = if server::healthy(st.port) { "ready" } else { "loading or not answering" };
        out!("Running: {} ({health})", st.model);
        out!("  settings: {}{}", st.label, if st.vision { ", image input on" } else { "" });
        out!("  API:      http://127.0.0.1:{}/v1", st.port);
        out!("  engine:   {}   pid {}   up {} min", st.engine, st.pid, up / 60);
        if let Some(mib) = gpu::shared_mib(st.pid) {
            out!(
                "  overflow into system RAM: {mib} MiB{}",
                if mib > 300 { "  <- too much: expect slowness" } else { "" }
            );
        }
    } else {
        out!("Nothing is running.");
    }
    match gpu::query(cfg.gpu_index) {
        Some(g) => out!("GPU: {} - {} of {} MiB in use (driver {})", g.name, g.used_mib, g.total_mib, g.driver),
        None => {
            out!("GPU: nvidia-smi not found or no NVIDIA card; ember cannot measure GPU memory");
        }
    }
    out!("Engine: {}", cfg.engine.as_deref().unwrap_or("none installed"));
    out!("Files:  {}", paths::home().display());
    Ok(())
}

fn tune_cmd(
    model: Option<&str>,
    min_ctx: Option<u32>,
    max_ctx: Option<u32>,
    kv: Vec<String>,
    vision: Option<Vision>,
    no_draft: bool,
    quick: bool,
) -> Result<()> {
    let mut cfg = Config::load()?;
    if let Some(st) = server::running() {
        bail!("{} is running; `ember stop` first (tuning needs the GPU to itself)", st.model);
    }
    let m = models::resolve(&mut cfg, model)?;
    let (engine_name, eng) = engine::active(&mut cfg)?;
    let caps = engine::caps(&eng)?;
    if port_busy(cfg.port) {
        bail!("port {} is in use by another program; change \"port\" in ember's config", cfg.port);
    }
    let meta = gguf::read(&m.path)?;
    let train = u32::try_from(meta.ctx_train().unwrap_or(131_072)).unwrap_or(u32::MAX);
    let min_ctx = min_ctx.unwrap_or(cfg.min_ctx).min(train);
    let max_ctx = max_ctx.unwrap_or(131_072).min(train).max(min_ctx);
    let kvs = if kv.is_empty() {
        let mut v = vec!["f16".to_string()];
        if caps.has("q8_0") {
            v.push("q8_0".into());
        }
        v
    } else {
        kv
    };
    let mut specs = Vec::new();
    if caps.has("ngram-mod") {
        specs.push(Spec::Ngram);
    }
    if m.draft.is_some() && !no_draft {
        specs.extend([Spec::Draft, Spec::DraftCpu]);
    }
    let gpu = gpu::query(cfg.gpu_index);
    let avail_mib = gpu.as_ref().map(|g| g.total_mib.saturating_sub(g.used_mib + cfg.safety_mib));
    let vision = vision.unwrap_or_else(|| default_vision(&m));
    let plan = tune::Plan { min_ctx, max_ctx, kvs, vision, specs, quick, avail_mib };

    note!("Tuning {} on engine {engine_name}", m.name);
    if let Some(g) = &gpu {
        note!(
            "  GPU: {} - {} MiB, {} MiB used by other programs right now, {} MiB kept free",
            g.name,
            g.total_mib,
            g.used_mib,
            cfg.safety_mib
        );
    } else {
        note!("  GPU memory cannot be measured (no nvidia-smi): only speed and stability are compared");
    }
    note!("  context {min_ctx} to {max_ctx}; each line below loads the model once (several minutes in total)\n");

    let runner = tune::Runner {
        server: &eng.server,
        caps: &caps,
        model: &m,
        port: cfg.port,
        safety_mib: cfg.safety_mib,
        gpu_index: cfg.gpu_index,
    };
    let results = tune::search(&plan, |s| runner.run(s));
    let chosen = tune::choose(&results, avail_mib, min_ctx).or_else(|| tune::choose(&results, None, min_ctx));
    let file = tune::TuneFile {
        model_path: m.path.clone(),
        model_size: std::fs::metadata(&m.path)?.len(),
        engine: engine_name,
        gpu: gpu.as_ref().map_or_default(|g| g.name.clone()),
        total_mib: gpu.as_ref().map(|g| g.total_mib),
        base_used_mib: gpu.as_ref().map(|g| g.used_mib),
        tuned_unix: now_unix(),
        results,
    };
    paths::save_json(&paths::tune_file(&m.name), &file)?;
    tune::print_table(&file.results, chosen, avail_mib);
    if file.results.first().is_some_and(|r| r.own_vram_mib.is_some_and(|own| gpu_unused(own, &m.path))) {
        out!("\nwarning: {GPU_UNUSED}");
    }
    match chosen {
        Some(i) => {
            let r = &file.results[i];
            out!("\nKept: {} at {:.1} tokens/s. `ember start` now uses it.", r.settings.label(), r.gen_tps);
            // only when even the plain run at the smallest context needed the CPU
            if file.results.first().is_some_and(|first| first.full_gpu() == Some(false)) {
                out!(
                    "Note: this model does not fit the GPU next to your other programs, so part of it runs on the CPU."
                );
                out!("      A smaller file of the same model (see `ember files <repo>`) will be much faster.");
            }
            Ok(())
        }
        None => Err(anyhow!("no settings worked; the engine logs are in {}", paths::logs_dir().display())),
    }
}

fn need_running() -> Result<State> {
    server::running().ok_or_else(|| anyhow!("no model is running; `ember start` first"))
}

fn bench() -> Result<()> {
    let st = need_running()?;
    note!("Measuring {} ...", st.model);
    let s = tune::bench(st.port, &st.alias, false)?;
    out!("{:.1} tokens/s generation, {:.0} tokens/s prompt reading  ({})", s.gen_tps(), s.prompt_tps(), st.label);
    Ok(())
}

/// Standard base64 with padding, for sending images to the model.
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = u32::from(chunk[0]) << 16
            | u32::from(*chunk.get(1).unwrap_or(&0)) << 8
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn ask(prompt: &str, images: &[PathBuf], max_tokens: u32) -> Result<()> {
    let st = need_running()?;
    if !images.is_empty() && !st.vision {
        bail!("the model was started without image input; `ember stop`, then `ember start --vision cpu`");
    }
    let mut content = vec![json!({"type": "text", "text": prompt})];
    for path in images {
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            _ => bail!("{}: use a png, jpg, webp, gif or bmp image", path.display()),
        };
        let data = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        content
            .push(json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", base64(&data))}}));
    }
    let body = json!({"model": st.alias, "messages": [{"role": "user", "content": content}], "max_tokens": max_tokens, "stream": false});
    let began = Instant::now();
    let resp = server::chat(st.port, &body, 1800)?;
    let msg = &resp["choices"][0]["message"];
    let text = msg["content"].as_str().unwrap_or("");
    if text.trim().is_empty() {
        // a reasoning model that ran out of tokens before answering
        if let Some(thinking) = msg["reasoning_content"].as_str() {
            note!(
                "(no answer yet: the model spent all {max_tokens} tokens thinking; raise --max-tokens. Its thinking:)"
            );
            out!("{thinking}");
        } else {
            out!("(empty answer)");
        }
    } else {
        out!("{text}");
    }
    let s = tune::speed_of(&resp, began.elapsed());
    note!("\n[{:.0} tokens at {:.1} tokens/s; prompt {:.0} tokens]", s.gen_tokens, s.gen_tps(), s.prompt_tokens);
    Ok(())
}

fn opencode_cmd(
    launch: bool,
    default: bool,
    remove: bool,
    config_dir: Option<PathBuf>,
    format: Option<opencode::Format>,
) -> Result<()> {
    if remove {
        let (path, _) = opencode::write(&opencode::Change::Remove, config_dir)?;
        out!("Removed ember from {}", path.display());
        return Ok(());
    }
    let format = format.or_else(opencode::detect_format).ok_or_else(|| {
        anyhow!("opencode was not found on PATH, so its version is unknown: pass --format v1 (opencode 1.x) or --format v2 (2.x)")
    })?;
    let st = match server::running() {
        Some(st) => st,
        None => start(None, None, None, None, None, None, Vec::new())?,
    };
    let link = opencode::Link { alias: &st.alias, display: &st.model, port: st.port, ctx: st.ctx, vision: st.vision };
    let (path, lost_comments) = opencode::write(&opencode::Change::Link { link: &link, format, default }, config_dir)?;
    out!("opencode is set up: {}", path.display());
    if lost_comments {
        out!("  (comments in that file were dropped; the original is next to it as *.before-ember)");
    }
    out!("  agent \"ember\" uses model ember/{} and asks before running commands or editing files.", st.alias);
    // opencode 1.x can be told which agent to open; 2.x opens its default agent
    let agent_flag = format == opencode::Format::V1;
    if default {
        out!("  \"ember\" is now the agent opencode opens with (undo: `ember opencode --remove`).");
    } else if agent_flag {
        out!(
            "  Use it with `opencode --agent ember`, or `ember opencode --launch`. Other agents keep their own rules."
        );
    } else {
        out!("  In opencode, switch to the \"ember\" agent; other agents keep their own rules.");
        out!("  To have opencode open on it directly: `ember opencode --default`.");
    }
    if launch {
        let args: &[&str] = if agent_flag { &["--agent", "ember"] } else { &[] };
        let mut last = None;
        for name in opencode::launcher_names() {
            match proc::interactive(name).args(args).status() {
                Ok(_) => return Ok(()),
                Err(e) => last = Some(e),
            }
        }
        bail!("cannot start opencode ({}); is it installed and on PATH?", last.map_or_default(|e| e.to_string()));
    }
    Ok(())
}

fn search(query: &str, uncensored: bool, sort: &str, limit: usize) -> Result<()> {
    let hits = hf::search(query, uncensored, sort, limit)?;
    if hits.is_empty() {
        out!("Nothing found.");
        return Ok(());
    }
    out!("{:<62}{:>11}{:>7}  {:<10}  images", "repository", "downloads", "likes", "updated");
    for h in &hits {
        out!("{:<62}{:>11}{:>7}  {:<10}  {}", h.id, h.downloads, h.likes, h.updated, if h.images { "yes" } else { "" });
    }
    out!("\nNext: `ember files <repository>` to see its files, `ember pull <repository> <quant>` to download.");
    Ok(())
}

fn files(repo: &str) -> Result<()> {
    let cfg = Config::load()?;
    let total = gpu::query(cfg.gpu_index).map(|g| g.total_mib);
    let mut list = hf::files(repo)?;
    list.sort_by_key(|f| f.size);
    for f in &list {
        let kind = match models::classify(&f.path) {
            models::Kind::Model => hf::fit_hint(f.size, total),
            models::Kind::Projector => "image projector (--vision)",
            models::Kind::Draft => "draft model (--draft)",
        };
        out!("{:>10}  {:<72}  {kind}", http::human_size(f.size), f.path);
    }
    Ok(())
}

fn engine_cmd(cmd: EngineCmd) -> Result<()> {
    let mut cfg = Config::load()?;
    match cmd {
        EngineCmd::Install { tag, stable, backend, cuda, repo } => {
            let name = engine::install(&mut cfg, &engine::InstallOpts { repo, tag, stable, backend, cuda })?;
            out!("Engine {name} is installed and active.");
            if server::running().is_some() {
                out!("The running model still uses the previous engine until you `ember stop` and `ember start`.");
            }
            out!("Settings measured on another engine may no longer be the best: run `ember tune` again.");
        }
        EngineCmd::List => {
            if cfg.engines.is_empty() {
                out!("No engine installed: `ember engine install`.");
            }
            for (name, e) in &cfg.engines {
                let active = if cfg.engine.as_deref() == Some(name) { "*" } else { " " };
                out!("{active} {name:<28} {}  ({})", e.server.display(), e.source);
            }
        }
        EngineCmd::Use { name } => {
            if !cfg.engines.contains_key(&name) {
                bail!("no engine named {name}; see `ember engine list`");
            }
            cfg.engine = Some(name.clone());
            cfg.save()?;
            out!("Active engine: {name}");
        }
        EngineCmd::Add { path, name } => {
            let name = engine::add(&mut cfg, &path, name)?;
            out!("Engine {name} is registered and active.");
        }
        EngineCmd::Remove { name } => {
            engine::remove(&mut cfg, &name)?;
            out!("Removed {name}.");
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::{Cli, Cmd};
    use clap::Parser;

    #[test]
    fn no_arguments_means_the_window() {
        assert!(Cli::try_parse_from(["ember"]).unwrap().cmd.is_none());
    }

    #[test]
    fn gui_passes_rune_flags_through() {
        let Some(Cmd::Gui { args }) =
            Cli::try_parse_from(["ember", "gui", "--snap", "a.png", "--scene", "running"]).unwrap().cmd
        else {
            panic!("expected the gui command")
        };
        assert_eq!(args, ["--snap", "a.png", "--scene", "running"]);
    }

    #[test]
    fn commands_still_parse() {
        assert!(matches!(Cli::try_parse_from(["ember", "stop"]).unwrap().cmd, Some(Cmd::Stop)));
    }

    #[test]
    fn base64_matches_the_standard_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (input, want) in cases {
            assert_eq!(super::base64(input.as_bytes()), want);
        }
    }
}
