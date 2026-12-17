// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a particular file needs of how its core starts. These can't be changed by a setting, as the
//! game can't run without them.

use std::collections::BTreeMap;

use wittyplay_core::libdragon::{LIBDRAGON_CORE, LIBDRAGON_NOTICE, is_libdragon, libdragon_options};

use crate::config::Options;

/// Said on the start screen instead of the libdragon notice on a server with no graphics card,
/// where nothing in this core draws such a game: told before, rather than a black screen.
pub const LIBDRAGON_NO_CARD_NOTICE: &str = "This game needs a graphics card on the server to show a picture.";

/// That note for a server with a card that can't draw with Vulkan.
pub const LIBDRAGON_NO_VULKAN_NOTICE: &str = "This game needs a graphics card with Vulkan on the server to show a picture.";

/// Makes what a particular file needs of how its core starts.
pub(crate) fn for_this_game(mut opt: Options) -> Options {
    if opt.console != "n64" || opt.core_id != LIBDRAGON_CORE || !is_libdragon(&opt.rom) {
        return opt;
    }
    if opt.gpu && opt.runner_args.iter().any(|a| a == "-vulkan") {
        opt.notices.push(LIBDRAGON_NOTICE.to_string());
        // A card the runner may draw on with Vulkan: parallel-RDP, the one renderer of this core
        // that draws these games. Without Vulkan the core falls back to an OpenGL plugin that
        // guesses, and the game crashes on its own error screen.
        opt.fixed_options = libdragon_card_options();
        opt.core_options = with_fixed(&opt.core_options, &opt.fixed_options);
        return opt;
    }
    // No Vulkan card: this core's angrylion leaves these games black, so the game isn't started and
    // the player says why, rather than a black screen and a note gone in a few seconds.
    opt.no_picture = if opt.gpu { LIBDRAGON_NO_VULKAN_NOTICE } else { LIBDRAGON_NO_CARD_NOTICE }.to_string();
    opt.notices = vec![opt.no_picture.clone()];
    opt.gpu = false;
    opt.fixed_options = libdragon_options();
    opt.core_options = with_fixed(&opt.core_options, &opt.fixed_options);
    opt.runner_args.retain(|a| a != "-gpu");
    opt
}

