# WittyPlay

Plays console games from [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer) ([wittymediaserver.com](https://wittymediaserver.com)) on any screen with a browser or a client app. You need it if you want a games library. Each game runs on the server, in its own sandboxed process, and its picture and sound stream to you.

> **The Rust version is being made.** Everything in this branch is Rust, with web pages in TypeScript. It's built, but it hasn't been tested yet, and there is no release of it.

## What it does

- **Runs games through libretro cores,** one separate runner process per game, boxed in before it loads a core.
- **Streams over WebRTC,** with a WebSocket where that can't work. FFmpeg encodes.
- **Every controller:** gamepads, keyboard and touch, with remapping and a touch layout editor.
- **A game menu and picture effects,** rewind, cheats, and IPS and BPS patches applied to a copy.
- **Sorts games into consoles** from their files, and finds their details and pictures.
- **Play together:** friends, rooms, invites and seats, with a Kids profile's friends chosen by an administrator.
- **Standalone emulators, optional and off by default.** They're downloaded from their own projects with the licence shown first, and run one per game in a sandbox or a hardened container. Some are never downloaded: you install them and add them by hand.
- **Refuses encrypted game files** with a clear message. Nothing is decrypted.

No games, ROMs, BIOS files, keys, cores or emulators come with it. Bring your own games, and add cores in **Settings → Games & emulators**. Non-commercial cores are never offered. Games can contain flashing images.

It needs a server with module API 7; the versions it fits are in `witty.json`.

## Working on it

[docs/DEVELOPING.md](docs/DEVELOPING.md) has the build, the crates and the rules the code keeps. [docs/CLIENTS.md](docs/CLIENTS.md) is for an app that plays games itself, and [docs/specs/wittyplay-file.md](docs/specs/wittyplay-file.md) is the `.wittyplay` file.

<!-- witty -->
## Releases

A `v<version>` tag that matches `witty.json` builds the packages, signs them and publishes a release
(`.github/workflows/release.yml`). The *withdraw* workflow on the *Actions* tab takes a version back.
<!-- /witty -->

## Licence

GNU Affero General Public License v3.0 or later: see [LICENSE](LICENSE) and [NOTICE](NOTICE). If you redistribute it or build on it, please keep the NOTICE attribution.

The Rust crates in `Cargo.lock` are linked in, each under its own licence. The libretro API's constants and layouts (MIT) are written from its public definition, and no libretro code is included. A core is a separate file with its own licence, loaded only by the separate runner. Each release archive carries a `THIRD-PARTY-NOTICES.txt` for what its programs link.

## Legal

WittyPlay is an independent open-source project. It isn't associated with, sponsored by or endorsed by any console maker, game publisher, the libretro project, or the authors of any core or emulator. Console names only say which games a core can run, and belong to their owners. Use only files you've obtained legally. It's provided "as is", with no warranty; see [LICENSE](LICENSE). Local law applies to how you use it. This isn't legal advice.
