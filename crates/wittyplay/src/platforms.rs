// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which game cores run on which server platforms, and how each draws there. `data/corebuilds.txt` says where a core
//! can be downloaded; whether it draws on a graphics card, the processor, or can't draw at all
//! comes from its traits and this server's card.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use wittyplay_core::consoles::{Console, all};
use wittyplay_core::traits::traits;
use wittyplay_stream::gpu::{GpuProbe, NO_GPU_TEXT};

/// `data/corebuilds.txt`: every core and the platforms libretro's build server publishes it for.
const CORE_BUILDS_TEXT: &str = include_str!("../data/corebuilds.txt");

/// One column of `corebuilds.txt`: how it is named in the API, and in the build list.
#[derive(Debug, Clone, Copy)]
pub struct BuildPlatform {
    /// windows, linux, macos.
    pub os: &'static str,
    /// x64, arm64, arm32.
    pub arch: &'static str,
    /// The system as the build list names it: `darwin` for macOS.
    pub goos: &'static str,
    /// The processor as the build list names it: `amd64`, `arm64`, `arm`.
    pub goarch: &'static str,
}

/// The columns of `corebuilds.txt`, in order.
pub const BUILD_PLATFORMS: [BuildPlatform; 6] = [
    BuildPlatform { os: "windows", arch: "x64", goos: "windows", goarch: "amd64" },
    BuildPlatform { os: "linux", arch: "x64", goos: "linux", goarch: "amd64" },
    BuildPlatform { os: "linux", arch: "arm64", goos: "linux", goarch: "arm64" },
    BuildPlatform { os: "linux", arch: "arm32", goos: "linux", goarch: "arm" },
    BuildPlatform { os: "macos", arch: "x64", goos: "darwin", goarch: "amd64" },
    BuildPlatform { os: "macos", arch: "arm64", goos: "darwin", goarch: "arm64" },
];

/// For each core, whether each platform has a build, in the order of [`BUILD_PLATFORMS`].
pub static CORE_BUILDS: LazyLock<HashMap<String, Vec<bool>>> = LazyLock::new(|| parse_core_builds(CORE_BUILDS_TEXT));

/// Reads `corebuilds.txt`.
pub fn parse_core_builds(text: &str) -> HashMap<String, Vec<bool>> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() != BUILD_PLATFORMS.len() + 1 || f[0].starts_with('#') {
            continue;
        }
        out.insert(f[0].to_string(), f[1..].iter().map(|v| *v == "y").collect());
    }
    out
}

/// The system this server runs on, as the build list names it.
pub fn host_goos() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

/// The processor this server runs on, as the build list names it.
pub fn host_goarch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        other => other,
    }
}

/// This server's column, or `None` where no cores are published (FreeBSD, Windows on ARM).
pub fn platform_index(goos: &str, goarch: &str) -> Option<usize> {
    BUILD_PLATFORMS.iter().position(|p| p.goos == goos && p.goarch == goarch)
}

/// Names a platform for people.
pub fn platform_words(goos: &str, goarch: &str) -> String {
    match format!("{goos}/{goarch}").as_str() {
        "darwin/arm64" => "macOS on Apple silicon".into(),
        "darwin/amd64" => "macOS on Intel".into(),
        "windows/amd64" => "Windows".into(),
        "windows/arm64" => "Windows on ARM".into(),
        "linux/amd64" => "Linux".into(),
        "linux/arm64" => "64-bit ARM Linux".into(),
        "linux/arm" => "32-bit ARM Linux".into(),
        _ if goos == "freebsd" => "FreeBSD".into(),
        _ => format!("{goos} ({goarch})"),
    }
}

/// Says whether a core can be downloaded for a platform, and whether that is known: a core
/// missing from the table may be new, and is tried. Returns `(has, known)`.
pub fn core_build_for(id: &str, goos: &str, goarch: &str) -> (bool, bool) {
    let Some(i) = platform_index(goos, goarch) else { return (false, true) };
    match CORE_BUILDS.get(id) {
        None => (false, false),
        Some(row) => (row[i], true),
    }
}

/// The core is known not to be published for this server's platform.
pub fn missing_here(id: &str) -> bool {
    missing_on(id, host_goos())
}

/// [`missing_here`] for a server on `host_os`.
pub fn missing_on(id: &str, host_os: &str) -> bool {
    let (has, known) = core_build_for(id, host_os, host_goarch());
    known && !has
}

/// Leaves out of a console the cores that aren't published for this server and aren't here, so none is offered that
/// can't be had. Returns whether that was all of them.
pub fn only_cores_for(console: &mut Console, host_os: &str, here: impl Fn(&str) -> bool) -> bool {
    let had = !console.cores.is_empty();
    console.cores.retain(|k| here(&k.id) || !missing_on(&k.id, host_os));
    had && console.cores.is_empty()
}

