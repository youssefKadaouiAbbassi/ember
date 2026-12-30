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

- **A bar for normal RAM.** A model that is bigger than your graphics card keeps a part of itself in normal RAM. The window now shows that under the GPU memory: what other programs use, what the model takes, and what is free. You see it before you press Start and until the model has stopped. Models that fit on the card show no second bar.
- **The number is measured.** ember looks at how much RAM really went when the model loaded, and shows that the next time. Before its first start it says "at least".

FLYX has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open some files of Muse Glimmer 1.5, among them AtomicChat's; those stay on llama.cpp.
