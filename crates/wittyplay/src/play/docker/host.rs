// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What it takes to start a standalone emulator for one person: its command line, the keys and firmware it needs
//! copied beside its settings, the folder of a game that is a dump, its own copy where it can't share one, and the
//! controllers written into its own settings (Go's rpc/docker_host.go and rpc/docker_input.go).

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use wittyplay_docker::{CONTAINER_BIOS, CONTAINER_PROGRAM, CONTAINER_ROM, CONTAINER_SAVES};
use wittyplay_emulators::configfile::{Edit, Value as CfValue};
use wittyplay_emulators::{Applied, Artifact, Choice, Emulator, FileEdits, Installed, Values, inputmap};

/// The most firmware copied for one person at a start.
pub const MAX_PLACED: i64 = 2 << 30;

/// The command that starts the emulator in a container: the program, then its arguments. `settings_args` are the
/// settings' own arguments, put where the template says `{settings}` (before the game's if it doesn't). `rom_name`
/// is the game's path under the game folder.
pub fn command_line(e: &Emulator, art: Option<&Artifact>, entry: &str, settings_args: &[String], rom_name: &str) -> Vec<String> {
    let tmpl: &[String] = match art {
        Some(a) if !a.args.is_empty() => &a.args,
        _ => &e.args,
    };
    let game = format!("{CONTAINER_ROM}/{rom_name}");
    let config = format!("{CONTAINER_SAVES}/{}", art.map_or("config", Artifact::settings_dir));
    let fill = |a: &str| a.replace("{game}", &game).replace("{config}", &config).replace("{bios}", CONTAINER_BIOS);
    let mut out = vec![format!("{CONTAINER_PROGRAM}/{entry}")];
    let has_game = tmpl.iter().any(|a| a.contains("{game}"));
    let mut placed = false;
    for a in tmpl {
        if a == "{settings}" {
            out.extend(settings_args.iter().cloned());
            placed = true;
            continue;
        }
        if a.contains("{game}") && !placed {
            out.extend(settings_args.iter().cloned());
            placed = true;
        }
        out.push(fill(a));
    }
    if !has_game {
        if !placed {
            out.extend(settings_args.iter().cloned());
        }
        out.push(game);
    }
    out
}

/// A path in a setting's value, turned from where a container sees it to where this machine has it.
pub fn host_paths(v: &Values, saves: &Path, bios_dir: &str) -> Values {
    let under = |s: &str, root: &str| s == root || s.strip_prefix(root).is_some_and(|r| r.starts_with('/'));
    let mut out = Values::new();
    for (k, val) in v {
        let Some(s) = val.as_str() else {
            out.insert(k.clone(), val.clone());
            continue;
        };
        let s = if under(s, CONTAINER_BIOS) {
            if bios_dir.is_empty() { s.to_string() } else { join_slash(Path::new(bios_dir), s.strip_prefix(CONTAINER_BIOS).unwrap_or("")) }
        } else if under(s, CONTAINER_SAVES) {
            join_slash(saves, s.strip_prefix(CONTAINER_SAVES).unwrap_or(""))
        } else {
            s.to_string()
        };
        out.insert(k.clone(), Value::String(s));
    }
    out
}

fn join_slash(root: &Path, rest: &str) -> String {
    let mut p = root.to_path_buf();
    for part in rest.split('/').filter(|s| !s.is_empty() && *s != ".") {
        p.push(part);
    }
    p.to_string_lossy().into_owned()
}

/// What to give the emulator as the game, for a game that is a dump in a folder: the folder (for a disc dump
/// named by its marker file, or a Wii U title's folder with its code in it), and the file to run inside it.
pub fn dump_root(rom: &Path) -> (PathBuf, String) {
    let base = rom.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = rom.parent().unwrap_or(Path::new("")).to_path_buf();
    if base.eq_ignore_ascii_case("PS3_DISC.SFB") {
        return (dir, String::new());
    }
    let dir_name = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if base.to_lowercase().ends_with(".rpx") && dir_name.eq_ignore_ascii_case("code") {
        return (dir.parent().unwrap_or(Path::new("")).to_path_buf(), format!("{dir_name}/{base}"));
    }
    (rom.to_path_buf(), String::new())
}

