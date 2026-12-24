# ember GUI, first delivery: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `ember.exe` opens a window on double-click that lists the registered models, adds a `.gguf` from disk, starts and stops one model, and always shows where the card's memory goes. This is the slice the owner runs on his Windows PC before anything else is built.

**Architecture:** The existing modules stay a UI-free core; `start` and `stop` move out of `main.rs` and report through events. The window is a Rune app: views are pure functions of one `AppState`, user actions become `Job`s that run on worker threads against a `Core` trait, and their results come back as `Msg`s applied by one reducer. Tests drive the reducer and the views with a fake `Core`, with no GPU and no network.

**Tech Stack:** Rust 1.99.1, Rune and rune-kit at git revision `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, llama.cpp `llama-server` (unchanged), cargo-xwin for the Windows exe.

**Spec:** `docs/superpowers/specs/2026-12-24-ember-gui-design.md` (sections "Models", "The memory strip", "Rules", "Delivery"). Out of this plan, by the spec's own order: measuring inside Start, the two choices, the strip's preview of a choice before Start and its image-projector block (delivery 2), Download (3), engine update button, gear dialog and Open opencode (4). Until then Start uses what `ember tune` measured for the model, else safe defaults, exactly as `ember start` does.

## Global Constraints

- Nothing starts with Windows. No background service. One ember window at a time.
- One file: `ember.exe`, no installer, no extra installs; static C runtime (already set in `.cargo/config.toml`).
- With no arguments the exe opens the window; with arguments it is the command line of 0.1, unchanged in behaviour and text.
- No console window ever flashes: every helper program is started hidden.
- The window never blocks: start, stop, engine download and adding a file run off the UI thread.
- The window is drawn on the GPU and falls back to Rune's CPU renderer when the card gives it no surface (Rune's default `CpuFirst::Auto`; do not override it).
- The window redraws only when a shown value changes (`poll` returns `true` only then).
- Only one model runs at a time. Stop is always one click.
- No ember logic in views. Views read `AppState`; they never call the core.
- Lints: the `[lints.clippy]` table in `Cargo.toml` stays as it is; zero warnings on Linux and on `x86_64-pc-windows-msvc`. `cargo deny check` passes.
- New dependencies: `rune` and `rune-kit` only, both pinned to the revision above. Nothing else is added.
- Version: `0.2.0-alpha.1`. Work happens on branch `gui`, merged to `main` in Task 6.
- Rune names in this plan were read from the pinned revision's source. Where a call differs when compiled, the source at that revision wins; record the difference in the commit message.
- Sizes are shown in GB with one decimal (`MiB / 1024`), times in minutes, speeds with one decimal.

## Review Focus

Each line has its test in the task named.

1. A registered model whose file was moved or deleted: the row says "file missing", Start is disabled, Remove still works. (Task 4)
2. An engine already running when the window opens (started from the command line, or left by a crash): its row shows RUNNING and Stop works. (Task 4)
3. No NVIDIA card, `nvidia-smi` missing, or readings that do not add up (used above total, own above used): the strip says the memory cannot be read or clamps to the card; nothing panics; Start still works. (Task 3)
4. A path with spaces and non-ASCII letters (`C:\Users\Zoé\My Models\x.gguf`) through Add and Start: it stays one argument and the row shows the name. (Tasks 2 and 4)
5. Start pressed twice, or Stop pressed while the model is still loading: one engine at most; a load ended by Stop is not shown as a failure. (Task 4)

## Files

| File | Responsibility |
|---|---|
| `rust-toolchain.toml`, `Cargo.toml`, `deny.toml` | toolchain 1.99.1, the two Rune crates, version, allowed git source |
| `build.rs`, `assets/ember.manifest` | embed the Windows manifest (`consoleAllocationPolicy=detached`) |
| `src/proc.rs` | the only place that builds a `Command`; hidden on Windows |
| `src/events.rs` | `Event`, `Step`, `Cancel` |
| `src/run.rs` | `start` and `stop`, moved out of `main.rs` |
| `src/memory.rs` | the engine's memory report, the strip's segments, the overflow rule |
| `src/server.rs` (modify) | `Live`, `parse_slots`, `live`, `SpeedMeter` |
| `src/paths.rs` (modify) | `Config::update`, two new `State` fields |
| `src/gui/mod.rs` | `run(args)`: the Rune app, hooks, `poll` |
| `src/gui/core.rs` | `Core` trait, `RealCore`, `Snapshot`, `ModelInfo` |
| `src/gui/state.rs` | `AppState`, `Run`, `Dialog`, `Msg`, `Job`, the reducer and the action functions |
| `src/gui/jobs.rs` | `run_job`: one job against a `Core`, results as `Msg` |
| `src/gui/view.rs`, `src/gui/view/{models,strip,dialogs}.rs` | the views |
| `src/gui/tray.rs`, `src/gui/console.rs` | tray icon slot; hiding the console on older Windows 11 |
| `src/gui/scenes.rs`, `src/gui/tests.rs` | fixed states for screenshots; headless tests |
| `scripts/snaps.sh` | renders every scene to `target/snaps/` |

---

### Task 1: Toolchain, Rune, and one exe that is both window and command line

**Files:**
- Modify: `rust-toolchain.toml`, `Cargo.toml`, `deny.toml`, `src/main.rs`, `src/engine.rs`, `src/gpu.rs`, `src/opencode.rs`, `src/server.rs`
- Create: `build.rs`, `assets/ember.manifest`, `src/proc.rs`, `src/gui/mod.rs`, `src/gui/console.rs`

**Interfaces:**
- Produces: `proc::command(program: impl AsRef<OsStr>) -> std::process::Command` (sets `CREATE_NO_WINDOW` on Windows); `gui::run(args: Vec<String>) -> anyhow::Result<()>` (`args` are Rune's own flags such as `--snap`); CLI shape `Cli { cmd: Option<Cmd> }` with a hidden `Cmd::Gui { args: Vec<String> }` (`trailing_var_arg`, `allow_hyphen_values`).

- [ ] **Step 1: Move the toolchain.** Set `channel = "1.99.1"` in `rust-toolchain.toml`. Run the four checks from `HANDOFF.md`. Expected: all pass; fix any lint the newer compiler adds, in its own commit.
- [ ] **Step 2: Add the dependencies and the git source.**

```toml
# Cargo.toml
version = "0.2.0-alpha.1"
rune = { git = "https://github.com/anomalyco/rune", rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75", features = ["native-file-dialog"] }
rune-kit = { git = "https://github.com/anomalyco/rune", rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75", default-features = false, features = ["menu"] }
# windows-sys: add the feature "Win32_System_Console"
```

```toml
# deny.toml, [sources]
allow-git = ["https://github.com/anomalyco/rune"]
```

Run: `cargo deny check`. Expected: pass. If a licence in Rune's tree is not in the allow list, add it only when it is permissive (MIT, BSD, ISC, Apache, Zlib, Unicode, OFL for fonts) and name it in the commit; anything else stops the task and is reported.
- [ ] **Step 3: Write the failing tests** in `src/main.rs` and `src/proc.rs`:

```rust
#[test]
fn no_arguments_means_the_window() {
    assert!(Cli::try_parse_from(["ember"]).unwrap().cmd.is_none());
}
#[test]
fn gui_passes_rune_flags_through() {
    let Some(Cmd::Gui { args }) = Cli::try_parse_from(["ember", "gui", "--snap", "a.png", "--scene", "running"]).unwrap().cmd
    else { panic!("expected the gui command") };
    assert_eq!(args, ["--snap", "a.png", "--scene", "running"]);
}
#[test]
fn commands_still_parse() {
    assert!(matches!(Cli::try_parse_from(["ember", "stop"]).unwrap().cmd, Some(Cmd::Stop)));
}
// src/proc.rs
#[test]
fn every_helper_program_goes_through_proc() {
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() { /* recurse */
        // every .rs file except proc.rs must not contain "Command::new("
    }
}
```

(Test modules may use `unwrap` and `panic!` under `#[allow(clippy::unwrap_used, clippy::panic)]`, as the existing tests do.)
- [ ] **Step 4: Run them.** `cargo test no_arguments gui_passes commands_still every_helper`. Expected: FAIL (no `Gui` variant, `cmd` not optional, `Command::new` in four files).
- [ ] **Step 5: Implement.** `proc::command`; replace the five `Command::new` calls (`engine.rs:197`, `gpu.rs:34`, `main.rs:718`, `opencode.rs:203`, `server.rs:149`; `server::spawn` keeps its `CREATE_NEW_PROCESS_GROUP`). `Cli.cmd` becomes `Option<Cmd>`; `None` and `Cmd::Gui` call `gui::run`. `gui::run` for now: `rune::single_instance("dev.ember.app")` (return `Ok(())` when it is `false`), then `App::new(AppSpec::new("ember", (900.0, 620.0), …)).args(args).try_run()` with `min_size: Some((720.0, 520.0))` and a view that shows the word "ember". `gui/console.rs`: `pub fn hide_if_own()`, called before the window opens when there were no arguments; on Windows, when `GetConsoleProcessList` reports exactly one process (ember was double-clicked on a Windows that ignores the manifest), call `FreeConsole`; a no-op elsewhere.
- [ ] **Step 6: Embed the manifest.** `assets/ember.manifest`: an `assembly` with `application/windowsSettings/consoleAllocationPolicy` = `detached` (namespace `http://schemas.microsoft.com/SMI/2024/WindowsSettings`) and `supportedOS` for Windows 10/11. `build.rs`: when `CARGO_CFG_TARGET_ENV == "msvc"`, print `cargo:rustc-link-arg-bins=/MANIFEST:EMBED` and `cargo:rustc-link-arg-bins=/MANIFESTINPUT:<abs path>`, plus `rerun-if-changed`.
- [ ] **Step 7: Verify.**

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
cargo xwin build --release --target x86_64-pc-windows-msvc
cargo run -- gui --snap target/snaps/blank.png          # a PNG with the word "ember"
grep -c consoleAllocationPolicy target/x86_64-pc-windows-msvc/release/ember.exe   # 1 or more
llvm-readobj --coff-imports target/x86_64-pc-windows-msvc/release/ember.exe | grep -i 'Name:.*\.dll' | sort -u
```

Expected: checks pass; the import list holds only DLLs that ship with Windows 11 (no `VCRUNTIME140`, no `MSVCP140`); under the portable Wine in `HANDOFF.md`, `ember.exe --version` prints `ember 0.2.0-alpha.1` and `ember.exe status` prints as before.
- [ ] **Step 8: Commit** (`Add the Rune window entry point and route helper programs through proc`).

### Task 2: Start and stop as core functions that report events

**Files:**
- Create: `src/events.rs`, `src/run.rs`
- Modify: `src/main.rs`, `src/http.rs`, `src/engine.rs`, `src/models.rs`, `src/paths.rs`

**Interfaces:**
- Produces:

```rust
// events.rs
pub enum Step { FetchingEngine, LoadingModel, Ready }
pub enum Event { Step(Step), Progress { done: u64, total: u64 }, Note(String) }
#[derive(Clone, Default)] pub struct Cancel(Arc<AtomicBool>);   // cancel(&self), is_cancelled(&self) -> bool
// run.rs
pub struct StartRequest { pub model: Option<String>, pub ctx: Option<u32>, pub kv: Option<String>, pub spec: Option<Spec>,
    pub vision: Option<Vision>, pub port: Option<u16>, pub extra: Vec<String>, pub without_draft: bool }
pub struct Started { pub state: State, pub settings: Settings, pub measured: Option<tune::RunResult>,
    pub gpu_after: Option<Gpu>, pub layers: Option<(u32, u32)>, pub shared_mib: Option<u64>, pub seconds: f64 }
pub struct Stopped { pub killed: Vec<u32>, pub before: Option<Gpu>, pub after: Option<Gpu> }
pub fn start(req: &StartRequest, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started>;
pub fn stop() -> Result<Stopped>;
pub fn pick_settings(cfg: &Config, m: &ModelEntry, tuned: Option<&tune::TuneFile>, avail: Option<u64>, without_draft: bool)
    -> Result<(Settings, Option<tune::RunResult>)>;
// paths.rs
impl Config { pub fn update(f: impl FnOnce(&mut Config)) -> Result<Config>; }   // load, apply, save
pub struct State { /* existing fields */ #[serde(default)] pub own_mib: Option<u64>, #[serde(default)] pub report: Option<MemoryReport> }
// http.rs
pub fn download(url: &str, dest: &Path, bearer: Option<&str>, cancel: &Cancel, progress: &dyn Fn(u64, u64)) -> Result<String>;
```

  `State.report` uses `memory::MemoryReport` from Task 3; in this task add `own_mib` only and leave `report` to Task 3.

- [ ] **Step 1: Write the failing tests.**

```rust
// run.rs
#[test] fn without_draft_drops_the_drafter_from_a_measured_pick() {
    // tuned results: [ctx 65536 +draft 40 tok/s fits, ctx 65536 none 21 tok/s fits]
    let (s, _) = pick_settings(&cfg, &m, Some(&tuned), Some(16000), true).unwrap();
    assert_eq!(s.spec, Spec::None);
    let (s, r) = pick_settings(&cfg, &m, Some(&tuned), Some(16000), false).unwrap();
    assert_eq!((s.spec, r.unwrap().gen_tps), (Spec::Draft, 40.0));
}
#[test] fn an_untuned_model_gets_safe_defaults() {
    // ModelEntry over gguf::sample("muse", 8192) written to a temp file, cfg.min_ctx = 16384
    assert_eq!((s.ctx, s.kv.as_str(), s.spec), (8192, "f16", Spec::None));
}
// paths.rs, with EMBER_HOME pointing at a temp dir
#[test] fn updates_from_two_stale_copies_both_survive() {
    Config::update(|c| c.port = 1234).unwrap();
    Config::update(|c| c.safety_mib = 777).unwrap();
    let c = Config::load().unwrap();
    assert_eq!((c.port, c.safety_mib), (1234, 777));
}
// http.rs: a std TcpListener in the test serves 3 chunks of 64 KiB with Content-Length
#[test] fn a_cancelled_download_stops_and_keeps_its_part_file() {
    let err = download(&url, &dest, None, &cancel, &|done, _| if done > 0 { cancel.cancel() }).unwrap_err();
    assert!(err.to_string().contains("cancelled"));
    assert!(dest.with_extension("bin.part").exists() && !dest.exists());
}
#[test] fn progress_ends_at_the_full_size() { /* last call is (196_608, 196_608) */ }
// server.rs
#[test] fn a_path_with_spaces_and_accents_stays_one_argument() {
    // model.path = "C:/Users/Zoé/My Models/x.gguf"; build_args(...) contains exactly that string after "-m"
}
```

- [ ] **Step 2: Run them.** Expected: FAIL (functions missing).
- [ ] **Step 3: Implement.** Move `start`, `stop`, `base_settings`, `gpu_unused`, `port_busy`, `default_vision` from `main.rs` into `run.rs`. `start` no longer prints: each `note!` becomes `on(Event::Note(..))`, the phases become `Event::Step`. When no engine is registered, `start` installs the default one first (`engine::install` with `InstallOpts::default()`), reporting `Step::FetchingEngine` and `Progress`; `engine::install` takes the same `cancel` and `on`. `start` records `own_mib = used after load - used before` in the `State` it saves. `Cancel` is checked in the download loop and in `server::wait_ready` (which gains a `cancel: &Cancel` parameter and kills the child when it is set). `models::add` and `engine::install` save through `Config::update`. `main.rs` prints `Event`s and formats the same lines as today from `Started` and `Stopped`.
- [ ] **Step 4: Run the tests and the command line.** `cargo test`; then with `EMBER_HOME=/home/izno/.cache/ember-smoke`: `cargo run -- start`, `cargo run -- status`, `cargo run -- stop`. Expected: tests pass; the three commands print what 0.1.1 printed (same lines), and `nvidia-smi` shows the memory released after stop.
- [ ] **Step 5: Commit** (`Move start and stop into the core and report through events`).

### Task 3: The numbers the window shows

**Files:**
- Create: `src/memory.rs`, `tests/fixtures/load.log`, `tests/fixtures/slots.json`
- Modify: `src/server.rs`, `src/run.rs`, `src/paths.rs`

**Interfaces:**
- Produces:

```rust
// memory.rs
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MemoryReport { pub model_mib: u64, pub context_mib: u64, pub compute_mib: u64, pub draft_mib: Option<u64> }
pub fn parse_report(log: &str) -> Option<MemoryReport>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Part { Other, Model, Context, Drafter, Working, Free }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Segment { pub part: Part, pub mib: u64 }
pub fn segments(total_mib: u64, used_mib: u64, own_mib: Option<u64>, report: Option<&MemoryReport>) -> Vec<Segment>;
pub fn overflowed(shared_mib: Option<u64>) -> bool;      // above 300 MiB, the limit 0.1 uses
// server.rs
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Live { pub ctx: u32, pub used: u32, pub decoded: u32, pub busy: bool }
pub fn parse_slots(v: &serde_json::Value) -> Option<Live>;
pub fn live(port: u16) -> Option<Live>;                  // GET /slots, 2 s timeout
#[derive(Default)] pub struct SpeedMeter { /* last busy sample, last speed */ }
impl SpeedMeter { pub fn feed(&mut self, at: Instant, live: &Live) -> Option<f64>; }
```

- [ ] **Step 1: Fixtures.** `tests/fixtures/load.log`: the lines of `/home/izno/.cache/ember-smoke/logs/server.log` that contain `common_memory_breakdown_print` or `extra model` (8 lines; main model `10604 = 9465 + 929 + 209`, drafter `1990 = 1488 + 50 + 452`). `tests/fixtures/slots.json`: copy `/home/izno/.cache/ember-smoke/scratch/slots-b13681.json` (captured from b13681 on 2026-12-24: `n_ctx` 16384, `n_prompt_tokens` 217, `is_processing` false, `next_token[0].n_decoded` 0).
- [ ] **Step 2: Write the failing tests.**

```rust
#[test] fn reads_the_main_model_and_the_drafter_from_a_real_log() {
    assert_eq!(parse_report(include_str!("../tests/fixtures/load.log")),
        Some(MemoryReport { model_mib: 9465, context_mib: 929, compute_mib: 209, draft_mib: Some(1990) }));
}
#[test] fn a_log_without_the_table_gives_nothing() { assert_eq!(parse_report("load_tensors: done"), None); }
#[test] fn a_log_with_one_table_has_no_drafter() { /* first 3 fixture lines only -> draft_mib: None */ }
#[test] fn idle_card_is_other_and_free() {
    assert_eq!(segments(16380, 1057, None, None), [seg(Other, 1057), seg(Free, 15323)]);
}
#[test] fn running_with_a_report_splits_the_engine() {
    let r = MemoryReport { model_mib: 9465, context_mib: 929, compute_mib: 209, draft_mib: Some(1990) };
    assert_eq!(segments(16380, 15146, Some(14089), Some(&r)),
        [seg(Other, 1057), seg(Model, 9465), seg(Context, 929), seg(Drafter, 1990), seg(Working, 1705), seg(Free, 1234)]);
}
#[test] fn running_without_a_report_is_one_model_block() {
    assert_eq!(segments(16380, 15146, Some(14089), None), [seg(Other, 1057), seg(Model, 14089), seg(Free, 1234)]);
}
#[test] fn readings_that_do_not_add_up_are_clamped_and_always_sum_to_the_card() {
    for (t, u, own) in [(16380, 17000, Some(14089)), (16380, 9000, Some(14089)), (0, 0, None), (16380, 15146, Some(0))] {
        assert_eq!(segments(t, u, own, None).iter().map(|s| s.mib).sum::<u64>(), t);
    }
}
#[test] fn overflow_starts_above_300_mib() {
    assert_eq!([overflowed(None), overflowed(Some(300)), overflowed(Some(301))], [false, false, true]);
}
// server.rs
#[test] fn reads_context_use_from_a_real_slots_answer() {
    assert_eq!(parse_slots(&fixture), Some(Live { ctx: 16384, used: 217, decoded: 0, busy: false }));
}
#[test] fn slots_that_are_not_a_list_give_nothing() { assert_eq!(parse_slots(&json!({"error": "x"})), None); }
#[test] fn speed_comes_from_tokens_between_two_busy_samples_and_is_kept_when_idle() {
    let mut m = SpeedMeter::default(); let t = Instant::now();
    assert_eq!(m.feed(t, &busy(0)), None);
    assert_eq!(m.feed(t + Duration::from_secs(2), &busy(80)), Some(40.0));
    assert_eq!(m.feed(t + Duration::from_secs(4), &idle(80)), Some(40.0));
    assert_eq!(m.feed(t + Duration::from_secs(6), &busy(10)), Some(40.0));   // a new answer: new baseline, speed kept
}
```

- [ ] **Step 3: Run them.** Expected: FAIL.
- [ ] **Step 4: Implement.** `parse_report`: rows are the lines with `common_memory_breakdown_print` and `CUDA`; numbers are read from inside the parentheses `(self = model + context + compute)`; the main model is the first row; the drafter is the `self` of the last row when a line containing `extra model` precedes it and it differs from the first row. `segments`: `used` is clamped to `total` and `own` to `used`; `Other = used - own`; with a report `Working = own - (model + context + drafter)`, saturating, and a report larger than `own` is scaled down in order Model, Context, Drafter; segments of 0 MiB are left out; `Free = total - used`. `used` in `Live` is `n_prompt_tokens + next_token[0].n_decoded` of slot 0. `run::start` stores `parse_report` of the engine's log in `State.report`.
- [ ] **Step 5: Run the tests.** `cargo test memory:: server::`. Expected: PASS.
- [ ] **Step 6: Commit** (`Add the memory report, strip segments and live figures`).

### Task 4: State, jobs and the core seam

**Files:**
- Create: `src/gui/core.rs`, `src/gui/state.rs`, `src/gui/jobs.rs`, `src/gui/tests.rs`
- Modify: `src/gui/mod.rs`

**Interfaces:**
- Consumes: `run::{start, stop, StartRequest, Started, Stopped}`, `events::{Event, Step, Cancel}`, `memory::*`, `server::{running, live, Live, SpeedMeter}`, `models::add`, `gpu::{query, shared_mib, Gpu}`, `Config::update`.
- Produces:

```rust
// core.rs
pub struct ModelInfo { pub name: String, pub file: String, pub size_bytes: u64, pub images: Option<String>, pub drafter: Option<String>,
    pub found_images: Option<String>, pub found_drafter: Option<String>, pub measured_tps: Option<f64>, pub missing: bool }
