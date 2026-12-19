// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What to play and how a runner is told to play it: the flags every measuring command shares, the
//! buttons a test can press, and the messages that carry them.

use std::collections::BTreeMap;
use std::path::Path;

use wittyplay_core::controls::pad_for;
use wittyplay_core::traits::{runner_args, start_options, traits};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;

use crate::flags::{Parsed, Spec};

/// The flags that say what to play.
pub const GAME_FLAGS: &[Spec] = &[
    Spec::text("runner", "", "the wittyplay-game-runner program; the one beside this program if empty"),
    Spec::text("core", ipc::TEST_CORE, "a core file, or the built-in test core"),
    Spec::text("rom", "", "the game"),
    Spec::text("system", "", "the BIOS folder"),
    Spec::text("save", "", "a folder for saves, used by nothing else"),
    Spec::text("console", "", "the console, as in the console table"),
    Spec::text("core-id", "", "the core's id: its options come from here"),
    Spec::text("resolution", "", "internal resolution, 1 to 4; empty for the console's default"),
    Spec::text("options", "", "core options, key=value;key=value, replacing the defaults"),
    Spec::int("memory-mb", "0", "the runner's memory limit; 0 for what the server uses"),
    Spec::on("v", "false", "show what the runner prints"),
    Spec::on("nv12", "false", "have frames converted to NV12 on the graphics card (the runner's -nv12), as the server does by default"),
    Spec::on("vulkan", "false", "offer the core Vulkan (the runner's -vulkan) even if its traits don't"),
    Spec::on(
        "no-card",
        "false",
        "start the runner as a server with no graphics card does: without -gpu, and with -processor-gl for a core drawn through the processor's OpenGL; give the core's options with -options",
    ),
];

/// What to play, from the command line.
#[derive(Debug, Clone, Default)]
pub struct GameFlags {
    /// The runner program.
    pub runner: String,
    /// A core file, or the test core.
    pub core: String,
    /// The game.
    pub rom: String,
    /// The BIOS folder.
    pub system: String,
    /// The folder for saves.
    pub save: String,
    /// The console.
    pub console: String,
    /// The core's id.
    pub core_id: String,
    /// The internal resolution.
    pub resolution: String,
    /// Core options that replace the defaults.
    pub options: String,
    /// The runner's memory limit, or 0.
    pub mem: i64,
    /// Show what the runner prints.
    pub verbose: bool,
    /// A server with no graphics card.
    pub no_card: bool,
    /// Offer Vulkan.
    pub vulkan: bool,
    /// Convert frames on the card.
    pub nv12: bool,
}

