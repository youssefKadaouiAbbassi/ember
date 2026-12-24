# Handoff

Done: ember 0.1.1 (tag `v0.1.1`, released), a Rust CLI that drives llama.cpp's `llama-server`: start, stop,
status, tune, engine install/use, Hugging Face search/pull, ask, opencode setup. It stays as the core.

In progress: the owner wants a Windows GUI; that is now the product. Design:
`docs/superpowers/specs/2026-12-24-ember-gui-design.md` (approved by the owner on 2026-12-24 with GPU
drawing). Two pages, Models and Download, plus a memory strip. Built with Rune, pinned:
`rune = { git = "https://github.com/anomalyco/rune", rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75" }`
(Rust 1.99.1). Nothing of the GUI is built. The design commits are local, not pushed.

Engines measured on 2026-12-24 (RTX 4060 Ti 16 GB, Linux, same requests, temperature 0.4; code / talk tok/s):
llama.cpp + drafter on the uncensored IQ3_S 46 / 32 (65k context, images on). NInfer-all on the same
weights, converted with its `muse_glimmer_gguf` recipe (36 s): 51 / 39, only with 8-bit KV; with 16-bit KV
the drafter does not fit at 65k and it ran out of GPU memory at 60k. NInfer-all's IQ3_XXS pack with the
OpenUncensored add-on (`--lora`): 54 / 44, JSON output 17% slower than llama.cpp. Basalt-RTX40 30, Strata 42.
Owner's rule: over 25% faster is worth a second engine; no NInfer route clears it (owner agreed: llama.cpp only).
llama.cpp flags screened at 32k (`scratch/perf/summary.txt`): draft length 3/4/7, probabilistic, p-min, ngram+draft,
backend sampling, GGML_CUDA_GRAPH_OPT, poll: none beats the current settings; run-to-run noise is up to 15%.
Logs, packs, `bench.py`: `/home/izno/.cache/ember-smoke/scratch/{basalt,strata,ninfer}-run` (about 80 GB).

Next: `docs/superpowers/plans/2026-12-24-gui-first-delivery.md` (6 tasks, branch `gui`) waits for the owner's yes.

Verify the core (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings

Test data: `EMBER_HOME=/home/izno/.cache/ember-smoke` holds the IQ3_S model, projector and drafter (delete
when GUI testing is over), `scratch/rune-spike` and `scratch/wine`. Nothing ever ran on real Windows.
