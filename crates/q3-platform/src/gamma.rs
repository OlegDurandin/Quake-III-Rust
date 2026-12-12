//! Gamma / overbright as a shader pass (`GLimp_SetGamma`).
//!
//! Modern macOS has no usable hardware gamma ramps, so — like the C macOS
//! build (`sdl/sdl_glimp.c`: `GLW_InitGamma`, `GLimp_SetGamma`,
//! `GLW_ApplyGamma`) — the renderer's gamma table is kept in a 256x1
//! lookup texture and applied to the finished frame by a small GLSL 1.20
//! pass right before the buffer swap. Only the game's drawable is
//! affected, never the desktop, so the renderer may use overbright bits
//! in a window too ([`q3_renderer::glimp::GlWindow::windowed_gamma`]).
//!
//! With one overbright bit and unit gamma, the lookup table is exactly
//! saturating double for all three channels. On an eight-bit Mac drawable,
//! destination-color blending evaluates that table in place. Other ramps
//! sample the unmodified back buffer. Both paths use clip-space vertices.

use std::ffi::{CString, c_char, c_void};

type GLenum = u32;
type GLuint = u32;
type GLint = i32;
type GLsizei = i32;

const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_LINEAR: GLint = 0x2601;
const GL_NEAREST: GLint = 0x2600;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_RGB: GLenum = 0x1907;
const GL_RGB8: GLint = 0x8051;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_RED_BITS: GLenum = 0x0d52;
const GL_GREEN_BITS: GLenum = 0x0d53;
const GL_BLUE_BITS: GLenum = 0x0d54;
const GL_DST_COLOR: GLenum = 0x0306;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_TEXTURE1: GLenum = 0x84C1;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_DEPTH_TEST: GLenum = 0x0B71;
const GL_BLEND: GLenum = 0x0BE2;
const GL_ALPHA_TEST: GLenum = 0x0BC0;
const GL_CULL_FACE: GLenum = 0x0B44;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_STENCIL_TEST: GLenum = 0x0B90;
const GL_FOG: GLenum = 0x0B60;
const GL_CLIP_PLANE0: GLenum = 0x3000;
const GL_FRONT_AND_BACK: GLenum = 0x0408;
const GL_FILL: GLenum = 0x1B02;
const GL_BACK: GLenum = 0x0405;
const GL_TRIANGLES: GLenum = 0x0004;
const GL_COMPILE: GLenum = 0x1300;
// glPushAttrib groups touched by the presentation draw.
const GL_CURRENT_BIT: u32 = 0x0001;
const GL_POLYGON_BIT: u32 = 0x0008;
const GL_PIXEL_MODE_BIT: u32 = 0x0020;
const GL_VIEWPORT_BIT: u32 = 0x0800;
const GL_ENABLE_BIT: u32 = 0x2000;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_TEXTURE_BIT: u32 = 0x40000;
const GL_TRUE: u8 = 1;

const VERTEX_SRC: &str = "#version 120\n\
void main() {\n\
\tgl_TexCoord[0] = gl_MultiTexCoord0;\n\
\tgl_Position = gl_Vertex;\n\
}\n";

const WHITE_FRAGMENT_SRC: &str = "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }";

const FRAGMENT_SRC: &str = "#version 120\n\
uniform sampler2D scene;\n\
uniform sampler2D lut;\n\
void main() {\n\
\tvec3 c = texture2D( scene, gl_TexCoord[0].st ).rgb;\n\
\tc = c * ( 255.0 / 256.0 ) + 0.5 / 256.0;\n\
\tgl_FragColor = vec4( texture2D( lut, vec2( c.r, 0.5 ) ).r,\n\
\t                     texture2D( lut, vec2( c.g, 0.5 ) ).g,\n\
\t                     texture2D( lut, vec2( c.b, 0.5 ) ).b, 1.0 );\n\
}\n";

macro_rules! gl_fns {
    ($( $field:ident = $name:literal ( $($arg:ident : $ty:ty),* ) $(-> $ret:ty)? ; )*) => {
        /// The GL entry points of the pass.
        struct Fns {
            $( $field: unsafe extern "system" fn($($ty),*) $(-> $ret)?, )*
        }
        impl Fns {
            fn load(get: &dyn Fn(&str) -> *const c_void) -> Option<Fns> {
                Some(Fns {
                    $( $field: {
                        let p = get($name);
                        if p.is_null() { return None; }
                        // SAFETY: a non-null pointer to the GL function
                        // of this signature
                        unsafe { std::mem::transmute::<*const c_void, unsafe extern "system" fn($($ty),*) $(-> $ret)?>(p) }
                    }, )*
                })
            }
        }
    };
}

