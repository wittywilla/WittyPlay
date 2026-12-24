// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The `wittyplay-game-runner` program: it runs one game for WittyMediaServer, loading a libretro
//! core or the built-in test core, and speaks the protocol on stdin and stdout. It has no options a
//! person needs. It is a process of its own so that a core that
//! crashes, or is up to no good, takes nothing else with it.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use wittyplay_core::pins::{Checked, Pins};

use wittyplay_engine::{self as engine, AvInfo, Engine, EngineError, Handlers, SystemInfo};
use wittyplay_hostsandbox as sandbox;
use wittyplay_ipc as ipc;
use wittyplay_libretro::{Core, Paths};

use crate::host::{Player, run};
use crate::testcore::TestCore;

/// The module's own manifest, which the hello a server checks a new version by reads.
const MANIFEST: &str = include_str!("../../../witty.json");

/// What the command line said.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// The only folder this process may write to.
    pub save: String,
    /// The host started this in a closed room, which is the wall; this program's own limits are a
    /// second one inside it, where the room lets them be put up.
    pub in_room: bool,
    /// The SHA-256 a core an administrator added was approved with. Only in a room.
    pub custom_sha256: String,
    /// Address space limit in MiB; 0 for none.
    pub memory_mb: i64,
    /// This game draws with a graphics card, so allow what a driver needs.
    pub gpu: bool,
    /// This game can't play at low priority.
    pub normal_priority: bool,
    /// This core maps its code through shared memory, so allow files there.
    pub shared_memory: bool,
    /// This core reserves far more address space than it uses, so allow that.
    pub large_address_space: bool,
    /// This core has its save folder as a home folder, which whoever starts this sets up.
    pub own_home: bool,
    /// Say which graphics card games would draw with, and stop.
    pub probe_gpu: bool,
    /// Convert frames drawn on the graphics card to NV12 there, for the encoder.
    pub nv12: bool,
    /// Log what the core asks of Vulkan.
    pub vk_trace: bool,
    /// Make the runner's fixes to what cores get.
    pub core_fixes: bool,
    /// This core may draw with Vulkan, where the graphics card can make a device.
    pub vulkan: bool,
    /// This server has no graphics card, and this core can draw with OpenGL the processor runs.
    pub processor_gl: bool,
}

const USAGE: &str = "Usage of wittyplay-game-runner:
  -save string            the only folder this process may write to
  -memory-mb int          address space limit in MiB; 0 for none
  -in-room                the host started this in a closed room, and says the rest on stdin
  -custom-sha256 string   only with -in-room: load the added core that has this SHA-256
  -gpu                    this game draws with a graphics card, so allow what a driver needs
  -normal-priority        this game can't play at low priority
  -shared-memory          this core maps its code through /dev/shm, so allow files there
  -large-address-space    this core reserves far more address space than it uses, so allow that
  -own-home               this core has its save folder as a home folder, which whoever starts this sets up
  -probe-gpu              say which graphics card games would draw with, and stop
  -nv12                   convert frames drawn on the graphics card to NV12 there, for the encoder
  -vk-trace               log what the core asks of Vulkan
  -core-fixes             make the runner's fixes to what cores get
  -vulkan                 this core may draw with Vulkan, where the graphics card can make a device
  -processor-gl           this server has no graphics card, and this core can draw with OpenGL the processor runs
";

/// What went wrong with the command line.
#[derive(Debug, PartialEq, Eq)]
pub enum FlagError {
    /// `-h`: say how to use it.
    Help,
    /// A flag that doesn't exist, or a value that isn't one.
    Bad(String),
    /// Something that isn't a flag.
    Positional,
}

fn bool_flag(slot: &mut bool, value: Option<&str>, name: &str) -> Result<(), FlagError> {
    *slot = match value {
        None | Some("1" | "t" | "T" | "true" | "TRUE" | "True") => true,
        Some("0" | "f" | "F" | "false" | "FALSE" | "False") => false,
        Some(v) => return Err(FlagError::Bad(format!("invalid boolean value \"{v}\" for -{name}"))),
    };
    Ok(())
}