/// What is said of a console none of whose cores is published for this server.
pub fn no_core_words(console: &str, host_os: &str) -> String {
    format!("No core for {console} is published for {}, so its games can't play on this server.", platform_words(host_os, host_goarch()))
}

/// The core is drawn on the server's graphics card.
pub const DRAWS_GPU: &str = "gpu";
/// The core is drawn by the processor, as it always is.
pub const DRAWS_CPU: &str = "cpu";
/// A graphics card's core, drawn by the processor where there is none.
pub const DRAWS_CPU_FALLBACK: &str = "cpu-fallback";
/// The core can't draw there.
pub const DRAWS_NONE: &str = "none";

/// What was measured of a graphics card's core drawn by the processor.
fn cpu_speed_note(id: &str) -> &'static str {
    match id {
        "mupen64plus_next" | "parallel_n64" => "Full speed on an Apple M3 Pro, on about one processor core.",
        "ppsspp" => "Mostly full speed on an Apple M3 Pro, with dips in heavy scenes, on three to five processor cores.",
        "pcsx2" => "Mostly full speed on an Apple M3 Pro, slower in places.",
        "dolphin" => {
            "Through the processor's OpenGL: a GameCube game at full speed on about one processor core, a Wii game on three or four (Intel i7-12700H)."
        }
        _ => "",
    }
}

fn slower_note(id: &str) -> String {
    let n = cpu_speed_note(id);
    if n.is_empty() { "Slower than on a graphics card.".to_string() } else { n.to_string() }
}

/// How a core runs on one server platform.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlatformSupport {
    /// windows, linux, macos, freebsd.
    pub os: String,
    /// x64, arm64, arm32.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arch: String,
    /// It can be downloaded for this platform.
    pub build: bool,
    /// gpu, cpu, cpu-fallback or none.
    pub draws: String,
    /// How it reaches the graphics card, with draws gpu.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api: String,
    /// In words: what that means, or how fast it was.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// The graphics interface a runner draws on a card through.
pub const GPU_API: &str = "opengl";

/// Fills in `api` for an entry that draws on a graphics card.
pub fn with_api(mut p: PlatformSupport) -> PlatformSupport {
    if p.draws == DRAWS_GPU {
        p.api = GPU_API.to_string();
    }
    p
}

/// How a core runs everywhere, and on this server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CoreSupport {
    /// On this server.
    pub here: PlatformSupport,
    /// On every platform.
    pub platforms: Vec<PlatformSupport>,
}

/// Why no graphics card can be used on a system the runner can't draw on at all.
pub const GPU_PLATFORM_REASON: &str = "hardware-rendered games run on Windows, Linux and macOS servers";

/// The runner can draw on a graphics card on this operating system at all.
pub fn gpu_os(goos: &str) -> bool {
    matches!(goos, "windows" | "linux" | "darwin")
}

/// Says how a core draws on a platform with a build, given whether it is a graphics card's core
/// and, for this server, why it has no card ("" when it has one, or for another platform).
pub fn draws_on(id: &str, gpu_core: bool, goos: &str, no_gpu: &str) -> (String, String) {
    if !gpu_core {
        return (DRAWS_CPU.into(), String::new());
    }
    if no_gpu.is_empty() && gpu_os(goos) {
        if let Some(why) = card_fault(goos, id) {
            if cpu_drawing_on(id, goos).is_none() {
                return (DRAWS_NONE.into(), format!("Needs a graphics card, and {why}."));
            }
            return (DRAWS_CPU_FALLBACK.into(), format!("Drawn by the processor, as {why}. {}", slower_note(id)));
        }
        return (DRAWS_GPU.into(), "Needs a graphics card in the server.".into());
    }
    if cpu_drawing_on(id, goos).is_some() {
        return (DRAWS_CPU_FALLBACK.into(), format!("Drawn by the processor, as there's no graphics card it can use. {}", slower_note(id)));
    }
    (DRAWS_NONE.into(), "Needs a graphics card, and the server can't give it one here.".into())
}

/// [`draws_on`] for this server (`host_os`), which has asked its runner: `no_gpu` is "" when there
/// is a card it can use. A core that draws wrongly on a card on this system has the processor
/// draw it.
pub fn draws_here(id: &str, gpu_core: bool, no_gpu: &str, host_os: &str) -> (String, String) {
    if gpu_core && no_gpu.is_empty() {
        if let Some(why) = card_fault(host_os, id)
            && cpu_drawing_on(id, host_os).is_some()
        {
            return (DRAWS_CPU_FALLBACK.into(), format!("Drawn by the processor, as {why}. {}", slower_note(id)));
        }
        return (DRAWS_GPU.into(), "Needs a graphics card in the server.".into());
    }
    draws_on(id, gpu_core, host_os, no_gpu)
}

