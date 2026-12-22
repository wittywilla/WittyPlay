// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The core: a libretro library loaded, started, and run one frame at a time.
//!
//! # How the C side reaches the Rust side
//!
//! The libretro API is one set of global callbacks per library, so there is one [`Inner`] per
//! process, and the callbacks find it through [`CUR`]. [`Core`] is the handle the host holds; its
//! methods call into the core, and the core calls back while they run, so a method never keeps a
//! reference to the state across a call into C: it reads and writes through the raw pointer, in
//! short steps, before and after.
//!
//! Every callback is an `extern "C"` function. A panic inside one aborts the process, which the
//! language guarantees for the C ABI: an unwind never crosses into the core.

use crate::dl::open_library;
use crate::error::Error;
use crate::ffi::{Lib, addr, addr_mut, c_string, ccall, cstr_ptr};
use crate::hw::{HW_FRAME_VALID, HwState};
use crate::logformat::{can_read_varargs, format_log, perf_counter, perf_cpu_features, perf_nothing, perf_time_usec};
use crate::options::OptionState;
use crate::sensorbar::{SENSOR_BAR_OPTION, sensor_dot};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CString, c_char, c_void};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};
use wittyplay_engine::{
    AvInfo, Engine, EngineError, FORMAT_0RGB1555, Handlers, MAX_PORTS, MotionState, PadState, PointerState, PortDevices, ProbeDetails,
    SystemInfo,
};

// Environment commands this frontend answers (from the libretro API).
pub(crate) const ENV_SET_ROTATION: u32 = 1;
pub(crate) const ENV_GET_CAN_DUPE: u32 = 3;
pub(crate) const ENV_SET_MESSAGE: u32 = 6;
pub(crate) const ENV_SHUTDOWN: u32 = 7;
pub(crate) const ENV_SET_PERFORMANCE: u32 = 8;
pub(crate) const ENV_GET_SYSTEM_DIR: u32 = 9;
pub(crate) const ENV_SET_PIXEL_FORMAT: u32 = 10;
pub(crate) const ENV_SET_INPUT_DESCS: u32 = 11;
pub(crate) const ENV_SET_DISK_CONTROL: u32 = 13;
pub(crate) const ENV_SET_HW_RENDER: u32 = 14;
pub(crate) const ENV_GET_VARIABLE: u32 = 15;
pub(crate) const ENV_SET_VARIABLES: u32 = 16;
pub(crate) const ENV_GET_VARIABLE_UPDATE: u32 = 17;
pub(crate) const ENV_SET_SUPPORT_NO_GAME: u32 = 18;
pub(crate) const ENV_GET_LIBRETRO_PATH: u32 = 19;
pub(crate) const ENV_SET_FRAME_TIME: u32 = 21;
pub(crate) const ENV_GET_RUMBLE: u32 = 23;
pub(crate) const ENV_GET_INPUT_CAPS: u32 = 24;
pub(crate) const ENV_GET_LOG: u32 = 27;
pub(crate) const ENV_GET_PERF: u32 = 28;
pub(crate) const ENV_GET_CORE_ASSETS_DIR: u32 = 30;
pub(crate) const ENV_GET_SAVE_DIR: u32 = 31;
pub(crate) const ENV_SET_SYSTEM_AV_INFO: u32 = 32;
pub(crate) const ENV_SET_SUBSYSTEM_INFO: u32 = 34;
pub(crate) const ENV_SET_CONTROLLER_INFO: u32 = 35;
pub(crate) const ENV_SET_GEOMETRY: u32 = 37;
pub(crate) const ENV_GET_USERNAME: u32 = 38;
pub(crate) const ENV_GET_LANGUAGE: u32 = 39;
pub(crate) const ENV_SET_QUIRKS: u32 = 44;
pub(crate) const ENV_GET_CORE_OPT_VERSION: u32 = 52;
pub(crate) const ENV_GET_PREFERRED_HW: u32 = 56;
pub(crate) const ENV_GET_DISK_VERSION: u32 = 57;
pub(crate) const ENV_SET_DISK_CONTROL_EXT: u32 = 58;
pub(crate) const ENV_GET_MAX_USERS: u32 = 61;
pub(crate) const ENV_SET_VARIABLE: u32 = 70;
pub(crate) const ENV_GET_JIT_CAPABLE: u32 = 74;

pub(crate) const ENV_EXPERIMENTAL: u32 = 0x10000;
pub(crate) const ENV_SET_MEMORY_MAPS: u32 = 36 | ENV_EXPERIMENTAL;
pub(crate) const ENV_SET_ACHIEVEMENTS: u32 = 42 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_FAST_FORWARDING: u32 = 49 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_TARGET_REFRESH: u32 = 50 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_AUDIO_VIDEO_EN: u32 = 47 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_INPUT_BITMASKS: u32 = 51 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_SENSOR_IFACE: u32 = 25 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_LED_IFACE: u32 = 46 | ENV_EXPERIMENTAL;
pub(crate) const ENV_SET_HW_SHARED: u32 = 44 | ENV_EXPERIMENTAL;
pub(crate) const ENV_PRIVATE: u32 = 0x20000;

pub(crate) const DEVICE_JOYPAD: u32 = 1;
pub(crate) const DEVICE_ANALOG: u32 = 5;
pub(crate) const DEVICE_POINTER: u32 = 6;
/// The whole pad as one value.
pub(crate) const ID_BITMASK: u32 = 256;
pub(crate) const MAX_PAD_PORTS: usize = 4;
pub(crate) const MAX_PITCH: usize = 1 << 16;
/// An analog device's index for pressure on a button.
pub(crate) const INDEX_ANALOG_BUTTON: u32 = 2;

/// A rank of a core's on-screen message among its log levels as a reason for a failed load: above
/// a warning, and an error logged after it still says more.
pub(crate) const MESSAGE_PROBLEM_LVL: i32 = 3;

/// Sensor actions and ids, as libretro numbers them.
#[allow(dead_code)]
pub(crate) const SENSOR_ACCEL_ON: u32 = 0;
#[allow(dead_code)]
pub(crate) const SENSOR_ACCEL_OFF: u32 = 1;
#[allow(dead_code)]
pub(crate) const SENSOR_GYRO_ON: u32 = 2;
pub(crate) const SENSOR_GYRO_OFF: u32 = 3;
pub(crate) const SENSOR_ACCEL_X: u32 = 0;
pub(crate) const SENSOR_GYRO_X: u32 = 3;
pub(crate) const SENSOR_ILLUM: u32 = 6;

/// The most a state or the game's memory may be, as the protocol's blobs are.
const MAX_BLOB: usize = wittyplay_ipc::MAX_BLOB;

