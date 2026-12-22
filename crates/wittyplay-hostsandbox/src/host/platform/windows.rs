// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows: a job object holds the emulator to memory and process limits and ends everything in it with the
//! module; it runs at low integrity, which lets it write only where it's been labelled to (its own save folder).
//! FFmpeg's `ddagrab` (Desktop Duplication) captures the screen where its window is, WASAPI's loopback captures
//! what the machine plays, and `SendInput` gives it keys, with its window brought to the front first, as Windows
//! sends keys only there.
//!
//! This has been compiled, not run: there is no Windows machine in the tests that start a real emulator.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::io::AsyncWrite;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HANDLE_FLAG_INHERIT, HWND, LPARAM, SetHandleInformation, TRUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel, TokenPrimary,
};
use windows_sys::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessAsUserW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_SUSPEND_RESUME, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, WM_CLOSE,
};
use windows_sys::core::GUID;
use wittyplay_docker::Error;
use wittyplay_inputagent::Sink;

use super::{Capture, CaptureError, Spawned, base_env};
use crate::host::encoder::pace_audio;
use crate::host::plan::Plan;
use crate::host::runtime::Permission;
use crate::lowlabel;

pub(crate) fn unsupported() -> String {
    String::new()
}

pub(crate) fn permissions() -> Vec<Permission> {
    Vec::new()
}

/// Says what this machine lacks for a capture: a `ddagrab` filter in FFmpeg, and a desktop.
pub(crate) fn platform_missing() -> Vec<String> {
    static DDAGRAB: OnceLock<Option<bool>> = OnceLock::new();
    let mut out = Vec::new();
    let found = *DDAGRAB.get_or_init(|| {
        let ff = which_ffmpeg()?;
        let mut cmd = std::process::Command::new(ff);
        cmd.args(["-hide_banner", "-filters"]);
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, CREATE_NO_WINDOW);
        let b = cmd.output().ok()?.stdout;
        Some(String::from_utf8_lossy(&b).contains("ddagrab"))
    });
    if found == Some(false) {
        out.push("this FFmpeg has no ddagrab (Desktop Duplication), which captures an emulator's picture: use a build from FFmpeg 6.1 or later made with Direct3D 11, as the server's own is".to_string());
    }
    if !interactive_desktop() {
        out.push("the server is running as a service, which has no desktop for an emulator's window: run it signed in, from the Start menu or at sign-in".into());
    }
    out
}

fn which_ffmpeg() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file())
}

/// Says this process can show windows people could see: not session 0.
fn interactive_desktop() -> bool {
    let mut session = 0u32;
    // SAFETY: the out pointer is a u32 on this stack.
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
        return false;
    }
    session != 0
}

pub(crate) fn sandbox_name() -> &'static str {
    "a job object at low integrity"
}

pub(crate) fn memory_mb() -> i64 {
    // SAFETY: the structure is plain data with its length set, as the call needs.
    unsafe {
        let mut st: MEMORYSTATUSEX = std::mem::zeroed();
        st.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut st) == 0 { 0 } else { (st.ullTotalPhys >> 20) as i64 }
    }
}

pub(crate) fn hide_console(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub(crate) fn encoders() -> Vec<&'static str> {
    vec!["x264", "nvenc", "qsv", "amf"]
}

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

// ---------------------------------------------------------------- the sandbox

/// An owned handle.
struct Owned(HANDLE);
// SAFETY: a kernel handle may be used from any thread.
unsafe impl Send for Owned {}
// SAFETY: as above; the calls made on it are thread-safe.
unsafe impl Sync for Owned {}