/// The name the API uses for the system.
pub fn os_name(goos: &str) -> &str {
    if goos == "darwin" { "macos" } else { goos }
}

/// The name the API uses for the processor.
pub fn arch_name(goarch: &str) -> &str {
    match goarch {
        "amd64" => "x64",
        "arm" => "arm32",
        other => other,
    }
}

/// Works out where a core runs. `gpu_core` is whether it draws on a graphics card; `no_gpu` is why
/// this server has none it can use, or "".
pub fn core_support_for(id: &str, gpu_core: bool, no_gpu: &str, host_os: &str) -> CoreSupport {
    let mut out = CoreSupport::default();
    for p in BUILD_PLATFORMS {
        let (has, known) = core_build_for(id, p.goos, p.goarch);
        let mut ps = PlatformSupport { os: p.os.into(), arch: p.arch.into(), build: has || !known, ..Default::default() };
        if !ps.build {
            ps.draws = DRAWS_NONE.into();
            ps.note = "Not published for this platform.".into();
        } else {
            (ps.draws, ps.note) = draws_on(id, gpu_core, p.goos, "");
        }
        out.platforms.push(with_api(ps));
    }
    out.platforms.push(PlatformSupport {
        os: "freebsd".into(),
        draws: DRAWS_NONE.into(),
        note: "No prebuilt cores for FreeBSD: build one, or install it from ports, and put it in the cores folder.".into(),
        ..Default::default()
    });
    let (goos, goarch) = (host_goos(), host_goarch());
    let (has, known) = core_build_for(id, goos, goarch);
    let mut here = PlatformSupport { os: os_name(goos).into(), arch: arch_name(goarch).into(), build: has || !known, ..Default::default() };
    if here.build {
        (here.draws, here.note) = draws_here(id, gpu_core, no_gpu, host_os);
    } else {
        here.draws = DRAWS_NONE.into();
        here.note = format!("Not published for {}.", platform_words(goos, goarch));
    }
    out.here = with_api(here);
    out
}

/// A core people can install instead: on a console that offers this one, the next core that is
/// published for this server and can draw here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CoreAlternative {
    /// The core.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The console it plays.
    pub console: String,
}

/// The answer to installing a core that isn't published for this server.
pub fn no_build_refusal(name: &str, alt: Option<&CoreAlternative>) -> serde_json::Map<String, serde_json::Value> {
    let (goos, goarch) = (host_goos(), host_goarch());
    let mut msg = format!("{name} isn't published for {}, so it can't be installed on this server.", platform_words(goos, goarch));
    if let Some(a) = alt {
        msg.push_str(&format!(" {} plays {} games here instead.", a.name, a.console));
    }
    let mut out = serde_json::Map::new();
    out.insert("error".into(), msg.into());
    out.insert("noBuild".into(), true.into());
    out.insert("platform".into(), format!("{}/{}", os_name(goos), arch_name(goarch)).into());
    if let Some(a) = alt {
        out.insert("alternative".into(), serde_json::to_value(a).unwrap_or_default());
    }
    out
}

/// A core's name from the console table, or its id.
pub fn offered_core_name(id: &str) -> String {
    for c in all().iter() {
        if let Some(k) = c.cores.iter().find(|k| k.id == id) {
            return k.name.clone();
        }
    }
    id.to_string()
}

/// The first other core of a console that offers `id`, published for this server and able to
/// draw here, of those `usable` takes. `no_gpu` asks why this server has no card, once, when a core needs one.
pub fn alternative_core(
    id: &str,
    host_os: &str,
    usable: impl Fn(&str) -> bool,
    mut no_gpu: impl FnMut() -> String,
) -> Option<CoreAlternative> {
    let mut asked: Option<String> = None;
    for c in all().iter() {
        if !c.cores.iter().any(|k| k.id == id) {
            continue;
        }
        for other in &c.cores {
            if other.id == id || missing_here(&other.id) || !usable(&other.id) {
                continue;
            }
            if traits(&other.id).gpu {
                let why = asked.get_or_insert_with(&mut no_gpu).clone();
                if draws_here(&other.id, true, &why, host_os).0 == DRAWS_NONE {
                    continue;
                }
            }
            return Some(CoreAlternative { id: other.id.clone(), name: other.name.clone(), console: c.name.clone() });
        }
    }
    None
}

