// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Most new Nintendo 64 homebrew is built with libdragon, whose games boot from its own code and
//! run their own programs on the console's graphics processor, where a commercial game runs
//! Nintendo's. Mupen64Plus-Next can't run them: on its fast CPU setting, it ends the whole process
//! while compiling their code, and on the slower ones it never makes a frame. ParaLLEl N64 can, but
//! only with its software renderer and the real graphics processor emulated: a graphics plugin
//! guessing at what's being drawn makes the game crash.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// The core that runs libdragon homebrew.
pub const LIBDRAGON_CORE: &str = "parallel_n64";

/// What to tell someone whose game needs the other core.
pub const LIBDRAGON_NEEDS_CORE: &str = "This is homebrew built with libdragon, which Mupen64Plus-Next can't run. ParaLLEl N64 can: an admin can install it in Settings, Consoles & cores.";
/// What to tell someone playing it.
pub const LIBDRAGON_NOTICE: &str = "This homebrew runs on ParaLLEl N64's accurate, slower settings. Some newer homebrew asks for more than this emulator can do, and stops on an error screen of its own.";

/// In libdragon's boot code, which is the part of a file between 0x40 and 0x1000.
const MARK: &[u8] = b"Libdragon IPL3";

/// Says whether a Nintendo 64 file boots from libdragon's own code, whichever of the three byte
/// orders it was dumped in. Nothing here decides for a file it can't read.
pub fn is_libdragon(path: impl AsRef<Path>) -> bool {
    let Ok(f) = File::open(path) else { return false };
    let mut head = Vec::with_capacity(0x1000);
    if f.take(0x1000).read_to_end(&mut head).is_err() || head.len() < 4 {
        return false;
    }
    match () {
        // two bytes swapped
        _ if head[0] == 0x37 && head[1] == 0x80 => {
            for pair in head.as_chunks_mut::<2>().0 {
                pair.swap(0, 1);
            }
        }
        // four bytes reversed
        _ if head[0] == 0x40 && head[1] == 0x12 => {
            for quad in head.as_chunks_mut::<4>().0 {
                quad.reverse();
            }
        }
        _ if head[0] != 0x80 => return false,
        _ => {}
    }
    head.windows(MARK.len()).any(|w| w == MARK)
}

/// What ParaLLEl N64 takes to run such a game with no graphics card. Nothing here needs one, but
/// this core's angrylion doesn't draw libdragon's games: they stay black. On a graphics card they
/// get parallel-RDP instead. The cached interpreter takes about twice the CPU of the recompiler (12
/// seconds against 7 in 20 of a test suite's menus), and is what shows a game's own error where the
/// recompiler shows a black screen for good. cxd4 is in every build of this core.
pub fn libdragon_options() -> BTreeMap<String, String> {
    [("parallel-n64-gfxplugin", "angrylion"), ("parallel-n64-rspplugin", "cxd4"), ("parallel-n64-cpucore", "cached_interpreter")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