/// The runner that is built along with this program.
fn runner_beside_this_program() -> String {
    let name = if cfg!(windows) { "wittyplay-game-runner.exe" } else { "wittyplay-game-runner" };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl GameFlags {
    /// Reads the game flags.
    pub fn from_parsed(p: &Parsed) -> GameFlags {
        let runner = match p.text("runner") {
            r if r.is_empty() => runner_beside_this_program(),
            r => r,
        };
        GameFlags {
            runner,
            core: p.text("core"),
            rom: p.text("rom"),
            system: p.text("system"),
            save: p.text("save"),
            console: p.text("console"),
            core_id: p.text("core-id"),
            resolution: p.text("resolution"),
            options: p.text("options"),
            mem: p.int("memory-mb"),
            verbose: p.is_on("v"),
            no_card: p.is_on("no-card"),
            vulkan: p.is_on("vulkan"),
            nv12: p.is_on("nv12"),
        }
    }

    /// Says what is missing before a game can start.
    pub fn check(&self) -> Result<(), String> {
        if self.runner.is_empty() {
            return Err("there is no runner: give -runner, or put wittyplay-game-runner beside this program".into());
        }
        if self.save.is_empty() {
            return Err("-save is needed: a folder for this game's saves".into());
        }
        Ok(())
    }

    /// The memory a runner may use, as the server gives it.
    pub fn memory_mb(&self) -> i64 {
        if self.mem > 0 {
            return self.mem;
        }
        if self.gpu_core() { 8192 } else { 2048 }
    }

    /// Whether the core draws with a graphics card, as its traits say.
    pub fn gpu_core(&self) -> bool {
        !self.core_id.is_empty() && traits(&self.core_id).gpu
    }

    /// Whether the game is drawn on a graphics card here.
    pub fn on_card(&self) -> bool {
        self.gpu_core() && !self.no_card
    }

    /// What the runner is told to load, and the arguments it is started with.
    pub fn load(&self) -> (ipc::Load, Vec<String>) {
        let mut args: Vec<String> = Vec::new();
        let mut opts: BTreeMap<String, String> = BTreeMap::new();
        let mut assets = String::new();
        if !self.core_id.is_empty() {
            args = runner_args(&self.core_id).iter().map(|a| a.to_string()).collect();
            let mut add = |flag: &str| {
                if !args.iter().any(|a| a == flag) {
                    args.push(flag.to_string());
                }
            };
            if self.vulkan {
                add("-vulkan");
            }
            if self.nv12 {
                add("-nv12");
            }
            if std::env::var("WITTYPLAY_VK_TRACE").is_ok_and(|v| v == "1") {
                add("-vk-trace");
            }
            if std::env::var("WITTYPLAY_CORE_FIXES").is_ok_and(|v| v == "1") {
                add("-core-fixes");
            }
            if self.no_card {
                args.retain(|a| a != "-gpu");
                if self.core_id == "dolphin" {
                    args.push("-processor-gl".into());
                }
            }
            opts = start_options(&self.console, &self.core_id, &self.resolution, Path::new(&self.system));
            assets = traits(&self.core_id).assets.to_string();
        }
        for kv in self.options.split(';').filter(|kv| !kv.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            opts.insert(k.to_string(), v.to_string());
        }
        let load = ipc::Load {
            core: self.core.clone(),
            rom: self.rom.clone(),
            system: self.system.clone(),
            save: self.save.clone(),
            options: opts,
            assets,
            prefer_devices: pad_for(&self.console).prefer_devices,
            ..ipc::Load::default()
        };
        (load, args)
    }
}

/// A button press, or a change in what is held, at a moment in the game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    /// Seconds into the game.
    pub at: f64,
    /// The button, or none for a moment at which only what is held is sent again.
    pub button: Option<u32>,
    /// Whether it goes down.
    pub down: bool,
}

/// The button a name means.
pub fn button_id(name: &str) -> Option<u32> {
    Some(match name {
        "b" => engine::BUTTON_B,
        "y" => engine::BUTTON_Y,
        "select" => engine::BUTTON_SELECT,
        "start" => engine::BUTTON_START,
        "up" => engine::BUTTON_UP,
        "down" => engine::BUTTON_DOWN,
        "left" => engine::BUTTON_LEFT,
        "right" => engine::BUTTON_RIGHT,
        "a" => engine::BUTTON_A,
        "x" => engine::BUTTON_X,
        _ => return None,
    })
}

/// Puts a press where its time puts it, after any at the same time.
pub fn add_press(list: &mut Vec<Press>, p: Press) {
    let i = list.partition_point(|q| q.at <= p.at);
    list.insert(i, p);
}

/// Adds a tap: down now, up a fifth of a second later.
pub fn add_tap(list: &mut Vec<Press>, at: f64, button: u32) {
    add_press(list, Press { at, button: Some(button), down: true });
    add_press(list, Press { at: at + 0.2, button: Some(button), down: false });
}

/// Reads `name@seconds`, comma separated. Each press is held for a fifth of a second, and they come
/// out in the order of their times.
pub fn parse_presses(s: &str) -> Result<Vec<Press>, String> {
    let mut out = Vec::new();
    if s.is_empty() {
        return Ok(out);
    }
    for part in s.split(',') {
        let bad = || format!("can't read the press {part:?}");
        let (name, at) = part.split_once('@').ok_or_else(bad)?;
        let button = button_id(name).ok_or_else(bad)?;
        let at: f64 = at.parse().map_err(|_| bad())?;
        add_tap(&mut out, at, button);
    }
    Ok(out)
}

/// A controller message of this size with these buttons down, for the first player.
pub fn input_message(size: usize, buttons: u16) -> Vec<u8> {
    let mut m = vec![0u8; size];
    m[1..3].copy_from_slice(&buttons.to_le_bytes());
    m
}

