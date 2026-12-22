// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The frame a core presents, turned into NV12 on the graphics card by a compute shader
//! (`shaders/nv12.comp`) and written straight into the buffer the processor reads: a third of the
//! bytes of B8G8R8A8, in the form the encoder takes, so nothing converts it on the processor.

use super::*;

/// The shader, compiled to SPIR-V.
static NV12_SPIRV: &[u8] = include_bytes!("../../shaders/nv12.spv");

const VK_STRUCT_SHADER_MODULE_CREATE_INFO: u32 = 16;
const VK_STRUCT_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
const VK_STRUCT_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
const VK_STRUCT_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
const VK_STRUCT_SAMPLER_CREATE_INFO: u32 = 31;
const VK_STRUCT_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;
const VK_STRUCT_DESCRIPTOR_POOL_CREATE_INFO: u32 = 33;
const VK_STRUCT_DESCRIPTOR_SET_ALLOCATE_INFO: u32 = 34;
const VK_STRUCT_WRITE_DESCRIPTOR_SET: u32 = 35;
const VK_STRUCT_BUFFER_MEMORY_BARRIER: u32 = 44;
const VK_DESCRIPTOR_COMBINED_IMAGE_SAMPLER: u32 = 1;
const VK_DESCRIPTOR_STORAGE_BUFFER: u32 = 7;
const VK_SHADER_STAGE_COMPUTE: u32 = 0x20;
const VK_STAGE_COMPUTE_SHADER: u32 = 0x800;
const VK_ACCESS_SHADER_WRITE: u32 = 0x40;
const VK_BIND_POINT_COMPUTE: usize = 1;
const VK_ADDRESS_CLAMP_TO_EDGE: u32 = 2;
const NV12_PUSH_SIZE: usize = 20;

#[repr(C)]
struct ShaderModuleCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    code_size: usize,
    p_code: usize,
}

#[repr(C)]
struct DescriptorSetLayoutBinding {
    binding: u32,
    descriptor_type: u32,
    descriptor_count: u32,
    stage_flags: u32,
    p_immutable_samplers: usize,
}

#[repr(C)]
struct DescriptorSetLayoutCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    binding_count: u32,
    p_bindings: usize,
}

#[repr(C)]
struct PushConstantRange {
    stage_flags: u32,
    offset: u32,
    size: u32,
}

#[repr(C)]
struct PipelineLayoutCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    set_layout_count: u32,
    p_set_layouts: usize,
    push_constant_range_count: u32,
    p_push_constant_ranges: usize,
}

#[repr(C)]
struct PipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    stage: u32,
    module: u64,
    p_name: usize,
    p_specialization_info: usize,
}

#[repr(C)]
struct ComputePipelineCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    stage: PipelineShaderStageCreateInfo,
    layout: u64,
    base_pipeline_handle: u64,
    base_pipeline_index: i32,
}

#[repr(C)]
struct DescriptorPoolSize {
    kind: u32,
    count: u32,
}

#[repr(C)]
struct DescriptorPoolCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    max_sets: u32,
    pool_size_count: u32,
    p_pool_sizes: usize,
}

#[repr(C)]
struct DescriptorSetAllocateInfo {
    s_type: u32,
    p_next: usize,
    descriptor_pool: u64,
    descriptor_set_count: u32,
    p_set_layouts: usize,
}

#[repr(C)]
struct DescriptorImageInfo {
    sampler: u64,
    image_view: u64,
    image_layout: u32,
}

#[repr(C)]
struct DescriptorBufferInfo {
    buffer: u64,
    offset: u64,
    range: u64,
}

#[repr(C)]
struct WriteDescriptorSet {
    s_type: u32,
    p_next: usize,
    dst_set: u64,
    dst_binding: u32,
    dst_array_element: u32,
    descriptor_count: u32,
    descriptor_type: u32,
    p_image_info: usize,
    p_buffer_info: usize,
    p_texel_buffer_view: usize,
}

#[repr(C)]
struct SamplerCreateInfo {
    s_type: u32,
    p_next: usize,
    flags: u32,
    mag_filter: u32,
    min_filter: u32,
    mipmap_mode: u32,
    address_u: u32,
    address_v: u32,
    address_w: u32,
    mip_lod_bias: f32,
    anisotropy_enable: u32,
    max_anisotropy: f32,
    compare_enable: u32,
    compare_op: u32,
    min_lod: f32,
    max_lod: f32,
    border_color: u32,
    unnormalized_coordinates: u32,
}

#[repr(C)]
struct BufferMemoryBarrier {
    s_type: u32,
    p_next: usize,
    src_access_mask: u32,
    dst_access_mask: u32,
    src_queue_family_index: u32,
    dst_queue_family_index: u32,
    buffer: u64,
    offset: u64,
    size: u64,
}

