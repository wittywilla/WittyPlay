// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A frame a core drew with OpenGL, turned into NV12 on the graphics card before it's read back, as
//! `vk/nv12.rs` does for Vulkan: a fragment shader draws a single-channel target laid out as the
//! frame will be, the luma plane in its first rows and the chroma plane after, each pixel of it one
//! byte. It runs in the core's own context, so everything it changes is put back as it was.

use super::*;
use crate::ffi::cstring;

pub(crate) const GL_RED: usize = 0x1903;
const GL_R8: usize = 0x8229;
const GL_FRAGMENT_SHADER: usize = 0x8B30;
const GL_VERTEX_SHADER: usize = 0x8B31;
const GL_COMPILE_STATUS: usize = 0x8B81;
const GL_LINK_STATUS: usize = 0x8B82;
const GL_CURRENT_PROGRAM: usize = 0x8B8D;
const GL_VERTEX_ARRAY_BINDING: usize = 0x85B5;
const GL_DRAW_FRAMEBUFFER: usize = 0x8CA9;
const GL_DRAW_FRAMEBUFFER_BND: usize = 0x8CA6;
const GL_VIEWPORT: usize = 0x0BA2;
const GL_ACTIVE_TEXTURE: usize = 0x84E0;
const GL_TEXTURE0: usize = 0x84C0;
const GL_SAMPLER_BINDING: usize = 0x8919;
const GL_TRIANGLES: usize = 0x0004;
const GL_MAJOR_VERSION: usize = 0x821B;
const GL_MINOR_VERSION: usize = 0x821C;
const GL_COLOR_WRITEMASK: usize = 0x0C23;

/// The capabilities turned off while the frame is converted, and put back after: blend, depth test,
/// stencil test, scissor test, face culling, sRGB framebuffer, rasterizer discard and dither.
const GL_NV12_OFF: [usize; 8] = [0x0BE2, 0x0B71, 0x0B90, 0x0C11, 0x0B44, 0x8DB9, 0x8C89, 0x0BD0];

const GL_NV12_VERTEX: &str = "
void main() {
	vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
	gl_Position = vec4(p, 0.0, 1.0);
}
";

/// The target's rows are the frame's: row y of it is read back as row y of the frame, the top one
/// first. Chroma rows follow the luma rows, U and V alternating.
const GL_NV12_FRAGMENT: &str = "
uniform sampler2D src;
uniform ivec4 dims; // the picture's width and height, the frame's (padded) width and height
uniform int flip;   // the core draws upside down, as OpenGL does
out vec4 result;

vec3 px(int x, int y) {
	x = min(x, dims.x - 1);
	y = min(y, dims.y - 1);
	if (flip != 0) {
		y = dims.y - 1 - y;
	}
	return clamp(texelFetch(src, ivec2(x, y), 0).rgb, 0.0, 1.0);
}

void main() {
	int x = int(gl_FragCoord.x);
	int y = int(gl_FragCoord.y);
	int oh = dims.w;
	const vec3 k = vec3(0.2126, 0.7152, 0.0722);
	if (y < oh) {
		result = vec4((16.0 + 219.0 * dot(px(x, y), k)) / 255.0, 0.0, 0.0, 1.0);
		return;
	}
	int by = (y - oh) * 2;
	int bx = (x / 2) * 2;
	vec3 m = (px(bx, by) + px(bx + 1, by) + px(bx, by + 1) + px(bx + 1, by + 1)) * 0.25;
	float l = dot(m, k);
	float c = (x - bx) == 0 ? (m.b - l) / 1.8556 : (m.r - l) / 1.5748;
	result = vec4(clamp(128.0 + 224.0 * c, 16.0, 240.0) / 255.0, 0.0, 0.0, 1.0);
}
";

macro_rules! nv12_funcs {
    ($($field:ident => $name:literal),* $(,)?) => {
        #[derive(Default, Clone, Copy)]
        struct GlNv12Funcs {
            $($field: usize,)*
            /// Optional: OpenGL 3.3 and ES 3.
            bind_sampler: usize,
        }

        impl GlNv12Funcs {
            fn load(&mut self, o: &GlOut) -> Result<(), Error> {
                $(
                    self.$field = o.proc_address($name);
                    if self.$field == 0 {
                        return Err(Error::other(format!("no {}", $name)));
                    }
                )*
                self.bind_sampler = o.proc_address("glBindSampler");
                Ok(())
            }
        }
    };
}

