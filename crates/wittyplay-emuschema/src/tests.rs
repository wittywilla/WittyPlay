// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tool's tests, ported from the Go ones (`extract_test.go`) plus tests for the pieces Rust
//! adds (the fetch seam, the command line, the file layout). Each extractor is tested on a few
//! lines of its emulator's real source (see [`crate::fixtures`]); nothing here touches the
//! network except the test that is ignored for it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use wittyplay_emulators::schemas::{SchemaFile, schema_ids};
use wittyplay_emulators::{Choice, Setting};

use crate::build::{Dflt, Opt, settings};
use crate::cpp::{eval_num, preprocess};
use crate::fixtures::*;
use crate::{Fetch, Files, SOURCES, cli, dolphin, fetch, parse_args, render, run, source};
use crate::{cemu, flycast, lichii, melonds, pcsx2, ppsspp, rpcs3, ryujinx, xemu};

/// Makes the files an extractor reads.
fn files(list: &[(&str, &str)]) -> Files {
    list.iter().map(|(p, s)| ((*p).to_string(), (*s).to_string())).collect()
}

/// Returns the option at a path.
fn find<'a>(opts: &'a [Opt], path: &[&str]) -> &'a Opt {
    match opts.iter().find(|o| o.path.iter().map(String::as_str).eq(path.iter().copied())) {
        Some(o) => o,
        None => panic!("no option at {path:?} in {}", opts.len()),
    }
}

fn flag(b: bool) -> Option<Dflt> {
    Some(Dflt::Bool(b))
}
fn num(f: f64) -> Option<Dflt> {
    Some(Dflt::Num(f))
}
fn text(s: &str) -> Option<Dflt> {
    Some(Dflt::Str(s.to_string()))
}

#[test]
fn dolphin() {
    let f = files(&[
        ("Source/Core/Core/Config/MainSettings.cpp", DOLPHIN_MAIN),
        ("Source/Core/Core/Config/GraphicsSettings.cpp", DOLPHIN_GFX),
        ("Source/Core/VideoCommon/VideoConfig.h", DOLPHIN_VIDEO),
        ("Source/Core/Core/PowerPC/PowerPC.h", DOLPHIN_POWERPC),
        ("Source/Core/Core/HW/Memmap.h", DOLPHIN_MEMMAP),
    ]);
    let opts = dolphin::extract(&f).unwrap();
    let o = find(&opts, &["Core", "CPUThread"]);
    assert!(
        o.default == flag(false) && o.file == "Config/Dolphin.ini" && o.values.as_ref().unwrap()["true"] == "True",
        "CPU thread: {o:?}"
    );
    let o = find(&opts, &["Core", "CPUCore"]);
    assert!(o.default == text("1") && o.choices.len() == 4 && o.choices[1].label == "JIT 64", "CPU core: {o:?}");
    let o = find(&opts, &["Core", "MEM1Size"]);
    assert_eq!(o.default, num(f64::from(0x0180_0000)), "MEM1: {o:?}");
    let o = find(&opts, &["Settings", "AspectRatio"]);
    assert!(o.file == "Config/GFX.ini" && o.default == text("0") && o.choices[1].label == "Force wide", "aspect: {o:?}");
    let o = find(&opts, &["Settings", "WidescreenHeuristicWidescreenRatio"]);
    assert_eq!(o.default, num((16.0 / 9.0) / (4.0 / 3.0)), "ratio: {o:?}");
    find(&opts, &["Core", "AdapterRumble3"]);
    assert!(!opts.iter().any(|o| o.path[1] == "WASAPIDevice"), "a Windows-only setting");
    let (list, _) = settings(&opts, Some(dolphin::prefix));
    assert!(list.iter().any(|s| s.label == "Dump path" && s.fixed), "a path is offered");
}