pub struct Snapshot { pub models: Vec<ModelInfo>, pub engine: Option<String>, pub gpu: Option<Gpu>, pub running: Option<State>, pub safety_mib: u64 }
pub struct Reading { pub gpu: Option<Gpu>, pub running: Option<State>, pub live: Option<Live>, pub shared_mib: Option<u64> }
pub trait Core: Send + Sync {
    fn snapshot(&self) -> Result<Snapshot>;
    fn reading(&self) -> Reading;
    fn add(&self, path: &Path) -> Result<String>;                          // the new model's name
    fn set_companions(&self, model: &str, images: bool, drafter: bool) -> Result<()>;
    fn remove(&self, model: &str) -> Result<()>;                           // unregisters; never deletes a file
    fn start(&self, model: &str, without_draft: bool, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<Started>;
    fn stop(&self) -> Result<Stopped>;
    fn log_tail(&self, lines: usize) -> String;
}
pub struct RealCore;
// state.rs
pub enum Run { Idle, Starting { model: String, step: Step, progress: Option<(u64, u64)>, cancel: Cancel },
    Running { model: String, state: Box<State>, live: Option<Live>, tps: Option<f64>, overflow: bool },
    Stopping { model: String, then: Then }, Failed { model: String, error: String, log: String, had_draft: bool } }
pub enum Then { Nothing, Start(String), Quit }
pub enum Dialog { Switch { from: String, to: String }, CloseWhileRunning }
pub enum Job { Refresh, Tick, Add(PathBuf), SetCompanions { model: String, images: bool, drafter: bool }, Remove(String),
    Start { model: String, without_draft: bool, cancel: Cancel }, Stop }
pub enum Msg { Snapshot(Snapshot), Reading(Reading), Event(Event), Started(Box<Started>), StartFailed { error: String, log: String },
    Stopped(Stopped), Added(Result<String, String>), Failed(String) }
pub enum Next { Nothing, Quit, HideToTray }
pub struct AppState { pub models: Vec<ModelInfo>, pub engine: Option<String>, pub gpu: Option<Gpu>, pub safety_mib: u64, pub run: Run,
    pub dialog: Option<Dialog>, pub notice: Option<String>, pub menu: Option<String>, pub in_tray: bool, pub loaded: bool, /* job sink, meter */ }
impl AppState {
    pub fn new(jobs: Arc<dyn Fn(Job) + Send + Sync>) -> AppState;
    pub fn apply(&mut self, msg: Msg, now: Instant) -> Next;
    pub fn press_start(&mut self, model: &str, without_draft: bool);
    pub fn press_stop(&mut self);
    pub fn confirm_switch(&mut self);
    pub fn close_requested(&mut self) -> bool;          // true: close now; false: a question is shown
    pub fn close_choice(&mut self, keep_running: bool) -> Next;
    pub fn tray_stop(&mut self);                        // stop, then quit
}
// jobs.rs
pub fn run_job(core: &dyn Core, job: Job, send: &dyn Fn(Msg));
```

- [ ] **Step 1: Write the failing tests** in `src/gui/tests.rs`, with a `FakeCore` (scripted results, records calls) and a job sink that pushes into a `Vec<Job>`:

```rust
#[test] fn start_on_an_idle_card_starts_once_even_when_pressed_twice() {
    s.press_start("A", false); s.press_start("A", false);
    assert_eq!(jobs.starts(), ["A"]); assert!(matches!(s.run, Run::Starting { .. }));
}
#[test] fn start_on_another_model_asks_then_stops_then_starts() {
    running(&mut s, "A"); s.press_start("B", false);
    assert!(matches!(s.dialog, Some(Dialog::Switch { .. })) && jobs.is_empty());
    s.confirm_switch(); assert!(matches!(jobs.take()[..], [Job::Stop]));
    s.apply(Msg::Stopped(stopped()), now); assert_eq!(jobs.starts(), ["B"]);
}
#[test] fn stop_while_loading_cancels_and_is_not_a_failure() {
    s.press_start("A", false); s.press_stop();
    assert!(cancel_of(&s).is_cancelled());
    s.apply(Msg::StartFailed { error: "cancelled".into(), log: String::new() }, now);
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.is_some());
}
#[test] fn a_failed_start_keeps_the_error_and_the_log_and_offers_no_drafter_retry_only_when_it_was_on() { /* had_draft true and false */ }
#[test] fn an_engine_found_running_at_startup_is_shown_running_and_can_be_stopped() {
    s.apply(Msg::Snapshot(snapshot_with_running("A")), now);
    assert!(matches!(s.run, Run::Running { .. })); s.press_stop(); assert!(matches!(jobs.take()[..], [Job::Stop]));
}
#[test] fn an_engine_that_disappears_becomes_failed_with_the_log() { /* Running, then Reading { running: None } */ }
#[test] fn a_missing_file_cannot_be_started() { /* ModelInfo.missing: press_start sends no job and sets a notice */ }
#[test] fn stopping_reports_the_memory_given_back() {
    // before.used 15146, after.used 1063 -> notice "Stopped. 13.8 GB of GPU memory is free again."
}
#[test] fn overflow_is_flagged_from_a_reading() { /* Reading { shared_mib: Some(900) } -> Run::Running { overflow: true, .. } */ }
#[test] fn closing_with_nothing_running_closes_at_once() { assert!(s.close_requested()); }
#[test] fn closing_while_running_asks_and_the_two_answers_differ() {
    running(&mut s, "A"); assert!(!s.close_requested());
    assert!(matches!(s.close_choice(true), Next::HideToTray) && s.in_tray);
    // other branch: close_choice(false) sends Job::Stop and Msg::Stopped then returns Next::Quit
}
#[test] fn tray_stop_stops_then_quits() { /* tray_stop -> Job::Stop; Msg::Stopped -> Next::Quit */ }
#[test] fn adding_a_projector_shows_the_core_message() { /* Msg::Added(Err(..)) -> notice holds the text */ }
// jobs.rs with FakeCore
#[test] fn a_start_job_forwards_events_then_the_result() { /* [Event(Step(LoadingModel)), Event(Step(Ready)), Started] */ }
#[test] fn a_failed_start_job_carries_the_log_tail() { /* StartFailed { log: "last lines" } */ }
// core.rs, RealCore against a temp EMBER_HOME
#[test] fn add_keeps_a_path_with_spaces_and_accents() {
    // gguf::sample written to <tmp>/Zoé dir/My Model.gguf; add() -> "My Model"; snapshot().models[0].file ends with it
}
#[test] fn snapshot_marks_a_deleted_file_missing() { /* add, delete the file, snapshot -> missing == true */ }
```

- [ ] **Step 2: Run them.** `cargo test gui::`. Expected: FAIL.
- [ ] **Step 3: Implement** the three modules. Rules the tests do not spell out: `apply(Msg::Reading)` feeds `SpeedMeter` and returns `Next::Nothing`; a `Msg` that does not fit the current `Run` is ignored (for example `Started` while `Stopping`); `press_stop` in `Starting` cancels and sends `Job::Stop`; `Job::Tick` calls `core.reading()`, `Job::Refresh` calls `core.snapshot()`; every job ends in at least one `Msg` (errors as `Msg::Failed`, shown as the notice); `RealCore::start` builds a `StartRequest` with only `model` and `without_draft` set.
- [ ] **Step 4: Run the tests.** Expected: PASS. Then break one rule on purpose (make `press_start` ignore `Run::Starting`), see `start_on_an_idle_card_starts_once_even_when_pressed_twice` fail, and restore it.
- [ ] **Step 5: Commit** (`Add the window's state, jobs and core seam`).