/// A raw frame as a PNG file.
pub fn write_png(path: &Path, hdr: ipc::VideoHeader, data: &[u8]) -> Result<(), String> {
    let bytes = wittyplay_stream::frames::encode_png(hdr, data).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::parse;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn presses_are_read_and_put_in_order() {
        let p = parse_presses("start@40,a@5").unwrap();
        let times: Vec<f64> = p.iter().map(|x| x.at).collect();
        assert_eq!(times, vec![5.0, 5.2, 40.0, 40.2]);
        assert_eq!(p[0], Press { at: 5.0, button: Some(engine::BUTTON_A), down: true });
        assert_eq!(p[1], Press { at: 5.2, button: Some(engine::BUTTON_A), down: false });
        assert!(parse_presses("").unwrap().is_empty());
    }

    #[test]
    fn a_bad_press_is_refused_by_name() {
        for bad in ["start", "nothing@3", "a@soon", "a@3,b"] {
            let e = parse_presses(bad).unwrap_err();
            assert!(e.contains("can't read the press"), "{bad}: {e}");
        }
    }

    #[test]
    fn a_press_added_later_goes_after_those_at_the_same_time() {
        let mut l = parse_presses("a@1").unwrap();
        add_press(&mut l, Press { at: 1.0, button: None, down: false });
        add_press(&mut l, Press { at: 0.5, button: Some(engine::BUTTON_B), down: true });
        assert_eq!(l[0].at, 0.5);
        assert_eq!(l[2], Press { at: 1.0, button: None, down: false });
    }

    #[test]
    fn input_messages_parse_as_the_runner_reads_them() {
        for size in [ipc::INPUT_SIZE, ipc::INPUT_SIZE_FULL] {
            let m = input_message(size, 1 << engine::BUTTON_START);
            let i = ipc::parse_input(&m).expect("a whole input message");
            assert_eq!((i.port, i.buttons), (0, 1 << engine::BUTTON_START));
        }
    }

    #[test]
    fn every_button_name_is_its_own_bit() {
        let mut seen = std::collections::HashSet::new();
        for n in ["b", "y", "select", "start", "up", "down", "left", "right", "a", "x"] {
            assert!(seen.insert(button_id(n).unwrap()), "{n}");
        }
        assert_eq!(button_id("l"), None);
    }

    #[test]
    fn the_test_core_loads_with_what_was_asked() {
        let p = parse("t", &[GAME_FLAGS], &args(&["-runner", "r", "-save", "/s", "-rom", "g", "-options", "a=1;b=2;;c"])).unwrap();
        let g = GameFlags::from_parsed(&p);
        assert!(g.check().is_ok());
        let (load, run_args) = g.load();
        assert_eq!(load.core, ipc::TEST_CORE);
        assert_eq!(load.rom, "g");
        assert_eq!(load.save, "/s");
        assert_eq!(load.options.get("a").map(String::as_str), Some("1"));
        assert_eq!(load.options.get("c").map(String::as_str), Some(""));
        assert_eq!(load.options.len(), 3, "an empty item is nothing");
        assert!(run_args.is_empty(), "the test core has no id, so asks nothing of its runner");
        assert_eq!(g.memory_mb(), 2048);
    }

    #[test]
    fn a_core_with_an_id_gets_its_runner_arguments() {
        let p = parse("t", &[GAME_FLAGS], &args(&["-runner", "r", "-save", "/s", "-core-id", "dolphin", "-nv12", "-no-card"])).unwrap();
        let g = GameFlags::from_parsed(&p);
        let (_, run_args) = g.load();
        assert!(run_args.contains(&"-nv12".to_string()));
        assert!(run_args.contains(&"-processor-gl".to_string()));
        assert!(!run_args.contains(&"-gpu".to_string()), "no card, so no -gpu");
        assert!(!g.on_card());
        assert_eq!(g.memory_mb(), 8192, "a core that draws on a card gets the card's memory, as the server gives it");
    }

    #[test]
    fn what_is_missing_is_said() {
        let p = parse("t", &[GAME_FLAGS], &args(&["-runner", "r"])).unwrap();
        assert!(GameFlags::from_parsed(&p).check().unwrap_err().contains("-save"));
    }
}
