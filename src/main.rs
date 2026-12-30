//! ember: start, stop, tune and download local LLMs on this machine's GPU.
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

mod drafter;
mod engine;
mod events;
mod flyx;
mod gguf;
mod gpu;
mod gui;
mod hf;
mod http;
mod install;
mod memory;
mod models;
mod opencode;
mod paths;
mod proc;
mod race;
mod run;
mod server;
mod tune;
mod update;

use anyhow::{Context, Result, anyhow, bail};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use clap::{Parser, Subcommand};
use events::{Cancel, Event};
use paths::{Choice, Config, Kind, State};
use run::StartRequest;
use serde_json::json;
use server::{Spec, Vision};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;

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
    /// Open the window of the Windows setup, to look at it
    #[command(hide = true)]
    SetupWindow {
        /// Install at once, as an update does
        #[arg(long)]
        install: bool,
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
        /// Start also when ember thinks there is not enough memory
        #[arg(long)]
        force: bool,
        /// The engine for this start (default: the one set for the model)
        #[arg(long, value_enum)]
        engine: Option<Choice>,
    },
    /// Stop the model and free all its memory
    Stop,
    /// Install the newest ember, when there is a newer one
    Update,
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
    /// Try the drafters Hugging Face has for a model on this GPU and keep the best one
    Drafter { model: Option<String> },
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
        #[arg(long, value_enum, default_value = "trending")]
        sort: hf::Sort,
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
    /// Install, list or switch engines: llama.cpp builds, and FLYX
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
    /// Download an engine and make it active (default: the newest llama.cpp build)
    Install {
        #[arg(value_enum, default_value = "llama")]
        kind: Kind,
        /// Build tag, e.g. b13681
        #[arg(long)]
        tag: Option<String>,
        /// Take the last versioned release instead of the newest build
        #[arg(long)]
        stable: bool,
        /// cuda, vulkan, metal or cpu (default: the one for this machine's GPU)
        #[arg(long)]
        backend: Option<String>,
        /// CUDA version of the build, e.g. 12.4 (default: newest)
        #[arg(long)]
        cuda: Option<String>,
        /// GitHub repository to take releases from (default: the engine's own)
        #[arg(long)]
        repo: Option<String>,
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
    // opened by a double-click, or by Windows to uninstall
    if std::env::args_os().nth(1).is_none_or(|first| first == "--uninstall") {
        gui::console::hide_if_own();
    }
    install::run_if_asked();
    if let Err(e) = models::settle_old() {
        note!("the settings could not be brought up to date: {e:#}");
    }
    let result = match Cli::parse().cmd {
        None if install::is_setup() => gui::setup::run(false, Vec::new()),
        None => gui::run(Vec::new()),
        Some(cmd) => run(cmd),
    };
    if let Err(e) = result {
        note!("error: {e:#}");
        std::process::exit(1);
    }
}

fn update_cmd() -> Result<()> {
    let Some(newer) = update::check()? else {
        out!("ember {} is the newest version.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    };
    if !install::runs_installed() {
        out!("ember {} is out: {}/releases", newer.version, env!("CARGO_PKG_REPOSITORY"));
        return Ok(());
    }
    let meter = RefCell::new(http::Meter::new(format!("ember {}", newer.version)));
    update::apply(&newer, &Cancel::default(), &|event| {
        if let Event::Progress { done, total } = event {
            meter.borrow_mut().tick(done, total);
        }
    })?;
    out!("ember {} opens when it is installed.", newer.version);
    Ok(())
}

fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Start { model, ctx, kv, spec, vision, port, extra, force, engine } => {
            let without_draft = false;
            start(&StartRequest { model, engine, ctx, kv, spec, vision, port, extra, without_draft, force }).map(|_| ())
        }
        Cmd::Stop => stop(),
        Cmd::Update => update_cmd(),
        Cmd::Status => status(),
        Cmd::Tune { model, min_ctx, max_ctx, kv, vision, no_draft, quick } => {
            tune_cmd(model.as_deref(), min_ctx, max_ctx, kv, vision, no_draft, quick)
        }
        Cmd::Drafter { model } => {
            let meter = RefCell::new(None);
            out!("{}", drafter::find(model.as_deref(), &Cancel::default(), &|e| print_event(&meter, e))?);
            Ok(())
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
                cfg = Config::update(|c| c.default_model = Some(m.name.clone()))?;
            }
            print_model(&cfg, &m);
            Ok(())
        }
        Cmd::Models => {
            let cfg = Config::load()?;
            if cfg.models.is_empty() {
                out!("No models yet: `ember add <file.gguf>` or `ember pull <repo> <quant>`.");
            }
            for m in &cfg.models {
                print_model(&cfg, m);
            }
            Ok(())
        }
        Cmd::Search { query, uncensored, sort, limit } => search(&query.join(" "), uncensored, sort, limit),
        Cmd::Files { repo } => files(&repo),
        Cmd::Pull { repo, quant, file, vision, draft, dir } => {
            let mut cfg = Config::load()?;
            let o = hf::PullOpts { repo: &repo, quant: quant.as_deref(), file: file.as_deref(), vision, draft, dir };
            let m = hf::pull(&mut cfg, &o)?;
            print_model(&cfg, &m);
            out!("Next: `ember tune {0}` to measure it, or `ember start {0}`.", m.name);
            Ok(())
        }
        Cmd::Gui { args } => gui::run(args),
        Cmd::SetupWindow { install, args } => gui::setup::run(install, args),
        Cmd::Engine { cmd } => engine_cmd(cmd),
        Cmd::Logs { lines } => {
            let log = State::load()?.map_or_else(|| paths::logs_dir().join("server.log"), |s| s.log);
            out!("{}", server::log_tail(&log, lines));
            Ok(())
        }
    }
}

