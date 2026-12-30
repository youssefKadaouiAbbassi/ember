# FLYX beside llama.cpp

Asked: "if we find that flyx wins what are we gonna doo", "ya but how can ember know when", "then let's test here and see",
and on 2026-12-29 the choice "Add FLYX beside llama.cpp". Waiting for the owner's yes.

## What the owner will see
- Same window, same Start and Stop. The engine label at the top names the engine that runs: "FLYX 0.4.3" or "Engine b13805".
- First Start of a model that FLYX can open: "Comparing engines", with progress and a Skip button. Then it runs on the winner.
- Every later Start goes straight to the winner.
- In the model's options: "Engine: Auto, llama.cpp, FLYX", and "Compare again".

## Steps
1. **Make llama.cpp as fast as it can be first**, so the race is fair: use the drafter inside the model file (`draft-mtp`) when
   there is one. Measured on Qwen4: 62 instead of 44 tok/s for code, level for chat.
2. **Get FLYX**: from its GitHub releases, checked against the published sha256, into ember's own engines folder. Only on Windows
   and Linux with an NVIDIA card and driver 580 or newer. Only downloaded (72 to 140 MB) when it is about to be compared.
3. **Run FLYX**: its own command line behind the same start, wait and stop code. Local address only, its own window off, no
   contact with Hugging Face, no log of the chats, web pages kept out. Its settings stay inside ember's folder.
4. **Stop and crash clean-up** find FLYX's process as surely as llama-server's; GPU memory is read back after Stop.
5. **Speed, context and memory** in the window come from FLYX's own status page (`/v1/telemetry`) instead of `/slots` and the log.
6. **The race**: both engines, one after the other, same prompts (code, chat, one long text), same context. FLYX wins when it is
   more than 25% faster over all, fits in the free RAM with 4 GB to spare, and answers a tool call correctly.
   The result is kept per model and made anew when the engine version, the drafter or the context changes.
7. **Fall back**: when FLYX does not start, ember starts llama.cpp, says so in one line, and does not try that version again.
8. **opencode** keeps the same address, name, logo and asking agent; tool calls and images are tried through both engines.
9. **Command line**: `ember start --engine`, `ember engine list/install` and `ember status` know both.
10. Tests, README, manual, HANDOFF, release notes; clean-up pass, /simplify, end check, release as alpha.18.

## Assumed
- NVIDIA only; Mac, AMD and Intel stay on llama.cpp and see nothing new.
- The race runs by itself at the first Start (one to two minutes, can be skipped); a skipped model stays on llama.cpp.
- FLYX's newest version is fetched for a comparison, and "Compare again" is how to move to a newer one.

## Every place it reaches
Window: engine label, start progress, running view, memory bar, model options, error lines. Code: engine, server, run, tune,
drafter, memory, config and state files, opencode link. Command line, README, manual, release checks.

## Not done
- Muse on FLYX: its next release has the fix; "Compare again" then picks it up.
- Strata or any third engine; choosing FLYX's own fine settings by hand.
- A test on a Windows PC with an NVIDIA card: there is none here. The fall-back covers a failure there.

## Open points (my pick is taken unless told otherwise)
- Race at the first Start, or only when "Compare engines" is pressed? Pick: at the first Start.
- Release before Muse works on FLYX? Pick: yes, it helps Qwen4 now.

## Added on 2026-12-30, same version
- The engine is chosen per model, with a default for all models in Settings, and FLYX has its own update row and button.
- The page for adding a model links to leaderboards. Normal: "HF Local LLM Leaderboard" and "LocalAI Moa". Uncensored: "UGI
  Leaderboard" and Hugging Face's trending "heretic". Hugging Face links are filtered by the PC's graphics card; the others where the
  site has a filter (LocalAI Moa by memory). The owner chose all four and the filter.

## Built differently
- Step 6, context: each engine runs with the context it would get in use, because that is what the owner then has. FLYX loses when it
  has room for less than three quarters of llama.cpp's.
- Step 6, RAM: 3 GB must stay free, not 4. FLYX is told to keep 4 itself, so 4 as a limit would fail by chance.
- Step 7: FLYX chosen by hand is tried each time, also after it failed once.
- "Compare again" compares the installed versions; the update button fetches a newer FLYX.