#[test]
fn pcsx2() {
    let f = files(&[("pcsx2/Pcsx2Config.cpp", PCSX2_CPP), ("pcsx2/Config.h", PCSX2_H)]);
    let opts = pcsx2::extract(&f).unwrap();
    let o = find(&opts, &["EmuCore/GS", "VsyncEnable"]);
    assert!(o.typ == "bool" && o.default == flag(false) && o.file == "PCSX2/inis/PCSX2.ini", "vsync: {o:?}");
    let o = find(&opts, &["EmuCore/GS", "pcrtc_antiblur"]);
    assert_eq!(o.default, flag(true), "anti-blur: {o:?}");
    let o = find(&opts, &["EmuCore/GS", "AspectRatio"]);
    assert!(o.default == text("Auto 4:3/3:2") && o.choices.len() == 3, "aspect: {o:?}");
    let o = find(&opts, &["EmuCore/GS", "Renderer"]);
    assert!(o.default == text("-1") && o.choices.len() == 4, "renderer: {o:?}");
    let o = find(&opts, &["EmuCore/GS", "upscale_multiplier"]);
    assert!(o.typ == "float" && o.default == num(1.0), "upscale: {o:?}");
    let o = find(&opts, &["EmuCore/GS", "VsyncQueueSize"]);
    assert_eq!(o.default, num(2.0), "queue: {o:?}");
    find(&opts, &["EmuCore/GS", "SyncToHostRefreshRate"]);
    find(&opts, &["EmuCore/GS", "HWDumpDirectory"]);
}

#[test]
fn ppsspp() {
    let f = files(&[("Core/Config.cpp", PPSSPP_CPP), ("Core/ConfigValues.h", PPSSPP_VALUES)]);
    let opts = ppsspp::extract(&f).unwrap();
    let o = find(&opts, &["Graphics", "InternalResolution"]);
    assert!(o.default == num(2.0) && o.file == "PSP/SYSTEM/ppsspp.ini", "resolution: {o:?}");
    let o = find(&opts, &["Graphics", "UberShaderVertex"]);
    assert!(o.default == flag(true) && o.values.as_ref().unwrap()["false"] == "False", "uber shader: {o:?}");
    let o = find(&opts, &["Sound", "FastForwardSpeed"]);
    assert!(o.typ == "float" && o.default == num(1.0), "speed: {o:?}");
    for o in &opts {
        assert!(
            !matches!(o.path[1].as_str(), "GlobalVolume" | "GraphicsBackend" | "ShowTouchCross"),
            "{:?} was read: never saved, saved by a translator, or input",
            o.path
        );
    }
}

#[test]
fn melonds() {
    let f = files(&[("src/frontend/qt_sdl/Config.cpp", MELONDS_CPP), ("src/frontend/qt_sdl/EmuInstance.h", MELONDS_H)]);
    let opts = melonds::extract(&f).unwrap();
    let o = find(&opts, &["3D", "Renderer"]);
    assert!(
        o.typ == "enum" && o.default == text("0") && o.choices.len() == 3 && o.choices[1].label == "Open GL" && o.file == "melonDS.toml",
        "renderer: {o:?}"
    );
    let o = find(&opts, &["Instance0", "Audio", "Volume"]);
    assert!(o.default == num(256.0) && o.max == 256.0, "volume: {o:?}");
    let o = find(&opts, &["Instance0", "Window0", "ScreenSwap"]);
    assert!(o.typ == "bool" && o.default == flag(false), "swap: {o:?}");
    let o = find(&opts, &["TargetFPS"]);
    assert!(o.typ == "float" && o.default == num(60.0), "fps: {o:?}");
    find(&opts, &["3D", "Soft", "Threaded"]);
    find(&opts, &["DS", "BIOS9Path"]);
    for o in &opts {
        assert!(!o.path.join(".").contains("Keyboard") && !o.path[0].contains("Recent"), "{:?} was read", o.path);
    }
}

#[test]
fn flycast() {
    let f = files(&[("core/cfg/option.cpp", FLYCAST_CPP), ("core/cfg/option.h", FLYCAST_H), ("core/types.h", FLYCAST_TYPES)]);
    let opts = flycast::extract(&f).unwrap();
    let o = find(&opts, &["config", "rend.WideScreen"]);
    assert!(o.default == flag(false) && o.group == "Rendering" && o.label == "Wide screen" && o.file == "emu.cfg", "widescreen: {o:?}");
    let o = find(&opts, &["config", "rend.DelayFrameSwapping"]);
    assert_eq!(o.default, flag(true), "frame swapping: {o:?}");
    let o = find(&opts, &["config", "rend.PixelBufferSize"]);
    assert_eq!(o.default, num(f64::from(512u32 << 20)), "buffer: {o:?}");
    let o = find(&opts, &["network", "DNS"]);
    assert_eq!(o.default, text("dns.flyca.st"), "dns: {o:?}");
    let o = find(&opts, &["config", "pvr.rend"]);
    assert!(o.default == text("0") && o.choices.len() == 3, "renderer: {o:?}");
    find(&opts, &["config", "rend.CrossHairColor1"]);
    find(&opts, &["config", "Profiler.FrameWarningTime"]);
    assert!(!opts.iter().any(|o| o.path[0] == "input"), "input was read");
}

