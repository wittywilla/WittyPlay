// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The real [`Sink`]: `xdotool`.

use std::process::Command;

use crate::agent::{Error, Sink};

/// Sends events to the X display in `DISPLAY` through `xdotool`. `width` and `height` are the
/// display's, for the pointer.
pub struct XDoTool {
    /// The display's width in pixels.
    pub width: i32,
    /// The display's height in pixels.
    pub height: i32,
    pressed: bool,
}

impl XDoTool {
    /// A sink for a display of this size.
    pub fn new(width: i32, height: i32) -> Self {
        XDoTool { width, height, pressed: false }
    }

    fn run(args: &[&str]) -> std::io::Result<()> {
        // The session's secret isn't for the tool, whatever the agent was started with.
        let status = Command::new("xdotool").args(args).env_remove("WITTYPLAY_INPUT_TOKEN").status()?;
        if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("xdotool: {status}"))) }
    }
}

impl Sink for XDoTool {
    fn key(&mut self, name: &str, down: bool) -> Result<(), Error> {
        Ok(Self::run(&[if down { "keydown" } else { "keyup" }, "--", name])?)
    }

    fn pointer(&mut self, fx: f64, fy: f64, pressed: bool) -> Result<(), Error> {
        let px = (fx * f64::from(self.width)) as i32;
        let py = (fy * f64::from(self.height)) as i32;
        let (sx, sy) = (px.to_string(), py.to_string());
        let mut args = vec!["mousemove", "--", &sx, &sy];
        if pressed != self.pressed {
            args.push(if pressed { "mousedown" } else { "mouseup" });
            args.push("1");
            self.pressed = pressed;
        }
        Self::run(&args).map_err(|e| Error::Message(format!("xdotool: {e}")))
    }
}
