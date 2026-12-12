//! Bloom: a glow around the bright parts of the 3D view (`r_bloom`).
//!
//! Not in Quake III 1.32: our extension, with the cvar names of Quake3e.
//! The renderer calls it once the world view is drawn and before the 2D
//! (HUD, console, menus), so text and icons do not glow. Like the shader
//! gamma ([`crate::gamma`]) it needs GLSL 1.20, here also framebuffer
//! objects; without them it does nothing.
//!
//! The view is copied out of the back buffer, and a bright pass keeps what
//! lies above the threshold while shrinking it to a quarter. A chain of
//! [`LEVELS`] textures, each half the size of the one before, is blurred
//! with a separable Gaussian, so the glow spreads both tight and wide. The
//! levels are added on top of the view.

use crate::gamma::gl_fns;
use crate::scene::SceneView;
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
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_RGB: GLenum = 0x1907;
const GL_RGB8: GLint = 0x8051;
const GL_RGB16F: GLint = 0x881B;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_FLOAT: GLenum = 0x1406;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_FRAMEBUFFER: GLenum = 0x8D40;
const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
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
const GL_TRIANGLES: GLenum = 0x0004;
const GL_COMPILE: GLenum = 0x1300;
const GL_ONE: GLenum = 1;
const GL_ZERO: GLenum = 0;
const GL_CURRENT_BIT: u32 = 0x0001;
const GL_POLYGON_BIT: u32 = 0x0008;
const GL_PIXEL_MODE_BIT: u32 = 0x0020;
const GL_VIEWPORT_BIT: u32 = 0x0800;
const GL_ENABLE_BIT: u32 = 0x2000;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_TEXTURE_BIT: u32 = 0x40000;
const GL_TRUE: u8 = 1;

/// Blur levels: a quarter of the view, then an eighth, and so on.
pub(crate) const LEVELS: usize = 4;

const VERTEX_SRC: &str = "#version 120
void main() {
	gl_TexCoord[0] = gl_MultiTexCoord0;
	gl_Position = gl_Vertex;
}
";

/// Four bilinear taps one source texel off the centre average a 4x4 block.
/// The colour is kept in proportion to how far its brightest channel is
/// above the threshold, so hues survive (0 passes everything: a plain
/// downsample).
const BRIGHT_SRC: &str = "#version 120
uniform sampler2D src;
uniform vec2 texel;
uniform float threshold;
uniform vec4 region;
void main() {
	vec2 uv = region.xy + gl_TexCoord[0].st * region.zw;
	vec3 c = 0.25 * ( texture2D( src, uv + texel * vec2( -1.0, -1.0 ) ).rgb
		+ texture2D( src, uv + texel * vec2( 1.0, -1.0 ) ).rgb
		+ texture2D( src, uv + texel * vec2( -1.0, 1.0 ) ).rgb
		+ texture2D( src, uv + texel * vec2( 1.0, 1.0 ) ).rgb );
	float l = max( c.r, max( c.g, c.b ) );
	gl_FragColor = vec4( c * ( max( l - threshold, 0.0 ) / max( l, 0.0001 ) ), 1.0 );
}
";

/// A 9-tap Gaussian along `dir` in 5 bilinear fetches.
const BLUR_SRC: &str = "#version 120
uniform sampler2D src;
uniform vec2 dir;
void main() {
	vec2 uv = gl_TexCoord[0].st;
	vec3 c = texture2D( src, uv ).rgb * 0.2270270270;
	c += ( texture2D( src, uv + dir * 1.3846153846 ).rgb + texture2D( src, uv - dir * 1.3846153846 ).rgb ) * 0.3162162162;
	c += ( texture2D( src, uv + dir * 3.2307692308 ).rgb + texture2D( src, uv - dir * 3.2307692308 ).rgb ) * 0.0702702703;
	gl_FragColor = vec4( c, 1.0 );
}
";

