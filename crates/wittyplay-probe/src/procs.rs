// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a process uses: its memory, its open files, the processor time it has had, and whether it is
//! still there. No system call is made from this program (unsafe code is denied): Linux is read
//! from `/proc`, macOS and FreeBSD from `ps`, and Windows from PowerShell and `tasklist`. The text
//! each one gives is read by the functions at the top, which don't touch the system.

use std::process::Command;

/// The resident memory in kilobytes from a `/proc/<pid>/status`.
pub fn parse_status_kb(status: &str, key: &str) -> Option<f64> {
    let line = status.lines().find(|l| l.starts_with(key))?;
    line[key.len()..].split_whitespace().next()?.parse().ok()
}

/// The processor time in seconds, user and kernel together, from a `/proc/<pid>/stat`. The name in
/// brackets may hold spaces, so the fields are counted from the bracket that ends it. The unit is
/// USER_HZ, 100 on every Linux there is.
pub fn parse_proc_stat_cpu(stat: &str) -> Option<f64> {
    let after = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = after.split_whitespace().collect();
    if f.len() < 13 {
        return None;
    }
    let user: f64 = f[11].parse().ok()?;
    let kernel: f64 = f[12].parse().ok()?;
    Some((user + kernel) / 100.0)
}

/// The state letter from a `/proc/<pid>/stat`: `Z` is a process that has ended and not been
/// collected.
pub fn parse_stat_state(stat: &str) -> Option<char> {
    stat[stat.rfind(')')? + 1..].split_whitespace().next()?.chars().next()
}

/// The first line of `/proc/stat`: the whole machine's idle and total processor time so far, in
/// ticks. Idle counts what is waiting for input and output too.
pub fn parse_sys_stat(stat: &str) -> (f64, f64) {
    let line = stat.lines().next().unwrap_or("");
    let (mut idle, mut total) = (0.0, 0.0);
    for (i, v) in line.split_whitespace().skip(1).enumerate() {
        let n: f64 = v.parse().unwrap_or(0.0);
        total += n;
        if i == 3 || i == 4 {
            idle += n;
        }
    }
    (idle, total)
}

/// The first number of `/proc/loadavg`.
pub fn parse_loadavg(text: &str) -> f64 {
    text.split(' ').next().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

/// The processor time `ps -o time=` gives, as `[[days-]hours:]minutes:seconds[.fraction]`, in seconds.
pub fn parse_ps_time(text: &str) -> f64 {
    let t = text.trim();
    let (days, clock) = match t.split_once('-') {
        Some((d, rest)) => (d.parse::<f64>().unwrap_or(0.0), rest),
        None => (0.0, t),
    };
    let mut secs = 0.0;
    for part in clock.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().unwrap_or(0.0);
    }
    days * 86400.0 + secs
}

/// What the PowerShell line makes: the processor time in seconds, the memory in megabytes, and the
/// handles, separated by spaces.
pub fn parse_powershell(text: &str) -> Option<(f64, f64, usize)> {
    let mut f = text.split_whitespace();
    let cpu: f64 = f.next()?.parse().ok()?;
    let bytes: f64 = f.next()?.parse().ok()?;
    let handles: usize = f.next()?.parse().ok()?;
    Some((cpu, bytes / (1024.0 * 1024.0), handles))
}

/// Says whether `tasklist /FO CSV /NH` lists this process: a line whose second column is its id.
pub fn parse_tasklist(text: &str, pid: u32) -> bool {
    text.lines().any(|l| l.split("\",\"").nth(1).is_some_and(|c| c.trim_matches('"') == pid.to_string()))
}

/// What a program prints, when it runs and succeeds.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The processor time in seconds, the memory in megabytes and the handles of a Windows process.
fn windows_info(pid: u32) -> Option<(f64, f64, usize)> {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction Stop; $c = [cultureinfo]::InvariantCulture; \
         $p.TotalProcessorTime.TotalSeconds.ToString($c) + ' ' + $p.PrivateMemorySize64 + ' ' + $p.HandleCount"
    );
    parse_powershell(&run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])?)
}

/// Says how much memory a process holds, in megabytes, and how many files or handles it has open.
/// macOS and FreeBSD have no `/proc` to count open files from, so the count is 0 there.
pub fn proc_info(pid: u32) -> (f64, usize) {
    if pid == 0 {
        return (0.0, 0);
    }
    if cfg!(target_os = "linux") {
        let mb =
            std::fs::read_to_string(format!("/proc/{pid}/status")).ok().and_then(|s| parse_status_kb(&s, "VmRSS:")).unwrap_or(0.0) / 1024.0;
        let handles = std::fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, |d| d.count());
        return (mb, handles);
    }
    if cfg!(windows) {
        return windows_info(pid).map_or((0.0, 0), |(_, mb, handles)| (mb, handles));
    }
    let kb = run("ps", &["-o", "rss=", "-p", &pid.to_string()]).and_then(|o| o.trim().parse::<f64>().ok()).unwrap_or(0.0);
    (kb / 1024.0, 0)
}

/// How many threads a process has; 0 where that isn't read (only Linux has it).
pub fn threads(pid: u32) -> usize {
    if !cfg!(target_os = "linux") || pid == 0 {
        return 0;
    }
    std::fs::read_to_string(format!("/proc/{pid}/status")).ok().and_then(|s| parse_status_kb(&s, "Threads:")).map_or(0, |n| n as usize)
}