/// Copies one file, atomically (beside it first, then renamed).
pub fn copy_file(from: &Path, to: &Path, mode: u32) -> std::io::Result<()> {
    let tmp = PathBuf::from(format!("{}.wittyplay-tmp", to.display()));
    let result = (|| {
        let mut input = fs::File::open(from)?;
        let mut out = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
        std::io::copy(&mut input, &mut out)?;
        out.flush()?;
        set_mode(&tmp, mode)?;
        drop(out);
        fs::rename(&tmp, to)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> std::io::Result<()> {
    Ok(())
}

/// The folder an emulator that keeps its data beside its program gets its own copy of for one person, made again
/// only when the installed version changes.
pub fn portable_copy(inst: &Installed, saves: &Path) -> std::io::Result<PathBuf> {
    let dir = saves.join("app");
    let marker = dir.join(".wittyplay-version");
    let want = format!("{} {}", inst.version, inst.sha256);
    if fs::read(&marker).is_ok_and(|b| b == want.as_bytes()) {
        return Ok(dir);
    }
    fs::create_dir_all(&dir)?;
    copy_tree_newer(&inst.dir, &dir)?;
    fs::write(&marker, want)?;
    Ok(dir)
}

fn copy_tree_newer(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (p, dest) = (entry.path(), to.join(entry.file_name()));
        let info = fs::symlink_metadata(&p)?;
        if info.is_dir() {
            fs::create_dir_all(&dest)?;
            copy_tree_newer(&p, &dest)?;
        } else if info.is_file() {
            // A copy is left as it is when it's already as new and as big; links aren't copied (the installer allowed
            // only links inside the folder, and Windows needs none).
            if fs::metadata(&dest).is_ok_and(|d| d.len() == info.len() && d.modified().ok() >= info.modified().ok()) {
                continue;
            }
            copy_file(&p, &dest, 0o700)?;
        }
    }
    Ok(())
}

/// Copies the files an emulator needs to find its firmware (named in its `seed`) from the server's BIOS folder
/// into one person's folder, unless they have them.
pub fn seed_firmware(e: &Emulator, bios_dir: &str, saves: &Path) -> std::io::Result<()> {
    if bios_dir.is_empty() {
        return Ok(());
    }
    for name in &e.seed {
        let to = saves.join(name);
        if fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        let from = Path::new(bios_dir).join(name);
        if !fs::metadata(&from).is_ok_and(|m| m.is_file()) {
            continue;
        }
        copy_file(&from, &to, 0o600)?;
    }
    Ok(())
}

/// Copies the keys and firmware the owner put in the BIOS folder to where each emulator looks for them on the
/// system it runs on (the emulator's `place` list). What isn't there is left; the status says so. Never more than
/// [`MAX_PLACED`] bytes at a start, and never into anything but a plain file.
pub fn place_firmware(e: &Emulator, goos: &str, bios_dir: &str, saves: &Path) -> std::io::Result<()> {
    if bios_dir.is_empty() {
        return Ok(());
    }
    let mut total = 0i64;
    for pl in e.placements(goos) {
        let from = Path::new(bios_dir).join(pl.from.replace('/', std::path::MAIN_SEPARATOR_STR));
        let to = saves.join(pl.to.replace('/', std::path::MAIN_SEPARATOR_STR));
        let Ok(st) = fs::symlink_metadata(&from) else { continue };
        if st.is_file() {
            copy_if_newer(&from, &to, &st, &mut total)?;
        } else if st.is_dir() {
            place_tree(&from, &to, &mut total)?;
        }
    }
    Ok(())
}

fn place_tree(from: &Path, to: &Path, total: &mut i64) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (p, dest) = (entry.path(), to.join(entry.file_name()));
        let info = fs::symlink_metadata(&p)?;
        if info.is_dir() {
            place_tree(&p, &dest, total)?;
        } else if info.is_file() {
            copy_if_newer(&p, &dest, &info, total)?;
        } // links and the rest are left out
    }
    Ok(())
}

