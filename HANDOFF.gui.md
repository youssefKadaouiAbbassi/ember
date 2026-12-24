# Handoff (branch `gui`)

Goal: a Windows window for ember (Rune, drawn on the GPU). The 0.1.1 CLI stays as the core. Engine: llama.cpp only.

Plan in use: `docs/superpowers/plans/2026-12-24-gui-first-delivery.md` (6 tasks, inline execution, owner said yes
on 2026-12-24). Design: `docs/superpowers/specs/2026-12-24-ember-gui-design.md`.
Ledger with every ruling: `.superpowers/sdd/2026-12-24-gui-first-delivery/progress.md` (git-ignored).

Done on this branch (nothing pushed):
- Task 1 `5150dd1`: window entry point, no console flash (manifest), helper programs through `proc`.
- Task 2 `771fd3c`: `run::{start, stop}` and `events` in the core; the CLI prints from events.
- Task 3 `067b06c`: memory report from the load log, strip segments, live figures from `/slots`.
- Task 4 `41762a9`: window logic without drawing: `gui::{state, jobs, core}` (107 tests).

Open:
- Task 5 (in progress): views, scenes, tray, `scripts/snaps.sh`, app wiring; re-add `rune-kit`; remove every
  `expect(dead_code)` in events, server, memory, gui/{core,jobs,state}; read all 21 PNGs beside the mock-ups.
- Task 6: README section with the owner's nine checks on Windows, Windows build, Wine smoke, one fresh
  whole-branch review, merge to `main`, push, pre-release `v0.2.0-alpha.1`.

Last decisions: llama.cpp only (no second engine cleared the owner's 25% rule; no flag beat the current settings).
Every package at its newest stable release, Rust 1.101.0; Rune has no release, so it stays pinned (`fe9b5cfd`).

Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    cargo run -- gui --snap target/snaps/blank.png

Test data: `EMBER_HOME=/home/izno/.cache/ember-smoke` (IQ3_S model, projector, drafter; port 9931), with about
90 GB of engine test downloads in its `scratch/`: tell the owner before deleting. Nothing ran on real Windows.