macro_rules! nv12_funcs {
    ($($field:ident => $name:literal),* $(,)?) => {
        /// The functions the conversion uses.
        #[derive(Default, Clone, Copy)]
        struct Funcs {
            $($field: usize,)*
        }
        impl Funcs {
            fn load(&mut self, v: &VkOut) -> Result<(), Error> {
                $(
                    self.$field = v.device_proc($name);
                    if self.$field == 0 {
                        return Err(Error::other(format!("the device has no {}", $name)));
                    }
                )*
                Ok(())
            }
        }
    };
}

nv12_funcs! {
    create_shader_module => "vkCreateShaderModule",
    destroy_shader_module => "vkDestroyShaderModule",
    create_descriptor_set_layout => "vkCreateDescriptorSetLayout",
    destroy_descriptor_set_layout => "vkDestroyDescriptorSetLayout",
    create_pipeline_layout => "vkCreatePipelineLayout",
    destroy_pipeline_layout => "vkDestroyPipelineLayout",
    create_compute_pipelines => "vkCreateComputePipelines",
    destroy_pipeline => "vkDestroyPipeline",
    create_descriptor_pool => "vkCreateDescriptorPool",
    destroy_descriptor_pool => "vkDestroyDescriptorPool",
    allocate_descriptor_sets => "vkAllocateDescriptorSets",
    update_descriptor_sets => "vkUpdateDescriptorSets",
    create_sampler => "vkCreateSampler",
    destroy_sampler => "vkDestroySampler",
    cmd_bind_pipeline => "vkCmdBindPipeline",
    cmd_bind_descriptor_sets => "vkCmdBindDescriptorSets",
    cmd_push_constants => "vkCmdPushConstants",
    cmd_dispatch => "vkCmdDispatch",
}

/// The compute pipeline, and a descriptor set for each sync index.
pub(super) struct VkNv12 {
    f: Funcs,
    device: usize,
    module: u64,
    set_layout: u64,
    layout: u64,
    pipeline: u64,
    pool: u64,
    sampler: u64,
    sets: [u64; VK_SYNC_SLOTS],
}

impl VkNv12 {
    pub(super) fn new(v: &VkOut) -> Result<VkNv12, Error> {
        let mut n = VkNv12 {
            f: Funcs::default(),
            device: v.device,
            module: 0,
            set_layout: 0,
            layout: 0,
            pipeline: 0,
            pool: 0,
            sampler: 0,
            sets: [0; VK_SYNC_SLOTS],
        };
        n.f.load(v)?;
        match n.make(v) {
            Ok(()) => Ok(n),
            Err(e) => {
                n.destroy(v);
                Err(e)
            }
        }
    }

