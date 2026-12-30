<p align="center">
  <img src="assets/logo.svg" alt="ember logo" width="96">
</p>

<h1 align="center">ember</h1>

<p align="center"><strong>Run AI models on your own GPU. Pick one, press Start, use it anywhere.</strong></p>

<p align="center">
  <a href="https://github.com/youssefKadaouiAbbassi/ember/releases"><img alt="Release" src="https://img.shields.io/github/v/release/youssefKadaouiAbbassi/ember?include_prereleases&style=flat-square"></a>
  <a href="https://github.com/youssefKadaouiAbbassi/ember/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/youssefKadaouiAbbassi/ember/build.yml?style=flat-square"></a>
  <a href="LICENSE"><img alt="Licence: MIT" src="https://img.shields.io/github/license/youssefKadaouiAbbassi/ember?style=flat-square"></a>
</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#features">Features</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="https://github.com/youssefKadaouiAbbassi/ember/issues">Report a problem</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/running-dark.png">
    <img src="docs/img/running-light.png" alt="ember running a model at 40 tokens per second, with GPU memory shown at the bottom" width="820">
  </picture>
</p>

ember is a small desktop app that downloads language models from Hugging Face and runs them on your graphics card with
[llama.cpp](https://github.com/ggml-org/llama.cpp) or [FLYX](https://github.com/enwove/flyx), whichever is faster for that
model on your PC. It gives you a local address that opencode, or any program that works with the OpenAI API, can use. When
you press Stop, the GPU memory is free again.

## Download

| System | Download | Needs |
| --- | --- | --- |
| **Windows** | [ember-setup.exe](https://github.com/youssefKadaouiAbbassi/ember/releases/latest/download/ember-setup.exe) | Windows 11, 64-bit |
| **macOS** | [ember-macos.dmg](https://github.com/youssefKadaouiAbbassi/ember/releases/latest/download/ember-macos.dmg) | Apple chip (M1 or newer), macOS 13.3 or newer |
| **Linux** | [ember-linux.AppImage](https://github.com/youssefKadaouiAbbassi/ember/releases/latest/download/ember-linux.AppImage) | 64-bit Intel or AMD processor |

Works with NVIDIA, AMD and Intel graphics and with Apple chips. The right engine for yours is downloaded on the first
Start.

> [!NOTE]
> ember is a preview and is not signed yet, so your system asks before it opens the first time. On Windows press "More
> info", then "Run anyway". On a Mac open System Settings, Privacy & Security, and press "Open Anyway".
> [More about installing](docs/install.md)

## Features

- **Knows what fits.** ember reads your GPU memory, hides the versions of a model that do not fit and marks the best one.
- **Runs some models bigger than your GPU.** Models made of "experts" (MoE) can keep part of themselves in normal RAM and
  stay fast. ember sees which ones can, tells you before you download, and sets it up by itself.
- **The faster engine, by measurement.** On NVIDIA cards ember runs a model once on llama.cpp and once on FLYX and keeps the
  faster one. On an RTX 4060 Ti a Qwen4 model went from [39 to 97 tokens per second](docs/performance.md#llamacpp-or-flyx).
  You can also choose the engine yourself, for all models or for one.
- **Finds good models.** Links to what is popular on Hugging Face and to leaderboards, set to your graphics card where
  the site can do that.
- **Fast without setup.** It guesses text that is already in the chat, and uses a small helper model (a drafter) where
  one exists. ember can test the drafters there are and keep the best one for your GPU. [Editing code ran up to 10 times faster](docs/performance.md) in our measurements.
- **As much context as you have room for.** Auto picks the largest context that fits at that moment, from 16K to 128K.
  Models that also use normal RAM get 64K, which keeps them fast.
- **Memory you can see.** A bar shows what the model, its context and your other programs use, and warns when a model
  spills into slow system RAM. A model that keeps a part in normal RAM on purpose gets a second bar for that.
- **Your limits.** Set the most GPU memory a model may take. What ember recommends, and how much of a big model goes to
  normal RAM, follow it. A model that cannot run is not started; ember says what is missing.
- **One default, own choices.** Context, drafter, images and engine are set once for all models, and each model can differ.
- **Ready for opencode.** A started model shows up in opencode by itself, with an agent that asks before it runs commands
  or edits files.
- **Images too.** Models that can read images accept them.
- **Off means off.** Nothing starts with your computer and no background service stays behind.
- **Private.** Models run on your computer. ember itself only contacts GitHub and Hugging Face, for downloads and updates.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/versions-dark.png">
    <img src="docs/img/versions-light.png" alt="Choosing which version of a model to download, with the best fit marked" width="400">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/options-dark.png">
    <img src="docs/img/options-light.png" alt="The menu of a model: what follows the defaults, and what is its own" width="400">
  </picture>
</p>

## Quick start

1. Open ember and press **Add a model**. Paste a Hugging Face link, or add a `.gguf` file you already have.
2. Choose a version. The one marked **Best fit** is a good start.
3. Press **Start**.
4. Pick the `ember` agent in opencode, or give the address to another program:

```bash
curl http://127.0.0.1:9931/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"messages": [{"role": "user", "content": "Hello!"}]}'
```

There is also a simple chat page at `http://127.0.0.1:9931` when the model runs on llama.cpp.

## Documentation

- [Install, update, remove](docs/install.md): first opening, updates, where files are kept, settings
- [Code signing policy and privacy](docs/code-signing.md): who signs ember, and what it sends to whom
- [Using ember with opencode](docs/opencode.md)
- [Command line](docs/cli.md): every command, engines, images
- [Performance](docs/performance.md): measurements, tuning, avoiding overflow, what has been tested

## Build from source

You need [Rust](https://rustup.rs).

```bash
git clone https://github.com/youssefKadaouiAbbassi/ember.git
cd ember
cargo build --release     # the program, in target/release/
scripts/bundle.sh         # the package for your system, in dist/
```

Before a pull request:

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo deny check
```

## Built with

[llama.cpp](https://github.com/ggml-org/llama.cpp) and [FLYX](https://github.com/enwove/flyx) run the models and
[Rune](https://github.com/anomalyco/rune) draws the window.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org). In preparation, not active yet.
[Who signs, what is signed, and the privacy policy](docs/code-signing.md)

## Licence

[MIT](LICENSE)
