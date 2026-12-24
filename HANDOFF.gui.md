# Handoff (branch `gui`)

Goal: a Windows window for ember (Rune, GPU-drawn) that adds, downloads and starts models and looks good. The 0.1.1
CLI stays as the core; llama.cpp only. Design: `docs/superpowers/specs/2026-12-24-ember-gui-design.md`.

Branch `gui`, committed, nothing pushed. Done: everything in the first delivery, and the second look.
The look is Rune's shell and settings demos with stock rune-kit controls on `Kit::neutral`; the owner likes the style.
UX round done: Start/Stop is the page's one large button and each sidebar row has its own; names without the
quantisation; a pasted link lists at once; what fits comes first; switches, total and Download stay fixed under the
list; GPU memory only in the sidebar, its parts in a hover card; a finished download opens its model or shows a toast.
This round has headless tests and pictures only: no live run, no Windows clippy, no `cargo deny` yet.

Things learnt: stop needs `server::reap` (20 s hang without it). A window fully covered on Wayland gets no frames and
catches up when uncovered. `release_gpu_when_closed` stays off (crash in the tray at the pinned Rune).
`App::srgb_blend(false)` matches the demos on dark but spoils the light theme.

Decisions: sizes are GiB written "GB" (Hugging Face shows decimal GB). Best fit is an estimate: file + 512 MiB, drafter
+ 512 MiB, safety margin; the image projector runs on the CPU and is not counted. One download at a time, remembered in
`<ember home>/download.json`. Remove deletes files only when asked, only under ember's `models/`, never a shared file.

Next: the owner looks at the new screenshots, Windows build, merge to `main`, push, pre-release `v0.2.0-alpha.1`.
Nothing ran on real Windows yet. Later: measuring inside Start, engine update button, gear dialog, Open opencode.
Do not touch: `main`; `/home/izno/.cache/ember-smoke/scratch` (90 GB, ask the owner first).

Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    scripts/snaps.sh    # every screen to target/snaps/