    fn make(&mut self, v: &VkOut) -> Result<(), Error> {
        let d = v.device;
        let f = self.f;
        let check = |what: &str, r: usize| -> Result<(), Error> {
            if r as i32 == VK_SUCCESS { Ok(()) } else { Err(Error::other(format!("{what} failed ({})", r as i32))) }
        };
        // Aligned for the driver.
        let mut code = vec![0u32; NV12_SPIRV.len() / 4];
        // SAFETY: `code` has room for exactly these bytes.
        unsafe { std::ptr::copy_nonoverlapping(NV12_SPIRV.as_ptr(), code.as_mut_ptr().cast::<u8>(), code.len() * 4) };
        let mi = ShaderModuleCreateInfo {
            s_type: VK_STRUCT_SHADER_MODULE_CREATE_INFO,
            p_next: 0,
            flags: 0,
            code_size: code.len() * 4,
            p_code: code.as_ptr() as usize,
        };
        // SAFETY: Vulkan's functions, called as the specification says, with room for what they write
        // and everything pointed to alive until each returns.
        unsafe {
            check("vkCreateShaderModule", call(f.create_shader_module, &[d, addr(&mi), 0, addr_mut(&mut self.module)]))?;
            let si = SamplerCreateInfo {
                s_type: VK_STRUCT_SAMPLER_CREATE_INFO,
                p_next: 0,
                flags: 0,
                mag_filter: VK_FILTER_NEAREST,
                min_filter: VK_FILTER_NEAREST,
                mipmap_mode: 0,
                address_u: VK_ADDRESS_CLAMP_TO_EDGE,
                address_v: VK_ADDRESS_CLAMP_TO_EDGE,
                address_w: VK_ADDRESS_CLAMP_TO_EDGE,
                mip_lod_bias: 0.0,
                anisotropy_enable: 0,
                max_anisotropy: 1.0,
                compare_enable: 0,
                compare_op: 0,
                min_lod: 0.0,
                max_lod: 0.0,
                border_color: 0,
                unnormalized_coordinates: 0,
            };
            check("vkCreateSampler", call(f.create_sampler, &[d, addr(&si), 0, addr_mut(&mut self.sampler)]))?;
            let bindings = [
                DescriptorSetLayoutBinding {
                    binding: 0,
                    descriptor_type: VK_DESCRIPTOR_COMBINED_IMAGE_SAMPLER,
                    descriptor_count: 1,
                    stage_flags: VK_SHADER_STAGE_COMPUTE,
                    p_immutable_samplers: 0,
                },
                DescriptorSetLayoutBinding {
                    binding: 1,
                    descriptor_type: VK_DESCRIPTOR_STORAGE_BUFFER,
                    descriptor_count: 1,
                    stage_flags: VK_SHADER_STAGE_COMPUTE,
                    p_immutable_samplers: 0,
                },
            ];
            let li = DescriptorSetLayoutCreateInfo {
                s_type: VK_STRUCT_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                p_next: 0,
                flags: 0,
                binding_count: 2,
                p_bindings: bindings.as_ptr() as usize,
            };
            check("vkCreateDescriptorSetLayout", call(f.create_descriptor_set_layout, &[d, addr(&li), 0, addr_mut(&mut self.set_layout)]))?;
            let pc = PushConstantRange { stage_flags: VK_SHADER_STAGE_COMPUTE, offset: 0, size: NV12_PUSH_SIZE as u32 };
            let pli = PipelineLayoutCreateInfo {
                s_type: VK_STRUCT_PIPELINE_LAYOUT_CREATE_INFO,
                p_next: 0,
                flags: 0,
                set_layout_count: 1,
                p_set_layouts: addr(&self.set_layout),
                push_constant_range_count: 1,
                p_push_constant_ranges: addr(&pc),
            };
            check("vkCreatePipelineLayout", call(f.create_pipeline_layout, &[d, addr(&pli), 0, addr_mut(&mut self.layout)]))?;
            let main = cstring("main");
            let ci = ComputePipelineCreateInfo {
                s_type: VK_STRUCT_COMPUTE_PIPELINE_CREATE_INFO,
                p_next: 0,
                flags: 0,
                stage: PipelineShaderStageCreateInfo {
                    s_type: VK_STRUCT_PIPELINE_SHADER_STAGE_CREATE_INFO,
                    p_next: 0,
                    flags: 0,
                    stage: VK_SHADER_STAGE_COMPUTE,
                    module: self.module,
                    p_name: main.as_ptr() as usize,
                    p_specialization_info: 0,
                },
                layout: self.layout,
                base_pipeline_handle: 0,
                base_pipeline_index: -1,
            };
            check("vkCreateComputePipelines", call(f.create_compute_pipelines, &[d, 0, 1, addr(&ci), 0, addr_mut(&mut self.pipeline)]))?;
            let sizes = [
                DescriptorPoolSize { kind: VK_DESCRIPTOR_COMBINED_IMAGE_SAMPLER, count: VK_SYNC_SLOTS as u32 },
                DescriptorPoolSize { kind: VK_DESCRIPTOR_STORAGE_BUFFER, count: VK_SYNC_SLOTS as u32 },
            ];
            let pi = DescriptorPoolCreateInfo {
                s_type: VK_STRUCT_DESCRIPTOR_POOL_CREATE_INFO,
                p_next: 0,
                flags: 0,
                max_sets: VK_SYNC_SLOTS as u32,
                pool_size_count: 2,
                p_pool_sizes: sizes.as_ptr() as usize,
            };
            check("vkCreateDescriptorPool", call(f.create_descriptor_pool, &[d, addr(&pi), 0, addr_mut(&mut self.pool)]))?;
            let layouts = [self.set_layout; VK_SYNC_SLOTS];
            let ai = DescriptorSetAllocateInfo {
                s_type: VK_STRUCT_DESCRIPTOR_SET_ALLOCATE_INFO,
                p_next: 0,
                descriptor_pool: self.pool,
                descriptor_set_count: VK_SYNC_SLOTS as u32,
                p_set_layouts: layouts.as_ptr() as usize,
            };
            check("vkAllocateDescriptorSets", call(f.allocate_descriptor_sets, &[d, addr(&ai), self.sets.as_mut_ptr() as usize]))?;
        }
        Ok(())
    }