/// The processor time a process has used, in seconds, user and kernel together.
pub fn proc_cpu(pid: u32) -> f64 {
    if pid == 0 {
        return 0.0;
    }
    if cfg!(target_os = "linux") {
        return std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_proc_stat_cpu(&s)).unwrap_or(0.0);
    }
    if cfg!(windows) {
        return windows_info(pid).map_or(0.0, |(cpu, _, _)| cpu);
    }
    run("ps", &["-o", "time=", "-p", &pid.to_string()]).map_or(0.0, |o| parse_ps_time(&o))
}

/// The whole machine's idle and total processor time so far, in ticks. Only Linux has it: elsewhere
/// the answer is nothing, and the machine's load isn't measured.
pub fn sys_times() -> (f64, f64) {
    if !cfg!(target_os = "linux") {
        return (0.0, 0.0);
    }
    std::fs::read_to_string("/proc/stat").map_or((0.0, 0.0), |s| parse_sys_stat(&s))
}

/// How busy the machine has been over the last minute, where it says; 0 where it doesn't.
pub fn load_average() -> f64 {
    if !cfg!(target_os = "linux") {
        return 0.0;
    }
    std::fs::read_to_string("/proc/loadavg").map_or(0.0, |s| parse_loadavg(&s))
}

/// Says whether a process is still there, and not just waiting to be collected.
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if cfg!(target_os = "linux") {
        return std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_stat_state(&s)).is_some_and(|c| c != 'Z');
    }
    if cfg!(windows) {
        return run("tasklist", &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).is_some_and(|o| parse_tasklist(&o, pid));
    }
    run("ps", &["-o", "stat=", "-p", &pid.to_string()]).is_some_and(|o| {
        let t = o.trim();
        !t.is_empty() && !t.starts_with('Z')
    })
}

/// Ends a process, and the group it leads on Unix.
pub fn kill(pid: u32) {
    wittyplay_stream::runner::kill_runner(pid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_and_threads_come_from_the_status_file() {
        let s = "Name:\tgame\nVmPeak:\t  900000 kB\nVmRSS:\t  204800 kB\nThreads:\t12\n";
        assert_eq!(parse_status_kb(s, "VmRSS:"), Some(204800.0));
        assert_eq!(parse_status_kb(s, "Threads:"), Some(12.0));
        assert_eq!(parse_status_kb(s, "VmSwap:"), None);
        assert_eq!(parse_status_kb("VmRSS:\tmany kB\n", "VmRSS:"), None);
    }

    #[test]
    fn processor_time_is_read_past_a_name_with_spaces_and_brackets() {
        // pid (name) state ppid ... utime at the 14th field overall, stime the 15th.
        let stat = "4242 (my (odd) game) S 1 4242 4242 0 -1 4194304 100 0 0 0 750 250 0 0 20 0 8 0 12345 1000000 500 18446744073709551615";
        assert_eq!(parse_proc_stat_cpu(stat), Some(10.0));
        assert_eq!(parse_stat_state(stat), Some('S'));
        assert_eq!(parse_stat_state("9 (x) Z 1"), Some('Z'));
        assert_eq!(parse_proc_stat_cpu("9 (x) S 1 2"), None);
        assert_eq!(parse_proc_stat_cpu("no brackets"), None);
    }

    #[test]
    fn the_machines_time_counts_idle_and_waiting_as_idle() {
        let stat = "cpu  100 20 50 800 30 0 0 0 0 0\ncpu0 1 2 3 4 5\n";
        let (idle, total) = parse_sys_stat(stat);
        assert_eq!(idle, 830.0);
        assert_eq!(total, 1000.0);
        assert_eq!(parse_sys_stat(""), (0.0, 0.0));
    }

    #[test]
    fn the_load_average_is_the_first_number() {
        assert_eq!(parse_loadavg("1.25 0.80 0.50 2/300 12345\n"), 1.25);
        assert_eq!(parse_loadavg(""), 0.0);
    }

    #[test]
    fn ps_time_is_read_in_each_form_it_comes_in() {
        assert_eq!(parse_ps_time(" 0:01.50\n"), 1.5);
        assert_eq!(parse_ps_time("12:34.00"), 754.0);
        assert_eq!(parse_ps_time("1:02:03"), 3723.0);
        assert_eq!(parse_ps_time("2-01:00:00"), 2.0 * 86400.0 + 3600.0);
        assert_eq!(parse_ps_time(""), 0.0);
    }

    #[test]
    fn what_powershell_says_is_read_in_megabytes() {
        assert_eq!(parse_powershell("12.5 104857600 321\r\n"), Some((12.5, 100.0, 321)));
        assert_eq!(parse_powershell("12.5 104857600"), None);
        assert_eq!(parse_powershell("error text"), None);
    }

    #[test]
    fn tasklist_names_the_process_in_its_second_column() {
        let out = "\"game.exe\",\"4242\",\"Console\",\"1\",\"120,000 K\"\r\n";
        assert!(parse_tasklist(out, 4242));
        assert!(!parse_tasklist(out, 42));
        assert!(!parse_tasklist("INFO: No tasks are running which match the specified criteria.\r\n", 4242));
    }

    #[test]
    fn nothing_is_known_of_no_process() {
        assert_eq!(proc_info(0), (0.0, 0));
        assert_eq!(proc_cpu(0), 0.0);
        assert!(!alive(0));
        assert_eq!(threads(0), 0);
    }

    #[test]
    fn this_program_is_alive_and_holds_memory() {
        let me = std::process::id();
        assert!(alive(me));
        if cfg!(target_os = "linux") {
            let (mb, handles) = proc_info(me);
            assert!(mb > 0.0 && handles > 0);
            assert!(threads(me) >= 1);
            let (idle, total) = sys_times();
            assert!(total > idle && idle > 0.0);
        }
    }
}
