# ember GUI: design

Date: 2026-12-24. Status: approved by the owner on 2026-12-24, with the window drawn on the GPU.
Plan for the first delivery: `docs/superpowers/plans/2026-12-24-gui-first-delivery.md`.

## Intent and why

ember 0.1.0 is a command-line tool. The owner wanted a Windows desktop app from the start: he is leaving
Jan (a desktop GUI) because its bundled engine lagged, and "the whole point of it is the GUI". The engine
handling, tuning, downloads and opencode link built in 0.1.0 are kept; this design puts a window on top of
them and makes the window the product.

What makes this app worth having over Jan is not chat. It is that a 16 GB card shared with other programs
is a tight budget, and ember measures what actually fits and runs fastest. The window must make that
budget visible and make the measured trade-off (speed against context) a one-click choice.

## Goals

- Double-click `ember.exe`, see the models, press Start, see it running and how fast. Press Stop, GPU
  memory is free. No terminal needed for anything.
- Always show where the card's memory goes, before and after starting, and warn before a start that
  would overflow into system RAM.
- Tuning is watchable and cancellable, and ends in named choices with real numbers, not one hidden pick.
- Finding and downloading a model (including uncensored ones) shows which file fits this card.
- Getting a newer engine build is one button, and going back is one button.
- Using the running model in opencode is one button, with the asking agent.
- One file to download, no installer, no extra installs. Windows 11 first; Linux builds too.

## Non-goals (this version)

- Chat of any kind. Searching Hugging Face inside the window. The terminal version of opencode.
- Several models at once, remote access, multi-GPU.
- An installer, auto-update of ember itself, code signing.

## Anti-goals

- Anything that starts with Windows, or keeps running after the user said stop.
- A window that itself takes a meaningful share of the GPU memory it is supposed to protect.
- A pretty shell over the CLI that still makes the user think in flags.
- Blocking the window during long work (tune, download, engine install).

## Constraints

- Target: Windows 11 x64, RTX 4080 SUPER 16 GB, other programs using 1 to 2.5 GB of it.
- Built and tested from Linux (cross-build with cargo-xwin); the owner's PC cannot be reached.
- Refusals are removed in the test model, so the opencode agent must ask before commands and edits.
- The owner's Rust rules: strict clippy set, `cargo deny`, no new dependency without a pinned version.

## Approaches considered

1. **Rune** (github.com/anomalyco/rune, MIT, by the makers of opencode). Native GPU-rendered Rust UI
   toolkit with a component kit (sidebar shell, tables, charts, progress, dialogs, toasts, streaming
   Markdown, text area, tray, native file dialogs, file drop). Every app can render headless to PNG and be
   driven by scripted input, so screens can be checked and shown to the owner from Linux. Has a CPU
   painter and GPU adapter choice. Cost: pre-release (first commit October 2026), used by pinning a git
   revision; APIs may change between revisions; needs Rust 1.99.1.
2. **egui/eframe 0.38.1**. Mature, one exe, cross-builds easily. Plain look, no component kit of this
   level, screenshots from Linux need extra work.
3. **Tauri**. Web front-end in WebView2. Best-known look, but two languages, a Node toolchain, and
   building the Windows app from Linux is experimental.

Picked: **Rune**, proposed by the owner. Reasons: the kit covers every screen below, headless PNGs let
the work be verified without Windows, and it is the same toolkit the opencode desktop app is built with.
The pre-release risk is taken on purpose and contained by pinning one revision and by keeping all
ember logic out of the UI layer (see "Shape of the code").

### What was checked about Rune on 2026-12-24 (revision fe9b5cfd, 23 Dec 2026)

- Its smallest example, as a stand-alone project depending on the pinned git revision, builds on Linux
  with Rust 1.99.1 in about two minutes (79 packages in the lock file) and renders to a PNG with no
  display (`--snap`).
- The same project cross-builds with cargo-xwin to one Windows exe of 25 MB that needs only Windows'
  own system libraries once the C runtime is linked statically.
- A Rune window (the small example) holds 21 MiB on the NVIDIA card, measured with `nvidia-smi` on Linux,
  and the same after 20 s at rest. With no GPU adapter offered it stays on Rune's CPU renderer and holds
  nothing on the card, which is the fallback when the card has no room for the window.
- Not checked: the window on real Windows, and the memory of ember's full window (more text and
  components than the example).

### What the measurements say the window must surface

