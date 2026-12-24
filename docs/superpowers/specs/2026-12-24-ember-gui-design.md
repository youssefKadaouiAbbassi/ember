# ember GUI: design

Date: 2026-12-24. Status: draft, waiting for the owner's approval.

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

- A full chat client (history, personas, prompt library). See "Chat" under open decisions.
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
  nothing on the card. So "never use the main GPU" is a real setting, not a hope.
- Not checked: the window on real Windows, and the memory of ember's full window (more text and
  components than the example).

### What the measurements say the window must surface

On the test card (RTX 4060 Ti 16 GB) the same model gave: `Q3_K_M` 19 tok/s plain, 28 tok/s with the
drafter but only at 16k context with one layer pushed off the GPU; `IQ3_S` (1.2 GB smaller) 21 tok/s
plain and 40 tok/s with the drafter at 65k context, everything on the GPU. The choice of file and the
room left for the drafter decide the speed far more than any flag. That is why Download marks a "best
fit" file and why profiles show spare memory.

## What the owner sees

One window, about 1000 x 680, dark or light following Windows. A sidebar on the left, the page on the
right, and a memory strip that is always visible at the bottom. Example with the measured `IQ3_S` figures
and 0.9 GB held by other programs:

```
+-----------+----------------------------------------------------------+
| ember     |  Run                                                     |
|           |  Model [ Muse-Glimmer 1.5 30B · IQ3_S            v ]     |
| > Run     |                                                          |
|   Models  |  +---------------------+  +---------------------+        |
|   Download|  | FASTEST          (*)|  | MOST CONTEXT     ( )|        |
|   Engine  |  | 40 tok/s            |  | 21 tok/s            |        |
|   Settings|  | 65k context         |  | 131k context        |        |
|           |  | drafter on          |  | no drafter          |        |
|           |  | leaves 0.7 GB free  |  | leaves 1.9 GB free  |        |
|           |  +---------------------+  +---------------------+        |
|           |                                                          |
|           |  [        Start        ]      measured on build b13681   |
|-----------+----------------------------------------------------------|
| GPU 16 GB [other 0.9][model 11.7][context 0.6][drafter 1.9][work 0.2][free 0.7] |
+-----------+----------------------------------------------------------+
```

The same page when other programs hold 2.3 GB, so the drafter no longer fits:

```
|  +---------------------+  +---------------------+                    |
|  | FASTEST          (*)|  | MOST CONTEXT     ( )|                    |
|  | 21 tok/s            |  | 21 tok/s            |                    |
|  | 65k context         |  | 131k context        |                    |
|  | no drafter          |  | no drafter          |                    |
|  +---------------------+  +---------------------+                    |
|  Free 1.2 GB of GPU memory to get 40 tok/s instead of 21.            |
|  Holding it now: chrome 1.1 GB · discord 0.4 GB · steam 0.3 GB       |
```

While a model runs, the Run page becomes:

```
|  Running  Muse-Glimmer 1.5 30B · IQ3_S      up 12 min                |
|  40.3 tok/s (last answer)     context 3,120 of 65,536 used  [=     ] |
|  http://127.0.0.1:9931/v1  [copy]                                    |
|  [  Stop  ]   [ Open chat ]   [ Use in opencode ]   [ Log ]          |
```

### Run (the home page)

- A model picker and two cards, **computed from what fits right now**, never greyed out: "Fastest" and
  "Most context". Each shows speed, context, whether the drafter is used, and the memory it leaves free.
  When both are the same result, one card is shown. The cards are recomputed whenever the memory held by
  other programs changes (checked every few seconds while the window is visible and no model runs).
- **The locked gain.** When a faster measured result exists but does not fit now, a line says what
  freeing memory would buy ("Free 1.2 GB to get 40 tok/s instead of 21") and lists the programs holding
  GPU memory, largest first. The list comes from Windows' per-process GPU counters; if they cannot be
  read, the line shows the amount only.
- The owner's last choice of card per model is remembered. "Custom" (context, cache precision, drafter,
  image input) stays available for the rare manual case.
- A model that was never measured shows one card, "Safe defaults", and a button to measure it.
- Start shows the load in steps (engine, model, ready) and then the running view. Stop is always one click
  and reports the memory given back.
