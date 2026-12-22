// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The worker process, and the ends of the pipe to it.
//!
//! The worker is this same program, started again with [`WORKER_ARG`]. A program that can ask for
//! one calls [`worker_main`] first thing in `main`, and then can also be one. It boxes itself in the
//! way the game runner does (no network, no starting programs, writing only to the one folder,
//! memory limited), and reads archives there. The server only ever sees the lines it prints, and
//! treats those as untrusted too.
//!
//! The lines are JSON, one to a line. A listing worker answers each [`ListRequest`] with a
//! [`ListReply`], for as many archives as it's asked about. An unpacking worker takes one
//! [`UnpackRequest`], answers with progress lines and then one finishing line, and stops.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use wittyplay_hostsandbox::Limits;

use crate::error::{ERR_DAMAGED, ERR_UNAVAILABLE, Error, Result};
use crate::list::{Listing, list_file};
use crate::peek::{PEEK_SIZE, peek_file};
use crate::plan::Want;
use crate::unpack::{Written, unpack_file};

/// The argument that makes a program the worker: `<program> --wms-archive-worker list`, or
/// `<program> --wms-archive-worker unpack <folder>`.
pub const WORKER_ARG: &str = "--wms-archive-worker";

const MODE_LIST: &str = "list";
const MODE_UNPACK: &str = "unpack";
/// Enough for a 7z made with the largest settings people use.
const WORKER_MEMORY_MB: i64 = 4096;
/// Per archive: a header read takes milliseconds, even on a slow disk.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_LINE: usize = 32 << 20;

/// How much of a compressed tar a scan reads through.
pub const SCAN_BUDGET: i64 = 64 << 20;

/// What a listing worker is asked.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ListRequest {
    pub(crate) path: String,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub(crate) budget: i64,
    /// When set, asks for the first `bytes` of this one file instead of a listing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) peek: String,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub(crate) bytes: usize,
}

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}
fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

mod b64 {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn ser<S: Serializer>(v: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(b) => s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(b)),
            None => s.serialize_none(),
        }
    }

    pub(super) fn de<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        let o: Option<String> = Option::deserialize(d)?;
        match o {
            None => Ok(None),
            Some(s) => base64::engine::general_purpose::STANDARD.decode(s).map(Some).map_err(serde::de::Error::custom),
        }
    }
}

/// What a listing worker answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ListReply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) listing: Option<Listing>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "b64::ser", deserialize_with = "b64::de")]
    pub(crate) head: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) peeked: bool,
    /// The worker's first line, sent once it has set itself up and is waiting for a request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) ready: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) code: String,
}

/// What an unpacking worker is asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct UnpackRequest {
    pub(crate) path: String,
    pub(crate) dst: String,
    pub(crate) want: Vec<Want>,
    pub(crate) limit: i64,
}

/// What an unpacking worker answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct UnpackReply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) done: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) finish: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) written: Vec<Written>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) code: String,
}

// ---------------------------------------------------------------------------------- the worker

/// Runs this process as the archive worker if it was started as one, and never returns then. In
/// any other process it returns at once. Call it first thing in `main` of every program that
/// can ask for a worker (the server's module, the tray app, the runner, and the test helper
/// `wittyplay-archive-worker`).
pub fn worker_main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if (args.len() == 3 || args.len() == 4) && args[1] == WORKER_ARG {
        std::process::exit(run_worker(&args[2..]));
    }
}

/// The first walls of a worker. It reads nothing hostile unless every one of them is up.
fn confine(limits: &Limits) -> bool {
    if wittyplay_hostsandbox::confine(limits).is_err() {
        return false;
    }
    // Windows: a job with the memory limit and no child processes.
    #[cfg(windows)]
    if wittyplay_hostsandbox::confine_worker(limits).is_err() {
        return false;
    }
    true
}