#[test]
fn xemu() {
    let f = files(&[("config_spec.yml", XEMU_SPEC)]);
    let opts = xemu::extract(&f).unwrap();
    let o = find(&opts, &["display", "renderer"]);
    assert!(o.default == text("OPENGL") && o.choices.len() == 3 && o.file_type == "string" && o.file == "xemu.toml", "renderer: {o:?}");
    let o = find(&opts, &["display", "quality", "surface_scale"]);
    assert!(o.typ == "int" && o.default == num(1.0), "scale: {o:?}");
    let o = find(&opts, &["sys", "mem_limit"]);
    assert!(o.default == text("64") && o.file_type == "string", "memory: {o:?}");
    let o = find(&opts, &["general", "skip_boot_anim"]);
    assert_eq!(o.default, flag(false), "boot: {o:?}");
    find(&opts, &["general", "updates", "check"]);
    find(&opts, &["audio", "volume_limit"]);
    for o in &opts {
        assert!(o.path[0] != "input" && o.path[0] != "net", "{:?} was read", o.path);
    }
    let (list, _) = settings(&opts, None);
    let s = list.iter().find(|s| s.key == "general.updates.check").expect("the updater");
    assert!(s.fixed && s.default == serde_json::Value::Bool(false), "the updater: {s:?}");
}

#[test]
fn rpcs3() {
    let f = files(&[
        ("rpcs3/Emu/system_config.h", RPCS3_H),
        ("rpcs3/Emu/system_config_types.h", RPCS3_TYPES_H),
        ("rpcs3/Emu/system_config_types.cpp", RPCS3_TYPES_CPP),
    ]);
    let opts = rpcs3::extract(&f).unwrap();
    let o = find(&opts, &["Core", "PPU Decoder"]);
    assert!(o.default == text("Recompiler (LLVM)") && o.choices.len() == 2 && o.file == "config.yml", "decoder: {o:?}");
    let o = find(&opts, &["Core", "PPU Threads"]);
    assert!(o.default == num(2.0) && o.min == 1.0 && o.max == 8.0, "threads: {o:?}");
    let o = find(&opts, &["Core", "PPU Debug"]);
    assert_eq!(o.default, flag(false), "debug: {o:?}");
    let o = find(&opts, &["Core", "Pad handler sleep (microseconds)"]);
    assert!(o.default == num(1000.0) && o.max == 100_000.0, "sleep: {o:?}");
    let o = find(&opts, &["Video", "Texture LOD Bias Addend"]);
    assert!(o.typ == "float" && o.min == -32.0, "bias: {o:?}");
    find(&opts, &["Video", "Vulkan", "Adapter"]);
    find(&opts, &["Video", "After Vulkan"]);
    assert!(
        !opts.iter().any(|o| o.path[o.path.len() - 1] == "System Name" || o.path[0] == "Log"),
        "a default made at run time, or the log levels, was read"
    );
}

#[test]
fn cemu() {
    let f = files(&[("src/config/CemuConfig.cpp", CEMU_CPP), ("src/config/CemuConfig.h", CEMU_H)]);
    let opts = cemu::extract(&f).unwrap();
    let o = find(&opts, &["content", "permanent_storage"]);
    assert!(o.default == flag(true) && o.file == "settings.xml", "storage: {o:?}");
    let o = find(&opts, &["content", "Graphic", "api"]);
    assert!(o.default == text("1") && o.choices[0].label == "Open GL", "api: {o:?}");
    let o = find(&opts, &["content", "Graphic", "Overlay", "Position"]);
    assert_eq!(o.default, text("0"), "overlay: {o:?}");
    let o = find(&opts, &["content", "Graphic", "Notification", "Position"]);
    assert_eq!(o.default, text("1"), "notification: {o:?}");
    let o = find(&opts, &["content", "Audio", "PadVolume"]);
    assert_eq!(o.default, num(0.0), "pad volume: {o:?}");
    let o = find(&opts, &["content", "Audio", "TVDevice"]);
    assert_eq!(o.default, text("default"), "device: {o:?}");
    find(&opts, &["content", "mlc_path"]);
    find(&opts, &["content", "Graphic", "VSync"]);
    assert!(
        !opts.iter().any(|o| o.path.iter().any(|p| p == "Entry" || p == "CrashDumpWindows")),
        "a list entry, or a Windows-only setting, was read"
    );
}

