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

- Qwen4 models are no longer called "too big" when they are not. About 11 GB or more of them stays on your disk and takes no memory; ember counted it as if it did, and says so now.
- Some repositories hold a second copy of a version in another folder. ember added both together; now it takes one.
- The logo of the company that made a model is shown beside it, as in opencode.
- A model that comes in several files gets a clean name, without "-00001-of-00002".
