// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A small fake libretro core, built as a shared library for the loader's tests. It draws a square
//! that moves across a 64 by 48 picture, plays silence, keeps a frame counter as its state and 16
//! bytes of save memory, and has one option. A game file that starts with `bad` is refused.
//!
//! It also misbehaves on purpose, so the module's test-load can be shown to survive hostile cores.
//! The way it behaves comes from its own file name: a copy named `anything--crash-init.so` (or
//! `.dylib`) crashes in `retro_init`. The ways are `crash-init`, `crash-open` (as the library
//! loads), `hang-init`, `hang-open`, `wrong-api` (a libretro version nobody speaks) and
//! `hostile-names` (control characters and absurd lengths in what it reports about itself). A
//! core with no libretro functions at all is the `notacore` example. On Windows every copy behaves
//! well, as there is no safe way to find the file name there.
//!
//! It is for tests only and is never shipped.
#![allow(unsafe_code)]
#![allow(missing_docs)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const WIDTH: usize = 64;
const HEIGHT: usize = 48;
const ENV_SET_PIXEL_FORMAT: u32 = 10;
const ENV_GET_VARIABLE: u32 = 15;
const ENV_SET_VARIABLES: u32 = 16;
const PIXEL_FORMAT_XRGB8888: u32 = 1;
const MEMORY_SAVE_RAM: u32 = 0;
const DEVICE_JOYPAD: u32 = 1;

type EnvFn = extern "C" fn(u32, *mut c_void) -> bool;
type VideoFn = extern "C" fn(*const c_void, u32, u32, usize);
type AudioBatchFn = extern "C" fn(*const i16, usize) -> usize;
type InputPollFn = extern "C" fn();
type InputStateFn = extern "C" fn(u32, u32, u32, u32) -> i16;

static ENV: AtomicUsize = AtomicUsize::new(0);
static VIDEO: AtomicUsize = AtomicUsize::new(0);
static AUDIO_BATCH: AtomicUsize = AtomicUsize::new(0);
static POLL: AtomicUsize = AtomicUsize::new(0);
static INPUT: AtomicUsize = AtomicUsize::new(0);
static FRAME: AtomicU64 = AtomicU64::new(0);
static LOADED: AtomicU64 = AtomicU64::new(0);
static SAVE_RAM: Mutex<[u8; 16]> = Mutex::new([0; 16]);

#[cfg(unix)]
#[repr(C)]
struct DlInfo {
    fname: *const c_char,
    fbase: *mut c_void,
    sname: *const c_char,
    saddr: *mut c_void,
}

#[cfg(unix)]
unsafe extern "C" {
    fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
}

/// How this copy of the core behaves, from the part of its file name after `--`.
fn variant() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        #[cfg(unix)]
        {
            let mut info =
                DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
            // SAFETY: `info` is a valid, writable `Dl_info`, and the address is one of this library's.
            let found = unsafe { dladdr(variant as *const () as *const c_void, &mut info) };
            if found != 0 && !info.fname.is_null() {
                // SAFETY: dladdr gives a NUL-terminated path that stays valid while the library is loaded.
                let path = unsafe { std::ffi::CStr::from_ptr(info.fname) }.to_string_lossy().into_owned();
                let stem = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if let Some((_, v)) = stem.rsplit_once("--") {
                    return v.to_string();
                }
            }
        }
        String::new()
    })
    .as_str()
}

/// Runs as the library loads, for the variants that misbehave then.
extern "C" fn on_load() {
    match variant() {
        "crash-open" => std::process::abort(),
        "hang-open" => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        _ => {}
    }
}

#[used]
#[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
#[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
static ON_LOAD: extern "C" fn() = on_load;

/// The variable list, as libretro wants it: NUL-terminated strings, then a null entry.
#[repr(C)]
struct Variable {
    key: *const c_char,
    value: *const c_char,
}
// SAFETY: the pointers are to string literals that live for the whole run.
unsafe impl Sync for Variable {}

static VARIABLES: [Variable; 2] = [
    Variable { key: c"fake_speed".as_ptr(), value: c"Speed; 1|2|4".as_ptr() },
    Variable { key: std::ptr::null(), value: std::ptr::null() },
];

