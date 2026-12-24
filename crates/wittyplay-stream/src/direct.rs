// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! For tests and the developer tools only (the `direct` feature): a stand-in for a host's rooms
//! that starts the program as an ordinary child with pipes. It closes nothing off, and the module
//! never uses it.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::room::{Ask, Boxed, Ended, IN_ROOM, Room, RoomControl, Rooms, greet};

/// The most of a program's error stream that is kept, as a host keeps.
const LOG_LIMIT: usize = 64 * 1024;

/// Starts the runner for a developer tool, which runs outside a server, and greets it as a room's
/// runner is greeted. `save` is the folder it may write.
pub fn start_runner(program: &str, args: &[String], save: &Path) -> Result<Room, String> {
    let home = args.iter().any(|a| a == "-own-home");
    let mut args = args.to_vec();
    args.push(IN_ROOM.into());
    let ask = Ask { args, write: save.to_path_buf(), home, ..Ask::default() };
    let mut room = DirectRooms { program: program.to_string() }.open(&ask)?;
    greet(&mut room)?;
    Ok(room)
}

/// Starts one program in place of a room.
#[derive(Debug, Clone)]
pub struct DirectRooms {
    program: String,
}

impl DirectRooms {
    /// Rooms that run this program.
    pub fn new(program: impl Into<String>) -> Arc<dyn Rooms> {
        Arc::new(Self { program: program.into() })
    }

    fn open(&self, ask: &Ask) -> Result<Room, String> {
        let mut cmd = Command::new(&self.program);
        cmd.args(&ask.args).current_dir(&ask.write).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if ask.home {
            cmd.env("HOME", &ask.write);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = wittyplay_hostsandbox::spawn(cmd).map_err(|e| format!("starting the game runner: {e}"))?;
        let (Some(input), Some(output), Some(mut errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("the game runner has no pipes".into());
        };
        let log = Arc::new(Mutex::new(Vec::new()));
        let kept = log.clone();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = errors.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = kept.lock().unwrap_or_else(PoisonError::into_inner);
                l.extend_from_slice(&buf[..n]);
                let over = l.len().saturating_sub(LOG_LIMIT);
                l.drain(..over);
            }
        });
        let ctl = Arc::new(Direct { pid: child.id(), child: Mutex::new(child), log, reader: Mutex::new(Some(reader)) });
        Ok(Room {
            input: Box::new(input),
            output: Box::new(output),
            read: ask.read.iter().map(|g| g.path().to_string_lossy().into_owned()).collect(),
            write: ask.write.to_string_lossy().into_owned(),
            ctl,
        })
    }
}

impl Rooms for DirectRooms {
    fn support(&self) -> Boxed<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn start(&self, ask: Ask) -> Boxed<'_, Result<Room, String>> {
        Box::pin(async move { self.open(&ask) })
    }
}

struct Direct {
    pid: u32,
    child: Mutex<Child>,
    log: Arc<Mutex<Vec<u8>>>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl RoomControl for Direct {
    fn stop(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        // Only while it is still ours: afterwards its number may be another program's.
        if matches!(child.try_wait(), Ok(None)) {
            wittyplay_hostsandbox::kill_tree(self.pid);
            let _ = child.kill();
        }
    }

    fn ended(&self) -> bool {
        !matches!(self.child.lock().unwrap_or_else(PoisonError::into_inner).try_wait(), Ok(None))
    }

    fn wait(&self, limit: Duration) -> Ended {
        let end = Instant::now() + limit;
        let status = loop {
            match self.child.lock().unwrap_or_else(PoisonError::into_inner).try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < end => {}
                _ => break None,
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // Something it started may still hold its error stream: what has come is enough then.
        if let Some(reader) = self.reader.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let until = Instant::now() + Duration::from_millis(500);
            while !reader.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let log = String::from_utf8_lossy(&self.log.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
        Ended { failed: !status.is_some_and(|s| s.success()), code: status.and_then(|s| s.code()).map(i64::from), why: None, log }
    }

    fn pid(&self) -> u32 {
        self.pid
    }
}