/// Reads the command line: `-name` or `--name`, `-name=value` or
/// `-name value`, and nothing else.
pub fn parse_flags(args: &[String]) -> Result<Flags, FlagError> {
    let mut f = Flags::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        let Some(body) =
            a.strip_prefix("--").or_else(|| a.strip_prefix('-')).filter(|b| !b.is_empty() && !b.starts_with('-') && !b.starts_with('='))
        else {
            if a == "--" {
                return if i < args.len() { Err(FlagError::Positional) } else { Ok(f) };
            }
            return Err(FlagError::Positional);
        };
        let (name, mut value) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (body, None),
        };
        match name {
            "h" | "help" => return Err(FlagError::Help),
            "in-room" => bool_flag(&mut f.in_room, value.as_deref(), name)?,
            "save" | "memory-mb" | "custom-sha256" => {
                if value.is_none() {
                    if i >= args.len() {
                        return Err(FlagError::Bad(format!("flag needs an argument: -{name}")));
                    }
                    value = Some(args[i].clone());
                    i += 1;
                }
                let v = value.unwrap_or_default();
                if name == "save" {
                    f.save = v;
                } else if name == "custom-sha256" {
                    f.custom_sha256 = v;
                } else {
                    f.memory_mb =
                        v.parse().map_err(|_| FlagError::Bad(format!("invalid value \"{v}\" for flag -memory-mb: parse error")))?;
                }
            }
            "gpu" => bool_flag(&mut f.gpu, value.as_deref(), name)?,
            "normal-priority" => bool_flag(&mut f.normal_priority, value.as_deref(), name)?,
            "shared-memory" => bool_flag(&mut f.shared_memory, value.as_deref(), name)?,
            "large-address-space" => bool_flag(&mut f.large_address_space, value.as_deref(), name)?,
            "own-home" => bool_flag(&mut f.own_home, value.as_deref(), name)?,
            "probe-gpu" => bool_flag(&mut f.probe_gpu, value.as_deref(), name)?,
            "nv12" => bool_flag(&mut f.nv12, value.as_deref(), name)?,
            "vk-trace" => bool_flag(&mut f.vk_trace, value.as_deref(), name)?,
            "core-fixes" => bool_flag(&mut f.core_fixes, value.as_deref(), name)?,
            "vulkan" => bool_flag(&mut f.vulkan, value.as_deref(), name)?,
            "processor-gl" => bool_flag(&mut f.processor_gl, value.as_deref(), name)?,
            _ => return Err(FlagError::Bad(format!("flag provided but not defined: -{name}"))),
        }
    }
    Ok(f)
}

/// A server checks a new version by starting it with `--wms-helper`: it says who it is, in
/// WittyModule's words, and leaves when the server closes the pipe. It comes before the flags, and
/// before any sandbox or core.
pub fn hello(args: &[String]) -> Option<i32> {
    if args.len() != 1 || args[0] != "--wms-helper" {
        return None;
    }
    let line = match hello_line(MANIFEST) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("wittyplay-game-runner: {e}");
            return Some(1);
        }
    };
    if std::io::stdout().write_all(line.as_bytes()).and_then(|()| std::io::stdout().flush()).is_err() {
        return Some(1);
    }
    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    Some(0)
}

/// What the hello says, as a line: the module's id, version and API number.
pub fn hello_line(manifest: &str) -> Result<String, String> {
    let m: serde_json::Value = serde_json::from_str(manifest).map_err(|e| e.to_string())?;
    let text = |k: &str| m.get(k).and_then(|v| v.as_str()).ok_or_else(|| format!("the manifest has no {k}"));
    let api = match m.get("api") {
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        Some(serde_json::Value::String(s)) => s.parse().ok(),
        _ => None,
    }
    .ok_or("the manifest has no api")?;
    // Keys in order.
    let v = serde_json::json!({ "api": api, "module": text("id")?, "version": text("version")? });
    Ok(format!("{v}\n"))
}

/// Keeps a core from holding the process open: everything has been saved by the time it closes, and
/// some cores hang waiting for their own threads.
struct BoundedClose(Core);

impl Engine for BoundedClose {
    fn system_info(&self) -> SystemInfo {
        self.0.system_info()
    }
    fn load_game(&mut self, path: &str) -> Result<AvInfo, EngineError> {
        self.0.load_game(path)
    }
    fn run(&mut self) {
        self.0.run();
    }
    fn reset(&mut self) {
        self.0.reset();
    }
    fn save_state(&mut self) -> Vec<u8> {
        self.0.save_state()
    }
    fn load_state(&mut self, b: &[u8]) -> bool {
        self.0.load_state(b)
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.0.save_ram()
    }
    fn load_save_ram(&mut self, b: &[u8]) -> bool {
        self.0.load_save_ram(b)
    }
    fn close(&mut self) {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(5));
            std::process::exit(0);
        });
        self.0.close();
    }
    fn discs(&mut self) -> Option<&mut dyn engine::Discs> {
        self.0.discs()
    }
    fn devices(&mut self) -> Option<&mut dyn engine::Devices> {
        self.0.devices()
    }
    fn options(&mut self) -> Option<&mut dyn engine::Options> {
        self.0.options()
    }
    fn cheats(&mut self) -> Option<&mut dyn engine::Cheats> {
        self.0.cheats()
    }
    fn output(&mut self) -> Option<&mut dyn engine::Output> {
        self.0.output()
    }
    fn frame_finisher(&mut self) -> Option<&mut dyn engine::FrameFinisher> {
        self.0.frame_finisher()
    }
    fn state_into(&mut self) -> Option<&mut dyn engine::StateInto> {
        self.0.state_into()
    }
    fn prober(&mut self) -> Option<&mut dyn engine::Prober> {
        self.0.prober()
    }
}

