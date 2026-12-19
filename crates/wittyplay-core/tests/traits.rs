// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Ports of the Go `traits_test.go`.

use std::fs;
use std::path::Path;

use wittyplay_core::bios::*;
use wittyplay_core::consoles::*;
use wittyplay_core::coreoptions::core_options;
use wittyplay_core::traits::*;

#[test]
fn detect_bracketed_folders() {
    for (path, want) in [
        ("Nintendo 64 (N64)/game.z64", "n64"),
        ("Nintendo 64 (N64)/game.zip", "n64"),
        ("Playstation 2 (PS2)/game.iso", "ps2"),
        ("Playstation 2 (PS2)/game.bin", "ps2"),
        ("PlayStation/game.iso", "ps1"),
        ("Nintendo 3DS/game.3ds", "3ds"),
        ("game.nds", "nds"),
    ] {
        assert_eq!(detect(path), want, "detect({path:?})");
    }
}

#[test]
fn every_console_playable() {
    for c in CONSOLES.iter().filter(|c| !c.hidden) {
        assert!(c.unavailable.is_empty(), "{} is still marked unavailable: {}", c.id, c.unavailable);
        assert!(!(c.cores.is_empty() && c.emulators.is_empty()), "{} has no cores and no emulators", c.id);
    }
}

#[test]
fn runner_args_per_core() {
    for (id, want) in [
        ("fceumm", ""),
        ("melonds", "-normal-priority -shared-memory -large-address-space"),
        ("play", "-gpu -normal-priority -own-home"),
        ("mupen64plus_next", "-gpu -normal-priority -vulkan"),
        ("someone_elses_core", "-gpu -normal-priority"),
    ] {
        assert_eq!(runner_args(id).join(" "), want, "runner_args({id:?})");
    }
}

#[test]
fn threaded_options_need_enough_cores() {
    let dir = tempfile::tempdir().unwrap();
    let on = start_options_with_cores("ps2", "pcsx2", "", dir.path(), THREADED_MIN_CORES);
    let off = start_options_with_cores("ps2", "pcsx2", "", dir.path(), THREADED_MIN_CORES - 1);
    assert_eq!(on["pcsx2_mtvu"], "enabled", "enough cores");
    assert!(!off.contains_key("pcsx2_mtvu") || off["pcsx2_mtvu"] != "enabled", "too few cores");
}

#[test]
fn start_options_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let o = start_options("n64", "mupen64plus_next", "", dir.path());
    assert_eq!(o["mupen64plus-43screensize"], "1280x960", "automatic N64 resolution");
    assert_eq!(o["mupen64plus-parallel-rdp-upscaling"], "2x", "automatic ParaLLEl-RDP upscaling");
    assert_eq!(start_options("n64", "mupen64plus_next", "1", dir.path())["mupen64plus-43screensize"], "640x480");
    assert_eq!(
        start_options("n64", "mupen64plus_next", "nonsense", dir.path())["mupen64plus-43screensize"],
        "1280x960",
        "a bad setting should mean automatic"
    );
    let o = start_options("nes", "fceumm", "", dir.path());
    assert_eq!(o.len(), core_options("fceumm").map_or(0, |m| m.len()), "a software-rendered core got extra options: {o:?}");
}

#[test]
fn traits_gpu() {
    for (id, want) in
        [("mupen64plus_next", true), ("pcsx2", true), ("azahar", true), ("melonds", false), ("fceumm", false), ("someone_elses_core", true)]
    {
        assert_eq!(traits(id).gpu, want, "traits({id:?}).gpu");
    }
}

fn fake_bios(path: &Path, size: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![0u8; size]).unwrap();
}

