// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's runner runs in a closed room that the host starts: this module never starts it itself.
//! [`Rooms`] is whoever starts rooms, [`Ask`] what one is asked for, and [`Room`] a running one,
//! whose channel is the runner's standard input and output.

use std::future::Future;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use wittyplay_ipc as ipc;

/// The argument that tells a runner it is in a room.
pub const IN_ROOM: &str = "-in-room";

/// A boxed future, so that [`Rooms`] can be held as an object.
pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Something a runner may read. `path` is where it is on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grant {
    /// A core of `native.json`.
    Native {
        /// Its name there.
        name: String,
        /// Where it is.
        path: PathBuf,
    },
    /// A file of a library item.
    Item {
        /// The item's id.
        item: String,
        /// The index of the file in the item.
        file: i64,
        /// Where it is.
        path: PathBuf,
    },
    /// A file or folder in the module's data folder.
    Data(PathBuf),
}

impl Grant {
    /// Where it is on this machine.
    pub fn path(&self) -> &Path {
        match self {
            Grant::Native { path, .. } | Grant::Item { path, .. } | Grant::Data(path) => path,
        }
    }
}

/// What a room for a runner is asked for.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    /// The runner's arguments ([`IN_ROOM`] is added by [`enter`]).
    pub args: Vec<String>,
    /// What it may read, in order.
    pub read: Vec<Grant>,
    /// The one folder it may write, in the module's data folder. It must exist.
    pub write: PathBuf,
    /// `write` is its home folder too.
    pub home: bool,
    /// The most memory it may use, in MiB.
    pub memory_mb: i64,
    /// It draws on the graphics card.
    pub gpu: bool,
    /// Its core needs named shared memory of its own.
    pub shared_memory: bool,
}

/// How a room ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    /// It didn't end as asked, or the program failed.
    pub failed: bool,
    /// The program's exit code, where there is one.
    pub code: Option<i64>,
    /// Why, in words for a person, when the host ended it or the system did; `None` leaves it to
    /// what the program said.
    pub why: Option<String>,
    /// The end of what the program wrote to its error stream. Its own text: show it, never act on
    /// it.
    pub log: String,
}

/// A running room.
pub trait RoomControl: Send + Sync {
    /// Ends it. It doesn't wait.
    fn stop(&self);
    /// Whether it is known to have ended.
    fn ended(&self) -> bool;
    /// Waits for it to end and says how, giving up after `limit`. Call it from a thread that may
    /// block.
    fn wait(&self, limit: Duration) -> Ended;
    /// The program's process, for tools that measure it; 0 when the host keeps it to itself.
    fn pid(&self) -> u32 {
        0
    }
}

/// A room with a runner in it.
pub struct Room {
    /// The runner's standard input. Dropping it ends the input.
    pub input: Box<dyn Write + Send>,
    /// The runner's standard output. Read it from a thread that may block.
    pub output: Box<dyn Read + Send>,
    /// Where each entry of [`Ask::read`] is for the runner, in the same order.
    pub read: Vec<String>,
    /// Where [`Ask::write`] is for the runner.
    pub write: String,
    /// The room itself.
    pub ctl: Arc<dyn RoomControl>,
}

/// Whoever starts rooms.
pub trait Rooms: Send + Sync {
    /// `Err` says, in words for a person, what this server lacks to start a room.
    fn support(&self) -> Boxed<'_, Result<(), String>>;
    /// Starts a runner in a room, or says why not in words for a person.
    fn start(&self, ask: Ask) -> Boxed<'_, Result<Room, String>>;
}

/// The grant for a core: one of `native.json` by its name, or one an administrator added, which
/// the runner is told the approved hash of.
pub fn core_grant(core: &str, sha256: &str, args: &mut Vec<String>) -> Grant {
    let path = PathBuf::from(core);
    if sha256.is_empty() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return Grant::Native { name, path };
    }
    args.extend(["-custom-sha256".into(), sha256.to_string()]);
    Grant::Data(path)
}

/// Starts a runner and tells it what it can only be told once its room is there. Every runner is
/// started through here.
pub async fn enter(rooms: &dyn Rooms, mut ask: Ask) -> Result<Room, String> {
    ask.args.push(IN_ROOM.into());
    let mut room = rooms.start(ask).await?;
    greet(&mut room)?;
    Ok(room)
}

/// The first message to a runner in a room.
pub(crate) fn greet(room: &mut Room) -> Result<(), String> {
    let hello = serde_json::to_vec(&ipc::InRoom { save: room.write.clone() }).unwrap_or_default();
    if let Err(e) = ipc::write(&mut room.input, ipc::CMD_ROOM, &[&hello]).and_then(|()| room.input.flush()) {
        room.ctl.stop();
        return Err(format!("the game runner couldn't be reached: {e}"));
    }
    Ok(())
}

/// What may wait to be written to a runner that isn't reading, before writing fails.
const QUEUE_LIMIT: usize = 4 * ipc::MAX_BLOB;

/// Ends a channel's two directions, as dropping it does: keep it while the channel is used.
pub struct Closer(watch::Sender<bool>);

impl Closer {
    /// Drops the channel: the reader sees its end, and nothing more is written.
    pub fn close(&self) {
        let _ = self.0.send_replace(true);
    }
}

/// A room's channel as blocking readers and writers, carried by two tasks of the current runtime.
/// Writing never blocks; reading blocks, so it belongs on a thread of its own.
pub fn channel<S>(stream: S) -> (Box<dyn Write + Send>, Box<dyn Read + Send>, Closer)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut from, mut to) = tokio::io::split(stream);
    let (closer, closed) = watch::channel(false);
    let (read_tx, read_rx) = mpsc::channel::<Vec<u8>>(8);
    let (write_tx, mut write_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let queued = Arc::new(AtomicUsize::new(0));
    let mut stop = closed.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = tokio::select! {
                _ = stop.wait_for(|v| *v) => break,
                n = from.read(&mut buf) => match n {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                },
            };
            tokio::select! {
                _ = stop.wait_for(|v| *v) => break,
                sent = read_tx.send(buf[..n].to_vec()) => if sent.is_err() { break },
            }
        }
    });
    let mut stop = closed;
    let done = queued.clone();
    tokio::spawn(async move {
        loop {
            let chunk = tokio::select! {
                _ = stop.wait_for(|v| *v) => break,
                c = write_rx.recv() => match c { Some(c) => c, None => break },
            };
            let sent = tokio::select! {
                _ = stop.wait_for(|v| *v) => break,
                r = to.write_all(&chunk) => r,
            };
            if sent.is_err() {
                break;
            }
            done.fetch_sub(chunk.len(), Ordering::AcqRel);
        }
        let _ = to.shutdown().await;
    });
    (Box::new(ChannelWriter { tx: write_tx, queued }), Box::new(ChannelReader { rx: read_rx, held: Vec::new(), at: 0 }), Closer(closer))
}

struct ChannelWriter {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
}

impl Write for ChannelWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.queued.fetch_add(b.len(), Ordering::AcqRel) + b.len() > QUEUE_LIMIT {
            self.queued.fetch_sub(b.len(), Ordering::AcqRel);
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "the game runner has stopped reading"));
        }
        self.tx.send(b.to_vec()).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    held: Vec<u8>,
    at: usize,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at == self.held.len() {
            let Some(next) = self.rx.blocking_recv() else { return Ok(0) };
            (self.held, self.at) = (next, 0);
        }
        let n = out.len().min(self.held.len() - self.at);
        out[..n].copy_from_slice(&self.held[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
