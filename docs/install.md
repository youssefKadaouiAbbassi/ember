# Install, update, remove

[Back to the README](../README.md)

## Opening it the first time

ember is not signed with a paid certificate yet, so your system asks whether you trust it.

- **Windows:** in the blue "Windows protected your PC" window, press "More info", then "Run anyway".
- **macOS:** drag ember to Applications and open it once. Then open System Settings, Privacy & Security, and press
  "Open Anyway".
- **Linux:** make the AppImage executable (Properties, Permissions, or `chmod +x ember-linux.AppImage`).

How ember will be signed on Windows: [code signing policy](code-signing.md).

Every release lists the SHA-256 of its files on GitHub, if you want to compare.

## The engines

ember runs models with [llama.cpp](https://github.com/ggml-org/llama.cpp). The first Start downloads the build for your
hardware and checks it: CUDA for NVIDIA (about 660 MB), Vulkan for AMD and Intel (about 30 MB), Metal for Apple chips
(about 20 MB). Only your normal graphics driver has to be there. [How to change or update it](cli.md#updating-the-engines).

With an NVIDIA card, driver 580 or newer, on Windows or Linux, ember also uses [FLYX](https://github.com/enwove/flyx) (72 to
140 MB). The first start of a model runs it on both engines, which takes one to two minutes, and keeps the faster one for later
starts. "Skip and start now" stays on llama.cpp. The menu of a model has "Compare again" and lets you choose the engine
yourself; Settings has the choice for all models.

## Updates

When ember opens, and every six hours while it is open, it asks GitHub whether there is a newer version and shows an
"Update to ..." button if so. It installs when you press it (or run `ember update`), checks the download first, and
keeps models and settings. A model that is running goes on running. Nothing looks for updates while ember is closed.

A dot on the gear means that something newer waits in Settings, ember or an engine.

It looks for newer engines too, and Settings has an update button for each. The top of the window offers a newer FLYX at once
and a newer llama.cpp when yours is a week old, because llama.cpp publishes new builds many times a day.

ember, llama.cpp and FLYX each have an "Automatic" switch beside their button in Settings. It is on for the two engines, so that you
always have their newest build, and off for ember itself. What is
switched on updates by itself, once no model is in use and nothing is downloading. ember then closes and opens again; a version of it
that could not be installed is left to the button. After a new engine the next start of a model compares the engines again. The engine
from before stays on the disk, older ones that came automatically are deleted. An engine you chose yourself is left alone: one you
added, an older build you went back to, or one for another backend or CUDA version.

## Remove it

- **Windows:** Settings, Installed apps. That stops the model and asks whether to delete the downloaded models too.
- **macOS and Linux:** press Stop, delete the app, then delete its folder below.

## Files and settings

Everything lives in one folder. Deleting that folder removes ember's engines, downloads and settings;
model files you registered from elsewhere are not touched.

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\ember` |
| macOS | `~/Library/Application Support/ember` |
| Linux | `~/.local/share/ember` |

The environment variable `EMBER_HOME` puts it somewhere else.

`config.json` in that folder:

| Key | Default | Meaning |
| --- | --- | --- |
| `port` | 9931 | Port of the local API |
| `safety_mib` | 512 | GPU memory that must stay free after the model is loaded |
| `vram_cap_mib` | `null` | The most GPU memory a model may take ("GPU memory limit" on the settings page); `null` is all that is free |
| `defaults` | Auto, on, on, Auto | Context, images, drafter and engine for every model without a choice of its own |
| `min_ctx` | 16384 | Smallest context ember will pick |
| `gpu_index` | 0 | Which NVIDIA card to use, as numbered by `nvidia-smi`; with 0, llama.cpp may spread a model over all of them, while ember measures only the first, so "it fits" can be wrong with two cards |
| `models[].extra_args` | `[]` | Extra `llama-server` arguments always used for that model; it then runs on llama.cpp |
