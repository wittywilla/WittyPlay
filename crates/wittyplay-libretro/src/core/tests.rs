//! Tests that call the callbacks the way a core does, through the same entry points, with the
//! layouts libretro defines. No third-party core is run here.

use super::*;
use crate::tests_support::{cstr, env, new_test_core};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wittyplay_engine::{BUTTON_A, BUTTON_B, BUTTON_UP, Discs as _, FORMAT_RGB565, FORMAT_XRGB8888};

type Seen = (Vec<u8>, i32, i32, i32, i32);
type Wanted = Rc<RefCell<Vec<(i32, bool, bool, i32)>>>;

fn no_handlers() -> Handlers {
    Handlers::default()
}

#[test]
fn environment_answers() {
    let c = new_test_core(no_handlers());
    let mut yes = false;
    assert!(env(ENV_GET_CAN_DUPE, (&raw mut yes).cast()) && yes, "dupe frames should be allowed");
    for f in [FORMAT_RGB565, FORMAT_XRGB8888] {
        let mut f32v = f;
        assert!(env(ENV_SET_PIXEL_FORMAT, (&raw mut f32v).cast()) && c.inner().format == f, "pixel format {f} not taken");
    }
    let mut bad = 7i32;
    assert!(!env(ENV_SET_PIXEL_FORMAT, (&raw mut bad).cast()), "an unknown pixel format should be refused");
    let mut p: *const std::ffi::c_char = std::ptr::null();
    // SAFETY: the pointer the core was given is a C string.
    assert!(env(ENV_GET_SYSTEM_DIR, (&raw mut p).cast()) && unsafe { c_string(p) } == "sys");
    assert!(env(ENV_GET_SAVE_DIR, (&raw mut p).cast()) && unsafe { c_string(p) } == "save");
    let mut unknown_hw = crate::hw::HwRenderC {
        context_type: crate::hw::HW_D3D11,
        context_reset: 0,
        get_current_framebuffer: 0,
        get_proc_address: 0,
        depth: false,
        stencil: false,
        bottom_left_origin: false,
        version_major: 0,
        version_minor: 0,
        cache_context: false,
        context_destroy: 0,
        debug_context: false,
    };
    assert!(
        !env(ENV_SET_HW_RENDER, (&raw mut unknown_hw).cast()),
        "a kind of hardware rendering this runner can't offer should be refused, so cores fall back"
    );
    assert!(!env(9999, (&raw mut yes).cast()), "an unknown command should be refused");
    // The private flag on a command changes nothing about it.
    assert!(env(ENV_GET_CAN_DUPE | ENV_PRIVATE, (&raw mut yes).cast()), "the private flag should be ignored");
}

#[test]
fn core_options() {
    let c = new_test_core(no_handlers());
    c.inner().options.insert("opt_c".into(), "not a choice".into());
    let vars = [
        Variable { key: cstr("opt_a"), value: cstr("First; one|two|three") },
        Variable { key: cstr("opt_b"), value: cstr("Second; one|two|three") },
        Variable { key: cstr("opt_c"), value: cstr("Third; one|two") },
        Variable { key: std::ptr::null(), value: std::ptr::null() },
    ];
    assert!(env(ENV_SET_VARIABLES, vars.as_ptr().cast_mut().cast()), "set variables");
    let get = |key: &str| -> (String, bool) {
        let mut v = Variable { key: cstr(key), value: std::ptr::null() };
        let ok = env(ENV_GET_VARIABLE, (&raw mut v).cast());
        // SAFETY: the answer is a C string or null.
        (unsafe { c_string(v.value) }, ok)
    };
    for (key, want) in [("opt_a", "one"), ("opt_b", "two"), ("opt_c", "one")] {
        assert_eq!(get(key), (want.to_string(), true), "{key}");
    }
    assert!(!get("missing").1, "a missing option should say so");
    let mut set = Variable { key: cstr("opt_a"), value: cstr("three") };
    assert!(env(ENV_SET_VARIABLE, (&raw mut set).cast()), "setting an option");
    assert_eq!(get("opt_a").0, "three");
    let mut dirty = false;
    env(ENV_GET_VARIABLE_UPDATE, (&raw mut dirty).cast());
    assert!(dirty, "a changed option should be reported once");
    env(ENV_GET_VARIABLE_UPDATE, (&raw mut dirty).cast());
    assert!(!dirty, "and only once");
}

