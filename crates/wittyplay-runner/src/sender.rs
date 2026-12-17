// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Everything the runner writes goes through here: one writer, one lock, so messages never
//! interleave, and a frame sender for the pictures a graphics card draws.

use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use wittyplay_ipc as ipc;

use crate::pads::lock;

struct Sink {
    w: Option<Box<dyn Write + Send>>,
    /// The first write that failed. Nothing is written after it.
    err: Option<io::Error>,
}

/// The one place messages leave from. The frame sender writes too, and messages must not
/// interleave.
pub struct Out {
    sink: Mutex<Sink>,
}

impl Out {
    /// Wraps the stream the module reads.
    pub fn new(w: Box<dyn Write + Send>) -> Arc<Out> {
        Arc::new(Out { sink: Mutex::new(Sink { w: Some(w), err: None }) })
    }

    fn guard(&self) -> MutexGuard<'_, Sink> {
        lock(&self.sink)
    }

    /// Writes whatever it's given. A frame a graphics card drew comes from another thread, already
    /// past the check `Runner::write` makes, so it starts here.
    pub fn send(&self, t: u8, parts: &[&[u8]]) {
        let mut s = self.guard();
        if s.err.is_some() {
            return;
        }
        let Some(w) = s.w.as_mut() else { return };
        if let Err(e) = ipc::write(w, t, parts) {
            s.err = Some(e);
        }
    }

    /// Sends a picture with the timing that goes with it, in one go, so that nothing can come
    /// between them.
    pub fn send_frame(&self, t: u8, tm: ipc::FrameTiming, frame: &[u8]) {
        let head = tm.append(Vec::with_capacity(ipc::FRAME_TIMING_SIZE));
        let mut s = self.guard();
        if s.err.is_some() {
            return;
        }
        let Some(w) = s.w.as_mut() else { return };
        let mut res = ipc::write(w, ipc::MSG_TIMING, &[&head]);
        if res.is_ok() {
            res = ipc::write(w, t, &[frame]);
        }
        if let Err(e) = res {
            s.err = Some(e);
        }
    }

    /// The first thing that went wrong writing, if anything did.
    pub fn write_err(&self) -> Option<io::Error> {
        self.guard().err.as_ref().map(|e| io::Error::new(e.kind(), e.to_string()))
    }

    /// Lets go of the stream, so whoever reads it sees it end.
    pub fn close(&self) {
        self.guard().w = None;
    }
}

#[derive(Default)]
struct FrameState {
    /// Ready to go.
    next: Vec<u8>,
    spare: Vec<u8>,
    timing: ipc::FrameTiming,
    waiting: bool,
    running: bool,
    closed: bool,
}

/// Sends the frames a graphics card draws. They run to several megabytes, and a game mustn't wait
/// while one crosses the pipe, or wait at all if the server has fallen behind: the newest frame
/// replaces one still waiting to go, the same as on the server's side, so no queue can build up
/// and add delay.
#[derive(Default)]
pub struct FrameSender {
    state: Mutex<FrameState>,
    wake: Condvar,
}

impl FrameSender {
    /// Takes a frame built by `fill`, which is given a buffer to reuse.
    pub fn offer(self: &Arc<Self>, out: &Arc<Out>, tm: ipc::FrameTiming, fill: impl FnOnce(Vec<u8>) -> Vec<u8>) {
        let mut st = lock(&self.state);
        if st.closed {
            return;
        }
        let mut buf = std::mem::take(&mut st.next);
        buf.clear();
        st.next = fill(buf);
        st.timing = tm;
        st.waiting = true;
        if !st.running {
            st.running = true;
            let me = Arc::clone(self);
            let out = Arc::clone(out);
            if std::thread::Builder::new().name("frames".into()).spawn(move || me.run_loop(&out)).is_err() {
                st.running = false;
                st.closed = true;
                return;
            }
        }
        self.wake.notify_one();
    }

    fn run_loop(&self, out: &Out) {
        let mut st = lock(&self.state);
        loop {
            while !st.waiting && !st.closed {
                st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.closed {
                return;
            }
            let frame = std::mem::take(&mut st.next);
            let tm = st.timing;
            st.next = std::mem::take(&mut st.spare);
            st.waiting = false;
            drop(st);
            out.send_frame(ipc::MSG_VIDEO, tm, &frame);
            st = lock(&self.state);
            st.spare = frame;
        }
    }

    /// Stops the thread that sends, after the frame it's on.
    pub fn stop(&self) {
        lock(&self.state).closed = true;
        self.wake.notify_all();
    }
}
