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

- **No start without room.** A model that does not fit on your GPU, and that normal RAM cannot help, is no longer started. The same goes for a context that is too large for the memory that is free. ember says how much is missing and what helps.
- **ember tells you about updates.** While it is open it looks every six hours for a newer ember and a newer engine. A newer ember is offered at the top. A newer engine is offered there once yours is a week old, and in Settings right away.
- **The engine's button says what is true.** It offers an update only when there is a newer engine. Right after an update it says that you have the newest.
- **A new settings icon** that matches the button beside it.
