// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The core's Vulkan functions come from the runner: it looks every one up through the
//! `get_instance_proc_addr` it's handed. The shim stands in for the loader's, so that the runner can
//! watch (the runner's `-vk-trace`) or correct (its `-core-fixes`, `fixes.rs`) what a core asks of
//! Vulkan without touching the core. Without either, the core gets the loader's own.

use super::*;
use crate::flags::{fixes_on, trace_on};
use crate::thread::current_thread_id;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicI64;

#[derive(Default)]
struct Maps {
    /// Name to the real function, once looked up.
    orig: BTreeMap<String, usize>,
    /// Image view to image.
    views: BTreeMap<u64, u64>,
    /// Framebuffer to its attachments' views.
    fbs: BTreeMap<u64, Vec<u64>>,
    /// Command buffer to the framebuffer of the render pass it's in.
    cmd_fb: BTreeMap<usize, u64>,
    /// Framebuffer to draws in it since last logged.
    draws: BTreeMap<u64, i64>,
    /// Image to how it was made.
    images: BTreeMap<u64, String>,
    logged: usize,
}

struct Shim {
    real_gipa: AtomicUsize,
    real_gdpa: AtomicUsize,
    maps: Mutex<Maps>,
    submits: AtomicI64,
    calls_seen: AtomicI64,
}

static SHIM: Shim = Shim {
    real_gipa: AtomicUsize::new(0),
    real_gdpa: AtomicUsize::new(0),
    maps: Mutex::new(Maps {
        orig: BTreeMap::new(),
        views: BTreeMap::new(),
        fbs: BTreeMap::new(),
        cmd_fb: BTreeMap::new(),
        draws: BTreeMap::new(),
        images: BTreeMap::new(),
        logged: 0,
    }),
    submits: AtomicI64::new(0),
    calls_seen: AtomicI64::new(0),
};

fn maps() -> MutexGuard<'static, Maps> {
    SHIM.maps.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The real function behind a shim, once the core has looked it up.
pub(super) fn real(name: &str) -> usize {
    maps().orig.get(name).copied().unwrap_or(0)
}

#[cfg(test)]
pub(super) fn set_real_for_test(name: &str, f: usize) {
    maps().orig.insert(name.to_string(), f);
}

/// Logs a line, the first few thousand only.
fn trace(line: &str) {
    let n = {
        let mut m = maps();
        m.logged += 1;
        m.logged - 1
    };
    if n < 6000 {
        eprintln!("vktrace: {line}");
    }
}

/// The `get_instance_proc_addr` to hand a core: the shim when it has work to do, else the loader's
/// own.
pub(crate) fn vk_shim_for(real: usize) -> usize {
    if !trace_on() && !fixes_on() {
        return real;
    }
    SHIM.real_gipa.store(real, Ordering::Release);
    shim_gipa as *const () as usize
}

/// Notes a call from the core, with the thread it came on, the first few times.
pub(super) fn vk_trace_call(name: &str) {
    let n = SHIM.calls_seen.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 60 {
        trace(&format!("call {name} thread={}", current_thread_id()));
    }
}

/// The shim for a function, where there is one.
fn shim_for(name: &str) -> Option<usize> {
    if fixes_on() && name == "vkGetPhysicalDeviceSurfaceCapabilitiesKHR" {
        return Some(fixes::surface_capabilities as *const () as usize);
    }
    if !trace_on() {
        return None;
    }
    Some(match name {
        "vkCreateImage" => t_create_image as *const () as usize,
        "vkCreateImageView" => t_create_image_view as *const () as usize,
        "vkCreateFramebuffer" => t_create_framebuffer as *const () as usize,
        "vkCmdBeginRenderPass" => t_begin_render_pass as *const () as usize,
        "vkCmdEndRenderPass" => t_end_render_pass as *const () as usize,
        "vkCmdDraw" => t_draw as *const () as usize,
        "vkCmdSetViewport" => t_set_viewport as *const () as usize,
        "vkCmdSetScissor" => t_set_scissor as *const () as usize,
        "vkQueueSubmit" => t_queue_submit as *const () as usize,
        "vkCmdPipelineBarrier" => t_pipeline_barrier as *const () as usize,
        _ => return None,
    })
}

/// Finds a function through `real`, and hands back its shim when there is one.
fn lookup(real: usize, handle: usize, name: usize) -> usize {
    if real == 0 {
        return 0;
    }
    // SAFETY: the real `vkGet*ProcAddr`, with the core's own arguments.
    let r = unsafe { call(real, &[handle, name]) };
    if r == 0 {
        return 0;
    }
    // SAFETY: the core's name, a C string.
    let n = unsafe { crate::ffi::c_string_at(name) };
    match shim_for(&n) {
        Some(f) => {
            maps().orig.insert(n, r);
            f
        }
        None => r,
    }
}

