# Performance

[Back to the README](../README.md)

## Measured speed

Muse Glimmer 1.5 30B, file `IQ3_S`, on an RTX 4060 Ti 16 GB with Linux and engine b13681:

| Task | Plain | Repeats guessed | Drafter | Both (ember's default with a drafter) |
| --- | --- | --- | --- | --- |
| Print a source file again with one name changed | 20 | 209 | 186 | 350 |
| Print source files again without their comments | 21 | 79 | 142 | 199 |
| Write a new function | 21 | 20 | 51 | 51 |
| Explain something | 20 | 21 | 35 | 35 |

Tokens per second, one run each, 16K context. A *drafter* is a small second model that guesses the
next words for the big one to check. *Repeats guessed* is llama.cpp's `ngram-mod`: it looks up text that is already in the chat, needs no extra memory, and
is on by default.

### Context and drafter

Measured by `ember tune` on Linux with an RTX 4060 Ti 16 GB, engine b13681 (24 Dec 2026), the real `Q3_K_M` file, projector and
draft model:

| settings | tokens/s | GPU MiB |
| --- | --- | --- |
| ctx 16384, f16 | 19.1 | 13081 |
| ctx 32768, f16 | 19.5 | 13298 |
| ctx 65536, f16 | 19.5 | 13756 |
| ctx 131072, f16 | 19.5 | 14652 |
| ctx 131072, f16, ngram | 19.7 | 14652 |
| ctx 16384, f16, draft on GPU | 28.5 | 15032 |
| ctx 131072, f16, draft on CPU | 9.1 | 14936 |

The smaller `IQ3_S` file of the same model, same card and engine:

| settings | tokens/s | GPU MiB |
| --- | --- | --- |
| ctx 16384, f16 | 21.2 | 11974 |
| ctx 131072, f16 | 20.6 | 13545 |
| ctx 131072, f16, ngram | 21.5 | 13544 |
| ctx 16384, f16, draft on GPU | 39.6 | 14181 |
| ctx 65536, f16, draft on GPU (kept) | 40.1 | 14780 |
| ctx 131072, f16, draft on CPU | 7.0 | 14067 |

### Models bigger than the GPU

Some models are a *mixture of experts* (MoE): they use only a few of their parts for each word. ember reads this from the
model's file. When such a model does not fit, the parts that are not busy wait in normal RAM and it stays fast. Any other
model would be many times slower that way, so ember says that it is too big and does not start it (`ember start --force` does).

Qwen3.8 35B-A3B on an RTX 4060 Ti 16 GB with Linux and engine b13805, 64K context, started by ember:

| File | GPU memory it could use | How ember ran it | Normal RAM | Tokens per second |
| --- | --- | --- | --- | --- |
| `Q4_K_M`, 21.7 GB | about 15 GB | what does not fit is computed in RAM | 8.1 GB | 56 to 61 |
| `IQ2_M`, 12.6 GB | about 9 GB | all experts in RAM, copies of the busy ones on the GPU | 11.2 GB | 80 to 82 |

The first one gave only 26 and 35 when the PC had just been busy with other work. The second way is used on NVIDIA cards when
the free RAM holds the whole file and 4 GB more, and the engine has `--moe-cache-fit`. The smaller file read a long prompt
at about 2,200 tokens per second that way, against about 770 without. When no context is chosen, these models get 64K: more
would push experts off the GPU. Not measured on Windows, nor with AMD or Intel graphics.

## llama.cpp or FLYX

On NVIDIA cards ember starts a model once on each engine, the way it would run there, and asks both the same three things: some code, a
talk, and a question about a long text. FLYX is kept when it is at least 25% faster over all three, uses a tool correctly, leaves
3 GB of normal RAM free, and has room for at least three quarters of the context llama.cpp has. Otherwise the model stays on llama.cpp, and the model's menu says why.

Qwen4 35B-A3B, file `UD-IQ3_XXS`, on an RTX 4060 Ti 16 GB with Linux, 64K context, llama.cpp b13810 and FLYX 0.4.3:

| Engine | Tokens per second in two comparisons |
| --- | --- |
| llama.cpp | 39 and 41 |
| FLYX | 97 and 108 |

How much normal RAM FLYX takes depends on what is free: 5 to 17 GB for the Qwen4 file above. Where there is room it keeps a second
copy of the experts there, also when the card holds the whole model. `AD-IQ2_XXS` (11.6 GB on a 16 GB card) took 9.5 GB. Without that
copy it took 1.2 GB: short answers and reading 54,000 tokens were as fast, but the answer after those came at 58 tok/s instead of 104
(one run). So ember lets FLYX have it, and keeps 4 GB free for other programs. On Linux the word table of a Qwen4 file (11 GB
or more) goes to normal RAM too when there is room for both; on Windows FLYX reads it from the disk. llama.cpp always does. The window
shows an estimate of all this before the first start, and then what it took last time.

FLYX 0.4.3 opens some files of Muse Glimmer 1.5 and not others: not AtomicChat's, whose tokenizer is named `llama4` in the file, but
those that Unsloth made and what is built on them. At 3 bits it is no faster on a 16 GB card. All with the DFlash drafter, on the same PC:

| Uncensored Muse Glimmer 1.5 30B | Engine | Context | Code, tokens per second | Text |
| --- | --- | --- | --- | --- |
| AtomicChat `IQ3_S` | llama.cpp | 64K | 41 | 34 |
| Kujirachan CHiPS V2 `UD-IQ3_M` | llama.cpp | 64K | 40, then out of GPU memory | 34 |
| Kujirachan CHiPS V2 `UD-IQ3_M` | FLYX | 32K | 43 | 32 |
| Kujirachan CHiPS V2 `UD-IQ2_M` | FLYX | 64K | 50 | 43 |

FLYX was not tried on Windows; when it does not start there, ember starts llama.cpp and says so.

## How `ember tune` decides

Each line of `ember tune` is one real load of the model followed by a fixed test (a code-writing answer and a
long prompt). For each it records tokens per second, the GPU memory the model took, how many layers ended up on
the GPU, and whether anything went wrong.

1. **Context.** It starts at the smallest context worth having (16384) and doubles it while speed holds, then
   tries one half-step. The engine's `--fit` keeps every layer on the GPU while it fits and moves layers to the
   CPU when it does not, so "too big" shows up as a measured slowdown, not as a guess.
2. **Cache precision.** Where full-precision (`f16`) context stops fitting, it continues with a quantized
   (`q8_0`) cache, which holds twice the context in the same memory.
3. **Speculative decoding.** On the best result it tries `ngram` (no extra memory) and, when the model has a
   draft model, the draft on the GPU and on the CPU. A GPU draft needs memory of its own, so it is measured at
   the smallest context first and then at the largest context where model and draft still fit together.
   Draft runs get extra long generations and two requests that use a tool, because that is where an unstable
   draft crashes or garbles output. A run that crashes, errors or spills is never kept.

The rule for "best": the fastest result wins; results within 10% of it compete on context size; speculative
decoding must be at least 5% faster than plain decoding to be chosen.

All results are saved. `ember start` re-checks free GPU memory each time and picks the best result that fits
**right now**, so a browser that took an extra gigabyte makes ember choose a smaller context instead of
overflowing.

## How the best drafter is found

"Find" beside "Best drafter" in a model's options, or `ember drafter`. Nothing in ember names a model or a drafter:

1. Hugging Face is searched for drafters by the name of the model and of what it was made from, up to the size in the
   name (`Qwen3-Coder-30B-A3B`). One whose page names another model is left out.
2. Of the three most downloaded repositories, one file each: the largest up to a tenth of the model's size. The start
   of the file must have the model's vector size.
3. The drafter in use and the new ones each write the same text on this GPU.
4. The fastest stays. Among those within 10% of it, the one that takes the least GPU memory. The one in use is only
   replaced for a clear gain, and the other downloads are deleted.

A drafter changes the speed, not the answers: the model checks every word it guesses.

## Overflow ("the whole PC stutters")

When a model does not fit, Windows silently moves part of it into system RAM ("shared GPU memory"); everything
then runs many times slower. ember guards against it three ways: it always keeps a margin free
(1 GB when the context is on Auto, else `safety_mib`, 512 MiB by default), it reads the per-process shared-memory counter during tuning and rejects
any result that spilled, and it warns at start if the model is spilling.

For a hard guarantee, also set this once in the NVIDIA Control Panel: Manage 3D settings, Program Settings, add
ember's `llama-server.exe` (its path is shown by `ember engine list`), and set **CUDA - Sysmem Fallback Policy**
to **Prefer No Sysmem Fallback**. A model that does not fit then fails to load instead of stuttering.
Repeat it after `ember engine install`, because each build has its own folder.

## Notes for Muse Glimmer 1.5 30B

- The draft model is the biggest gain measured: 28 tokens/s with it against 19 without, same card, same file
  (RTX 4060 Ti 16 GB, see the tables above). It takes about 1.9 GB of GPU memory beside the model. With
  `Q3_K_M` (13.1 GB loaded) that leaves room only when other programs use less than about 1 GB.
- Without the draft, context is nearly free for this model: 131072 tokens cost 1.6 GB more than 16384 and no
  speed. `ember start --spec none --ctx 131072` trades the draft's speed for that context.
- **Use the `IQ3_S` file with the draft model.** It is 1.2 GB smaller than `Q3_K_M`, scores slightly better on
  the model card's own quality table, and leaves room for the draft with the whole model on the GPU. Measured on
  the same card: 40 tokens/s at 65536 context with the draft (14.8 GB), against 21 without it.
  `ember pull AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF IQ3_S --vision --draft`, then `ember tune`.
- Images are read at up to 1024 tokens by default; the model supports 4096 (finer detail, more memory):
  `ember start -- --image-max-tokens 4096`, or put it in `models[].extra_args`.
- The model thinks before it answers (its template defaults to the highest reasoning effort), so short
  questions still cost a few hundred tokens.

## What has been tested

GitHub builds every version on Windows, macOS and Linux and then uses it: it fetches the engine and a small model,
starts it, asks it something and stops it. Updating from the version before was tried on all three as well.

On Linux with an RTX 4060 Ti: everything above, image questions with the projector in system RAM, and opencode 1.19.6 and
2.6.7 answering through the `ember` agent, including a file read through a tool call.

Not tested yet:

- AMD and Intel graphics cards.
- Speed on Windows with a GPU, and the "Prefer No Sysmem Fallback" setting, which comes from NVIDIA's user guides.
- Drafters on Windows for long sessions. llama.cpp has open reports of crashes with this model's drafter there (issues
  35476 and 35402). If it happens, switch the drafter off in the model's options.