impl Owned {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle is owned here and closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// What holds an emulator in: its job object.
pub(crate) struct BoxGuard {
    job: Owned,
}

impl BoxGuard {
    /// Ends everything in the job.
    pub(crate) fn close(&self) {
        // SAFETY: the job handle is valid while this guard lives.
        unsafe { TerminateJobObject(self.job.0, 1) };
    }
}

/// This process's own token at low integrity, as the server makes for a module's helper.
fn low_integrity_token() -> Result<Owned, Error> {
    // SAFETY: each call is given the handles and structures made just before it, and every handle opened is
    // owned by an `Owned` or closed.
    unsafe {
        let mut me: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY, &mut me) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let me = Owned(me);
        let mut tok: HANDLE = null_mut();
        if DuplicateTokenEx(me.0, 0, null(), SecurityImpersonation, TokenPrimary, &mut tok) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let tok = Owned(tok);
        let mut sid: *mut c_void = null_mut();
        let s = wide("S-1-16-4096"); // low mandatory level
        if ConvertStringSidToSidW(s.as_ptr(), &mut sid) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut label: TOKEN_MANDATORY_LABEL = std::mem::zeroed();
        label.Label.Sid = sid;
        label.Label.Attributes = 0x0000_0020; // SE_GROUP_INTEGRITY
        let ok = SetTokenInformation(tok.0, TokenIntegrityLevel, (&raw const label).cast(), size_of::<TOKEN_MANDATORY_LABEL>() as u32);
        windows_sys::Win32::Foundation::LocalFree(sid);
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(tok)
    }
}

fn new_job(pl: &Plan) -> Result<Owned, Error> {
    // SAFETY: a new unnamed job, with a structure of plain data set from the plan.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let job = Owned(job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        if pl.memory_mb > 0 {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = (pl.memory_mb as usize) << 20;
        }
        if pl.pids > 0 {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = pl.pids.min(1 << 16) as u32;
        }
        if SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
        if pl.cpus > 0.0 && pl.cpus < cpus {
            // JOBOBJECT_CPU_RATE_CONTROL_INFORMATION: enabled, a hard cap, in hundredths of a percent.
            const CPU_RATE_INFO: i32 = 15;
            const RATE_ENABLE: u32 = 0x1;
            const RATE_HARD_CAP: u32 = 0x4;
            let rate: [u32; 2] = [RATE_ENABLE | RATE_HARD_CAP, (pl.cpus / cpus * 10000.0) as u32];
            SetInformationJobObject(job.0, CPU_RATE_INFO, rate.as_ptr().cast(), size_of_val(&rate) as u32);
        }
        Ok(job)
    }
}

/// What an emulator runs with besides its settings: its profile folders are in its save folder.
fn system_env(pl: &Plan) -> Vec<String> {
    let home = Path::new(&pl.save_dir).join("home");
    let roaming = home.join("AppData").join("Roaming");
    let local = home.join("AppData").join("Local");
    let tmp = Path::new(&pl.save_dir).join("tmp");
    let mut env = vec![
        format!("USERPROFILE={}", home.display()),
        format!("APPDATA={}", roaming.display()),
        format!("LOCALAPPDATA={}", local.display()),
        format!("TEMP={}", tmp.display()),
        format!("TMP={}", tmp.display()),
    ];
    for k in ["SystemRoot", "SystemDrive", "windir", "PATH", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"] {
        if let Ok(v) = std::env::var(k) {
            env.push(format!("{k}={v}"));
        }
    }
    for d in [&roaming, &local] {
        let _ = std::fs::create_dir_all(d);
    }
    env
}