nv12_funcs! {
    create_shader => "glCreateShader",
    shader_source => "glShaderSource",
    compile_shader => "glCompileShader",
    get_shaderiv => "glGetShaderiv",
    get_shader_info_log => "glGetShaderInfoLog",
    delete_shader => "glDeleteShader",
    create_program => "glCreateProgram",
    attach_shader => "glAttachShader",
    link_program => "glLinkProgram",
    get_programiv => "glGetProgramiv",
    use_program => "glUseProgram",
    delete_program => "glDeleteProgram",
    get_uniform_location => "glGetUniformLocation",
    uniform1i => "glUniform1i",
    uniform4i => "glUniform4i",
    gen_vertex_arrays => "glGenVertexArrays",
    bind_vertex_array => "glBindVertexArray",
    delete_vertex_arrays => "glDeleteVertexArrays",
    draw_arrays => "glDrawArrays",
    active_texture => "glActiveTexture",
    enable => "glEnable",
    disable => "glDisable",
    is_enabled => "glIsEnabled",
    color_mask => "glColorMask",
}

/// The program and its target.
pub(crate) struct GlNv12 {
    f: GlNv12Funcs,
    prog: u32,
    vao: u32,
    tex: u32,
    pub(crate) fbo: u32,
    loc_src: i32,
    loc_dims: i32,
    loc_flip: i32,
    /// The target's size: the frame's width by one and a half times its height.
    w: usize,
    h: usize,
}