On the test card (RTX 4060 Ti 16 GB) the same model gave: `Q3_K_M` 19 tok/s plain, 28 tok/s with the
drafter but only at 16k context with one layer pushed off the GPU; `IQ3_S` (1.2 GB smaller) 21 tok/s
plain and 40 tok/s with the drafter at 65k context, everything on the GPU. The choice of file and the
room left for the drafter decide the speed far more than any flag. That is why Download marks a "best
fit" file and why profiles show spare memory.

## What the owner sees

Scope set by the owner on 2026-12-24: **the window downloads models and starts them. Nothing else.** He
uses the running model from opencode or any other client himself. So there is no chat, and measuring,
engine updates and settings are kept out of the way. Two things leave the window on purpose: a button
that opens the opencode desktop app, and links that open Hugging Face listings in the browser.

One window, about 900 x 620, dark or light following Windows. Two pages, Models and Download, and a
memory strip that is always visible at the bottom. Example with the measured `IQ3_S` figures and 0.9 GB
held by other programs:

```
+------------------------------------------------------------------------+
| ember      [ Models ]  [ Download ]              engine b13681  [gear] |
|------------------------------------------------------------------------|
| Muse-Glimmer 1.5 30B · IQ3_S     12.5 GB   images · drafter            |
|   (*) Fastest       40 tok/s · 65k context · drafter   leaves 0.7 GB   |
|   ( ) Most context  21 tok/s · 131k context            leaves 1.9 GB   |
|   [   Start   ]                                                 [...]  |
|------------------------------------------------------------------------|
| gemma-3-4b-it · Q4_K_M           2.5 GB    images     not measured     |
|   [   Start   ]                                                 [...]  |
|------------------------------------------------------------------------|
| [ Add a file from disk ]                                               |
|------------------------------------------------------------------------|
| GPU 16 GB [other 0.9][model 11.7][context 0.6][drafter 1.9][free 0.7]  |
+------------------------------------------------------------------------+
```

When other programs hold too much for the drafter, the choices change instead of greying out, and one
line says what is being missed:

```
|   (*) Fastest       21 tok/s · 65k context             leaves 1.1 GB   |
|   ( ) Most context  21 tok/s · 131k context            leaves 0.2 GB   |
|   Free 1.2 GB of GPU memory to get 40 tok/s instead of 21.             |
|   Holding it now: chrome 1.1 GB · discord 0.4 GB · steam 0.3 GB        |
```

The running model's row:

```
| Muse-Glimmer 1.5 30B · IQ3_S     RUNNING · 40.3 tok/s · up 12 min      |
|   context 3,120 of 65,536 used   http://127.0.0.1:9931/v1  [copy]      |
|   [   Stop   ]     [ Open opencode ]                                   |
```

### Models

- One row per model: name, size, what it has (images, drafter), and its Start button.
- A measured model shows two choices **computed from what fits right now**, never greyed out: "Fastest"
  and "Most context", each with speed, context, whether the drafter is used, and the memory it leaves
  free. When both are the same result, one line is shown. They are recomputed when the memory held by
  other programs changes (checked every few seconds while the window is visible and no model runs). The
  last choice per model is remembered.
- **The locked gain.** When a faster measured result exists but does not fit now, a line says what
  freeing memory would buy and lists the programs holding GPU memory, largest first (from Windows'
  per-process GPU counters; the amount only if they cannot be read).
- **Measuring is part of Start, not a page.** The first Start of a model asks once: "Measure first
  (about 8 minutes, recommended)" or "Start now with safe defaults". Measuring shows the runs as they
  finish (settings, tok/s, GPU memory) with the time left and Cancel, then starts the model. Cancel stops
  the engine at once; a cancelled measurement never replaces an earlier complete one. "Measure again"
  is in the row's [...] menu, next to Remove.
- Start shows the load in steps (engine, model, ready). Stop is always one click and reports the memory
  given back. Only one model runs at a time: Start on another row offers "Stop X and start Y".
- The running row shows speed of the last answer, context used, the local address with a copy button,
  and **Open opencode**: it writes the asking agent into opencode's config, then opens the opencode
  desktop app (the window, never the terminal version), through the link scheme its Windows setup
  registers (`opencode://`). If the desktop app is not installed, the button says so and links to its
  download page.
- If the engine dies, the row says so with the last log lines and offers "Start again" and, when the
  drafter was on, "Start without the drafter".
