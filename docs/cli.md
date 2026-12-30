# Command line

[Back to the README](../README.md)

Everything the window does also works from a terminal, and a few things only work there: measuring the fastest settings
and managing engines. On Windows the setup installs `ember.exe`; the release has it as a single file too.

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
- `ember start` uses what was measured. The first command that needs the engine downloads it (about 660 MB for NVIDIA, 30 MB for others).
- `ember stop` ends the engine process and reports the GPU memory before and after.

## Commands

| Command | What it does |
| --- | --- |
| `ember start [model]` | Start a model. Options: `--ctx N`, `--kv f16\|q8_0`, `--spec none\|ngram\|draft\|draft-cpu\|builtin`, `--vision off\|cpu\|gpu`, `--engine auto\|llama\|flyx`, `--port N`, `--force` (start although ember says there is no room), and `-- <llama-server args>` |
| `ember stop` | Stop the model and free its memory (also engines ember downloaded that a crash left behind) |
| `ember status` | Is a model running, GPU memory in use, active engine, where ember keeps its files |
| `ember tune [model]` | Measure settings on this GPU and keep the best. Options: `--min-ctx`, `--max-ctx`, `--kv a,b`, `--vision`, `--no-draft`, `--quick` |
| `ember drafter [model]` | Try the drafters Hugging Face has for the model on this GPU and keep the best one |
| `ember bench` | Measure the running model's speed |
| `ember ask "question" [--image file]` | One question to the running model; with `--image` it tests image input |
| `ember opencode` | Make the running model usable in [opencode](opencode.md) |
| `ember add <file.gguf>` | Register a model file that is already on disk |
| `ember models` | List registered models |
| `ember search [words] [-u]` | Search Hugging Face for GGUF models; `-u` shows only uncensored ones |
| `ember files <owner/repo>` | List a repository's files with their size and whether they fit your GPU |
| `ember pull <owner/repo> <quant>` | Download a model (resumes, verifies the checksum); `--vision` and `--draft` add the projector and draft model |
| `ember update` | Install the newest ember, when there is a newer one |
| `ember engine install [llama\|flyx]` | Download the newest build of that engine and switch to it; llama.cpp when none is named |
| `ember engine list \| use \| add \| remove` | Manage installed builds |
| `ember logs` | Last lines of the engine log |

The running model is an OpenAI-compatible API at `http://127.0.0.1:9931/v1`, and, on llama.cpp, its own chat page
(with image upload) is at `http://127.0.0.1:9931`.

## Finding and downloading models

```
ember search -u                       trending uncensored GGUF models
ember search qwen coder -u --sort downloads
ember files AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF
ember pull AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF IQ3_S --vision --draft
```

`-u` searches for the words authors use for models with refusals removed (uncensored, abliterated, heretic).
`files` says for each file whether it fits the GPU, is bigger but still good (a mixture of experts, with help from normal
RAM), or is too big for the PC. Downloads resume if interrupted and are checked
against the repository's SHA-256. Set `HF_TOKEN` for gated repositories.

## Which engine runs a model

With `--engine auto`, the default, the first start compares llama.cpp and FLYX and later starts use the winner. `ember models`
shows it. It is measured again when an engine was updated, or when the model's drafter or context changed. `--engine flyx` and
`--engine llama` choose one for this start. Anything after `--` goes to `llama-server`, so such a start is on llama.cpp.
[How they are compared](performance.md#llamacpp-or-flyx).

## Updating the engines

```
ember engine install                 newest llama.cpp build (they appear several times a day)
ember engine install --tag b13681    one exact build
ember engine install --stable        the build behind the last versioned release
ember engine install --cuda 12.4     a build for older NVIDIA drivers
ember engine install --backend cpu   cuda, vulkan, metal or cpu instead of the one ember picks
ember engine install flyx            newest FLYX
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