#[test]
fn ryujinx() {
    let f = files(&[
        ("src/Ryujinx/Systems/Configuration/ConfigurationFileFormat.cs", RYUJINX_FORMAT),
        ("src/Ryujinx/Systems/Configuration/ConfigurationState.cs", RYUJINX_STATE),
        ("src/Ryujinx.Common/Configuration/AspectRatioExtensions.cs", RYUJINX_ASPECT),
        ("src/Ryujinx.Common/Configuration/VSyncMode.cs", RYUJINX_VSYNC),
        ("src/Ryujinx.Common/Configuration/GraphicsBackend.cs", RYUJINX_BACKEND),
        ("src/Ryujinx.HLE/MemoryConfiguration.cs", RYUJINX_MEMORY),
    ]);
    let opts = ryujinx::extract(&f).unwrap();
    let o = find(&opts, &["enable_file_log"]);
    assert!(o.default == flag(true) && o.file == "Config.json" && o.format == "json" && o.group == "Logging", "file log: {o:?}");
    let o = find(&opts, &["res_scale"]);
    assert!(o.default == num(1.0) && o.typ == "int", "res scale: {o:?}");
    let o = find(&opts, &["max_anisotropy"]);
    assert!(o.default == num(-1.0) && o.typ == "float", "anisotropy: {o:?}");
    // A TypedStringEnumConverter enum is written by name; any other by number.
    let o = find(&opts, &["aspect_ratio"]);
    assert!(o.default == text("Fixed16x9") && o.choices.len() == 3 && o.choices[0].label == "Fixed 4x3", "aspect: {o:?}");
    let o = find(&opts, &["vsync_mode"]);
    assert!(o.default == text("0") && o.choices[1] == Choice::new("1", "Unbounded"), "vsync: {o:?}");
    let o = find(&opts, &["dram_size"]);
    assert!(o.default == text("0") && o.choices[2] == Choice::new("4", "4GiB applet dev"), "dram: {o:?}");
    let o = find(&opts, &["enable_macro_hle"]);
    assert!(o.default == flag(true) && o.group == "Graphics", "macro HLE: {o:?}");
    let o = find(&opts, &["system_time_zone"]);
    assert_eq!(o.default, text("UTC"), "time zone: {o:?}");
    // Not set in LoadDefault: a bool starts false.
    let o = find(&opts, &["match_system_time"]);
    assert_eq!(o.default, flag(false), "match time: {o:?}");
    let o = find(&opts, &["multiplayer_ldn_passphrase"]);
    assert!(o.fixed, "passphrase: {o:?}");
    for gone in ["version", "enable_vsync", "tick_scalar", "show_title_bar", "gui_columns", "game_dirs", "graphics_backend"] {
        assert!(!opts.iter().any(|o| o.path[0] == gone), "{gone} was read");
    }
    let (list, _) = settings(&opts, None);
    let s = list.iter().find(|s| s.apply.as_ref().and_then(|a| a.file.as_ref()).is_some_and(|t| t.path[0] == "graphics_shaders_dump_path"));
    assert!(s.is_some_and(|s| s.fixed), "a path is offered");
    for (input, want) in
        [("EnableMacroHLE", "enable_macro_hle"), ("VSyncMode", "vsync_mode"), ("StartNoUI", "start_no_ui"), ("EnablePtc", "enable_ptc")]
    {
        assert_eq!(ryujinx::snake(input), want, "{input}");
    }
}