/// The first core on offer for a console that is published for this server and can draw here:
/// what installing would make play.
pub fn installable_core(console: &Console, host_os: &str, mut no_gpu: impl FnMut() -> String) -> Option<CoreAlternative> {
    let mut asked: Option<String> = None;
    for c in &console.cores {
        if missing_here(&c.id) {
            continue;
        }
        let gpu_core = traits(&c.id).gpu;
        let why = if gpu_core { asked.get_or_insert_with(&mut no_gpu).clone() } else { String::new() };
        if draws_here(&c.id, gpu_core, &why, host_os).0 == DRAWS_NONE {
            continue;
        }
        return Some(CoreAlternative { id: c.id.clone(), name: c.name.clone(), console: console.name.clone() });
    }
    None
}

/// Where a console's games play: each platform where one of its cores is published and can
/// draw, with the best way it draws there.
pub fn console_runs_on(console: &Console) -> Vec<PlatformSupport> {
    let rank = |d: &str| match d {
        DRAWS_GPU | DRAWS_CPU => 3,
        DRAWS_CPU_FALLBACK => 2,
        _ => 0,
    };
    let mut out = Vec::new();
    for p in BUILD_PLATFORMS {
        let mut best = PlatformSupport { os: p.os.into(), arch: p.arch.into(), ..Default::default() };
        for c in &console.cores {
            let (has, known) = core_build_for(&c.id, p.goos, p.goarch);
            if known && !has {
                continue;
            }
            let (d, note) = draws_on(&c.id, traits(&c.id).gpu, p.goos, "");
            if rank(&d) > rank(&best.draws) {
                best.build = true;
                best.draws = d;
                best.note = note;
            }
        }
        if best.build {
            out.push(with_api(best));
        }
    }
    out
}

// ---- the graphics card ----

/// Why no graphics card can be used on this system, from the runner's answer: a final answer from
/// the runner counts. Until there is one, a system the runner can't draw on at all says so, and
/// anywhere else the game may try.
pub fn gpu_missing_from(p: &GpuProbe, goos: &str) -> String {
    if !p.name.is_empty() {
        String::new()
    } else if !p.error.is_empty() && !p.again {
        plain_gpu_reason(&p.error)
    } else if !gpu_os(goos) {
        GPU_PLATFORM_REASON.to_string()
    } else {
        String::new()
    }
}

/// Takes the runner's "no usable graphics card" off the front of its answer, which the sentence it
/// goes in already says, and keeps the reason.
pub fn plain_gpu_reason(s: &str) -> String {
    let mut s = s.trim();
    for lead in ["this server has no usable graphics card for this game", "this server has no usable graphics card", NO_GPU_TEXT] {
        if let Some(rest) = s.strip_prefix(lead) {
            s = rest;
            break;
        }
    }
    let mut s = s.trim_start_matches([':', ';', ',', ' ']).trim();
    if s.starts_with('(') && s.ends_with(')') && s.len() >= 2 {
        s = &s[1..s.len() - 1];
    }
    s.trim().trim_end_matches('.').to_string()
}

/// What a person is told: not on this server, and why.
pub fn gpu_message(console: &str, why: &str) -> String {
    let who = if console.is_empty() { "These games".to_string() } else { format!("{console} games") };
    let mut msg = format!("{who} can't play on this server. They're drawn on a graphics card, and this server has none it can use");
    if !why.is_empty() {
        msg.push_str(": ");
        msg.push_str(why);
    }
    msg.push_str(". Games for older consoles still play.");
    msg
}

/// Cores that draw on a graphics card where there is one, and can have the processor draw
/// instead, with these options laid over everything else.
pub fn cpu_drawing(id: &str) -> Option<BTreeMap<String, String>> {
    let pairs: &[(&str, &str)] = match id {
        "mupen64plus_next" => &[("mupen64plus-rdp-plugin", "angrylion"), ("mupen64plus-rsp-plugin", "cxd4")],
        "parallel_n64" => &[("parallel-n64-gfxplugin", "angrylion"), ("parallel-n64-rspplugin", "cxd4")],
        "ppsspp" => &[("ppsspp_backend", "none")],
        "pcsx2" => &[("pcsx2_renderer", "Software (SW)")],
        "azahar" => &[("citra_graphics_api", "Software")],
        // The console's own resolution: every pixel more is the processor's work.
        "dolphin" => &[("dolphin_efb_scale", "1")],
        _ => return None,
    };
    Some(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
}

/// Cores in [`cpu_drawing`] with no software renderer of their own: the processor draws them
/// through OpenGL, which the runner allows with `-processor-gl`, on one system only.
pub fn processor_gl(id: &str) -> Option<&'static str> {
    (id == "dolphin").then_some("linux")
}

/// [`cpu_drawing`] for one system: a core drawn through the processor's OpenGL only where that
/// exists.
pub fn cpu_drawing_on(id: &str, goos: &str) -> Option<BTreeMap<String, String>> {
    if let Some(only) = processor_gl(id)
        && only != goos
    {
        return None;
    }
    cpu_drawing(id)
}