fn copy_if_newer(from: &Path, to: &Path, st: &fs::Metadata, total: &mut i64) -> std::io::Result<()> {
    if let Ok(have) = fs::symlink_metadata(to)
        && have.is_file()
        && have.len() == st.len()
        && have.modified().ok() >= st.modified().ok()
    {
        return Ok(());
    }
    *total += i64::try_from(st.len()).unwrap_or(i64::MAX);
    if *total > MAX_PLACED {
        return Err(std::io::Error::other(format!("the firmware to copy is larger than {MAX_PLACED} bytes")));
    }
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    if let Ok(have) = fs::symlink_metadata(to)
        && !have.is_file()
    {
        return Err(std::io::Error::other(format!("{} isn't a plain file", to.display())));
    }
    copy_file(from, to, 0o600)
}

/// Writes the keys each player's buttons press (`keys.p1` to `keys.p4`, or WittyPlay's own) into the emulator's
/// own controller settings before it starts, named as the emulator names them on the system it runs on: X11 in a
/// container or the local sandbox, this machine's own on its desktop.
pub fn write_input_map(e: &Emulator, dir: &Path, eff: &Values, goos: &str, on_host: bool) -> Result<(), String> {
    let goos = if on_host { goos } else { "linux" };
    let id = e.base();
    if !inputmap::supported(id) {
        return Ok(());
    }
    let km = wittyplay_inputagent::parse_keys(&super::keys_json(eff)).map_err(|e| format!("the key map: {e}"))?;
    let targets = inputmap::targets(id, goos, &km).map_err(|e| e.to_string())?;
    let mut applied = Applied::default();
    let mut whole: Vec<(String, Vec<u8>)> = Vec::new();
    for t in targets {
        if t.path.is_empty() {
            let CfValue::Str(text) = t.value else { return Err(format!("a whole file for {} that isn't text", t.file)) };
            whole.push((t.file, text.into_bytes()));
            continue;
        }
        let fe = applied.edits.entry(t.file).or_insert_with(FileEdits::default);
        fe.format = t.format;
        fe.edits.push(Edit { path: t.path, value: t.value });
    }
    write_whole(dir, &whole)?;
    applied.write_files(dir).map_err(|e| e.to_string())
}

/// Writes whole files into the settings folder, each beside itself first and then renamed, refusing a name that
/// leads out of it and a file that is not a plain one.
pub fn write_whole(dir: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for (name, body) in files {
        let local = Path::new(name);
        if local.as_os_str().is_empty() || local.is_absolute() || local.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("the controller file {name:?} isn't inside the settings folder"));
        }
        let path = dir.join(local);
        if let Some(d) = path.parent()
            && d != dir
        {
            ensure_inside(dir, d)?;
        }
        if let Ok(st) = fs::symlink_metadata(&path)
            && !st.is_file()
        {
            return Err(format!("the controller file {name} isn't a plain file"));
        }
        let tmp = PathBuf::from(format!("{}.wittyplay-tmp", path.display()));
        let _ = fs::remove_file(&tmp);
        fs::write(&tmp, body).map_err(|e| e.to_string())?;
        set_mode(&tmp, 0o600).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    Ok(())
}

