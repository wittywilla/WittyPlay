// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A Mac: `sandbox-exec` around the emulator, ScreenCaptureKit for its window and sound, and
//! `CGEventPostToPid` for its keys.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, ClassBuilder, Sel};
use objc2::{msg_send, sel};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use wittyplay_docker::Error;
use wittyplay_inputagent::Sink;

use super::{Capture, CaptureError, Spawned, base_env};
use crate::host::encoder::pace_audio;
use crate::host::plan::Plan;
use crate::host::runtime::{PERM_ACCESSIBILITY, PERM_SCREEN_RECORDING, Permission};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
    fn CGRectMakeWithDictionaryRepresentation(dict: *const c_void, rect: *mut CGRect) -> bool;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventCreateMouseEvent(source: *const c_void, kind: u32, at: CGPoint, button: u32) -> *mut c_void;
    fn CGEventPostToPid(pid: i32, ev: *mut c_void);
    static kCGWindowOwnerPID: *const c_void;
    static kCGWindowNumber: *const c_void;
    static kCGWindowBounds: *const c_void;
    static kCGWindowLayer: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(arr: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(arr: *const c_void, i: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(num: *const c_void, kind: isize, out: *mut i64) -> bool;
    fn CFRelease(r: *const c_void);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetImageBuffer(sbuf: *const c_void) -> *const c_void;
    fn CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sbuf: *const c_void,
        size_needed: *mut usize,
        list: *mut c_void,
        list_size: usize,
        alloc: *const c_void,
        mem_alloc: *const c_void,
        flags: u32,
        block: *mut *const c_void,
    ) -> i32;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVPixelBufferLockBaseAddress(pb: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pb: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(pb: *const c_void) -> *const u8;
    fn CVPixelBufferGetBytesPerRow(pb: *const c_void) -> usize;
    fn CVPixelBufferGetWidth(pb: *const c_void) -> usize;
    fn CVPixelBufferGetHeight(pb: *const c_void) -> usize;
}

// ScreenCaptureKit is looked up by name at run time (as the classes are below), so it only has to be linked.
#[link(name = "ScreenCaptureKit", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

pub(crate) fn unsupported() -> String {
    String::new()
}

pub(crate) fn platform_missing() -> Vec<String> {
    let mut out = Vec::new();
    if !Path::new(SANDBOX_EXEC).exists() {
        out.push("sandbox-exec is missing from this Mac, and nothing else here can box an emulator in".to_string());
    }
    // SAFETY: both only read the process's permission state.
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        out.push("macOS hasn't given this server permission to record the screen: in System Settings, Privacy & Security, Screen & System Audio Recording, turn it on for the program that runs the server (then start the server again)".into());
    }
    // SAFETY: as above.
    if !unsafe { CGPreflightPostEventAccess() } {
        out.push("macOS hasn't given this server permission to send key presses: in System Settings, Privacy & Security, Accessibility, turn it on for the program that runs the server".into());
    }
    out
}

/// Which of the permissions macOS asks for the server has.
pub(crate) fn permissions() -> Vec<Permission> {
    // SAFETY: both only read the process's permission state.
    vec![
        Permission { name: PERM_SCREEN_RECORDING.into(), granted: unsafe { CGPreflightScreenCaptureAccess() } },
        Permission { name: PERM_ACCESSIBILITY.into(), granted: unsafe { CGPreflightPostEventAccess() } },
    ]
}

pub(crate) fn sandbox_name() -> &'static str {
    "sandbox-exec"
}

pub(crate) fn memory_mb() -> i64 {
    let mut v: u64 = 0;
    let mut len = size_of::<u64>();
    // SAFETY: the name is NUL-terminated; v and len describe a u64 the call may fill.
    let rc = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut v).cast(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 { 0 } else { (v >> 20) as i64 }
}

pub(crate) fn hide_console(_: &mut Command) {}

pub(crate) fn encoders() -> Vec<&'static str> {
    vec!["x264", "videotoolbox"]
}

// ---------------------------------------------------------------- the sandbox

