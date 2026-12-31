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

- **Automatic updates, one switch for each.** In Settings, ember, llama.cpp and FLYX each have an "Automatic" switch. What is switched on updates by itself while no model is in use. All are off until you switch them on; if ember already updated itself, it goes on doing so. An engine version you chose yourself is left alone.

Fixed:

- The bar for normal RAM was missing for a model that needs more of it than is free. It now shows how much the model needs.
- Windows: installing or updating opened a second setup window next to ember's own.
- "Cannot start" could show for a model while another one was loading or stopping.
- Stop and then Start again soon after could fail with "another ember is starting".
- A cancelled download on a slow line lost up to 128 MB of what had arrived.
- An expired GitHub token on your computer kept ember from finding updates.
- Windows: a setup renamed to `setup.exe` opened ember instead of installing it.

FLYX has not been tried on a Windows PC by us yet. If it does not start, ember uses llama.cpp and says so. It cannot open some files of Muse Glimmer 1.5, among them AtomicChat's; those stay on llama.cpp.
