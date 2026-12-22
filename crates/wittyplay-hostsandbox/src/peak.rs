// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a running process has used, for the check tool. It reads the numbers the system keeps, and
//! says 0 where a system keeps none.

/// What a process has used so far.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    /// The most memory it has held, in MB. On Linux the resident peak; on Windows the committed
    /// peak. 0 where the system does not say.
    pub peak_mb: f64,
    /// The processor time it has used, user and system, in seconds. 0 where the system does not say.
    pub cpu_seconds: f64,
}

/// Reads what a running process has used. A process that has gone, or that may not be asked, gives
/// zeros.
pub fn usage(pid: u32) -> Usage {
    imp::usage(pid)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Usage;

    /// Clock ticks a second, which `/proc` counts processor time in; 100 on every Linux system
    /// that matters.
    const TICKS: f64 = 100.0;

    pub(super) fn usage(pid: u32) -> Usage {
        let mut u = Usage::default();
        if let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/status"))
            && let Some(v) = text.lines().find_map(|l| l.strip_prefix("VmHWM:"))
        {
            let kb: f64 = v.trim().trim_end_matches("kB").trim().parse().unwrap_or(0.0);
            u.peak_mb = kb / 1024.0;
        }
        if let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some((_, rest)) = text.rsplit_once(')')
        {
            // After the command's name come the state (field 3) and so on; user and system time
            // are fields 14 and 15.
            let f: Vec<&str> = rest.split_whitespace().collect();
            let tick = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            u.cpu_seconds = (tick(11) + tick(12)) / TICKS;
        }
        u
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod imp {
    use super::Usage;

    /// Reads `[[dd-]hh:]mm:ss[.ss]`, as `ps` writes processor time.
    fn parse_time(s: &str) -> f64 {
        let s = s.trim();
        let (days, rest) = match s.split_once('-') {
            Some((d, r)) => (d.parse::<f64>().unwrap_or(0.0), r),
            None => (0.0, s),
        };
        let secs = rest.split(':').fold(0.0, |acc, part| acc * 60.0 + part.parse::<f64>().unwrap_or(0.0));
        days * 86400.0 + secs
    }

    pub(super) fn usage(pid: u32) -> Usage {
        let mut u = Usage::default();
        if let Ok(out) = std::process::Command::new("ps").args(["-o", "cputime=", "-p", &pid.to_string()]).output()
            && out.status.success()
        {
            u.cpu_seconds = parse_time(&String::from_utf8_lossy(&out.stdout));
        }
        u
    }
}

#[cfg(windows)]
mod imp {
    use super::Usage;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    fn seconds(t: &FILETIME) -> f64 {
        // 100-nanosecond ticks.
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
    }

    pub(super) fn usage(pid: u32) -> Usage {
        let mut u = Usage::default();
        // SAFETY: OpenProcess takes plain values; the handle is closed below.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return u;
        }
        // SAFETY: the structure is plain data, and all zero is a valid "nothing counted".
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        m.cb = cb;
        // SAFETY: h is a process handle with query access; m is a valid structure of the size given.
        if unsafe { GetProcessMemoryInfo(h, &mut m, cb) } != 0 {
            u.peak_mb = m.PeakPagefileUsage as f64 / (1u64 << 20) as f64;
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: h is a process handle with query access; the four structures are valid and writable.
        if unsafe { GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) } != 0 {
            u.cpu_seconds = seconds(&kernel) + seconds(&user);
        }
        // SAFETY: h was opened above and is closed once.
        unsafe { CloseHandle(h) };
        u
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::Usage;

    pub(super) fn usage(_pid: u32) -> Usage {
        Usage::default()
    }
}