#[test]
fn lichii() {
    let f = files(&[
        ("src/common/settings.h", LICHII_H),
        ("src/common/settings_enums.h", LICHII_ENUMS),
        ("src/common/settings.cpp", LICHII_CPP),
        ("src/frontend_common/config.cpp", LICHII_CONFIG),
    ]);
    let opts = lichii::extract(&f).unwrap();
    let o = find(&opts, &["Core", "use_multi_core"]);
    assert!(o.default == flag(true) && o.file == "qt-config.ini" && o.format == "ini" && !o.fixed, "multi core: {o:?}");
    // Every value comes with "\default = false", or Lichii reads its own default instead.
    let o = find(&opts, &["Core", r"use_multi_core\default"]);
    assert!(o.default == flag(false) && o.fixed && o.typ == "bool", "multi core's default: {o:?}");
    let o = find(&opts, &["Audio", "output_device"]);
    assert_eq!(o.default, text("auto"), "device: {o:?}");
    let o = find(&opts, &["Core", "speed_limit"]);
    assert!(o.default == num(100.0) && o.min == 0.0 && o.max == 9999.0, "speed limit: {o:?}");
    // NCE is ARM64's only: an x86-64 build runs Dynarmic.
    let o = find(&opts, &["Cpu", "cpu_backend"]);
    assert!(o.default == text("0") && o.choices.len() == 2, "cpu backend: {o:?}");
    // A new qt-config.ini is seeded with FSR 3, number 15.
    let o = find(&opts, &["Renderer", "scaling_filter"]);
    assert!(o.default == text("15") && o.choices[5].label == "Scale force", "scaling filter: {o:?}");
    // The Network category is read under [Services]; Data Storage's space is %20.
    find(&opts, &["Services", "airplane_mode"]);
    find(&opts, &["Data%20Storage", "use_virtual_sd"]);
    let o = find(&opts, &["Debugging", "use_gdbstub"]);
    assert!(o.fixed, "gdb: {o:?}");
    assert!(
        !opts.iter().any(|o| o.path[1] == "dump_audio_commands" || o.path[0] == "Overlay" || o.path[1] == "players"),
        "a setting that isn't saved, or isn't read from qt-config.ini, was read"
    );
    let (list, skipped) = settings(&opts, None);
    assert!(list.len() == opts.len() && skipped.is_empty(), "{} settings of {} options, skipped {skipped:?}", list.len(), opts.len());
}

#[test]
fn eval_num_reads_what_a_default_is_written_as() {
    let consts: HashMap<String, String> =
        [("A", "4"), ("B", "A * 2"), ("Ns::C", "0x10")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let cases: [(&str, f64); 11] = [
        ("1.0f", 1.0),
        ("0x01800000U", f64::from(0x0180_0000)),
        ("(16 / 9.f) / (4 / 3.f)", (16.0 / 9.0) / (4.0 / 3.0)),
        ("(30 * 365 + 7) * 24", f64::from((30 * 365 + 7) * 24)),
        ("B + 1", 9.0),
        ("Ns::C", 16.0),
        ("static_cast<u32>(1<<6)", 64.0),
        ("(int)A - 1", 3.0),
        ("100'000", 100_000.0),
        ("-60*60*24*365*100LL", -60.0 * 60.0 * 24.0 * 365.0 * 100.0),
        ("true", 1.0),
    ];
    for (expr, want) in cases {
        assert_eq!(eval_num(expr, &consts), Some(want), "{expr}");
    }
    for expr in ["Foo()", "Unknown", "1 +", "Ns::D"] {
        assert_eq!(eval_num(expr, &consts), None, "{expr}: evaluated");
    }
}

#[test]
fn preprocess_keeps_what_a_linux_build_compiles() {
    let src = "a\n#ifdef _WIN32\nb\n#elif defined(__linux__)\nc\n#else\nd\n#endif\n#ifndef GUARD_H\ne\n#endif\n#if HOST_CPU == CPU_ARM\nf\n#else\ng\n#endif\n/* x */ h // y\n";
    let got = preprocess(src);
    assert_eq!(got.split_whitespace().collect::<Vec<_>>(), ["a", "c", "e", "g", "h"]);
}

/// Answers each address from a table, and counts the questions.
struct Fixtures {
    answers: HashMap<String, Vec<u8>>,
    asked: RefCell<Vec<String>>,
}

impl Fixtures {
    fn new(list: &[(String, &str)]) -> Self {
        Fixtures { answers: list.iter().map(|(u, b)| (u.clone(), b.as_bytes().to_vec())).collect(), asked: RefCell::new(Vec::new()) }
    }
}

impl Fetch for Fixtures {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push(url.to_string());
        self.answers.get(url).cloned().ok_or_else(|| format!("{url}: 404 Not Found"))
    }
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("wittyplay-emulators").join("data").join("schemas")
}