fn run_worker(args: &[OsString]) -> i32 {
    // A panic is reported as damage by the code that caught it; its message names the hostile file.
    std::panic::set_hook(Box::new(|_| {}));
    let mode = args[0].to_string_lossy().into_owned();
    match mode.as_str() {
        MODE_LIST if args.len() == 1 => {
            // No folder: it writes nothing at all.
            let limits = Limits { memory_mb: WORKER_MEMORY_MB, ..Limits::default() };
            if !confine(&limits) {
                return 1;
            }
            let Ok(out) = wittyplay_hostsandbox::claim_stdout() else { return 1 };
            if wittyplay_hostsandbox::apply(&limits).is_err() {
                return 1;
            }
            let mut out = out;
            if send(&mut out, &ListReply { ready: true, ..ListReply::default() }).is_err() {
                return 1;
            }
            let mut stdin = BufReader::with_capacity(1 << 16, std::io::stdin());
            loop {
                let mut line = String::new();
                match stdin.read_line(&mut line) {
                    Ok(0) | Err(_) => return 0,
                    Ok(_) => {}
                }
                let Ok(req) = serde_json::from_str::<ListRequest>(&line) else { return 1 };
                let reply = if !req.peek.is_empty() {
                    match peek_file(Path::new(&req.path), &req.peek, req.bytes.min(PEEK_SIZE)) {
                        Ok(head) => ListReply { head: Some(head), peeked: true, ..ListReply::default() },
                        Err(e) => ListReply { code: code_for(&e), ..ListReply::default() },
                    }
                } else {
                    match list_file(Path::new(&req.path), req.budget) {
                        Ok(l) => ListReply { listing: Some(l), ..ListReply::default() },
                        Err(e) => ListReply { code: code_for(&e), ..ListReply::default() },
                    }
                };
                if send(&mut out, &reply).is_err() {
                    return 1;
                }
            }
        }
        MODE_UNPACK if args.len() == 2 => {
            let dst = PathBuf::from(&args[1]);
            let limits = Limits { save_dir: dst.clone(), memory_mb: WORKER_MEMORY_MB, ..Limits::default() };
            if !confine(&limits) {
                return 1;
            }
            let Ok(out) = wittyplay_hostsandbox::claim_stdout() else { return 1 };
            let mut stdin = BufReader::with_capacity(1 << 16, std::io::stdin());
            let mut line = String::new();
            if !matches!(stdin.read_line(&mut line), Ok(n) if n > 0) {
                return 1;
            }
            let Ok(req) = serde_json::from_str::<UnpackRequest>(&line) else { return 1 };
            if Path::new(&req.dst) != dst {
                return 1;
            }
            if wittyplay_hostsandbox::apply(&limits).is_err() {
                return 1;
            }
            // The server keeps this pipe open: its end means nobody is waiting any more, on the
            // platforms with no other way to say so.
            // Once the answer is sent, the pipe closing is the parent being done with it, not a
            // reason to stop.
            let answered = Arc::new(AtomicBool::new(false));
            let watcher_answered = answered.clone();
            std::thread::spawn(move || {
                let mut sink = [0u8; 256];
                loop {
                    match stdin.read(&mut sink) {
                        Ok(n) if n > 0 => {}
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        _ => break,
                    }
                }
                if !watcher_answered.load(Ordering::SeqCst) {
                    std::process::exit(1);
                }
            });
            let out = Arc::new(Mutex::new(out));
            let progress_out = out.clone();
            let progress: Box<dyn Fn(i64) + Send + Sync> = Box::new(move |n| {
                let mut o = progress_out.lock().unwrap_or_else(|e| e.into_inner());
                let _ = send(&mut *o, &UnpackReply { done: Some(n), ..UnpackReply::default() });
            });
            let result = unpack_file(Path::new(&req.path), Path::new(&req.dst), &req.want, req.limit, Some(progress));
            answered.store(true, Ordering::SeqCst);
            let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Err(e) => {
                    let _ = send(&mut *o, &UnpackReply { code: code_for(&e), ..UnpackReply::default() });
                    1
                }
                Ok(written) => {
                    let _ = send(&mut *o, &UnpackReply { finish: true, written, ..UnpackReply::default() });
                    0
                }
            }
        }
        _ => 2,
    }
}

fn send<T: Serialize>(out: &mut impl Write, v: &T) -> std::io::Result<()> {
    let mut b = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    b.push(b'\n');
    out.write_all(&b)?;
    out.flush()
}

fn code_for(e: &Error) -> String {
    let c = e.code();
    if c.is_empty() { ERR_UNAVAILABLE.code.to_string() } else { c.to_string() }
}

// ---------------------------------------------------------------------------- starting a worker

static PROGRAM: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

/// Makes a program other than the current one the worker. The program has to call
/// [`worker_main`] first thing. The default is this program, which needs nothing set; this is for
/// a program that can't call [`worker_main`] itself (a test harness, a host that is not a
/// WittyPlay program) and uses the `wittyplay-archive-worker` binary beside the crate instead.
pub fn set_worker_program(path: impl Into<PathBuf>) {
    *PROGRAM.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()) = Some(path.into());
}