### Task 5: The views, the screenshots and the wiring

**Files:**
- Create: `src/gui/view.rs`, `src/gui/view/models.rs`, `src/gui/view/strip.rs`, `src/gui/view/dialogs.rs`, `src/gui/scenes.rs`, `src/gui/tray.rs`, `scripts/snaps.sh`
- Modify: `src/gui/mod.rs`, `src/gui/tests.rs`

**Interfaces:**
- Consumes: everything Task 4 produces; from Rune: `AppSpec` (`scenes`, `poll`, `min_size`), `App::{new, args, keep_running, on_close_request, on_reopen, handle, try_run}`, `AppHandle::{update, open, quit}`, `CloseResponse::{Close, Defer}`, `Tx::{open_file, copy, open_url, close_window, wake_after, window_visible, quit}`, `FileDialogOptions::filter`, `El::{on_drop_files, accepts_extensions, key}`, `Tray`, `TraySpec`, `TrayItem::Action`, `TrayIcon::rgba`, `TrayEvent`, `rune::task::spawn`; from rune-kit: `Kit::neutral(dark)`, `Button`, `ButtonVariant::{Submit, Neutral, Danger}`, `Dialog`, `Menu`, `MenuItem`, `Badge`, `Progress`.
- Produces: `view::root(s: &AppState, cx: &mut Cx<AppState>) -> El`; `scenes::ALL: &[(&str, fn(&mut AppState))]`; `tray::TraySlot` (`put(&self, app: AppHandle<AppState>)`, `clear(&self)`).