/// Quotes text for a sandbox profile, so a folder's name can't end its string and add a rule of its own.
fn sbpl(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A path as the sandbox sees it: /tmp, /var and /etc are links on a Mac.
fn real_path(p: &str) -> String {
    std::fs::canonicalize(p).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string())
}

/// The sandbox an emulator runs in: no network but a port bound on loopback, no programs but its own, and
/// writing only to its own save folder and the per-user cache folder macOS gives every program (where the graphics
/// driver keeps compiled shaders); its temporary folder is in its save folder. It can read what any program here
/// can, which a game's own file and its BIOS need.
pub fn profile(app_dir: &str, save_dir: &str, cache_dir: &str) -> String {
    let mut b = String::new();
    // No network, except binding a port on this machine's loopback: some emulators' UDP services won't start
    // without that, and a bound port reaches nothing by itself.
    b.push_str(r#"(version 1)(allow default)(deny network*)(allow network-bind (local ip "localhost:*"))"#);
    b.push_str(&format!("(deny process-exec*)(allow process-exec (subpath {}))", sbpl(&real_path(app_dir))));
    b.push_str(&format!("(deny file-write*)(allow file-write* (subpath {})", sbpl(&real_path(save_dir))));
    if !cache_dir.is_empty() {
        b.push_str(&format!(" (subpath {})", sbpl(&real_path(cache_dir))));
    }
    b.push_str(r#" (literal "/dev/null") (literal "/dev/zero") (regex #"^/dev/tty") (regex #"^/dev/ptmx"))"#);
    b
}

/// This account's cache folder (`getconf DARWIN_USER_CACHE_DIR`), where Metal keeps the shaders it compiled.
fn user_cache_dir() -> &'static str {
    static DIR: OnceLock<String> = OnceLock::new();
    DIR.get_or_init(|| {
        std::process::Command::new("/usr/bin/getconf")
            .arg("DARWIN_USER_CACHE_DIR")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|d| Path::new(d).is_absolute())
            .unwrap_or_default()
    })
}

/// What holds an emulator in: a process group here.
pub(crate) struct BoxGuard;

impl BoxGuard {
    pub(crate) fn close(&self) {}
}

pub(crate) fn spawn_emulator(pl: &Plan, log: std::fs::File) -> Result<Spawned, Error> {
    if !Path::new(SANDBOX_EXEC).exists() {
        return Err(Error::msg("sandbox-exec is missing"));
    }
    let mut cmd = Command::new(SANDBOX_EXEC);
    cmd.arg("-p").arg(profile(&pl.app_dir, &pl.save_dir, user_cache_dir())).arg(&pl.program).args(&pl.args);
    cmd.current_dir(PathBuf::from(&pl.save_dir).join("home"));
    cmd.env_clear();
    cmd.envs(base_env(pl, &["PATH=/usr/bin:/bin:/usr/sbin:/sbin"]));
    for kv in &pl.env {
        if let Some((k, v)) = kv.split_once('=') {
            cmd.env(k, v);
        }
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log)).process_group(0);
    let mut child = cmd.spawn()?;
    let pid = child.id().ok_or_else(|| Error::msg("the emulator ended as it started"))?;
    let wait = Box::pin(async move { child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1) });
    Ok(Spawned { pid, wait, boxed: Arc::new(BoxGuard) })
}