- "Add a file from disk" opens the Windows file dialog; dropping a `.gguf` on the window does the same.
  The projector and drafter in the same folder are picked up, and shown so the owner can correct them.
- Remove unregisters a model and offers to delete the file only when ember downloaded it.

### Download

The owner browses on Hugging Face itself and brings the model back by pasting it.

```
| Find a model on Hugging Face (opens your browser):                     |
| [ Trending ] [ Trending uncensored ] [ Trending abliterated ]          |
| [ Most downloaded uncensored ] [ Newest ]                              |
|------------------------------------------------------------------------|
| Paste a model:  [ https://huggingface.co/AtomicChat/Muse-Glimmer-1.5…] |
|------------------------------------------------------------------------|
| AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF        images · drafter|
|   ( ) Q4_K_M   17.9 GB   too big           [################....]      |
|   ( ) IQ4_XS   15.2 GB   tight             [###############.]          |
|   ( ) Q3_K_M   13.7 GB   fits              [#############...]          |
|   (*) IQ3_S    12.5 GB   fits with drafter [############....] BEST FIT |
|   [x] image projector 3.9 GB     [x] drafter 1.6 GB                    |
|   [   Download   ]                                                     |
```

- **Links to Hugging Face.** Buttons that open the browser on Hugging Face's own listing, already
  filtered to GGUF files: Trending, Trending uncensored, Trending abliterated, Most downloaded
  uncensored, Newest. ember does not show search results itself.
- **Paste a model.** One box that takes a Hugging Face link (to the model, its file list or one file) or
  a plain `owner/name`. ember then lists that model's versions with size and a fit bar, labelled as an
  estimate, and marks one "Best fit for your card": the largest version expected to fit together with
  its drafter and the safety margin, else the largest that fits alone. "Your card" means the card minus
  what other programs typically hold: the median ember has seen at its own starts, or 2 GB before there
  is any history. A link to a single file preselects that version.
- When the Download page is opened and the clipboard holds a Hugging Face model link, the box offers it.
- Projector and drafter are ticked by default when the model has them.
- Download shows speed and time left in a strip that stays visible on both pages; it can be cancelled and
  resumes where it stopped. When it finishes the model is in Models, ready to Start.
- A model that is not GGUF, is gated, or does not exist gets a plain message saying which.

### The memory strip

- Always visible. Segments: other programs, model, context cache, drafter, image projector (when on the
  GPU), working buffers, free. A mark shows the safety margin. Before Start it previews the selected
  choice from what was measured; after Start it shows real use.
- The split comes from the engine's own memory report at load, saved with every measured run. What the
  report does not account for is the "working buffers" segment.
- A choice that does not fit is described truthfully before Start: "will run slower, part on the CPU".
- While running, if shared GPU memory used by the engine grows after loading, the strip turns red and a
  banner offers "Restart with a smaller choice" and "Stop".

### Engine and settings (out of the way)

- The engine is fetched on the first Start, with a progress bar. The top bar shows the active build.
  When a newer one exists it shows "b13702 available" as a button: one click installs and switches, and
  the models then say "not measured on this build". Going back to a previous build is in the gear menu.
  Measured results are kept per build.
- The gear opens one small dialog: safety margin, smallest context, port, what closing the window does,
  "Open ember's folder", previous engine builds, and the three-step note on NVIDIA's "Prefer No Sysmem
  Fallback" setting with the engine's path to copy.

### Rules

- Nothing starts with Windows. No background service. One ember window at a time.
- **The window is drawn on the GPU** (owner's choice, for Rune's full look: glass, blur, smooth motion).
  It costs a few tens of MiB of the card (21 MiB measured for Rune's small example on Linux; ember's own
  window is measured and reported with the first screenshots). That memory is taken when ember opens,
  before any model loads, so it is counted with the other programs when ember works out what fits. The
  window redraws only when a shown value changes. If the card cannot give it a surface, it falls back to
  Rune's CPU renderer and still opens.
- **Closing the window.** With a model running it asks once: "Stop the model and quit" (default) or "Keep
  it running"; kept running means a tray icon with Show and Stop, and the tray icon exists only then.
  With a measurement running it asks "Stop measuring and quit" or "Stay". With a download running it
  asks "Quit (the download resumes next time)" or "Stay".
- **One GPU job at a time.** Measuring needs the card to itself. Downloads and engine installs run
  alongside anything.