pub(crate) use gl_fns;

gl_fns! {
    create_shader = "glCreateShader"(t: GLenum) -> GLuint;
    shader_source = "glShaderSource"(s: GLuint, n: GLsizei, src: *const *const c_char, len: *const GLint);
    compile_shader = "glCompileShader"(s: GLuint);
    get_shaderiv = "glGetShaderiv"(s: GLuint, p: GLenum, v: *mut GLint);
    delete_shader = "glDeleteShader"(s: GLuint);
    create_program = "glCreateProgram"() -> GLuint;
    attach_shader = "glAttachShader"(p: GLuint, s: GLuint);
    link_program = "glLinkProgram"(p: GLuint);
    get_programiv = "glGetProgramiv"(p: GLuint, e: GLenum, v: *mut GLint);
    delete_program = "glDeleteProgram"(p: GLuint);
    use_program = "glUseProgram"(p: GLuint);
    get_uniform_location = "glGetUniformLocation"(p: GLuint, n: *const c_char) -> GLint;
    uniform1i = "glUniform1i"(l: GLint, v: GLint);
    gen_textures = "glGenTextures"(n: GLsizei, t: *mut GLuint);
    delete_textures = "glDeleteTextures"(n: GLsizei, t: *const GLuint);
    bind_texture = "glBindTexture"(t: GLenum, id: GLuint);
    tex_parameteri = "glTexParameteri"(t: GLenum, p: GLenum, v: GLint);
    tex_image_2d = "glTexImage2D"(t: GLenum, l: GLint, i: GLint, w: GLsizei, h: GLsizei, b: GLint, f: GLenum, ty: GLenum, d: *const c_void);
    tex_sub_image_2d = "glTexSubImage2D"(t: GLenum, l: GLint, x: GLint, y: GLint, w: GLsizei, h: GLsizei, f: GLenum, ty: GLenum, d: *const c_void);
    copy_tex_sub_image_2d = "glCopyTexSubImage2D"(t: GLenum, l: GLint, xo: GLint, yo: GLint, x: GLint, y: GLint, w: GLsizei, h: GLsizei);
    get_integerv = "glGetIntegerv"(e: GLenum, v: *mut GLint);
    enable = "glEnable"(cap: GLenum);
    blend_func_separate = "glBlendFuncSeparate"(src: GLenum, dst: GLenum, src_alpha: GLenum, dst_alpha: GLenum);
    active_texture = "glActiveTexture"(t: GLenum);
    push_attrib = "glPushAttrib"(m: u32);
    pop_attrib = "glPopAttrib"();
    disable = "glDisable"(c: GLenum);
    color_mask = "glColorMask"(r: u8, g: u8, b: u8, a: u8);
    polygon_mode = "glPolygonMode"(f: GLenum, m: GLenum);
    viewport = "glViewport"(x: GLint, y: GLint, w: GLsizei, h: GLsizei);
    read_buffer = "glReadBuffer"(m: GLenum);
    gen_lists = "glGenLists"(count: GLsizei) -> GLuint;
    new_list = "glNewList"(id: GLuint, mode: GLenum);
    end_list = "glEndList"();
    call_list = "glCallList"(id: GLuint);
    delete_lists = "glDeleteLists"(id: GLuint, count: GLsizei);
    begin = "glBegin"(m: GLenum);
    end = "glEnd"();
    tex_coord2f = "glTexCoord2f"(s: f32, t: f32);
    vertex2f = "glVertex2f"(x: f32, y: f32);
}

/// The 256x1 RGB lookup table of a gamma ramp (`GLimp_SetGamma` gets the
/// renderer's byte tables widened to 16 bits; the high byte is the value)
/// and whether it is the identity (the pass is then skipped).
pub fn lut_from_ramps(red: &[u16; 256], green: &[u16; 256], blue: &[u16; 256]) -> ([u8; 768], bool) {
    let mut table = [0u8; 768];
    let mut identity = true;
    for i in 0..256 {
        let (r, g, b) = ((red[i] >> 8) as u8, (green[i] >> 8) as u8, (blue[i] >> 8) as u8);
        table[i * 3] = r;
        table[i * 3 + 1] = g;
        table[i * 3 + 2] = b;
        if r as usize != i || g as usize != i || b as usize != i {
            identity = false;
        }
    }
    (table, identity)
}

/// Check every channel, including the saturated half of the lookup table.
fn is_double_color(table: &[u8; 768]) -> bool {
    table.as_chunks::<3>().0.iter().enumerate().all(|(i, rgb)| *rgb == [(i * 2).min(255) as u8; 3])
}