fn worker_program() -> std::io::Result<PathBuf> {
    if let Some(p) = PROGRAM.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(p);
    }
    std::env::current_exe()
}

/// The command that starts a worker. It gets nothing from this process's environment: a hostile
/// archive has nothing to read there.
fn worker_command(mode: &str, dst: Option<&Path>) -> std::io::Result<Command> {
    let mut cmd = Command::new(worker_program()?);
    cmd.arg(WORKER_ARG).arg(mode);
    if let Some(d) = dst {
        cmd.arg(d);
    }
    cmd.env_clear();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window, and a lower priority: the server is still serving.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    Ok(cmd)
}

// -------------------------------------------------------------------------------- the Lister

/// Reads archive headers one after another through one worker, so a scan of thousands costs one
/// process and not thousands. A crash or a hang costs only the archive that caused it: that one is
/// reported as damaged, and the next gets a new worker. Not for use by several threads at once.
pub struct Lister {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Option<mpsc::Receiver<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
    timeout: Duration,
}

impl Default for Lister {
    fn default() -> Self {
        Self::new()
    }
}

impl Lister {
    /// Starts nothing until the first archive.
    pub fn new() -> Self {
        Lister { child: None, stdin: None, lines: None, reader: None, timeout: LIST_TIMEOUT }
    }

    /// How long to wait for the answer for one archive; the default is 60 seconds.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Changes how long to wait for the answer for each archive from now on.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    fn start(&mut self) -> std::io::Result<()> {
        let mut child = worker_command(MODE_LIST, None)?.spawn()?;
        let stdin = child.stdin.take();
        let out = child.stdout.take();
        let (Some(stdin), Some(out)) = (stdin, out) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("no pipes"));
        };
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let reader = std::thread::spawn(move || {
            let mut r = BufReader::with_capacity(1 << 16, out);
            loop {
                let mut line = Vec::new();
                match (&mut r).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                if line.len() > MAX_LINE {
                    return;
                }
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        // The wait for an answer is for reading an archive, not for the process to start: that
        // takes however long the machine needs, a worker at a lower priority on a busy Windows PC
        // included. A worker that dies while starting ends the wait.
        let ready = rx.recv().ok().and_then(|l| serde_json::from_slice::<ListReply>(&l).ok()).is_some_and(|r| r.ready);
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.lines = Some(rx);
        self.reader = Some(reader);
        if !ready {
            self.kill();
            return Err(std::io::Error::other("the worker did not start"));
        }
        Ok(())
    }

    /// Ends the worker.
    pub fn close(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        self.stdin = None; // the worker reads to its end and stops
        if let Some(rx) = self.lines.take() {
            // Wait may only run once the output has been read to its end.
            loop {
                match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(_) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        let _ = child.kill();
                        break;
                    }
                }
            }
        }
        let _ = child.wait();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }

    /// For a worker that's stopped answering, or has already died.
    fn kill(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        let _ = child.kill();
        self.stdin = None;
        self.lines = None;
        let _ = child.wait();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }

    /// Reads one archive's headers. `budget` is as for [`SCAN_BUDGET`]; 0 reads everything.
    pub fn list(&mut self, path: &Path, budget: i64) -> Result<Listing> {
        if self.child.is_none() && self.start().is_err() {
            return Err(Error::Archive(ERR_UNAVAILABLE));
        }
        let r = self.exchange(&ListRequest { path: path.to_string_lossy().into_owned(), budget, ..ListRequest::default() })?;
        let Some(l) = r.listing else { return Err(Error::Archive(ERR_DAMAGED)) };
        l.check()?;
        Ok(l)
    }

    /// Reads the start of one file in an archive (up to [`PEEK_SIZE`] bytes). A worker that hangs
    /// on it is killed, and the file counts as not read.
    pub fn peek(&mut self, path: &Path, name: &str) -> Result<Vec<u8>> {
        if self.child.is_none() && self.start().is_err() {
            return Err(Error::Archive(ERR_UNAVAILABLE));
        }
        let req =
            ListRequest { path: path.to_string_lossy().into_owned(), peek: name.to_string(), bytes: PEEK_SIZE, ..ListRequest::default() };
        let r = self.exchange(&req)?;
        if !r.peeked {
            return Err(Error::Archive(ERR_DAMAGED));
        }
        // What comes back is untrusted like everything from the worker, so it's cut to what was
        // asked for.
        let mut head = r.head.unwrap_or_default();
        head.truncate(req.bytes);
        Ok(head)
    }

    /// Sends one request and waits for its answer.
    fn exchange(&mut self, req: &ListRequest) -> Result<ListReply> {
        let mut b = serde_json::to_vec(req).map_err(|_| Error::Archive(ERR_DAMAGED))?;
        b.push(b'\n');
        let wrote = match self.stdin.as_mut() {
            Some(s) => s.write_all(&b).and_then(|()| s.flush()).is_ok(),
            None => false,
        };
        if !wrote {
            self.kill();
            return Err(Error::WorkerGone);
        }
        let got = match self.lines.as_ref() {
            Some(rx) => rx.recv_timeout(self.timeout),
            None => Err(RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(line) => match serde_json::from_slice::<ListReply>(&line) {
                Ok(r) if r.code.is_empty() => Ok(r),
                Ok(r) => Err(Error::from_code(&r.code)),
                Err(_) => {
                    self.kill();
                    Err(Error::WorkerGone)
                }
            },
            // It died on this archive, or stopped answering.
            Err(_) => {
                self.kill();
                Err(Error::WorkerGone)
            }
        }
    }
}