/// The folders a core is told about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paths {
    /// BIOS files.
    pub system: String,
    /// The core's own save files.
    pub save: String,
    /// Its own support files; its save folder when empty.
    pub assets: String,
}

/// `retro_game_geometry`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct GeometryC {
    pub base_w: u32,
    pub base_h: u32,
    pub max_w: u32,
    pub max_h: u32,
    pub aspect: f32,
}

/// `retro_system_timing`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct TimingC {
    pub fps: f64,
    pub sample_rate: f64,
}

/// `retro_system_av_info`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct AvInfoC {
    pub geometry: GeometryC,
    pub timing: TimingC,
}

impl AvInfoC {
    pub(crate) fn convert(&self) -> AvInfo {
        AvInfo {
            base_width: self.geometry.base_w as i32,
            base_height: self.geometry.base_h as i32,
            max_width: self.geometry.max_w as i32,
            max_height: self.geometry.max_h as i32,
            aspect: f64::from(self.geometry.aspect),
            fps: self.timing.fps,
            sample_rate: self.timing.sample_rate,
        }
    }
}

/// `retro_system_info`.
#[repr(C)]
struct SystemInfoC {
    name: *const c_char,
    version: *const c_char,
    exts: *const c_char,
    need_full_path: bool,
    block_extract: bool,
}

/// `retro_game_info`.
#[repr(C)]
struct GameInfoC {
    path: *const c_char,
    data: *const c_void,
    size: usize,
    meta: *const c_char,
}

/// The start of `retro_disk_control_callback`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct DiskControl {
    pub set_eject: usize,
    pub get_eject: usize,
    pub get_index: usize,
    pub set_index: usize,
    pub get_count: usize,
    pub replace: usize,
    pub add: usize,
}

/// `retro_variable`.
#[repr(C)]
pub(crate) struct Variable {
    pub key: *const c_char,
    pub value: *const c_char,
}

/// `retro_frame_time_callback`.
#[repr(C)]
#[derive(Clone, Copy)]
struct FrameTimeC {
    callback: usize,
    reference: i64,
}

/// `retro_message`.
#[repr(C)]
#[derive(Clone, Copy)]
struct MessageC {
    msg: *const c_char,
    frames: u32,
}

/// Everything about the loaded core. One per process; see the module notes.
pub(crate) struct Inner {
    pub(crate) lib: Option<ManuallyDrop<Lib>>,
    pub(crate) h: Handlers,
    pub(crate) paths: Paths,
    pub(crate) core_path: String,

    pub(crate) fn_init: usize,
    pub(crate) fn_deinit: usize,
    pub(crate) fn_run: usize,
    pub(crate) fn_reset: usize,
    pub(crate) fn_load_game: usize,
    pub(crate) fn_unload_game: usize,
    pub(crate) fn_serialize_size: usize,
    pub(crate) fn_serialize: usize,
    pub(crate) fn_unserialize: usize,
    pub(crate) fn_mem_data: usize,
    pub(crate) fn_mem_size: usize,
    pub(crate) fn_av_info: usize,
    pub(crate) fn_sys_info: usize,
    pub(crate) fn_set_ctrl: usize,
    pub(crate) fn_api_version: usize,

    pub(crate) opt: OptionState,

    pub(crate) format: i32,
    /// Each option's current value, a pinned C string.
    pub(crate) vars: HashMap<String, *const c_char>,
    pub(crate) var_dirty: bool,
    /// What the server passed.
    pub(crate) options: BTreeMap<String, String>,
    /// Strings a core may keep pointing at for as long as the process lives, each kept once.
    pub(crate) pinned: HashMap<Vec<u8>, CString>,
    pub(crate) input: Option<[PadState; MAX_PORTS]>,
    pub(crate) pointer: PointerState,
    /// Every finger this frame; the first is the pointer.
    pub(crate) touches: Vec<PointerState>,
    /// From SET_CONTROLLER_INFO.
    pub(crate) devices: Vec<PortDevices>,
    pub(crate) game_data: Vec<u8>,
    pub(crate) loaded: bool,

    pub(crate) hw: Option<HwState>,
    pub(crate) hw_refused: bool,
    /// The core's Vulkan context negotiation interface, if it gave one (the core's own memory).
    pub(crate) vk_neg: *const crate::vk::VkNegotiation,
    pub(crate) trace_options: Vec<String>,

    /// The last thing the core complained about, for a failed load.
    pub(crate) last_problem: String,
    pub(crate) problem_lvl: i32,
    pub(crate) disk: Option<DiskControl>,
    /// How many controller ports the core described.
    pub(crate) ports: usize,
    /// Called before each frame with the time since the last.
    pub(crate) fn_frame_time: usize,
    pub(crate) frame_ref: i64,
    pub(crate) last_run: Option<Instant>,
    pub(crate) refused: HashSet<u32>,
    pub(crate) no_game: bool,
    pub(crate) hw_asked: bool,
    /// Per player: accelerometer, gyroscope.
    pub(crate) sensors_on: [[bool; 2]; MAX_PORTS],
}

impl Inner {
    pub(crate) fn new(path: &str, paths: Paths, options: BTreeMap<String, String>, h: Handlers) -> Inner {
        Inner {
            lib: None,
            h,
            paths,
            core_path: path.to_string(),
            fn_init: 0,
            fn_deinit: 0,
            fn_run: 0,
            fn_reset: 0,
            fn_load_game: 0,
            fn_unload_game: 0,
            fn_serialize_size: 0,
            fn_serialize: 0,
            fn_unserialize: 0,
            fn_mem_data: 0,
            fn_mem_size: 0,
            fn_av_info: 0,
            fn_sys_info: 0,
            fn_set_ctrl: 0,
            fn_api_version: 0,
            opt: OptionState::default(),
            format: FORMAT_0RGB1555,
            vars: HashMap::new(),
            var_dirty: false,
            options,
            pinned: HashMap::new(),
            input: None,
            pointer: PointerState::default(),
            touches: Vec::new(),
            devices: Vec::new(),
            game_data: Vec::new(),
            loaded: false,
            hw: None,
            hw_refused: false,
            vk_neg: std::ptr::null(),
            trace_options: Vec::new(),
            last_problem: String::new(),
            problem_lvl: 0,
            disk: None,
            ports: 0,
            fn_frame_time: 0,
            frame_ref: 0,
            last_run: None,
            refused: HashSet::new(),
            no_game: false,
            hw_asked: false,
            sensors_on: [[false; 2]; MAX_PORTS],
        }
    }

    pub(crate) fn tracef(&mut self, text: impl FnOnce() -> String) {
        if let Some(t) = self.h.trace.as_mut() {
            t(&text());
        }
    }

    pub(crate) fn logf(&mut self, level: i32, text: &str) {
        if let Some(l) = self.h.log.as_mut() {
            l(level, text);
        }
    }

