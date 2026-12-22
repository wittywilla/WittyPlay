// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a game sends back to the hands holding it, and what it asks of them: rumble, lights, and
//! motion.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use wittyplay_ipc as ipc;

use crate::MAX_PLAYERS;
use crate::session::{Session, ViewState};

/// How long a client keeps a motor going with nothing new. While a motor is on, it's said again
/// every [`RUMBLE_RENEW`], so a lost connection or a stuck client stops within this rather than
/// shaking for good.
pub const RUMBLE_HOLD: Duration = Duration::from_millis(300);
/// How often a motor that's on is said again.
pub const RUMBLE_RENEW: Duration = Duration::from_millis(200);

const MOTOR_NAMES: [&str; 2] = ["strong", "weak"];

/// A player whose motion the game reads now, and how often.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MotionWant {
    /// The player.
    pub port: i32,
    /// It reads the accelerometer.
    pub accel: bool,
    /// It reads the gyroscope.
    pub gyro: bool,
    /// How often.
    pub hz: i32,
}

/// One of the game's lights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedState {
    /// Which light.
    pub index: i32,
    /// What it's doing.
    pub state: i32,
}

#[derive(Serialize)]
struct RumbleEvent<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    port: i32,
    effect: i32,
    motor: &'a str,
    strength: i32,
    ms: i32,
}

impl Session {
    /// Takes what the core says a motor is doing now, and passes it on.
    pub(crate) fn note_rumble(&self, port: i32, effect: i32, strength: i32) {
        if port < 0 || port as usize >= MAX_PLAYERS || !(0..=1).contains(&effect) {
            return;
        }
        let strength = strength.clamp(0, 0xffff);
        let paused = {
            let mut v = self.view();
            if strength > 0 {
                v.rumbling.insert((port, effect), strength);
            } else {
                v.rumbling.remove(&(port, effect));
            }
            v.paused
        };
        if strength > 0 {
            if !self.rumble_once.swap(true, Ordering::AcqRel) {
                let s = self.me();
                self.rt().spawn(async move { s.rumble_loop().await });
            }
            self.rumble_wake.notify_one();
        }
        if !paused || strength == 0 {
            self.send_rumble(port, effect, strength);
        }
    }

    /// Tells the device holding a player, or every device when nobody holds it.
    fn send_rumble(&self, port: i32, effect: i32, strength: i32) {
        let ms = if strength > 0 { RUMBLE_HOLD.as_millis() as i32 } else { 0 };
        let Ok(b) = serde_json::to_vec(&RumbleEvent { kind: "rumble", port, effect, motor: MOTOR_NAMES[effect as usize], strength, ms })
        else {
            return;
        };
        let holder = self.view().seat_of[port as usize].clone();
        match holder {
            Some(h) => h.send_event(&b),
            None => self.broadcast_event(&b),
        }
    }

    /// Says again what's still on, so that it lasts. A paused game is quiet: its motors stop at
    /// once, and pick up where they were when it carries on. With nothing on, it waits.
    async fn rumble_loop(&self) {
        let mut was_paused = false;
        let mut done = self.done.subscribe();
        loop {
            let any = !self.view().rumbling.is_empty();
            if !any {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = self.rumble_wake.notified() => {}
                }
                continue;
            }
            tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                _ = tokio::time::sleep(RUMBLE_RENEW) => {}
            }
            let (paused, on) = {
                let v = self.view();
                (v.paused, v.rumbling.clone())
            };
            for ((port, effect), strength) in on {
                if paused && !was_paused {
                    self.send_rumble(port, effect, 0);
                } else if !paused {
                    self.send_rumble(port, effect, strength);
                }
            }
            was_paused = paused;
        }
    }

    /// Takes what the core says about motion: that it can read it at all, or which player's it
    /// wants now.
    pub(crate) fn note_motion(&self, e: &ipc::Event) {
        let out = {
            let mut v = self.view();
            v.motion_offered = true;
            if e.port >= 0 && (e.port as usize) < MAX_PLAYERS {
                let mut w = MotionWant { port: e.port, accel: e.accel, gyro: e.gyro, hz: e.hz.clamp(0, 60) };
                if w.hz == 0 && (w.accel || w.gyro) {
                    w.hz = 60;
                }
                if !w.accel && !w.gyro {
                    v.motion_want.remove(&e.port);
                } else {
                    v.motion_want.insert(e.port, w);
                }
                serde_json::json!({"type": "motion", "offered": true, "port": w.port, "accel": w.accel, "gyro": w.gyro, "hz": w.hz})
            } else {
                serde_json::json!({"type": "motion", "offered": true})
            }
        };
        if let Ok(b) = serde_json::to_vec(&out) {
            self.broadcast_event(&b);
        }
    }

    /// Passes on a light the game has set.
    pub(crate) fn note_led(&self, index: i32, state: i32) {
        if !(0..=255).contains(&index) {
            return;
        }
        self.view().leds.insert(index, state);
        if let Ok(b) = serde_json::to_vec(&serde_json::json!({"type": "led", "index": index, "state": state})) {
            self.broadcast_event(&b);
        }
    }

    /// Lists the players whose motion the game reads now, for a new connection.
    pub(crate) fn motion_want_locked(&self, v: &ViewState) -> Vec<MotionWant> {
        v.motion_want.values().copied().collect()
    }

    pub(crate) fn leds_locked(&self, v: &ViewState) -> Vec<LedState> {
        v.leds.iter().map(|(&index, &state)| LedState { index, state }).collect()
    }

    /// How many players this game takes: four, or more where the core describes more controller
    /// ports, as a multitap gives.
    pub(crate) fn ports_locked(&self, v: &ViewState) -> i32 {
        let mut n = 4;
        for d in &v.info.devices {
            n = n.max(d.port + 1);
        }
        n.min(MAX_PLAYERS as i32)
    }
}
