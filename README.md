# ember

Start and stop local LLMs on one NVIDIA card, at the best speed the card allows.

ember is a single program with no installer. It downloads a current
[llama.cpp](https://github.com/ggml-org/llama.cpp) build, starts its `llama-server` for one model when you ask,
measures which settings are fastest on your GPU, and stops it completely when you are done. Nothing starts with
Windows, there is no background service, and no GPU memory is held while the model is off.

## Get it

1. Download `ember.exe` (Windows x64) from the [latest release](../../releases/latest).
2. Put it anywhere, for example `C:\Tools\ember\ember.exe`, and open a terminal in that folder
   (or add the folder to `PATH`).
3. The first run may show the Windows SmartScreen notice because the file is not signed:
   "More info", then "Run anyway".

Needs an NVIDIA driver (it brings `nvidia-smi`, which ember uses to read GPU memory). Nothing else to install:
the engine and its CUDA libraries are downloaded by ember into its own folder.

## First use, with a model file you already have

```
ember add "D:\Models\Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf"
ember tune
ember start
ember opencode --launch
ember stop
```

- `ember add` registers the file where it is. Nothing is copied. An image projector (`mmproj-*.gguf`) and a draft
  model (`dflash-*.gguf`) in the same folder are picked up automatically; otherwise pass `--mmproj` / `--draft`.
- `ember tune` loads the model several times with different settings and keeps the fastest stable one
  (about a minute per line it prints). Close what you do not normally keep open, but leave your usual programs
  running: the measurement should reflect your real GPU.
- `ember start` uses what was measured. The first command that needs the engine downloads it (about 660 MB).
- `ember stop` ends the engine process and reports the GPU memory before and after.

## Commands

| Command | What it does |
| --- | --- |
| `ember start [model]` | Start a model. Options: `--ctx N`, `--kv f16\|q8_0`, `--spec none\|ngram\|draft\|draft-cpu`, `--vision off\|cpu\|gpu`, `--port N`, and `-- <llama-server args>` |
| `ember stop` | Stop the model and free its memory (also cleans up engines left behind by a crash) |
| `ember status` | Is a model running, GPU memory in use, active engine, where ember keeps its files |
| `ember tune [model]` | Measure settings on this GPU and keep the best. Options: `--min-ctx`, `--max-ctx`, `--kv a,b`, `--vision`, `--no-draft`, `--quick` |
| `ember bench` | Measure the running model's speed |
| `ember ask "question" [--image file]` | One question to the running model; with `--image` it tests image input |
| `ember opencode` | Make the running model usable in opencode (see below) |
| `ember add <file.gguf>` | Register a model file that is already on disk |
| `ember models` | List registered models |
| `ember search [words] [-u]` | Search Hugging Face for GGUF models; `-u` shows only uncensored ones |
| `ember files <owner/repo>` | List a repository's files with their size and whether they fit your GPU |
| `ember pull <owner/repo> <quant>` | Download a model (resumes, verifies the checksum); `--vision` and `--draft` add the projector and draft model |
| `ember engine install` | Download the newest llama.cpp build and switch to it |
| `ember engine list \| use \| add \| remove` | Manage installed builds |
| `ember logs` | Last lines of the engine log |

The running model is an OpenAI-compatible API at `http://127.0.0.1:9931/v1`, and llama.cpp's own chat page
(with image upload) is at `http://127.0.0.1:9931`.

## How tuning decides

Each line of `ember tune` is one real load of the model followed by a fixed test (a code-writing answer and a
long prompt). For each it records tokens per second, the GPU memory the model took, how many layers ended up on
the GPU, and whether anything went wrong.

1. **Context.** It starts at the smallest context worth having (16384) and doubles it while speed holds, then
   tries one half-step. The engine's `--fit` keeps every layer on the GPU while it fits and moves layers to the
   CPU when it does not, so "too big" shows up as a measured slowdown, not as a guess.
2. **Cache precision.** Where full-precision (`f16`) context stops fitting, it continues with a quantized
   (`q8_0`) cache, which holds twice the context in the same memory.
3. **Speculative decoding.** On the best result it tries `ngram` (no extra memory) and, when the model has a
   draft model, the draft on the GPU and on the CPU. Draft runs get extra long generations, because that is where
   an unstable draft crashes. A run that crashes, errors or spills is never kept.

The rule for "best": the fastest result wins; results within 10% of it compete on context size; speculative
decoding must be at least 5% faster than plain decoding to be chosen.

All results are saved. `ember start` re-checks free GPU memory each time and picks the best result that fits
**right now**, so a browser that took an extra gigabyte makes ember choose a smaller context instead of
overflowing.

### Overflow ("the whole PC stutters")

When a model does not fit, Windows silently moves part of it into system RAM ("shared GPU memory"); everything
then runs many times slower. ember guards against it three ways: it always keeps a margin free
(`safety_mib`, 512 MiB by default), it reads the per-process shared-memory counter during tuning and rejects
any result that spilled, and it warns at start if the model is spilling.

For a hard guarantee, also set this once in the NVIDIA Control Panel: Manage 3D settings, Program Settings, add
ember's `llama-server.exe` (its path is shown by `ember engine list`), and set **CUDA - Sysmem Fallback Policy**
to **Prefer No Sysmem Fallback**. A model that does not fit then fails to load instead of stuttering.
Repeat it after `ember engine install`, because each build has its own folder.

## Updating the engine

```
ember engine install                 newest llama.cpp build (they appear several times a day)
ember engine install --tag b13681    one exact build
ember engine install --stable        the build behind the last versioned release
ember engine install --cuda 12.4     a build for older NVIDIA drivers
ember engine use <name>              switch back to a build you already have
ember engine add <folder>            use a build you compiled or downloaded yourself
```

A new build is a new folder next to the old ones, so going back is one command. After switching, run
`ember tune` again: speeds and memory use change between builds. ember reads each build's own `--help` and only
passes flags that build knows, so a renamed flag does not break `start`.

`--repo owner/name` installs from another GitHub repository with llama.cpp-style release files (a fork).

## Image input

A model with an image projector accepts images as soon as it is started: `ember ask "What is this?" --image
photo.png`, the chat page, or any OpenAI-style client. By default the projector runs in system RAM
(`--vision cpu`): it costs no GPU memory, so text speed is unchanged, and only the first look at each image is
slower. `--vision gpu` puts it on the GPU, which for a 3.9 GB projector next to a 13.7 GB model does not fit a
16 GB card. Many repositories publish two projector files; the plain `F16` one is the one meant for the CPU.

## opencode

```
ember opencode            write the setup (starts the default model first if none is running)
ember opencode --launch   the same, then start opencode in the current folder
ember opencode --default  also make "ember" the agent opencode opens with
ember opencode --remove   take ember's entries out again
```

It adds two things to opencode's global config and leaves everything else in it alone (the previous file is
kept next to it as `*.before-ember`): a provider `ember` pointing at the local server, and an agent `ember` that
uses the running model and **asks before running a command, editing a file, fetching a URL or leaving the
project folder**. Other agents keep their own rules, so use the `ember` agent with this model.