impl Player for BoundedClose {
    fn renderer(&self) -> String {
        self.0.renderer()
    }
}

/// Only a core the release lists, unchanged, is loaded ([`Pins::open`]), and in a room one an
/// administrator approved, by the hash it was approved with.
fn check_core(core: &str, custom_sha256: &str) -> Result<Option<Checked>, String> {
    let path = std::path::Path::new(core);
    if !custom_sha256.is_empty() {
        return Pins::approved(path, custom_sha256).map(Some);
    }
    // A debug build also runs the project's own test core; a release never does.
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if cfg!(debug_assertions) && (name.starts_with("fake_libretro") || name.contains("wittyplay_fakecore")) {
        return Ok(None);
    }
    Pins::embedded().open(path).map(Some)
}

fn open(l: ipc::Load, h: Handlers, custom_sha256: &str, in_room: bool) -> Result<Box<dyn Player>, String> {
    if l.core == ipc::TEST_CORE {
        let mut c = TestCore::new(h);
        c.apply_options(&l.options);
        return Ok(Box::new(c));
    }
    let checked = check_core(&l.core, custom_sha256)?;
    // A room may have no way to reach a file by its open handle; its files can't be changed there,
    // so the path is the file that was checked.
    let from = match &checked {
        Some(c) if !in_room || std::path::Path::new(c.from()).exists() => c.from(),
        _ => l.core.as_str(),
    };
    let paths = Paths { system: l.system, save: l.save, assets: l.assets };
    let core = Core::load_from(&l.core, from, paths, l.options, h).map_err(|e| e.to_string())?;
    if let Some(c) = checked {
        c.keep();
    }
    Ok(Box::new(BoundedClose(core)))
}

/// Reads what a runner in a room is told before anything else: the folder it may write.
fn read_room(input: impl std::io::Read) -> Result<ipc::InRoom, String> {
    let mut rd = ipc::Reader::new(input);
    let (t, p) = rd.read_message().map_err(|e| e.to_string())?;
    if t != ipc::CMD_ROOM {
        return Err(format!("expected to be told about the room, got {t}"));
    }
    serde_json::from_slice(p).map_err(|e| e.to_string())
}

