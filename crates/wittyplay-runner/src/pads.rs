// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The players' input. A press and its release can arrive together, in a short tap or a bunched-up
//! packet, and a game only looks once a frame. So a button pressed since the last frame reads as
//! held for one frame, however briefly it was.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use wittyplay_engine::{MAX_PORTS, PadState};

/// Nanoseconds since the Unix epoch, as the protocol's timing counts them.
pub(crate) fn now_nanos() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Inner {
    state: [PadState; MAX_PORTS],
    /// Pressed since the last frame looked.
    pending: [u16; MAX_PORTS],
    /// What this frame is keeping pressed.
    active: [u16; MAX_PORTS],
    /// The newest numbered state to arrive, and when.
    stamp: u32,
    stamp_at: i64,
    /// The newest the core has looked at, and when that one arrived.
    polled: u32,
    polled_at: i64,
    /// Something changed that the next frame should show.
    pressed: bool,
}

/// What the players are holding.
#[derive(Default)]
pub struct Pads {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Pads {
    /// Takes a player's newest state. `stamp` names it, or is 0.
    pub fn set(&self, port: usize, st: PadState, stamp: u32) {
        let mut p = lock(&self.inner);
        let changed = st.buttons != p.state[port].buttons;
        p.pending[port] |= st.buttons & !p.state[port].buttons;
        p.state[port] = st;
        if stamp != 0 {
            p.stamp = stamp;
            p.stamp_at = now_nanos();
        }
        if changed {
            p.pressed = true;
            self.changed.notify_all();
        }
    }

    /// For just before a frame starts: anything pressed before now, it will see.
    pub fn looked(&self) {
        lock(&self.inner).pressed = false;
    }

    /// Says which numbered state the core last looked at, and when it arrived.
    pub fn seen(&self) -> (u32, i64) {
        let p = lock(&self.inner);
        (p.polled, p.polled_at)
    }

    /// What a core sees. It may look several times in one frame and sees the same presses each
    /// time.
    pub fn poll(&self) -> [PadState; MAX_PORTS] {
        let mut p = lock(&self.inner);
        p.polled = p.stamp;
        p.polled_at = p.stamp_at;
        let mut snap = p.state;
        let Inner { pending, active, .. } = &mut *p;
        for ((s, act), pend) in snap.iter_mut().zip(active.iter_mut()).zip(pending.iter_mut()) {
            *act |= *pend;
            *pend = 0;
            s.buttons |= *act;
        }
        snap
    }

    /// The frame is over: what it kept pressed is let go.
    pub fn frame_done(&self) {
        lock(&self.inner).active = [0; MAX_PORTS];
    }

    /// Waits up to `d` for a new press, and says whether one came. It sleeps; nothing spins.
    pub fn wait_pressed(&self, d: Duration) -> bool {
        let g = lock(&self.inner);
        let (mut g, _) = self.changed.wait_timeout_while(g, d, |i| !i.pressed).unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut g.pressed)
    }
}
