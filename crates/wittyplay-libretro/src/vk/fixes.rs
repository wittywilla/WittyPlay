// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Fixes the runner makes to what a core gets from Vulkan, through the shim the core looks its
//! functions up with (`shim.rs`). Nothing in the core's file is changed. `fix_cores` turns them on.

use super::*;

/// The largest picture a stand-in surface takes: every Vulkan device makes images at least this
/// large, and it's past any console at 4x.
pub(crate) const VK_MAX_SURFACE: u32 = 4096;

/// A surface with no size of its own. Nothing is ever shown on the runner's surface: it's a hidden
/// window (Windows), whose size a surface reports as the only size a swapchain may have. A big
/// console core builds its stand-in swapchain at the size its glue sets in `currentExtent`, then
/// holds it to the surface's smallest and largest sizes, so on a hidden window its pictures were 120
/// by 0 pixels and every frame was black. Report what a headless surface does: any size.
pub(crate) extern "C" fn surface_capabilities(gpu: usize, surface: usize, caps: usize) -> usize {
    let real = shim::real("vkGetPhysicalDeviceSurfaceCapabilitiesKHR");
    if real == 0 {
        return 0;
    }
    // SAFETY: the real `vkGetPhysicalDeviceSurfaceCapabilitiesKHR`, with the core's own arguments.
    let r = unsafe { call(real, &[gpu, surface, caps]) };
    if r as i32 == VK_SUCCESS && caps != 0 {
        // VkSurfaceCapabilitiesKHR: currentExtent 8, minImageExtent 16, maxImageExtent 24.
        let c = caps as *mut u32;
        // SAFETY: the core's structure, which has these eight words and more.
        unsafe {
            c.add(2).write_unaligned(0xffff_ffff);
            c.add(3).write_unaligned(0xffff_ffff);
            c.add(4).write_unaligned(1);
            c.add(5).write_unaligned(1);
            c.add(6).write_unaligned(VK_MAX_SURFACE);
            c.add(7).write_unaligned(VK_MAX_SURFACE);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn narrow_surface(_gpu: usize, _surface: usize, caps: usize) -> usize {
        let c = caps as *mut u32;
        // SAFETY: the test's own array.
        unsafe {
            let v = [2u32, 8, 120, 0, 120, 0, 120, 0];
            for (i, x) in v.iter().enumerate() {
                c.add(i).write(*x);
            }
        }
        0
    }

    /// A hidden window's surface says it is 120 by 0 pixels and takes no other size; through the fix,
    /// it takes any size, as a headless one does.
    #[test]
    fn surface_takes_any_size() {
        if std::mem::size_of::<usize>() != 8 {
            return;
        }
        shim::set_real_for_test("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", narrow_surface as *const () as usize);
        let mut caps = vec![0u32; 13];
        let r = surface_capabilities(1, 2, caps.as_mut_ptr() as usize);
        assert_eq!(r as i32, VK_SUCCESS);
        assert_eq!(&caps[..8], &[2, 8, 0xffff_ffff, 0xffff_ffff, 1, 1, VK_MAX_SURFACE, VK_MAX_SURFACE]);
    }
}