/// The program. Returns the exit code.
pub fn main(args: Vec<String>) -> i32 {
    if let Some(code) = hello(&args) {
        return code;
    }
    let f = match parse_flags(&args) {
        Ok(f) => f,
        Err(FlagError::Help) => {
            eprint!("{USAGE}");
            return 0;
        }
        Err(FlagError::Bad(m)) => {
            eprintln!("{m}\n{USAGE}");
            return 2;
        }
        Err(FlagError::Positional) => {
            eprintln!("wittyplay-game-runner is started by WittyMediaServer");
            return 2;
        }
    };
    // OpenGL the processor runs is still a graphics driver, with a driver's appetite for address
    // space, so it gets the limits a card's driver gets (`Limits::gpu`): without them a big core, its
    // fast memory and a software driver couldn't fit, and the game shut itself down.
    if f.processor_gl {
        wittyplay_libretro::allow_processor_gl();
    }
    wittyplay_libretro::trace_vulkan(f.vk_trace);
    wittyplay_libretro::fix_cores(f.core_fixes);
    if f.vulkan {
        wittyplay_libretro::allow_vulkan();
    }
    wittyplay_libretro::want_nv12(f.nv12);
    if !f.custom_sha256.is_empty() && !f.in_room {
        eprintln!("wittyplay-game-runner: an added core is only loaded in a room\n{USAGE}");
        return 2;
    }
    let mut save = f.save.clone();
    if f.in_room {
        // The room's paths are only known once it is made, so they come first on the stream.
        match read_room(std::io::stdin().lock()) {
            Ok(r) => save = r.save,
            Err(e) => {
                eprintln!("wittyplay-game-runner: {e}");
                return 1;
            }
        }
    }
    let limits = sandbox::Limits {
        save_dir: PathBuf::from(&save),
        memory_mb: f.memory_mb,
        gpu: f.gpu || f.probe_gpu || f.processor_gl,
        normal: f.normal_priority,
        shared_memory: f.shared_memory,
        large_address_space: f.large_address_space,
    };
    // This starts the program again, so it comes before anything that can't happen twice. A room
    // is already closed, and has read its first message, so nothing is started again there.
    // A wall that can't be put up means no core is loaded; the person is told why.
    let in_room = f.in_room;
    let mut refused = if in_room { None } else { sandbox::confine(&limits).err().map(|e| no_wall(&e)) };
    // Cores print to stdout, so the protocol goes elsewhere before one is loaded.
    let out = match sandbox::claim_stdout() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("wittyplay-game-runner: {e}");
            return 1;
        }
    };
    // The sandbox goes on from the thread that will run the core, as some of its layers apply to one
    // thread and whatever that thread starts.
    let mut result: Result<(), String> = Ok(());
    let probe = f.probe_gpu;
    let started = wittyplay_libretro::on_core_thread(|| {
        if let Err(e) = sandbox::apply(&limits) {
            if in_room {
                // A room may forbid a wall inside it; the room itself holds.
                eprintln!("sandbox: the room holds; a second layer couldn't be added: {e}");
            } else {
                refused.get_or_insert_with(|| no_wall(&e));
            }
        }
        let mut out = out;
        if let Some(why) = refused {
            eprintln!("sandbox: {why}");
            if probe {
                let _ = writeln!(out, "none: {why}");
                std::process::exit(0);
            }
            let mut refuse = |_: ipc::Load, _: Handlers| Err(why.clone());
            result = run(std::io::stdin(), out, &mut refuse).map_err(|e| e.to_string());
            return;
        }
        if probe {
            probe_gpu(&mut out);
        }
        let mut open_one = |l: ipc::Load, h: Handlers| open(l, h, &f.custom_sha256, in_room);
        result = run(std::io::stdin(), out, &mut open_one).map_err(|e| e.to_string());
    });
    let err = started.map_err(|e| e.to_string()).and(result);
    if let Err(e) = err {
        eprintln!("wittyplay-game-runner: {e}");
        return 1;
    }
    0
}

/// What a person reads when a game doesn't start for want of a wall.
fn no_wall(e: &dyn std::fmt::Display) -> String {
    format!("This game didn't start: this server can't wall off a game's program ({e}).")
}

/// Says which graphics card games would draw with, in the lines the server reads, and ends the
/// process.
fn probe_gpu(out: &mut std::fs::File) -> ! {
    match wittyplay_libretro::probe_gpu() {
        Err(e) => {
            let _ = writeln!(out, "none: {e}");
            std::process::exit(0);
        }
        Ok(info) => {
            // The card's name first, on a line of its own: the server's reader starts there.
            let _ = writeln!(out, "gpu: {}", info.renderer);
            let _ = writeln!(out, "vendor: {}", info.vendor);
            let _ = writeln!(out, "version: {}", info.version);
            if info.vram_mb > 0 {
                let _ = writeln!(out, "vram-mb: {}", info.vram_mb);
            }
            let _ = writeln!(out, "vulkan: {}", info.vulkan);
            // Straight out, with the graphics driver as it is: nothing is left to tidy, and the
            // driver's threads are stopped with the process rather than racing a teardown.
            let _ = out.sync_all();
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flags_read_as_go_reads_them() {
        let f = parse_flags(&args(&["-save", "/s", "-memory-mb=512", "--gpu", "-normal-priority=true", "-nv12=false"])).unwrap();
        assert_eq!(f.save, "/s");
        assert_eq!(f.memory_mb, 512);
        assert!(f.gpu && f.normal_priority && !f.nv12);
        assert_eq!(parse_flags(&args(&["stray"])), Err(FlagError::Positional));
        assert!(matches!(parse_flags(&args(&["-nope"])), Err(FlagError::Bad(_))));
        assert!(matches!(parse_flags(&args(&["-memory-mb", "lots"])), Err(FlagError::Bad(_))));
        assert!(matches!(parse_flags(&args(&["-save"])), Err(FlagError::Bad(_))));
        let f = parse_flags(&args(&["-custom-sha256", "ab", "-in-room"])).unwrap();
        assert!(f.in_room && f.custom_sha256 == "ab");
        assert_eq!(main(args(&["-custom-sha256", "ab"])), 2, "an added core outside a room");
    }

    #[test]
    fn the_hello_is_the_manifests_words() {
        let l = hello_line(r#"{"id":"m","version":"1.2.3","api":"7"}"#).unwrap();
        assert_eq!(l, "{\"api\":7,\"module\":\"m\",\"version\":\"1.2.3\"}\n");
        assert!(hello_line("{}").is_err());
        assert!(hello(&args(&["-gpu"])).is_none());
    }
}