- opencode 1.x: `opencode --agent ember`, or `ember opencode --launch`.
- opencode 2.x has no agent option for its main screen: use `ember opencode --default` once, or switch to the
  `ember` agent inside opencode.

ember asks the installed opencode for its version and config folder and writes the matching format
(1.x and 2.x use different key names). Run `ember opencode` again after starting a different model.

## Finding and downloading models

```
ember search -u                       trending uncensored GGUF models
ember search qwen coder -u --sort downloads
ember files AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF
ember pull AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF IQ3_S --vision --draft
```

`-u` searches for the words authors use for models with refusals removed (uncensored, abliterated, heretic).
`files` marks each file as fitting the GPU, tight, or too big. Downloads resume if interrupted and are checked
against the repository's SHA-256. Set `HF_TOKEN` for gated repositories.

## Files and settings

Everything lives in one folder: `%LOCALAPPDATA%\ember` on Windows, `~/.local/share/ember` on Linux
(`EMBER_HOME` overrides it). Deleting that folder removes ember's engines, downloads and settings; model files
you registered from elsewhere are not touched.

`config.json` in that folder:

| Key | Default | Meaning |
| --- | --- | --- |
| `port` | 9931 | Port of the local API |
| `safety_mib` | 512 | GPU memory that must stay free after the model is loaded |
| `min_ctx` | 16384 | Smallest context ember will pick |
| `gpu_index` | 0 | Which NVIDIA card (as numbered by `nvidia-smi`) |
| `models[].extra_args` | `[]` | Extra `llama-server` arguments always used for that model |

## Build from source

```
cargo test
cargo build --release                                              # Linux
cargo xwin build --release --target x86_64-pc-windows-msvc         # Windows exe, built on Linux
```