#[test]
fn callbacks_carry_arguments() {
    let video: Rc<RefCell<Option<Seen>>> = Rc::default();
    let dupes = Rc::new(Cell::new(0));
    let audio: Rc<RefCell<Vec<i16>>> = Rc::default();
    let rumble = Rc::new(Cell::new((0, 0)));
    let mut inputs = [PadState::default(); MAX_PORTS];
    inputs[1] = PadState { buttons: 1 << BUTTON_A | 1 << BUTTON_UP, lx: -123, ry: 456, ..PadState::default() };
    let (v, d, a, r) = (video.clone(), dupes.clone(), audio.clone(), rumble.clone());
    let h = Handlers {
        video: Some(Box::new(move |data, w, h, s, f| *v.borrow_mut() = Some((data.to_vec(), w, h, s, f)))),
        dupe: Some(Box::new(move || d.set(d.get() + 1))),
        audio: Some(Box::new(move |s| a.borrow_mut().extend_from_slice(s))),
        input: Some(Box::new(move || inputs)),
        rumble: Some(Box::new(move |p, _, s| r.set((p, s)))),
        ..Handlers::default()
    };
    let c = new_test_core(h);
    c.inner().format = FORMAT_RGB565;

    let frame = [1u8, 2, 3, 4, 5, 6, 7, 8];
    on_video(frame.as_ptr().cast(), 1, 2, 4);
    let got = video.borrow().clone().unwrap();
    assert!(got.1 == 1 && got.2 == 2 && got.3 == 4 && got.4 == FORMAT_RGB565 && got.0.len() == 8 && got.0[7] == 8, "video: {got:?}");
    on_video(std::ptr::null(), 1, 2, 4);
    assert_eq!(dupes.get(), 1, "a null frame means the previous one again");

    let samples = [-1000i16, 1000, 5, -5];
    assert_eq!(on_audio_batch(samples.as_ptr(), 2), 2);
    on_audio_sample(-7, 9);
    assert_eq!(*audio.borrow(), vec![-1000, 1000, 5, -5, -7, 9]);

    on_input_poll();
    let state = |port, device, index, id| on_input_state(port, device, index, id);
    assert!(state(1, DEVICE_JOYPAD, 0, BUTTON_A) == 1 && state(1, DEVICE_JOYPAD, 0, BUTTON_B) == 0, "joypad buttons");
    assert_eq!(state(1, DEVICE_JOYPAD, 0, ID_BITMASK) as u16, 1 << BUTTON_A | 1 << BUTTON_UP, "the whole pad at once");
    assert!(state(1, DEVICE_ANALOG, 0, 0) == -123 && state(1, DEVICE_ANALOG, 1, 1) == 456, "analog sticks");
    assert_eq!(state(0, DEVICE_JOYPAD, 0, BUTTON_A), 0, "another player's buttons");
    assert_eq!(state(MAX_PORTS as u32 + 5, DEVICE_JOYPAD, 0, BUTTON_A), 0, "a player out of range must read as nothing");

    on_rumble(1, 0, 0xffff);
    assert_eq!(rumble.get(), (1, 0xffff), "rumble");
}

#[test]
fn av_info_layout() {
    // The layout of retro_system_av_info: four unsigned, a float, then two doubles aligned as C
    // aligns them on this platform.
    if std::mem::size_of::<usize>() == 8 {
        assert_eq!(std::mem::offset_of!(AvInfoC, timing), 24, "fps is at the wrong offset");
    }
    let mut av = AvInfoC::default();
    av.geometry.base_w = 320;
    av.timing.fps = 60.5;
    av.timing.sample_rate = 44100.0;
    let got = av.convert();
    assert!(got.base_width == 320 && got.fps == 60.5 && got.sample_rate == 44100.0, "{got:?}");
}

#[test]
fn callbacks_are_set_in_the_order_cores_expect() {
    let mut order: Vec<String> = Vec::new();
    let order_cell = RefCell::new(&mut order);
    start_core(|name, _| order_cell.borrow_mut().push(name.to_string()), || order_cell.borrow_mut().push("retro_init".into()));
    // Some cores keep the other callbacks in objects retro_init creates.
    assert!(order.len() == 7 && order[0] == "retro_set_environment" && order[1] == "retro_init", "order: {order:?}");
}

