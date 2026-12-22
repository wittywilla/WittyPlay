// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Vulkan for cores that draw with it: libretro's `RETRO_HW_CONTEXT_VULKAN`. The runner makes an
//! instance and a device with no window (or lets the core make the device, through its context
//! negotiation interface), hands the core libretro's Vulkan interface, and copies each frame the
//! core presents into memory the processor can read, a frame at a time, without waiting for it.
//!
//! Everything here goes through the Vulkan loader (`vulkan-1.dll`, `libvulkan.so.1`) at run time,
//! so nothing is linked to it. The structures are laid out as C lays them out on 64-bit systems;
//! the tests check them against the sizes the C compiler gives.

use crate::core::ENV_EXPERIMENTAL;
use crate::error::Error;
use crate::ffi::{Lib, addr, addr_mut, call, cstring};
use crate::flags::nv12_wanted;
use crate::gl::GL_POLL_STEP;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use wittyplay_engine::{FORMAT_NV12, FORMAT_XRGB8888, Handlers, bytes_per_pixel, frame_size};

mod fixes;
mod nv12;
mod shim;
mod surface;
use nv12::VkNv12;

pub(crate) use shim::vk_shim_for;

pub(crate) const ENV_GET_HW_RENDER_INTERFACE: u32 = 41 | ENV_EXPERIMENTAL;
pub(crate) const ENV_SET_HW_NEGOTIATION_INTERFACE: u32 = 43 | ENV_EXPERIMENTAL;
pub(crate) const ENV_GET_HW_NEGOTIATION_SUPPORT: u32 = 73 | ENV_EXPERIMENTAL;

// Vulkan's numbers, from vulkan_core.h.
pub(crate) const VK_SUCCESS: i32 = 0;

pub(crate) const VK_STRUCT_APPLICATION_INFO: u32 = 0;
pub(crate) const VK_STRUCT_INSTANCE_CREATE_INFO: u32 = 1;
pub(crate) const VK_STRUCT_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
pub(crate) const VK_STRUCT_DEVICE_CREATE_INFO: u32 = 3;
pub(crate) const VK_STRUCT_SUBMIT_INFO: u32 = 4;
pub(crate) const VK_STRUCT_MEMORY_ALLOCATE_INFO: u32 = 5;
pub(crate) const VK_STRUCT_FENCE_CREATE_INFO: u32 = 8;
pub(crate) const VK_STRUCT_BUFFER_CREATE_INFO: u32 = 12;
pub(crate) const VK_STRUCT_IMAGE_CREATE_INFO: u32 = 14;
pub(crate) const VK_STRUCT_COMMAND_POOL_CREATE_INFO: u32 = 39;
pub(crate) const VK_STRUCT_COMMAND_BUFFER_ALLOC_INFO: u32 = 40;
pub(crate) const VK_STRUCT_COMMAND_BUFFER_BEGIN_INFO: u32 = 42;
pub(crate) const VK_STRUCT_IMAGE_MEMORY_BARRIER: u32 = 45;
#[cfg(test)]
pub(crate) const VK_STRUCT_IMAGE_VIEW_CREATE_INFO: u32 = 15;
const VK_QUEUE_GRAPHICS_BIT: u32 = 0x1;
const VK_DEVICE_TYPE_INTEGRATED: u32 = 1;
const VK_DEVICE_TYPE_DISCRETE: u32 = 2;
const VK_DEVICE_TYPE_VIRTUAL: u32 = 3;
#[cfg(test)]
const VK_DEVICE_TYPE_CPU: u32 = 4;
const VK_MEMORY_HOST_VISIBLE: u32 = 0x2;
const VK_MEMORY_HOST_COHERENT: u32 = 0x4;
const VK_MEMORY_HOST_CACHED: u32 = 0x8;
const VK_BUFFER_USAGE_TRANSFER_DST: u32 = 0x2;
const VK_IMAGE_USAGE_TRANSFER_SRC: u32 = 0x1;
const VK_IMAGE_USAGE_TRANSFER_DST: u32 = 0x2;
pub(crate) const VK_LAYOUT_UNDEFINED: u32 = 0;
pub(crate) const VK_LAYOUT_GENERAL: u32 = 1;
const VK_LAYOUT_TRANSFER_SRC: u32 = 6;
pub(crate) const VK_LAYOUT_TRANSFER_DST: u32 = 7;
pub(crate) const VK_ACCESS_SHADER_READ: u32 = 0x20;
pub(crate) const VK_ACCESS_COLOR_ATTACHMENT_WRITE: u32 = 0x100;
pub(crate) const VK_ACCESS_TRANSFER_READ: u32 = 0x800;
pub(crate) const VK_ACCESS_TRANSFER_WRITE: u32 = 0x1000;
pub(crate) const VK_ACCESS_HOST_READ: u32 = 0x2000;
pub(crate) const VK_ACCESS_MEMORY_WRITE: u32 = 0x10000;
pub(crate) const VK_STAGE_TRANSFER: u32 = 0x1000;
pub(crate) const VK_STAGE_ALL_COMMANDS: u32 = 0x10000;
pub(crate) const VK_STAGE_HOST: u32 = 0x4000;
pub(crate) const VK_STAGE_TOP_OF_PIPE: u32 = 0x1;
pub(crate) const VK_ASPECT_COLOR: u32 = 0x1;
pub(crate) const VK_FORMAT_R8G8B8A8_SRGB: u32 = 43;
pub(crate) const VK_FORMAT_B8G8R8A8_UNORM: u32 = 44;
pub(crate) const VK_FORMAT_B8G8R8A8_SRGB: u32 = 50;
const VK_FENCE_CREATE_SIGNALED: u32 = 0x1;
const VK_COMMAND_POOL_RESET_BUFFER: u32 = 0x2;
const VK_COMMAND_BUFFER_ONE_TIME_SUBMIT: u32 = 0x1;
pub(crate) const VK_QUEUE_FAMILY_IGNORED: u32 = u32::MAX;
pub(crate) const VK_WHOLE_SIZE: u64 = u64::MAX;
const VK_API_VERSION_11: u32 = 1 << 22 | 1 << 12;
pub(crate) const VK_PHYSICAL_DEVICE_PROPERTIES_SIZE: usize = 824;
pub(crate) const VK_PHYSICAL_DEVICE_FEATURES_SIZE: usize = 220;
pub(crate) const VK_PHYSICAL_DEVICE_MEM_PROPS_SIZE: usize = 520;
const VK_HW_RENDER_INTERFACE_VULKAN: u32 = 0;
const VK_HW_RENDER_INTERFACE_VERSION: u32 = 5;
pub(crate) const VK_NEGOTIATION_INTERFACE_VULKAN: u32 = 0;
pub(crate) const VK_NEGOTIATION_VERSION_WE_SUPPORT: u32 = 2;
pub(crate) const VK_SYNC_SLOTS: usize = 3;
const VK_MAX_DEVICES: u32 = 16;
pub(crate) const VK_FILTER_NEAREST: u32 = 0;
const VK_IMAGE_TYPE_2D: u32 = 1;
const VK_SAMPLE_COUNT_1: u32 = 1;
const VK_TILING_OPTIMAL: u32 = 0;
const VK_SHARING_EXCLUSIVE: u32 = 0;
const VK_COMMAND_BUFFER_LEVEL_PRIMARY: u32 = 0;
pub(crate) const VK_BUFFER_USAGE_STORAGE: u32 = 0x20;

/// The word a 64-bit Vulkan argument (`VK_WHOLE_SIZE`, `UINT64_MAX`) is passed as. Vulkan's 64-bit
/// arguments only fit one machine word on 64-bit systems, so it's offered only there; on others
/// this compiles and goes unused.
pub(crate) const VK_MAX_ARG: usize = usize::MAX;

// The C structures, laid out as on 64-bit systems.

#[repr(C)]
pub(crate) struct VkApplicationInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub p_application_name: *const u8,
    pub application_version: u32,
    pub p_engine_name: *const u8,
    pub engine_version: u32,
    pub api_version: u32,
}

#[repr(C)]
pub(crate) struct VkInstanceCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub p_application_info: *const VkApplicationInfo,
    pub enabled_layer_count: u32,
    pub pp_enabled_layer_names: usize,
    pub enabled_extension_count: u32,
    pub pp_enabled_extension_names: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkQueueFamilyProperties {
    pub queue_flags: u32,
    pub queue_count: u32,
    pub timestamp_valid_bits: u32,
    pub granularity: [u32; 3],
}

#[repr(C)]
pub(crate) struct VkDeviceQueueCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub queue_family_index: u32,
    pub queue_count: u32,
    pub p_queue_priorities: *const f32,
}

