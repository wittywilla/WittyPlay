// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The window: a system webview (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux) by wry,
//! in a window by tao. A system webview is used because it is already on the computer: the app brings
//! no browser of its own, and the window idles at no CPU, as the event loop only wakes for an event.

use std::path::Path;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

/// What the event loop is told besides what the window says.
#[derive(Debug, Clone, Copy)]
enum Msg {
    /// Close the window and return.
    Quit,
}

/// A way to end the window from another thread, such as when the program is asked to stop.
#[derive(Debug, Clone)]
pub struct Handle(EventLoopProxy<Msg>);

impl Handle {
    /// Closes the window, which ends [`run`].
    pub fn quit(&self) {
        let _ = self.0.send_event(Msg::Quit); // the window may be gone already
    }
}

/// Opens the window on `url` and returns when it is closed. `ready` is given a way to close it from
/// elsewhere before the loop starts. `data` is where the webview keeps its own files.
pub fn run(url: &str, data: &Path, ready: impl FnOnce(Handle)) -> Result<(), String> {
    let mut events = EventLoopBuilder::<Msg>::with_user_event().build();
    ready(Handle(events.create_proxy()));
    let window = WindowBuilder::new()
        .with_title("WittyPlay")
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(480.0, 320.0))
        .build(&events)
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let mut context = WebContext::new(Some(data.to_path_buf()));
    let builder = WebViewBuilder::new_with_web_context(&mut context).with_url(url).with_autoplay(true);
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().ok_or("the window has no box to hold the page")?;
        builder.build_gtk(vbox).map_err(|e| e.to_string())?
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window).map_err(|e| e.to_string())?;
    // The loop waits for an event, so a window with nothing happening uses no CPU.
    events.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } | Event::UserEvent(Msg::Quit) => *flow = ControlFlow::Exit,
            _ => {}
        }
    });
    drop(webview);
    Ok(())
}
