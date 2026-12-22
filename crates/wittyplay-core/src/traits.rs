// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a core needs beyond its file. Licences are in the console table; this is how a core is
//! run. Every option here is only applied when the core offers that exact choice, so a core that
//! changes its options falls back to its own default rather than failing.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::consoles::{by_id, core_license};
use crate::corefixes::fixes_for;
use crate::coreoptions::core_options;

/// Says where a core looks for its BIOS and what one looks like, so the server can say exactly
/// what is missing and find one left beside the games.
#[derive(Debug)]
pub struct BiosRule {
    /// Under the system folder.
    pub folder: &'static str,
    /// A file name to mention.
    pub example: &'static str,
    /// Who it's from, for the message.
    pub for_: &'static str,
    /// File names, lower case.
    pub pattern: Regex,
    /// Smallest size in bytes.
    pub min_size: u64,
    /// Largest size in bytes.
    pub max_size: u64,
    /// The core option naming which BIOS to use, when it finds several.
    pub option: &'static str,
}

/// An option of a core that sets its internal resolution, with one value per multiple, 1 to 4
/// times native. A core with two renderers has two of these.
pub type ResolutionOption = (&'static str, &'static [&'static str]);

/// Describes one core.
#[derive(Debug, Clone, Default)]
pub struct CoreTraits {
    /// GPU cores draw with a graphics card. They count against the GPU limit and their runner gets
    /// what a graphics driver needs.
    pub gpu: bool,
    /// Vulkan cores are offered a Vulkan context (the runner's `-vulkan`), where the card can make
    /// one, as their renderer does better here than through OpenGL; elsewhere they have OpenGL.
    pub vulkan: bool,
    /// Offered Vulkan only with the runner's core fixes on, which their Vulkan renderer needs here.
    pub vulkan_with_fixes: bool,
    /// Demanding cores can't play at low priority on a machine doing anything else. Everything
    /// drawn on a graphics card is, as well as these.
    pub demanding: bool,
    /// The name of the core's support files on the build server, for cores that won't run without
    /// them. They go in the system folder.
    pub assets: &'static str,
    /// Set when the core can't start without a BIOS file.
    pub required_bios: Option<&'static BiosRule>,
    /// A folder under the system folder where the core keeps saves, such as memory cards. A running
    /// core can't write to the system folder, which everyone shares, so this core gets a system
    /// folder of its own in the player's save folder.
    pub saves_in: &'static str,
    /// Set when the core can't run without making files in `/dev/shm`, as a core that maps its
    /// recompiled code twice can't.
    pub shared_memory: bool,
    /// Set when the core reserves far more address space than a game normally gets: reservations,
    /// not memory, which stays limited as for any other game.
    pub large_address_space: bool,
    /// Set when the core won't start without a home folder it can write to. It gets its save
    /// folder as one, which is where what it keeps there belongs.
    pub own_home: bool,
    /// A folder under the system folder where the core keeps what it has worked out, such as
    /// compiled shaders, kept between games for a core with a system folder of its own.
    pub cache_in: &'static str,
    /// Options always passed. Each one makes the core use what this runner has.
    pub options: BTreeMap<&'static str, &'static str>,
    /// Options for a machine with threads to spare, of four or more.
    pub threaded: BTreeMap<&'static str, &'static str>,
    /// The options for an internal resolution, 1 to 4 times native.
    pub resolution: &'static [ResolutionOption],
}

impl CoreTraits {
    /// The options for an internal resolution, 1 to 4 times native (clamped to what the core
    /// offers).
    pub fn resolution_options(&self, times: i32) -> BTreeMap<String, String> {
        let times = times.max(1) as usize;
        self.resolution.iter().map(|(key, choices)| (key.to_string(), choices[times.min(choices.len()) - 1].to_string())).collect()
    }
}

fn rule(
    folder: &'static str,
    example: &'static str,
    for_: &'static str,
    pattern: &str,
    min_size: u64,
    max_size: u64,
    option: &'static str,
) -> BiosRule {
    BiosRule { folder, example, for_, pattern: Regex::new(pattern).expect("BIOS pattern"), min_size, max_size, option }
}

/// The file name and size of a PlayStation 2 BIOS image, whichever console it came from.
pub static PS2_BIOS: LazyLock<BiosRule> = LazyLock::new(|| {
    rule(
        "pcsx2/bios",
        "scph39001.bin",
        "a PlayStation 2 you own",
        r"^(scph.*|ps2.*bios.*|(.*[^a-z])?bios([^a-z].*)?)\.(bin|rom0|rom)$",
        4 << 20,
        (4 << 20) + (1 << 20),
        "pcsx2_bios",
    )
});

/// The Lynx's boot ROM, which Beetle Lynx won't start without. Handy starts most games without it.
pub static LYNX_BIOS: LazyLock<BiosRule> =
    LazyLock::new(|| rule("", "lynxboot.img", "an Atari Lynx you own", r"^lynxboot\.img$", 512, 512, ""));

fn map(pairs: &[(&'static str, &'static str)]) -> BTreeMap<&'static str, &'static str> {
    pairs.iter().copied().collect()
}

static TRAITS: LazyLock<BTreeMap<&'static str, CoreTraits>> = LazyLock::new(|| {
    let mut t: BTreeMap<&'static str, CoreTraits> = BTreeMap::new();
    let d = CoreTraits::default;
    t.insert("mednafen_lynx", CoreTraits { required_bios: Some(&LYNX_BIOS), ..d() });
    // Both Nintendo 64 cores draw with GLideN64 on OpenGL. They're offered Vulkan as well, which
    // GLideN64 leaves alone, so that ParaLLEl-RDP, chosen in the core's options, can draw: the
    // console's own drawing, done on the card, the most faithful there is. It isn't the default: it
    // needs ParaLLEl's RSP as well, emulated low-level.
    t.insert(
        "mupen64plus_next",
        CoreTraits {
            gpu: true,
            vulkan: true,
            options: map(&[("mupen64plus-rdp-plugin", "gliden64"), ("mupen64plus-rsp-plugin", "hle")]),
            resolution: &[
                ("mupen64plus-43screensize", &["640x480", "1280x960", "1920x1440", "2560x1920"]),
                ("mupen64plus-parallel-rdp-upscaling", &["1x", "2x", "4x", "4x"]),
            ],
            ..d()
        },
    );
    t.insert(
        "parallel_n64",
        CoreTraits {
            gpu: true,
            vulkan: true,
            options: map(&[("parallel-n64-gfxplugin", "gliden64")]),
            resolution: &[
                ("parallel-n64-screensize", &["640x480", "1280x960", "1920x1440", "2880x2160"]),
                ("parallel-n64-upscaling", &["1x", "2x", "4x", "4x"]),
            ],
            ..d()
        },
    );
    // Waiting for the graphics card at every read-back, and running VU1 on the game's own thread,
    // held a real game to 41 frames a second where it can do 60. "Auto" takes the context the
    // runner prefers: Vulkan where the card can make one, and OpenGL where it can't.
    t.insert(
        "pcsx2",
        CoreTraits {
            gpu: true,
            vulkan: true,
            assets: "LRPS2",
            required_bios: Some(&PS2_BIOS),
            saves_in: "pcsx2/memcards",
            cache_in: "pcsx2/cache",
            shared_memory: true,
            options: map(&[("pcsx2_renderer", "Auto"), ("pcsx2_hw_download_mode", "Unsynchronized")]),
            threaded: map(&[("pcsx2_mtvu", "enabled")]),
            resolution: &[("pcsx2_upscale_multiplier", &["1x (Native)", "2x", "4x", "4x"])],
            ..d()
        },
    );
    // Play! keeps its settings and memory cards under the home folder, and stops if it can't make
    // one.
    t.insert("play", CoreTraits { gpu: true, own_home: true, ..d() });
    // PPSSPP lays out the PSP's memory through shared memory too, and can't boot without it.
    t.insert(
        "ppsspp",
        CoreTraits {
            gpu: true,
            assets: "PPSSPP",
            shared_memory: true,
            options: map(&[("ppsspp_backend", "opengl")]),
            resolution: &[("ppsspp_internal_resolution", &["480x272", "960x544", "1440x816", "1920x1088"])],
            ..d()
        },
    );
    // Left to itself, Flycast keeps memory cards in the system folder, which a running core can't
    // write to, so nothing a game saved to one would last. These are in the save folder. It also
    // lays out the console's memory through shared memory, where it can.
    t.insert(
        "flycast",
        CoreTraits {
            gpu: true,
            shared_memory: true,
            options: map(&[("reicast_alpha_sorting", "per-triangle (normal)"), ("reicast_per_content_vmus", "All VMUs")]),
            resolution: &[("reicast_internal_resolution", &["640x480", "1280x960", "1920x1440", "2560x1920"])],
            ..d()
        },
    );
    // SwanStation lays out the PlayStation's memory through shared memory, and can't start without
    // it. Both PlayStation cores draw with Vulkan where the card can make a device, and with OpenGL
    // where it can: their automatic renderers follow the context the runner prefers.
    t.insert(
        "swanstation",
        CoreTraits {
            gpu: true,
            vulkan: true,
            shared_memory: true,
            options: map(&[("swanstation_GPU_Renderer", "Auto")]),
            resolution: &[("swanstation_GPU_ResolutionScale", &["1", "2", "3", "4"])],
            ..d()
        },
    );
    t.insert(
        "mednafen_psx_hw",
        CoreTraits {
            gpu: true,
            vulkan: true,
            options: map(&[("beetle_psx_hw_renderer", "hardware")]),
            resolution: &[("beetle_psx_hw_internal_resolution", &["1x(native)", "2x", "4x", "4x"])],
            ..d()
        },
    );
    // The DS cores read the stylus from the pointer device. Their software renderers are all a DS
    // needs, so these need no graphics card at all. melonDS's fast memory faults on purpose, in a way
    // this runner's process can't recover from. It reserves its address space for that whether it's
    // on or not.
    t.insert(
        "melonds",
        CoreTraits {
            demanding: true,
            large_address_space: true,
            shared_memory: true,
            options: map(&[
                ("melonds_touch_mode", "Touch"),
                ("melonds_screen_layout", "Top/Bottom"),
                ("melonds_jit_fast_memory", "disabled"),
                ("melonds_threaded_renderer", "enabled"),
            ]),
            ..d()
        },
    );
    t.insert(
        "desmume",
        CoreTraits {
            demanding: true,
            options: map(&[
                ("desmume_pointer_type", "touch"),
                ("desmume_pointer_mouse", "enabled"),
                ("desmume_screens_layout", "top/bottom"),
                ("desmume_opengl_mode", "disabled"),
            ]),
            ..d()
        },
    );
    t.insert(
        "azahar",
        CoreTraits {
            gpu: true,
            options: map(&[
                ("citra_enable_touch_touchscreen", "enabled"),
                ("citra_enable_mouse_touchscreen", "disabled"),
                ("citra_enable_touch_pointer_timeout", "disabled"),
                ("citra_layout_option", "default"),
            ]),
            resolution: &[("citra_resolution_factor", &["1", "2", "3", "4"])],
            ..d()
        },
    );
    t.insert("panda3ds", CoreTraits { gpu: true, ..d() });
    // Dolphin, for GameCube and Wii, needs its Sys folder (fonts, the Wii's shared files) from the
    // same build server. Its fast memory, like melonDS's, works by faulting on purpose; where this
    // runner can't recover from that it's off (on Windows and Linux the core's own handling works,
    // see below). Its JIT reserves a large address space either way. Saves (memory cards, the Wii's
    // NAND) live under its User folder, which a running core can't write in the shared system
    // folder. It draws with Vulkan where the card can, with the runner's core fixes on: its
    // stand-in swapchain needs a surface that takes any size.
    let fastmem = if cfg!(any(windows, target_os = "linux")) { "enabled" } else { "disabled" };
    t.insert(
        "dolphin",
        CoreTraits {
            gpu: true,
            vulkan_with_fixes: true,
            assets: "Dolphin",
            large_address_space: true,
            shared_memory: true,
            saves_in: "dolphin-emu/User",
            cache_in: "dolphin-emu/User/Cache",
            // Its own logging is on by default and goes through the frontend's log callback for
            // every line: off, as the runner keeps none of it. Its on-screen messages are for
            // someone at the machine: here they'd sit over a player's picture. The Wii Remote
            // points where the player's mouse or finger is: with "IR passthrough" the runner draws
            // the sensor bar as the Wii Remote's camera would see it for that spot, and the pointer
            // mode "Mouse controls pointer" (2; its values are codes) is what it falls back on.
            // Shaders compile while drawing, with the uber shaders standing in until each is ready
            // (2, "Async (UberShaders)"): the default compiles each new one before the frame goes
            // on, which stutters a game every time it shows something new.
            options: map(&[
                ("dolphin_renderer", "Hardware"),
                ("dolphin_fastmem", fastmem),
                ("dolphin_fastmem_arena", fastmem),
                ("dolphin_log_boot_enabled", "disabled"),
                ("dolphin_log_core_enabled", "disabled"),
                ("dolphin_log_video_enabled", "disabled"),
                ("dolphin_log_common_enabled", "disabled"),
                ("dolphin_osd_enabled", "disabled"),
                ("dolphin_ir_mode", "2"),
                ("dolphin_ir_passthrough", "enabled"),
                ("dolphin_shader_compilation_mode", "2"),
            ]),
            resolution: &[("dolphin_efb_scale", &["1", "2", "3", "4"])],
            ..d()
        },
    );
    t
});

