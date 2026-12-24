# Handoff

Goal: a Windows window for ember (Rune, GPU-drawn) that adds, downloads and starts models. The CLI stays as the
core; llama.cpp only (magnitude 0.3.51 was measured on 2026-12-24: it cannot load Muse IQ3_S with its drafter in
16 GB and gives 17 tok/s without it, against ember's 46).

Released: pre-release `v0.2.0-alpha.3` from `main`, with `ember.exe` and `ember-setup.exe` (`scripts/setup.sh`). The window is the "Launcher": one model in a
picker, Start or Stop in the middle, a download as a card under it, GPU memory in a band at the bottom, "Add a model"
as a second view. The approved design is `docs/design/ember-window-design.html`, layout 2, look A (Rune's settings
demo); compare every screen change with it at 900x620. Colours and sizes live in `src/gui/view/look.rs`.

alpha.2 (the owner ran alpha.1 on Windows and reported it): a version that fits only without its drafter is offered
that way instead of being called too big. Best fit stays the largest that fits with its drafter.

alpha.3: the owner's logo (`assets/logo.*`) on the exe, window, taskbar and tray; an installer and uninstaller from
Rune (`src/install.rs`, `src/gui/icon.rs`). Under Wine: install, Start menu, Installed apps entry, window icon, and
uninstall with Cancel, No and Yes. An install that fails prints its reason to a console nobody sees.
The engine is not in the setup; the first Start downloads it.

Checked on alpha.1: fmt, clippy on Linux and the Windows target, 173 tests, cargo deny, both release
builds; a real run on Linux (start in 13 s, 39 tok/s, stop frees the GPU in 1 s, nothing left running); under Wine
`ember.exe --version` and `status`. Not done: start and stop seen on real Windows, a second reader's review of the branch.

Open: the owner tries the exe on Windows with the nine checks in the README section "The window (preview)".
Next after that: measuring inside Start, engine update button, settings dialog, "Open opencode" button.
Known: `src/proc.rs` has one `allow(unused_mut)` for non-Windows builds. With a 65,536 context on a card with
1.1 GB taken, one of 53 layers runs on the CPU and the window says so.

Things learnt: stop needs `server::reap` (20 s hang without it). A window fully covered on Wayland gets no frames.
`release_gpu_when_closed` stays off (crash in the tray at the pinned Rune). Sizes are GiB written "GB".
Remove deletes files only when asked, only under ember's `models/`, never a file another model uses.
Engine test downloads were deleted on 2026-12-24 at the owner's word; the benchmark script and result files are
kept in `/home/izno/.cache/ember-smoke/scratch/engines-notes/harness`.

Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    scripts/snaps.sh    # every screen to target/snaps/
