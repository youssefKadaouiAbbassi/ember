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

- **The normal RAM of Qwen4 models is right.** FLYX keeps a second copy of most of such a model in normal RAM, which makes long chats faster. ember did not count it: it said 0.8 GB for a model that takes about 9.5 GB.
- **llama.cpp and FLYX are always the newest.** ember fetches a new build by itself when it opens and every six hours, while no model is in use. Before, you had to switch that on, and it waited until yours was a week old. You can switch it off in Settings.
- A new llama.cpp no longer makes ember compare the engines again, which takes a minute or two. A new FLYX still does.
- Windows: llama.cpp no longer keeps the whole model file in normal RAM after it went to the GPU.
- Windows: a long chat on FLYX no longer counts as "overflowed into system RAM".

New in alpha.23:

- **Normal RAM is always on screen, for every model,** with the same bar as your GPU memory, also when you add a model.

FLYX has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open some files of Muse Glimmer 1.5, among them AtomicChat's; those stay on llama.cpp.