- While running: speed of the last answer and context used (read from the engine every second while
  visible), the local address with a copy button, Open chat (the engine's own chat page in the browser),
  Use in opencode, and Log (a drawer with the engine log, live).
- If the engine dies, the page says so with the last log lines and offers "Start again" and, when the
  drafter was on, "Start without the drafter" (llama.cpp has open crash reports for this drafter on
  Windows).
- **Use in opencode** writes the asking agent as today, says what it did, and offers "Open opencode in a
  folder" with a folder picker.

### The memory strip

- Always visible. Segments: other programs, model, context cache, drafter, image projector (when on the
  GPU), working buffers, free. A mark shows the safety margin. Before Start it previews the selected
  card from what was measured; after Start it shows real use.
- The split comes from the engine's own memory report at load, saved with every measured run. What the
  report does not account for (the measured total minus the report) is the "working buffers" segment.
- Before Start, a choice that does not fit is described truthfully: the engine moves layers to the CPU,
  so the message is "will run slower, part on the CPU", not "will overflow".
- While running, if shared GPU memory used by the engine **grows after loading** (another program took
  memory), the strip turns red and a banner offers "Restart with a smaller profile" and "Stop".

### Models

- One row per registered model: name, size, what it has (images, drafter), headline measured numbers,
  the build it was measured on. Actions: Start, Measure, Remove (unregisters; offers to delete the file
  only when ember downloaded it).
- "Add a file" opens the Windows file dialog; dropping a `.gguf` on the window does the same. The
  projector and drafter in the same folder are picked up, and shown so the owner can correct them.
- **Measure** opens a live view: the list of runs with the current one in progress, each result landing
  in a table (settings, tok/s, GPU memory, note), time left, and Cancel.
- Cancel stops the engine at once. The run in progress is dropped, not recorded as a failure, and a
  cancelled measurement never replaces an earlier complete one.
- Results are kept per engine build, so going back to an older build brings its numbers back.

### Download

- A search box, an "Uncensored only" switch, sort by trending or downloads. Results show repository,
  downloads, last update, and whether it takes images.
- Opening a repository lists its files with a fit bar per file, labelled as an estimate (file size plus
  allowances; only a measurement is exact), and marks one "Best fit for your card": the largest file
  expected to fit together with its drafter and the safety margin, else the largest that fits alone.
  "Your card" here means the card minus what other programs typically hold: the median ember has seen
  at its own starts, or 2 GB before there is any history.
- Download shows speed and time left in a strip that stays visible on every page; it can be cancelled and
  resumes where it stopped. Projector and drafter are ticked by default when the repository has them.
- When it finishes: "Measure now" and "Start".

### Engine

- The active build and its date. On opening the page ember checks for a newer build in the background
  and shows "b13702 is available (3 hours old)" with "Install and switch".
- Installed builds with Use and Remove. After a switch, the cards say "not measured on this build" and
  offer to measure.
- **Overflow protection card.** Explains the NVIDIA "Prefer No Sysmem Fallback" setting in three steps,
  with the path of the active `llama-server.exe` and a copy button, and reappears after each new build
  (each build is a new program for that setting).
- A custom llama.cpp build is added from the command line only.

### Settings

- Safety margin, smallest context, port, what closing the window does, where ember keeps its files
  (with "Open folder").

### Rules

- Nothing starts with Windows. No background service.
- One ember window at a time; starting it again brings the first to the front.
- **The window holds no GPU memory.** It is drawn on the CPU (Rune's CPU renderer, no Direct3D device),
  and redraws only when a shown value changes.
- **Closing the window.** With a model running it asks once: "Stop the model and quit" (default) or "Keep
  it running"; kept running means a tray icon with Show and Stop, and the tray icon exists only then.
  With a measurement running it asks "Stop measuring and quit" or "Stay". With a download running it
  asks "Quit (the download resumes next time)" or "Stay".
- **One GPU job at a time.** Measuring needs the card to itself: while a measurement runs, Start is
  disabled and says why; pressing Measure while a model runs offers "Stop the model and measure".
  Downloads and engine installs run alongside anything.
- The window never blocks: measuring, downloading and installing run in the background with progress
  and Cancel.
- No console window ever flashes: every helper program ember runs (nvidia-smi, the engine, opencode's
  version check) is started hidden.
- First run with nothing set up: a single page, "Add a model file you already have" (drop target and
  button) or "Find one to download". The engine is fetched on first Start, with a progress bar.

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
- **First delivery is a real slice that is also the Windows check**: the window, the Run page with Add
  file, Start and Stop on the owner's existing model, the memory strip, the close question and the tray
  icon. It exercises everything that cannot be tested from Linux (window, file dialog, drop, tray,
  hidden helper programs, CPU drawing). The owner runs it and says what he sees before the rest is built.
- Then: (2) Measure with live table and Cancel, cards and the locked gain; (3) Download; (4) Engine,
  Settings, opencode folder picker. Screenshots of each stage rendered on Linux go to the owner with
  each exe.

## Reviewed

An independent review (Opus 5.6, 2026-12-24) read this design against the code and the Rune repository.
Taken from it: cards computed from what fits now plus the locked-gain line; corrected mock-up numbers;
one exe through the console allocation manifest; the first delivery as the Windows check; CPU drawing
by default; rules for closing and for jobs that collide; results per build and safe cancel; the
drafter-crash, opencode folder and overflow-protection additions; hidden helper programs; config
merging. Cut on its advice: the speed-against-context chart, adding a build from a folder in the
window, and the drawing setting. It confirmed the Rune pieces used here exist for Windows at the pinned
revision (sidebar shell, table, progress, dialog, toast, tray, file dialog, file drop, single instance).

## Open decisions for the owner

a. **Chat.** Proposed: "Open chat" opens the engine's own chat page in the browser (streaming, image
   upload, already there). A chat page inside the window is feasible with Rune's kit and would come
   after the stages above.
b. **opencode.** "Open opencode in a folder" starts the terminal version of opencode in a new terminal
   window. If the owner uses opencode's desktop app instead, the button only writes the setup.

## What cannot be checked from here

- The window on real Windows 11 (the tray icon, the file dialog, drag and drop, the no-console start).
  Wine can show that it starts, not that it looks right. The first delivery exists to check this.
- The list of programs holding GPU memory, which needs Windows' per-process GPU counters.
- The overflow banner, which depends on a Windows performance counter that has never run on real Windows.
