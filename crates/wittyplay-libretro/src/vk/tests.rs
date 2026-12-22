use super::*;
use std::cell::RefCell;
use std::mem::{offset_of, size_of};
use std::rc::Rc;

/// The structures `mod.rs` lays out by hand, against what GCC gives on x86-64 with `vulkan.h`,
/// `libretro.h` and `libretro_vulkan.h`. A mistake here would hand a core, or the driver, fields in
/// the wrong places.
#[test]
fn vulkan_layouts() {
    if size_of::<usize>() != 8 {
        return; // laid out for 64-bit systems
    }
    let cases: &[(&str, usize, usize)] = &[
        ("VkApplicationInfo", size_of::<VkApplicationInfo>(), 48),
        ("VkApplicationInfo.apiVersion", offset_of!(VkApplicationInfo, api_version), 44),
        ("VkInstanceCreateInfo", size_of::<VkInstanceCreateInfo>(), 64),
        ("VkInstanceCreateInfo.ppEnabledExtensionNames", offset_of!(VkInstanceCreateInfo, pp_enabled_extension_names), 56),
        ("VkQueueFamilyProperties", size_of::<VkQueueFamilyProperties>(), 24),
        ("VkDeviceQueueCreateInfo", size_of::<VkDeviceQueueCreateInfo>(), 40),
        ("VkDeviceQueueCreateInfo.pQueuePriorities", offset_of!(VkDeviceQueueCreateInfo, p_queue_priorities), 32),
        ("VkDeviceCreateInfo", size_of::<VkDeviceCreateInfo>(), 72),
        ("VkDeviceCreateInfo.pEnabledFeatures", offset_of!(VkDeviceCreateInfo, p_enabled_features), 64),
        ("VkCommandPoolCreateInfo", size_of::<VkCommandPoolCreateInfo>(), 24),
        ("VkCommandBufferAllocateInfo", size_of::<VkCommandBufferAllocateInfo>(), 32),
        ("VkCommandBufferAllocateInfo.commandBufferCount", offset_of!(VkCommandBufferAllocateInfo, command_buffer_count), 28),
        ("VkCommandBufferBeginInfo", size_of::<VkCommandBufferBeginInfo>(), 32),
        ("VkFenceCreateInfo", size_of::<VkFenceCreateInfo>(), 24),
        ("VkBufferCreateInfo", size_of::<VkBufferCreateInfo>(), 56),
        ("VkBufferCreateInfo.size", offset_of!(VkBufferCreateInfo, size), 24),
        ("VkBufferCreateInfo.pQueueFamilyIndices", offset_of!(VkBufferCreateInfo, p_queue_family_indices), 48),
        ("VkMemoryRequirements", size_of::<VkMemoryRequirements>(), 24),
        ("VkMemoryAllocateInfo", size_of::<VkMemoryAllocateInfo>(), 32),
        ("VkMemoryAllocateInfo.memoryTypeIndex", offset_of!(VkMemoryAllocateInfo, memory_type_index), 24),
        ("VkImageCreateInfo", size_of::<VkImageCreateInfo>(), 88),
        ("VkImageCreateInfo.extent", offset_of!(VkImageCreateInfo, extent), 28),
        ("VkImageCreateInfo.initialLayout", offset_of!(VkImageCreateInfo, initial_layout), 80),
        ("VkImageMemoryBarrier", size_of::<VkImageMemoryBarrier>(), 72),
        ("VkImageMemoryBarrier.image", offset_of!(VkImageMemoryBarrier, image), 40),
        ("VkImageMemoryBarrier.subresourceRange", offset_of!(VkImageMemoryBarrier, subresource_range), 48),
        ("VkImageViewCreateInfo", size_of::<VkImageViewCreateInfo>(), 80),
        ("VkImageViewCreateInfo.image", offset_of!(VkImageViewCreateInfo, image), 24),
        ("VkImageViewCreateInfo.format", offset_of!(VkImageViewCreateInfo, format), 36),
        ("VkImageViewCreateInfo.subresourceRange", offset_of!(VkImageViewCreateInfo, subresource_range), 56),
        ("retro_vulkan_image", size_of::<VkRetroImage>(), 96),
        ("retro_vulkan_image.image_layout", offset_of!(VkRetroImage, layout), 8),
        ("retro_vulkan_image.create_info", offset_of!(VkRetroImage, create_info), 16),
        ("VkBufferImageCopy", size_of::<VkBufferImageCopy>(), 56),
        ("VkBufferImageCopy.imageOffset", offset_of!(VkBufferImageCopy, image_offset), 32),
        ("VkBufferImageCopy.imageExtent", offset_of!(VkBufferImageCopy, image_extent), 44),
        ("VkImageBlit", size_of::<VkImageBlit>(), 80),
        ("VkImageBlit.dstSubresource", offset_of!(VkImageBlit, dst_subresource), 40),
        ("VkSubmitInfo", size_of::<VkSubmitInfo>(), 72),
        ("VkSubmitInfo.pWaitSemaphores", offset_of!(VkSubmitInfo, p_wait_semaphores), 24),
        ("VkSubmitInfo.pSignalSemaphores", offset_of!(VkSubmitInfo, p_signal_semaphores), 64),
        ("retro_vulkan_context", size_of::<VkRetroContext>(), 48),
        ("retro_vulkan_context.queue_family_index", offset_of!(VkRetroContext, queue_family_index), 24),
        ("retro_vulkan_context.presentation_queue_family_index", offset_of!(VkRetroContext, presentation_queue_family_index), 40),
        ("retro_hw_render_context_negotiation_interface_vulkan", size_of::<VkNegotiation>(), 48),
        ("retro_hw_render_context_negotiation_interface_vulkan.create_device2", offset_of!(VkNegotiation, create_device2), 40),
        ("retro_hw_render_interface_vulkan", size_of::<VkInterface>(), 136),
        ("retro_hw_render_interface_vulkan.queue_index", offset_of!(VkInterface, queue_index), 64),
        ("retro_hw_render_interface_vulkan.set_image", offset_of!(VkInterface, set_image), 72),
        ("retro_hw_render_interface_vulkan.set_signal_semaphore", offset_of!(VkInterface, set_signal_semaphore), 128),
    ];
    for (name, got, want) in cases {
        assert_eq!(got, want, "{name}: {got}, C has {want}");
    }
    const {
        assert!(
            VK_PHYSICAL_DEVICE_PROPERTIES_SIZE == 824
                && VK_PHYSICAL_DEVICE_FEATURES_SIZE == 220
                && VK_PHYSICAL_DEVICE_MEM_PROPS_SIZE == 520,
            "the sizes of the structures read as bytes are wrong"
        );
    }
}