fn env(cmd: u32, data: *mut c_void) -> bool {
    let f = ENV.load(Ordering::Acquire);
    if f == 0 {
        return false;
    }
    // SAFETY: the host gave this function address to `retro_set_environment`.
    let f: EnvFn = unsafe { std::mem::transmute::<usize, EnvFn>(f) };
    f(cmd, data)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_environment(f: usize) {
    ENV.store(f, Ordering::Release);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_video_refresh(f: usize) {
    VIDEO.store(f, Ordering::Release);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_audio_sample(_f: usize) {}
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_audio_sample_batch(f: usize) {
    AUDIO_BATCH.store(f, Ordering::Release);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_input_poll(f: usize) {
    POLL.store(f, Ordering::Release);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_set_input_state(f: usize) {
    INPUT.store(f, Ordering::Release);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_init() {
    match variant() {
        "crash-init" => std::process::abort(),
        "hang-init" => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        _ => {}
    }
    FRAME.store(0, Ordering::Release);
    env(ENV_SET_VARIABLES, VARIABLES.as_ptr() as *mut c_void);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_deinit() {}
#[unsafe(no_mangle)]
pub extern "C" fn retro_api_version() -> u32 {
    if variant() == "wrong-api" { 99 } else { 1 }
}

#[repr(C)]
pub struct SystemInfo {
    name: *const c_char,
    version: *const c_char,
    exts: *const c_char,
    need_full_path: bool,
    block_extract: bool,
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_system_info(si: *mut SystemInfo) {
    if variant() == "hostile-names" {
        // Control characters, a right-to-left override and a name far too long.
        let name = std::ffi::CString::new(format!("Evil\u{7}\u{1b}[31m\u{202e}{}", "x".repeat(5000))).unwrap_or_default();
        let name: &'static std::ffi::CStr = Box::leak(name.into_boxed_c_str());
        // SAFETY: the host passes room for a `retro_system_info`.
        unsafe {
            *si = SystemInfo {
                name: name.as_ptr(),
                version: c"1.0\n\u{7}".as_ptr(),
                exts: c"fake|wittytest".as_ptr(),
                need_full_path: false,
                block_extract: false,
            };
        }
        return;
    }
    // SAFETY: the host passes room for a `retro_system_info`.
    unsafe {
        *si = SystemInfo {
            name: c"WittyPlay fake core".as_ptr(),
            version: c"1.0".as_ptr(),
            exts: c"fake|wittytest".as_ptr(),
            need_full_path: false,
            block_extract: false,
        };
    }
}

#[repr(C)]
pub struct AvInfo {
    base_w: u32,
    base_h: u32,
    max_w: u32,
    max_h: u32,
    aspect: f32,
    fps: f64,
    sample_rate: f64,
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_system_av_info(av: *mut AvInfo) {
    // SAFETY: the host passes room for a `retro_system_av_info`.
    unsafe {
        *av = AvInfo {
            base_w: WIDTH as u32,
            base_h: HEIGHT as u32,
            max_w: WIDTH as u32,
            max_h: HEIGHT as u32,
            aspect: 4.0 / 3.0,
            fps: 60.0,
            sample_rate: 44100.0,
        };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_controller_port_device(_port: u32, _device: u32) {}
#[unsafe(no_mangle)]
pub extern "C" fn retro_reset() {
    FRAME.store(0, Ordering::Release);
}

#[repr(C)]
pub struct GameInfo {
    path: *const c_char,
    data: *const c_void,
    size: usize,
    meta: *const c_char,
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_load_game(game: *const GameInfo) -> bool {
    let mut fmt = PIXEL_FORMAT_XRGB8888;
    if !env(ENV_SET_PIXEL_FORMAT, (&raw mut fmt).cast()) {
        return false;
    }
    if game.is_null() {
        LOADED.store(1, Ordering::Release);
        return true;
    }
    // SAFETY: the host passes a `retro_game_info`, whose data is `size` bytes.
    let g = unsafe { &*game };
    if g.data.is_null() || g.size == 0 {
        return false;
    }
    // SAFETY: as above.
    let data = unsafe { std::slice::from_raw_parts(g.data.cast::<u8>(), g.size) };
    if data.starts_with(b"bad") {
        return false;
    }
    LOADED.store(1, Ordering::Release);
    true
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_load_game_special(_kind: u32, _info: *const GameInfo, _n: usize) -> bool {
    false
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_unload_game() {
    LOADED.store(0, Ordering::Release);
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_get_region() -> u32 {
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_run() {
    let poll = POLL.load(Ordering::Acquire);
    if poll != 0 {
        // SAFETY: the host gave this function address to `retro_set_input_poll`.
        unsafe { std::mem::transmute::<usize, InputPollFn>(poll)() };
    }
    let mut step = 1u64;
    let mut v = Variable { key: c"fake_speed".as_ptr(), value: std::ptr::null() };
    if env(ENV_GET_VARIABLE, (&raw mut v).cast()) && !v.value.is_null() {
        // SAFETY: the host answers with a C string.
        let s = unsafe { std::ffi::CStr::from_ptr(v.value) };
        step = s.to_str().ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    }
    let mut pressed = false;
    let input = INPUT.load(Ordering::Acquire);
    if input != 0 {
        // SAFETY: the host gave this function address to `retro_set_input_state`.
        pressed = unsafe { std::mem::transmute::<usize, InputStateFn>(input)(0, DEVICE_JOYPAD, 0, 8) } != 0;
    }
    let n = FRAME.fetch_add(step, Ordering::AcqRel) + step;
    let x = (n as usize * 2) % (WIDTH - 8);
    let mut pixels = vec![0u32; WIDTH * HEIGHT];
    for row in 16..24 {
        for col in x..x + 8 {
            pixels[row * WIDTH + col] = if pressed { 0x00ff_0000 } else { 0x0000_ff00 };
        }
    }
    let video = VIDEO.load(Ordering::Acquire);
    if video != 0 {
        // SAFETY: the host gave this function address to `retro_set_video_refresh`.
        unsafe { std::mem::transmute::<usize, VideoFn>(video)(pixels.as_ptr().cast(), WIDTH as u32, HEIGHT as u32, WIDTH * 4) };
    }
    let audio = AUDIO_BATCH.load(Ordering::Acquire);
    if audio != 0 {
        let silence = [0i16; 735 * 2];
        // SAFETY: the host gave this function address to `retro_set_audio_sample_batch`.
        unsafe { std::mem::transmute::<usize, AudioBatchFn>(audio)(silence.as_ptr(), 735) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    8
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    if size < 8 {
        return false;
    }
    // SAFETY: the host passes `size` bytes of room.
    unsafe { data.cast::<u64>().write_unaligned(FRAME.load(Ordering::Acquire)) };
    true
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    if size < 8 {
        return false;
    }
    // SAFETY: the host passes `size` bytes.
    FRAME.store(unsafe { data.cast::<u64>().read_unaligned() }, Ordering::Release);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_data(id: u32) -> *mut c_void {
    if id != MEMORY_SAVE_RAM {
        return std::ptr::null_mut();
    }
    // The array lives as long as the process; the host reads it between frames.
    let mut g = SAVE_RAM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.as_mut_ptr().cast()
}
#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_size(id: u32) -> usize {
    if id == MEMORY_SAVE_RAM { 16 } else { 0 }
}