Element keys (tests and scripts use them): `start:<model>`, `stop`, `menu:<model>`, `add-file`, `find-model`, `copy-url`, `strip`, `seg:<part>`, `notice`, `retry`, `retry-no-draft`, `dialog:switch:ok`, `dialog:close:stop`, `dialog:close:keep`, `overflow:stop`.

Fixed copy:
- Top bar: `ember`, and at the right `engine <name>` or `no engine yet`.
- Idle row: `<name>`, `<size> GB`, `images`, `drafter`, then `<tps> tok/s measured` or `not measured`; button `Start`; a missing file shows `file missing` and a disabled Start.
- Row menu (`…`): `Use image projector: <file>` and `Use drafter: <file>` (ticked when in use; shown only when a file was found), `Remove from ember` (danger). After Remove the notice says `Removed. The file stays on disk.`
- Starting row: `Fetching the engine… <done> of <total> MB` with a progress bar, then `Loading the model…`; button `Stop`.
- Running row: `RUNNING · <tps> tok/s · up <n> min` (the speed part only once one answer was measured), `context <used> of <ctx> used` with thousands separators, `http://127.0.0.1:<port>/v1` and `copy`; button `Stop`.
- Failed row: `The engine stopped: <error>`, the last 6 log lines in the monospace face, `Start again`, and `Start without the drafter` when it was on.
- Empty state: `Add a model file you already have` (button, and the whole page is a drop target) and `Find one to download` (opens `https://huggingface.co/models?library=gguf&sort=trending` in the browser).
- Below the rows: `Add a file from disk`.
- Strip: `GPU <total> GB`, then the segments in the order Other, Model, Context, Drafter, Working, Free, each a block sized by its share with a label `other 0.9`, `model 9.2`, `context 0.9`, `drafter 1.9`, `working 1.7`, `free 1.2` (a block too narrow for its label keeps it as a tooltip), and a thin mark at `total - safety`. With no reading: `GPU memory cannot be read (nvidia-smi not found)`.
- Overflow: the strip's free block and frame turn to the danger colour and a banner above it says `The model overflowed into system RAM. It will be slow and the PC may stutter.` with `Stop`.
- Switch dialog: title `Stop <from> and start <to>?`, buttons `Stop and start` and `Cancel`.
- Close dialog: title `A model is running`, buttons `Stop the model and quit` (default) and `Keep it running`.
- Tray: tooltip `ember: <model> is running`, menu `Show ember` and `Stop the model and quit`; the icon is a 32 x 32 filled circle in the accent colour, built in code with `TrayIcon::rgba`.

