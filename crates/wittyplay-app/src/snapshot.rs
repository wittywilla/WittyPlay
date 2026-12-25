// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! For developers: `WITTYPLAY_FRAME=<file.png>` writes one frame the app has drawn to a picture and ends, with no
//! window. It starts the game files it was given, or else the starter games, and composes the screen with the same
//! GPU painter a window uses, on a texture that is read back. It needs `WITTY_APP_DATA`, so nobody's own things are
//! touched, and `WITTYPLAY_SILENT`, so nothing is heard.

use crate::parts;
use crate::window::Window;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use witty_scene::Action;
use witty_shell::{App, Ask, Event, Hosted, Viewport};

/// Names the picture to write.
pub const FRAME: &str = "WITTYPLAY_FRAME";

const SIZE: (f32, f32) = (1180.0, 780.0);
const PIXELS: (u32, u32) = (2360, 1560);
/// How long a game has played before its picture is taken: past what it shows while it starts.
const PLAYED: Duration = Duration::from_secs(6);
const LONGEST: Duration = Duration::from_secs(60);

/// Plays and writes the picture to `to`.
pub fn take(to: &Path, module: PathBuf, data: PathBuf, files: Vec<PathBuf>) -> Result<(), String> {
    for needed in [witty_app::paths::DATA, crate::play::SILENT] {
        if std::env::var_os(needed).is_none() {
            return Err(format!("{FRAME} needs {needed} to be set."));
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
        compatible_surface: None,
    }))
    .map_err(|e| e.to_string())?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|e| e.to_string())?;
    // The format a Mac's window takes.
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let (width, height) = PIXELS;
    let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut painter = witty_paint::Gpu::new(&device, &queue, format, width, height);

    let viewport = Viewport { size: SIZE, scale: 2.0, insets: Default::default(), tv: false, comfort: Default::default() };
    let mut host = Hosted::new(viewport, || {}, |waker| Window::new(module, data, waker));
    if !files.is_empty() {
        host.tell(Event::FilesOpened(files));
    }
    let began = Instant::now();
    let mut playing: Option<Instant> = None;
    let mut pressed = false;
    loop {
        std::thread::sleep(Duration::from_millis(16));
        host.tick();
        if !pressed && host.app().offers_starter() {
            pressed = true;
            let press = Action::Control { node: parts::OWN.into(), part: "starter".into() };
            host.app_mut().act(press, &mut Ask::default());
            host.refresh();
        }
        if playing.is_none() && host.app().is_playing() {
            playing = Some(Instant::now());
        }
        let last = playing.is_some_and(|at| at.elapsed() >= PLAYED);
        if last {
            host.redraw();
        }
        if last || host.needs_drawing() {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            host.draw(&mut painter, &device, &queue, &mut encoder, &view, true, |_| {})?;
            queue.submit([encoder.finish()]);
        }
        if last {
            break;
        }
        if began.elapsed() > LONGEST {
            return Err("No game played within a minute.".into());
        }
    }

    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) },
        },
        extent,
    );
    queue.submit([encoder.finish()]);
    let (done, mapped) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| drop(done.send(result)));
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
    mapped.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    // Blue and red change places. The alpha stays: a window lets through what has none.
    let rgba: Vec<u8> = buffer
        .slice(..)
        .get_mapped_range()
        .map_err(|e| e.to_string())?
        .chunks(row as usize)
        .flat_map(|line| line[..width as usize * 4].as_chunks::<4>().0.iter().flat_map(|&[b, g, r, a]| [r, g, b, a]))
        .collect();
    host.app_mut().act(Action::Control { node: parts::OWN.into(), part: "quit".into() }, &mut Ask::default());
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(16));
        host.tick();
    }
    host.close();
    image::RgbaImage::from_raw(width, height, rgba).ok_or("The picture came back the wrong size.")?.save(to).map_err(|e| e.to_string())
}