const COMBINE_SRC: &str = "#version 120
uniform sampler2D l0;
uniform sampler2D l1;
uniform sampler2D l2;
uniform sampler2D l3;
uniform float intensity;
void main() {
	vec2 uv = gl_TexCoord[0].st;
	vec3 c = texture2D( l0, uv ).rgb + texture2D( l1, uv ).rgb
		+ texture2D( l2, uv ).rgb + texture2D( l3, uv ).rgb;
	gl_FragColor = vec4( c * intensity, 1.0 );
}
";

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
    uniform1f = "glUniform1f"(l: GLint, v: f32);
    uniform2f = "glUniform2f"(l: GLint, x: f32, y: f32);
    uniform4f = "glUniform4f"(l: GLint, x: f32, y: f32, z: f32, w: f32);
    gen_textures = "glGenTextures"(n: GLsizei, t: *mut GLuint);
    delete_textures = "glDeleteTextures"(n: GLsizei, t: *const GLuint);
    bind_texture = "glBindTexture"(t: GLenum, id: GLuint);
    tex_parameteri = "glTexParameteri"(t: GLenum, p: GLenum, v: GLint);
    tex_image_2d = "glTexImage2D"(t: GLenum, l: GLint, i: GLint, w: GLsizei, h: GLsizei, b: GLint, f: GLenum, ty: GLenum, d: *const c_void);
    copy_tex_sub_image_2d = "glCopyTexSubImage2D"(t: GLenum, l: GLint, xo: GLint, yo: GLint, x: GLint, y: GLint, w: GLsizei, h: GLsizei);
    gen_framebuffers = "glGenFramebuffers"(n: GLsizei, f: *mut GLuint);
    delete_framebuffers = "glDeleteFramebuffers"(n: GLsizei, f: *const GLuint);
    bind_framebuffer = "glBindFramebuffer"(t: GLenum, f: GLuint);
    framebuffer_texture_2d = "glFramebufferTexture2D"(t: GLenum, a: GLenum, tt: GLenum, tex: GLuint, level: GLint);
    check_framebuffer_status = "glCheckFramebufferStatus"(t: GLenum) -> GLenum;
    enable = "glEnable"(cap: GLenum);
    disable = "glDisable"(c: GLenum);
    blend_func_separate = "glBlendFuncSeparate"(src: GLenum, dst: GLenum, src_alpha: GLenum, dst_alpha: GLenum);
    active_texture = "glActiveTexture"(t: GLenum);
    push_attrib = "glPushAttrib"(m: u32);
    pop_attrib = "glPopAttrib"();
    color_mask = "glColorMask"(r: u8, g: u8, b: u8, a: u8);
    polygon_mode = "glPolygonMode"(f: GLenum, m: GLenum);
    viewport = "glViewport"(x: GLint, y: GLint, w: GLsizei, h: GLsizei);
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

/// The sizes of the blur levels of a `w` x `h` view.
pub(crate) fn level_sizes(w: i32, h: i32) -> [(i32, i32); LEVELS] {
    std::array::from_fn(|i| ((w >> (2 + i)).max(1), (h >> (2 + i)).max(1)))
}

/// One blur level: a texture and its ping-pong partner, each with a
/// framebuffer drawing into it.
struct Level {
    tex: [GLuint; 2],
    fbo: [GLuint; 2],
    size: (i32, i32),
}

/// The compiled programs and the textures sized for the current view.
pub(crate) struct BloomPass {
    fns: Fns,
    bright: GLuint,
    blur: GLuint,
    combine: GLuint,
    u_texel: GLint,
    u_threshold: GLint,
    u_region: GLint,
    u_dir: GLint,
    u_intensity: GLint,
    triangle: GLuint,
    scene: GLuint,
    size: (i32, i32),
    levels: Vec<Level>,
    /// The levels could not be made renderable: give up quietly.
    broken: bool,
}

