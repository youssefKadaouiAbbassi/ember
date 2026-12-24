# Handoff (branch `gui`)

Goal: a Windows window for ember (Rune, GPU-drawn) that adds, downloads and starts models and looks good. The 0.1.1
CLI stays as the core; llama.cpp only. Design: `docs/superpowers/specs/2026-12-24-ember-gui-design.md`.

Branch `gui`, committed, nothing pushed. The old six-task plan is dropped as the order of work.
Done: Models page (cards, start, stop, retry, companions, remove), Download page (Hugging Face listings, paste a link
or `owner/name`, versions with a fit estimate and best fit, image projector and drafter, progress, cancel, resume,
clipboard offer), memory strip, tray, close questions, light and dark. Look: `src/gui/view/theme.rs`.

Stop hung for 20 s because nobody collected the dead engine's exit status: `server::reap`. A window fully covered on
Wayland gets no frames, so it catches up when uncovered: Rune's design, not a bug here. `release_gpu_when_closed` stays
off: at the pinned Rune it made ember crash in the tray.

Decisions: sizes are GiB written "GB" (Hugging Face shows decimal GB, so 12.5 there is 11.7 here). Best fit is an
estimate: file + 512 MiB, drafter + 512 MiB, safety margin; the image projector runs on the CPU and is not counted.
One download at a time, remembered in `<ember home>/download.json`. Remove deletes files only when asked, only under
ember's own `models/`, and never a file another model uses.

Next: review the diff, show the owner the screenshots, Windows build, merge to `main`, push, pre-release
`v0.2.0-alpha.1` with a README section listing what the owner checks on Windows. Nothing ran on real Windows yet.
Later: measuring inside Start with the two choices, engine update button, gear dialog, Open opencode.
Do not touch: `main`; `/home/izno/.cache/ember-smoke/scratch` (90 GB, ask the owner first).

Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    scripts/snaps.sh    # every screen to target/snaps/
Live: `EMBER_HOME=/home/izno/.cache/ember-smoke target/release/ember` (IQ3_S model, port 9931).