extern "C" fn shim_gdpa(dev: usize, name: usize) -> usize {
    lookup(SHIM.real_gdpa.load(Ordering::Acquire), dev, name)
}

extern "C" fn shim_gipa(inst: usize, name: usize) -> usize {
    let real = SHIM.real_gipa.load(Ordering::Acquire);
    // SAFETY: the core's name, a C string.
    if name != 0 && unsafe { crate::ffi::c_string_at(name) } == "vkGetDeviceProcAddr" {
        // SAFETY: the real `vkGetInstanceProcAddr`.
        let r = unsafe { call(real, &[inst, name]) };
        if r == 0 {
            return 0;
        }
        SHIM.real_gdpa.store(r, Ordering::Release);
        return shim_gdpa as *const () as usize;
    }
    lookup(real, inst, name)
}

fn at<T: Copy>(p: usize, off: usize) -> T {
    // SAFETY: a structure the core passed to Vulkan, read where the specification puts the field.
    unsafe { ((p + off) as *const T).read_unaligned() }
}

/// Records an image handed over, for tracing.
pub(super) fn note_set_image(img: &VkRetroImage) {
    let desc = maps().images.get(&img.create_info.image).cloned().unwrap_or_default();
    let (image, view, layout, format) = (img.create_info.image, img.image_view, img.layout, img.create_info.format);
    trace(&format!("set_image image={image:#x} view={view:#x} layout={layout} format={format} made={desc:?}"));
}

extern "C" fn t_create_image(dev: usize, info: usize, alloc: usize, out: usize) -> usize {
    // SAFETY: the real function, with the core's arguments.
    let r = unsafe { call(real("vkCreateImage"), &[dev, info, alloc, out]) };
    // VkImageCreateInfo: format 24, extent 28, tiling 52, usage 56.
    let img: u64 = at(out, 0);
    let desc = format!(
        "{}x{} format={} usage={:#x} tiling={}",
        at::<u32>(info, 28),
        at::<u32>(info, 32),
        at::<u32>(info, 24),
        at::<u32>(info, 56),
        at::<u32>(info, 52)
    );
    maps().images.insert(img, desc.clone());
    trace(&format!("createImage {img:#x} {desc} r={}", r as i32));
    r
}

extern "C" fn t_create_image_view(dev: usize, info: usize, alloc: usize, out: usize) -> usize {
    // SAFETY: as above.
    let r = unsafe { call(real("vkCreateImageView"), &[dev, info, alloc, out]) };
    let (view, img): (u64, u64) = (at(out, 0), at(info, 24));
    maps().views.insert(view, img);
    r
}

extern "C" fn t_create_framebuffer(dev: usize, info: usize, alloc: usize, out: usize) -> usize {
    // SAFETY: as above.
    let r = unsafe { call(real("vkCreateFramebuffer"), &[dev, info, alloc, out]) };
    let fb: u64 = at(out, 0);
    let (n, atts): (u32, usize) = (at(info, 32), at(info, 40));
    let (w, h): (u32, u32) = (at(info, 48), at(info, 52));
    let mut views = Vec::new();
    let mut imgs = Vec::new();
    {
        let mut m = maps();
        for i in 0..(n as usize).min(64) {
            let v: u64 = at(atts, 8 * i);
            views.push(v);
            imgs.push(format!("{:#x}", m.views.get(&v).copied().unwrap_or(0)));
        }
        m.fbs.insert(fb, views);
    }
    trace(&format!("createFramebuffer {fb:#x} {w}x{h} images={imgs:?} renderPass={:#x}", at::<u64>(info, 24)));
    r
}

fn single_image(fb: u64) -> bool {
    maps().fbs.get(&fb).is_some_and(|v| v.len() == 1)
}

extern "C" fn t_begin_render_pass(cmd: usize, info: usize, contents: usize) -> usize {
    let fb: u64 = at(info, 24);
    let (ox, oy): (i32, i32) = (at(info, 32), at(info, 36));
    let (w, h): (u32, u32) = (at(info, 40), at(info, 44));
    let (n_clear, clears): (u32, usize) = (at(info, 48), at(info, 56));
    let imgs: Vec<u64> = {
        let mut m = maps();
        m.cmd_fb.insert(cmd, fb);
        let views = m.fbs.get(&fb).cloned().unwrap_or_default();
        views.iter().map(|v| m.views.get(v).copied().unwrap_or(0)).collect()
    };
    if imgs.len() == 1 {
        let c: [f32; 4] = if n_clear > 0 && clears != 0 { at(clears, 0) } else { [0.0; 4] };
        trace(&format!(
            "beginRenderPass cmd={cmd:#x} fb={fb:#x} image={:#x} area={ox},{oy} {w}x{h} rp={:#x} clears={n_clear} first={c:?}",
            imgs[0],
            at::<u64>(info, 16)
        ));
    }
    // SAFETY: the real function, with the core's arguments.
    unsafe { call(real("vkCmdBeginRenderPass"), &[cmd, info, contents]) };
    0
}