/// Whether this core has an entry in the traits table.
pub fn has_traits(id: &str) -> bool {
    TRAITS.contains_key(id)
}

/// Says how to run a core. A core we don't know gets GPU room, as it may draw with a graphics card
/// and nothing says otherwise.
pub fn traits(id: &str) -> CoreTraits {
    if let Some(t) = TRAITS.get(id) {
        return t.clone();
    }
    if core_license(id).is_some() {
        return CoreTraits::default(); // a software-rendered core from the console table
    }
    CoreTraits { gpu: true, ..CoreTraits::default() }
}

/// What a runner is told about the core it will load, before it loads it. A core nobody knows gets
/// the same as a demanding one.
pub fn runner_args(core_id: &str) -> Vec<&'static str> {
    runner_args_with(core_id, true)
}

/// [`runner_args`] with the runner's core fixes on or off.
pub fn runner_args_with(core_id: &str, fixes: bool) -> Vec<&'static str> {
    let t = traits(core_id);
    let mut out = Vec::new();
    if t.gpu {
        out.push("-gpu");
    }
    if t.gpu || t.demanding {
        out.push("-normal-priority");
    }
    if t.vulkan || (fixes && t.vulkan_with_fixes) {
        out.push("-vulkan");
    }
    if fixes && !fixes_for(core_id).is_empty() {
        out.push("-core-fixes");
    }
    if t.shared_memory {
        out.push("-shared-memory");
    }
    if t.large_address_space {
        out.push("-large-address-space");
    }
    if t.own_home {
        out.push("-own-home");
    }
    out
}