    /// Makes a NUL-terminated copy the core may point at for as long as the process lives. Equal
    /// strings share one.
    pub(crate) fn pin(&mut self, s: &str) -> *const c_char {
        let key = s.as_bytes().to_vec();
        let c = self.pinned.entry(key).or_insert_with(|| crate::ffi::cstring(s));
        cstr_ptr(c)
    }

    /// A folder name a core may keep pointing at. Cores may ask every frame, so it is pinned once.
    pub(crate) fn dir(&mut self, s: &str) -> *const c_char {
        self.pin(s)
    }

    /// Answers one environment command; says whether it did.
    pub(crate) fn environment(&mut self, cmd: u32, data: *mut c_void) -> bool {
        // SAFETY (for every use of `put` and `get` below): `data` is the pointer the core gave this
        // command, and libretro says what it points to for each one.
        match cmd {
            ENV_GET_CAN_DUPE => unsafe { put(data, true) },
            ENV_SET_PIXEL_FORMAT => {
                let Some(f) = (unsafe { get::<i32>(data) }) else { return false };
                if !(0..=2).contains(&f) {
                    return false;
                }
                self.format = f;
                true
            }
            ENV_GET_SYSTEM_DIR => {
                let p = self.dir(&self.paths.system.clone());
                unsafe { put(data, p) }
            }
            ENV_GET_SAVE_DIR => {
                let p = self.dir(&self.paths.save.clone());
                unsafe { put(data, p) }
            }
            ENV_GET_CORE_ASSETS_DIR => {
                let d = if self.paths.assets.is_empty() { self.paths.save.clone() } else { self.paths.assets.clone() };
                let p = self.dir(&d);
                unsafe { put(data, p) }
            }
            ENV_SET_SUPPORT_NO_GAME => {
                self.no_game = unsafe { get::<bool>(data) }.unwrap_or(false);
                true
            }
            ENV_GET_LIBRETRO_PATH => {
                let p = self.dir(&self.core_path.clone());
                unsafe { put(data, p) }
            }
            ENV_GET_USERNAME => {
                let p = self.dir("Player");
                unsafe { put(data, p) }
            }
            ENV_GET_LANGUAGE => unsafe { put(data, 0u32) }, // English
            ENV_GET_LOG => unsafe { put(data, on_log as *const () as usize) },
            ENV_GET_RUMBLE => unsafe { put(data, on_rumble as *const () as usize) },
            ENV_GET_SENSOR_IFACE => {
                // Motion: a reading comes back through the second callback as a C float.
                if !unsafe { put(data, [on_sensor_set as *const () as usize, on_sensor_get as *const () as usize]) } {
                    return false;
                }
                if let Some(f) = self.h.motion_offered.as_mut() {
                    f();
                }
                true
            }
            ENV_GET_LED_IFACE => unsafe { put(data, on_led as *const () as usize) },
            ENV_GET_PERF => {
                // Some cores call these without checking the answer, so they all work.
                let table: [usize; 7] = [
                    perf_time_usec as *const () as usize,
                    perf_cpu_features as *const () as usize,
                    perf_counter as *const () as usize,
                    perf_nothing as *const () as usize,
                    perf_nothing as *const () as usize,
                    perf_nothing as *const () as usize,
                    perf_nothing as *const () as usize,
                ];
                unsafe { put(data, table) }
            }
            ENV_SET_FRAME_TIME => {
                let Some(ft) = (unsafe { get::<FrameTimeC>(data) }) else { return false };
                self.fn_frame_time = ft.callback;
                self.frame_ref = ft.reference;
                true
            }
            ENV_GET_DISK_VERSION => unsafe { put(data, 1u32) },
            ENV_SET_DISK_CONTROL | ENV_SET_DISK_CONTROL_EXT => {
                // The extended form only adds to the end of the same list.
                self.disk = unsafe { get::<DiskControl>(data) };
                self.disk.is_some()
            }
            ENV_SET_CONTROLLER_INFO => {
                // SAFETY: the core's list of ports, ended by a null entry.
                self.ports = unsafe { crate::devices::count_controller_ports(data) };
                self.devices = unsafe { crate::devices::read_controller_info(data) };
                true
            }
            ENV_GET_INPUT_BITMASKS => true,
            ENV_GET_INPUT_CAPS => unsafe { put(data, 1u64 << DEVICE_JOYPAD | 1 << DEVICE_ANALOG | 1 << DEVICE_POINTER) },
            ENV_GET_MAX_USERS => unsafe { put(data, MAX_PORTS as u32) },
            // Version 2: labels for values, descriptions and categories. A core that only has an
            // older list still uses it. See options.rs.
            ENV_GET_CORE_OPT_VERSION => unsafe { put(data, 2u32) },
            ENV_SET_VARIABLES => {
                // SAFETY: the core's list of variables, ended by a null key.
                unsafe { self.set_variables(data) };
                true
            }
            ENV_GET_VARIABLE => unsafe { self.get_variable(data) },
            ENV_GET_VARIABLE_UPDATE => {
                let dirty = self.var_dirty;
                self.var_dirty = false;
                unsafe { put(data, dirty) }
            }
            ENV_SET_VARIABLE => unsafe { self.set_variable(data) },
            ENV_SET_GEOMETRY => {
                // The geometry is the start of the same layout.
                let Some(g) = (unsafe { get::<GeometryC>(data) }) else { return false };
                if let Some(f) = self.h.geometry.as_mut() {
                    f(g.base_w as i32, g.base_h as i32, f64::from(g.aspect));
                }
                if let Some(gl) = self.hw.as_mut().and_then(|h| h.gl.as_mut()) {
                    let _ = gl.resize(g.max_w as i32, g.max_h as i32);
                }
                true
            }
            ENV_SET_SYSTEM_AV_INFO => {
                let Some(av) = (unsafe { get::<AvInfoC>(data) }) else { return false };
                if let Some(f) = self.h.av_info.as_mut() {
                    f(av.convert());
                }
                if let Some(gl) = self.hw.as_mut().and_then(|h| h.gl.as_mut()) {
                    let _ = gl.resize(av.geometry.max_w as i32, av.geometry.max_h as i32);
                }
                true
            }
            ENV_SET_ROTATION => {
                let Some(r) = (unsafe { get::<u32>(data) }) else { return false };
                if let Some(f) = self.h.rotation.as_mut() {
                    f(r as i32);
                }
                true
            }
            ENV_SET_MESSAGE => {
                let Some(m) = (unsafe { get::<MessageC>(data) }) else { return false };
                // SAFETY: the core's message, a C string.
                let msg = unsafe { c_string(m.msg) };
                // What a core puts on the screen while a game loads is meant for people, and is
                // whole where its log may not be: the reason for a failed load, unless an error
                // follows it.
                if !self.loaded && !msg.is_empty() && self.problem_lvl <= MESSAGE_PROBLEM_LVL {
                    let first = msg.split('\n').next().unwrap_or("");
                    self.last_problem = first.trim().to_string();
                    self.problem_lvl = MESSAGE_PROBLEM_LVL;
                }
                if let Some(f) = self.h.message.as_mut() {
                    f(&msg);
                }
                true
            }
            ENV_SHUTDOWN => {
                if let Some(f) = self.h.shutdown.as_mut() {
                    f();
                }
                true
            }
            // Noted, and needed by nothing here.
            ENV_SET_PERFORMANCE
            | ENV_SET_INPUT_DESCS
            | ENV_SET_SUBSYSTEM_INFO
            | ENV_SET_MEMORY_MAPS
            | ENV_SET_ACHIEVEMENTS
            | ENV_SET_QUIRKS => true,
            ENV_GET_JIT_CAPABLE => unsafe { put(data, true) },
            ENV_GET_AUDIO_VIDEO_EN => {
                let v = self.av_enable();
                unsafe { put(data, v) }
            }
            ENV_GET_FAST_FORWARDING => {
                let ff = self.opt.fast_forward;
                unsafe { put(data, ff) }
            }
            ENV_GET_TARGET_REFRESH => unsafe { put(data, 60.0f32) },
            ENV_SET_HW_RENDER => {
                self.hw_asked = true;
                // SAFETY: the core's `retro_hw_render_callback`, which it keeps.
                unsafe { self.set_hw_render(data) }
            }
            ENV_SET_HW_SHARED => true,
            ENV_GET_PREFERRED_HW => {
                // Vulkan where this core may have it and a card can make it: some cores take what's
                // preferred, and go on to OpenGL themselves when it isn't Vulkan.
                let kind = if crate::hw::vulkan_offered().is_ok() { crate::hw::HW_VULKAN } else { crate::hw::HW_OPENGL_CORE };
                unsafe { put(data, kind as u32) }
            }
            crate::vk::ENV_GET_HW_RENDER_INTERFACE => {
                let Some(v) = self.hw.as_ref().and_then(|h| h.vk.as_ref()) else { return false };
                let p = v.interface_ptr();
                unsafe { put(data, p) }
            }
            crate::vk::ENV_SET_HW_NEGOTIATION_INTERFACE => {
                let neg = data as *const crate::vk::VkNegotiation;
                // SAFETY: the core's own structure; the first word says what kind it is.
                if neg.is_null() || unsafe { (*neg).interface_type } != crate::vk::VK_NEGOTIATION_INTERFACE_VULKAN {
                    return false;
                }
                self.vk_neg = neg;
                true
            }
            crate::vk::ENV_GET_HW_NEGOTIATION_SUPPORT => {
                let Some(q) = (unsafe { get::<[u32; 2]>(data) }) else { return false };
                if q[0] != crate::vk::VK_NEGOTIATION_INTERFACE_VULKAN {
                    return false;
                }
                unsafe { put(data, [q[0], crate::vk::VK_NEGOTIATION_VERSION_WE_SUPPORT]) }
            }
            _ => self.option_environment(cmd, data),
        }
    }