- The window never blocks: measuring, downloading and installing run in the background with progress
  and Cancel.
- No console window ever flashes: every helper program ember runs is started hidden.
- First run with nothing set up: the Models page shows "Add a model file you already have" (drop target
  and button) and "Find one to download".

## Shape of the code (decided here, details left to the builder)

- The existing modules (engine, models, tune, hf, server, gpu, opencode, paths, gguf, http) become a
  UI-free core. Today they print to the terminal; they will instead report through one event channel
  (step started, progress, result, warning, done) and take a cancel signal. Cancelling a measurement
  kills the engine process, because a request can otherwise block for minutes. The CLI prints those
  events; the GUI turns them into state.
- Background jobs must not overwrite each other's settings: a job reloads the config and merges its own
  change at the moment it saves.
- The engine's memory report (model, context, working memory, per device, and the same for the drafter)
  is parsed from its log at load and stored in each measured result. Measured results are stored per
  model and per engine build.
- Live figures come from the engine's `/slots` endpoint (on by default in b13681).
- The GUI is one module tree on top: state, one view function per page, and a worker thread per long
  job. No ember logic in views.
- Tests: the core keeps its unit tests. Each page gets a headless test that drives it with a fake core
  (no GPU, no network) and a PNG snapshot per page and state, which is also what the owner is shown.
- Rune is pinned to one git revision; bumping it is a deliberate change with the snapshots as the check.
  The project moves fast (about 100 commits in 30 hours, pull requests not accepted), so an urgent fix
  would mean carrying a fork. If the first delivery shows the toolkit misbehaving on the owner's PC, the
  fallback is egui on the same core.

## Delivery

- **One file.** `ember.exe` stays a console program with a manifest setting
  (`consoleAllocationPolicy=detached`) that tells Windows 11 24H2 and later not to open a console when it
  is started from Explorer, while it still behaves normally in a terminal. On an older Windows 11 a
  console would appear on double-click; ember hides it at once there. With no arguments it opens the
  window; with arguments it is the command line of 0.1.
- **First delivery is a real slice that is also the Windows check**: the window, the Models page with
  Add file, Start and Stop on the owner's existing model, the memory strip, the close question and the
  tray icon. It exercises everything that cannot be tested from Linux (window, file dialog, drop, tray,
  hidden helper programs, GPU drawing and what it holds on the card). The owner runs it and says what he sees before the rest is built.
- Then: (2) measuring inside Start, the two choices and the locked gain; (3) Download; (4) engine
  update button, gear dialog, Open opencode. Screenshots rendered on Linux go to the owner with each exe.

## Reviewed

An independent review (Opus 5.6, 2026-12-24) read the first draft against the code and the Rune
repository. Taken from it: choices computed from what fits now plus the locked-gain line; corrected
mock-up numbers; one exe through the console allocation manifest; the first delivery as the Windows
check; CPU drawing by default (later overruled by the owner, see the decisions); rules for closing and for jobs that collide; results per build and safe
cancel; "Start without the drafter"; the overflow-protection note; hidden helper programs; config
merging. It confirmed the Rune pieces used here exist for Windows at the pinned revision (table,
progress, dialog, toast, tray, file dialog, file drop, single instance). The owner then narrowed the
scope to download and start, which removed the sidebar, the separate Run, Engine and Settings pages,
"Open chat" and the opencode folder picker.

## Decisions the owner made

- Framework: Rune (his proposal).
- Scope: download and start only. No chat, in the window or planned.
- opencode: an "Open opencode" button that opens the desktop app, not the terminal version.
- Drawing: on the GPU, for the full look; the small cost in GPU memory is accepted (the review had
  proposed CPU drawing).
- Finding models: links out to Hugging Face listings (trending, trending uncensored and so on) and a
  paste box that lists a model's versions to choose from. No search inside ember.

## What cannot be checked from here

- The window on real Windows 11 (the tray icon, the file dialog, drag and drop, the no-console start).
  Wine can show that it starts, not that it looks right. The first delivery exists to check this.
- The list of programs holding GPU memory, which needs Windows' per-process GPU counters.
- "Open opencode": that the desktop app's `opencode://` link opens it, and that the desktop app shows the
  agent ember writes (opencode's docs say the config applies to the desktop app too; not run here). What
  the link accepts beyond opening the app has to be read from opencode's source when this is built.
- The overflow banner, which depends on a Windows performance counter that has never run on real Windows.