/// How many times native a console renders at with the setting on Automatic. Sharp enough to be
/// worth the graphics card, small enough to stream well.
///
/// PlayStation 2 stays native. Its games draw full-screen effects in small tiles, and the fixes
/// that hold those together when upscaled are worked out per game by the core's own database, which
/// doesn't always succeed. At native size no such seams exist, and a frame has a quarter of the
/// pixels to draw, encode and send.
pub fn default_resolution(console_id: &str) -> i32 {
    match console_id {
        "n64" | "ps1" | "psp" | "dc" => 2,
        _ => 1,
    }
}

/// The options to start a core with: what [`core_options`] says for it, then what running on a
/// graphics card takes. `resolution` is the setting: "" for the console's default, or "1" to "4".
/// `system_dir` is where its BIOS files are.
pub fn start_options(console_id: &str, core_id: &str, resolution: &str, system_dir: &Path) -> BTreeMap<String, String> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    start_options_with_cores(console_id, core_id, resolution, system_dir, cores)
}

/// Fewer processor cores than this and a core's `threaded` options stay off: its extra threads would only compete.
pub const THREADED_MIN_CORES: usize = 4;

/// [`start_options`] for a machine with `cores` processor cores, so the answer doesn't depend on the one it runs on.
pub fn start_options_with_cores(
    console_id: &str,
    core_id: &str,
    resolution: &str,
    system_dir: &Path,
    cores: usize,
) -> BTreeMap<String, String> {
    let t = traits(core_id);
    let mut out = core_options(core_id).unwrap_or_default();
    for (k, v) in &t.options {
        out.insert(k.to_string(), v.to_string());
    }
    if cores >= THREADED_MIN_CORES {
        for (k, v) in &t.threaded {
            out.insert(k.to_string(), v.to_string());
        }
    }
    let times = match resolution.parse::<i32>() {
        Ok(n) if (1..=4).contains(&n) => n,
        _ => default_resolution(console_id),
    };
    out.extend(t.resolution_options(times));
    if let Some(r) = t.required_bios
        && !r.option.is_empty()
    {
        let name = r.preferred(&system_dir.join(r.folder));
        if !name.is_empty() {
            out.insert(r.option.to_string(), name);
        }
    }
    out
}