#[test]
fn addresses_are_the_pinned_tags() {
    let flycast = source("flycast").unwrap();
    assert_eq!(flycast.url("core/types.h"), "https://raw.githubusercontent.com/flyinghead/flycast/v2.7/core/types.h");
    let ryujinx = source("ryujinx").unwrap();
    assert_eq!(ryujinx.url("src/a.cs"), "https://git.ryujinx.app/ryubing/ryujinx/raw/tag/1.3.3/src/a.cs");
    assert!(source("nothing").is_none());
}

#[test]
fn fetch_reads_the_cache_before_the_network() {
    let src = source("flycast").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let net = Fixtures::new(&[(src.url("core/types.h"), "enum class X {};")]);
    let first = fetch(src, "core/types.h", Some(dir.path()), &net).unwrap();
    assert_eq!(first, b"enum class X {};");
    assert!(dir.path().join("flyinghead").join("flycast").join("v2.7").join("core").join("types.h").is_file());
    let second = fetch(src, "core/types.h", Some(dir.path()), &net).unwrap();
    assert_eq!(second, first);
    assert_eq!(net.asked.borrow().len(), 1, "the second read went to the network");
    // Without a cache folder, every read asks.
    fetch(src, "core/types.h", None, &net).unwrap();
    assert_eq!(net.asked.borrow().len(), 2);
    let err = fetch(src, "core/missing.h", None, &net).unwrap_err();
    assert!(err.contains("404"), "{err}");
}

#[test]
fn fetch_refuses_a_file_larger_than_any_source_file() {
    let src = source("xemu").unwrap();
    let big = "x".repeat(crate::MAX_FILE + 1);
    let net = Fixtures::new(&[(src.url("config_spec.yml"), big.as_str())]);
    let err = fetch(src, "config_spec.yml", None, &net).unwrap_err();
    assert!(err.contains("larger than any source file"), "{err}");
}

#[test]
fn run_writes_the_schema_file() {
    let src = source("xemu").unwrap();
    let net = Fixtures::new(&[(src.url("config_spec.yml"), XEMU_SPEC)]);
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("deeper").join("schemas");
    let report = run("xemu", &out, None, &net).unwrap();
    let written = fs::read_to_string(out.join("xemu.json")).unwrap();
    assert!(written.ends_with("}\n"), "the file ends with a line break");
    let f: SchemaFile = serde_json::from_str(&written).unwrap();
    assert_eq!(f.emulator, "xemu");
    assert_eq!(f.version, "v0.8.139");
    assert_eq!(f.source, "https://github.com/xemu-project/xemu/tree/v0.8.139");
    assert_eq!(report.settings, f.settings.len());
    assert_eq!(report.offered, f.settings.iter().filter(|s| !s.fixed).count());
    assert!(report.offered < report.settings, "the updater is fixed");
    // The same files make the same bytes.
    run("xemu", &out, None, &net).unwrap();
    assert_eq!(fs::read_to_string(out.join("xemu.json")).unwrap(), written);
    assert!(run("nothing", &out, None, &net).unwrap_err().contains("no emulator"));
}

#[test]
fn run_fails_with_the_address_that_failed() {
    let net = Fixtures::new(&[]);
    let dir = tempfile::tempdir().unwrap();
    let err = run("cemu", dir.path(), None, &net).unwrap_err();
    assert!(err.contains("raw.githubusercontent.com/cemu-project/Cemu/v2.6/"), "{err}");
    assert!(!dir.path().join("cemu.json").exists());
}

