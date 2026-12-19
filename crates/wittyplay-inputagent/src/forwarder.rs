// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The host's end of the TCP link.

use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::agent::MAX_FRAME;

type Dial = Box<dyn Fn(&str) -> std::io::Result<TcpStream> + Send + Sync>;

struct State {
    conn: Option<TcpStream>,
    /// No reconnect before this.
    next: Option<Instant>,
}

/// Sends input to one container's agent, connecting when it first has something to send and again
/// after a failure. [`Forwarder::send`] never blocks the caller for long: input that can't be sent
/// is dropped, as a game drops a late frame. A call may wait up to 2 seconds to connect, and 100
/// milliseconds to write, so a caller in async code runs it on a blocking thread.
pub struct Forwarder {
    addr: String,
    secret: String,
    dial: Option<Dial>,
    st: Mutex<State>,
}

impl Forwarder {
    /// A forwarder to `addr` (host:port) that says `secret` first.
    pub fn new(addr: impl Into<String>, secret: impl Into<String>) -> Self {
        Forwarder { addr: addr.into(), secret: secret.into(), dial: None, st: Mutex::new(State { conn: None, next: None }) }
    }

    /// Connects with this instead of a plain TCP dial.
    pub fn with_dial(mut self, dial: impl Fn(&str) -> std::io::Result<TcpStream> + Send + Sync + 'static) -> Self {
        self.dial = Some(Box::new(dial));
        self
    }

    /// Passes one message on.
    pub fn send(&self, p: &[u8]) {
        if p.is_empty() || p.len() > MAX_FRAME {
            return;
        }
        let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if st.conn.is_none() {
            if st.next.is_some_and(|t| Instant::now() < t) {
                return;
            }
            match self.connect() {
                Ok(c) => st.conn = Some(c),
                Err(_) => {
                    st.next = Some(Instant::now() + Duration::from_secs(1));
                    return;
                }
            }
        }
        let mut frame = Vec::with_capacity(p.len() + 1);
        frame.push(p.len() as u8);
        frame.extend_from_slice(p);
        let Some(c) = st.conn.as_mut() else { return };
        let _ = c.set_write_timeout(Some(Duration::from_millis(100)));
        if c.write_all(&frame).is_err() {
            st.conn = None;
        }
    }

    fn connect(&self) -> std::io::Result<TcpStream> {
        let mut c = match &self.dial {
            Some(d) => d(&self.addr)?,
            None => {
                let addr = self.addr.to_socket_addrs()?.next().ok_or_else(|| std::io::Error::other("no address"))?;
                TcpStream::connect_timeout(&addr, Duration::from_secs(2))?
            }
        };
        let _ = c.set_nodelay(true);
        let _ = c.set_write_timeout(Some(Duration::from_secs(1)));
        c.write_all(format!("{}\n", self.secret).as_bytes())?;
        Ok(c)
    }

    /// Lets go of the connection.
    pub fn close(&self) {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).conn = None;
    }
}