- [ ] **Step 1: Write the failing headless tests** (`Runtime::new(state, view::root, (900.0, 620.0), Env { system_dark: true, scale: 1.0 })`, texts read through `rt.elements()`):

```rust
#[test] fn the_empty_state_offers_add_and_find() { /* texts contain both lines; keys add-file and find-model exist */ }
#[test] fn tapping_start_sends_one_start_job() { /* tap key "start:A" -> jobs.starts() == ["A"] */ }
#[test] fn a_running_row_shows_speed_context_and_address() {
    // texts contain "RUNNING · 40.3 tok/s · up 12 min", "context 3,120 of 65,536 used", "http://127.0.0.1:9931/v1"
}
#[test] fn copy_puts_the_address_on_the_clipboard() { /* tap "copy-url" -> rt.take_copy_request() == Some("http://127.0.0.1:9931/v1") */ }
#[test] fn the_strip_blocks_are_as_wide_as_their_share() {
    // segments other 1057, model 14089, free 1234 of 16380:
    // width of "seg:model" / width of "strip" is within 0.01 of 14089/16380
}
#[test] fn without_a_gpu_reading_the_strip_says_so_and_start_stays_enabled() {
    // s.gpu = None -> texts contain "GPU memory cannot be read (nvidia-smi not found)"; "start:A" is not disabled
}
#[test] fn a_dropped_gguf_becomes_an_add_job_and_other_files_do_not() { /* rt.drop_files([a.gguf]) -> Job::Add; [a.txt] -> nothing */ }
#[test] fn the_file_dialog_answer_becomes_an_add_job() { /* tap add-file; answer the dialog with a path -> Job::Add(path) */ }
#[test] fn the_close_question_buttons_reach_the_state() { /* running; close_requested(); tap dialog:close:keep -> s.in_tray */ }
#[test] fn nothing_overlaps_at_the_smallest_window() {
    // scene "running" at (720.0, 520.0): every keyed element's rect lies inside the window and "stop" does not intersect "copy-url"
}
#[test] fn a_tick_is_due_every_two_seconds_only() { /* gui::tick_due(last, now): 1.9 s false, 2.0 s true */ }
```

- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement the views** from the copy above and the mock-ups in the spec's "What the owner sees". Theme: `Kit::neutral(cx.system_dark())`. One `layer: Vec<El>` for dialogs and menus, added as the root's last children.
- [ ] **Step 4: Implement the scenes** `empty`, `idle` (Muse-Glimmer IQ3_S 12.5 GB images + drafter measured 40.0, gemma-3-4b-it 2.5 GB images not measured; other 0.9 GB), `fetching` (40 %), `loading`, `running` (40.3 tok/s, 12 min, 3,120 of 65,536, port 9931, segments other 922 / model 9465 / context 929 / drafter 1990 / working 1705 / free 1369 MiB), `failed`, `overflow`, `switch`, `close`, `missing`. `scripts/snaps.sh` renders each with `cargo run -- gui --snap target/snaps/<scene>-<theme>.png --scene <scene> --theme <dark|light> --size 900x620 --scale 2`, and `running` once more at `--size 720x520`.
- [ ] **Step 5: Wire the app** in `gui::run`: state built with a job sink that calls `rune::task::spawn("ember-job", …)` running `run_job(&RealCore, job, &send)` where `send` is `handle.update(move |s, tx| …)` applying the `Msg` and acting on `Next` (`Quit` → `tx.quit()`; `HideToTray` → `tray.put(handle)` then `tx.close_window()`); `App::keep_running()`; `on_close_request` returns `Close` when `close_requested()` is true, else `Defer`; `on_reopen` and the tray's `Show ember` clear the tray and set `in_tray = false`; the tray's `Stop the model and quit` calls `tray_stop`; `poll` sends `Job::Refresh` once at start, then `Job::Tick` when `tx.window_visible()` and `tick_due`, re-arming with `tx.wake_after(2 s)`, and returns `false` (state changes arrive through `update`). No tray, no jobs and no single-instance lock when a headless flag (`--snap`, `--script`, `--tree`, `--list-scenes`) is among the arguments.
- [ ] **Step 6: Run everything.** `cargo test`; `scripts/snaps.sh`. Expected: tests pass; 21 PNGs in `target/snaps/`. Read every PNG beside its mock-up in the spec (rows, running row, strip): same elements, same order, no clipped or overlapping text, in both themes. Fix and re-render until that holds.
- [ ] **Step 7: Use it on this machine** with `EMBER_HOME=/home/izno/.cache/ember-smoke cargo run --release`: the test model is listed; Start loads it and the strip splits; one request through `curl` moves the context and speed figures; Stop frees the card (`nvidia-smi`); close while running asks; Keep it running leaves a tray icon whose two entries work; a second `cargo run` brings the first window forward. Note the window's own GPU memory from `nvidia-smi` (the ember process row), at open and after 20 s at rest.
- [ ] **Step 8: Commit** (`Add the Models page, the memory strip and the window wiring`).