fn signal_group(pid: u32, sig: libc::c_int) -> std::io::Result<()> {
    // SAFETY: kill with a negative pid signals the process group the emulator leads; no memory is involved.
    if unsafe { libc::kill(-(pid as libc::pid_t), sig) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

pub(crate) fn suspend(pid: u32, _: &BoxGuard, paused: bool) -> Result<(), Error> {
    Ok(signal_group(pid, if paused { libc::SIGSTOP } else { libc::SIGCONT })?)
}

pub(crate) fn terminate(pid: u32, _: &BoxGuard) {
    let _ = signal_group(pid, libc::SIGTERM);
}

pub(crate) fn kill(pid: u32, _: &BoxGuard) {
    let _ = signal_group(pid, libc::SIGKILL);
}

// ---------------------------------------------------------------- its window

/// The emulator's window, in screen points.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Window {
    id: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

const LIST_ON_SCREEN_ONLY: u32 = 1;
const LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
const CF_NUMBER_SINT64: isize = 4;

/// Waits for the emulator's largest ordinary window. Window numbers, owners and sizes need no permission to read;
/// only what's in them does.
pub(crate) async fn find_window(pid: u32, _: &BoxGuard, wait: Duration) -> Result<Window, String> {
    let until = tokio::time::Instant::now() + wait;
    loop {
        if let Some(w) = largest_window(pid) {
            return Ok(w);
        }
        if tokio::time::Instant::now() >= until {
            return Err("it opened no window".into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn largest_window(pid: u32) -> Option<Window> {
    // SAFETY: the list is a CFArray this function owns and releases; every value read from it is used before then.
    unsafe {
        let arr = CGWindowListCopyWindowInfo(LIST_ON_SCREEN_ONLY | LIST_EXCLUDE_DESKTOP, 0);
        if arr.is_null() {
            return None;
        }
        let num = |dict: *const c_void, key: *const c_void| -> i64 {
            let mut v = 0i64;
            let n = CFDictionaryGetValue(dict, key);
            if !n.is_null() {
                CFNumberGetValue(n, CF_NUMBER_SINT64, &mut v);
            }
            v
        };
        let mut best: Option<Window> = None;
        for i in 0..CFArrayGetCount(arr) {
            let d = CFArrayGetValueAtIndex(arr, i);
            if num(d, kCGWindowOwnerPID) != i64::from(pid) || num(d, kCGWindowLayer) != 0 {
                continue;
            }
            let mut r = CGRect::default();
            let b = CFDictionaryGetValue(d, kCGWindowBounds);
            if b.is_null() || !CGRectMakeWithDictionaryRepresentation(b, &mut r) {
                continue;
            }
            if r.w < 160.0 || r.h < 120.0 || best.is_some_and(|w| r.w * r.h <= w.w * w.h) {
                continue;
            }
            best = Some(Window { id: num(d, kCGWindowNumber) as u32, x: r.x, y: r.y, w: r.w, h: r.h });
        }
        CFRelease(arr);
        best
    }
}

// ---------------------------------------------------------------- keys and the pointer

struct MacSink {
    pid: i32,
    win: Window,
    down: bool,
}

pub(crate) fn new_sink(pid: u32, win: &Window, _: i64, _: i64) -> Option<Box<dyn Sink>> {
    Some(Box::new(MacSink { pid: pid as i32, win: *win, down: false }))
}

const EV_LEFT_DOWN: u32 = 1;
const EV_LEFT_UP: u32 = 2;
const EV_MOUSE_MOVED: u32 = 5;
const EV_LEFT_DRAGGED: u32 = 6;

impl Sink for MacSink {
    fn key(&mut self, name: &str, down: bool) -> Result<(), wittyplay_inputagent::Error> {
        let code = wittyplay_emulators::inputmap::host_key("darwin", name)
            .ok_or_else(|| wittyplay_inputagent::Error::Message(format!("no Mac key for {name:?}")))?;
        // SAFETY: the event is made, posted and released here; a null (refused) event is not used.
        unsafe {
            let ev = CGEventCreateKeyboardEvent(std::ptr::null(), code as u16, down);
            if ev.is_null() {
                return Err(wittyplay_inputagent::Error::Message("macOS wouldn't make a key event".into()));
            }
            CGEventPostToPid(self.pid, ev);
            CFRelease(ev);
        }
        Ok(())
    }

    fn pointer(&mut self, fx: f64, fy: f64, pressed: bool) -> Result<(), wittyplay_inputagent::Error> {
        if let Some(w) = largest_window(self.pid as u32) {
            self.win = w; // it may have moved
        }
        let at = CGPoint { x: self.win.x + fx.clamp(0.0, 1.0) * self.win.w, y: self.win.y + fy.clamp(0.0, 1.0) * self.win.h };
        let kind = match (pressed, self.down) {
            (true, false) => EV_LEFT_DOWN,
            (false, true) => EV_LEFT_UP,
            (true, true) => EV_LEFT_DRAGGED,
            (false, false) => EV_MOUSE_MOVED,
        };
        self.down = pressed;
        // SAFETY: as for keys.
        unsafe {
            let ev = CGEventCreateMouseEvent(std::ptr::null(), kind, at, 0);
            if ev.is_null() {
                return Err(wittyplay_inputagent::Error::Message("macOS wouldn't make a mouse event".into()));
            }
            CGEventPostToPid(self.pid, ev);
            CFRelease(ev);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- ScreenCaptureKit

const OUTPUT_SCREEN: isize = 0;
const OUTPUT_AUDIO: isize = 1;
const PIXEL_BGRA: u32 = 0x4247_5241; // 'BGRA'

/// The newest picture, which a ticker hands FFmpeg at a steady rate (the window sends a frame only when
/// something changes), and the sound as it comes.
struct Shared {
    w: usize,
    h: usize,
    frame: Mutex<Vec<u8>>,
    audio: mpsc::Sender<Vec<u8>>,
}

/// Captures by the delegate object's address: a callback finds its capture here.
fn captures() -> &'static Mutex<HashMap<usize, Arc<Shared>>> {
    static M: OnceLock<Mutex<HashMap<usize, Arc<Shared>>>> = OnceLock::new();
    M.get_or_init(Mutex::default)
}

struct Inner {
    win: Window,
    w: usize,
    h: usize,
    fps: usize,
    shared: Arc<Shared>,
    audio_rx: Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    stream: Mutex<Option<Handle>>,
    closed: AtomicBool,
}

/// An Objective-C object that is safe to message from any thread (ScreenCaptureKit's are).
struct Handle(Retained<AnyObject>);
// SAFETY: the SCStream and its output object are documented as usable from any thread, and are only messaged.
unsafe impl Send for Handle {}

struct SckCapture(Arc<Inner>);

pub(crate) fn new_capture(win: &Window, w: i64, h: i64, fps: i64) -> Result<Box<dyn Capture>, CaptureError> {
    // SAFETY: only reads the permission state.
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return Err(CaptureError::NoPermission("give it Screen & System Audio Recording in System Settings, Privacy & Security".into()));
    }
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let (tx, rx) = mpsc::channel(64);
    let shared = Arc::new(Shared { w, h, frame: Mutex::new(vec![0; w * h * 4]), audio: tx });
    Ok(Box::new(SckCapture(Arc::new(Inner {
        win: *win,
        w,
        h,
        fps: fps.max(1) as usize,
        shared,
        audio_rx: Mutex::new(Some(rx)),
        stream: Mutex::new(None),
        closed: AtomicBool::new(false),
    }))))
}

/// The class ScreenCaptureKit hands its samples to.
fn output_class() -> Result<&'static AnyClass, String> {
    static CLASS: OnceLock<Result<&'static AnyClass, String>> = OnceLock::new();
    CLASS
        .get_or_init(|| {
            let sup = AnyClass::get(c"NSObject").ok_or("NSObject is missing")?;
            let mut b = ClassBuilder::new(c"WittyPlayStreamOutput", sup).ok_or("the output class exists already")?;
            if let Some(p) = AnyProtocol::get(c"SCStreamOutput") {
                b.add_protocol(p);
            }
            // SAFETY: the function's signature is the one ScreenCaptureKit calls: the object, the selector, the
            // stream, the sample buffer and its kind.
            unsafe {
                b.add_method(
                    sel!(stream:didOutputSampleBuffer:ofType:),
                    sample_out as unsafe extern "C" fn(*const AnyObject, Sel, *mut AnyObject, *const c_void, isize),
                );
            }
            Ok(b.register())
        })
        .clone()
}

/// Takes one picture or piece of sound, on ScreenCaptureKit's own thread.
unsafe extern "C" fn sample_out(this: *const AnyObject, _: Sel, _stream: *mut AnyObject, sbuf: *const c_void, kind: isize) {
    let key = this as usize;
    let Some(c) = captures().lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() else { return };
    // SAFETY: sbuf is a live CMSampleBuffer for the duration of this call, and the pixel buffer is locked while
    // it is read.
    unsafe {
        match kind {
            OUTPUT_SCREEN => {
                let pb = CMSampleBufferGetImageBuffer(sbuf);
                if pb.is_null() || CVPixelBufferLockBaseAddress(pb, 1) != 0 {
                    return; // nothing changed: a frame that only says so
                }
                let (w, h, stride) = (CVPixelBufferGetWidth(pb), CVPixelBufferGetHeight(pb), CVPixelBufferGetBytesPerRow(pb));
                let base = CVPixelBufferGetBaseAddress(pb);
                if !base.is_null() && w > 0 && h > 0 && stride >= w * 4 {
                    let src = std::slice::from_raw_parts(base, stride * h);
                    let mut frame = c.frame.lock().unwrap_or_else(|e| e.into_inner());
                    // The window's picture is scaled to fit inside the stream's size; anything left over stays
                    // black.
                    let (rows, cols) = (h.min(c.h), w.min(c.w) * 4);
                    for y in 0..rows {
                        frame[y * c.w * 4..y * c.w * 4 + cols].copy_from_slice(&src[y * stride..y * stride + cols]);
                    }
                }
                CVPixelBufferUnlockBaseAddress(pb, 1);
            }
            OUTPUT_AUDIO => {
                // Two channels of 32-bit floats, one buffer each: an AudioBufferList with room for two.
                let mut list = [0u64; 5]; // 40 bytes, 8-aligned
                let mut block: *const c_void = std::ptr::null();
                if CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
                    sbuf,
                    std::ptr::null_mut(),
                    list.as_mut_ptr().cast(),
                    size_of_val(&list),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                    &mut block,
                ) != 0
                {
                    return;
                }
                let n = *(list.as_ptr().cast::<u32>());
                if n == 1 || n == 2 {
                    #[repr(C)]
                    struct Buf {
                        ch: u32,
                        size: u32,
                        data: *const f32,
                    }
                    let bufs = list.as_ptr().cast::<u8>().add(8).cast::<Buf>();
                    let b0 = &*bufs;
                    let left = std::slice::from_raw_parts(b0.data, b0.size as usize / 4);
                    let right = if n == 2 {
                        let b1 = &*bufs.add(1);
                        std::slice::from_raw_parts(b1.data, b1.size as usize / 4)
                    } else {
                        left
                    };
                    let frames = left.len().min(right.len());
                    let mut out = Vec::with_capacity(frames * 4);
                    for i in 0..frames {
                        out.extend_from_slice(&to_s16(left[i]).to_le_bytes());
                        out.extend_from_slice(&to_s16(right[i]).to_le_bytes());
                    }
                    // FFmpeg has fallen behind: sound is dropped rather than delayed.
                    let _ = c.audio.try_send(out);
                }
                if !block.is_null() {
                    CFRelease(block);
                }
            }
            _ => {}
        }
    }
}

fn to_s16(f: f32) -> i16 {
    (f64::from(f) * 32767.0).clamp(-32768.0, 32767.0) as i16
}

/// Reads an NSError's words.
unsafe fn describe(err: *mut AnyObject) -> String {
    if err.is_null() {
        return "no reason given".into();
    }
    // SAFETY: err is an NSError the framework handed this callback; the string it returns lives as long as it.
    unsafe {
        let s: *mut AnyObject = msg_send![err, localizedDescription];
        if s.is_null() {
            return "no reason given".into();
        }
        let p: *const c_char = msg_send![s, UTF8String];
        if p.is_null() { "no reason given".into() } else { CStr::from_ptr(p).to_string_lossy().chars().take(1024).collect() }
    }
}

impl Inner {
    fn start(&self) -> Result<(), CaptureError> {
        let cls = output_class().map_err(CaptureError::Other)?;
        // Find the window among what may be shared.
        let (tx, rx) = std::sync::mpsc::channel::<Result<Handle, String>>();
        let tx = Mutex::new(Some(tx));
        let want = self.win.id;
        let block = RcBlock::new(move |content: *mut AnyObject, err: *mut AnyObject| {
            let Some(tx) = tx.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
            // SAFETY: content and err are what the framework passed to this handler, valid during the call; the
            // window found is retained before it is kept.
            let res = unsafe {
                if content.is_null() {
                    Err(describe(err))
                } else {
                    let windows: *mut AnyObject = msg_send![content, windows];
                    let n: usize = msg_send![windows, count];
                    let mut found = None;
                    for i in 0..n {
                        let w: *mut AnyObject = msg_send![windows, objectAtIndex: i];
                        let id: u32 = msg_send![w, windowID];
                        if id == want {
                            found = Retained::retain(w);
                            break;
                        }
                    }
                    found.map(Handle).ok_or_else(|| "the emulator's window isn't one macOS will share".to_string())
                }
            };
            let _ = tx.send(res);
        });
        let sc = AnyClass::get(c"SCShareableContent")
            .ok_or_else(|| CaptureError::Other("ScreenCaptureKit isn't here (macOS 13 or later)".into()))?;
        // SAFETY: a class method with the two flags and a completion block that stays alive until it answers.
        unsafe {
            let _: () =
                msg_send![sc, getShareableContentExcludingDesktopWindows: true, onScreenWindowsOnly: true, completionHandler: &*block];
        }
        let win = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(w)) => w,
            Ok(Err(why)) => return Err(CaptureError::NoPermission(why)),
            _ => return Err(CaptureError::Other("ScreenCaptureKit didn't answer".into())),
        };
        let class = |n: &CStr| AnyClass::get(n).ok_or_else(|| CaptureError::Other(format!("{} is missing", n.to_string_lossy())));
        // SAFETY: plain Objective-C calls on objects made here, with the argument types the methods declare.
        let (stream, out) = unsafe {
            let alloc: *mut AnyObject = msg_send![class(c"SCContentFilter")?, alloc];
            let filter: *mut AnyObject = msg_send![alloc, initWithDesktopIndependentWindow: &*win.0];
            let cfg: *mut AnyObject = msg_send![class(c"SCStreamConfiguration")?, new];
            let _: () = msg_send![cfg, setWidth: self.w];
            let _: () = msg_send![cfg, setHeight: self.h];
            let _: () = msg_send![cfg, setPixelFormat: PIXEL_BGRA];
            let _: () = msg_send![cfg, setShowsCursor: false];
            let _: () = msg_send![cfg, setQueueDepth: 3isize];
            let _: () = msg_send![cfg, setCapturesAudio: true];
            let _: () = msg_send![cfg, setSampleRate: 48000isize];
            let _: () = msg_send![cfg, setChannelCount: 2isize];
            let alloc: *mut AnyObject = msg_send![class(c"SCStream")?, alloc];
            let stream: *mut AnyObject =
                msg_send![alloc, initWithFilter: filter, configuration: cfg, delegate: std::ptr::null::<AnyObject>()];
            let _: () = msg_send![filter, release];
            let _: () = msg_send![cfg, release];
            let stream = Retained::from_raw(stream).ok_or_else(|| CaptureError::Other("ScreenCaptureKit wouldn't make a stream".into()))?;
            let out: Retained<AnyObject> = msg_send![cls, new];
            (stream, out)
        };
        captures().lock().unwrap_or_else(|e| e.into_inner()).insert(Retained::as_ptr(&out) as usize, self.shared.clone());
        // SAFETY: as above; the queue is made once and kept by the stream.
        unsafe {
            let queue = dispatch_queue_create(c"org.wittyplay.capture".as_ptr(), std::ptr::null());
            for kind in [OUTPUT_SCREEN, OUTPUT_AUDIO] {
                let ok: bool = msg_send![&*stream, addStreamOutput: &*out, type: kind, sampleHandlerQueue: queue, error: std::ptr::null_mut::<*mut AnyObject>()];
                if !ok {
                    captures().lock().unwrap_or_else(|e| e.into_inner()).remove(&(Retained::as_ptr(&out) as usize));
                    return Err(CaptureError::Other("ScreenCaptureKit wouldn't take the capture's output".into()));
                }
            }
        }
        let (stx, srx) = std::sync::mpsc::channel::<String>();
        let stx = Mutex::new(Some(stx));
        let sb = RcBlock::new(move |err: *mut AnyObject| {
            if let Some(tx) = stx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                // SAFETY: err is what the framework passed, valid during the call.
                let _ = tx.send(if err.is_null() { String::new() } else { unsafe { describe(err) } });
            }
        });
        // SAFETY: the block stays alive until it has answered or the wait ends.
        unsafe {
            let _: () = msg_send![&*stream, startCaptureWithCompletionHandler: &*sb];
        }
        let key = Retained::as_ptr(&out) as usize;
        *self.stream.lock().unwrap_or_else(|e| e.into_inner()) = Some(Handle(stream));
        // The output object has to outlive the stream: leak its one reference until close.
        std::mem::forget(out);
        match srx.recv_timeout(Duration::from_secs(10)) {
            Ok(why) if why.is_empty() => {
                let _ = key;
                Ok(())
            }
            Ok(why) => Err(CaptureError::NoPermission(why)),
            _ => Err(CaptureError::Other("the capture didn't start".into())),
        }
    }
}

#[async_trait::async_trait]
impl Capture for SckCapture {
    fn inputs(&self) -> Vec<String> {
        self.0.inputs()
    }

    async fn run(
        &self,
        cancel: CancellationToken,
        video: Option<Box<dyn AsyncWrite + Send + Unpin>>,
        audio: Option<Box<dyn AsyncWrite + Send + Unpin>>,
    ) -> Result<(), String> {
        let (Some(mut video), Some(audio)) = (video, audio) else { return Err("the capture needs both pipes".into()) };
        let i = self.0.clone();
        tokio::task::spawn_blocking(move || i.start()).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let i = &self.0;
        let rx = i.audio_rx.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or("the capture ran already")?;
        tokio::spawn(pace_audio(cancel.clone(), rx, audio, 48000, 2));
        let mut t = tokio::time::interval(Duration::from_secs_f64(1.0 / i.fps as f64));
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut buf = vec![0u8; i.w * i.h * 4];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                _ = t.tick() => {}
            }
            buf.copy_from_slice(&i.shared.frame.lock().unwrap_or_else(|e| e.into_inner()));
            video.write_all(&buf).await.map_err(|e| e.to_string())?;
        }
    }

    fn close(&self) {
        self.0.close();
    }
}

impl Inner {
    fn inputs(&self) -> Vec<String> {
        ["-f", "rawvideo", "-pix_fmt", "bgra", "-video_size"]
            .iter()
            .map(|s| s.to_string())
            .chain([format!("{}x{}", self.w, self.h), "-framerate".into(), self.fps.to_string(), "-i".into(), "pipe:0".into()])
            .chain(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:3"].iter().map(|s| s.to_string()))
            .collect()
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let stream = self.stream.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(Handle(s)) = stream {
            // SAFETY: stops the stream and lets go of this code's one reference to it.
            unsafe {
                let b = RcBlock::new(|_: *mut AnyObject| {});
                let _: () = msg_send![&*s, stopCaptureWithCompletionHandler: &*b];
            }
        }
        let mut m = captures().lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<usize> = m.iter().filter(|(_, v)| Arc::ptr_eq(v, &self.shared)).map(|(k, _)| *k).collect();
        for k in keys {
            m.remove(&k);
            // SAFETY: the output object's one reference, kept (leaked) by start, is released now.
            unsafe {
                let o = k as *mut AnyObject;
                let _: () = msg_send![o, release];
            }
        }
        let _ = self.shared.w + self.shared.h;
    }
}
