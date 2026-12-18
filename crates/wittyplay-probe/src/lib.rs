// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Measures and inspects game streaming. `docs/GAMING.md` explains how to use it, and
//! `docs/port/wittyplay-probe.md` how it came from the Go tool of the same name.
//!
//! Each command is a module with one entry point taking its arguments. The commands that play a
//! game through a real browser share [`rig`]: it starts the game with the stream crate, serves the
//! test page, and takes the numbers the page posts back.

mod chaos;
mod ciainfo;
mod flags;
mod frames;
mod game;
mod gpuload;
mod http;
mod impair;
mod install;
mod log;
mod mem;
mod procs;
mod react;
mod relay;
mod results;
mod rig;
mod run;
mod screen;
mod sheet;
mod soak;
mod stats;
mod sweep;
mod tcprelay;
mod testcia;
mod testrom;
mod ws;

/// The commands, and what each does.
const COMMANDS: &[(&str, &str)] = &[
    ("frames", "play a game with the real runner and write what the core draws to PNG files"),
    ("run", "play a game to a real browser and write down what it measures"),
    ("soak", "play one game for a long time and look for what leaks or declines"),
    ("chaos", "end each process in turn while a game is played and see what becomes of it"),
    ("react", "say how many frames a game takes to show a press"),
    ("sweep", "play a game through the stream to a viewer in this program, without a browser"),
    ("sheet", "lay pictures out in pairs: sheet out.png a.png b.png"),
    ("cia", "copy the program out of a 3DS install package: cia from.cia to.cxi"),
    ("install", "fetch cores with the app's own installer: install -cores-dir DIR id..."),
    ("test-rom", "write a small test program for a console: test-rom -console a7800|dc -o FILE"),
    ("test-cia", "write a 3DS install package made from nothing: test-cia -o FILE.cia"),
    ("cia-info", "say what a 3DS install package's own bytes say about encryption"),
];

/// What to say when no command is given.
pub fn usage() -> String {
    let mut s = String::from("usage: wittyplay-probe command [flags]\n\ncommands:\n");
    for (name, what) in COMMANDS {
        s.push_str(&format!("  {name:<9} {what}\n"));
    }
    s.push_str("\nGive a command -h for its flags.");
    s
}

/// A runtime for the commands that wait on a game.
pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())
}

/// Runs the command the arguments name.
pub fn run(args: &[String]) -> Result<(), String> {
    let Some((command, rest)) = args.split_first() else { return Err(usage()) };
    match command.as_str() {
        "frames" => frames::frames(rest),
        "run" => run::run(rest),
        "soak" => soak::soak(rest),
        "chaos" => chaos::chaos(rest),
        "react" => react::react(rest),
        "sheet" => sheet::sheet(rest),
        "cia" => sheet::cia(rest),
        "install" => install::install(rest),
        "sweep" => sweep::sweep(rest),
        "test-cia" => testcia::testcia(rest),
        "test-rom" => testrom::testrom(rest),
        "cia-info" => ciainfo::cia_info(rest),
        _ => Err(format!("no such command: {command}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_command_gives_the_list_and_an_unknown_one_is_named() {
        let e = run(&[]).unwrap_err();
        assert!(e.starts_with("usage: wittyplay-probe command"));
        for (name, _) in COMMANDS {
            assert!(e.contains(name), "{name} is listed");
        }
        assert_eq!(run(&args(&["dance"])).unwrap_err(), "no such command: dance");
    }

    #[test]
    fn every_listed_command_is_run_by_its_name() {
        for (name, _) in COMMANDS {
            // -h is every command's way to say what it takes; none may answer "no such command".
            let e = run(&args(&[name, "-h"])).err().unwrap_or_default();
            assert!(!e.starts_with("no such command"), "{name}: {e}");
        }
    }
}