### Task 6: Hand the exe to the owner

**Files:**
- Modify: `README.md`, `HANDOFF.md`, `docs/superpowers/specs/2026-12-24-ember-gui-design.md` (status line: approved 2026-12-24; the measured window memory)

- [ ] **Step 1: README.** A section "The window (preview)" above the command-line part: double-click `ember.exe`; what this preview does and does not do yet; the two screenshots `docs/img/idle-dark.png` and `docs/img/running-dark.png`; and the list of what to check on Windows, in the owner's words:
  1. Double-click: a window opens and no black console window appears or flashes (also while starting a model).
  2. The window looks like the screenshot.
  3. "Add a file from disk" opens the normal Windows file window; the chosen model appears.
  4. Dragging a `.gguf` onto the window adds it too.
  5. Start: the row turns to RUNNING and the bar at the bottom fills. Task Manager, Performance, GPU: "Dedicated GPU memory" close to the bar; "Shared GPU memory" stays near zero.
  6. Stop: the memory comes back within a few seconds.
  7. Close while a model runs: the question appears. "Keep it running" leaves an icon near the clock with Show and Stop.
  8. A second double-click brings the same window forward instead of opening another.
  9. After quitting, Task Manager shows no `ember.exe` and no `llama-server.exe`.
- [ ] **Step 2: Full checks and the exe.**

```bash
cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
cargo xwin build --release --target x86_64-pc-windows-msvc
sha256sum target/x86_64-pc-windows-msvc/release/ember.exe
```

Expected: all pass. Under Wine: `ember.exe --version`, `ember.exe status`, and `ember.exe gui --snap out.png --scene running` writes a PNG equal in content to the Linux one.
- [ ] **Step 3: Independent review.** One fresh reviewer (same model as the session) reads the branch diff against this plan and the spec; findings are fixed or answered before the merge.
- [ ] **Step 4: Ship.** Rewrite `HANDOFF.md`. Merge `gui` into `main`, push, and publish the GitHub pre-release `v0.2.0-alpha.1` with `ember.exe`, its SHA-256 and the screenshots. (The push to `main` and releases were approved earlier in this project.)
- [ ] **Step 5: Tell the owner** what to do with the exe and send the screenshots with the nine checks. The next plan (measuring inside Start) is written after his answer.