    /// The libretro answer for what is wanted: bit 0 video, bit 1 audio.
    pub(crate) fn av_enable(&self) -> i32 {
        let mut v = 0;
        if !self.opt.video_off {
            v |= 1;
        }
        if !self.opt.audio_off {
            v |= 2;
        }
        v
    }

    /// Reads the core's option list. The first choice is the default, and a value the server
    /// passed wins when it is one of the choices.
    ///
    /// # Safety
    /// `data` is the core's list of variables, ended by a null key.
    pub(crate) unsafe fn set_variables(&mut self, data: *mut c_void) {
        let list = data as *const Variable;
        if list.is_null() {
            return;
        }
        let mut i = 0;
        loop {
            // SAFETY: the list is ended by a null key.
            let v = unsafe { &*list.add(i) };
            if v.key.is_null() {
                return;
            }
            i += 1;
            let (key, value) = unsafe { (c_string(v.key), c_string(v.value)) };
            self.trace_options.push(format!("{key} = {value}"));
            let (label, list_text) = match value.split_once("; ") {
                Some((l, r)) => (l.to_string(), r.to_string()),
                None => (value.clone(), String::new()),
            };
            let choices: Vec<String> = list_text.split('|').map(str::to_string).collect();
            let mut val = choices[0].clone();
            if let Some(want) = self.options.get(&key) {
                for ch in &choices {
                    if ch == want {
                        val = want.clone();
                    }
                }
            }
            let p = self.pin(&val);
            self.vars.insert(key.clone(), p);
            self.tracef(|| format!("option {key} = {val} ({list_text})"));
            self.note_option(&key, &label, choices, &val);
        }
    }

    /// # Safety
    /// `data` is the core's `retro_variable`.
    unsafe fn get_variable(&mut self, data: *mut c_void) -> bool {
        let v = data as *mut Variable;
        if v.is_null() {
            return false;
        }
        // SAFETY: the core's structure.
        let key = unsafe { c_string((*v).key) };
        let val = self.vars.get(&key).copied();
        // SAFETY: as above; the value is for the core to read.
        unsafe { (*v).value = val.unwrap_or(std::ptr::null()) };
        if val.is_none() {
            self.tracef(|| format!("asked for an option it never declared: {key}"));
        }
        val.is_some()
    }

    /// # Safety
    /// `data` is null or the core's `retro_variable`.
    unsafe fn set_variable(&mut self, data: *mut c_void) -> bool {
        if data.is_null() {
            return true; // the call that asks whether this command exists
        }
        let v = data as *mut Variable;
        // SAFETY: the core's structure.
        let (key, value) = unsafe { (c_string((*v).key), (*v).value) };
        if self.vars.contains_key(&key) && !value.is_null() {
            let text = unsafe { c_string(value) };
            let p = self.pin(&text);
            self.vars.insert(key, p);
            self.var_dirty = true;
            return true;
        }
        false
    }
}

/// Writes a value where the core said to.
///
/// # Safety
/// `data` is null or points to writable memory for a `T`.
unsafe fn put<T>(data: *mut c_void, v: T) -> bool {
    if data.is_null() {
        return false;
    }
    // SAFETY: as the caller promises; unaligned in case the core's structure is packed oddly.
    unsafe { (data as *mut T).write_unaligned(v) };
    true
}

/// Reads a value the core handed over.
///
/// # Safety
/// `data` is null or points to readable memory for a `T`.
unsafe fn get<T: Copy>(data: *mut c_void) -> Option<T> {
    if data.is_null() {
        return None;
    }
    // SAFETY: as the caller promises.
    Some(unsafe { (data as *const T).read_unaligned() })
}