/// Makes the folders of `d` under `root` one at a time, refusing a link on the way (an emulator may have left one).
fn ensure_inside(root: &Path, d: &Path) -> Result<(), String> {
    let rel = d.strip_prefix(root).map_err(|e| e.to_string())?;
    let mut cur = root.to_path_buf();
    for part in rel.components() {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(st) if st.is_dir() => {}
            Ok(_) => return Err(format!("{} isn't a folder", cur.display())),
            Err(_) => fs::create_dir(&cur).map_err(|e| e.to_string())?,
        }
    }
    Ok(())
}

/// The names a person may choose from for a stream's encoder.
pub const ENCODER_AUTO: &str = "auto";

const HOST_ENCODER_NAMES: [(&str, &str); 4] =
    [("h264_nvenc", "nvenc"), ("h264_qsv", "qsv"), ("h264_amf", "amf"), ("h264_videotoolbox", "videotoolbox")];

/// The encoder to ask for: the one chosen, or with "auto" the first graphics-card encoder that works on this
/// machine's own desktop, else the processor's.
pub fn emulator_encoder(chosen: &str, working: &[String], offered: &[&str], on_host: bool) -> String {
    if !chosen.is_empty() && chosen != ENCODER_AUTO {
        return chosen.to_string();
    }
    if on_host {
        for w in working {
            if let Some((_, n)) = HOST_ENCODER_NAMES.iter().find(|(k, _)| k == w)
                && offered.contains(n)
            {
                return (*n).to_string();
            }
        }
    }
    "x264".into()
}