#[test]
fn render_writes_a_whole_number_without_a_fraction() {
    let setting = |key: &str, kind: &str, default: serde_json::Value, min: f64, max: f64| Setting {
        key: key.into(),
        kind: kind.into(),
        label: key.into(),
        default,
        min,
        max,
        scope: "admin".into(),
        ..Default::default()
    };
    let f = SchemaFile {
        emulator: "x".into(),
        version: "1".into(),
        source: String::new(),
        settings: vec![
            setting("a", "number", serde_json::Value::from(2.0), 1.0, 8.0),
            setting("b", "number", serde_json::Value::from(0.5), 0.0, 0.0),
        ],
    };
    let text = render(&f).unwrap();
    assert!(text.contains("\"default\": 2,"), "{text}");
    assert!(text.contains("\"min\": 1,"), "{text}");
    assert!(text.contains("\"max\": 8"), "{text}");
    assert!(text.contains("\"default\": 0.5,"), "{text}");
    assert!(!text.contains("\"source\""), "an empty source is left out");
    assert!(text.ends_with("}\n"));
}

#[test]
fn the_checked_in_schemas_are_what_render_writes() {
    for src in &SOURCES {
        let path = data_dir().join(format!("{}.json", src.id));
        let on_disk = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let f: SchemaFile = serde_json::from_str(&on_disk).unwrap();
        assert_eq!(f.emulator, src.id);
        assert_eq!(render(&f).unwrap(), on_disk, "{}.json is not laid out as this tool writes it", src.id);
    }
}

#[test]
fn every_checked_in_schema_names_the_tag_it_was_read_at() {
    let mut ids: Vec<&str> = SOURCES.iter().map(|s| s.id).collect();
    ids.sort_unstable();
    let mut have = schema_ids();
    have.sort_unstable();
    assert_eq!(ids, have, "an emulator with a schema but no source here, or the other way round");
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), SOURCES.len(), "an id twice");
    for src in &SOURCES {
        let on_disk = fs::read_to_string(data_dir().join(format!("{}.json", src.id))).unwrap();
        let f: SchemaFile = serde_json::from_str(&on_disk).unwrap();
        let version = if src.version.is_empty() { src.tag } else { src.version };
        assert_eq!(f.version, version, "{}", src.id);
        let from = if src.home.is_empty() { format!("https://github.com/{}/tree/{}", src.repo, src.tag) } else { src.home.to_string() };
        assert_eq!(f.source, from, "{}", src.id);
        assert!(!src.files.is_empty(), "{} reads no file", src.id);
    }
}

#[test]
fn the_command_line() {
    let args = |list: &[&str]| parse_args(list.iter().map(|s| (*s).to_string()));
    let a = args(&[]).unwrap();
    assert_eq!(a.emulator, "all");
    assert!(a.out.ends_with("data/schemas") && a.out.starts_with("crates"), "{:?}", a.out);
    assert_eq!(a.cache, None);
    let a = args(&["-emulator", "dolphin", "-cache", "/tmp/emusrc", "--out=somewhere"]).unwrap();
    assert_eq!(a.emulator, "dolphin");
    assert_eq!(a.cache, Some(PathBuf::from("/tmp/emusrc")));
    assert_eq!(a.out, PathBuf::from("somewhere"));
    assert!(args(&["-nothing", "x"]).unwrap_err().contains("unknown flag"));
    assert!(args(&["-emulator"]).unwrap_err().contains("needs a value"));
    assert!(args(&["dolphin"]).unwrap_err().contains("unexpected argument"));
    assert!(args(&["-h"]).unwrap_err().contains("usage"));
}

#[test]
fn a_bad_command_line_is_refused_before_anything_is_read() {
    let code = cli(["-bogus".to_string()]);
    assert_eq!(format!("{code:?}"), format!("{:?}", std::process::ExitCode::from(2)));
}

/// Reads every emulator's source from the network and checks that what this tool makes is what is
/// checked in.
#[test]
#[ignore = "reads each emulator's source over the network"]
fn regenerating_makes_the_checked_in_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let net = crate::Http::new();
    for src in &SOURCES {
        run(src.id, dir.path(), None, &net).unwrap_or_else(|e| panic!("{}: {e}", src.id));
        let made = fs::read_to_string(dir.path().join(format!("{}.json", src.id))).unwrap();
        let kept = fs::read_to_string(data_dir().join(format!("{}.json", src.id))).unwrap();
        assert!(made == kept, "{}.json differs from the checked-in schema", src.id);
    }
}