impl GlNv12 {
    /// Makes the program for this context, or says why it can't: OpenGL before 3.0 and ES before 3
    /// have no `texelFetch` or `gl_VertexID`, and keep the frames as they are drawn.
    pub(crate) fn new(o: &GlOut) -> Result<GlNv12, Error> {
        let mut n = GlNv12 { f: GlNv12Funcs::default(), prog: 0, vao: 0, tex: 0, fbo: 0, loc_src: 0, loc_dims: 0, loc_flip: 0, w: 0, h: 0 };
        n.f.load(o)?;
        let f = &o.f;
        // SAFETY: the driver's functions, called as OpenGL says, with room for what they write.
        let version = gl_string(unsafe { call(f.get_string, &[GL_VERSION]) });
        let es = version.starts_with("OpenGL ES");
        let (mut major, mut minor) = (0i32, 0i32);
        // SAFETY: as above.
        unsafe {
            call(f.get_integerv, &[GL_MAJOR_VERSION, addr_mut(&mut major)]);
            call(f.get_integerv, &[GL_MINOR_VERSION, addr_mut(&mut minor)]);
            call(f.get_error, &[]); // a context before 3.0 doesn't know those names
        }
        let head = if es && major >= 3 {
            "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\n"
        } else if es || major < 3 {
            return Err(Error::other(format!("OpenGL {version} has no texelFetch")));
        } else if major == 3 && minor < 2 {
            "#version 130\n"
        } else {
            "#version 150\n"
        };
        let vs = n.compile(GL_VERTEX_SHADER, &format!("{head}{GL_NV12_VERTEX}"))?;
        let fs = match n.compile(GL_FRAGMENT_SHADER, &format!("{head}{GL_NV12_FRAGMENT}")) {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: the driver's `glDeleteShader`, given the shader just made.
                unsafe { call(n.f.delete_shader, &[vs as usize]) };
                return Err(e);
            }
        };
        let g = n.f;
        // SAFETY: as above.
        unsafe {
            n.prog = call(g.create_program, &[]) as u32;
            call(g.attach_shader, &[n.prog as usize, vs as usize]);
            call(g.attach_shader, &[n.prog as usize, fs as usize]);
            call(g.link_program, &[n.prog as usize]);
            call(g.delete_shader, &[vs as usize]);
            call(g.delete_shader, &[fs as usize]);
            let mut ok = 0i32;
            call(g.get_programiv, &[n.prog as usize, GL_LINK_STATUS, addr_mut(&mut ok)]);
            if ok == 0 {
                n.destroy(o);
                return Err(Error::other("the conversion program didn't link"));
            }
            let loc = |name: &str| call(g.get_uniform_location, &[n.prog as usize, cstring(name).as_ptr() as usize]) as u32 as i32;
            n.loc_src = loc("src");
            n.loc_dims = loc("dims");
            n.loc_flip = loc("flip");
            call(g.gen_vertex_arrays, &[1, addr_mut(&mut n.vao)]);
            call(f.gen_framebuffers, &[1, addr_mut(&mut n.fbo)]);
            call(f.gen_textures, &[1, addr_mut(&mut n.tex)]);
            let e = call(f.get_error, &[]);
            if e != 0 {
                n.destroy(o);
                return Err(Error::other(format!("OpenGL error {e:#x} setting up the conversion")));
            }
        }
        Ok(n)
    }

    fn compile(&self, kind: usize, src: &str) -> Result<u32, Error> {
        let g = self.f;
        let text = cstring(src);
        let p = text.as_ptr() as usize;
        // SAFETY: the driver's functions, called as OpenGL says, with room for what they write.
        unsafe {
            let s = call(g.create_shader, &[kind]) as u32;
            call(g.shader_source, &[s as usize, 1, std::ptr::addr_of!(p) as usize, 0]);
            call(g.compile_shader, &[s as usize]);
            let mut ok = 0i32;
            call(g.get_shaderiv, &[s as usize, GL_COMPILE_STATUS, addr_mut(&mut ok)]);
            if ok == 0 {
                let mut log = [0u8; 512];
                let mut n2 = 0i32;
                call(g.get_shader_info_log, &[s as usize, log.len(), addr_mut(&mut n2), log.as_mut_ptr() as usize]);
                call(g.delete_shader, &[s as usize]);
                let n = (n2.max(0) as usize).min(log.len());
                return Err(Error::other(format!(
                    "the conversion shader didn't compile: {}",
                    String::from_utf8_lossy(&log[..n]).trim()
                )));
            }
            Ok(s)
        }
    }

    /// Draws the frame in the core's framebuffer, `w` by `h`, into the target as NV12 of `out_w`
    /// by `out_h`, and leaves everything else as it found it. It says whether it did.
    pub(crate) fn render(&mut self, o: &GlOut, w: usize, h: usize, out_w: usize, out_h: usize) -> bool {
        let (f, g) = (o.f, self.f);
        let (tw, th) = (out_w, out_h * 3 / 2);
        // Everything changed here, as it was.
        let (mut prog, mut vao, mut draw_fb, mut active, mut tex0, mut sampler) = (0i32, 0i32, 0i32, 0i32, 0i32, 0i32);
        let mut vp = [0i32; 4];
        let mut mask = [0u8; 4];
        let get_bool = o.proc_address("glGetBooleanv");
        let mut enabled = [false; GL_NV12_OFF.len()];
        let mut done;
        // SAFETY: the driver's functions, called as OpenGL says, with room for what they write.
        unsafe {
            call(f.get_integerv, &[GL_CURRENT_PROGRAM, addr_mut(&mut prog)]);
            call(f.get_integerv, &[GL_VERTEX_ARRAY_BINDING, addr_mut(&mut vao)]);
            call(f.get_integerv, &[GL_DRAW_FRAMEBUFFER_BND, addr_mut(&mut draw_fb)]);
            call(f.get_integerv, &[GL_VIEWPORT, vp.as_mut_ptr() as usize]);
            call(f.get_integerv, &[GL_ACTIVE_TEXTURE, addr_mut(&mut active)]);
            call(g.active_texture, &[GL_TEXTURE0]);
            call(f.get_integerv, &[GL_TEXTURE_BINDING_2D, addr_mut(&mut tex0)]);
            if g.bind_sampler != 0 {
                call(f.get_integerv, &[GL_SAMPLER_BINDING, addr_mut(&mut sampler)]);
            }
            if get_bool != 0 {
                call(get_bool, &[GL_COLOR_WRITEMASK, mask.as_mut_ptr() as usize]);
            }
            for (i, cap) in GL_NV12_OFF.iter().enumerate() {
                enabled[i] = call(g.is_enabled, &[*cap]) & 0xff != 0;
            }
            call(f.get_error, &[]); // a capability the context doesn't know of isn't a fault

            if tw != self.w || th != self.h {
                call(f.bind_texture, &[GL_TEXTURE_2D, self.tex as usize]);
                call(f.tex_parameteri, &[GL_TEXTURE_2D, GL_TEX_MIN_FILTER, GL_NEAREST]);
                call(f.tex_parameteri, &[GL_TEXTURE_2D, GL_TEX_MAG_FILTER, GL_NEAREST]);
                call(f.tex_image_2d, &[GL_TEXTURE_2D, 0, GL_R8, tw, th, 0, GL_RED, GL_UNSIGNED_BYTE, 0]);
                call(f.bind_framebuffer, &[GL_FRAMEBUFFER, self.fbo as usize]);
                call(f.framebuffer_texture_2d, &[GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, self.tex as usize, 0]);
                if call(f.check_framebuffer_status, &[GL_FRAMEBUFFER]) != GL_FRAMEBUFFER_DONE {
                    self.w = 0;
                    self.h = 0;
                } else {
                    self.w = tw;
                    self.h = th;
                }
            }
            done = self.w == tw && self.h == th;
            if done {
                call(f.bind_framebuffer, &[GL_DRAW_FRAMEBUFFER, self.fbo as usize]);
                call(f.viewport, &[0, 0, tw, th]);
                for cap in GL_NV12_OFF {
                    call(g.disable, &[cap]);
                }
                call(g.color_mask, &[1, 1, 1, 1]);
                call(g.use_program, &[self.prog as usize]);
                call(g.bind_vertex_array, &[self.vao as usize]);
                call(f.bind_texture, &[GL_TEXTURE_2D, o.color as usize]);
                if g.bind_sampler != 0 {
                    call(g.bind_sampler, &[0, 0]);
                }
                call(g.uniform1i, &[self.loc_src as u32 as usize, 0]);
                call(g.uniform4i, &[self.loc_dims as u32 as usize, w, h, out_w, out_h]);
                call(g.uniform1i, &[self.loc_flip as u32 as usize, usize::from(o.flip)]);
                call(g.draw_arrays, &[GL_TRIANGLES, 0, 3]);
                done = call(f.get_error, &[]) == 0;
            }

            // Put back.
            call(g.use_program, &[prog as u32 as usize]);
            call(g.bind_vertex_array, &[vao as u32 as usize]);
            call(f.bind_texture, &[GL_TEXTURE_2D, tex0 as u32 as usize]);
            if g.bind_sampler != 0 {
                call(g.bind_sampler, &[0, sampler as u32 as usize]);
            }
            call(g.active_texture, &[active as u32 as usize]);
            call(f.bind_framebuffer, &[GL_DRAW_FRAMEBUFFER, draw_fb as u32 as usize]);
            call(f.viewport, &[vp[0] as u32 as usize, vp[1] as u32 as usize, vp[2] as u32 as usize, vp[3] as u32 as usize]);
            if get_bool != 0 {
                call(g.color_mask, &[usize::from(mask[0]), usize::from(mask[1]), usize::from(mask[2]), usize::from(mask[3])]);
            }
            for (i, cap) in GL_NV12_OFF.iter().enumerate() {
                if enabled[i] {
                    call(g.enable, &[*cap]);
                }
            }
            call(f.get_error, &[]);
        }
        done
    }

    pub(crate) fn destroy(&mut self, o: &GlOut) {
        let (f, g) = (o.f, self.f);
        // SAFETY: the driver's functions, deleting what this made.
        unsafe {
            if self.prog != 0 {
                call(g.delete_program, &[self.prog as usize]);
                self.prog = 0;
            }
            if self.vao != 0 {
                call(g.delete_vertex_arrays, &[1, addr_mut(&mut self.vao)]);
                self.vao = 0;
            }
            if self.fbo != 0 {
                call(f.delete_framebuffers, &[1, addr_mut(&mut self.fbo)]);
                self.fbo = 0;
            }
            if self.tex != 0 {
                call(f.delete_textures, &[1, addr_mut(&mut self.tex)]);
                self.tex = 0;
            }
        }
    }
}
