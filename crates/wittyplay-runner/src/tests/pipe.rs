// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A pipe in memory with no buffer: a write returns when the reader has taken all of it, as Go's
//! `io.Pipe` does, so a test can tell a writer that waits from one that doesn't.

use std::io::{self, Read, Write};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Default)]
struct State {
    data: Vec<u8>,
    pos: usize,
    pending: bool,
    writer_gone: bool,
    reader_gone: bool,
}

#[derive(Default)]
struct Shared {
    st: Mutex<State>,
    cv: Condvar,
}

/// The writing end.
pub struct PipeWriter(Arc<Shared>);
/// The reading end.
pub struct PipeReader(Arc<Shared>);

/// Makes a pipe.
pub fn pipe() -> (PipeReader, PipeWriter) {
    let s = Arc::new(Shared::default());
    (PipeReader(s.clone()), PipeWriter(s))
}

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let s = &self.0;
        let mut st = s.st.lock().unwrap();
        while st.pending && !st.reader_gone {
            st = s.cv.wait(st).unwrap();
        }
        if st.reader_gone {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        st.data = buf.to_vec();
        st.pos = 0;
        st.pending = true;
        s.cv.notify_all();
        while st.pending && !st.reader_gone {
            st = s.cv.wait(st).unwrap();
        }
        if st.pending {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let s = &self.0;
        let mut st = s.st.lock().unwrap();
        while !st.pending && !st.writer_gone {
            st = s.cv.wait(st).unwrap();
        }
        if !st.pending {
            return Ok(0);
        }
        let n = out.len().min(st.data.len() - st.pos);
        out[..n].copy_from_slice(&st.data[st.pos..st.pos + n]);
        st.pos += n;
        if st.pos == st.data.len() {
            st.pending = false;
            s.cv.notify_all();
        }
        Ok(n)
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        self.0.st.lock().unwrap().writer_gone = true;
        self.0.cv.notify_all();
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        self.0.st.lock().unwrap().reader_gone = true;
        self.0.cv.notify_all();
    }
}