/// What an encoder choice offers on this system.
pub fn encoder_choices() -> Vec<Choice> {
    let mut out = vec![
        Choice::new(ENCODER_AUTO, "The graphics card when one works here, else the processor"),
        Choice::new("x264", "The processor (x264)"),
    ];
    match std::env::consts::OS {
        "linux" => out.push(Choice::new("vaapi", "The graphics card (VA-API; needs it passed through)")),
        "macos" => out.push(Choice::new("videotoolbox", "This Mac's media engine (VideoToolbox)")),
        "windows" => {
            out.push(Choice::new("nvenc", "An NVIDIA graphics card (NVENC)"));
            out.push(Choice::new("qsv", "Intel graphics (Quick Sync)"));
            out.push(Choice::new("amf", "An AMD graphics card (AMF)"));
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wittyplay_emulators::find;

    /// The command line gets the config folder, the settings' arguments and the game where the template says
    /// (Go's TestCommandLine).
    #[test]
    fn the_command_line() {
        let dolphin = find("dolphin").unwrap();
        let art =
            Artifact { args: ["-u", "{config}", "-b", "{settings}", "-e", "{game}"].map(String::from).to_vec(), ..Default::default() };
        let got = command_line(&dolphin, Some(&art), "Dolphin.app/Contents/MacOS/Dolphin", &["--extra".into()], "g.iso");
        let want: Vec<String> =
            ["/opt/emulator/Dolphin.app/Contents/MacOS/Dolphin", "-u", "/saves/config", "-b", "--extra", "-e", "/game/g.iso"]
                .map(String::from)
                .to_vec();
        assert_eq!(got, want);
        // No {game}: it goes last, with the settings' arguments before it.
        let plain = Emulator { args: vec!["-f".into()], ..Default::default() };
        let art = Artifact { config_dir: "home/x".into(), ..Default::default() };
        assert_eq!(command_line(&plain, Some(&art), "e", &["--s".into()], "g.nds"), ["/opt/emulator/e", "-f", "--s", "/game/g.nds"]);
        // {config} is the build's own settings folder.
        let cfg = Emulator { args: vec!["--config={config}/a.ini".into(), "{game}".into()], ..Default::default() };
        let art = Artifact { config_dir: "config/ppsspp".into(), ..Default::default() };
        assert_eq!(command_line(&cfg, Some(&art), "e", &[], "g")[1], "--config=/saves/config/ppsspp/a.ini");
    }

    /// Paths a container sees in a setting are turned into this machine's own (Go's TestHostPaths).
    #[test]
    fn host_paths_turn_back() {
        let mut v = Values::new();
        for (k, val) in
            [("biosFolder", json!("/bios")), ("other", json!("/biosphere")), ("n", json!(2.0)), ("saves", json!("/saves/memcards"))]
        {
            v.insert(k.to_string(), val);
        }
        let got = host_paths(&v, Path::new("/s"), "/b");
        assert!(got["biosFolder"] == "/b" && got["other"] == "/biosphere" && got["n"] == 2.0, "{got:?}");
        assert_eq!(got["saves"], Path::new("/s").join("memcards").to_string_lossy().as_ref());
    }

    /// A dump in a folder runs from its folder (Go's TestDumpRoot).
    #[test]
    fn dump_roots() {
        let p = |s: &str| PathBuf::from(s.replace('/', std::path::MAIN_SEPARATOR_STR));
        for (input, root, rel) in [
            ("/g/PS3/Game/PS3_DISC.SFB", "/g/PS3/Game", ""),
            ("/g/WiiU/Game/code/run.rpx", "/g/WiiU/Game", "code/run.rpx"),
            ("/g/WiiU/run.rpx", "/g/WiiU/run.rpx", ""),
            ("/g/PS2/game.iso", "/g/PS2/game.iso", ""),
        ] {
            assert_eq!(dump_root(&p(input)), (p(root), rel.to_string()), "{input}");
        }
        let e = Emulator { args: vec!["-g".into(), "{game}".into()], ..Default::default() };
        assert_eq!(command_line(&e, None, "Cemu", &[], "Game/code/run.rpx")[2], "/game/Game/code/run.rpx");
    }

    /// Keys and firmware the owner put in the BIOS folder are copied to where each emulator looks, on the system it
    /// runs on (Go's TestSwitchKeysAndFirmware; the status half is in the catalog tests).
    #[test]
    fn keys_and_firmware_are_placed() {
        let (bios, saves) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(bios.path().join("prod.keys"), "keys").unwrap();
        fs::create_dir_all(bios.path().join("switch-firmware").join("a.nca")).unwrap();
        fs::write(bios.path().join("switch-firmware").join("a.nca").join("00"), "nca").unwrap();
        let b = bios.path().to_string_lossy().into_owned();
        place_firmware(&find("ryujinx").unwrap(), "linux", &b, saves.path()).unwrap();
        for want in ["config/system/prod.keys", "config/bis/system/Contents/registered/a.nca/00"] {
            assert!(saves.path().join(want).is_file(), "{want}");
        }
        assert!(!saves.path().join("config/system/title.keys").exists(), "title.keys was made from nothing");
        place_firmware(&find("lichii").unwrap(), "windows", &b, saves.path()).unwrap();
        assert!(saves.path().join("app/user/keys/prod.keys").is_file(), "Lichii on Windows");
    }

    /// Whole files stay inside the settings folder.
    #[test]
    fn whole_files_stay_inside() {
        let dir = tempfile::tempdir().unwrap();
        write_whole(dir.path(), &[("a/b.xml".into(), b"x".to_vec())]).unwrap();
        assert_eq!(fs::read(dir.path().join("a/b.xml")).unwrap(), b"x");
        for bad in ["../x", "/x", "a/../../x", ""] {
            assert!(write_whole(dir.path(), &[(bad.into(), vec![])]).is_err(), "{bad}");
        }
    }

    /// The encoder asked for is the one chosen, or the best that works on this machine's own desktop.
    #[test]
    fn encoders_are_chosen() {
        let working = vec!["h264_nvenc".to_string()];
        assert_eq!(emulator_encoder("qsv", &working, &["nvenc"], true), "qsv");
        assert_eq!(emulator_encoder("auto", &working, &["nvenc"], true), "nvenc");
        assert_eq!(emulator_encoder("", &working, &["nvenc"], false), "x264");
        assert_eq!(emulator_encoder("auto", &working, &[], true), "x264");
    }
}