impl Drop for Lister {
    fn drop(&mut self) {
        self.close();
    }
}

/// Reads one archive's headers, all of them, in a worker of its own.
pub fn list(path: &Path) -> Result<Listing> {
    let mut l = Lister::new().with_timeout(Duration::from_secs(600)); // a whole .tar.gz, on the slowest hardware
    let r = l.list(path, 0);
    l.close();
    r
}

// -------------------------------------------------------------------------------- unpacking

/// Takes these files out of an archive into a folder, in a worker of its own, writing no more than
/// `limit` bytes.
pub async fn unpack(cancel: &CancellationToken, path: &Path, dst: &Path, want: &[Want], limit: i64) -> Result<Vec<Written>> {
    if want.is_empty() {
        return Ok(Vec::new());
    }
    unpack_in(
        cancel,
        UnpackRequest { path: path.to_string_lossy().into_owned(), dst: dst.to_string_lossy().into_owned(), want: want.to_vec(), limit },
        None,
    )
    .await
}

/// Runs one unpack in a worker. Cancelling `cancel` kills it.
pub(crate) async fn unpack_in(
    cancel: &CancellationToken,
    req: UnpackRequest,
    progress: Option<&(dyn Fn(i64) + Send + Sync)>,
) -> Result<Vec<Written>> {
    let unavailable = || Error::Archive(ERR_UNAVAILABLE);
    let mut cmd = tokio::process::Command::from(worker_command(MODE_UNPACK, Some(Path::new(&req.dst))).map_err(|_| unavailable())?);
    cmd.kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|_| unavailable())?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        return Err(unavailable());
    };
    let mut b = serde_json::to_vec(&req).map_err(|_| Error::Archive(ERR_DAMAGED))?;
    b.push(b'\n');
    if stdin.write_all(&b).await.is_err() || stdin.flush().await.is_err() {
        let _ = child.kill().await;
        return Err(Error::Archive(ERR_DAMAGED));
    }
    let mut written = Vec::new();
    let mut finished = false;
    let mut code = String::new();
    let mut r = tokio::io::BufReader::with_capacity(1 << 16, stdout);
    loop {
        let mut line = Vec::new();
        let mut limited = (&mut r).take(MAX_LINE as u64 + 1);
        let read = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(Error::Cancelled);
            }
            n = limited.read_until(b'\n', &mut line) => n,
        };
        match read {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.len() > MAX_LINE {
            break;
        }
        let Ok(reply) = serde_json::from_slice::<UnpackReply>(&line) else { continue };
        if let Some(n) = reply.done {
            if let Some(p) = progress {
                p(n);
            }
        } else if !reply.code.is_empty() {
            code = reply.code;
        } else if reply.finish {
            finished = true;
            written = reply.written;
        }
    }
    drop(stdin);
    let status = child.wait().await;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if !code.is_empty() {
        return Err(Error::from_code(&code));
    }
    if !finished || !matches!(status, Ok(s) if s.success()) {
        // It died, most likely asking for more memory than it may have.
        return Err(Error::Archive(ERR_DAMAGED));
    }
    Ok(written)
}
