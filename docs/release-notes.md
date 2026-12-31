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

- **Normal RAM is always on screen, for every model.** It has the same bar as your GPU memory, right below it: what is free, what other programs use, and what the model you chose would take or takes. Before, ember only showed it when it expected a model to need normal RAM.
- **The same two bars when you add a model.** You see what a version would take of both before you download it.
- When you choose a model while another one runs, ember says how much normal RAM it would use.

New in alpha.22:

- **Automatic updates, one switch for each.** In Settings, ember, llama.cpp and FLYX each have an "Automatic" switch, off until you switch it on.
- Windows: installing or updating no longer opens a second setup window. "Cannot start" no longer shows while another model loads, and Stop and then Start works at once.

FLYX has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open some files of Muse Glimmer 1.5, among them AtomicChat's; those stay on llama.cpp.