/// One argument, quoted so `CommandLineToArgvW` reads it back whole.
fn quote(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut slashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            c => {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
                out.push(c);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
}

/// Starts the emulator suspended, in a low-integrity token, puts it in its job before it has run a single
/// instruction, and only then lets it go.
pub(crate) fn spawn_emulator(pl: &Plan, log: std::fs::File) -> Result<Spawned, Error> {
    lowlabel::folder(Path::new(&pl.save_dir)).map_err(|e| Error::Io(e).context("letting the emulator write to its own folder"))?;
    let tok = low_integrity_token()?;
    let job = new_job(pl)?;
    let mut line = String::new();
    quote(&pl.program, &mut line);
    for a in &pl.args {
        line.push(' ');
        quote(a, &mut line);
    }
    let mut cmdline = wide(&line);
    let mut env: Vec<String> = base_env(pl, &[]).into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    env.extend(system_env(pl));
    env.extend(pl.env.iter().cloned());
    env.sort_by_key(|kv| kv.to_uppercase());
    let mut block: Vec<u16> = Vec::new();
    for kv in &env {
        block.extend(kv.encode_utf16());
        block.push(0);
    }
    block.push(0);
    let cwd = wide(Path::new(&pl.save_dir).join("home"));
    let program = wide(&pl.program);
    let nul = std::fs::File::open("NUL")?;
    let out = log.try_clone()?;
    let handles: [HANDLE; 3] = [nul.as_raw_handle(), out.as_raw_handle(), log.as_raw_handle()];
    for h in handles {
        // SAFETY: the handles are open files owned here; only the inherit flag changes.
        unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    }
    // SAFETY: the attribute list is sized by its own first call, filled with the three handles that may be
    // inherited, and freed after the process is made; every buffer outlives the calls that read it.
    let (process, pid) = unsafe {
        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list_buf = vec![0u8; size];
        let list = list_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        const HANDLE_LIST: usize = 0x0002_0002; // PROC_THREAD_ATTRIBUTE_HANDLE_LIST
        let only: [HANDLE; 3] = handles;
        if UpdateProcThreadAttribute(list, 0, HANDLE_LIST, only.as_ptr().cast(), size_of_val(&only), null_mut(), null()) == 0 {
            let e = std::io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            return Err(e.into());
        }
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = nul.as_raw_handle();
        si.StartupInfo.hStdOutput = out.as_raw_handle();
        si.StartupInfo.hStdError = log.as_raw_handle();
        si.lpAttributeList = list;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessAsUserW(
            tok.0,
            program.as_ptr(),
            cmdline.as_mut_ptr(),
            null(),
            null(),
            TRUE,
            CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW_FLAG_NONE | EXTENDED_STARTUPINFO_PRESENT | 0x0000_0400, // CREATE_UNICODE_ENVIRONMENT
            block.as_ptr().cast(),
            cwd.as_ptr(),
            (&raw const si.StartupInfo).cast_mut(),
            &mut pi,
        );
        let err = std::io::Error::last_os_error();
        DeleteProcThreadAttributeList(list);
        if ok == 0 {
            return Err(Error::Io(err).context("starting the emulator in its sandbox"));
        }
        CloseHandle(pi.hThread);
        (Owned(pi.hProcess), pi.dwProcessId)
    };
    drop((nul, out, log));
    // Put it in its job, then let it go.
    // SAFETY: the process and job handles are valid; resume is called on the process just made.
    unsafe {
        if AssignProcessToJobObject(job.0, process.0) == 0 {
            let e = std::io::Error::last_os_error();
            windows_sys::Win32::System::Threading::TerminateProcess(process.0, 1);
            return Err(Error::Io(e).context("boxing the emulator in"));
        }
        let status = nt_process(c"NtResumeProcess", process.0);
        if status != 0 {
            windows_sys::Win32::System::Threading::TerminateProcess(process.0, 1);
            return Err(Error::Message(format!("the emulator wouldn't start (NTSTATUS {status:#x})")));
        }
    }
    let boxed = Arc::new(BoxGuard { job });
    let wait = Box::pin(async move {
        tokio::task::spawn_blocking(move || {
            // SAFETY: the process handle stays owned by this closure until it ends.
            unsafe {
                if WaitForSingleObject(process.raw(), INFINITE) != WAIT_OBJECT_0 {
                    return -1;
                }
                let mut code = 0u32;
                if GetExitCodeProcess(process.raw(), &mut code) == 0 { -1 } else { code as i32 }
            }
        })
        .await
        .unwrap_or(-1)
    });
    Ok(Spawned { pid, wait, boxed })
}

const CREATE_NO_WINDOW_FLAG_NONE: u32 = 0;

/// Calls `NtSuspendProcess` or `NtResumeProcess` on a process.
unsafe fn nt_process(name: &std::ffi::CStr, process: HANDLE) -> i32 {
    // SAFETY: ntdll is always loaded; the function found takes one handle and returns an NTSTATUS.
    unsafe {
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        let Some(f) = GetProcAddress(ntdll, name.as_ptr().cast()) else { return -1 };
        let f: unsafe extern "system" fn(HANDLE) -> i32 = std::mem::transmute(f);
        f(process)
    }
}

/// The processes in the emulator's job: an emulator may hand its window to another.
fn job_pids(job: HANDLE) -> Vec<u32> {
    let mut buf = [0u64; 1 + 256];
    // SAFETY: the buffer is large and aligned enough for the list's header and 256 process ids.
    unsafe {
        if QueryInformationJobObject(job, JobObjectBasicProcessIdList, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, null_mut()) == 0 {
            return Vec::new();
        }
        let n = *(buf.as_ptr().cast::<u32>().add(1)) as usize;
        let ids = buf.as_ptr().cast::<usize>().add(1);
        (0..n.min(256)).map(|i| *ids.add(i) as u32).collect()
    }
}

pub(crate) fn suspend(_pid: u32, b: &BoxGuard, paused: bool) -> Result<(), Error> {
    for pid in job_pids(b.job.0) {
        // SAFETY: a process opened for suspend/resume is used and closed here.
        unsafe {
            let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            if h.is_null() {
                continue;
            }
            nt_process(if paused { c"NtSuspendProcess" } else { c"NtResumeProcess" }, h);
            CloseHandle(h);
        }
    }
    Ok(())
}

/// Asks the emulator's window to close, as its own close button would.
pub(crate) fn terminate(pid: u32, b: &BoxGuard) {
    let mut pids = job_pids(b.job.0);
    pids.push(pid);
    if let Some(w) = largest_window(&pids) {
        // SAFETY: posts a message to a window; a gone window is refused.
        unsafe { PostMessageW(w.hwnd.0, WM_CLOSE, 0, 0) };
    }
}

pub(crate) fn kill(_pid: u32, b: &BoxGuard) {
    b.close();
}

// ---------------------------------------------------------------- its window

/// The emulator's window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    hwnd: Hwnd,
}