#[test]
fn pick_gpu_prefers_a_card_of_its_own() {
    let g = |kind, name: &str| VkGpuInfo { handle: 0, kind, name: name.into(), api_version: 0 };
    let (cpu, igpu, dgpu) =
        (g(VK_DEVICE_TYPE_CPU, "llvmpipe"), g(VK_DEVICE_TYPE_INTEGRATED, "Intel"), g(VK_DEVICE_TYPE_DISCRETE, "NVIDIA"));
    assert_eq!(pick_gpu(&[cpu.clone(), igpu.clone(), dgpu]).map(|g| g.name), Some("NVIDIA".into()), "a card of its own comes first");
    assert_eq!(pick_gpu(&[cpu.clone(), igpu]).map(|g| g.name), Some("Intel".into()), "then one built in");
    let _lock = crate::tests_support::exclusive();
    assert!(pick_gpu(&[cpu]).is_none(), "the processor's Vulkan is never chosen: OpenGL keeps that case");
}

/// Makes a device, using the processor's Vulkan where there's no card (a Linux machine's software
/// driver), or `None` where Vulkan isn't offered.
fn make_device() -> Option<Arc<VkOut>> {
    VK_TEST_ON_CPU.store(true, Ordering::Relaxed);
    match new_vk_out(None) {
        Ok(v) => Some(v),
        Err(e) if e.is_no_vulkan() => {
            eprintln!("skipped: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// Makes a `w` by `h` image in `format`, red in its top half and blue below, in the general layout,
/// as a core might hand one over.
fn test_image(v: &VkOut, format: u32, w: usize, h: usize) -> (u64, u64) {
    let (mut img, mut mem) = (0u64, 0u64);
    let ii = VkImageCreateInfo {
        s_type: VK_STRUCT_IMAGE_CREATE_INFO,
        p_next: 0,
        flags: 0,
        image_type: VK_IMAGE_TYPE_2D,
        format,
        extent: VkExtent3D { width: w as u32, height: h as u32, depth: 1 },
        mip_levels: 1,
        array_layers: 1,
        samples: VK_SAMPLE_COUNT_1,
        tiling: VK_TILING_OPTIMAL,
        usage: VK_IMAGE_USAGE_TRANSFER_SRC | VK_IMAGE_USAGE_TRANSFER_DST | 0x4, // SAMPLED, as libretro asks of a core's
        sharing_mode: VK_SHARING_EXCLUSIVE,
        queue_family_index_count: 0,
        p_queue_family_indices: 0,
        initial_layout: VK_LAYOUT_UNDEFINED,
    };
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (r, b) = if y >= h / 2 { (0u8, 0xffu8) } else { (0xff, 0) };
            let p = &mut px[(y * w + x) * 4..];
            if format == 64 {
                let (r, b) = (u32::from(r), u32::from(b));
                let val = r << 2 | r >> 6 | (b << 2 | b >> 6) << 20 | 3 << 30;
                p[..4].copy_from_slice(&val.to_le_bytes());
            } else if format == VK_FORMAT_B8G8R8A8_UNORM {
                p[..4].copy_from_slice(&[b, 0, r, 0xff]);
            } else {
                p[..4].copy_from_slice(&[r, 0, b, 0xff]);
            }
        }
    }
    let n = (w * h * 4) as u64;
    let (mut buf, mut buf_mem, mut mapped) = (0u64, 0u64, 0usize);
    let cmd = v.lock_state().slots[VK_SYNC_SLOTS - 1].cmd;
    let fence = v.lock_state().slots[VK_SYNC_SLOTS - 1].fence;
    // SAFETY: Vulkan's functions, called as the specification says, with room for what they write.
    unsafe {
        assert_eq!(call(v.f.create_image, &[v.device, addr(&ii), 0, addr_mut(&mut img)]) as i32, VK_SUCCESS, "vkCreateImage");
        let mut req = VkMemoryRequirements::default();
        call(v.f.get_image_memory_requirements, &[v.device, img as usize, addr_mut(&mut req)]);
        let mt = v.memory_type(req.memory_type_bits, 0, VK_MEMORY_HOST_VISIBLE).unwrap();
        let ai =
            VkMemoryAllocateInfo { s_type: VK_STRUCT_MEMORY_ALLOCATE_INFO, p_next: 0, allocation_size: req.size, memory_type_index: mt };
        call(v.f.allocate_memory, &[v.device, addr(&ai), 0, addr_mut(&mut mem)]);
        call(v.f.bind_image_memory, &[v.device, img as usize, mem as usize, 0]);

        // The pixels, through a buffer the processor can write and the card read.
        let bi = VkBufferCreateInfo {
            s_type: VK_STRUCT_BUFFER_CREATE_INFO,
            p_next: 0,
            flags: 0,
            size: n,
            usage: 0x1 | VK_BUFFER_USAGE_TRANSFER_DST,
            sharing_mode: VK_SHARING_EXCLUSIVE,
            queue_family_index_count: 0,
            p_queue_family_indices: 0,
        };
        call(v.f.create_buffer, &[v.device, addr(&bi), 0, addr_mut(&mut buf)]);
        let mut breq = VkMemoryRequirements::default();
        call(v.f.get_buffer_memory_requirements, &[v.device, buf as usize, addr_mut(&mut breq)]);
        let bt = v.memory_type(breq.memory_type_bits, VK_MEMORY_HOST_VISIBLE | VK_MEMORY_HOST_COHERENT, 0).unwrap();
        let bai =
            VkMemoryAllocateInfo { s_type: VK_STRUCT_MEMORY_ALLOCATE_INFO, p_next: 0, allocation_size: breq.size, memory_type_index: bt };
        call(v.f.allocate_memory, &[v.device, addr(&bai), 0, addr_mut(&mut buf_mem)]);
        call(v.f.bind_buffer_memory, &[v.device, buf as usize, buf_mem as usize, 0]);
        call(v.f.map_memory, &[v.device, buf_mem as usize, 0, VK_MAX_ARG, 0, addr_mut(&mut mapped)]);
        std::ptr::copy_nonoverlapping(px.as_ptr(), mapped as *mut u8, px.len());

        call(v.f.reset_command_buffer, &[cmd, 0]);
        let begin = VkCommandBufferBeginInfo {
            s_type: VK_STRUCT_COMMAND_BUFFER_BEGIN_INFO,
            p_next: 0,
            flags: VK_COMMAND_BUFFER_ONE_TIME_SUBMIT,
            p_inheritance_info: 0,
        };
        call(v.f.begin_command_buffer, &[cmd, addr(&begin)]);
        let rng = VkImageSubresourceRange {
            aspect_mask: VK_ASPECT_COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let b = barrier(img, rng, VK_LAYOUT_UNDEFINED, VK_LAYOUT_TRANSFER_DST, 0, VK_ACCESS_TRANSFER_WRITE);
        v.cmd_barrier(cmd, VK_STAGE_TOP_OF_PIPE, VK_STAGE_TRANSFER, &b);
        let region = VkBufferImageCopy {
            image_subresource: VkImageSubresourceLayers { aspect_mask: VK_ASPECT_COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 },
            image_extent: VkExtent3D { width: w as u32, height: h as u32, depth: 1 },
            ..Default::default()
        };
        call(v.f.cmd_copy_buffer_to_image, &[cmd, buf as usize, img as usize, VK_LAYOUT_TRANSFER_DST as usize, 1, addr(&region)]);
        let b = barrier(img, rng, VK_LAYOUT_TRANSFER_DST, VK_LAYOUT_GENERAL, VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_TRANSFER_READ);
        v.cmd_barrier(cmd, VK_STAGE_TRANSFER, VK_STAGE_TRANSFER, &b);
        call(v.f.end_command_buffer, &[cmd]);
        let si = VkSubmitInfo {
            s_type: VK_STRUCT_SUBMIT_INFO,
            p_next: 0,
            wait_semaphore_count: 0,
            p_wait_semaphores: 0,
            p_wait_dst_stage_mask: 0,
            command_buffer_count: 1,
            p_command_buffers: addr(&cmd),
            signal_semaphore_count: 0,
            p_signal_semaphores: 0,
        };
        call(v.f.reset_fences, &[v.device, 1, addr(&fence)]);
        call(v.f.queue_submit, &[v.queue, 1, addr(&si), fence as usize]);
        call(v.f.wait_for_fences, &[v.device, 1, addr(&fence), 1, VK_MAX_ARG]);
        call(v.f.unmap_memory, &[v.device, buf_mem as usize]);
        call(v.f.destroy_buffer, &[v.device, buf as usize, 0]);
        call(v.f.free_memory, &[v.device, buf_mem as usize, 0]);
    }
    (img, mem)
}

fn make_view(v: &VkOut, img: u64, format: u32) -> u64 {
    let ci = VkImageViewCreateInfo {
        s_type: VK_STRUCT_IMAGE_VIEW_CREATE_INFO,
        image: img,
        view_type: 1,
        format,
        subresource_range: VkImageSubresourceRange {
            aspect_mask: VK_ASPECT_COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        ..Default::default()
    };
    let mut view = 0u64;
    // SAFETY: `vkCreateImageView(device, info, allocator, &view)`.
    let r = unsafe { call(v.f.create_image_view, &[v.device, addr(&ci), 0, addr_mut(&mut view)]) } as i32;
    assert_eq!(r, VK_SUCCESS, "vkCreateImageView");
    view
}

fn retro_image(img: u64, view: u64, format: u32) -> VkRetroImage {
    VkRetroImage {
        image_view: view,
        layout: VK_LAYOUT_GENERAL,
        create_info: VkImageViewCreateInfo {
            image: img,
            format,
            subresource_range: VkImageSubresourceRange {
                aspect_mask: VK_ASPECT_COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            ..Default::default()
        },
    }
}

type Got = Rc<RefCell<Option<(Vec<u8>, i32, i32, i32)>>>;

/// Collects until a frame comes, for up to five seconds.
fn wait_for_frame(v: &VkOut, ready: bool) -> Option<(Vec<u8>, i32, i32, i32)> {
    let got: Got = Rc::default();
    let g = got.clone();
    let f: wittyplay_engine::VideoFn = Box::new(move |d, w, h, _, fm| *g.borrow_mut() = Some((d.to_vec(), w, h, fm)));
    let mut h = Handlers::default();
    if ready {
        h.video_ready = Some(f);
    } else {
        h.video = Some(f);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while got.borrow().is_none() && Instant::now() < deadline {
        v.collect(&mut h, Duration::from_secs(1));
    }
    got.borrow_mut().take()
}

fn free_image(v: &VkOut, img: u64, mem: u64) {
    // SAFETY: Vulkan's functions, on what the test made.
    unsafe {
        call(v.f.destroy_image, &[v.device, img as usize, 0]);
        call(v.f.free_memory, &[v.device, mem as usize, 0]);
    }
}

/// A frame drawn with Vulkan comes back through the same path a core's does: an image in the layout
/// a core leaves it in, copied, blitted where its format isn't B8G8R8A8, and handed over the right
/// way up. Needs a Vulkan card; skips without one.
#[test]
fn vulkan_read_back() {
    let _lock = crate::tests_support::exclusive();
    let made = make_device();
    VK_TEST_ON_CPU.store(false, Ordering::Relaxed);
    let Some(v) = made else { return };
    eprintln!("on {}", v.renderer);
    // R8G8B8A8_UNORM and A2B10G10R10_UNORM_PACK32 are formats some cores' renderers draw in.
    for format in [VK_FORMAT_B8G8R8A8_UNORM, 37, 64] {
        let (img, mem) = test_image(&v, format, 32, 16);
        // SAFETY: no semaphores.
        unsafe { v.set_image(Some(&retro_image(img, 0, format)), 0, std::ptr::null()) };
        v.start_read(32, 16);
        let (got, w, h, _) = wait_for_frame(&v, false).unwrap_or_else(|| panic!("format {format}: no frame"));
        assert!(w == 32 && h == 16, "format {format}: {w}x{h}");
        // The test image is red at the top and blue below the middle: BGRA in memory.
        let top = &got[..4];
        assert!(top[0] == 0 && top[2] == 0xff, "format {format}: top = {top:?}, want red");
        let bottom = &got[32 * 4 * 15..];
        assert!(bottom[0] == 0xff && bottom[2] == 0, "format {format}: bottom = {:?}, want blue", &bottom[..4]);
        free_image(&v, img, mem);
    }
    v.destroy();
}

/// Frames converted to NV12 on the card come out with BT.709 limited-range values, padded to a
/// width that's a multiple of 4 and an even height. Needs a Vulkan device; the processor's will do.
#[test]
fn vulkan_nv12() {
    let _lock = crate::tests_support::exclusive();
    crate::flags::want_nv12(true);
    let made = make_device();
    VK_TEST_ON_CPU.store(false, Ordering::Relaxed);
    crate::flags::want_nv12(false);
    let Some(v) = made else { return };
    assert!(v.nv12.is_some(), "no NV12 pipeline: {}", v.nv12_problem);
    let near = |got: u8, want: i32| (i32::from(got) - want).abs() <= 2;
    for (w, h) in [(32usize, 16usize), (30, 14)] {
        let (img, mem) = test_image(&v, 37, w, h);
        let view = make_view(&v, img, 37);
        // SAFETY: no semaphores.
        unsafe { v.set_image(Some(&retro_image(img, view, 37)), 0, std::ptr::null()) };
        v.start_read(w, h);
        let (got, gw, gh, gf) = wait_for_frame(&v, true).expect("no frame");
        let (ow, oh) = ((w + 3) & !3, (h + 1) & !1);
        assert!(
            gf == FORMAT_NV12 && gw as usize == ow && gh as usize == oh && got.len() == frame_size(FORMAT_NV12, ow, oh),
            "{w}x{h}: format {gf}, {gw}x{gh}, {} bytes",
            got.len()
        );
        // Red above the middle, blue below.
        assert!(near(got[0], 63), "{w}x{h}: red's luma {}, want 63", got[0]);
        assert!(near(got[(oh - 1) * ow], 32), "{w}x{h}: blue's luma {}, want 32", got[(oh - 1) * ow]);
        let uv = &got[ow * oh..];
        assert!(near(uv[0], 102) && near(uv[1], 240), "{w}x{h}: red's chroma {},{}, want 102,240", uv[0], uv[1]);
        let last = &uv[(oh / 2 - 1) * ow..];
        assert!(near(last[0], 240) && near(last[1], 118), "{w}x{h}: blue's chroma {},{}, want 240,118", last[0], last[1]);
        // SAFETY: Vulkan's functions, on what the test made.
        unsafe { call(v.f.destroy_image_view, &[v.device, view as usize, 0]) };
        free_image(&v, img, mem);
    }
    v.destroy();
}