/// The compiled pass: program, lookup texture and the scene copy.
pub(crate) struct GammaPass {
    fns: Fns,
    program: GLuint,
    triangle: GLuint,
    lut_texture: GLuint,
    scene_texture: GLuint,
    scene_size: (i32, i32),
    identity: bool,
    double_color: bool,
    double_program: GLuint,
}

impl GammaPass {
    /// `GLW_InitGamma`: compiles the shaders and creates the textures in
    /// the current context. `None` if GLSL 1.20 isn't available.
    pub(crate) fn new(get: &dyn Fn(&str) -> *const c_void) -> Option<GammaPass> {
        let fns = Fns::load(get)?;
        // SAFETY: the context is current; all pointers are to locals
        unsafe {
            let compile = |kind: GLenum, src: &str| -> Option<GLuint> {
                let s = (fns.create_shader)(kind);
                let src = CString::new(src).ok()?;
                let p = src.as_ptr();
                (fns.shader_source)(s, 1, &p, std::ptr::null());
                (fns.compile_shader)(s);
                let mut ok = 0;
                (fns.get_shaderiv)(s, GL_COMPILE_STATUS, &mut ok);
                if ok == 0 {
                    (fns.delete_shader)(s);
                    return None;
                }
                Some(s)
            };
            let vs = compile(GL_VERTEX_SHADER, VERTEX_SRC)?;
            let link = |fragment| -> Option<GLuint> {
                let fs = compile(GL_FRAGMENT_SHADER, fragment)?;
                let program = (fns.create_program)();
                (fns.attach_shader)(program, vs);
                (fns.attach_shader)(program, fs);
                (fns.link_program)(program);
                (fns.delete_shader)(fs);
                let mut ok = 0;
                (fns.get_programiv)(program, GL_LINK_STATUS, &mut ok);
                if ok == 0 {
                    (fns.delete_program)(program);
                    return None;
                }
                Some(program)
            };
            let program = link(FRAGMENT_SRC);
            let rgb8_drawable = cfg!(target_os = "macos") && [GL_RED_BITS, GL_GREEN_BITS, GL_BLUE_BITS].into_iter().all(|channel| {
                let mut bits = 0;
                (fns.get_integerv)(channel, &mut bits);
                bits == 8
            });
            // The driver validates every sampler in a linked program, even in
            // an untaken uniform branch. Blending needs no texture bindings.
            let double_program = if rgb8_drawable && program.is_some() {
                link(WHITE_FRAGMENT_SRC).unwrap_or(0)
            } else {
                0
            };
            (fns.delete_shader)(vs);
            let program = program?;
            (fns.use_program)(program);
            (fns.uniform1i)((fns.get_uniform_location)(program, c"scene".as_ptr()), 0);
            (fns.uniform1i)((fns.get_uniform_location)(program, c"lut".as_ptr()), 1);
            (fns.use_program)(0);

            (fns.push_attrib)(GL_TEXTURE_BIT);
            let identity: Vec<u8> = (0..256u32).flat_map(|i| [i as u8; 3]).collect();
            let mut tex = [0u32; 2];
            (fns.gen_textures)(2, tex.as_mut_ptr());
            (fns.bind_texture)(GL_TEXTURE_2D, tex[0]);
            (fns.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (fns.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (fns.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (fns.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (fns.tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGB8, 256, 1, 0, GL_RGB, GL_UNSIGNED_BYTE, identity.as_ptr().cast());
            (fns.pop_attrib)();
            let triangle = (fns.gen_lists)(1);
            if triangle == 0 {
                (fns.delete_program)(double_program);
                (fns.delete_textures)(2, tex.as_ptr());
                (fns.delete_program)(program);
                return None;
            }
            // Compile the triangle once. Calling the list does not consume any
            // of the legacy client vertex arrays owned by the renderer.
            (fns.new_list)(triangle, GL_COMPILE);
            (fns.begin)(GL_TRIANGLES);
            for (s, t) in [(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)] {
                (fns.tex_coord2f)(s, t);
                (fns.vertex2f)(2.0 * s - 1.0, 2.0 * t - 1.0);
            }
            (fns.end)();
            (fns.end_list)();
            Some(GammaPass {
                fns, program, triangle, lut_texture: tex[0], scene_texture: tex[1],
                scene_size: (0, 0), identity: true, double_color: false,
                double_program,
            })
        }
    }

    /// `GLimp_SetGamma`: loads the ramps into the lookup texture.
    pub(crate) fn set_gamma(&mut self, red: &[u16; 256], green: &[u16; 256], blue: &[u16; 256]) {
        let (table, identity) = lut_from_ramps(red, green, blue);
        self.identity = identity;
        self.double_color = self.double_program != 0 && is_double_color(&table);
        let f = &self.fns;
        // SAFETY: current context; `table` holds 256 RGB texels
        unsafe {
            (f.push_attrib)(GL_TEXTURE_BIT);
            (f.bind_texture)(GL_TEXTURE_2D, self.lut_texture);
            (f.tex_sub_image_2d)(GL_TEXTURE_2D, 0, 0, 0, 256, 1, GL_RGB, GL_UNSIGNED_BYTE, table.as_ptr().cast());
            (f.pop_attrib)();
        }
    }

    /// `GLW_ApplyGamma`: runs the back buffer (`w` x `h` pixels) through
    /// the lookup table; nothing for an identity table.
    pub(crate) fn apply(&mut self, w: i32, h: i32, draw_to_back: bool) {
        if self.identity || w <= 0 || h <= 0 {
            return;
        }
        // A front-buffer debug draw still samples GL_BACK on the original path.
        let double_color = self.double_color && draw_to_back;
        let f = &self.fns;
        // SAFETY: current context; every state change is undone by the
        // pops at the end
        unsafe {
            let mut mask = GL_CURRENT_BIT | GL_POLYGON_BIT | GL_VIEWPORT_BIT | GL_ENABLE_BIT | GL_COLOR_BUFFER_BIT;
            if !double_color {
                mask |= GL_TEXTURE_BIT | GL_PIXEL_MODE_BIT;
            }
            (f.push_attrib)(mask);
            for cap in [GL_DEPTH_TEST, GL_BLEND, GL_ALPHA_TEST, GL_CULL_FACE, GL_SCISSOR_TEST, GL_STENCIL_TEST, GL_FOG, GL_CLIP_PLANE0] {
                (f.disable)(cap);
            }
            (f.color_mask)(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
            (f.polygon_mode)(GL_FRONT_AND_BACK, GL_FILL);
            (f.viewport)(0, 0, w, h);

            if double_color {
                (f.use_program)(self.double_program);
                // A white source with DST_COLOR, ONE yields saturate(dst + dst).
                // Alpha is replaced with one, just as in the LUT shader.
                (f.enable)(GL_BLEND);
                (f.blend_func_separate)(GL_DST_COLOR, 1, 1, 0);
            } else {
                (f.use_program)(self.program);
                (f.active_texture)(GL_TEXTURE1);
                (f.bind_texture)(GL_TEXTURE_2D, self.lut_texture);
                (f.active_texture)(GL_TEXTURE0);

                // copy the finished frame into a texture
                (f.bind_texture)(GL_TEXTURE_2D, self.scene_texture);
                if (w, h) != self.scene_size {
                    (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
                    (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
                    (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                    (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                    (f.tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGB8, w, h, 0, GL_RGB, GL_UNSIGNED_BYTE, std::ptr::null());
                    self.scene_size = (w, h);
                }
                (f.read_buffer)(GL_BACK);
                (f.copy_tex_sub_image_2d)(GL_TEXTURE_2D, 0, 0, 0, 0, 0, w, h);
            }
            (f.call_list)(self.triangle);
            (f.use_program)(0);

            (f.pop_attrib)(); // also restores texture bindings and the active unit
        }
    }
}

impl Drop for GammaPass {
    fn drop(&mut self) {
        let f = &self.fns;
        let tex = [self.lut_texture, self.scene_texture];
        // SAFETY: the owning context is still current (see PlatformWindow)
        unsafe {
            (f.delete_textures)(2, tex.as_ptr());
            (f.delete_program)(self.program);
            (f.delete_program)(self.double_program);
            (f.delete_lists)(self.triangle, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_identity_and_overbright() {
        let id: [u16; 256] = std::array::from_fn(|i| (i as u16) << 8 | i as u16);
        let (t, identity) = lut_from_ramps(&id, &id, &id);
        assert!(identity);
        assert_eq!(&t[..6], &[0, 0, 0, 1, 1, 1]);
        // one overbright bit: i << 1, clamped (s_gammatable of R_SetColorMappings)
        let ob: [u16; 256] = std::array::from_fn(|i| {
            let b = (i * 2).min(255) as u16;
            b << 8 | b
        });
        let (t, identity) = lut_from_ramps(&ob, &ob, &ob);
        assert!(!identity);
        assert!(is_double_color(&t));
        let mut tinted = t;
        tinted[255 * 3 + 2] -= 1;
        assert!(!is_double_color(&tinted));
        assert_eq!(t[100 * 3], 200);
        assert_eq!(t[200 * 3 + 2], 255);
    }
}
