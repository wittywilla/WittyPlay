# WittyPlay

Console games for WittyMediaServer, streamed to a browser or an app.

- Runs games through libretro cores, one separate runner process per game, boxed in before it loads a core.
- Streams over WebRTC, with fallbacks over WebSocket where that can't work. FFmpeg encodes.
- Every controller: gamepads, keyboard and touch, with remapping and a touch layout editor.
- A game menu and picture effects, rewind, cheats, and IPS and BPS patches applied to a copy.
- Sorts games into consoles from their files, with the settings for each console and core as data.
- Refuses encrypted game files with a clear message, such as encrypted 3DS files. Nothing is decrypted.
- Optional: standalone emulators (PCSX2, Dolphin, PPSSPP, melonDS, Flycast, xemu, Cemu and RPCS3), downloaded from their own projects with the licence shown first, each run one per game on the server's own desktop in its system's sandbox (macOS, Windows), in a bubblewrap sandbox (Linux), or in a hardened Docker container, and streamed over WebRTC. Every one of each emulator's settings, and every player's controller written into its own settings. Off by default; libretro cores always stay in the process sandbox; no emulator, game, BIOS or key is bundled. Ryujinx and Lichii are integrated the same way but never downloaded: the owner installs them and adds them by hand.
- GameCube, Wii, Wii U, PlayStation 3, Xbox, Switch and Switch 2 are consoles of the library, recognised from their files' own bytes.
- WittyPlay Online: friends, rooms, invites and seats, with a Kids profile's friends chosen by an administrator.

The games library and its metadata stay with the server. Saves, screenshots, the module's database, unpacked games and downloaded cores are kept in the module's own data folder. Taking the module off can keep them or remove them.

No games, ROMs, BIOS files or cores come with it. Bring your own games, and add cores in Settings, Games & emulators, Consoles & cores. Non-commercial cores are never offered. Games can contain flashing images.