/// The one core in this process, for the C callbacks.
pub(crate) static CUR: AtomicPtr<Inner> = AtomicPtr::new(std::ptr::null_mut());

/// The core the callbacks serve.
///
/// # Safety
/// The returned reference is used only for short steps that call nothing in the core: see the
/// module notes.
pub(crate) unsafe fn cur<'a>() -> Option<&'a mut Inner> {
    // SAFETY: the pointer is set while the `Inner` lives and cleared before it is freed.
    unsafe { CUR.load(Ordering::Acquire).as_mut() }
}

// ---- calls from the core ----

/// `retro_video_refresh_t`.
pub(crate) extern "C" fn on_video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return };
    let hw_frame = data as usize == HW_FRAME_VALID;
    if !hw_frame
        && let Some(hw) = c.hw.as_mut()
        && let Some(gl) = hw.gl.as_mut()
    {
        // What comes now comes after the frame still on its way.
        gl.have_room(&mut c.h);
    }
    if data.is_null() {
        if let Some(f) = c.h.dupe.as_mut() {
            f();
        }
        return;
    }
    if hw_frame {
        // A frame nobody will see (one skipped, or run ahead of the one shown) isn't read back.
        if !c.opt.video_off {
            c.start_hw_read(width as usize, height as usize);
        }
        return;
    }
    let format = c.format;
    if let Some(f) = c.h.video.as_mut() {
        let (w, h, s) = (width as usize, height as usize, pitch);
        if s == 0 || w == 0 || h == 0 || s > MAX_PITCH || h > MAX_PITCH {
            return; // nothing a software core should send; not worth a crash
        }
        // SAFETY: the core says this frame has `height` rows of `pitch` bytes.
        let d = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), s * h) };
        f(d, w as i32, h as i32, s as i32, format);
    }
}

/// `retro_audio_sample_t`.
pub(crate) extern "C" fn on_audio_sample(left: i16, right: i16) {
    // SAFETY: a short step; see the module notes.
    if let Some(c) = unsafe { cur() }
        && let Some(f) = c.h.audio.as_mut()
    {
        f(&[left, right]);
    }
}

/// `retro_audio_sample_batch_t`.
pub(crate) extern "C" fn on_audio_batch(data: *const i16, frames: usize) -> usize {
    // SAFETY: a short step; see the module notes.
    if let Some(c) = unsafe { cur() }
        && let Some(f) = c.h.audio.as_mut()
        && frames > 0
        && !data.is_null()
    {
        // SAFETY: the core says `frames` stereo frames are there.
        f(unsafe { std::slice::from_raw_parts(data, frames * 2) });
    }
    frames
}

/// `retro_input_poll_t`.
pub(crate) extern "C" fn on_input_poll() {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return };
    if let Some(f) = c.h.input.as_mut() {
        c.input = Some(f());
    }
    if let Some(f) = c.h.pointer.as_mut() {
        c.pointer = f();
        c.touches.clear();
        if let Some(t) = c.h.touches.as_mut() {
            c.touches.extend(t());
        } else if c.pointer.pressed {
            c.touches.push(c.pointer);
        }
    }
}

/// How hard a button is pressed, for cores that ask. Only triggers can tell, when the client said;
/// anything else is all or nothing.
pub(crate) fn analog_button(st: &PadState, id: u32) -> i16 {
    let v = match id {
        wittyplay_engine::BUTTON_L2 => st.l2,
        wittyplay_engine::BUTTON_R2 => st.r2,
        _ => 0,
    };
    if v != 0 {
        return (u32::from(v) * 0x7fff / 255) as i16;
    }
    if st.buttons & (1 << id) != 0 {
        return 0x7fff;
    }
    0
}

/// `retro_input_state_t`.
pub(crate) extern "C" fn on_input_state(port: u32, device: u32, index: u32, id: u32) -> i16 {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return 0 };
    let Some(inputs) = c.input.as_ref() else { return 0 };
    if port as usize >= MAX_PORTS {
        return 0;
    }
    let st = inputs[port as usize];
    let mut v: i16 = 0;
    match device & 0xff {
        DEVICE_POINTER => {
            if port != 0 {
                return 0; // a touch screen is the first player's
            }
            if c.options.get(SENSOR_BAR_OPTION).is_some_and(|s| s == "enabled") {
                return sensor_dot(c.pointer, index, id);
            }
            // Index 0 is where the pointer is even when nothing is touching, as a mouse would be;
            // the other fingers are only there while they're down.
            let mut p = c.pointer;
            if index > 0 || !c.touches.is_empty() {
                let Some(t) = c.touches.get(index as usize) else { return 0 };
                p = *t;
            }
            match id {
                0 => v = p.x,
                1 => v = p.y,
                2 => v = i16::from(p.pressed),
                3 => v = c.touches.len() as i16, // how many fingers are down
                _ => {}
            }
        }
        DEVICE_JOYPAD => {
            if id == ID_BITMASK {
                v = st.buttons as i16;
            } else if id < 16 && st.buttons & (1 << id) != 0 {
                v = 1;
            }
        }
        DEVICE_ANALOG => match (index, id) {
            (0, 0) => v = st.lx,
            (0, 1) => v = st.ly,
            (1, 0) => v = st.rx,
            (1, 1) => v = st.ry,
            (INDEX_ANALOG_BUTTON, id) if id < 16 => v = analog_button(&st, id),
            _ => {}
        },
        _ => {}
    }
    v
}

/// `retro_log_printf_t`, which is variadic. Stable Rust can't define one, so this takes the six
/// words a caller would have put after the format, which are read as machine words where
/// [`can_read_varargs`] allows.
#[allow(clippy::too_many_arguments)]
pub(crate) extern "C" fn on_log(level: u32, format: *const c_char, a0: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return };
    let lvl = level as i32;
    if c.h.trace.is_none() && (c.h.log.is_none() || lvl < 2) {
        return;
    }
    // SAFETY: the core's format string.
    let raw = unsafe { c_string(format) };
    let text = format_log(&raw, [a0, a1, a2, a3, a4, a5]).trim_end_matches(['\r', '\n']).to_string();
    if let Some(t) = c.h.trace.as_mut() {
        t(&format!("log {lvl}: {text}"));
    }
    // Where the arguments can't be read (an Apple arm64 Mac), a line with any is only its format,
    // such as "%s": no reason to give anyone for a failed load.
    let unread = !can_read_varargs() && raw.contains('%');
    if lvl >= 2 && lvl >= c.problem_lvl && !text.is_empty() && !unread {
        // One line: some cores log whole documents.
        let first = text.split('\n').next().unwrap_or("");
        c.last_problem = first.trim().to_string();
        c.problem_lvl = lvl;
    }
    if let Some(l) = c.h.log.as_mut() {
        l(lvl, &text);
    }
}