#[derive(Clone, Copy, Debug)]
struct Hwnd(HWND);
// SAFETY: a window handle is a number the system looks up; it may be named from any thread.
unsafe impl Send for Hwnd {}
// SAFETY: as above.
unsafe impl Sync for Hwnd {}

struct Search {
    want: Vec<u32>,
    best: HWND,
    area: i64,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    // SAFETY: lparam is the Search on the caller's stack, alive for the whole enumeration.
    unsafe {
        let s = &mut *(lparam as *mut Search);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if !s.want.contains(&pid) || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut r = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let (w, h) = (i64::from(r.right - r.left), i64::from(r.bottom - r.top));
        if w >= 160 && h >= 120 && w * h > s.area {
            s.best = hwnd;
            s.area = w * h;
        }
    }
    1
}

fn largest_window(pids: &[u32]) -> Option<Window> {
    let mut s = Search { want: pids.to_vec(), best: null_mut(), area: 0 };
    // SAFETY: the callback only reads the Search passed here.
    unsafe { EnumWindows(Some(enum_cb), (&raw mut s) as LPARAM) };
    if s.best.is_null() { None } else { Some(Window { hwnd: Hwnd(s.best) }) }
}

/// Waits for the emulator's largest window, in it or in anything it started.
pub(crate) async fn find_window(pid: u32, b: &BoxGuard, wait: Duration) -> Result<Window, String> {
    let until = tokio::time::Instant::now() + wait;
    loop {
        let mut pids = job_pids(b.job.0);
        if !pids.contains(&pid) {
            pids.push(pid);
        }
        if let Some(w) = largest_window(&pids) {
            // Desktop Duplication captures the first screen: the window goes to its top left.
            // SAFETY: moves a window; no memory is involved.
            unsafe { SetWindowPos(w.hwnd.0, null_mut(), 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER) };
            return Ok(w);
        }
        if tokio::time::Instant::now() >= until {
            return Err("it opened no window".into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// The window's drawing area on the screen.
fn client_area(hwnd: HWND) -> (i32, i32, i32, i32) {
    // SAFETY: both structures are on this stack.
    unsafe {
        let mut r = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let mut p = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut p);
        (p.x, p.y, r.right - r.left, r.bottom - r.top)
    }
}

// ---------------------------------------------------------------- keys and the pointer

/// Extended keys need the flag that says so, or Windows takes the arrow keys for the keypad's.
fn extended_vk(vk: i32) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x6F) || vk == (0x0D | 0x100)
}

struct WinSink {
    win: Window,
    down: bool,
}

pub(crate) fn new_sink(_: u32, win: &Window, _: i64, _: i64) -> Option<Box<dyn Sink>> {
    Some(Box::new(WinSink { win: *win, down: false }))
}

fn key_input(vk: i32, scan: u32, up: bool) -> INPUT {
    let mut flags = 0;
    if scan != 0 {
        flags |= KEYEVENTF_SCANCODE;
    }
    if extended_vk(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: (vk & 0xFF) as u16, wScan: scan as u16, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

fn send(ins: &[INPUT]) -> Result<(), wittyplay_inputagent::Error> {
    if ins.is_empty() {
        return Ok(());
    }
    // SAFETY: the slice is valid INPUT structures of the size given.
    let n = unsafe { SendInput(ins.len() as u32, ins.as_ptr(), size_of::<INPUT>() as i32) };
    if n as usize != ins.len() {
        // SAFETY: reads the thread's last error.
        let e = unsafe { GetLastError() };
        return Err(wittyplay_inputagent::Error::Message(format!("Windows took {n} of {} key events: error {e}", ins.len())));
    }
    Ok(())
}

impl WinSink {
    fn front(&self) {
        // SAFETY: plain window calls.
        unsafe {
            if GetForegroundWindow() == self.win.hwnd.0 {
                return;
            }
            // Windows lets a program bring another to the front only just after input; a tap of Alt is input.
            let _ = send(&[key_input(i32::from(VK_MENU), 0, false), key_input(i32::from(VK_MENU), 0, true)]);
            SetForegroundWindow(self.win.hwnd.0);
        }
    }
}

impl Sink for WinSink {
    fn key(&mut self, name: &str, down: bool) -> Result<(), wittyplay_inputagent::Error> {
        let vk = wittyplay_emulators::inputmap::host_key("windows", name)
            .ok_or_else(|| wittyplay_inputagent::Error::Message(format!("no Windows key for {name:?}")))?;
        if down {
            self.front();
        }
        // SAFETY: a pure lookup.
        let scan = unsafe { MapVirtualKeyW((vk & 0xFF) as u32, MAPVK_VK_TO_VSC) };
        send(&[key_input(vk, scan, !down)])
    }

    fn pointer(&mut self, fx: f64, fy: f64, pressed: bool) -> Result<(), wittyplay_inputagent::Error> {
        let (x, y, w, h) = client_area(self.win.hwnd.0);
        // SAFETY: pure lookups.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if vw == 0 || vh == 0 {
            return Err(wittyplay_inputagent::Error::Message("no screen".into()));
        }
        let px = f64::from(x) + fx.clamp(0.0, 1.0) * f64::from(w) - f64::from(vx);
        let py = f64::from(y) + fy.clamp(0.0, 1.0) * f64::from(h) - f64::from(vy);
        let mut flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        match (pressed, self.down) {
            (true, false) => {
                self.front();
                flags |= MOUSEEVENTF_LEFTDOWN;
            }
            (false, true) => flags |= MOUSEEVENTF_LEFTUP,
            _ => {}
        }
        self.down = pressed;
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: (px * 65535.0 / f64::from(vw)) as i32,
                    dy: (py * 65535.0 / f64::from(vh)) as i32,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send(&[input])
    }
}

// ---------------------------------------------------------------- the picture and the sound

struct WinCapture {
    win: Window,
    w: i64,
    h: i64,
    fps: i64,
    stop: CancellationToken,
}

pub(crate) fn new_capture(win: &Window, w: i64, h: i64, fps: i64) -> Result<Box<dyn Capture>, CaptureError> {
    Ok(Box::new(WinCapture { win: *win, w, h, fps, stop: CancellationToken::new() }))
}

fn even(n: i32) -> i32 {
    n & !1
}

#[async_trait::async_trait]
impl Capture for WinCapture {
    fn inputs(&self) -> Vec<String> {
        let (x, y, w, h) = client_area(self.win.hwnd.0);
        let (x, y) = (x.max(0), y.max(0));
        let (w, h) = (even(w.max(2)), even(h.max(2)));
        let (cw, ch, fps) = (self.w, self.h, self.fps);
        let src = format!(
            "ddagrab=output_idx=0:draw_mouse=0:framerate={fps}:video_size={w}x{h}:offset_x={x}:offset_y={y},hwdownload,format=bgra,scale={cw}:{ch}:force_original_aspect_ratio=decrease,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2"
        );
        ["-f", "lavfi", "-i"]
            .iter()
            .map(|s| s.to_string())
            .chain([src])
            .chain(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:3"].iter().map(|s| s.to_string()))
            .collect()
    }

    async fn run(
        &self,
        cancel: CancellationToken,
        _video: Option<Box<dyn AsyncWrite + Send + Unpin>>,
        audio: Option<Box<dyn AsyncWrite + Send + Unpin>>,
    ) -> Result<(), String> {
        let Some(audio) = audio else { return Err("the capture needs the audio pipe".into()) };
        let cancel = {
            let c = cancel.child_token();
            let stop = self.stop.clone();
            let c2 = c.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = stop.cancelled() => c2.cancel(),
                    _ = c2.cancelled() => {}
                }
            });
            c
        };
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(pace_audio(cancel.clone(), rx, audio, 48000, 2));
        let c2 = cancel.clone();
        let r = tokio::task::spawn_blocking(move || loopback(&c2, &tx)).await.map_err(|e| e.to_string())?;
        if let Err(e) = r {
            // No sound: the picture still goes, with silence beside it.
            cancel.cancelled().await;
            return Err(e);
        }
        Ok(())
    }

    fn close(&self) {
        self.stop.cancel();
    }
}