extern "C" fn t_end_render_pass(cmd: usize) -> usize {
    let (fb, d) = {
        let mut m = maps();
        let fb = m.cmd_fb.remove(&cmd).unwrap_or(0);
        let d = m.draws.insert(fb, 0).unwrap_or(0);
        (fb, d)
    };
    if single_image(fb) {
        trace(&format!("endRenderPass cmd={cmd:#x} fb={fb:#x} draws={d}"));
    }
    // SAFETY: as above.
    unsafe { call(real("vkCmdEndRenderPass"), &[cmd]) };
    0
}

extern "C" fn t_draw(cmd: usize, vc: usize, ic: usize, fv: usize, fi: usize) -> usize {
    {
        let mut m = maps();
        let fb = m.cmd_fb.get(&cmd).copied().unwrap_or(0);
        *m.draws.entry(fb).or_insert(0) += 1;
    }
    // SAFETY: as above.
    unsafe { call(real("vkCmdDraw"), &[cmd, vc, ic, fv, fi]) };
    0
}

extern "C" fn t_set_viewport(cmd: usize, first: usize, count: usize, vps: usize) -> usize {
    let fb = maps().cmd_fb.get(&cmd).copied().unwrap_or(0);
    if single_image(fb) && count & 0xffff_ffff > 0 && vps != 0 {
        let vp: [f32; 6] = at(vps, 0);
        trace(&format!("setViewport cmd={cmd:#x} fb={fb:#x} {vp:?}"));
    }
    // SAFETY: as above.
    unsafe { call(real("vkCmdSetViewport"), &[cmd, first, count, vps]) };
    0
}

extern "C" fn t_set_scissor(cmd: usize, first: usize, count: usize, rects: usize) -> usize {
    let fb = maps().cmd_fb.get(&cmd).copied().unwrap_or(0);
    if single_image(fb) && count & 0xffff_ffff > 0 && rects != 0 {
        let r: [i32; 4] = at(rects, 0);
        trace(&format!("setScissor cmd={cmd:#x} fb={fb:#x} {r:?}"));
    }
    // SAFETY: as above.
    unsafe { call(real("vkCmdSetScissor"), &[cmd, first, count, rects]) };
    0
}

extern "C" fn t_queue_submit(queue: usize, count: usize, submits: usize, fence: usize) -> usize {
    let n = SHIM.submits.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 40 || n % 300 == 0 {
        let mut cmds = Vec::new();
        for i in 0..(count & 0xffff_ffff).min(16) {
            let si = submits + 72 * i;
            let (c, p): (u32, usize) = (at(si, 40), at(si, 48));
            for j in 0..(c as usize).min(64) {
                cmds.push(at::<usize>(p, 8 * j));
            }
        }
        trace(&format!("queueSubmit #{n} queue={queue:#x} cmds={cmds:#x?} fence={fence:#x}"));
    }
    // SAFETY: as above.
    unsafe { call(real("vkQueueSubmit"), &[queue, count, submits, fence]) }
}

#[allow(clippy::too_many_arguments)]
extern "C" fn t_pipeline_barrier(
    cmd: usize,
    src: usize,
    dst: usize,
    dep: usize,
    n_mem: usize,
    mem: usize,
    n_buf: usize,
    buf: usize,
    n_img: usize,
    imgs: usize,
) -> usize {
    for i in 0..(n_img & 0xffff_ffff).min(64) {
        // VkImageMemoryBarrier: oldLayout 24, newLayout 28, image 40.
        let b = imgs + 72 * i;
        let img: u64 = at(b, 40);
        let desc = maps().images.get(&img).cloned();
        let (old, new): (u32, u32) = (at(b, 24), at(b, 28));
        if let Some(desc) = desc
            && [old, new].iter().any(|&l| l == 1_000_001_002 || l == 5)
        {
            trace(&format!("barrier cmd={cmd:#x} image={img:#x} ({desc}) {old}->{new}"));
        }
    }
    // SAFETY: as above.
    unsafe { call(real("vkCmdPipelineBarrier"), &[cmd, src, dst, dep, n_mem, mem, n_buf, buf, n_img, imgs]) };
    0
}