/// `set_led_state`: a light the game sets: on, off, or a brightness, by its index.
pub(crate) extern "C" fn on_led(led: i32, state: i32) {
    // SAFETY: a short step; see the module notes.
    if let Some(c) = unsafe { cur() }
        && let Some(f) = c.h.led.as_mut()
    {
        f(led, state);
    }
}

/// `set_sensor_state`: a core turning a player's accelerometer or gyroscope on or off. Light sensors
/// aren't offered.
pub(crate) extern "C" fn on_sensor_set(port: u32, action: u32, rate: u32) -> bool {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return false };
    if port as usize >= MAX_PORTS || action > SENSOR_GYRO_OFF {
        return false;
    }
    let st = &mut c.sensors_on[port as usize];
    st[(action / 2) as usize] = action.is_multiple_of(2);
    let st = *st;
    if let Some(f) = c.h.motion_wanted.as_mut() {
        f(port as i32, st[0], st[1], rate as i32);
    }
    true
}

/// `get_sensor_input`: one reading of a player's sensor, in metres a second squared or radians a
/// second.
pub(crate) extern "C" fn on_sensor_get(port: u32, id: u32) -> f32 {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return 0.0 };
    if port as usize >= MAX_PORTS || id >= SENSOR_ILLUM {
        return 0.0;
    }
    let Some(f) = c.h.motion.as_mut() else { return 0.0 };
    let m: MotionState = f(port as i32);
    if id < SENSOR_GYRO_X { m.accel[(id - SENSOR_ACCEL_X) as usize] } else { m.gyro[(id - SENSOR_GYRO_X) as usize] }
}

/// `set_rumble_state`.
pub(crate) extern "C" fn on_rumble(port: u32, effect: u32, strength: u16) -> bool {
    // SAFETY: a short step; see the module notes.
    if let Some(c) = unsafe { cur() }
        && let Some(f) = c.h.rumble.as_mut()
    {
        f(port as i32, effect as i32, i32::from(strength));
    }
    true
}

/// `retro_environment_t`.
pub(crate) extern "C" fn on_environment(cmd: u32, data: *mut c_void) -> bool {
    // SAFETY: a short step; see the module notes.
    let Some(c) = (unsafe { cur() }) else { return false };
    let n = cmd & !ENV_PRIVATE;
    if c.environment(n, data) {
        return true;
    }
    if c.h.trace.is_some() && c.refused.insert(n) {
        let id = n & !ENV_EXPERIMENTAL;
        if let Some(t) = c.h.trace.as_mut() {
            t(&format!("refused environment call {id}"));
        }
    }
    false
}

