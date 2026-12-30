Run local AI models on your own GPU. For Windows, Mac and Linux. Download the file for your computer:

| Computer | File |
|---|---|
| Windows 11 (NVIDIA, AMD or Intel graphics) | `ember-setup.exe` |
| Mac with an Apple chip (M1 or newer), macOS 13.3 or newer | `ember-macos.dmg` |
| Linux x64 (NVIDIA, AMD or Intel graphics) | `ember-linux.AppImage` |

ember is not signed by a company yet, so the first time:

- **Windows:** "More info", then "Run anyway".
- **Mac:** drag ember to Applications and open it. When macOS refuses, open System Settings, Privacy & Security, and press "Open Anyway".
- **Linux:** make the file executable (Properties, Permissions), then open it.

Already have ember? Open it and press "Update to ...".

New in this version:

- **A second engine, FLYX.** On Windows and Linux with an NVIDIA card (driver 580 or newer), ember runs a model once on llama.cpp and once on FLYX and keeps the faster one. On an RTX 4060 Ti, a Qwen4 model went from about 40 to about 100 tokens per second. The comparison takes one to two minutes and can be skipped.
- **You can choose the engine yourself.** Settings has the default for all models; the menu of each model can differ, and has "Compare again".
- **Each engine has its own update button** in Settings, and ember tells you when a newer one is there.
- **Leaderboards on the page where you add a model.** Links to the best models for coding, for your amount of GPU memory, and without refusals. The Hugging Face links now show models for your graphics card.
- **Drafters inside a model are used.** Some models, such as Qwen4, carry their own drafter. Code came out about 40% faster with it on llama.cpp.

FLYX is new and has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open Muse Glimmer 1.5 yet, so that model stays on llama.cpp.