thread_local! {
    static EJECT: Cell<usize> = const { Cell::new(0) };
    static INDEX: Cell<usize> = const { Cell::new(0) };
    static CALLS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static CLOSED_CHANGE: Cell<bool> = const { Cell::new(false) };
    static FRAME_TIMES: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn disc_set_eject(v: usize) -> usize {
    EJECT.with(|e| e.set(v & 0xff));
    CALLS.with(|c| c.borrow_mut().push("eject"));
    1
}
extern "C" fn disc_get_eject() -> usize {
    EJECT.with(Cell::get)
}
extern "C" fn disc_get_index() -> usize {
    INDEX.with(Cell::get)
}
extern "C" fn disc_set_index(v: usize) -> usize {
    if EJECT.with(Cell::get) == 0 {
        CLOSED_CHANGE.with(|c| c.set(true));
    }
    INDEX.with(|i| i.set(v));
    CALLS.with(|c| c.borrow_mut().push("index"));
    1
}
extern "C" fn disc_get_count() -> usize {
    3
}

#[test]
fn disc_control() {
    let mut c = new_test_core(no_handlers());
    let mut cb = DiskControl {
        set_eject: disc_set_eject as *const () as usize,
        get_eject: disc_get_eject as *const () as usize,
        get_index: disc_get_index as *const () as usize,
        set_index: disc_set_index as *const () as usize,
        get_count: disc_get_count as *const () as usize,
        replace: 0,
        add: 0,
    };
    let mut version = 0u32;
    assert!(env(ENV_GET_DISK_VERSION, (&raw mut version).cast()) && version == 1, "version {version}");
    assert!(env(ENV_SET_DISK_CONTROL_EXT, (&raw mut cb).cast()), "the interface should be accepted");
    assert_eq!(c.disc(), (0, 3));
    assert!(c.change_disc(2), "changing to a disc that exists");
    let calls = CALLS.with(|c| c.borrow().len());
    assert!(c.disc().0 == 2 && EJECT.with(Cell::get) == 0 && calls == 3, "disc {:?}, calls {calls}", c.disc());
    assert!(!CLOSED_CHANGE.with(Cell::get), "the disc changed with the drive closed");
    assert!(!c.change_disc(3) && !c.change_disc(-1), "a disc that doesn't exist");
}

#[test]
fn asking_for_perf_interface_gives_working_calls() {
    let _c = new_test_core(no_handlers());
    let mut perf = [0usize; 7];
    assert!(env(ENV_GET_PERF, perf.as_mut_ptr().cast()), "perf interface refused");
    for (i, f) in perf.iter().enumerate() {
        assert_ne!(*f, 0, "call {i} is empty; some cores call them without checking");
    }
    // SAFETY: the table's first entry is `retro_perf_get_time_usec_t`.
    let a = unsafe { ccall(perf[0], &[]) };
    std::thread::sleep(std::time::Duration::from_millis(2));
    // SAFETY: as above.
    let b = unsafe { ccall(perf[0], &[]) };
    assert!(b > a, "the clock didn't advance: {a}, {b}");
    let mut counter = [0usize; 5];
    // SAFETY: the table's fourth entry is `retro_perf_register_t`, which takes a counter.
    unsafe { ccall(perf[3], &[counter.as_mut_ptr() as usize]) };
}

extern "C" fn frame_time(usec: usize) {
    FRAME_TIMES.with(|f| f.borrow_mut().push(usec));
}
extern "C" fn nothing() {}

#[test]
fn frame_time_callback() {
    let mut c = new_test_core(no_handlers());
    let mut ft = FrameTimeC { callback: frame_time as *const () as usize, reference: 16666 };
    assert!(env(ENV_SET_FRAME_TIME, (&raw mut ft).cast()), "refused");
    c.inner().fn_run = nothing as *const () as usize;
    c.run();
    c.run();
    let got = FRAME_TIMES.with(|f| f.borrow().clone());
    assert!(got.len() == 2 && got[0] == 16666, "frame times: {got:?}");
}

#[test]
fn controller_ports() {
    let c = new_test_core(no_handlers());
    #[repr(C)]
    struct Kind {
        desc: *const std::ffi::c_char,
        id: u32,
    }
    #[repr(C)]
    struct Entry {
        types: usize,
        count: u32,
    }
    let kinds = [Kind { desc: std::ptr::null(), id: DEVICE_JOYPAD }, Kind { desc: std::ptr::null(), id: DEVICE_ANALOG }];
    let types = kinds.as_ptr() as usize;
    let mut ports = [Entry { types, count: 2 }, Entry { types, count: 2 }, Entry { types, count: 2 }, Entry { types: 0, count: 0 }];
    assert!(env(ENV_SET_CONTROLLER_INFO, ports.as_mut_ptr().cast()) && c.inner().ports == 3, "ports {}", c.inner().ports);
}

thread_local! {
    static ASKED: Cell<bool> = const { Cell::new(false) };
}
extern "C" fn serialize_size() -> usize {
    ASKED.with(|a| a.set(true));
    4
}
extern "C" fn unserialize(_data: usize, _size: usize) -> usize {
    usize::from(ASKED.with(Cell::get))
}

#[test]
fn loading_a_state_asks_its_size_first() {
    let mut c = new_test_core(no_handlers());
    ASKED.with(|a| a.set(false));
    c.inner().fn_serialize_size = serialize_size as *const () as usize;
    c.inner().fn_unserialize = unserialize as *const () as usize;
    assert!(c.load_state(&[1, 2, 3, 4]), "a core that needs asking first refused the state");
}

thread_local! {
    static RAM: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}
extern "C" fn ram_data(id: usize) -> usize {
    RAM.with(|r| if id == 0 { r.borrow_mut().as_mut_ptr() as usize } else { 0 })
}
extern "C" fn ram_size(id: usize) -> usize {
    RAM.with(|r| if id == 0 { r.borrow().len() } else { 0 })
}

#[test]
fn a_battery_save_goes_into_the_cores_memory() {
    let mut c = new_test_core(no_handlers());
    c.inner().fn_mem_data = ram_data as *const () as usize;
    c.inner().fn_mem_size = ram_size as *const () as usize;
    RAM.with(|r| *r.borrow_mut() = vec![0; 8]);
    assert!(c.load_save_ram(&[1, 2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(c.save_ram().unwrap(), [1, 2, 3, 4, 5, 6, 7, 8]);
    // Too much is cut to what the core has; too little leaves the rest alone.
    assert!(c.load_save_ram(&[9; 20]));
    assert_eq!(c.save_ram().unwrap(), [9; 8]);
    assert!(c.load_save_ram(&[1, 1]));
    assert_eq!(c.save_ram().unwrap(), [1, 1, 9, 9, 9, 9, 9, 9]);
    // A game with no memory takes nothing.
    RAM.with(|r| r.borrow_mut().clear());
    assert!(!c.load_save_ram(&[1]));
}

fn log(level: u32, text: &str) {
    on_log(level, cstr(text), 0, 0, 0, 0, 0, 0);
}

#[test]
fn a_failed_load_says_what_the_core_said() {
    let h = Handlers { log: Some(Box::new(|_, _| {})), ..Handlers::default() };
    let c = new_test_core(h);
    log(2, "a warning");
    log(3, "BIOS file is missing");
    log(2, "a later warning");
    log(1, "just so you know");
    assert_eq!(c.inner().last_problem, "BIOS file is missing");
}

/// A core's on-screen message while it loads says why better than its log can, where the log's
/// arguments can't be read: there a line is only its format, such as `%s`, and says nothing.
#[test]
fn a_failed_load_says_the_cores_message() {
    crate::logformat::CAN_READ_OVERRIDE.with(|c| c.set(Some(false))); // as on an Apple arm64 Mac
    let h = Handlers { log: Some(Box::new(|_, _| {})), message: Some(Box::new(|_| {})), ..Handlers::default() };
    let c = new_test_core(h);
    let say = |text: &str| {
        let mut m = MessageC { msg: cstr(text), frames: 180 };
        env(ENV_SET_MESSAGE, (&raw mut m).cast());
    };
    log(3, "%s");
    assert_eq!(c.inner().last_problem, "", "a bare format became the reason");
    say("Invalid disc image /games/Test Disc.img");
    log(3, "Could not load %s");
    log(2, "a warning");
    assert_eq!(c.inner().last_problem, "Invalid disc image /games/Test Disc.img");
    // An error logged after it, in full, is news and wins.
    log(3, "BIOS file is missing");
    assert_eq!(c.inner().last_problem, "BIOS file is missing");
    // Once the game is running, a message is only a message.
    c.inner().loaded = true;
    say("Saved state 1");
    assert_eq!(c.inner().last_problem, "BIOS file is missing");
    crate::logformat::CAN_READ_OVERRIDE.with(|c| c.set(None));
}

fn library_ext() -> &'static str {
    if cfg!(windows) { ".dll" } else { ".so" }
}

#[test]
fn load_refuses_what_is_not_a_core() {
    let _lock = crate::tests_support::exclusive(); // no other core loads meanwhile
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join(format!("missing{}", library_ext()));
    assert!(
        Core::load(missing.to_str().unwrap(), Paths::default(), BTreeMap::new(), Handlers::default()).is_err(),
        "a missing file should fail"
    );
    let bad = dir.path().join(format!("junk{}", library_ext()));
    std::fs::write(&bad, b"not a library").unwrap();
    assert!(
        Core::load(bad.to_str().unwrap(), Paths::default(), BTreeMap::new(), Handlers::default()).is_err(),
        "a file that isn't a library should fail"
    );
    #[cfg(windows)]
    assert!(
        Core::load(r"C:\Windows\System32\version.dll", Paths::default(), BTreeMap::new(), Handlers::default()).is_err(),
        "a library that isn't a core should fail"
    );
    assert!(CUR.load(Ordering::Acquire).is_null(), "a failed load must leave nothing behind");
}

/// Where this runner can't make a context at all, a request for one is refused at once, so a core
/// with a software renderer of its own uses it and one without stops loading cleanly. Anywhere else
/// it's taken, and the context is made once the game has loaded.
#[test]
fn a_gl_request_where_no_context_can_be_made() {
    let c = new_test_core(no_handlers());
    let mut req = crate::hw::HwRenderC {
        context_type: crate::hw::HW_OPENGL_CORE,
        context_reset: 0,
        get_current_framebuffer: 0,
        get_proc_address: 0,
        depth: false,
        stencil: false,
        bottom_left_origin: false,
        version_major: 3,
        version_minor: 3,
        cache_context: false,
        context_destroy: 0,
        debug_context: false,
    };
    let got = env(ENV_SET_HW_RENDER, (&raw mut req).cast());
    let unavailable = crate::gl::gl_unavailable();
    assert_eq!(got, unavailable.is_ok(), "SET_HW_RENDER answered {got}; a context can be made here: {}", unavailable.is_ok());
    if !got {
        assert!(c.inner().hw_refused, "a refused request should be remembered, for the message if loading fails");
        assert!(unavailable.unwrap_err().is_no_gpu(), "the reason should be NoGpu");
    }
}

#[test]
fn pointer_reaches_core() {
    let h = Handlers {
        pointer: Some(Box::new(|| PointerState { x: 1000, y: -2000, pressed: true })),
        input: Some(Box::new(|| [PadState::default(); MAX_PORTS])),
        ..Handlers::default()
    };
    let _c = new_test_core(h);
    on_input_poll();
    let state = |port, device, index, id| on_input_state(port, device, index, id);
    assert_eq!(state(0, DEVICE_POINTER, 0, 0), 1000, "X");
    assert_eq!(state(0, DEVICE_POINTER, 0, 1), -2000, "Y");
    assert_eq!(state(0, DEVICE_POINTER, 0, 2), 1, "should be pressed");
    assert_eq!(state(0, DEVICE_POINTER, 0, 3), 1, "one finger should count as one");
    assert!(state(1, DEVICE_POINTER, 0, 2) == 0 && state(0, DEVICE_POINTER, 1, 2) == 0, "only the first finger of the first player exists");
}

/// A core asks for the sensor interface, turns a player's accelerometer on, and reads it as a C
/// float, through the same entry points a core calls.
#[test]
fn sensors_reach_a_core() {
    let offered = Rc::new(Cell::new(false));
    let wanted: Wanted = Rc::default();
    let (o, w) = (offered.clone(), wanted.clone());
    let h = Handlers {
        motion_offered: Some(Box::new(move || o.set(true))),
        motion_wanted: Some(Box::new(move |p, a, g, hz| w.borrow_mut().push((p, a, g, hz)))),
        motion: Some(Box::new(|port| wittyplay_engine::MotionState { accel: [port as f32 + 0.5, -9.80665, 3.0], gyro: [0.25, 0.0, -1.0] })),
        ..Handlers::default()
    };
    let _c = new_test_core(h);
    let mut iface = [0usize; 2];
    assert!(
        env(ENV_GET_SENSOR_IFACE, iface.as_mut_ptr().cast()) && iface[0] != 0 && iface[1] != 0 && offered.get(),
        "the sensor interface should be offered"
    );
    // SAFETY: the interface's first entry is `retro_set_sensor_state_t`.
    let set = |port, action, rate| unsafe { ccall(iface[0], &[port, action as usize, rate]) } & 0xff;
    assert_eq!(set(1, SENSOR_ACCEL_ON, 60), 1, "turning the accelerometer on should succeed");
    set(1, SENSOR_GYRO_ON, 30);
    set(1, SENSOR_ACCEL_OFF, 0);
    assert_eq!(*wanted.borrow(), vec![(1, true, false, 60), (1, true, true, 30), (1, false, true, 0)], "what the game wanted");
    assert_eq!(set(1, 4, 60), 0, "a light sensor isn't offered");
    // SAFETY: the interface's second entry is `retro_sensor_get_input_t`, which returns a float.
    let get: extern "C" fn(u32, u32) -> f32 = unsafe { std::mem::transmute::<usize, extern "C" fn(u32, u32) -> f32>(iface[1]) };
    for (port, id, want) in [
        (1, SENSOR_ACCEL_X, 1.5f32),
        (1, SENSOR_ACCEL_X + 1, -9.80665),
        (2, SENSOR_ACCEL_X + 2, 3.0),
        (0, SENSOR_GYRO_X, 0.25),
        (0, SENSOR_GYRO_X + 2, -1.0),
        (0, SENSOR_ILLUM, 0.0),
        (MAX_PORTS as u32, 0, 0.0),
    ] {
        let got = get(port, id);
        assert!((got - want).abs() < 1e-6, "port {port} sensor {id}: {got}, want {want}");
    }
}

#[test]
fn leds_reach_the_host() {
    let got: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
    let g = got.clone();
    let h = Handlers { led: Some(Box::new(move |i, s| g.borrow_mut().push((i, s)))), ..Handlers::default() };
    let _c = new_test_core(h);
    let mut set = 0usize;
    assert!(env(ENV_GET_LED_IFACE, (&raw mut set).cast()) && set != 0, "the LED interface should be offered");
    // SAFETY: the answer is `retro_set_led_state_t`.
    unsafe {
        ccall(set, &[2, 1]);
        ccall(set, &[0, 255]);
    }
    assert_eq!(*got.borrow(), vec![(2, 1), (0, 255)], "lights");
}

/// Several fingers on a touch screen: libretro's pointer indexes them, and its count says how many.
#[test]
fn several_fingers_on_a_touch_screen() {
    let fingers: Rc<RefCell<Vec<PointerState>>> =
        Rc::new(RefCell::new(vec![PointerState { x: -100, y: 200, pressed: true }, PointerState { x: 3000, y: -4000, pressed: true }]));
    let (f1, f2) = (fingers.clone(), fingers.clone());
    let h = Handlers {
        input: Some(Box::new(|| [PadState::default(); MAX_PORTS])),
        pointer: Some(Box::new(move || f1.borrow().first().copied().unwrap_or_default())),
        touches: Some(Box::new(move || f2.borrow().clone())),
        ..Handlers::default()
    };
    let _c = new_test_core(h);
    on_input_poll();
    let state = |port, index, id| on_input_state(port, DEVICE_POINTER, index, id);
    assert_eq!(state(0, 0, 3), 2, "two fingers down");
    assert!(state(0, 1, 0) == 3000 && state(0, 1, 1) == -4000 && state(0, 1, 2) == 1 && state(0, 0, 0) == -100, "each finger by its index");
    assert!(state(0, 2, 2) == 0 && state(1, 0, 2) == 0, "no third finger, and the screen is the first player's");
    fingers.borrow_mut().clear();
    on_input_poll();
    assert!(state(0, 0, 3) == 0 && state(0, 0, 2) == 0, "nothing touching");
}

#[test]
fn probe_gpu_names_the_card() {
    let _lock = crate::tests_support::exclusive();
    match crate::hw::probe_gpu() {
        // A machine with no card of its own, or only a processor drawing OpenGL: the answer is a plain sentence
        // saying so, and the error is the kind the server turns into "plays on the processor" and not a failure.
        Err(e) => {
            assert!(e.is_no_gpu(), "the probe failed, and not for want of a card: {e}");
            let said = e.to_string();
            assert!(said.split_whitespace().count() >= 3, "no clear answer without a card: {said:?}");
        }
        // A machine with one: the card is named, and so is its driver.
        Ok(info) => {
            assert!(!info.renderer.is_empty() && !crate::gl::software_renderer(&info.renderer), "probe named {:?}", info.renderer);
            assert!(!info.vendor.is_empty() && !info.version.is_empty(), "the driver should name itself and its version: {info:?}");
            assert!(!info.vulkan.is_empty(), "Vulkan's answer, or why there is none: {info:?}");
        }
    }
}

/// A real core and game, on the graphics card, when someone has set them up:
/// `WITTYPLAY_TEST_GPU_CORE=path/to/core WITTYPLAY_TEST_GPU_ROM=path/to/game cargo test`.
#[test]
fn real_gpu_core() {
    let (Ok(core), Ok(rom)) = (std::env::var("WITTYPLAY_TEST_GPU_CORE"), std::env::var("WITTYPLAY_TEST_GPU_ROM")) else {
        eprintln!("skipped: set WITTYPLAY_TEST_GPU_CORE and WITTYPLAY_TEST_GPU_ROM to run this");
        return;
    };
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    let frames = Arc::new(AtomicUsize::new(0));
    let lit = Arc::new(AtomicUsize::new(0));
    let (rf, rl) = (frames.clone(), lit.clone());
    let dir = tempfile::tempdir().unwrap();
    let dir_path = dir.path().to_path_buf();
    let run = move || {
        let make_video = |frames: Arc<AtomicUsize>, lit: Arc<AtomicUsize>| -> wittyplay_engine::VideoFn {
            Box::new(move |d: &[u8], w: i32, h: i32, stride: i32, _f: i32| {
                frames.fetch_add(1, Ordering::Relaxed);
                let (step_y, step_x) = ((h as usize / 32).max(1), (w as usize / 32).max(1));
                for y in (0..h as usize).step_by(step_y) {
                    for x in (0..w as usize).step_by(step_x) {
                        let p = &d[y * stride as usize + x * 4..];
                        if p[0] > 16 || p[1] > 16 || p[2] > 16 {
                            lit.fetch_add(1, Ordering::Relaxed);
                            return;
                        }
                    }
                }
            })
        };
        let h = Handlers {
            video: Some(make_video(rf.clone(), rl.clone())),
            video_flipped: Some(make_video(rf.clone(), rl.clone())),
            input: Some(Box::new(|| [PadState::default(); MAX_PORTS])),
            ..Handlers::default()
        };
        let paths = Paths {
            system: dir_path.join("system").to_string_lossy().into_owned(),
            save: dir_path.to_string_lossy().into_owned(),
            assets: String::new(),
        };
        let mut c = Core::load(&core, paths, BTreeMap::new(), h).unwrap();
        match c.try_load_game(&rom) {
            Ok(_) => {}
            Err(e) if e.is_no_gpu() => {
                eprintln!("no graphics card here: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        }
        // Consoles start on a black screen.
        for _ in 0..3000 {
            if rl.load(Ordering::Relaxed) != 0 {
                break;
            }
            c.run();
        }
    };
    crate::thread::on_core_thread(run).unwrap();
    let (frames, lit) = (frames.load(Ordering::Relaxed), lit.load(Ordering::Relaxed));
    assert!(frames > 0 && lit > 0, "{frames} frames, {lit} not blank");
}
