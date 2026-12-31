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

- **Faster downloads.** ember loads with eight connections instead of one. A 5 GB model came at 88 MB/s on our PC, where it was 61.
- **A smoother window.** It draws about twice as fast.
- **No graphics memory in the tray.** Close the window while a model runs, and ember gives back the bit of graphics memory its own window took.
- **Your comments stay in opencode's settings** when ember adds a model there.
- **Smaller setup for Windows.**
- **Better drafter search.** "Best drafter" also compares with a drafter that is built into the model.

Fixed, among others:

- A companion file with an accent in its name could crash ember each time it opened.
- `ember stop` in a terminal while a model was loading made ember start another engine.
- The window and a terminal could damage each other's downloads or lose each other's settings.
- The window could stay on "Stopping" after a drafter search was stopped.
- Start could be grey with no reason next to it.
- An update of ember could cut off another task, or give up on a version after an interruption.
- `ember files` and `ember models` now show the same sizes as the window.

FLYX has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open some files of Muse Glimmer 1.5, among them AtomicChat's; those stay on llama.cpp.
