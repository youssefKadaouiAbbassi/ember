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

- About 50% more context with a drafter, at the same speed: 52K instead of 35K tokens for Muse Glimmer 30B on a 16 GB card.
- On AMD and Intel cards, ember no longer starts the engine every two seconds to read the memory.
- Works behind a proxy. Before, a start waited 15 minutes and failed.
- A model that was tuned starts again after its images are switched on or off.
- An opencode config that cannot be read is left alone, and the first backup of it is never overwritten.
- Stop also stops an engine you added yourself, whatever its file is called.
- On Linux, updating never touches another AppImage that ember was started from.
- Two embers can no longer damage one download, and a resumed download shows its progress at once.
- With several NVIDIA cards, `gpu_index` in the settings now also chooses the card the model runs on.
- Models and engines with names in other alphabets, and models that come in several files, are handled correctly.
