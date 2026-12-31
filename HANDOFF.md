# Handoff

Goal: a Windows window for ember (Rune, GPU-drawn) that adds, downloads and starts models. The CLI stays as the
core; llama.cpp only (magnitude 0.3.51 was measured on 2026-12-24: it cannot load Muse IQ3_S with its drafter in
16 GB and gives 17 tok/s without it, against ember's 46).

Releasing: bump `Cargo.toml`, rewrite `docs/release-notes.md`, push the branch, `gh workflow run build.yml --ref BRANCH`,
move `main` forward to that commit, then `scripts/publish.sh`: it publishes the files of that one build (the owner: "can't u
just do one build"). GitHub (`.github/workflows/build.yml`) builds and uses `ember-setup.exe`, `ember-macos.dmg` and
`ember-linux.AppImage` (`scripts/bundle.sh`, `scripts/smoke.sh`). Pushing a change to `.github/workflows` needs SSH:
the `gh` token has no `workflow` scope. Every release is published as "Latest", alphas too (the owner chose this on
2026-12-25), because the download links in the README follow it. The window is the "Launcher": one model in a
picker, Start or Stop in the middle, a download as a card under it, GPU memory in a band at the bottom, "Add a model"
as a second view. The approved design is `docs/design/ember-window-design.html`, layout 2, look A (Rune's settings
demo); compare every screen change with it at 900x620. Colours and sizes live in `src/gui/view/look.rs`.

alpha.2 (the owner ran alpha.1 on Windows and reported it): a version that fits only without its drafter is offered
that way instead of being called too big.

alpha.3: the owner's logo (`assets/logo.*`) on the exe, window, taskbar and tray; an installer and uninstaller from
Rune (`src/install.rs`, `src/gui/icon.rs`). Under Wine: install, Start menu, Installed apps entry, window icon, and
uninstall with Cancel, No and Yes.
The engine is not in the setup; the first Start downloads it.

alpha.4: `ember-setup.exe` opens a window with an Install button and shows why an install failed (`src/gui/setup.rs`).
Updates (`src/update.rs`): the installed ember asks GitHub when it opens and shows "Update to ..."; the owner agreed
that it installs only on a click. `ember update` does the same. The download is checked against GitHub's sha256, then
the new setup runs as `setup-window --install`. Versions up to alpha.3 have no updater. A release needs the asset
`ember-setup.exe`, or no update is offered. Best fit is now the largest that fits safely; one with its drafter wins only
when at most an eighth smaller (the owner saw Q2_K recommended over IQ3_S).

alpha.5: Start in the window puts the model into opencode (`opencode::link`), also when only the desktop app is there:
its config folder is enough, in the format of opencode 1, which 2 reads too (checked with 2.6.7). Only the `ember`
agent asks before it acts; the same model picked under another agent follows that agent's rules. The engine label is set
when a start succeeds. On the owner's PC Q3_K_M took 12.3 GB, 0.9 GB less than the estimate in `hf.rs`.

alpha.6: both windows draw their own title bar (`App::titlebar`); `title_bar` in `src/gui/view.rs` leaves room for the
Windows buttons through `chrome_insets`.

alpha.7: context per model in the options card (`ModelEntry::ctx`; None is Auto), used at the next start. A model that was
never tuned now starts with its drafter when that is switched on; before, `pick_settings` always left it out.

alpha.8: Auto on a model that was never tuned takes the largest context that fits, 16K to 128K (`server::grow_context`:
llama.cpp's `--fit-ctx`, capped with `--override-kv <arch>.context_length`). Muse IQ3_S on the 16 GB card here: 85K with
the drafter, 128K without, 104K with 1.5 GB more taken; 21.5 tok/s at 16K and at 128K alike.

alpha.9: the owner's PC warned of an overflow at 128K with 0.7 GB free and full speed. llama.cpp keeps working buffers in
system RAM on purpose (`CUDA_Host`, 84 MiB at 16K, 196 at 128K), which Windows counts as shared; `memory::overflow` now
leaves them out. Auto keeps 1 GB free and starts once more when layers or memory did not fit (`run::Attempt`). How much of
the owner's warning was real is not known: `ember status` shows the raw figure.

alpha.10: Mac (Apple chips) and Linux, and any graphics card: `gpu::backend` picks CUDA, Vulkan or Metal; without
nvidia-smi the card is read with the engine's `--list-devices` (so the engine is fetched before versions are shown), on
a Mac from the system's memory. Updates replace the `.app` or the AppImage in place (`install::elsewhere`). Two reviews
of all the code: 28 findings, all dealt with.
`ngram-mod` is on by default, with a drafter too (`server::with_repeats`, `StartRequest::guessing`): editing a file went
from 185 to 350 tok/s with the drafter and 20 to 209 without, new text is unchanged.

Released on 2026-12-25. Seen on GitHub's machines: engine, model, start, answer, stop on all three systems, the window on
Windows and Mac, and `ember update` from alpha.9 to alpha.10 on Windows, Mac and Linux. Not seen: AMD or Intel cards, and
Windows with a GPU (GitHub's Windows machine has none).
Next: nothing asked. Later: "Open opencode" button, engine update button, settings dialog, measuring inside Start.

alpha.11: three fresh agents (speed, app, bugs) went over everything; 11 bugs and 4 app findings fixed, and
`--spec-draft-n-ubatch 256` gives a drafter 52K context instead of 35K. Measured but not taken: `q8_0` context cache (twice
the context, quality not measured: the owner's call); shorter `ngram-mod` matches (most edits faster, one 29% slower);
`--checkpoint-min-step 1024` (12 s instead of 19 s after an old message changes, up to 3.8 GB of system RAM). Scripts and logs:
`/home/izno/.cache/ember-smoke/moved/agent-speed`. `cargo test` does not rebuild `target/debug/ember`: run `cargo build`.

alpha.12, all asked by the owner: Back goes one step (`back` in `src/gui/view.rs`); a companion that was left out is offered in the
options (`AppState::not_downloaded`, asks Hugging Face once per repository, only for models ember downloaded); options work
while the model runs, with "Restart now". opencode picks a logo from its own set by the model's `family`, which ember now
writes (`opencode::family`); ember's own logo cannot be shown there. 2.6.7 does not know "muse", so Muse is sent as "llama"
(both are Meta's); the next opencode knows it. Seen in opencode 2.6.7 on Linux. Images take 0 MiB of GPU memory: 13,853 MiB
with and without the projector, Muse IQ3_S at 16K with its drafter.

alpha.13: "Best drafter" in the options of a model, and `ember drafter` (`src/drafter.rs`). The owner wants no model or
drafter named in the code: Hugging Face is searched by the model's name up to its size (`hf::family_name`) and those of its
`base_model` pages; a drafter whose page names another model is left out, and its vector size must match. Tried on Qwen3-Coder
30B, Qwen3 8B, Qwen3.8 27B, Llama 3.1 8B, gemma 4 31B and Muse: each finds one to three. Three are measured at 16K beside the one in use, the rest
is deleted. The winner is `ModelEntry::best_draft`. A tune file now belongs to one drafter: with another one it is ignored.
Muse IQ3_S here: 56 tok/s instead of 47 and 0.7 GB less, with an 846 MB drafter, found in under 5 minutes. To watch:
llama.cpp PR 36131 (several guesses checked at once). The q8_0 context format stays off: the owner said no need.

Research of 2026-12-29 (4060 Ti, b13792, the 846 MB drafter; logs in `~/.cache/ember-smoke/moved/ram-probe`): ISTA's GSQ-RCO
IQ3_XXS of the base model takes about 1.5 GB less and reaches 128K, at 45 instead of 50 tok/s. Normal RAM only helps for the
embedding, the projector, saved prompts and the experts of MoE models. To check on Windows: llama.cpp issue 35752 (`--fit`
counts memory of other programs as free). llama.cpp issue 36051 (Muse with a drafter crashes on 74K to 190K prompts) did not
happen here with one prompt of 76K and one of 90K.

alpha.14: models of experts (MoE) bigger than the card. `gguf::Meta::has_experts` reads it from the file, before a download
from its first 64 KiB (`hf::has_experts`). `hf::Room` is the memory there is (card, margin, free RAM), `hf::fit_alone` gives
Shared, Slow or TooBig, `server::Experts` how it runs: `Cached` (`--moe-cache-fit`; only CUDA engines, and free RAM for the
whole file plus 4 GB, else the engine falls back to reading from the disk and is slow), `Split` (`--load-mode none`), and a
failed start tries the next simpler one. Auto context is 64K for them. Speeds in `docs/performance.md`. `State::shares_ram`
makes the memory band say "as planned". The window keeps the speed of finished answers (`ModelEntry::last_tps`) and names it
fast (25 up), usable (8 up) or slow (`gui::state::Pace`); a model used only from the command line gets none. Not measured:
Windows (how much pinned RAM it allows), AMD and Intel, MoE with a drafter.

Research of 2026-12-29, second round, not limited to llama.cpp (published figures, nothing run here): the new thing is the
model Qwen4-35B-A3B with an engine made for it. On an RTX 4080 SUPER (Somnius/Local-LLM-Coding-Benchmark) Strata wrote 217-253
tok/s (154-171 without its drafter) and llama.cpp 57-68, with another 3-bit file, no drafter and no expert cache; both solved
the coding tasks. Strata took 52 GB of RAM. FLYX (one Windows .exe, Apache-2.0) reports 255 on a 5070 Ti 16 GB. For Muse no
engine stands out. The Qwen4 files have a second part, an n-gram table that stays in RAM; `hf::fit_alone` counts it as part
of the model. Strata was measured here on Muse only. Next, if the owner wants it: FLYX, Strata and llama.cpp on Qwen4 here.

alpha.15 (the owner saw every version of AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF called too big): a second copy of a version in
another folder of the repository was added to its size (`hf::nearest` keeps the files nearest to the top, for the window and
`ember pull`), and Qwen4's word table (`per_layer_token_embd`, 11 to 20 GB) counted as memory. llama.cpp leaves it in the file
(`CPU_Mapped`), so `hf::in_memory` and `Version::in_memory` leave it out. Before a download it is only found in versions of
several files: the header of a lone file is too long to read. Split models are named without `-00001-of-00002` (new ones only).
The picker and the versions show the maker's logo (`src/gui/view/makers.rs`), chosen by `opencode::family`.

After alpha.15, on branch `flyx-engine` (cards of 8 GB): when no version fits on the card alone, the best fit is the largest model
of experts that runs well with normal RAM (`hf::best_fit`), and one that is too big says how much free RAM it needs and how much
there is. Tried with 8 GB of the 4060 Ti held by another program: Qwen4 UD-IQ3_XXS at 64K gives 25 to 27 tok/s, with 12.3 GB in RAM.

FLYX 0.4.3 measured on 2026-12-29 (4060 Ti 16 GB, Qwen4-35B-A3B-abliterated UD-IQ3_XXS, 64K, temperature 0; scripts and logs in
`~/.cache/ember-flyx`), tok/s for code / talk / a question on 18K tokens / reading: llama.cpp as ember starts it 44 / 44 / 42 / 730,
its best (`--moe-cache-fit --spec-type draft-mtp,ngram-mod`) 63 / 58 / 54 / 1258, FLYX with its own defaults 137 / 97 / 120 / 2597 and
without drafts 69 / 59 / 58. A chat of three turns up to 35K: 54 s against 28 s; FLYX fell to 47 tok/s in one turn (its open issue
783). FLYX took 15 to 17 GB of RAM. It cannot open Muse IQ3_S yet (`llama4` tokenizer, fixed on its main after 0.4.3); Muse on
llama.cpp with the 1.57 GB drafter: 43 / 32. ember does not use the drafter built into Qwen4 files (`draft-mtp`) yet: 62 instead
of 44 for code, level for talk. Not tried: FLYX on Windows.

Open for the owner: signing for Windows, and an Apple developer account ($99 a year) for the Mac warning. SignPath Foundation is free for open source, but the owner must apply.

Checked on alpha.1: fmt, clippy on Linux and the Windows target, 173 tests, cargo deny, both release
builds; a real run on Linux (start in 13 s, 39 tok/s, stop frees the GPU in 1 s, nothing left running); under Wine
`ember.exe --version` and `status`. Not done: start and stop seen on real Windows, a second reader's review of the branch.

Next after that: measuring inside Start, engine update button, settings dialog, "Open opencode" button.
Known: `src/proc.rs` has one `allow(unused_mut)` for non-Windows builds. With a 65,536 context on a card with
1.1 GB taken, one of 53 layers runs on the CPU and the window says so.

alpha.16 (branch `settings`): the settings page (`src/gui/view/settings.rs`, the gear) holds what counts for all models:
`Config::defaults`, `vram_cap_mib` (None is Max), `safety_mib`, and shows ember's version, the engine and the models folder.
A model's `ctx`, `images` and `drafter` are None while it follows the defaults (`paths::AUTO_CTX` is its own "Auto");
`models::as_set` is the one place that merges them, and `models::resolve` returns the merged entry. `models::settle_old`
runs once for a config of alpha.15 or older, so what was switched off stays off. The limit lives in `hf::Room::within`:
`avail()` is what a model may take, `margin()` what the engine must leave free. `run::start` refuses `Fit::TooBig`, and a
chosen context that pushed layers off the card although the model alone has room; `--force` starts anyway. Tried on the
4060 Ti: limit 8 GB, Muse IQ3_S took 7.7 GB (32 of 53 layers, 3.5 tok/s) and Qwen4 IQ3_XXS 7.9 GB (16.8 tok/s); limit
2 GB, Qwen4 refused; default context 128K, Muse with its drafter refused.

alpha.17 (branch `settings-icon`): `Fit::Slow` is gone. An ordinary model that is bigger than the free part of the card is
`TooBig` and refused; after a load, `run::start` also stops one that left layers off the card (Auto too), unless `--force`
or engine arguments were given. The window refuses a chosen context beforehand when `forecast` says it needs more than is
free. Updates: `gui::LOOK` (6 h) sends `LookForUpdate` and `LookForEngine`; both live in `state::Update<T>`.
`engine::newer` compares build numbers; `EngineEntry::fetched_unix` decides when the title bar proposes one (7 days,
because llama.cpp publishes dozens of builds a day). Old engines stay on the disk (870 MB each with CUDA).
The gear is `GEAR` in `src/gui/view.rs`: Rune has no gear with teeth.

alpha.18 (branch `flyx`): FLYX (`enwove/flyx`) beside llama.cpp, plan `docs/superpowers/plans/2026-12-29-flyx-engine.md`. `paths::Kind` says
which engine something is; `Config.engine` is the active llama.cpp and `Config.flyx` the active FLYX. `run::Launch` holds one
start; `with_the_best_engine` (`src/race.rs`) chooses. A `Race` is kept in the model's entry and counts until a version, the drafter or
the context changes. FLYX has to be 25% faster, use a tool, have three quarters of llama.cpp's context, and leave 3 GB of RAM (the plan said 4; it keeps 4 free by itself with
`--ram-reserve`, and 3 is where that has clearly failed). `src/flyx.rs` has its arguments and reads `/v1/telemetry`. Its own files go to
`flyx/` in ember's folder. Measured in the window on the 4060 Ti: Qwen4 UD-IQ3_XXS 108 against 41 tok/s. FLYX 0.4.3 cannot open
Muse ("unsupported tokenizer pipeline"); its next release should: "Update FLYX" fetches it and the next start compares again.
To try FLYX here, run ember in bwrap with the home folder hidden: it is somebody else's program.
Leaderboard links are `rankings` and `listings` in `src/gui/view/add.rs`, chosen by the owner; Hugging Face's `hardware=` slug comes
from `Gpu::on_hugging_face`, and localaimoa.com only knows 8, 12, 16, 24 GB and so on.
Not tried: FLYX on Windows, a real 8 GB card, the links on a Mac.

alpha.19 (branch `ram-bar`): a bar for normal RAM under the one for the card (`ram` in `src/gui/view/memory.rs`, `AppState::ram_strip`), only for a
model with a part there by design (`shares_ram`). `State::ram_mib` is what free RAM lost while the model loaded, because the engine's log
leaves parts out; `ModelEntry::last_ram` keeps it per engine for the forecast, which says "at least" until there is one. FLYX takes more when more
is free (5.3, 8 and 13 GB for the same file here). An image projector in RAM of a model that fits has no bar. Known: the window opens on
the running model or the first in the list, not on the CLI's default; a `ember stop` in a terminal shows as "stopped on its own" in an open window.
FLYX and Muse: see docs/performance.md; the `llama4` tokenizer is fixed on FLYX's main (their #752), not in 0.4.3.

alpha.20 (branch `auto-update`): the switch "Update automatically" (`Config::auto_update`, off by default) lets `AppState::update_unasked` press the
update after any message, once no model runs, nothing downloads and no page or menu is in use. `Config::installed` holds the version last installed, so
a setup that does not work is not run for ever. Engines are left out on purpose (870 MB each, and a new comparison). The dot on the gear is
`has_update`: also for a llama.cpp the title bar does not offer yet, so it is there on most days. Tried with a copy that called itself alpha.18 and
took the published alpha.19 on Linux; not tried on Windows or a Mac.

alpha.21 (branch `no-debt`): the audit of 2026-12-30, `docs/superpowers/plans/2026-12-30-no-debt.md`: 21 bugs, rustls, NVML, downloads
over eight connections, a newer Rune, `opt-level = 3`. The owner: "size doesn't really matter what matters is performance". The Windows setup
is ember itself under another name; `scripts/smoke-setup.sh` updates the published release with it on GitHub's machine. Never tried: "Best
drafter" on Windows with an NVIDIA card (black console windows), AMD and Intel cards, a Mac by hand, the drafter search on a model with a
drafter inside. With two NVIDIA cards "it fits" can be wrong (`docs/install.md`, `gpu_index`).

alpha.22 (branch `engine-updates`; the owner on 2026-12-31: "auto updates needs to handle even ember i was asking for one for each"):
ember, llama.cpp and FLYX each have their own "Automatic" switch in Settings (`Config::auto_update` is ember's, as in alpha.20, and
`Config::auto_engines`; all off by default; `AppState::update_unasked`, `engine::update`). `Newer::unasked` says when an engine may be taken
(`engine::goes_on`: not when the user chose a build by hand, or the new one did not run here before). The bar for normal RAM now also shows for a model of experts that has too little of it free (`forecast_as_set`).
A fresh reader compared alpha.20 with alpha.21; what it had lost is back: the Windows setup installs without Rune's own window (`--quiet`; Rune then
gives no reason when it fails), a start waits for a cancelled one of the same ember (`run::Turn`), no "Cannot start" while another model loads,
small blocks on a slow line (`download::State::block`), an expired GitHub token is left out, `setup.exe` is a setup. Left as it is: a model with a drafter
that was running during the update from alpha.20 does not offer "Start without the drafter" if it then crashes. Not known: NVIDIA drivers older than 510.
FLYX writes several GB to the system's temporary folder; when that is full it does not start and ember notes llama.cpp as the engine of that model.

alpha.23 (branch `ram-always`; the owner: "still don't see ram usage when i choose the ram model", "we need to have harmonized stuff"): the
bar for normal RAM no longer depends on a guess. `meter` in `src/gui/view/memory.rs` draws both memories alike, always (a Mac has one), and
`preview` does so for a version on "Add a model". What an engine takes of RAM beside a model that the card holds is kept in
`ModelEntry::last_ram_beside`. Before the first start the image projector counts as RAM (`ModelInfo::images_bytes`). Why the owner's bar was missing was never seen: alpha.20 and alpha.22 showed the same here with stand-ins of
their Qwen4-35B-A3B-Uncensored files (IQ2_XS fits the card, so it had none; IQ3_S and Q4_K_M had one). Trying a start in the window links the model
into the real `~/.config/opencode`: put it back afterwards.

alpha.24 (branch `flyx-ram`; the owner on 2026-12-31, of Qwen4 `AD-IQ2_XXS` with "0.8 GB" of RAM: "this is wrong this model takes a lot of ram to
work"): where there is room FLYX keeps a second copy of the experts in normal RAM, also when the card holds the model (`Room::on_flyx`,
`AppState::ram_least`). Measured with that file here, table on the disk: 9.5 GB of which 9.3 are pinned, the same with `--ram-reserve` 2.5;
0.3 pinned with 9 or with `--backend-opt pinned_host_mb=1500`, and then 58 instead of 104 tok/s after a prompt of 54,000 tokens. FLYX's
`--ple auto` adds the word table (10.7 GB) on Linux only, as its server.md says; not measured here, too little RAM. The projector is on the disk with FLYX. Through ember: 9904 MiB said, 9767 taken. An alpha.24 with llama.cpp b13844 went
to b13846 by itself. Not tried on a Windows PC: `--load-mode none`, the overflow warning with FLYX. Muse IQ3_S with its
projector on llama.cpp: 3.7 to 3.8 GB on Linux, also after four chats. On Windows llama.cpp cannot let go of a mapped file (`unmap_fragment` is
empty there), so a model without a word table is started with `--load-mode none` (`server::keeps_the_file`): known from its source, not tried on
Windows. What FLYX keeps on purpose is Windows' own number after loading plus what the chat grew by (`server::on_purpose`). The owner: "we want
our thing to always ship latest": `Config::newest_engines`, both by default (alpha.22's `auto_engines` is no longer read), without the wait of a
week, and `Race::counts` outlives a new llama.cpp.

Signing is parked, the owner's word of 2026-12-31 ("No signing for now but keep the code and all"): updates signed with minisign are finished on
the branch `signed-updates`, which compiles once the owner has made `minisign.pub`; its `HANDOFF.signed-updates.md` says how to go on. Windows
through SignPath: `docs/superpowers/plans/2026-12-30-signing.md`.

Things learnt: stop needs `server::reap` (20 s hang without it). A window fully covered on Wayland gets no frames.
`release_gpu_when_closed` is on since Rune `5f6a44be`; the one before crashed in the tray with it. Sizes are GiB written "GB".
Remove deletes files only when asked, only under ember's `models/`, never a file another model uses.
Engine test downloads were deleted on 2026-12-24 at the owner's word; the benchmark script and result files are
kept in `/home/izno/.cache/ember-smoke/scratch/engines-notes/harness`.

Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first):
    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    scripts/snaps.sh    # every screen to target/snaps/
