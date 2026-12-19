// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Some cores won't draw without a surface to present to, though nothing is ever shown: one big
//! console core builds its stand-in swapchain on the one it's given. A server has no display, so on
//! Linux it's a headless surface (`VK_EXT_headless_surface`), which Mesa's drivers and NVIDIA's have.
//! On Windows a surface needs a window, so it gets a hidden one, as an OpenGL context does. Nothing
//! shows it. Elsewhere there's none.

use super::*;

/// The loader, which every graphics driver with Vulkan installs.
pub(super) fn open_loader() -> Result<Lib, String> {
    #[cfg(target_os = "linux")]
    {
        Lib::open_global("libvulkan.so.1")
    }
    #[cfg(windows)]
    {
        Lib::open("vulkan-1.dll")
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        // A Mac draws through OpenGL.
        Err("Vulkan isn't offered on this system".to_string())
    }
}

/// The instance extensions a surface needs.
#[cfg(target_os = "linux")]
pub(super) const EXTENSIONS: &[&str] = &["VK_KHR_surface", "VK_EXT_headless_surface"];
/// The instance extensions a surface needs.
#[cfg(windows)]
pub(super) const EXTENSIONS: &[&str] = &["VK_KHR_surface", "VK_KHR_win32_surface"];
/// The instance extensions a surface needs.
#[cfg(not(any(target_os = "linux", windows)))]
pub(super) const EXTENSIONS: &[&str] = &[];

#[cfg(target_os = "linux")]
#[repr(C)]
struct HeadlessSurfaceCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
}

/// Makes the surface the core is given.
#[cfg(target_os = "linux")]
pub(super) fn create(v: &mut VkOut) -> Result<(), Error> {
    let create = v.instance_proc(v.instance, "vkCreateHeadlessSurfaceEXT");
    if create == 0 {
        return Err(Error::other("no vkCreateHeadlessSurfaceEXT"));
    }
    let info = HeadlessSurfaceCreateInfo { s_type: 1_000_256_000, p_next: 0, flags: 0 };
    // SAFETY: `vkCreateHeadlessSurfaceEXT(instance, info, allocator, &surface)`.
    let r = unsafe { call(create, &[v.instance, addr(&info), 0, addr_mut(&mut v.surface)]) } as i32;
    if r != VK_SUCCESS {
        return Err(Error::other(format!("vkCreateHeadlessSurfaceEXT failed ({r})")));
    }
    Ok(())
}

#[cfg(windows)]
#[repr(C)]
struct Win32SurfaceCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    hinstance: usize,
    hwnd: usize,
}

/// Makes a surface on a hidden window.
#[cfg(windows)]
pub(super) fn create(v: &mut VkOut) -> Result<(), Error> {
    let create = v.instance_proc(v.instance, "vkCreateWin32SurfaceKHR");
    if create == 0 {
        return Err(Error::other("no vkCreateWin32SurfaceKHR"));
    }
    // SAFETY: a null name asks for this process's own module.
    let inst = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) } as usize;
    let hwnd = crate::gl::windows::hidden_window()?;
    let info = Win32SurfaceCreateInfo { s_type: 1_000_009_000, p_next: 0, flags: 0, hinstance: inst, hwnd };
    // SAFETY: `vkCreateWin32SurfaceKHR(instance, info, allocator, &surface)`.
    let r = unsafe { call(create, &[v.instance, addr(&info), 0, addr_mut(&mut v.surface)]) } as i32;
    if r != VK_SUCCESS {
        crate::gl::windows::destroy_window(hwnd);
        return Err(Error::other(format!("vkCreateWin32SurfaceKHR failed ({r})")));
    }
    v.window = hwnd;
    Ok(())
}

/// No surface here.
#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn create(_v: &mut VkOut) -> Result<(), Error> {
    Err(Error::other("no surface here"))
}

/// Destroys the hidden window, if there is one.
pub(super) fn destroy_window(window: usize) {
    #[cfg(windows)]
    if window != 0 {
        crate::gl::windows::destroy_window(window);
    }
    #[cfg(not(windows))]
    let _ = window;
}
