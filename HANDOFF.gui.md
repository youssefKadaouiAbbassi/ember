# Handoff (branch `gui`)

Goal: a Windows window for ember (Rune, GPU-drawn) that adds, downloads and starts models and looks good. The 0.1.1
CLI stays as the core; llama.cpp only. Design: `docs/superpowers/specs/2026-12-24-ember-gui-design.md`.

Branch `gui`, committed, nothing pushed. Done: everything in the first delivery, and the second look.
The owner rejected the first look ("too crowded and weird", "leverage Rune"). It is now Rune's shell demo (sidebar and
page panel) with its settings demo's groups of rows, stock rune-kit controls on `Kit::neutral`: one page per selected
model, a Download page, GPU memory and the running download at the bottom of the sidebar. No hand-drawn widget where the
kit has one. `view::kit` only strengthens the faint dark hairlines to what Rune's demo pictures show.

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