/// The speed caveat for a game the processor draws, shown before it starts and when it does.
pub const SOFTWARE_NOTICE: &str =
    "Playing on the server's processor, as it has no graphics card games can use. It may run a little slower.";

/// Cores whose drawing on a graphics card goes wrong on a system, as seen with real games.
pub fn card_fault(goos: &str, id: &str) -> Option<&'static str> {
    match (goos, id) {
        ("darwin", "mupen64plus_next") => Some("GLideN64 draws black pictures with a Mac's OpenGL"),
        ("darwin", "parallel_n64") => Some("its OpenGL plugins draw nothing with a Mac's OpenGL"),
        ("darwin", "pcsx2") => Some("its OpenGL renderer needs an extension a Mac's OpenGL doesn't have"),
        ("darwin", "azahar") => Some("it asks for Vulkan on a Mac, which the game runner can't offer"),
        _ => None,
    }
}

/// Cores whose processor drawing keeps the console's games at full speed, so where their card
/// drawing goes wrong they stay on the processor.
pub fn keeps_on_cpu(id: &str) -> bool {
    id == "azahar"
}

/// The speed caveat for a game the processor draws because its core draws wrongly on this
/// system's graphics card.
pub fn card_fault_notice(host_os: &str) -> String {
    let wher = if host_os == "darwin" { "a Mac" } else { "this server's system" };
    format!(
        "On {wher} this console's games are drawn by the server's processor, at the console's own resolution, since its emulator doesn't draw them correctly on the graphics card there. They may run slower than on a card, and keep several processor cores busy while they play."
    )
}

/// A runner's arguments for a core the processor draws: none of what a graphics driver needs.
pub fn without_gpu_arg(args: &[String]) -> Vec<String> {
    args.iter().filter(|a| *a != "-gpu").cloned().collect()
}

/// A runner's arguments for a core the processor draws.
pub fn software_args(core_id: &str, args: &[String]) -> Vec<String> {
    let mut out = without_gpu_arg(args);
    if processor_gl(core_id).is_some() {
        out.push("-processor-gl".into());
    }
    out
}

/// Says no core offered for a console could run without a graphics card.
pub fn all_offered_need_card(console: &Console, host_os: &str) -> bool {
    !console.cores.is_empty() && console.cores.iter().all(|c| traits(&c.id).gpu && cpu_drawing_on(&c.id, host_os).is_none())
}

/// Says the card check named a graphics card cores can draw on with Vulkan.
#[cfg(test)]
pub fn vulkan_card(p: &GpuProbe) -> bool {
    let v = p.vulkan.trim();
    !v.is_empty() && !v.starts_with("none")
}

// ---- the render node (Linux) ----

/// This server runs in Docker or Podman.
pub fn in_container() -> bool {
    if cfg!(not(target_os = "linux")) {
        return false;
    }
    if std::env::var("WMS_DOCKER").as_deref() == Ok("1") {
        return true;
    }
    ["/.dockerenv", "/run/.containerenv"].iter().any(|f| Path::new(f).exists())
}

/// Says, in words, why no graphics card could be used when the reason is the render node itself:
/// none passed into a container, or one this server's user can't open. `dev_dri` is where Linux
/// keeps render nodes (`/dev/dri`); `container` says whether this runs in a container. "" when
/// that isn't why, and always on other systems than Linux.
pub fn render_node_reason(dev_dri: &Path, container: bool) -> String {
    if cfg!(not(target_os = "linux")) {
        return String::new();
    }
    let mut nodes: Vec<std::path::PathBuf> = std::fs::read_dir(dev_dri)
        .map(|d| {
            d.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("renderD"))).collect()
        })
        .unwrap_or_default();
    nodes.sort();
    if nodes.is_empty() {
        if container {
            return "no graphics device was passed into the container. Add /dev/dri under devices".into();
        }
        return String::new();
    }
    let mut denied: Option<std::path::PathBuf> = None;
    #[cfg(unix)]
    let mut gid = 0u32;
    #[cfg(not(unix))]
    let gid = 0u32;
    for n in &nodes {
        match std::fs::OpenOptions::new().read(true).write(true).open(n) {
            Ok(_) => return String::new(), // one can be opened: the reason is elsewhere
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && denied.is_none() => {
                denied = Some(n.clone());
                #[cfg(unix)]
                if let Ok(st) = std::fs::metadata(n) {
                    use std::os::unix::fs::MetadataExt;
                    gid = st.gid();
                }
            }
            Err(_) => {}
        }
    }
    let Some(denied) = denied else { return String::new() };
    let denied = denied.display();
    if gid == 0 {
        return format!("this server's user can't open {denied}, which only root may use. Allow its group on the host");
    }
    format!("this server's user can't open {denied}, which belongs to group {gid}. Add that group to the container: group_add: - \"{gid}\"")
}