/// The class and interface ids WASAPI is reached by.
static CLSID_MM_DEVICE_ENUMERATOR: GUID =
    GUID { data1: 0xBCDE0395, data2: 0xE52F, data3: 0x467C, data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E] };
static IID_IMM_DEVICE_ENUMERATOR: GUID =
    GUID { data1: 0xA95664D2, data2: 0x9614, data3: 0x4F35, data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6] };
static IID_IAUDIO_CLIENT: GUID =
    GUID { data1: 0x1CB9AD4C, data2: 0xDBFA, data3: 0x4C32, data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2] };
static IID_IAUDIO_CAPTURE_CLIENT: GUID =
    GUID { data1: 0xC8ADBD64, data2: 0xE71E, data3: 0x48A0, data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17] };

/// A COM object this thread holds, released when it goes.
struct Com(*mut c_void);

impl Com {
    /// Calls method `i` of the object's table, with the object as the first argument.
    unsafe fn call<const N: usize>(&self, i: usize, args: [usize; N]) -> i32 {
        // SAFETY: the object is a COM interface pointer; the table's entry `i` is a function taking the object and
        // N pointer-sized arguments (all the calls here are of that shape), returning an HRESULT.
        unsafe {
            let vtbl = *(self.0 as *const *const usize);
            let f = *vtbl.add(i);
            match N {
                0 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void) -> i32>(f)(self.0),
                1 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize) -> i32>(f)(self.0, args[0]),
                2 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize, usize) -> i32>(f)(self.0, args[0], args[1]),
                3 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize, usize, usize) -> i32>(f)(
                    self.0, args[0], args[1], args[2],
                ),
                4 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize, usize, usize, usize) -> i32>(f)(
                    self.0, args[0], args[1], args[2], args[3],
                ),
                5 => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize, usize, usize, usize, usize) -> i32>(f)(
                    self.0, args[0], args[1], args[2], args[3], args[4],
                ),
                _ => std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, usize, usize, usize, usize, usize, usize) -> i32>(
                    f,
                )(self.0, args[0], args[1], args[2], args[3], args[4], args[5]),
            }
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Release is method 2 of every COM interface.
            unsafe { self.call(2, []) };
        }
    }
}

