# Handoff

Done: ember 0.1.0, one Rust CLI that drives llama.cpp's `llama-server`: start/stop/status/logs, tune
(measure settings on the GPU, keep the fastest stable one that leaves the safety margin free), engine
install/list/use/add/remove, add/models/search/files/pull (Hugging Face), ask (text and images), bench,
opencode (1.x and 2.x; `--default`, `--launch`, `--remove`).

Verify:

    export PATH="$HOME/.cargo/bin:$PATH"
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    cargo xwin build --release --target x86_64-pc-windows-msvc   # target/x86_64-pc-windows-msvc/release/ember.exe

Real runs here (Linux, RTX 4060 Ti 16 GB): `EMBER_HOME=/home/izno/.cache/ember-smoke ./target/debug/ember tune`.
That folder holds the 19 GB test model (Q3_K_M, F16 projector, Q4_0 draft); delete it when no longer needed.
The Windows exe was only run under a portable Wine (session scratchpad), never on a real Windows PC.

Open:
- Nothing ran on the target PC (Windows 11, RTX 4080 SUPER); see README "What was tested, and what was not".
- The Windows overflow counter (`src/gpu.rs`, performance counters) compiles but never ran on real Windows;
  it fails soft to a "card nearly full" check.
- No licence chosen (the GitHub repo is public); `cargo-mutants` and `proptest` from the Rust rules not set up.
- Not built: thread tuning for partial CPU offload, comparing two engines in one tune, ExLlamaV3 as a second
  engine (needs Python and EXL3 files).

Next:
1. Owner runs add, tune, start, opencode on the Windows PC and reports the tune table.
2. If the draft model crashes there: `ember tune --no-draft` (llama.cpp issue 35476).
