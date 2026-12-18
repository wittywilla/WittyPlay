// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the session says as it works, which the tool either shows or keeps to look at later:
//! `sweep` reads how a runner ended from it.

use std::io;
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;

/// How much of what is said is kept.
const KEEP: usize = 1 << 18;

/// A place that collects what is logged.
#[derive(Clone, Default)]
pub struct TailLog(Arc<Mutex<String>>);

impl TailLog {
    /// What has been logged so far.
    pub fn text(&self) -> String {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl io::Write for TailLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.len() < KEEP {
            s.push_str(&String::from_utf8_lossy(buf));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for TailLog {
    type Writer = TailLog;

    fn make_writer(&self) -> TailLog {
        self.clone()
    }
}

/// Starts logging at this level, to the error stream or to `into`. Only the first call in a program
/// counts.
pub fn init(level: tracing::Level, into: Option<&TailLog>) {
    let b = tracing_subscriber::fmt().with_max_level(level).with_ansi(false);
    let _ = match into {
        Some(t) => b.with_writer(t.clone()).try_init(),
        None => b.with_writer(io::stderr).try_init(),
    };
}

/// The last `n` bytes of some text, from a character boundary.
pub fn tail(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut from = s.len() - n;
    while !s.is_char_boundary(from) {
        from += 1;
    }
    s[from..].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_tail_log_keeps_what_it_is_given_up_to_a_limit() {
        let mut t = TailLog::default();
        t.write_all(b"first ").unwrap();
        t.write_all("second é".as_bytes()).unwrap();
        assert_eq!(t.text(), "first second é");
        let big = vec![b'x'; KEEP + 10];
        t.write_all(&big).unwrap();
        let before = t.text().len();
        t.write_all(b"more").unwrap();
        assert_eq!(t.text().len(), before, "nothing is added past the limit");
    }

    #[test]
    fn a_tail_starts_on_a_character() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("abc", 10), "abc");
        assert_eq!(tail("aéb", 2), "b", "a cut in the middle of é moves on to the next character");
    }
}