    /// Converts the image the core presented, `w` by `h`, into the slot's buffer as NV12 of `out_w`
    /// by `out_h` (padded to a multiple of 4 by an even number).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &self,
        v: &VkOut,
        cmd: usize,
        s: &VkSlot,
        img: &VkRetroImage,
        index: usize,
        w: usize,
        h: usize,
        out_w: usize,
        out_h: usize,
    ) {
        let set = self.sets[index];
        let layout = img.layout;
        let ii = DescriptorImageInfo { sampler: self.sampler, image_view: img.image_view, image_layout: layout };
        let bi = DescriptorBufferInfo { buffer: s.buf, offset: 0, range: VK_WHOLE_SIZE };
        let writes = [
            WriteDescriptorSet {
                s_type: VK_STRUCT_WRITE_DESCRIPTOR_SET,
                p_next: 0,
                dst_set: set,
                dst_binding: 0,
                dst_array_element: 0,
                descriptor_count: 1,
                descriptor_type: VK_DESCRIPTOR_COMBINED_IMAGE_SAMPLER,
                p_image_info: addr(&ii),
                p_buffer_info: 0,
                p_texel_buffer_view: 0,
            },
            WriteDescriptorSet {
                s_type: VK_STRUCT_WRITE_DESCRIPTOR_SET,
                p_next: 0,
                dst_set: set,
                dst_binding: 1,
                dst_array_element: 0,
                descriptor_count: 1,
                descriptor_type: VK_DESCRIPTOR_STORAGE_BUFFER,
                p_image_info: 0,
                p_buffer_info: addr(&bi),
                p_texel_buffer_view: 0,
            },
        ];
        let f = self.f;
        // SAFETY: Vulkan's functions, called as the specification says, on a command buffer being
        // recorded, with everything pointed to alive until each returns.
        unsafe {
            call(f.update_descriptor_sets, &[v.device, 2, writes.as_ptr() as usize, 0, 0]);
        }
        // What the core drew has to be finished, and visible to the shader.
        let mut sr = img.create_info.subresource_range;
        if sr.level_count == 0 {
            sr.level_count = 1;
        }
        if sr.layer_count == 0 {
            sr.layer_count = 1;
        }
        let b = barrier(
            img.create_info.image,
            sr,
            layout,
            layout,
            VK_ACCESS_COLOR_ATTACHMENT_WRITE | VK_ACCESS_MEMORY_WRITE,
            VK_ACCESS_SHADER_READ,
        );
        v.cmd_barrier(cmd, VK_STAGE_ALL_COMMANDS, VK_STAGE_COMPUTE_SHADER, &b);
        let fmt = img.create_info.format;
        let srgb = u32::from(fmt == VK_FORMAT_B8G8R8A8_SRGB || fmt == VK_FORMAT_R8G8B8A8_SRGB);
        let push = [w as u32, h as u32, out_w as u32, out_h as u32, srgb];
        let bb = BufferMemoryBarrier {
            s_type: VK_STRUCT_BUFFER_MEMORY_BARRIER,
            p_next: 0,
            src_access_mask: VK_ACCESS_SHADER_WRITE,
            dst_access_mask: VK_ACCESS_HOST_READ,
            src_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
            dst_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
            buffer: s.buf,
            offset: 0,
            size: VK_WHOLE_SIZE,
        };
        // SAFETY: as above.
        unsafe {
            call(f.cmd_bind_pipeline, &[cmd, VK_BIND_POINT_COMPUTE, self.pipeline as usize]);
            call(f.cmd_bind_descriptor_sets, &[cmd, VK_BIND_POINT_COMPUTE, self.layout as usize, 0, 1, addr(&set), 0, 0]);
            call(
                f.cmd_push_constants,
                &[cmd, self.layout as usize, VK_SHADER_STAGE_COMPUTE as usize, 0, NV12_PUSH_SIZE, push.as_ptr() as usize],
            );
            // Each invocation does 4 by 2 pixels, in groups of 8 by 8.
            call(f.cmd_dispatch, &[cmd, (out_w / 4).div_ceil(8), (out_h / 2).div_ceil(8), 1]);
            call(v.f.cmd_pipeline_barrier, &[cmd, VK_STAGE_COMPUTE_SHADER as usize, VK_STAGE_HOST as usize, 0, 0, 0, 1, addr(&bb), 0, 0]);
        }
    }

    pub(super) fn destroy(&self, v: &VkOut) {
        let d = v.device;
        let f = self.f;
        // SAFETY: Vulkan's functions, on what this made; a null handle is skipped.
        unsafe {
            if self.pool != 0 {
                call(f.destroy_descriptor_pool, &[d, self.pool as usize, 0]);
            }
            if self.pipeline != 0 {
                call(f.destroy_pipeline, &[d, self.pipeline as usize, 0]);
            }
            if self.layout != 0 {
                call(f.destroy_pipeline_layout, &[d, self.layout as usize, 0]);
            }
            if self.set_layout != 0 {
                call(f.destroy_descriptor_set_layout, &[d, self.set_layout as usize, 0]);
            }
            if self.sampler != 0 {
                call(f.destroy_sampler, &[d, self.sampler as usize, 0]);
            }
            if self.module != 0 {
                call(f.destroy_shader_module, &[d, self.module as usize, 0]);
            }
        }
        let _ = self.device;
    }
}