/// What is called before `retro_init`, then after it, in the order the libretro API promises.
pub(crate) fn callback_setters() -> [(&'static str, usize); 6] {
    [
        ("retro_set_environment", on_environment as *const () as usize),
        ("retro_set_video_refresh", on_video as *const () as usize),
        ("retro_set_audio_sample", on_audio_sample as *const () as usize),
        ("retro_set_audio_sample_batch", on_audio_batch as *const () as usize),
        ("retro_set_input_poll", on_input_poll as *const () as usize),
        ("retro_set_input_state", on_input_state as *const () as usize),
    ]
}

/// The order the libretro API promises: the environment, then `retro_init`, then the rest.
pub(crate) fn start_core(mut set: impl FnMut(&str, usize), init: impl FnOnce()) {
    let all = callback_setters();
    set(all[0].0, all[0].1);
    init();
    for (name, cb) in &all[1..] {
        set(name, *cb);
    }
}

/// Words for an I/O failure: `open path: no such file or
/// directory`.
fn io_words(op: &str, path: &str, e: &std::io::Error) -> String {
    let mut text = e.to_string();
    if let Some(i) = text.find(" (os error") {
        text.truncate(i);
    }
    let mut chars = text.chars();
    let text = match chars.next() {
        Some(c) => c.to_lowercase().collect::<String>() + chars.as_str(),
        None => text,
    };
    format!("{op} {path}: {text}")
}

/// A loaded libretro core. A process holds at most one, because the libretro API is one set of
/// global callbacks per library. Call this, and everything else on it, from one locked OS thread.
pub struct Core {
    pub(crate) p: *mut Inner,
}

impl Core {
    /// Opens a core and starts it.
    pub fn load(path: &str, paths: Paths, options: BTreeMap<String, String>, h: Handlers) -> Result<Core, Error> {
        Core::load_from(path, path, paths, options, h)
    }

    /// [`Core::load`] of the core at `path`, reading the library from `from`: the handle it was checked on.
    pub fn load_from(path: &str, from: &str, paths: Paths, options: BTreeMap<String, String>, h: Handlers) -> Result<Core, Error> {
        if !CUR.load(Ordering::Acquire).is_null() {
            return Err(Error::other("libretro: a core is already loaded"));
        }
        crate::gl::prepare_gpu();
        let lib = open_library(from, &paths.save).map_err(|e| Error::other(format!("opening core: {e}")))?;
        let base = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        let mut inner = Box::new(Inner::new(path, paths, options, h));
        let names = [
            "retro_init",
            "retro_deinit",
            "retro_run",
            "retro_reset",
            "retro_load_game",
            "retro_unload_game",
            "retro_serialize_size",
            "retro_serialize",
            "retro_unserialize",
            "retro_get_memory_data",
            "retro_get_memory_size",
            "retro_get_system_av_info",
            "retro_get_system_info",
            "retro_set_controller_port_device",
            "retro_api_version",
        ];
        let mut addrs = [0usize; 15];
        for (slot, name) in addrs.iter_mut().zip(names) {
            match lib.sym(name) {
                Some(a) => *slot = a,
                None => return Err(Error::other(format!("{base} is not a libretro core: missing {name}"))),
            }
        }
        [
            inner.fn_init,
            inner.fn_deinit,
            inner.fn_run,
            inner.fn_reset,
            inner.fn_load_game,
            inner.fn_unload_game,
            inner.fn_serialize_size,
            inner.fn_serialize,
            inner.fn_unserialize,
            inner.fn_mem_data,
            inner.fn_mem_size,
            inner.fn_av_info,
            inner.fn_sys_info,
            inner.fn_set_ctrl,
            inner.fn_api_version,
        ] = addrs;
        // SAFETY: the core's own function, called with no arguments, as libretro says.
        let version = unsafe { ccall(inner.fn_api_version, &[]) } as u32;
        if version != 1 {
            return Err(Error::other(format!("the core speaks libretro API version {version}, not 1")));
        }
        // The callback setters are looked up before anything is started, so a library that is not
        // a core leaves nothing behind.
        let mut funcs: HashMap<&str, usize> = HashMap::new();
        for (name, _) in callback_setters() {
            match lib.sym(name) {
                Some(f) => {
                    funcs.insert(name, f);
                }
                None => return Err(Error::other(format!("{base} is not a libretro core: missing {name}"))),
            }
        }
        inner.lib = Some(ManuallyDrop::new(lib));
        let init = inner.fn_init;
        let p = Box::into_raw(inner);
        CUR.store(p, Ordering::Release);
        // The environment goes before retro_init, as cores read it as soon as they are told.
        // Everything else goes after: some cores keep these callbacks in objects that retro_init
        // creates.
        start_core(
            // SAFETY: each is the core's setter, taking one callback.
            |name, cb| unsafe {
                ccall(funcs[name], &[cb]);
            },
            // SAFETY: the core's `retro_init`.
            || unsafe {
                ccall(init, &[]);
            },
        );
        Ok(Core { p })
    }

    #[allow(clippy::mut_from_ref)]
    pub(crate) fn st_ref(&self) -> &mut Inner {
        // SAFETY: a short step the caller ends before calling into the core; see the module notes.
        unsafe { &mut *self.p }
    }

    /// Asks the core about itself.
    fn system_info_c(&self) -> SystemInfoC {
        let mut si = SystemInfoC {
            name: std::ptr::null(),
            version: std::ptr::null(),
            exts: std::ptr::null(),
            need_full_path: false,
            block_extract: false,
        };
        let f = self.st_ref().fn_sys_info;
        // SAFETY: the core fills in a `retro_system_info`.
        unsafe { ccall(f, &[addr_mut(&mut si)]) };
        si
    }

    /// Gives the core a game. The file is read here only when the core wants it in memory.
    pub fn try_load_game(&mut self, path: &str) -> Result<AvInfo, Error> {
        let c = self.p;
        let si = self.system_info_c();
        let pin = self.st_ref().pin(path);
        let mut info = GameInfoC { path: pin, data: std::ptr::null(), size: 0, meta: std::ptr::null() };
        if !si.need_full_path {
            let data = std::fs::read(path).map_err(|e| Error::other(io_words("open", path, &e)))?;
            if data.is_empty() {
                return Err(Error::other("the game file is empty"));
            }
            info.data = data.as_ptr().cast();
            info.size = data.len();
            self.st_ref().game_data = data; // cores may keep pointing at it
        }
        let f = self.st_ref().fn_load_game;
        // SAFETY: the core's `retro_load_game`, with a `retro_game_info`.
        let ok = unsafe { ccall(f, &[addr(&info)]) } & 0xff;
        if ok == 0 {
            let s = self.st_ref();
            if s.hw_refused {
                return Err(Error::no_gpu("the core needs one and none could be used"));
            }
            if !s.last_problem.is_empty() {
                return Err(Error::other(format!("the core could not load this game: {}", s.last_problem)));
            }
            return Err(Error::other("the core could not load this game"));
        }
        self.st_ref().loaded = true;
        // Every port the core described gets a pad, up to what a player can drive.
        let mut ports = self.st_ref().ports.min(MAX_PAD_PORTS);
        if ports == 0 {
            ports = 2;
        }
        let set_ctrl = self.st_ref().fn_set_ctrl;
        for port in 0..ports {
            // SAFETY: `retro_set_controller_port_device(port, device)`.
            unsafe { ccall(set_ctrl, &[port, DEVICE_JOYPAD as usize]) };
        }
        let mut av = AvInfoC::default();
        let f = self.st_ref().fn_av_info;
        // SAFETY: the core fills in a `retro_system_av_info`.
        unsafe { ccall(f, &[addr_mut(&mut av)]) };
        // SAFETY: `c` is this core; the context is made now that the core has said what it needs.
        unsafe { Inner::start_hw(c, av.geometry.max_w as i32, av.geometry.max_h as i32)? };
        Ok(av.convert())
    }

    /// Names the graphics card in use; empty for a software-rendered core.
    pub fn renderer(&self) -> String {
        self.st_ref().renderer()
    }

    /// The core's options as it described them, for working out which settings to pass it.
    pub fn option_list(&self) -> Vec<String> {
        self.st_ref().trace_options.clone()
    }

    /// Says which disc is in and how many the game has.
    fn disc_state(&self) -> (i32, i32) {
        let Some(d) = self.st_ref().disk else { return (0, 0) };
        if d.get_count == 0 || d.get_index == 0 {
            return (0, 0);
        }
        // SAFETY: the core's disk control callbacks, which take no arguments.
        let (n, i) = unsafe { (ccall(d.get_count, &[]), ccall(d.get_index, &[])) };
        (i as u32 as i32, n as u32 as i32)
    }

    fn close_inner(&mut self) {
        let c = self.p;
        if CUR.load(Ordering::Acquire) != c {
            return;
        }
        // SAFETY: `c` is this core.
        unsafe { Inner::stop_core_hw(c) };
        let t = Instant::now();
        let s = self.st_ref();
        let (loaded, unload, deinit) = (s.loaded, s.fn_unload_game, s.fn_deinit);
        if loaded {
            // SAFETY: the core's `retro_unload_game`.
            unsafe { ccall(unload, &[]) };
            self.st_ref().loaded = false;
        }
        let took = t.elapsed();
        self.st_ref().tracef(|| format!("retro_unload_game took {took:?}"));
        let t = Instant::now();
        // SAFETY: the core's `retro_deinit`.
        unsafe { ccall(deinit, &[]) };
        let took = t.elapsed();
        self.st_ref().tracef(|| format!("retro_deinit took {took:?}"));
        // SAFETY: `c` is this core.
        unsafe { Inner::stop_hw(c) };
        // The library stays mapped: the process is about to end, and a core's worker threads may
        // still be on their way out of its code.
        CUR.store(std::ptr::null_mut(), Ordering::Release);
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.close_inner();
        // A core's own threads may still be inside a callback, so the state of a real core is
        // kept, as its library is, for the life of the process. A test's has no library.
        if self.st_ref().lib.is_none() {
            // SAFETY: this handle owns the allocation, and nothing else holds it.
            drop(unsafe { Box::from_raw(self.p) });
        }
    }
}

impl Engine for Core {
    fn system_info(&self) -> SystemInfo {
        let si = self.system_info_c();
        // SAFETY: the core's own strings.
        let (name, version, exts) = unsafe { (c_string(si.name), c_string(si.version), c_string(si.exts)) };
        SystemInfo {
            name,
            version,
            extensions: exts.split('|').filter(|e| !e.is_empty()).map(str::to_lowercase).collect(),
            need_full_path: si.need_full_path,
            block_extract: si.block_extract,
        }
    }

    fn load_game(&mut self, path: &str) -> Result<AvInfo, EngineError> {
        self.try_load_game(path).map_err(Into::into)
    }

    /// Advances the game one frame. A frame drawn on the graphics card is handed over once the card
    /// has finished it: straight away if it already has, or else from `finish_frame`, while the
    /// runner would be waiting for the next frame anyway.
    fn run(&mut self) {
        let c = self.p;
        let (ft, reference, last, run) = {
            let s = self.st_ref();
            (s.fn_frame_time, s.frame_ref, s.last_run, s.fn_run)
        };
        if ft != 0 {
            let now = Instant::now();
            let usec = match last {
                Some(l) => now.duration_since(l).as_micros() as i64,
                None => reference,
            };
            self.st_ref().last_run = Some(now);
            // SAFETY: the core's frame time callback, `void (*)(retro_usec_t)`.
            unsafe { ccall(ft, &[usec as usize]) };
        }
        // SAFETY: the core's `retro_run`.
        unsafe { ccall(run, &[]) };
        // SAFETY: `c` is this core.
        unsafe { Inner::collect_hw(c, Duration::ZERO) };
    }

    fn reset(&mut self) {
        let f = self.st_ref().fn_reset;
        // SAFETY: the core's `retro_reset`.
        unsafe { ccall(f, &[]) };
    }

    fn save_state(&mut self) -> Vec<u8> {
        wittyplay_engine::StateInto::save_state_into(self, Vec::new()).unwrap_or_default()
    }

    fn load_state(&mut self, b: &[u8]) -> bool {
        if b.is_empty() {
            return false;
        }
        let (size, unser) = {
            let s = self.st_ref();
            (s.fn_serialize_size, s.fn_unserialize)
        };
        // Some cores only learn their state size when asked for it, and refuse a state until they
        // have been: a new process hasn't saved one yet.
        // SAFETY: the core's `retro_serialize_size`, then `retro_unserialize(data, size)`.
        unsafe {
            ccall(size, &[]);
            ccall(unser, &[b.as_ptr() as usize, b.len()]) & 0xff != 0
        }
    }

    fn save_ram(&mut self) -> Option<Vec<u8>> {
        let (data, size) = {
            let s = self.st_ref();
            (s.fn_mem_data, s.fn_mem_size)
        };
        // SAFETY: the core's memory functions, asked for the save RAM (id 0).
        let (p, n) = unsafe { (ccall(data, &[0]), ccall(size, &[0])) };
        if p == 0 || n == 0 || n > MAX_BLOB {
            return None;
        }
        // SAFETY: the core says `n` bytes are there.
        Some(unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec())
    }

    fn load_save_ram(&mut self, b: &[u8]) -> bool {
        let (data, size) = {
            let s = self.st_ref();
            (s.fn_mem_data, s.fn_mem_size)
        };
        // SAFETY: the core's memory functions, asked for the save RAM (id 0).
        let (p, n) = unsafe { (ccall(data, &[0]), ccall(size, &[0])) };
        if p == 0 || n == 0 || n > MAX_BLOB {
            return false;
        }
        let n = n.min(b.len());
        // SAFETY: the core says at least `n` bytes are there, and nothing else uses them while this runs
        // (every method is called from the one thread that runs the core).
        unsafe { std::slice::from_raw_parts_mut(p as *mut u8, n) }.copy_from_slice(&b[..n]);
        true
    }

    fn close(&mut self) {
        self.close_inner();
    }

    fn discs(&mut self) -> Option<&mut dyn wittyplay_engine::Discs> {
        Some(self)
    }

    fn devices(&mut self) -> Option<&mut dyn wittyplay_engine::Devices> {
        Some(self)
    }

    fn options(&mut self) -> Option<&mut dyn wittyplay_engine::Options> {
        Some(self)
    }

    fn cheats(&mut self) -> Option<&mut dyn wittyplay_engine::Cheats> {
        Some(self)
    }

    fn output(&mut self) -> Option<&mut dyn wittyplay_engine::Output> {
        Some(self)
    }

    fn frame_finisher(&mut self) -> Option<&mut dyn wittyplay_engine::FrameFinisher> {
        Some(self)
    }

    fn state_into(&mut self) -> Option<&mut dyn wittyplay_engine::StateInto> {
        Some(self)
    }

    fn prober(&mut self) -> Option<&mut dyn wittyplay_engine::Prober> {
        Some(self)
    }
}

impl wittyplay_engine::Prober for Core {
    /// Says what the core did while it was loading.
    fn probe_details(&self) -> ProbeDetails {
        let s = self.st_ref();
        ProbeDetails { no_game: s.no_game, hw_render: s.hw_asked, options: s.vars.len() as i32 }
    }
}

impl wittyplay_engine::FrameFinisher for Core {
    /// Hands over a frame the graphics card is still finishing, waiting up to `wait` for it, and
    /// says whether one is still on its way. The runner calls it before it waits for the next
    /// frame, so the game thread never waits on the card while it has work of its own.
    fn finish_frame(&mut self, wait: Duration) -> bool {
        // SAFETY: `self.p` is this core.
        unsafe { Inner::collect_hw(self.p, wait) }
    }
}

impl wittyplay_engine::StateInto for Core {
    /// `save_state` without a new buffer each time.
    fn save_state_into(&mut self, mut buf: Vec<u8>) -> Option<Vec<u8>> {
        let (size, ser) = {
            let s = self.st_ref();
            (s.fn_serialize_size, s.fn_serialize)
        };
        // SAFETY: the core's `retro_serialize_size`.
        let n = unsafe { ccall(size, &[]) };
        if n == 0 || n > MAX_BLOB {
            return None;
        }
        buf.clear();
        buf.resize(n, 0);
        // SAFETY: the core's `retro_serialize(data, size)`, given a buffer of that size.
        let ok = unsafe { ccall(ser, &[buf.as_mut_ptr() as usize, n]) } & 0xff != 0;
        ok.then_some(buf)
    }
}

impl wittyplay_engine::Discs for Core {
    fn disc(&self) -> (i32, i32) {
        self.disc_state()
    }

    /// Opens the drive, swaps the disc and closes it, as a person would.
    fn change_disc(&mut self, index: i32) -> bool {
        let Some(d) = self.st_ref().disk else { return false };
        if d.set_eject == 0 || d.set_index == 0 {
            return false;
        }
        let (_, n) = self.disc_state();
        if index < 0 || index >= n {
            return false;
        }
        // SAFETY: the core's disk control callbacks, as libretro's header gives them.
        unsafe {
            if ccall(d.set_eject, &[1]) & 0xff == 0 {
                return false;
            }
            let ok = ccall(d.set_index, &[index as usize]);
            if ccall(d.set_eject, &[0]) & 0xff == 0 {
                return false;
            }
            ok & 0xff != 0
        }
    }
}

#[cfg(test)]
mod tests;