fn print_model(cfg: &Config, m: &paths::ModelEntry) {
    let (m, default) = (&models::as_set(cfg, m), cfg.default_model.as_deref() == Some(&m.name));
    let size = if m.path.is_file() { http::human_size(hf::size_of(&m.path)) } else { "missing!".into() };
    out!("{}{}  ({size})", m.name, if default { "  [default]" } else { "" });
    out!("    file:   {}", m.path.display());
    if let Some(p) = &m.mmproj {
        out!("    images: {}", p.display());
    }
    if let Some(d) = &m.draft {
        out!("    draft:  {}", d.display());
    }
    if let Some(race) = &m.race {
        out!("    fastest engine here: {}", race::result(race));
    }
}

fn driver_of(gpu: &gpu::Gpu) -> String {
    if gpu.driver.is_empty() { String::new() } else { format!(" (driver {})", gpu.driver) }
}

const GPU_UNUSED: &str = "the engine did not put the model on the GPU. The usual cause is a driver too old for this \
     build: update the graphics driver (on NVIDIA, `ember engine install --cuda 12.4` also helps).";

/// Shows what a core operation reports, the way 0.1 printed it.
fn print_event(meter: &RefCell<Option<http::Meter>>, event: Event) {
    match event {
        Event::Note(line) => note!("{line}"),
        Event::File(name) => *meter.borrow_mut() = Some(http::Meter::new(name)),
        Event::Progress { done, total } => {
            if let Some(m) = meter.borrow_mut().as_mut() {
                m.tick(done, total);
            }
        }
        Event::Step(_) => {}
    }
}

fn start(req: &StartRequest) -> Result<State> {
    if let Some(st) = server::running()
        && req.model.as_deref().is_none_or(|q| st.model.to_lowercase().contains(&q.to_lowercase()))
    {
        out!("{} is already running at http://127.0.0.1:{}/v1", st.model, st.port);
        return Ok(st);
    }
    let meter = RefCell::new(None);
    let s = run::start(req, &Cancel::default(), &|e| print_event(&meter, e))?;
    let (state, port) = (&s.state, s.state.port);

    out!("Running {} in {:.0} s", state.model, s.seconds);
    out!("  settings: {}{}", s.settings.label(), if state.vision { ", image input on" } else { "" });
    if let Some(r) = &s.measured {
        out!("  measured: {:.1} tokens/s", r.gen_tps);
    }
    if let Some(about) = &s.about_engine {
        out!("  engine:   {about}");
    }
    let page =
        if state.kind == Kind::Llama { format!("   (chat page: http://127.0.0.1:{port})") } else { String::new() };
    out!("  API:      http://127.0.0.1:{port}/v1{page}");
    if state.shares_ram {
        out!(
            "  RAM:      {} MiB of the model is in normal RAM: it is bigger than the GPU, and made for this",
            state.ram_mib
        );
    }
    if let Some((on_gpu, all)) = s.layers
        && on_gpu < all
    {
        out!("  warning:  only {on_gpu} of {all} layers fit on the GPU; the rest runs on the CPU and is slower");
    }
    if let Some(g) = &s.gpu_after {
        out!("  GPU:      {} of {} MiB in use", g.used_mib, g.total_mib);
        if s.on_cpu {
            out!("  warning:  {GPU_UNUSED}");
        }
    }
    if memory::overflow(s.shared_mib, state.host_mib) > 0 {
        out!(
            "  warning:  the model overflowed into system RAM (shared GPU memory). It will be slow and the PC may stutter."
        );
        out!("            `ember stop`, close GPU-heavy programs, then `ember tune` again.");
    }
    out!("  stop:     ember stop");
    Ok(s.state)
}