impl BiosRule {
    /// Whether a directory entry of this name and size is the BIOS this rule describes.
    fn matches_entry(&self, entry: &fs::DirEntry) -> bool {
        entry.metadata().is_ok_and(|m| self.matches(&entry.file_name().to_string_lossy(), m.len()))
    }

    /// Whether a file of this name and size is the BIOS this rule describes.
    pub(crate) fn matches(&self, name: &str, size: u64) -> bool {
        (self.min_size..=self.max_size).contains(&size) && self.pattern.is_match(&name.to_lowercase())
    }

    /// Whether the folder holds a file that matches.
    pub(crate) fn satisfied(&self, dir: &Path) -> bool {
        let Ok(rd) = fs::read_dir(dir) else { return false };
        rd.flatten().any(|e| !e.file_type().is_ok_and(|t| t.is_dir()) && self.matches_entry(&e))
    }

    /// Picks one BIOS when someone has a whole set: a core left to itself takes the first by name,
    /// which is often the oldest and least compatible. A late US first-generation model is the usual
    /// choice, and it runs every region's games.
    pub(crate) fn preferred(&self, dir: &Path) -> String {
        let Ok(rd) = fs::read_dir(dir) else { return String::new() };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        let (mut best, mut best_score) = (String::new(), -1);
        for e in entries {
            if e.file_type().is_ok_and(|t| t.is_dir()) || !self.matches_entry(&e) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.to_lowercase();
            let score = if n.contains("39001") {
                3
            } else if n.contains("usa") {
                2
            } else if n.contains("eur") {
                1
            } else {
                0
            };
            if score > best_score {
                best = name;
                best_score = score;
            }
        }
        best
    }
}

/// Says whether a file beside the games is firmware rather than a game, going by its name. A `.bin`
/// of the right name in a game folder shouldn't be listed as something to play.
pub fn is_bios_file(console_id: &str, name: &str) -> bool {
    let lower = name.to_lowercase();
    if let Some(c) = by_id(console_id)
        && c.bios.iter().any(|b| b.file.to_lowercase() == lower)
    {
        return true;
    }
    console_id == "ps2" && PS2_BIOS.pattern.is_match(&lower)
}