/// Lays what a game can't run without over any other options.
pub fn with_fixed(options: &BTreeMap<String, String>, fixed: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    if fixed.is_empty() {
        return options.clone();
    }
    let mut out = options.clone();
    out.extend(fixed.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

/// What ParaLLEl N64 takes to run a libdragon game on a graphics card: parallel-RDP and its RSP,
/// which emulate the real graphics processor over Vulkan rather than guessing at what's drawn.
pub fn libdragon_card_options() -> BTreeMap<String, String> {
    [("parallel-n64-gfxplugin", "parallel"), ("parallel-n64-rspplugin", "parallel"), ("parallel-n64-cpucore", "cached_interpreter")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn n64_file(boot: &str) -> (tempfile::TempDir, String) {
        let mut b = vec![0u8; 0x1000];
        b[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
        b[0x500..0x500 + boot.len()].copy_from_slice(boot.as_bytes());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("game.z64");
        std::fs::write(&p, b).unwrap();
        let s = p.to_string_lossy().into_owned();
        (dir, s)
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn base(rom: &str) -> Options {
        Options { console: "n64".into(), core_id: LIBDRAGON_CORE.into(), rom: rom.into(), ..Options::default() }
    }

    /// On a graphics card a libdragon game gets parallel-RDP over Vulkan: angrylion leaves it black.
    #[test]
    fn libdragon_game_on_a_card_gets_parallel_rdp() {
        let (_d, rom) = n64_file("Libdragon IPL3");
        let start = map(&[("parallel-n64-gfxplugin", "gliden64"), ("parallel-n64-screensize", "1280x960")]);
        let got = for_this_game(Options {
            gpu: true,
            runner_args: strs(&["-gpu", "-normal-priority", "-vulkan"]),
            core_options: start.clone(),
            ..base(&rom)
        });
        for (k, v) in libdragon_card_options() {
            assert_eq!(got.core_options.get(&k), Some(&v), "{k}");
        }
        assert!(got.gpu && got.runner_args.contains(&"-gpu".to_string()) && got.runner_args.contains(&"-vulkan".to_string()));
        assert_eq!(got.notices.len(), 1);
        assert_eq!(start["parallel-n64-gfxplugin"], "gliden64", "what was passed in was changed");
    }

    /// A card the runner can't draw on with Vulkan gets the processor's settings and says it needs
    /// Vulkan: parallel-RDP without Vulkan fell back to an OpenGL plugin, and the test suite crashed
    /// on its own error screen.
    #[test]
    fn libdragon_game_on_a_card_without_vulkan_says_so() {
        let (_d, rom) = n64_file("Libdragon IPL3");
        let got = for_this_game(Options { gpu: true, runner_args: strs(&["-gpu", "-normal-priority"]), ..base(&rom) });
        for (k, v) in libdragon_options() {
            assert_eq!(got.core_options.get(&k), Some(&v), "{k}");
        }
        assert!(!got.gpu && !got.runner_args.contains(&"-gpu".to_string()) && !got.runner_args.contains(&"-vulkan".to_string()));
        assert_eq!(got.notices, vec![LIBDRAGON_NO_VULKAN_NOTICE.to_string()]);
    }

    /// With no card it gets the software settings and no card.
    #[test]
    fn libdragon_game_gets_what_it_needs() {
        let (_d, rom) = n64_file("Libdragon IPL3");
        let start = map(&[("parallel-n64-gfxplugin", "gliden64"), ("parallel-n64-screensize", "1280x960")]);
        let args = strs(&["-gpu", "-normal-priority"]);
        let got = for_this_game(Options {
            gpu: false,
            runner_args: args.clone(),
            core_options: start.clone(),
            notices: vec!["No graphics card on this server, so its processor draws this game.".into()],
            ..base(&rom)
        });
        for (k, v) in libdragon_options() {
            assert_eq!(got.core_options.get(&k), Some(&v), "{k}");
        }
        assert_eq!(got.core_options["parallel-n64-screensize"], "1280x960", "an unrelated option went");
        assert!(!got.gpu && !got.runner_args.contains(&"-gpu".to_string()) && got.runner_args.contains(&"-normal-priority".to_string()));
        assert_eq!(got.notices, vec![LIBDRAGON_NO_CARD_NOTICE.to_string()], "with no card the start screen should say it needs one");
        assert!(args.contains(&"-gpu".to_string()) && start["parallel-n64-gfxplugin"] == "gliden64", "what was passed in was changed");
    }

    #[test]
    fn other_games_start_as_they_are() {
        let start = map(&[("a", "b")]);
        let (_d1, commercial) = n64_file("");
        let (_d2, drag) = n64_file("Libdragon IPL3");
        let gone = PathBuf::from("/definitely/not/there/gone.z64").to_string_lossy().into_owned();
        let cases = [
            ("a commercial game", Options { console: "n64".into(), core_id: LIBDRAGON_CORE.into(), rom: commercial, ..Options::default() }),
            (
                "another core",
                Options { console: "n64".into(), core_id: "mupen64plus_next".into(), rom: drag.clone(), ..Options::default() },
            ),
            ("another console", Options { console: "nes".into(), core_id: LIBDRAGON_CORE.into(), rom: drag, ..Options::default() }),
            ("a file that's gone", Options { console: "n64".into(), core_id: LIBDRAGON_CORE.into(), rom: gone, ..Options::default() }),
        ];
        for (name, mut opt) in cases {
            opt.gpu = true;
            opt.core_options = start.clone();
            let got = for_this_game(opt);
            assert!(got.gpu && got.fixed_options.is_empty() && got.core_options == start && got.notices.is_empty(), "{name}: {got:?}");
        }
    }

    /// A settings change while it runs can't take from it what it can't run without.
    #[test]
    fn settings_cannot_undo_what_a_game_needs() {
        let got = with_fixed(&map(&[("parallel-n64-gfxplugin", "gliden64"), ("x", "y")]), &libdragon_options());
        assert!(got["parallel-n64-gfxplugin"] == "angrylion" && got["x"] == "y", "{got:?}");
        let mine = map(&[("x", "y")]);
        assert_eq!(with_fixed(&mine, &BTreeMap::new()), mine, "nothing fixed changed something");
    }
}