impl BloomPass {
    /// Compiles the programs in the current context. `None` without GLSL
    /// 1.20 or framebuffer objects.
    pub(crate) fn new(get: &dyn Fn(&str) -> *const c_void) -> Option<BloomPass> {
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
            let programs = [link(BRIGHT_SRC), link(BLUR_SRC), link(COMBINE_SRC)];
            (fns.delete_shader)(vs);
            let [Some(bright), Some(blur), Some(combine)] = programs else {
                for p in programs.into_iter().flatten() {
                    (fns.delete_program)(p);
                }
                return None;
            };
            let uniform = |p: GLuint, name: &std::ffi::CStr| (fns.get_uniform_location)(p, name.as_ptr());
            (fns.use_program)(bright);
            (fns.uniform1i)(uniform(bright, c"src"), 0);
            (fns.use_program)(blur);
            (fns.uniform1i)(uniform(blur, c"src"), 0);
            (fns.use_program)(combine);
            for (i, name) in [c"l0", c"l1", c"l2", c"l3"].into_iter().enumerate() {
                (fns.uniform1i)(uniform(combine, name), i as GLint);
            }
            (fns.use_program)(0);
            let (u_texel, u_threshold) = (uniform(bright, c"texel"), uniform(bright, c"threshold"));
            let u_region = uniform(bright, c"region");
            let u_dir = uniform(blur, c"dir");
            let u_intensity = uniform(combine, c"intensity");

            let triangle = (fns.gen_lists)(1);
            if triangle == 0 {
                for p in [bright, blur, combine] {
                    (fns.delete_program)(p);
                }
                return None;
            }
            // one triangle over the whole viewport, texture 0..1 inside it
            (fns.new_list)(triangle, GL_COMPILE);
            (fns.begin)(GL_TRIANGLES);
            for (s, t) in [(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)] {
                (fns.tex_coord2f)(s, t);
                (fns.vertex2f)(2.0 * s - 1.0, 2.0 * t - 1.0);
            }
            (fns.end)();
            (fns.end_list)();
            Some(BloomPass {
                fns,
                bright,
                blur,
                combine,
                u_texel,
                u_threshold,
                u_region,
                u_dir,
                u_intensity,
                triangle,
                scene: 0,
                size: (0, 0),
                levels: Vec::new(),
                broken: false,
            })
        }
    }

    /// A linear, edge-clamped texture of `w` x `h` (in the bound unit).
    ///
    /// # Safety
    /// The context is current.
    unsafe fn texture(&self, w: i32, h: i32, format: GLint) -> GLuint {
        let f = &self.fns;
        let mut t = 0;
        // SAFETY: current context (the caller's contract)
        unsafe {
            (f.gen_textures)(1, &mut t);
            (f.bind_texture)(GL_TEXTURE_2D, t);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            let ty = if format == GL_RGB8 { GL_UNSIGNED_BYTE } else { GL_FLOAT };
            (f.tex_image_2d)(GL_TEXTURE_2D, 0, format, w, h, 0, GL_RGB, ty, std::ptr::null());
        }
        t
    }

    /// Frees the view-sized textures.
    fn release(&mut self) {
        let f = &self.fns;
        // SAFETY: the owning context is current
        unsafe {
            for l in self.levels.drain(..) {
                (f.delete_framebuffers)(2, l.fbo.as_ptr());
                (f.delete_textures)(2, l.tex.as_ptr());
            }
            if self.scene != 0 {
                (f.delete_textures)(1, &self.scene);
            }
        }
        self.scene = 0;
        self.size = (0, 0);
    }

    /// (Re)creates the textures for a `w` x `h` view: half-float levels
    /// where they can be drawn into, else 8-bit ones.
    ///
    /// # Safety
    /// The context is current and the texture bindings are saved.
    unsafe fn resize(&mut self, w: i32, h: i32) -> bool {
        self.release();
        // SAFETY: current context (the caller's contract)
        unsafe {
            self.scene = self.texture(w, h, GL_RGB8);
            self.size = (w, h);
            'formats: for format in [GL_RGB16F, GL_RGB8] {
                let f = &self.fns;
                for l in self.levels.drain(..) {
                    (f.delete_framebuffers)(2, l.fbo.as_ptr());
                    (f.delete_textures)(2, l.tex.as_ptr());
                }
                for (lw, lh) in level_sizes(w, h) {
                    let tex = [self.texture(lw, lh, format), self.texture(lw, lh, format)];
                    let f = &self.fns;
                    let mut fbo = [0; 2];
                    (f.gen_framebuffers)(2, fbo.as_mut_ptr());
                    self.levels.push(Level { tex, fbo, size: (lw, lh) });
                    for k in 0..2 {
                        (f.bind_framebuffer)(GL_FRAMEBUFFER, fbo[k]);
                        (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, tex[k], 0);
                        let ok = (f.check_framebuffer_status)(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
                        (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
                        if !ok {
                            continue 'formats;
                        }
                    }
                }
                return true;
            }
        }
        false
    }

    /// Adds the glow of the view at `x`, `y` (lower left, window pixels),
    /// `w` x `h`, to the window's back buffer, or with `scene` (`r_fbo`)
    /// to the scene buffer, read from its texture. `threshold` and
    /// `intensity` are in framebuffer units (before the overbright of the
    /// gamma pass).
    pub(crate) fn apply(
        &mut self,
        [x, y, w, h]: [i32; 4],
        scene: Option<SceneView>,
        threshold: f32,
        intensity: f32,
    ) {
        if self.broken || w < 8 || h < 8 || intensity <= 0.0 {
            return;
        }
        // SAFETY: current context; every state change but the program and
        // the framebuffer binding (both reset to 0) is undone by the pop
        unsafe {
            let f = &self.fns;
            (f.push_attrib)(
                GL_CURRENT_BIT
                    | GL_POLYGON_BIT
                    | GL_VIEWPORT_BIT
                    | GL_ENABLE_BIT
                    | GL_COLOR_BUFFER_BIT
                    | GL_TEXTURE_BIT
                    | GL_PIXEL_MODE_BIT,
            );
            for cap in [GL_DEPTH_TEST, GL_BLEND, GL_ALPHA_TEST, GL_CULL_FACE, GL_SCISSOR_TEST, GL_STENCIL_TEST, GL_FOG, GL_CLIP_PLANE0] {
                (f.disable)(cap);
            }
            (f.color_mask)(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
            (f.polygon_mode)(GL_FRONT_AND_BACK, GL_FILL);
            (f.active_texture)(GL_TEXTURE0);
            if self.size != (w, h) && !self.resize(w, h) {
                self.broken = true;
                self.release();
                (self.fns.pop_attrib)();
                (self.fns.bind_framebuffer)(GL_FRAMEBUFFER, scene.map_or(0, |v| v.fbo));
                return;
            }
            let f = &self.fns;

            // the view: the scene buffer's texture, or out of the back buffer
            (f.use_program)(self.bright);
            let mut src = match scene {
                Some(v) => {
                    let (sw, sh) = (v.size.0 as f32, v.size.1 as f32);
                    (f.uniform2f)(self.u_texel, 1.0 / sw, 1.0 / sh);
                    (f.uniform4f)(self.u_region, x as f32 / sw, y as f32 / sh, w as f32 / sw, h as f32 / sh);
                    v.color
                }
                None => {
                    (f.bind_texture)(GL_TEXTURE_2D, self.scene);
                    (f.copy_tex_sub_image_2d)(GL_TEXTURE_2D, 0, 0, 0, x, y, w, h);
                    (f.uniform2f)(self.u_texel, 1.0 / w as f32, 1.0 / h as f32);
                    (f.uniform4f)(self.u_region, 0.0, 0.0, 1.0, 1.0);
                    self.scene
                }
            };

            // bright pass into level 0, then blur and shrink down the chain
            (f.uniform1f)(self.u_threshold, threshold);
            for (i, l) in self.levels.iter().enumerate() {
                if i > 0 {
                    let (pw, ph) = self.levels[i - 1].size;
                    (f.use_program)(self.bright);
                    (f.uniform2f)(self.u_texel, 1.0 / pw as f32, 1.0 / ph as f32);
                    (f.uniform4f)(self.u_region, 0.0, 0.0, 1.0, 1.0);
                    (f.uniform1f)(self.u_threshold, 0.0);
                }
                (f.bind_framebuffer)(GL_FRAMEBUFFER, l.fbo[0]);
                (f.viewport)(0, 0, l.size.0, l.size.1);
                (f.bind_texture)(GL_TEXTURE_2D, src);
                (f.call_list)(self.triangle);

                (f.use_program)(self.blur);
                for (from, to, dir) in [(0, 1, (1.0 / l.size.0 as f32, 0.0)), (1, 0, (0.0, 1.0 / l.size.1 as f32))] {
                    (f.bind_framebuffer)(GL_FRAMEBUFFER, l.fbo[to]);
                    (f.bind_texture)(GL_TEXTURE_2D, l.tex[from]);
                    (f.uniform2f)(self.u_dir, dir.0, dir.1);
                    (f.call_list)(self.triangle);
                }
                src = l.tex[0];
            }

            // add the levels onto the view, keeping the destination alpha
            (f.bind_framebuffer)(GL_FRAMEBUFFER, scene.map_or(0, |v| v.color_fbo));
            (f.viewport)(x, y, w, h);
            (f.use_program)(self.combine);
            (f.uniform1f)(self.u_intensity, intensity);
            for (i, l) in self.levels.iter().enumerate() {
                (f.active_texture)(GL_TEXTURE0 + i as GLenum);
                (f.bind_texture)(GL_TEXTURE_2D, l.tex[0]);
            }
            (f.active_texture)(GL_TEXTURE0);
            (f.enable)(GL_BLEND);
            (f.blend_func_separate)(GL_ONE, GL_ONE, GL_ZERO, GL_ONE);
            (f.call_list)(self.triangle);
            (f.use_program)(0);
            (f.pop_attrib)(); // also restores texture bindings and the active unit
            // the frame goes on in the scene buffer
            (f.bind_framebuffer)(GL_FRAMEBUFFER, scene.map_or(0, |v| v.fbo));
        }
    }
}

impl Drop for BloomPass {
    fn drop(&mut self) {
        self.release();
        let f = &self.fns;
        // SAFETY: the owning context is still current (see PlatformWindow)
        unsafe {
            for p in [self.bright, self.blur, self.combine] {
                (f.delete_program)(p);
            }
            (f.delete_lists)(self.triangle, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_halve_from_a_quarter() {
        assert_eq!(level_sizes(1280, 960), [(320, 240), (160, 120), (80, 60), (40, 30)]);
        assert_eq!(level_sizes(20, 9), [(5, 2), (2, 1), (1, 1), (1, 1)]);
    }
}
