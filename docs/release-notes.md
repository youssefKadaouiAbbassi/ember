Run local AI models on your own GPU. **Now for Windows, Mac and Linux.** Download the file for your computer:

| Computer | File |
|---|---|
| Windows 11 (NVIDIA, AMD or Intel graphics) | `ember-setup.exe` |
| Mac with an Apple chip (M1 or newer), macOS 13.3 or newer | `ember-macos.dmg` |
| Linux x64 (NVIDIA, AMD or Intel graphics) | `ember-linux.AppImage` |

ember is not signed by a company yet, so the first time:

- **Windows:** "More info", then "Run anyway".
- **Mac:** drag ember to Applications and open it. When macOS refuses, open System Settings, Privacy & Security, and press "Open Anyway".
- **Linux:** make the file executable (Properties, Permissions), then open it.

Already have ember on Windows? Open it and press "Update to ...".

New in this version:

- AMD and Intel graphics cards, and Macs. ember fetches the right engine for your card by itself.
- Editing code is much faster: text that repeats what is already in the chat is now guessed for free. Rewriting a file went from 185 to 350 tokens per second with a drafter, and from 20 to 209 without one (Muse Glimmer 30B on an RTX 4060 Ti). New text runs at the same speed as before.
- Updates with one click on Mac and Linux too.
- An engine download that was cancelled halfway no longer counts as installed, and every engine download is checked before it is used.
- Stop, then Start again quickly no longer shows a false failure.
- A model that does not fit beside its drafter starts without the drafter instead of running slowly.
- Stopping no longer touches a llama-server you started yourself.
- With the window closed to the tray, ember does far less in the background.
