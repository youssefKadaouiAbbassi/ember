# Handoff

Done: ember 0.1.1 (tag `v0.1.1`, released), a Rust CLI that drives llama.cpp's `llama-server`: start, stop,
status, tune, engine install/use, Hugging Face search/pull, ask, opencode setup. It stays as the core.

In progress: the owner wants a Windows GUI; that is now the product. Design:
`docs/superpowers/specs/2026-12-24-ember-gui-design.md` (approved by the owner on 2026-12-24 with GPU
drawing). Two pages, Models and Download, plus a memory strip. Built with Rune, pinned:
`rune = { git = "https://github.com/anomalyco/rune", rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75" }`
(Rust 1.99.1). Nothing of the GUI is built. The design commits are local, not pushed.

Engines measured on 2026-12-24 (RTX 4060 Ti 16 GB, Linux, same requests, temperature 0.4, code tok/s):
llama.cpp + drafter 46 (uncensored IQ3_S) and 34 (ISTA IQ3_XXS); Basalt-RTX40 30; Strata 42; NInfer-all
58 (its IQ3_XXS pack, not uncensored). Owner's rule: a gain above 25% is worth a second engine. Open: no
uncensored NInfer pack fits 16 GB; converting the uncensored GGUF (`muse_glimmer_gguf` recipe) is untried.
Logs, downloads (60 GB), `bench.py`, bwrap wrappers: `/home/izno/.cache/ember-smoke/scratch/{basalt,strata,ninfer}-run`.

Next:
1. Owner's answer on NInfer-all (try the conversion first, skip it, or add it to the design).
2. Write the build plan (superpowers:writing-plans), show it in full; building starts on a yes. First
   delivery: window, Models page with Add file, Start, Stop, memory strip, close question, tray.

Verify the core:
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings

Test data: `EMBER_HOME=/home/izno/.cache/ember-smoke` holds the IQ3_S model, projector and drafter (delete
when GUI testing is over), `scratch/rune-spike` and `scratch/wine`. Nothing ever ran on real Windows.