#[repr(C)]
pub(crate) struct VkDeviceCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub queue_create_info_count: u32,
    pub p_queue_create_infos: *const VkDeviceQueueCreateInfo,
    pub enabled_layer_count: u32,
    pub pp_enabled_layer_names: usize,
    pub enabled_extension_count: u32,
    pub pp_enabled_extension_names: usize,
    pub p_enabled_features: usize,
}

#[repr(C)]
pub(crate) struct VkCommandPoolCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub queue_family_index: u32,
}

#[repr(C)]
pub(crate) struct VkCommandBufferAllocateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub command_pool: u64,
    pub level: u32,
    pub command_buffer_count: u32,
}

#[repr(C)]
pub(crate) struct VkCommandBufferBeginInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub p_inheritance_info: usize,
}

#[repr(C)]
pub(crate) struct VkFenceCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
}

#[repr(C)]
pub(crate) struct VkBufferCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub size: u64,
    pub usage: u32,
    pub sharing_mode: u32,
    pub queue_family_index_count: u32,
    pub p_queue_family_indices: usize,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct VkMemoryRequirements {
    pub size: u64,
    pub alignment: u64,
    pub memory_type_bits: u32,
}

#[repr(C)]
pub(crate) struct VkMemoryAllocateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub allocation_size: u64,
    pub memory_type_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkExtent3D {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[repr(C)]
pub(crate) struct VkImageCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub image_type: u32,
    pub format: u32,
    pub extent: VkExtent3D,
    pub mip_levels: u32,
    pub array_layers: u32,
    pub samples: u32,
    pub tiling: u32,
    pub usage: u32,
    pub sharing_mode: u32,
    pub queue_family_index_count: u32,
    pub p_queue_family_indices: usize,
    pub initial_layout: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkImageSubresourceRange {
    pub aspect_mask: u32,
    pub base_mip_level: u32,
    pub level_count: u32,
    pub base_array_layer: u32,
    pub layer_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkImageSubresourceLayers {
    pub aspect_mask: u32,
    pub mip_level: u32,
    pub base_array_layer: u32,
    pub layer_count: u32,
}

#[repr(C)]
pub(crate) struct VkImageMemoryBarrier {
    pub s_type: u32,
    pub p_next: usize,
    pub src_access_mask: u32,
    pub dst_access_mask: u32,
    pub old_layout: u32,
    pub new_layout: u32,
    pub src_queue_family_index: u32,
    pub dst_queue_family_index: u32,
    pub image: u64,
    pub subresource_range: VkImageSubresourceRange,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkImageViewCreateInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub flags: u32,
    pub image: u64,
    pub view_type: u32,
    pub format: u32,
    pub components: [u32; 4],
    pub subresource_range: VkImageSubresourceRange,
}

/// `struct retro_vulkan_image`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkRetroImage {
    pub image_view: u64,
    pub layout: u32,
    pub create_info: VkImageViewCreateInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkOffset3D {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct VkBufferImageCopy {
    pub buffer_offset: u64,
    pub buffer_row_length: u32,
    pub buffer_image_height: u32,
    pub image_subresource: VkImageSubresourceLayers,
    pub image_offset: VkOffset3D,
    pub image_extent: VkExtent3D,
}

#[repr(C)]
pub(crate) struct VkImageBlit {
    pub src_subresource: VkImageSubresourceLayers,
    pub src_offsets: [VkOffset3D; 2],
    pub dst_subresource: VkImageSubresourceLayers,
    pub dst_offsets: [VkOffset3D; 2],
}

#[repr(C)]
pub(crate) struct VkSubmitInfo {
    pub s_type: u32,
    pub p_next: usize,
    pub wait_semaphore_count: u32,
    pub p_wait_semaphores: usize,
    pub p_wait_dst_stage_mask: usize,
    pub command_buffer_count: u32,
    pub p_command_buffers: usize,
    pub signal_semaphore_count: u32,
    pub p_signal_semaphores: usize,
}

/// `struct retro_vulkan_context`.
#[repr(C)]
#[derive(Default)]
pub(crate) struct VkRetroContext {
    pub gpu: usize,
    pub device: usize,
    pub queue: usize,
    pub queue_family_index: u32,
    pub presentation_queue: usize,
    pub presentation_queue_family_index: u32,
}

/// `struct retro_hw_render_context_negotiation_interface_vulkan`, the core's own.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkNegotiation {
    pub interface_type: u32,
    pub interface_version: u32,
    pub get_application_info: usize,
    pub create_device: usize,
    pub destroy_device: usize,
    /// v2.
    pub create_instance: usize,
    /// v2.
    pub create_device2: usize,
}

/// `struct retro_hw_render_interface_vulkan`, which the core asks for.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct VkInterface {
    pub interface_type: u32,
    pub interface_version: u32,
    pub handle: usize,
    pub instance: usize,
    pub gpu: usize,
    pub device: usize,
    pub get_device_proc_addr: usize,
    pub get_instance_proc_addr: usize,
    pub queue: usize,
    pub queue_index: u32,
    pub set_image: usize,
    pub get_sync_index: usize,
    pub get_sync_index_mask: usize,
    pub set_command_buffers: usize,
    pub wait_sync_index: usize,
    pub lock_queue: usize,
    pub unlock_queue: usize,
    pub set_signal_semaphore: usize,
}

macro_rules! vk_funcs {
    (
        instance { $($if:ident => $in:literal),* $(,)? }
        device { $($df:ident => $dn:literal),* $(,)? }
    ) => {
        /// The Vulkan functions used here, by address.
        #[derive(Default, Clone, Copy)]
        pub(crate) struct VkFuncs {
            pub get_instance_proc_addr: usize,
            pub create_instance: usize,
            $(pub $if: usize,)*
            $(pub $df: usize,)*
        }

        impl VkFuncs {
            /// Fills in what an instance gives.
            fn load_instance(&mut self, get: &dyn Fn(&str) -> usize) -> Result<(), Error> {
                $(
                    self.$if = get($in);
                    if self.$if == 0 {
                        return Err(Error::no_vulkan(format!("no {}", $in)));
                    }
                )*
                Ok(())
            }

            /// Fills in what a device gives.
            fn load_device(&mut self, get: &dyn Fn(&str) -> usize) -> Result<(), Error> {
                $(
                    self.$df = get($dn);
                    if self.$df == 0 {
                        return Err(Error::no_vulkan(format!("the device has no {}", $dn)));
                    }
                )*
                Ok(())
            }
        }
    };
}

vk_funcs! {
    instance {
        destroy_instance => "vkDestroyInstance",
        enumerate_physical_devices => "vkEnumeratePhysicalDevices",
        get_physical_device_properties => "vkGetPhysicalDeviceProperties",
        get_physical_device_queue_family_properties => "vkGetPhysicalDeviceQueueFamilyProperties",
        get_physical_device_memory_properties => "vkGetPhysicalDeviceMemoryProperties",
        get_physical_device_features => "vkGetPhysicalDeviceFeatures",
        create_device => "vkCreateDevice",
        get_device_proc_addr => "vkGetDeviceProcAddr",
    }
    device {
        destroy_device => "vkDestroyDevice",
        get_device_queue => "vkGetDeviceQueue",
        device_wait_idle => "vkDeviceWaitIdle",
        create_command_pool => "vkCreateCommandPool",
        destroy_command_pool => "vkDestroyCommandPool",
        allocate_command_buffers => "vkAllocateCommandBuffers",
        begin_command_buffer => "vkBeginCommandBuffer",
        end_command_buffer => "vkEndCommandBuffer",
        reset_command_buffer => "vkResetCommandBuffer",
        cmd_pipeline_barrier => "vkCmdPipelineBarrier",
        cmd_copy_image_to_buffer => "vkCmdCopyImageToBuffer",
        cmd_blit_image => "vkCmdBlitImage",
        queue_submit => "vkQueueSubmit",
        create_fence => "vkCreateFence",
        destroy_fence => "vkDestroyFence",
        reset_fences => "vkResetFences",
        wait_for_fences => "vkWaitForFences",
        get_fence_status => "vkGetFenceStatus",
        create_buffer => "vkCreateBuffer",
        destroy_buffer => "vkDestroyBuffer",
        get_buffer_memory_requirements => "vkGetBufferMemoryRequirements",
        allocate_memory => "vkAllocateMemory",
        free_memory => "vkFreeMemory",
        bind_buffer_memory => "vkBindBufferMemory",
        map_memory => "vkMapMemory",
        unmap_memory => "vkUnmapMemory",
        create_image => "vkCreateImage",
        destroy_image => "vkDestroyImage",
        get_image_memory_requirements => "vkGetImageMemoryRequirements",
        bind_image_memory => "vkBindImageMemory",
        cmd_copy_buffer_to_image => "vkCmdCopyBufferToImage",
        create_image_view => "vkCreateImageView",
        destroy_image_view => "vkDestroyImageView",
    }
}

/// One of the frames that can be on their way back at once: the core's sync index.
#[derive(Default, Clone, Copy)]
pub(crate) struct VkSlot {
    pub cmd: usize,
    pub fence: u64,
    /// The fence will signal for this slot's last submission.
    pub submitted: bool,
    /// A frame waits in `buf` to be handed over.
    pub pending: bool,
    pub seq: u64,
    pub buf: u64,
    pub buf_mem: u64,
    pub buf_size: u64,
    pub buf_mapped: usize,
    /// A B8G8R8A8 image for frames in other formats.
    pub blit: u64,
    pub blit_mem: u64,
    pub blit_w: u32,
    pub blit_h: u32,
    pub blit_format: u32,
    pub w: usize,
    pub h: usize,
    /// `FORMAT_XRGB8888`, or `FORMAT_NV12` when converted on the card.
    pub format: i32,
}

/// What is shared between the core's thread and whichever thread it presents from.
pub(crate) struct VkState {
    pub slots: [VkSlot; VK_SYNC_SLOTS],
    /// The sync index the core is on now.
    pub index: u32,
    pub image: Option<VkRetroImage>,
    pub wait_sems: Vec<u64>,
    pub cmds: Vec<usize>,
    pub signal: u64,
    pub seq: u64,
    pub copied: Vec<u8>,
    pub gone: bool,
    /// Room reused by each submission, so a frame allocates nothing.
    submit_cmds: Vec<usize>,
    stages: Vec<u32>,
}

/// The core's `lock_queue` and `unlock_queue`, which are two calls and so can't be a guard.
#[derive(Default)]
pub(crate) struct QueueLock {
    held: Mutex<bool>,
    free: Condvar,
}

impl QueueLock {
    pub(crate) fn lock(&self) {
        let mut h = self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *h {
            h = self.free.wait(h).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *h = true;
    }

    pub(crate) fn unlock(&self) {
        *self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        self.free.notify_one();
    }
}

/// A Vulkan device lent to a core, and its frames on their way back.
pub(crate) struct VkOut {
    pub f: VkFuncs,
    #[allow(dead_code)]
    lib: &'static Lib,
    pub instance: usize,
    pub gpu: usize,
    pub device: usize,
    pub queue: usize,
    pub family: u32,
    pool: u64,
    mem_props: [u8; VK_PHYSICAL_DEVICE_MEM_PROPS_SIZE],
    /// The core's, if it gave one.
    neg: Option<VkNegotiation>,
    /// To present to, for cores that want one; 0 where none could be made.
    surface: u64,
    /// The hidden window it's on, where it needs one.
    window: usize,
    /// The device was made here, not by the core.
    own_dev: bool,
    /// The instance has the extensions a surface needs.
    surface_exts: bool,
    pub renderer: String,

    iface: VkInterface,
    /// The conversion to NV12, where it could be made and is wanted.
    nv12: Option<VkNv12>,
    /// Why it couldn't be, for the log.
    #[allow(dead_code)]
    pub nv12_problem: String,

    /// The core's `lock_queue`, and every submission here.
    queue_lock: QueueLock,
    st: Mutex<VkState>,
    destroyed: AtomicBool,
}

// What the callbacks that wrap the core's own creation of an instance and a device need, found
// before the whole of a `VkOut` exists.
static WRAP_CREATE_INSTANCE: AtomicUsize = AtomicUsize::new(0);
static WRAP_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);

/// The device the callbacks serve.
static VK_CURRENT: Mutex<Option<Arc<VkOut>>> = Mutex::new(None);

fn current_vk() -> Option<Arc<VkOut>> {
    VK_CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

fn trace_call(name: &str) {
    if crate::flags::trace_on() {
        shim::vk_trace_call(name);
    }
}

// The callbacks of libretro's Vulkan interface. They come from whichever thread the core presents
// from. As everywhere in this crate, a panic here aborts the process rather than unwind into C.

extern "C" fn cb_set_image(_handle: usize, image: *const VkRetroImage, num_sems: u32, sems: *const u64, _src_family: u32) {
    trace_call("setImage");
    if let Some(v) = current_vk() {
        // SAFETY: the core's image description, and the `num_sems` semaphores it lists.
        unsafe { v.set_image(image.as_ref(), num_sems, sems) };
    }
}

extern "C" fn cb_get_sync_index(_handle: usize) -> u32 {
    trace_call("getSyncIndex");
    current_vk().map_or(0, |v| v.lock_state().index)
}

extern "C" fn cb_get_sync_index_mask(_handle: usize) -> u32 {
    (1 << VK_SYNC_SLOTS) - 1
}

extern "C" fn cb_set_command_buffers(_handle: usize, num: u32, cmds: *const usize) {
    trace_call("setCommandBuffers");
    if let Some(v) = current_vk()
        && num > 0
        && !cmds.is_null()
    {
        let mut st = v.lock_state();
        st.cmds.clear();
        // SAFETY: the core's `num` command buffers.
        st.cmds.extend_from_slice(unsafe { std::slice::from_raw_parts(cmds, num as usize) });
    }
}

extern "C" fn cb_wait_sync_index(_handle: usize) {
    trace_call("waitSyncIndex");
    if let Some(v) = current_vk() {
        v.wait_sync_index();
    }
}

extern "C" fn cb_lock_queue(_handle: usize) {
    trace_call("lockQueue");
    if let Some(v) = current_vk() {
        v.queue_lock.lock();
    }
}

extern "C" fn cb_unlock_queue(_handle: usize) {
    trace_call("unlockQueue");
    if let Some(v) = current_vk() {
        v.queue_lock.unlock();
    }
}

extern "C" fn cb_set_signal_semaphore(_handle: usize, sem: u64) {
    trace_call("setSignalSemaphore");
    if let Some(v) = current_vk() {
        v.lock_state().signal = sem;
    }
}

/// Wraps `vkCreateInstance` for a core that makes its own instance.
#[allow(dead_code)]
pub(crate) extern "C" fn cb_instance_wrapper(_opaque: usize, info: usize) -> usize {
    trace_call("instanceWrapper");
    let create = WRAP_CREATE_INSTANCE.load(Ordering::Acquire);
    if create == 0 || info == 0 {
        return 0;
    }
    let mut inst = 0usize;
    // SAFETY: `vkCreateInstance(info, allocator, &instance)`.
    if unsafe { call(create, &[info, 0, addr_mut(&mut inst)]) } as i32 != VK_SUCCESS {
        return 0;
    }
    inst
}

/// Wraps `vkCreateDevice` for a core that makes its own device.
pub(crate) extern "C" fn cb_device_wrapper(gpu: usize, _opaque: usize, info: usize) -> usize {
    trace_call("deviceWrapper");
    let create = WRAP_CREATE_DEVICE.load(Ordering::Acquire);
    if create == 0 || info == 0 {
        return 0;
    }
    let mut dev = 0usize;
    // SAFETY: `vkCreateDevice(gpu, info, allocator, &device)`.
    if unsafe { call(create, &[gpu, info, 0, addr_mut(&mut dev)]) } as i32 != VK_SUCCESS {
        return 0;
    }
    dev
}

/// The Vulkan loader, opened once and never closed.
fn open_vulkan_loader() -> Result<&'static Lib, String> {
    static LOADER: OnceLock<Result<&'static Lib, String>> = OnceLock::new();
    LOADER.get_or_init(|| surface::open_loader().map(|l| &*Box::leak(Box::new(l)))).clone()
}

/// The processor's Vulkan (lavapipe) is used where there's no card, so the path is tested on
/// machines without one. Nothing else sets it.
#[cfg(test)]
pub(crate) static VK_TEST_ON_CPU: AtomicBool = AtomicBool::new(false);

/// What a physical device says about itself.
#[derive(Clone, Debug)]
pub(crate) struct VkGpuInfo {
    pub handle: usize,
    pub kind: u32,
    pub name: String,
    #[allow(dead_code)]
    pub api_version: u32,
}

/// Chooses a card: one of its own first, then one built into the processor, never the processor
/// itself (lavapipe, SwiftShader): OpenGL keeps that case.
pub(crate) fn pick_gpu(gpus: &[VkGpuInfo]) -> Option<VkGpuInfo> {
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut kinds = vec![VK_DEVICE_TYPE_DISCRETE, VK_DEVICE_TYPE_INTEGRATED, VK_DEVICE_TYPE_VIRTUAL];
    #[cfg(test)]
    if VK_TEST_ON_CPU.load(Ordering::Relaxed) {
        kinds.push(VK_DEVICE_TYPE_CPU);
    }
    for want in kinds {
        if let Some(g) = gpus.iter().find(|g| g.kind == want) {
            return Some(g.clone());
        }
    }
    None
}

/// Makes the barrier for an image's layout change.
pub(crate) fn barrier(
    img: u64,
    rng: VkImageSubresourceRange,
    old_l: u32,
    new_l: u32,
    src_access: u32,
    dst_access: u32,
) -> VkImageMemoryBarrier {
    VkImageMemoryBarrier {
        s_type: VK_STRUCT_IMAGE_MEMORY_BARRIER,
        p_next: 0,
        src_access_mask: src_access,
        dst_access_mask: dst_access,
        old_layout: old_l,
        new_layout: new_l,
        src_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
        dst_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
        image: img,
        subresource_range: rng,
    }
}

/// `vkCreateDevice`'s empty lists and features, for a core's older `create_device`.
struct CreateDeviceV1Args {
    names: [usize; 1],
    features: [u8; VK_PHYSICAL_DEVICE_FEATURES_SIZE],
}

impl VkOut {
    fn empty(lib: &'static Lib) -> VkOut {
        VkOut {
            f: VkFuncs::default(),
            lib,
            instance: 0,
            gpu: 0,
            device: 0,
            queue: 0,
            family: 0,
            pool: 0,
            mem_props: [0; VK_PHYSICAL_DEVICE_MEM_PROPS_SIZE],
            neg: None,
            surface: 0,
            window: 0,
            own_dev: false,
            surface_exts: false,
            renderer: String::new(),
            iface: VkInterface::default(),
            nv12: None,
            nv12_problem: String::new(),
            queue_lock: QueueLock::default(),
            st: Mutex::new(VkState {
                slots: [VkSlot::default(); VK_SYNC_SLOTS],
                index: 0,
                image: None,
                wait_sems: Vec::new(),
                cmds: Vec::new(),
                signal: 0,
                seq: 0,
                copied: Vec::new(),
                gone: false,
                submit_cmds: Vec::new(),
                stages: Vec::new(),
            }),
            destroyed: AtomicBool::new(false),
        }
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, VkState> {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The address of libretro's Vulkan interface, which the core is given.
    pub(crate) fn interface_ptr(&self) -> usize {
        addr(&self.iface)
    }

    fn instance_proc(&self, inst: usize, name: &str) -> usize {
        let n = cstring(name);
        // SAFETY: `vkGetInstanceProcAddr(instance, name)`.
        unsafe { call(self.f.get_instance_proc_addr, &[inst, n.as_ptr() as usize]) }
    }

    fn device_proc(&self, name: &str) -> usize {
        let n = cstring(name);
        // SAFETY: `vkGetDeviceProcAddr(device, name)`.
        unsafe { call(self.f.get_device_proc_addr, &[self.device, n.as_ptr() as usize]) }
    }

    /// Finds the loader and its functions that need no instance.
    fn load(lib: &'static Lib) -> Result<VkOut, Error> {
        let mut v = VkOut::empty(lib);
        v.f.get_instance_proc_addr =
            lib.sym("vkGetInstanceProcAddr").ok_or_else(|| Error::no_vulkan("the loader has no vkGetInstanceProcAddr"))?;
        v.f.create_instance = v.instance_proc(0, "vkCreateInstance");
        if v.f.create_instance == 0 {
            return Err(Error::no_vulkan("the loader has no vkCreateInstance"));
        }
        WRAP_CREATE_INSTANCE.store(v.f.create_instance, Ordering::Release);
        Ok(v)
    }

    /// The extensions the loader offers instances.
    fn instance_extensions(&self) -> Option<Vec<String>> {
        let enumerate = self.instance_proc(0, "vkEnumerateInstanceExtensionProperties");
        if enumerate == 0 {
            return None;
        }
        let mut n = 0u32;
        // SAFETY: `vkEnumerateInstanceExtensionProperties(layer, &count, properties)`.
        unsafe { call(enumerate, &[0, addr_mut(&mut n), 0]) };
        if n == 0 || n > 512 {
            return None;
        }
        let mut props = vec![0u8; n as usize * 260]; // VkExtensionProperties: a 256-byte name and a version
        // SAFETY: as above, with room for `n` properties.
        unsafe { call(enumerate, &[0, addr_mut(&mut n), props.as_mut_ptr() as usize]) };
        let mut out = Vec::new();
        for i in 0..(n as usize).min(512) {
            let name = &props[i * 260..i * 260 + 256];
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            out.push(String::from_utf8_lossy(&name[..end]).into_owned());
        }
        Some(out)
    }

    /// Makes the instance, from the core's application info where it gives one.
    fn create_instance(&mut self, neg: Option<&VkNegotiation>) -> Result<(), Error> {
        #[cfg(target_os = "linux")]
        let _driver = crate::keep::Keep::new();
        let app_name = cstring("WittyPlay");
        let mut own = VkApplicationInfo {
            s_type: VK_STRUCT_APPLICATION_INFO,
            p_next: 0,
            p_application_name: app_name.as_ptr().cast(),
            application_version: 0,
            p_engine_name: app_name.as_ptr().cast(),
            engine_version: 0,
            api_version: VK_API_VERSION_11,
        };
        let mut app: *const VkApplicationInfo = &own;
        let mut raised;
        if let Some(n) = neg.filter(|n| n.get_application_info != 0) {
            // SAFETY: the core's `get_application_info()`.
            let p = unsafe { call(n.get_application_info, &[]) };
            if p != 0 {
                app = p as *const VkApplicationInfo;
                // SAFETY: the core's structure.
                let a = unsafe { &*app };
                if a.api_version < VK_API_VERSION_11 {
                    raised = VkApplicationInfo {
                        s_type: a.s_type,
                        p_next: a.p_next,
                        p_application_name: a.p_application_name,
                        application_version: a.application_version,
                        p_engine_name: a.p_engine_name,
                        engine_version: a.engine_version,
                        api_version: VK_API_VERSION_11,
                    };
                    app = &raised;
                    let _ = &mut raised;
                }
            }
        }
        let _ = &mut own;
        // The surface extensions, where the driver has them: some cores want a surface.
        let have = self.instance_extensions().unwrap_or_default();
        let wanted = surface::EXTENSIONS;
        let exts: Vec<std::ffi::CString> = wanted.iter().filter(|e| have.iter().any(|h| h == *e)).map(|e| cstring(e)).collect();
        let ptrs: Vec<usize> = exts.iter().map(|e| e.as_ptr() as usize).collect();
        let mut info = VkInstanceCreateInfo {
            s_type: VK_STRUCT_INSTANCE_CREATE_INFO,
            p_next: 0,
            flags: 0,
            p_application_info: app,
            enabled_layer_count: 0,
            pp_enabled_layer_names: 0,
            enabled_extension_count: 0,
            pp_enabled_extension_names: 0,
        };
        if ptrs.len() == wanted.len() && !ptrs.is_empty() {
            info.enabled_extension_count = ptrs.len() as u32;
            info.pp_enabled_extension_names = ptrs.as_ptr() as usize;
            self.surface_exts = true;
        }
        let mut instance = 0usize;
        // SAFETY: `vkCreateInstance(info, allocator, &instance)`; everything `info` points to lives
        // until it returns.
        let r = unsafe { call(self.f.create_instance, &[addr(&info), 0, addr_mut(&mut instance)]) } as i32;
        if r != VK_SUCCESS || instance == 0 {
            return Err(Error::no_vulkan(format!("vkCreateInstance failed ({r})")));
        }
        self.instance = instance;
        let get = |n: &str| self.instance_proc(instance, n);
        let mut f = self.f;
        f.load_instance(&get)?;
        self.f = f;
        WRAP_CREATE_DEVICE.store(self.f.create_device, Ordering::Release);
        Ok(())
    }

    fn gpus(&self) -> Vec<VkGpuInfo> {
        let mut n = 0u32;
        // SAFETY: `vkEnumeratePhysicalDevices(instance, &count, devices)`.
        unsafe { call(self.f.enumerate_physical_devices, &[self.instance, addr_mut(&mut n), 0]) };
        if n == 0 {
            return Vec::new();
        }
        n = n.min(VK_MAX_DEVICES);
        let mut handles = vec![0usize; n as usize];
        // SAFETY: as above, with room for `n` devices.
        unsafe { call(self.f.enumerate_physical_devices, &[self.instance, addr_mut(&mut n), handles.as_mut_ptr() as usize]) };
        let mut out = Vec::new();
        for &h in handles.iter().take(n as usize) {
            let mut props = [0u8; VK_PHYSICAL_DEVICE_PROPERTIES_SIZE];
            // SAFETY: `vkGetPhysicalDeviceProperties(gpu, &properties)`, given room for it.
            unsafe { call(self.f.get_physical_device_properties, &[h, props.as_mut_ptr() as usize]) };
            let name = &props[20..276];
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            out.push(VkGpuInfo {
                handle: h,
                kind: u32::from_ne_bytes([props[16], props[17], props[18], props[19]]),
                name: String::from_utf8_lossy(&name[..end]).into_owned(),
                api_version: u32::from_ne_bytes([props[0], props[1], props[2], props[3]]),
            });
        }
        out
    }

    fn graphics_family(&self, gpu: usize) -> Option<u32> {
        let mut n = 0u32;
        // SAFETY: `vkGetPhysicalDeviceQueueFamilyProperties(gpu, &count, properties)`.
        unsafe { call(self.f.get_physical_device_queue_family_properties, &[gpu, addr_mut(&mut n), 0]) };
        if n == 0 {
            return None;
        }
        let mut props = vec![VkQueueFamilyProperties::default(); n as usize];
        // SAFETY: as above, with room for `n` of them.
        unsafe { call(self.f.get_physical_device_queue_family_properties, &[gpu, addr_mut(&mut n), props.as_mut_ptr() as usize]) };
        props.iter().take(n as usize).position(|p| p.queue_flags & VK_QUEUE_GRAPHICS_BIT != 0 && p.queue_count > 0).map(|i| i as u32)
    }

    /// Makes the device: through the core's negotiation interface where it has one, so it gets the
    /// extensions and features it needs, or here.
    fn create_device(&mut self, neg: Option<&VkNegotiation>, g: &VkGpuInfo) -> Result<(), Error> {
        #[cfg(target_os = "linux")]
        let _driver = crate::keep::Keep::new();
        self.gpu = g.handle;
        // On the heap: the core calls back into the runner while it fills this in.
        let mut ctx = Box::<VkRetroContext>::default();
        let shim = vk_shim_for(self.f.get_instance_proc_addr);
        match neg {
            Some(n) if n.interface_version >= 2 && n.create_device2 != 0 => {
                // SAFETY: the core's `create_device2`, as libretro's header gives it.
                let ok = unsafe {
                    call(
                        n.create_device2,
                        &[
                            addr_mut(&mut *ctx),
                            self.instance,
                            g.handle,
                            self.surface as usize,
                            shim,
                            cb_device_wrapper as *const () as usize,
                            0,
                        ],
                    )
                } & 0xff
                    != 0;
                if !ok {
                    return Err(Error::no_vulkan("the core could not make its Vulkan device"));
                }
            }
            Some(n) if n.create_device != 0 => {
                // As the reference frontend calls it: empty lists of extensions and layers, and features with
                // none asked for, which some cores read without looking.
                let mut none = Box::new(CreateDeviceV1Args { names: [0], features: [0; VK_PHYSICAL_DEVICE_FEATURES_SIZE] });
                let names = none.names.as_mut_ptr() as usize;
                let feats = none.features.as_mut_ptr() as usize;
                // SAFETY: the core's `create_device`, as libretro's header gives it.
                let ok = unsafe {
                    call(
                        n.create_device,
                        &[addr_mut(&mut *ctx), self.instance, g.handle, self.surface as usize, shim, names, 0, names, 0, feats],
                    )
                } & 0xff
                    != 0;
                if !ok {
                    return Err(Error::no_vulkan("the core could not make its Vulkan device"));
                }
            }
            _ => {
                let family = self.graphics_family(g.handle).ok_or_else(|| Error::no_vulkan(format!("{} has no graphics queue", g.name)))?;
                // Every feature the card has, except robust buffer access, which costs speed and
                // which cores that need features ask for through negotiation.
                let mut feats = [0u8; VK_PHYSICAL_DEVICE_FEATURES_SIZE];
                // SAFETY: `vkGetPhysicalDeviceFeatures(gpu, &features)`, given room for it.
                unsafe { call(self.f.get_physical_device_features, &[g.handle, feats.as_mut_ptr() as usize]) };
                feats[..4].fill(0);
                let prio = 1.0f32;
                let q = VkDeviceQueueCreateInfo {
                    s_type: VK_STRUCT_DEVICE_QUEUE_CREATE_INFO,
                    p_next: 0,
                    flags: 0,
                    queue_family_index: family,
                    queue_count: 1,
                    p_queue_priorities: &prio,
                };
                let info = VkDeviceCreateInfo {
                    s_type: VK_STRUCT_DEVICE_CREATE_INFO,
                    p_next: 0,
                    flags: 0,
                    queue_create_info_count: 1,
                    p_queue_create_infos: &q,
                    enabled_layer_count: 0,
                    pp_enabled_layer_names: 0,
                    enabled_extension_count: 0,
                    pp_enabled_extension_names: 0,
                    p_enabled_features: feats.as_ptr() as usize,
                };
                // SAFETY: `vkCreateDevice(gpu, info, allocator, &device)`; everything `info` points
                // to lives until it returns.
                let r = unsafe { call(self.f.create_device, &[g.handle, addr(&info), 0, addr_mut(&mut ctx.device)]) } as i32;
                if r != VK_SUCCESS {
                    return Err(Error::no_vulkan(format!("vkCreateDevice failed ({r})")));
                }
                ctx.gpu = g.handle;
                ctx.queue_family_index = family;
                self.own_dev = true;
            }
        }
        if ctx.device == 0 {
            return Err(Error::no_vulkan("no device was made"));
        }
        if ctx.gpu != 0 {
            self.gpu = ctx.gpu;
        }
        self.device = ctx.device;
        self.family = ctx.queue_family_index;
        self.queue = ctx.queue;
        let get = |n: &str| self.device_proc(n);
        let mut f = self.f;
        f.load_device(&get)?;
        self.f = f;
        if self.queue == 0 {
            // SAFETY: `vkGetDeviceQueue(device, family, index, &queue)`.
            unsafe { call(self.f.get_device_queue, &[self.device, self.family as usize, 0, addr_mut(&mut self.queue)]) };
        }
        // SAFETY: `vkGetPhysicalDeviceMemoryProperties(gpu, &properties)`, given room for it.
        unsafe { call(self.f.get_physical_device_memory_properties, &[self.gpu, self.mem_props.as_mut_ptr() as usize]) };
        Ok(())
    }

    /// Makes the per-frame objects: a command buffer and a fence for each sync index.
    fn set_up(&mut self) -> Result<(), Error> {
        let pi = VkCommandPoolCreateInfo {
            s_type: VK_STRUCT_COMMAND_POOL_CREATE_INFO,
            p_next: 0,
            flags: VK_COMMAND_POOL_RESET_BUFFER,
            queue_family_index: self.family,
        };
        // SAFETY: Vulkan's functions, called as the specification says, with room for what they write.
        let r = unsafe { call(self.f.create_command_pool, &[self.device, addr(&pi), 0, addr_mut(&mut self.pool)]) } as i32;
        if r != VK_SUCCESS {
            return Err(Error::other(format!("vkCreateCommandPool failed ({r})")));
        }
        let mut cmds = [0usize; VK_SYNC_SLOTS];
        let ai = VkCommandBufferAllocateInfo {
            s_type: VK_STRUCT_COMMAND_BUFFER_ALLOC_INFO,
            p_next: 0,
            command_pool: self.pool,
            level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
            command_buffer_count: VK_SYNC_SLOTS as u32,
        };
        // SAFETY: as above.
        let r = unsafe { call(self.f.allocate_command_buffers, &[self.device, addr(&ai), cmds.as_mut_ptr() as usize]) } as i32;
        if r != VK_SUCCESS {
            return Err(Error::other(format!("vkAllocateCommandBuffers failed ({r})")));
        }
        let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (i, s) in st.slots.iter_mut().enumerate() {
            s.cmd = cmds[i];
            let fi = VkFenceCreateInfo { s_type: VK_STRUCT_FENCE_CREATE_INFO, p_next: 0, flags: VK_FENCE_CREATE_SIGNALED };
            // SAFETY: as above.
            let r = unsafe { call(self.f.create_fence, &[self.device, addr(&fi), 0, addr_mut(&mut s.fence)]) } as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkCreateFence failed ({r})")));
            }
        }
        drop(st);
        self.iface = VkInterface {
            interface_type: VK_HW_RENDER_INTERFACE_VULKAN,
            interface_version: VK_HW_RENDER_INTERFACE_VERSION,
            handle: 1,
            instance: self.instance,
            gpu: self.gpu,
            device: self.device,
            get_device_proc_addr: self.f.get_device_proc_addr,
            get_instance_proc_addr: vk_shim_for(self.f.get_instance_proc_addr),
            queue: self.queue,
            queue_index: self.family,
            set_image: cb_set_image as *const () as usize,
            get_sync_index: cb_get_sync_index as *const () as usize,
            get_sync_index_mask: cb_get_sync_index_mask as *const () as usize,
            set_command_buffers: cb_set_command_buffers as *const () as usize,
            wait_sync_index: cb_wait_sync_index as *const () as usize,
            lock_queue: cb_lock_queue as *const () as usize,
            unlock_queue: cb_unlock_queue as *const () as usize,
            set_signal_semaphore: cb_set_signal_semaphore as *const () as usize,
        };
        Ok(())
    }

    /// The core's presented image, and the semaphores to wait on before reading it.
    ///
    /// # Safety
    /// `sems` is null or the core's list of `num_sems` semaphores.
    pub(crate) unsafe fn set_image(&self, img: Option<&VkRetroImage>, num_sems: u32, sems: *const u64) {
        let mut st = self.lock_state();
        let Some(img) = img else {
            st.image = None;
            return;
        };
        if crate::flags::trace_on() {
            shim::note_set_image(img);
        }
        st.image = Some(*img);
        st.wait_sems.clear();
        if num_sems > 0 && !sems.is_null() {
            // SAFETY: the core's `num_sems` semaphores.
            st.wait_sems.extend_from_slice(unsafe { std::slice::from_raw_parts(sems, num_sems as usize) });
        }
    }

    /// The core asking for what the current sync index held before to be done with.
    fn wait_sync_index(&self) {
        let (fence, wait) = {
            let st = self.lock_state();
            let s = &st.slots[st.index as usize];
            (s.fence, s.submitted)
        };
        if wait {
            // SAFETY: `vkWaitForFences(device, 1, &fence, waitAll, timeout)`.
            unsafe { call(self.f.wait_for_fences, &[self.device, 1, addr(&fence), 1, VK_MAX_ARG]) };
        }
    }

    pub(crate) fn memory_type(&self, bits: u32, want: u32, avoid: u32) -> Option<u32> {
        let count = u32::from_ne_bytes([self.mem_props[0], self.mem_props[1], self.mem_props[2], self.mem_props[3]]);
        let mut best = None;
        for i in 0..count.min(32) {
            let at = 4 + 8 * i as usize;
            let flags = u32::from_ne_bytes([self.mem_props[at], self.mem_props[at + 1], self.mem_props[at + 2], self.mem_props[at + 3]]);
            if bits & (1 << i) == 0 || flags & want != want {
                continue;
            }
            if flags & avoid == 0 {
                return Some(i);
            }
            if best.is_none() {
                best = Some(i);
            }
        }
        best
    }

    /// Gives a slot a buffer the processor can read of at least `n` bytes, mapped for good.
    pub(crate) fn ensure_buffer(&self, s: &mut VkSlot, n: u64) -> Result<(), Error> {
        if s.buf != 0 && s.buf_size >= n {
            return Ok(());
        }
        self.free_buffer(s);
        let bi = VkBufferCreateInfo {
            s_type: VK_STRUCT_BUFFER_CREATE_INFO,
            p_next: 0,
            flags: 0,
            size: n,
            usage: VK_BUFFER_USAGE_TRANSFER_DST | VK_BUFFER_USAGE_STORAGE,
            sharing_mode: VK_SHARING_EXCLUSIVE,
            queue_family_index_count: 0,
            p_queue_family_indices: 0,
        };
        // SAFETY: Vulkan's functions, called as the specification says, with room for what they write.
        unsafe {
            let r = call(self.f.create_buffer, &[self.device, addr(&bi), 0, addr_mut(&mut s.buf)]) as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkCreateBuffer failed ({r})")));
            }
            let mut req = VkMemoryRequirements::default();
            call(self.f.get_buffer_memory_requirements, &[self.device, s.buf as usize, addr_mut(&mut req)]);
            // Cached memory reads fast; uncached memory, read a byte at a time by the processor, is slow.
            let t = self
                .memory_type(req.memory_type_bits, VK_MEMORY_HOST_VISIBLE | VK_MEMORY_HOST_COHERENT | VK_MEMORY_HOST_CACHED, 0)
                .or_else(|| self.memory_type(req.memory_type_bits, VK_MEMORY_HOST_VISIBLE | VK_MEMORY_HOST_COHERENT, 0))
                .ok_or_else(|| Error::other("no memory the processor can read"))?;
            let ai =
                VkMemoryAllocateInfo { s_type: VK_STRUCT_MEMORY_ALLOCATE_INFO, p_next: 0, allocation_size: req.size, memory_type_index: t };
            let r = call(self.f.allocate_memory, &[self.device, addr(&ai), 0, addr_mut(&mut s.buf_mem)]) as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkAllocateMemory failed ({r})")));
            }
            call(self.f.bind_buffer_memory, &[self.device, s.buf as usize, s.buf_mem as usize, 0]);
            let r = call(self.f.map_memory, &[self.device, s.buf_mem as usize, 0, VK_MAX_ARG, 0, addr_mut(&mut s.buf_mapped)]) as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkMapMemory failed ({r})")));
            }
        }
        s.buf_size = n;
        Ok(())
    }

    pub(crate) fn free_buffer(&self, s: &mut VkSlot) {
        // SAFETY: Vulkan's functions, on what this made.
        unsafe {
            if s.buf_mapped != 0 {
                call(self.f.unmap_memory, &[self.device, s.buf_mem as usize]);
                s.buf_mapped = 0;
            }
            if s.buf != 0 {
                call(self.f.destroy_buffer, &[self.device, s.buf as usize, 0]);
                s.buf = 0;
            }
            if s.buf_mem != 0 {
                call(self.f.free_memory, &[self.device, s.buf_mem as usize, 0]);
                s.buf_mem = 0;
            }
        }
        s.buf_size = 0;
    }

    /// Gives a slot an image in B8G8R8A8 to blit other formats into: the graphics card converts,
    /// rather than the processor afterwards.
    fn ensure_blit(&self, s: &mut VkSlot, w: u32, h: u32, format: u32) -> Result<(), Error> {
        if s.blit != 0 && s.blit_w == w && s.blit_h == h && s.blit_format == format {
            return Ok(());
        }
        self.free_blit(s);
        let ii = VkImageCreateInfo {
            s_type: VK_STRUCT_IMAGE_CREATE_INFO,
            p_next: 0,
            flags: 0,
            image_type: VK_IMAGE_TYPE_2D,
            format,
            extent: VkExtent3D { width: w, height: h, depth: 1 },
            mip_levels: 1,
            array_layers: 1,
            samples: VK_SAMPLE_COUNT_1,
            tiling: VK_TILING_OPTIMAL,
            usage: VK_IMAGE_USAGE_TRANSFER_SRC | VK_IMAGE_USAGE_TRANSFER_DST,
            sharing_mode: VK_SHARING_EXCLUSIVE,
            queue_family_index_count: 0,
            p_queue_family_indices: 0,
            initial_layout: VK_LAYOUT_UNDEFINED,
        };
        // SAFETY: Vulkan's functions, called as the specification says, with room for what they write.
        unsafe {
            let r = call(self.f.create_image, &[self.device, addr(&ii), 0, addr_mut(&mut s.blit)]) as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkCreateImage failed ({r})")));
            }
            let mut req = VkMemoryRequirements::default();
            call(self.f.get_image_memory_requirements, &[self.device, s.blit as usize, addr_mut(&mut req)]);
            let t =
                self.memory_type(req.memory_type_bits, 0, VK_MEMORY_HOST_VISIBLE).ok_or_else(|| Error::other("no memory for an image"))?;
            let ai =
                VkMemoryAllocateInfo { s_type: VK_STRUCT_MEMORY_ALLOCATE_INFO, p_next: 0, allocation_size: req.size, memory_type_index: t };
            let r = call(self.f.allocate_memory, &[self.device, addr(&ai), 0, addr_mut(&mut s.blit_mem)]) as i32;
            if r != VK_SUCCESS {
                return Err(Error::other(format!("vkAllocateMemory failed ({r})")));
            }
            call(self.f.bind_image_memory, &[self.device, s.blit as usize, s.blit_mem as usize, 0]);
        }
        s.blit_w = w;
        s.blit_h = h;
        s.blit_format = format;
        Ok(())
    }

    fn free_blit(&self, s: &mut VkSlot) {
        // SAFETY: Vulkan's functions, on what this made.
        unsafe {
            if s.blit != 0 {
                call(self.f.destroy_image, &[self.device, s.blit as usize, 0]);
                s.blit = 0;
            }
            if s.blit_mem != 0 {
                call(self.f.free_memory, &[self.device, s.blit_mem as usize, 0]);
                s.blit_mem = 0;
            }
        }
    }

    pub(crate) fn cmd_barrier(&self, cmd: usize, src: u32, dst: u32, b: &VkImageMemoryBarrier) {
        // SAFETY: `vkCmdPipelineBarrier` with one image barrier.
        unsafe { call(self.f.cmd_pipeline_barrier, &[cmd, src as usize, dst as usize, 0, 0, 0, 0, 0, 1, addr(b)]) };
    }

    /// Records a frame's copy, as B8G8R8A8, into the slot's buffer.
    #[allow(clippy::too_many_arguments)]
    fn record_copy(
        &self,
        cmd: usize,
        s: &mut VkSlot,
        img: u64,
        layout: u32,
        format: u32,
        sr: VkImageSubresourceRange,
        w: usize,
        h: usize,
    ) -> bool {
        let mut src = img;
        if layout != VK_LAYOUT_GENERAL {
            let b = barrier(
                img,
                sr,
                layout,
                VK_LAYOUT_TRANSFER_SRC,
                VK_ACCESS_COLOR_ATTACHMENT_WRITE | VK_ACCESS_MEMORY_WRITE,
                VK_ACCESS_TRANSFER_READ,
            );
            self.cmd_barrier(cmd, VK_STAGE_ALL_COMMANDS, VK_STAGE_TRANSFER, &b);
        }
        let mut src_layout = if layout == VK_LAYOUT_GENERAL { VK_LAYOUT_GENERAL } else { VK_LAYOUT_TRANSFER_SRC };
        let mut layers = VkImageSubresourceLayers {
            aspect_mask: VK_ASPECT_COLOR,
            mip_level: sr.base_mip_level,
            base_array_layer: sr.base_array_layer,
            layer_count: 1,
        };
        if format != VK_FORMAT_B8G8R8A8_UNORM && format != VK_FORMAT_B8G8R8A8_SRGB {
            // The card converts to B8G8R8A8 by blitting into an image of that format: an sRGB frame
            // into an sRGB one, so nothing changes but the order of the channels.
            let dst_format = if format == VK_FORMAT_R8G8B8A8_SRGB { VK_FORMAT_B8G8R8A8_SRGB } else { VK_FORMAT_B8G8R8A8_UNORM };
            if self.ensure_blit(s, w as u32, h as u32, dst_format).is_err() {
                return false;
            }
            let one = VkImageSubresourceRange {
                aspect_mask: VK_ASPECT_COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            };
            let b = barrier(s.blit, one, VK_LAYOUT_UNDEFINED, VK_LAYOUT_TRANSFER_DST, 0, VK_ACCESS_TRANSFER_WRITE);
            self.cmd_barrier(cmd, VK_STAGE_TOP_OF_PIPE, VK_STAGE_TRANSFER, &b);
            let region = VkImageBlit {
                src_subresource: layers,
                src_offsets: [VkOffset3D { x: 0, y: 0, z: 0 }, VkOffset3D { x: w as i32, y: h as i32, z: 1 }],
                dst_subresource: VkImageSubresourceLayers {
                    aspect_mask: VK_ASPECT_COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                dst_offsets: [VkOffset3D { x: 0, y: 0, z: 0 }, VkOffset3D { x: w as i32, y: h as i32, z: 1 }],
            };
            // SAFETY: `vkCmdBlitImage(cmd, src, srcLayout, dst, dstLayout, 1, &region, filter)`.
            unsafe {
                call(
                    self.f.cmd_blit_image,
                    &[
                        cmd,
                        img as usize,
                        src_layout as usize,
                        s.blit as usize,
                        VK_LAYOUT_TRANSFER_DST as usize,
                        1,
                        addr(&region),
                        VK_FILTER_NEAREST as usize,
                    ],
                );
            }
            let b = barrier(s.blit, one, VK_LAYOUT_TRANSFER_DST, VK_LAYOUT_TRANSFER_SRC, VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_TRANSFER_READ);
            self.cmd_barrier(cmd, VK_STAGE_TRANSFER, VK_STAGE_TRANSFER, &b);
            src = s.blit;
            src_layout = VK_LAYOUT_TRANSFER_SRC;
            layers = VkImageSubresourceLayers { aspect_mask: VK_ASPECT_COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        }
        let region = VkBufferImageCopy {
            image_subresource: layers,
            image_extent: VkExtent3D { width: w as u32, height: h as u32, depth: 1 },
            ..Default::default()
        };
        // SAFETY: `vkCmdCopyImageToBuffer(cmd, image, layout, buffer, 1, &region)`.
        unsafe { call(self.f.cmd_copy_image_to_buffer, &[cmd, src as usize, src_layout as usize, s.buf as usize, 1, addr(&region)]) };
        if layout != VK_LAYOUT_GENERAL {
            let b = barrier(
                img,
                sr,
                VK_LAYOUT_TRANSFER_SRC,
                layout,
                VK_ACCESS_TRANSFER_READ,
                VK_ACCESS_SHADER_READ | VK_ACCESS_COLOR_ATTACHMENT_WRITE,
            );
            self.cmd_barrier(cmd, VK_STAGE_TRANSFER, VK_STAGE_ALL_COMMANDS, &b);
        }
        true
    }

    /// Copies the frame the core presented with `set_image` into the current sync index's buffer,
    /// after whatever the core has submitted, and moves on to the next index. It waits for nothing:
    /// the frame is handed over by `collect`. It can be called from whichever thread the core
    /// presents from.
    pub(crate) fn start_read(&self, w: usize, h: usize) {
        let mut guard = self.lock_state();
        let st = &mut *guard;
        let Some(image) = st.image else { return };
        if st.gone || w == 0 || h == 0 {
            return;
        }
        let (img, layout, format) = (image.create_info.image, image.layout, image.create_info.format);
        let mut sr = image.create_info.subresource_range;
        if sr.level_count == 0 {
            sr.level_count = 1;
        }
        if sr.layer_count == 0 {
            sr.layer_count = 1;
        }
        let index = st.index as usize;
        let mut s = st.slots[index];
        // The slot's last frame went two frames ago; it has to be done before its buffer is reused.
        if s.submitted {
            // SAFETY: `vkWaitForFences(device, 1, &fence, waitAll, timeout)`.
            unsafe { call(self.f.wait_for_fences, &[self.device, 1, addr(&s.fence), 1, VK_MAX_ARG]) };
        }
        let cmd = s.cmd;
        let bi = VkCommandBufferBeginInfo {
            s_type: VK_STRUCT_COMMAND_BUFFER_BEGIN_INFO,
            p_next: 0,
            flags: VK_COMMAND_BUFFER_ONE_TIME_SUBMIT,
            p_inheritance_info: 0,
        };
        // SAFETY: Vulkan's command buffer calls, on this slot's own buffer.
        unsafe {
            call(self.f.reset_command_buffer, &[cmd, 0]);
            call(self.f.begin_command_buffer, &[cmd, addr(&bi)]);
        }
        let (mut out_format, mut out_w, mut out_h) = (FORMAT_XRGB8888, w, h);
        let mut recorded = false;
        // NV12 on the card where the shader could be made: a third of the bytes come back, as the
        // encoder takes them (nv12.rs).
        if let Some(n) = self.nv12.as_ref()
            && image.image_view != 0
        {
            let (ow, oh) = ((w + 3) & !3, (h + 1) & !1);
            if self.ensure_buffer(&mut s, frame_size(FORMAT_NV12, ow, oh) as u64).is_ok() {
                n.record(self, cmd, &s, &image, index, w, h, ow, oh);
                out_format = FORMAT_NV12;
                out_w = ow;
                out_h = oh;
                recorded = true;
            }
        }
        if !recorded
            && (self.ensure_buffer(&mut s, w as u64 * h as u64 * 4).is_err()
                || !self.record_copy(cmd, &mut s, img, layout, format, sr, w, h))
        {
            st.slots[index] = s;
            // SAFETY: `vkEndCommandBuffer(cmd)`.
            unsafe { call(self.f.end_command_buffer, &[cmd]) };
            return;
        }
        // SAFETY: `vkEndCommandBuffer(cmd)`.
        unsafe { call(self.f.end_command_buffer, &[cmd]) };

        let mut cmds = std::mem::take(&mut st.submit_cmds);
        cmds.clear();
        cmds.extend_from_slice(&st.cmds);
        cmds.push(cmd);
        let mut si = VkSubmitInfo {
            s_type: VK_STRUCT_SUBMIT_INFO,
            p_next: 0,
            wait_semaphore_count: 0,
            p_wait_semaphores: 0,
            p_wait_dst_stage_mask: 0,
            command_buffer_count: cmds.len() as u32,
            p_command_buffers: cmds.as_ptr() as usize,
            signal_semaphore_count: 0,
            p_signal_semaphores: 0,
        };
        let mut stages = std::mem::take(&mut st.stages);
        if st.cmds.is_empty() && !st.wait_sems.is_empty() {
            stages.clear();
            stages.resize(st.wait_sems.len(), VK_STAGE_TRANSFER);
            si.wait_semaphore_count = st.wait_sems.len() as u32;
            si.p_wait_semaphores = st.wait_sems.as_ptr() as usize;
            si.p_wait_dst_stage_mask = stages.as_ptr() as usize;
        }
        let signal = st.signal;
        if signal != 0 {
            si.signal_semaphore_count = 1;
            si.p_signal_semaphores = addr(&signal);
        }
        // SAFETY: `vkResetFences`, then `vkQueueSubmit(queue, 1, &submit, fence)`; everything the
        // submission points to lives until it returns, and the queue is the core's, so it is locked.
        let r = unsafe {
            call(self.f.reset_fences, &[self.device, 1, addr(&s.fence)]);
            self.queue_lock.lock();
            let r = call(self.f.queue_submit, &[self.queue, 1, addr(&si), s.fence as usize]) as i32;
            self.queue_lock.unlock();
            r
        };
        // A semaphore is waited on once; the command buffers are submitted once.
        st.wait_sems.clear();
        st.cmds.clear();
        st.signal = 0;
        st.submit_cmds = cmds;
        st.stages = stages;
        if r != VK_SUCCESS {
            s.submitted = false;
            s.pending = false;
            st.slots[index] = s;
            return;
        }
        st.seq += 1;
        s.submitted = true;
        s.pending = true;
        s.seq = st.seq;
        s.w = out_w;
        s.h = out_h;
        s.format = out_format;
        st.slots[index] = s;
        st.index = (st.index + 1) % VK_SYNC_SLOTS as u32;
    }

    /// Hands over the newest frame the card has finished, and says whether one is still on its way.
    /// Frames older than the one handed over are left out: the newest is what a player should see.
    /// A core that presents from a thread of its own has always just submitted another by the time
    /// this looks, so it's the newest finished frame that goes, not the newest asked for. When none
    /// has finished, it waits at most `wait` for the oldest. It runs on the core's thread.
    pub(crate) fn collect(&self, h: &mut Handlers, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            let mut st = self.lock_state();
            let mut done: Option<usize> = None;
            let mut any_pending = false;
            for i in 0..VK_SYNC_SLOTS {
                let s = st.slots[i];
                if !s.pending {
                    continue;
                }
                any_pending = true;
                if let Some(d) = done
                    && s.seq < st.slots[d].seq
                {
                    continue;
                }
                // SAFETY: `vkGetFenceStatus(device, fence)`.
                if unsafe { call(self.f.get_fence_status, &[self.device, s.fence as usize]) } as i32 == VK_SUCCESS {
                    done = Some(i);
                }
            }
            let Some(d) = done else {
                drop(st);
                if !any_pending || Instant::now() >= deadline {
                    return any_pending;
                }
                std::thread::sleep(GL_POLL_STEP);
                continue;
            };
            let s = st.slots[d];
            for o in &mut st.slots {
                if o.pending && o.seq <= s.seq {
                    o.pending = false;
                }
            }
            let n = frame_size(s.format, s.w, s.h);
            let mut copied = std::mem::take(&mut st.copied);
            if copied.len() < n {
                copied.resize(n, 0);
            }
            // Out of the mapped memory now, so the slot can be reused as soon as the lock is let go.
            // SAFETY: the buffer is mapped, and holds at least this frame.
            copied[..n].copy_from_slice(unsafe { std::slice::from_raw_parts(s.buf_mapped as *const u8, n) });
            drop(st);
            let (w, ht, format) = (s.w as i32, s.h as i32, s.format);
            if let Some(send) = h.video_ready.as_mut().or(h.video.as_mut()) {
                send(&copied[..n], w, ht, w * bytes_per_pixel(format) as i32, format);
            }
            self.lock_state().copied = copied;
            return false;
        }
    }

    /// Lets go of everything, the device, and the instance.
    pub(crate) fn destroy(&self) {
        if self.destroyed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.lock_state().gone = true;
        // SAFETY: Vulkan's functions, on what this made, after the device is idle.
        unsafe {
            if self.device != 0 && self.f.device_wait_idle != 0 {
                self.queue_lock.lock();
                call(self.f.device_wait_idle, &[self.device]);
                self.queue_lock.unlock();
            }
            if let Some(n) = self.nv12.as_ref() {
                n.destroy(self);
            }
            if self.device != 0 && self.f.destroy_fence != 0 {
                let mut st = self.lock_state();
                for slot in st.slots.iter_mut() {
                    let mut s = *slot;
                    self.free_buffer(&mut s);
                    self.free_blit(&mut s);
                    if s.fence != 0 {
                        call(self.f.destroy_fence, &[self.device, s.fence as usize, 0]);
                        s.fence = 0;
                    }
                    *slot = s;
                }
                drop(st);
                if self.pool != 0 {
                    call(self.f.destroy_command_pool, &[self.device, self.pool as usize, 0]);
                }
            }
            if self.device != 0 {
                if self.own_dev && self.f.destroy_device != 0 {
                    call(self.f.destroy_device, &[self.device, 0]);
                } else if let Some(n) = self.neg.filter(|n| n.destroy_device != 0) {
                    call(n.destroy_device, &[]);
                } else if self.f.destroy_device != 0 {
                    call(self.f.destroy_device, &[self.device, 0]);
                }
            }
            if self.surface != 0 {
                let destroy = self.instance_proc(self.instance, "vkDestroySurfaceKHR");
                if destroy != 0 {
                    call(destroy, &[self.instance, self.surface as usize, 0]);
                }
            }
            surface::destroy_window(self.window);
            if self.instance != 0 && self.f.destroy_instance != 0 {
                call(self.f.destroy_instance, &[self.instance, 0]);
            }
        }
        let mut cur = VK_CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cur.as_ref().is_some_and(|c| std::ptr::eq(Arc::as_ptr(c), self)) {
            *cur = None;
        }
    }
}