fn failed(hr: i32) -> bool {
    hr < 0
}

/// Captures what the machine plays, through WASAPI's loopback on the default output, as 48 kHz stereo 16-bit
/// samples. It's the whole machine's sound: a server that plays nothing else is what this is for.
fn loopback(cancel: &CancellationToken, out: &mpsc::Sender<Vec<u8>>) -> Result<(), String> {
    // SAFETY: the COM calls below follow WASAPI's contract: each interface is used from this one thread, the
    // buffers it hands back are read before they are released, and every object made is released by a `Com`.
    unsafe {
        CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
        let (mut e, mut d, mut c, mut cap) = (null_mut::<c_void>(), null_mut::<c_void>(), null_mut::<c_void>(), null_mut::<c_void>());
        let hr = CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut e);
        let enumr = Com(e);
        if failed(hr) {
            return Err(format!("no audio devices ({hr:#x})"));
        }
        // GetDefaultAudioEndpoint(eRender, eConsole)
        let hr = enumr.call(4, [0, 0, (&raw mut d) as usize]);
        let dev = Com(d);
        if failed(hr) {
            return Err(format!("no sound output ({hr:#x})"));
        }
        // Activate(IAudioClient)
        let hr = dev.call(3, [(&raw const IID_IAUDIO_CLIENT) as usize, CLSCTX_ALL as usize, 0, (&raw mut c) as usize]);
        let client = Com(c);
        if failed(hr) {
            return Err(format!("the sound output wouldn't open ({hr:#x})"));
        }
        // GetMixFormat
        let mut wfx: *mut u8 = null_mut();
        let hr = client.call(8, [(&raw mut wfx) as usize]);
        if failed(hr) || wfx.is_null() {
            return Err(format!("the sound output has no format ({hr:#x})"));
        }
        let format = std::slice::from_raw_parts(wfx, 40); // WAVEFORMATEXTENSIBLE
        let tag = u16::from_le_bytes([format[0], format[1]]);
        let chans = usize::from(u16::from_le_bytes([format[2], format[3]]));
        let rate = u32::from_le_bytes([format[4], format[5], format[6], format[7]]) as usize;
        let bits = usize::from(u16::from_le_bytes([format[14], format[15]]));
        // IEEE float, or extensible with the float subformat.
        let is_float = tag == 3 || (tag == 0xFFFE && bits == 32 && format[24] == 3);
        // Initialize(shared, loopback, 200 ms, 0, format, 0)
        let hr = client.call(3, [0, 0x0002_0000, 2_000_000, 0, wfx as usize, 0]);
        CoTaskMemFree(wfx.cast());
        if failed(hr) {
            return Err(format!("the sound output wouldn't loop back ({hr:#x})"));
        }
        // GetService(IAudioCaptureClient)
        let hr = client.call(14, [(&raw const IID_IAUDIO_CAPTURE_CLIENT) as usize, (&raw mut cap) as usize]);
        let capt = Com(cap);
        if failed(hr) {
            return Err(format!("no capture from the sound output ({hr:#x})"));
        }
        if failed(client.call(10, [])) {
            return Err("the sound capture wouldn't start".into());
        }
        let mut resample = Resampler::new(rate, 48000);
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(10));
            loop {
                let mut next = 0u32;
                if failed(capt.call(5, [(&raw mut next) as usize])) || next == 0 {
                    break;
                }
                let (mut data, mut frames, mut flags) = (null_mut::<u8>(), 0u32, 0u32);
                if failed(capt.call(3, [(&raw mut data) as usize, (&raw mut frames) as usize, (&raw mut flags) as usize, 0, 0])) {
                    break;
                }
                let mut pcm: Vec<f64> = Vec::with_capacity(frames as usize * 2);
                for i in 0..frames as usize {
                    for ch in 0..2 {
                        if flags & 0x2 != 0 || data.is_null() || chans == 0 {
                            pcm.push(0.0);
                            continue;
                        }
                        let at = data.add((i * chans + ch.min(chans - 1)) * bits / 8);
                        pcm.push(match (is_float, bits) {
                            (true, 32) => f64::from(at.cast::<f32>().read_unaligned()),
                            (_, 16) => f64::from(at.cast::<i16>().read_unaligned()) / 32768.0,
                            (_, 32) => f64::from(at.cast::<i32>().read_unaligned()) / 2147483648.0,
                            _ => 0.0,
                        });
                    }
                }
                capt.call(4, [frames as usize]); // ReleaseBuffer
                let _ = out.try_send(resample.s16(&pcm));
            }
        }
        client.call(11, []); // Stop
    }
    Ok(())
}