#[test]
fn collect_bios_copies_what_a_core_wants() {
    let root = tempfile::tempdir().unwrap();
    let games = root.path().join("Playstation 2 (PS2)");
    let game = games.join("game.iso");
    fake_bios(&game, 16);
    let image = 4 << 20;
    fake_bios(&games.join("BIOS/SCPH-10000_JAP/SCPH-10000_BIOS_V1_JAP_100.BIN"), image);
    fake_bios(&games.join("BIOS/SCPH-39001_USA/SCPH-39001_BIOS_V7_USA_160.BIN"), image);
    fake_bios(&games.join("BIOS/SCPH-39001_USA/SCPH-39001_BIOS_V7_USA_160.NVM"), 1024);
    fake_bios(&games.join("BIOS/SCPH-39001_USA/readme.txt"), 10);
    fake_bios(&games.join("BIOS/wrong size/SCPH-1.BIN"), 1024);
    let system = root.path().join("system");

    assert!(!missing_bios("pcsx2", &system).is_empty(), "an empty system folder should be missing a BIOS");
    assert!(!bios_help("pcsx2", "PlayStation 2").is_empty(), "there should be words for a missing BIOS");
    collect_bios(&by_id("ps2").unwrap(), "pcsx2", &game, &system).unwrap();
    assert_eq!(missing_bios("pcsx2", &system), "");
    let bios = system.join("pcsx2/bios");
    for want in ["SCPH-39001_BIOS_V7_USA_160.BIN", "SCPH-39001_BIOS_V7_USA_160.NVM", "SCPH-10000_BIOS_V1_JAP_100.BIN"] {
        assert!(bios.join(want).exists(), "{want} wasn't copied");
    }
    for not in ["readme.txt", "SCPH-1.BIN"] {
        assert!(!bios.join(not).exists(), "{not} shouldn't have been copied");
    }
    assert_eq!(start_options("ps2", "pcsx2", "", &system)["pcsx2_bios"], "SCPH-39001_BIOS_V7_USA_160.BIN", "chose from a set");
    collect_bios(&by_id("ps2").unwrap(), "pcsx2", &game, &system).unwrap();
    assert!(games.join("BIOS/SCPH-39001_USA/SCPH-39001_BIOS_V7_USA_160.BIN").exists(), "the original BIOS should stay where it was");
}

#[test]
fn collect_bios_optional_files() {
    let root = tempfile::tempdir().unwrap();
    let game = root.path().join("Dreamcast/game.cdi");
    fake_bios(&game, 16);
    fake_bios(&root.path().join("Dreamcast/bios/dc_boot.bin"), 1024);
    let system = root.path().join("system");
    collect_bios(&by_id("dc").unwrap(), "flycast", &game, &system).unwrap();
    assert!(system.join("dc/dc_boot.bin").exists(), "the Dreamcast BIOS should land where the core looks");
}

#[test]
fn is_bios_file_cases() {
    for (console, name, want) in [
        ("ps2", "SCPH-39001_BIOS_V7_USA_160.BIN", true),
        ("ps2", "ps2-bios.bin", true),
        ("ps2", "Biosphere Rising.bin", false),
        ("ps2", "Some Game.iso", false),
        ("ps1", "scph5501.bin", true),
        ("ps1", "Some Game.bin", false),
    ] {
        assert_eq!(is_bios_file(console, name), want, "is_bios_file({console:?}, {name:?})");
    }
}

#[test]
fn shared_memory_only_when_needed() {
    let has = |core: &str| runner_args(core).contains(&"-shared-memory");
    assert!(has("pcsx2"), "PlayStation 2's core crashes without it");
    for core in ["fceumm", "play", "mupen64plus_next", "custom-anything", ""] {
        assert!(!has(core), "{core:?} has no reason to have it");
    }
}

#[test]
fn beetle_lynx_needs_its_boot_rom() {
    let system = tempfile::tempdir().unwrap();
    assert_eq!(missing_bios("mednafen_lynx", system.path()), "lynxboot.img");
    assert_eq!(missing_bios("handy", system.path()), "");
    fs::write(system.path().join("lynxboot.img"), vec![0u8; 100]).unwrap();
    assert!(!missing_bios("mednafen_lynx", system.path()).is_empty(), "a file of the wrong size isn't the boot ROM");
    fs::write(system.path().join("lynxboot.img"), vec![0u8; 512]).unwrap();
    assert_eq!(missing_bios("mednafen_lynx", system.path()), "");
}
