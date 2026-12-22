# WittyPlay

Console games for WittyMediaServer, streamed to a browser or an app.

- Runs games through libretro cores, one separate runner process per game, boxed in before it loads a core.
- Streams over WebRTC, with a WebSocket where that can't work. FFmpeg encodes.
- Every controller: gamepads, keyboard and touch, with remapping and a touch layout editor.
- A game menu and picture effects, rewind, cheats, and IPS and BPS patches applied to a copy.
- Sorts games into consoles from their files, with the settings for each console and core as data.
- Refuses encrypted game files with a clear message. Nothing is decrypted.
- Optional: standalone emulators, for consoles no core plays. They're downloaded from their own projects with the licence shown first, and run one per game in the system's sandbox or a hardened container, streamed like any other game. Their settings are in the same pages, and each player's controller is set up for them. Off by default; no emulator, game, BIOS or key is bundled. Some are never downloaded: the owner installs them and adds them by hand.
- Knows disc, cartridge and handheld consoles from the first ones to recent ones by their files' own bytes.
- WittyPlay Online: friends, rooms, invites and seats, with a Kids profile's friends chosen by an administrator.

The games library and its metadata stay with the server. Saves, screenshots, the module's database, unpacked games and downloaded cores are kept in the module's own data folder. Taking the module off can keep them or remove them.

No games, ROMs, BIOS files or cores come with it. Bring your own games, and add cores in Settings, Games & emulators. Non-commercial cores are never offered. Games can contain flashing images.