/// Turns stereo samples at one rate into 48 kHz signed 16-bit, by linear steps: a machine's sound output is nearly
/// always 48 kHz already, or 44.1.
struct Resampler {
    step: f64,
    pos: f64,
    last_l: f64,
    last_r: f64,
}

impl Resampler {
    fn new(from: usize, to: usize) -> Self {
        let from = if from == 0 { to } else { from };
        Resampler { step: from as f64 / to as f64, pos: 0.0, last_l: 0.0, last_r: 0.0 }
    }

    fn s16(&mut self, pcm: &[f64]) -> Vec<u8> {
        let n = pcm.len() / 2;
        let mut out = Vec::new();
        let put = |out: &mut Vec<u8>, v: f64| out.extend_from_slice(&((v * 32767.0).clamp(-32768.0, 32767.0) as i16).to_le_bytes());
        while self.pos < n as f64 {
            let i = self.pos as usize;
            let f = self.pos - i as f64;
            let (l0, r0) = if i > 0 { (pcm[(i - 1) * 2], pcm[(i - 1) * 2 + 1]) } else { (self.last_l, self.last_r) };
            let (l1, r1) = (pcm[i * 2], pcm[i * 2 + 1]);
            put(&mut out, l0 + (l1 - l0) * f);
            put(&mut out, r0 + (r1 - r0) * f);
            self.pos += self.step;
        }
        self.pos -= n as f64;
        if n > 0 {
            self.last_l = pcm[(n - 1) * 2];
            self.last_r = pcm[(n - 1) * 2 + 1];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_for_the_command_line() {
        let q = |s: &str| {
            let mut o = String::new();
            quote(s, &mut o);
            o
        };
        assert_eq!(q("plain"), "plain");
        assert_eq!(q("with space"), "\"with space\"");
        assert_eq!(q(""), "\"\"");
        assert_eq!(q("a\"b"), "\"a\\\"b\"");
        assert_eq!(q("dir with space\\"), "\"dir with space\\\\\"");
    }

    #[test]
    fn the_resampler_keeps_48k_as_it_is_and_steps_44k() {
        let mut r = Resampler::new(48000, 48000);
        assert_eq!(r.s16(&[0.5, -0.5, 0.25, -0.25]).len(), 8);
        let mut r = Resampler::new(44100, 48000);
        let n = r.s16(&vec![0.1; 441 * 2]).len() / 4;
        assert!((479..=481).contains(&n), "{n} frames out of 441");
    }

    #[test]
    fn extended_keys_are_flagged() {
        assert!(extended_vk(0x25) && extended_vk(0x2E) && !extended_vk(0x41));
    }
}
