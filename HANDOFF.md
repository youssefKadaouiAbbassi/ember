# Handoff

Done: ember 0.1.1 (tag `v0.1.1`, released), a Rust CLI that drives llama.cpp's `llama-server`: start, stop,
status, tune, engine install/use, Hugging Face search/pull, ask, opencode setup. It stays as the core.

In progress: the owner wants a Windows GUI; that is now the product. Design:
`docs/superpowers/specs/2026-12-24-ember-gui-design.md` (approved by the owner on 2026-12-24 with GPU
drawing). Two pages, Models and Download, plus a memory strip. Built with Rune, pinned:
`rune = { git = "https://github.com/anomalyco/rune", rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75" }`
(Rust 1.99.1). Nothing of the GUI is built. The design commits are local, not pushed.

Open decision (asked, not answered): Basalt as a second engine. Upstream `jesdga95/basalt` runs on RTX 50
only; two forks run on RTX 40 (`KurrynDev13/Basalt-Ada`, `FahadAlAlawi/Basalt-RTX40`). The RTX40 fork's
author reports 60 tok/s in conversation for the owner's model (IQ3_S pack) on an RTX 4080 16 GB; nothing
was run here. It needs cuBLAS 13, Python 3.12 and uv, and its own `.basalt` files. Notes and READMEs:
`/home/izno/.cache/ember-smoke/scratch/basalt`.

Next:
1. Owner's answer on Basalt (measure here first, skip, or add unmeasured).
2. Write the build plan (superpowers:writing-plans), show it in full; building starts on a yes. First
   delivery: window, Models page with Add file, Start, Stop, memory strip, close question, tray.

Verify the core:
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings

Test data: `EMBER_HOME=/home/izno/.cache/ember-smoke` holds the IQ3_S model, projector and drafter (delete
when GUI testing is over), `scratch/rune-spike` and `scratch/wine`. Nothing ever ran on real Windows.