fn stop() -> Result<()> {
    let s = run::stop()?;
    if s.killed.is_empty() {
        out!("Nothing is running.");
        return Ok(());
    }
    out!("Stopped ({} process{}).", s.killed.len(), if s.killed.len() == 1 { "" } else { "es" });
    if let (Some(b), Some(a)) = (s.before, s.after) {
        out!("GPU memory in use: {} -> {} MiB of {}", b.used_mib, a.used_mib, a.total_mib);
    }
    Ok(())
}

fn status() -> Result<()> {
    let cfg = Config::load()?;
    if let Some(st) = server::running() {
        let up = run::now_unix().saturating_sub(st.started_unix);
        let health = if server::healthy(st.port) { "ready" } else { "loading or not answering" };
        out!("Running: {} ({health})", st.model);
        out!("  settings: {}{}", st.label, if st.vision { ", image input on" } else { "" });
        out!("  API:      http://127.0.0.1:{}/v1", st.port);
        out!("  engine:   {}   pid {}   up {} min", st.engine, st.pid, up / 60);
        if let Some(mib) = gpu::shared_mib(st.pid) {
            let bad = memory::overflow(Some(mib), st.host_mib) > 0;
            out!(
                "  system RAM used by the GPU: {mib} MiB, {} of it on purpose{}",
                st.host_mib,
                if bad { "  <- overflow: expect slowness" } else { "" }
            );
        }
    } else {
        out!("Nothing is running.");
    }
    match gpu::query(cfg.gpu_index) {
        Some(g) => out!("GPU: {} - {} of {} MiB in use{}", g.name, g.used_mib, g.total_mib, driver_of(&g)),
        None => {
            out!("GPU: its memory cannot be read (it can once an engine is installed: `ember engine install`)");
        }
    }
    let engines: Vec<&str> = cfg.engine.iter().chain(&cfg.flyx).map(String::as_str).collect();
    out!("Engines: {}", if engines.is_empty() { "none installed".into() } else { engines.join(", ") });
    out!("Files:   {}", paths::home().display());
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
    let meter = RefCell::new(None);
    let (engine_name, eng) = engine::active(&mut cfg, &Cancel::default(), &|e| print_event(&meter, e))?;
    let caps = engine::caps(&eng)?;
    run::need_port(cfg.port)?;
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
    let room = gpu.as_ref().map(|g| hf::Room::now(g, &cfg));
    let avail_mib = room.as_ref().map(hf::Room::avail);
    let vision = vision.unwrap_or_else(|| run::default_vision(&m));
    let plan = tune::Plan { min_ctx, max_ctx, kvs, vision, specs, quick, avail_mib };

    note!("Tuning {} on engine {engine_name}", m.name);
    if let Some(g) = &gpu {
        note!(
            "  GPU: {} - {} MiB, {} MiB used by other programs right now, {} MiB kept free",
            g.name,
            g.total_mib,
            g.used_mib,
            hf::Room::margin_on(room.as_ref(), &cfg)
        );
    } else {
        note!("  GPU memory cannot be measured: only speed and stability are compared");
    }
    note!("  context {min_ctx} to {max_ctx}; each line below loads the model once (several minutes in total)\n");

    let cancel = Cancel::default();
    let _turn = run::turn_at_the_card(&cancel)?;
    let runner = tune::Runner {
        server: &eng.server,
        caps: &caps,
        model: &m,
        port: cfg.port,
        safety_mib: hf::Room::margin_on(room.as_ref(), &cfg),
        gpu_index: cfg.gpu_index,
        experts: server::Experts::pick(&caps, &meta, hf::in_memory(&m.path), room.as_ref()),
        cancel: &cancel,
        short: false,
    };
    let results = tune::search(&plan, |s| runner.run(s));
    if cancel.is_cancelled() {
        bail!("tuning was stopped from another window or terminal; nothing was saved");
    }
    let chosen = tune::choose(&results, avail_mib, min_ctx).or_else(|| tune::choose(&results, None, min_ctx));
    let file = tune::TuneFile {
        model_path: m.path.clone(),
        model_size: std::fs::metadata(&m.path)?.len(),
        draft: m.draft.clone(),
        engine: engine_name,
        gpu: gpu.as_ref().map_or_default(|g| g.name.clone()),
        total_mib: gpu.as_ref().map(|g| g.total_mib),
        base_used_mib: gpu.as_ref().map(|g| g.used_mib),
        tuned_unix: run::now_unix(),
        results,
    };
    paths::save_json(&paths::tune_file(&m.name), &file)?;
    tune::print_table(&file.results, chosen, avail_mib);
    if file.results.first().is_some_and(|r| r.own_vram_mib.is_some_and(|own| run::gpu_unused(own, &m.path))) {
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
    // FLYX does not say how fast it read the prompt
    let reading = s.prompt_tps();
    let reading = if reading > 0.0 { format!(", {reading:.0} tokens/s prompt reading") } else { String::new() };
    out!("{:.1} tokens/s generation{reading}  ({})", s.gen_tps(), st.label);
    Ok(())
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
            .push(json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", BASE64_STANDARD.encode(&data))}}));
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
        let done = opencode::write(&opencode::Change::Remove, config_dir)?;
        out!("Removed ember from {}", done.path.display());
        return Ok(());
    }
    let format = format.or_else(opencode::detect_format).ok_or_else(|| {
        anyhow!(
            "opencode was not found, so its version is unknown: pass --format v1 (opencode 1.x) or --format v2 (2.x)"
        )
    })?;
    let st = match server::running() {
        Some(st) => st,
        None => start(&StartRequest::default())?,
    };
    let link = opencode::Link::to(&st);
    let done = opencode::write(&opencode::Change::Link { link: &link, format, default }, config_dir)?;
    out!("opencode is set up: {}", done.path.display());
    if done.lost_comments {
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

fn search(query: &str, uncensored: bool, sort: hf::Sort, limit: usize) -> Result<()> {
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
    let room = gpu::query(cfg.gpu_index).map(|g| hf::Room::now(&g, &cfg));
    let mut list = hf::files(repo)?;
    list.sort_by_key(|f| f.size);
    let mut versions = hf::versions(&list);
    hf::look_inside(repo, &mut versions);
    // every part of a version says how all of it fits
    let fit = |f: &hf::RepoFile| {
        let version = versions.iter().find(|v| v.files.contains(f))?;
        Some(hf::fit_alone(version.in_memory(), version.experts, &room?))
    };
    for f in &list {
        let kind = match models::classify(&f.path) {
            models::Kind::Model => match fit(f) {
                None => "",
                Some(hf::Fit::WithDrafter | hf::Fit::Fits) => "fits the GPU right now",
                Some(hf::Fit::Tight) => "tight: leaves almost no GPU memory free",
                Some(hf::Fit::Shared) => "good: bigger than the GPU, uses normal RAM too",
                Some(hf::Fit::TooBig) => "too big for the memory that is free right now",
            },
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
        EngineCmd::Install { kind, tag, stable, backend, cuda, repo } => {
            let own = engine::InstallOpts::of(kind);
            let opts = engine::InstallOpts { repo: repo.unwrap_or(own.repo), tag, stable, backend, cuda, kind };
            let meter = RefCell::new(None);
            let name = engine::install(&mut cfg, &opts, &Cancel::default(), &|e| print_event(&meter, e))?;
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
                let active = if cfg.engine_of(e.kind).is_some_and(|(used, _)| used == name) { "*" } else { " " };
                out!("{active} {name:<28} {}  ({})", e.server.display(), e.source);
            }
        }
        EngineCmd::Use { name } => {
            let Some(kind) = cfg.engines.get(&name).map(|e| e.kind) else {
                bail!("no engine named {name}; see `ember engine list`");
            };
            Config::update(|c| c.use_engine(kind, Some(name.clone())))?;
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
}