/// Puts what can be done in place of how the check failed, where that is known: the render node a
/// container wasn't given or can't open, or an image with no OpenGL library.
pub fn explain_missing(why: &str) -> String {
    explain_missing_in(why, Path::new("/dev/dri"), in_container())
}

/// [`explain_missing`] with the render node folder and the container answer given.
pub fn explain_missing_in(why: &str, dev_dri: &Path, container: bool) -> String {
    if why.is_empty() || why == GPU_PLATFORM_REASON {
        return why.to_string();
    }
    let r = render_node_reason(dev_dri, container);
    if !r.is_empty() {
        return r;
    }
    if container && why.contains("libEGL") {
        return "this server's Docker image has no OpenGL library (libEGL). Pull the newest image, which has it".into();
    }
    why.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC_NO_GPU: &str =
        "this server has no usable graphics card for this game: hardware-rendered games run on Windows, Linux and macOS servers";
    const LLVMPIPE_NO: &str = "this server has no usable graphics card for this game (OpenGL here is only llvmpipe)";

    /// The table that ships: every core in it, every platform, and what was missing when it was made.
    #[test]
    fn the_core_build_table_is_read() {
        assert!(CORE_BUILDS.len() >= 30, "{} cores", CORE_BUILDS.len());
        for (core, goos, goarch, want) in [
            ("fceumm", "darwin", "arm64", true),
            ("mednafen_supafaust", "darwin", "arm64", false),
            ("mednafen_supafaust", "windows", "amd64", true),
            ("azahar", "linux", "arm64", false),
            ("pcsx2", "darwin", "arm64", true),
        ] {
            let (has, known) = core_build_for(core, goos, goarch);
            assert!(known && has == want, "{core} on {goos}/{goarch}: {has} (known {known}), want {want}");
        }
        assert_eq!(core_build_for("fceumm", "freebsd", "amd64"), (false, true), "nothing is published for FreeBSD");
        assert!(!core_build_for("a_core_added_since", "linux", "amd64").1, "a core missing from the table should be tried, not refused");
    }

    /// How a core draws on each kind of server.
    #[test]
    fn how_a_core_draws() {
        for (core, gpu, goos, no_gpu, want, note) in [
            ("fceumm", false, "darwin", GPU_PLATFORM_REASON, DRAWS_CPU, ""),
            ("mupen64plus_next", true, "linux", "", DRAWS_GPU, "graphics card"),
            ("mupen64plus_next", true, "linux", "OpenGL here is only llvmpipe", DRAWS_CPU_FALLBACK, "M3 Pro"),
            ("mupen64plus_next", true, "darwin", "", DRAWS_CPU_FALLBACK, "processor"),
            ("flycast", true, "darwin", "", DRAWS_GPU, "graphics card"),
            ("azahar", true, "darwin", "", DRAWS_CPU_FALLBACK, "Vulkan"),
            ("flycast", true, "freebsd", "", DRAWS_NONE, "graphics card"),
            ("flycast", true, "windows", "", DRAWS_GPU, ""),
            ("pcsx2", true, "freebsd", "", DRAWS_CPU_FALLBACK, ""),
        ] {
            let (got, n) = draws_on(core, gpu, goos, no_gpu);
            assert!(got == want && n.contains(note), "{core} on {goos} (no card: {no_gpu:?}): {got} {n:?}, want {want} and {note:?}");
        }
        let s = core_support_for("mednafen_supafaust", false, "", host_goos());
        assert_eq!(s.platforms.len(), BUILD_PLATFORMS.len() + 1);
        assert_eq!(s.platforms.last().unwrap().os, "freebsd");
        for p in &s.platforms {
            if p.os == "macos" {
                assert!(!p.build && p.draws == DRAWS_NONE, "macOS: {p:?}");
            }
            if p.os == "windows" {
                assert!(p.build && p.draws == DRAWS_CPU, "Windows: {p:?}");
            }
        }
        let (has, known) = core_build_for("mednafen_supafaust", host_goos(), host_goarch());
        if known {
            assert_eq!(s.here.build, has, "here: {:?}", s.here);
        }
        // How a card is reached is said where one is used, and only there.
        for p in core_support_for("flycast", true, "", host_goos()).platforms {
            assert_eq!(p.draws == DRAWS_GPU, p.api == "opengl", "flycast on {}/{}: draws {}, api {:?}", p.os, p.arch, p.draws, p.api);
        }
        assert!(s.platforms.iter().all(|p| p.api.is_empty()), "a core the processor draws has an api");
    }

    #[test]
    fn a_no_build_refusal_says_what_to_use() {
        let alt =
            CoreAlternative { id: "bsnes2014_performance".into(), name: "bsnes 2014 Performance".into(), console: "Super Nintendo".into() };
        let m = no_build_refusal("Beetle Supafaust", Some(&alt));
        let msg = m["error"].as_str().unwrap();
        assert!(
            msg.contains("isn't published for") && msg.contains("bsnes 2014 Performance plays Super Nintendo games here instead"),
            "{m:?}"
        );
        assert_eq!(m["noBuild"], true);
    }

    /// Of a console's cores only those made for a system are offered there, and one that is here stays.
    #[test]
    fn a_core_that_is_not_made_for_a_system_is_not_offered_there() {
        let snes = || wittyplay_core::consoles::by_id("snes").unwrap();
        let ids = |c: &Console| c.cores.iter().map(|k| k.id.clone()).collect::<Vec<_>>();
        let mut c = snes();
        assert!(!only_cores_for(&mut c, "darwin", |_| false), "others are left");
        assert_eq!(ids(&c)[0], "bsnes2014_performance", "the next one comes first");
        assert!(!ids(&c).iter().any(|id| id == "mednafen_supafaust"));
        let mut c = snes();
        only_cores_for(&mut c, "darwin", |id| id == "mednafen_supafaust");
        assert_eq!(ids(&c), ids(&snes()), "one that is here stays");
        let mut c = snes();
        assert!(only_cores_for(&mut c, "freebsd", |_| false) && c.cores.is_empty(), "none is published there");
        assert!(no_core_words(&c.name, "freebsd").contains("FreeBSD"));
        // On no system is a core offered that its list doesn't have.
        for p in BUILD_PLATFORMS.iter().filter(|p| p.goarch == host_goarch()) {
            for mut c in all().iter().cloned() {
                only_cores_for(&mut c, p.goos, |_| false);
                assert!(c.cores.iter().all(|k| core_build_for(&k.id, p.goos, p.goarch) != (false, true)), "{} on {}", c.id, p.goos);
            }
        }
    }

    /// Every core the module offers is in the table, so none is offered blind.
    #[test]
    fn every_offered_core_is_in_the_build_table() {
        for c in all().iter() {
            for k in &c.cores {
                assert!(
                    CORE_BUILDS.contains_key(&k.id) || wittyplay_core::customconsoles::is_custom_console(&c.id),
                    "{} ({}) isn't in data/corebuilds.txt",
                    k.id,
                    c.id
                );
            }
        }
    }

    #[test]
    fn gpu_missing_says_why() {
        let probe = |name: &str, error: &str, again: bool, checking: bool| GpuProbe {
            name: name.into(),
            error: error.into(),
            again,
            checking,
            ..GpuProbe::default()
        };
        let again = "the runner could not check: exit status 1";
        for (name, p, goos, want) in [
            ("a card", probe("Apple M3 Pro", "", false, false), "darwin", ""),
            ("the runner said no, on FreeBSD", probe("", MAC_NO_GPU, false, false), "freebsd", GPU_PLATFORM_REASON),
            ("the runner said no, on Linux", probe("", LLVMPIPE_NO, false, false), "linux", "OpenGL here is only llvmpipe"),
            ("no answer yet, on a Mac", probe("", "", false, true), "darwin", ""),
            ("couldn't ask, on FreeBSD", probe("", again, true, false), "freebsd", GPU_PLATFORM_REASON),
            ("no answer yet, on Linux", probe("", "", false, false), "linux", ""),
            ("couldn't ask, on Windows", probe("", again, true, false), "windows", ""),
        ] {
            assert_eq!(gpu_missing_from(&p, goos), want, "{name}");
        }
        assert_eq!(
            plain_gpu_reason("this server has no usable graphics card for this game: no OpenGL library (libEGL) is installed"),
            "no OpenGL library (libEGL) is installed"
        );
    }

    #[test]
    fn gpu_message_says_not_here_and_why() {
        let m = gpu_message("Nintendo 64", GPU_PLATFORM_REASON);
        for want in ["Nintendo 64 games can't play on this server", "graphics card", GPU_PLATFORM_REASON] {
            assert!(m.contains(want), "{m:?} doesn't say {want:?}");
        }
        let m = gpu_message("PSP", "");
        assert!(!m.contains(": .") && m.ends_with('.'), "{m:?}");
    }

    /// Every system with card faults, and the cores listed for each.
    fn card_fault_systems() -> Vec<(&'static str, Vec<&'static str>)> {
        vec![("darwin", vec!["mupen64plus_next", "parallel_n64", "pcsx2", "azahar"])]
    }

    #[test]
    fn every_card_fault_has_a_processor_path() {
        for (goos, ids) in card_fault_systems() {
            for id in ids {
                assert!(card_fault(goos, id).is_some(), "{id} on {goos}");
                assert!(cpu_drawing(id).is_some(), "{id} on {goos}: listed with no way for the processor to draw it");
            }
        }
    }

    /// What a server says about how a core draws here follows its own card: on a Mac whose runner
    /// can use the card, the cores that draw right there use it and the rest are drawn by the processor.
    #[test]
    fn how_a_core_draws_on_a_mac_with_a_card() {
        for (id, no_gpu, want) in [
            ("ppsspp", "", DRAWS_GPU),
            ("play", "", DRAWS_GPU),
            ("swanstation", "", DRAWS_GPU),
            ("mupen64plus_next", "", DRAWS_CPU_FALLBACK),
            ("parallel_n64", "", DRAWS_CPU_FALLBACK),
            ("pcsx2", "", DRAWS_CPU_FALLBACK),
            ("azahar", "", DRAWS_CPU_FALLBACK),
            ("ppsspp", MAC_NO_GPU, DRAWS_CPU_FALLBACK),
            ("play", MAC_NO_GPU, DRAWS_NONE),
            ("mupen64plus_next", MAC_NO_GPU, DRAWS_CPU_FALLBACK),
        ] {
            let (got, note) = draws_here(id, true, no_gpu, "darwin");
            assert_eq!(got, want, "{id} (no card: {no_gpu:?}): {note}");
            if no_gpu.is_empty() && got == DRAWS_CPU_FALLBACK {
                assert!(note.contains("Mac"), "{id}: the note doesn't say why: {note}");
            }
        }
        assert_eq!(draws_here("mupen64plus_next", true, "", "linux").0, DRAWS_GPU, "on Linux with a card");
    }

    /// Dolphin has no software renderer outside its debug builds, so with no card it's drawn
    /// through the processor's OpenGL, which only Linux has, and only it gets `-processor-gl`.
    #[test]
    fn dolphin_with_no_card_only_on_linux() {
        assert!(
            cpu_drawing_on("dolphin", "linux").is_some()
                && cpu_drawing_on("dolphin", "windows").is_none()
                && cpu_drawing_on("dolphin", "darwin").is_none()
        );
        assert!(cpu_drawing_on("mupen64plus_next", "windows").is_some());
        assert_eq!(draws_on("dolphin", true, "linux", "none").0, DRAWS_CPU_FALLBACK);
        assert_eq!(draws_on("dolphin", true, "windows", "none").0, DRAWS_NONE);
        assert_eq!(software_args("dolphin", &["-gpu".into(), "-normal-priority".into()]), vec!["-normal-priority", "-processor-gl"]);
        assert!(software_args("ppsspp", &["-gpu".into()]).is_empty(), "PPSSPP draws without OpenGL");
    }

    /// A game is offered Vulkan only where the card check named a Vulkan card.
    #[test]
    fn vulkan_card_is_what_the_check_found() {
        let rtx = "NVIDIA GeForce RTX 3070 Laptop GPU";
        let p = |name: &str, vulkan: &str, error: &str, checking: bool| GpuProbe {
            name: name.into(),
            vulkan: vulkan.into(),
            error: error.into(),
            checking,
            ..GpuProbe::default()
        };
        for (probe, want) in [
            (p("RTX", rtx, "", false), true),
            (p("", "", "", true), false),
            (p("", rtx, "", true), true),
            (p("RTX", "none: Vulkan here is only the processor's", "", false), false),
            (p("", "", "the runner could not check: signal: segmentation fault", false), false),
            (p("D3D12", "", "", false), false),
        ] {
            assert_eq!(vulkan_card(&probe), want, "{probe:?}");
        }
    }

    /// Why no card could be used, when the render node is the reason, says what to add to the container.
    #[cfg(target_os = "linux")]
    #[test]
    fn render_node_reason_says_what_to_add() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert!(render_node_reason(dir.path(), true).contains("no graphics device was passed into the container"));
        let node = dir.path().join("renderD128");
        std::fs::write(&node, b"").unwrap();
        assert_eq!(render_node_reason(dir.path(), true), "", "one this user can open");
        if unsafe_is_root() {
            return;
        }
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o0)).unwrap();
        let r = render_node_reason(dir.path(), true);
        assert!(r.contains(&format!("can't open {}", node.display())) && r.contains("group_add"), "{r}");
    }

    #[cfg(target_os = "linux")]
    fn unsafe_is_root() -> bool {
        std::fs::read_to_string("/proc/self/status")
            .is_ok_and(|s| s.lines().any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(2) == Some("0")))
    }
}