/// Makes a device for a core, or says why it can't.
pub(crate) fn new_vk_out(neg: Option<VkNegotiation>) -> Result<Arc<VkOut>, Error> {
    if std::mem::size_of::<usize>() != 8 {
        return Err(Error::no_vulkan("offered on 64-bit systems only"));
    }
    let lib = open_vulkan_loader().map_err(Error::no_vulkan)?;
    let mut v = VkOut::load(lib)?;
    v.neg = neg;
    if let Err(e) = build(&mut v, neg.as_ref()) {
        v.destroy();
        return Err(e);
    }
    let v = Arc::new(v);
    *VK_CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(v.clone());
    Ok(v)
}

fn build(v: &mut VkOut, neg: Option<&VkNegotiation>) -> Result<(), Error> {
    v.create_instance(neg)?;
    let g = pick_gpu(&v.gpus()).ok_or_else(|| Error::no_vulkan("Vulkan here is only the processor's"))?;
    v.renderer = format!("{} (Vulkan)", g.name);
    // A surface for the cores that want one (some need it to present); without one they can't
    // present, so for them it's the same as no Vulkan, and they'd better have OpenGL. Others don't
    // mind.
    if v.surface_exts {
        let _ = surface::create(v);
    }
    v.create_device(neg, &g)?;
    v.set_up()?;
    if nv12_wanted() {
        match VkNv12::new(v) {
            Ok(n) => v.nv12 = Some(n),
            Err(e) => v.nv12_problem = e.to_string(),
        }
    }
    Ok(())
}

/// Names the Vulkan card a core would be given, checked once, without making a device: an
/// instance and the list of cards.
pub(crate) fn vk_probe() -> Result<String, Error> {
    static PROBE: OnceLock<Result<String, Error>> = OnceLock::new();
    PROBE
        .get_or_init(|| {
            if std::mem::size_of::<usize>() != 8 {
                return Err(Error::no_vulkan("offered on 64-bit systems only"));
            }
            let lib = open_vulkan_loader().map_err(Error::no_vulkan)?;
            let mut v = VkOut::load(lib)?;
            let r = (|| {
                v.create_instance(None)?;
                let g = pick_gpu(&v.gpus()).ok_or_else(|| Error::no_vulkan("Vulkan here is only the processor's"))?;
                Ok(g.name)
            })();
            v.destroy();
            r
        })
        .clone()
}

/// Says whether a Vulkan card can be had here at all.
pub(crate) fn vk_usable() -> Result<(), Error> {
    vk_probe().map(|_| ())
}

#[cfg(test)]
mod tests;
