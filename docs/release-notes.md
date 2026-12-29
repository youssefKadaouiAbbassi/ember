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

- Models bigger than your GPU: a model made of "experts" (MoE, for example Qwen3.8 35B-A3B) now runs with part of it in normal RAM and stays fast. ember sees it in the model's file and sets it up by itself.
- Clearer words before you download: "leaves 2.1 GB", "good, uses RAM", "slow" or "too big", with a sentence that says what to expect.
- After a model has answered once, ember shows its real speed on your PC and whether that is fast, usable or slow.
