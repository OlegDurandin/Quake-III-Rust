//! The scene buffer (`r_fbo`): the frame is drawn off screen in floating
//! point and presented through a shader.
//!
//! Not in Quake III 1.32: our extension (the cvar name follows Quake3e).
//! Retail draws straight into the 8-bit window, so additive light above
//! white is lost as it is drawn, and the gamma pass can only stretch what
//! is left. Here the frame goes into a half-float colour buffer with a
//! depth and stencil buffer, multisampled when `r_ext_multisample` asks
//! for it (the window itself then has no samples). Once a world view is
//! drawn it is resolved into textures, which the post passes
//! ([`crate::ssao`], [`crate::bloom`]) read directly, and the rest of the
//! frame (the 2D) is drawn into the resolved buffer. [`SceneTarget::present`]
//! applies overbright, gamma and the `r_tonemap` shoulder to the floating
//! point colour and writes the window's back buffer, which a screenshot
//! then reads as it is.

use crate::gamma::gl_fns;
pub(crate) use q3_renderer::glimp::PresentParams;
use q3_shared::com_printf;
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
const GL_TEXTURE_COMPARE_MODE: GLenum = 0x884C;
const GL_LINEAR: GLint = 0x2601;
const GL_NEAREST: GLint = 0x2600;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_RGBA: GLenum = 0x1908;
const GL_RGBA16F: GLint = 0x881A;
const GL_FLOAT: GLenum = 0x1406;
const GL_DEPTH_STENCIL: GLenum = 0x84F9;
const GL_DEPTH24_STENCIL8: GLint = 0x88F0;
const GL_UNSIGNED_INT_24_8: GLenum = 0x84FA;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_FRAMEBUFFER: GLenum = 0x8D40;
const GL_READ_FRAMEBUFFER: GLenum = 0x8CA8;
const GL_DRAW_FRAMEBUFFER: GLenum = 0x8CA9;
const GL_RENDERBUFFER: GLenum = 0x8D41;
const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
const GL_DEPTH_STENCIL_ATTACHMENT: GLenum = 0x821A;
const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
const GL_COLOR_BUFFER_BIT_MASK: u32 = 0x4000;
const GL_DEPTH_BUFFER_BIT: u32 = 0x0100;
const GL_STENCIL_BUFFER_BIT: u32 = 0x0400;
const GL_BACK: GLenum = 0x0405;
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
const GL_CURRENT_BIT: u32 = 0x0001;
const GL_POLYGON_BIT: u32 = 0x0008;
const GL_VIEWPORT_BIT: u32 = 0x0800;
const GL_ENABLE_BIT: u32 = 0x2000;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_TEXTURE_BIT: u32 = 0x40000;
const GL_TRUE: u8 = 1;

/// Where the present shader leaves the straight line under `r_tonemap`,
/// as in the renderer's lookup table.
pub(crate) const TONEMAP_KNEE: f32 = 0.75;

const VERTEX_SRC: &str = "#version 120
void main() {
	gl_TexCoord[0] = gl_MultiTexCoord0;
	gl_Position = gl_Vertex;
}
";

/// Retail's ramp is `clamp( 2^bits * pow( c, 1 / gamma ) )` in bytes; the
/// same in floating point, with the exponential shoulder of `r_tonemap`
/// in place of the clamp.
fn present_src() -> String {
    format!(
        "#version 120
uniform sampler2D scene;
uniform float scale;
uniform float inv_gamma;
uniform float tonemap;
vec3 shoulder( vec3 y ) {{
	const float k = {k:.4};
	vec3 soft = k + ( 1.0 - k ) * ( 1.0 - exp( -( y - k ) / ( 1.0 - k ) ) );
	return mix( y, soft, step( k, y ) );
}}
void main() {{
	vec3 c = max( texture2D( scene, gl_TexCoord[0].st ).rgb, 0.0 );
	c = pow( c, vec3( inv_gamma ) ) * scale;
	c = tonemap > 0.5 ? shoulder( c ) : min( c, 1.0 );
	gl_FragColor = vec4( c, 1.0 );
}}
",
        k = TONEMAP_KNEE
    )
}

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
    gen_textures = "glGenTextures"(n: GLsizei, t: *mut GLuint);
    delete_textures = "glDeleteTextures"(n: GLsizei, t: *const GLuint);
    bind_texture = "glBindTexture"(t: GLenum, id: GLuint);
    tex_parameteri = "glTexParameteri"(t: GLenum, p: GLenum, v: GLint);
    tex_image_2d = "glTexImage2D"(t: GLenum, l: GLint, i: GLint, w: GLsizei, h: GLsizei, b: GLint, f: GLenum, ty: GLenum, d: *const c_void);
    gen_framebuffers = "glGenFramebuffers"(n: GLsizei, f: *mut GLuint);
    delete_framebuffers = "glDeleteFramebuffers"(n: GLsizei, f: *const GLuint);
    bind_framebuffer = "glBindFramebuffer"(t: GLenum, f: GLuint);
    framebuffer_texture_2d = "glFramebufferTexture2D"(t: GLenum, a: GLenum, tt: GLenum, tex: GLuint, level: GLint);
    framebuffer_renderbuffer = "glFramebufferRenderbuffer"(t: GLenum, a: GLenum, rt: GLenum, rb: GLuint);
    check_framebuffer_status = "glCheckFramebufferStatus"(t: GLenum) -> GLenum;
    gen_renderbuffers = "glGenRenderbuffers"(n: GLsizei, r: *mut GLuint);
    delete_renderbuffers = "glDeleteRenderbuffers"(n: GLsizei, r: *const GLuint);
    bind_renderbuffer = "glBindRenderbuffer"(t: GLenum, r: GLuint);
    renderbuffer_storage_multisample = "glRenderbufferStorageMultisample"(t: GLenum, samples: GLsizei, format: GLint, w: GLsizei, h: GLsizei);
    blit_framebuffer = "glBlitFramebuffer"(sx0: GLint, sy0: GLint, sx1: GLint, sy1: GLint, dx0: GLint, dy0: GLint, dx1: GLint, dy1: GLint, mask: u32, filter: GLenum);
    draw_buffer = "glDrawBuffer"(m: GLenum);
    read_buffer = "glReadBuffer"(m: GLenum);
    disable = "glDisable"(c: GLenum);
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

/// The resolved scene, for the post passes: textures to read and the
/// framebuffers to draw back into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SceneView {
    /// Half-float colour, linear filtered.
    pub color: GLuint,
    /// Depth and stencil, nearest filtered, no comparison.
    pub depth: GLuint,
    /// Draws into `color` alone: for composites that read `depth`.
    pub color_fbo: GLuint,
    /// Draws into `color` with `depth`: where the frame continues.
    pub fbo: GLuint,
    pub size: (i32, i32),
}

/// The off-screen frame of one context.
pub(crate) struct SceneTarget {
    fns: Fns,
    program: GLuint,
    u_scale: GLint,
    u_inv_gamma: GLint,
    u_tonemap: GLint,
    triangle: GLuint,
    samples: i32,
    size: (i32, i32),
    /// Multisampled framebuffer and its colour and depth renderbuffers
    /// (all 0 without multisampling).
    ms: (GLuint, GLuint, GLuint),
    view: Option<SceneView>,
    /// This frame's multisampled drawing is resolved, and drawing moved on
    /// to the resolved buffer.
    resolved: bool,
    params: PresentParams,
    broken: bool,
}

impl SceneTarget {
    /// Compiles the present shader in the current context. `None` without
    /// GLSL 1.20 or framebuffer objects.
    pub(crate) fn new(get: &dyn Fn(&str) -> *const c_void, samples: i32) -> Option<SceneTarget> {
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
            let Some(fs) = compile(GL_FRAGMENT_SHADER, &present_src()) else {
                (fns.delete_shader)(vs);
                return None;
            };
            let program = (fns.create_program)();
            (fns.attach_shader)(program, vs);
            (fns.attach_shader)(program, fs);
            (fns.link_program)(program);
            (fns.delete_shader)(vs);
            (fns.delete_shader)(fs);
            let mut ok = 0;
            (fns.get_programiv)(program, GL_LINK_STATUS, &mut ok);
            if ok == 0 {
                (fns.delete_program)(program);
                return None;
            }
            let loc = |name: &std::ffi::CStr| (fns.get_uniform_location)(program, name.as_ptr());
            (fns.use_program)(program);
            (fns.uniform1i)(loc(c"scene"), 0);
            (fns.use_program)(0);
            let (u_scale, u_inv_gamma, u_tonemap) = (loc(c"scale"), loc(c"inv_gamma"), loc(c"tonemap"));
            let triangle = (fns.gen_lists)(1);
            if triangle == 0 {
                (fns.delete_program)(program);
                return None;
            }
            (fns.new_list)(triangle, GL_COMPILE);
            (fns.begin)(GL_TRIANGLES);
            for (s, t) in [(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)] {
                (fns.tex_coord2f)(s, t);
                (fns.vertex2f)(2.0 * s - 1.0, 2.0 * t - 1.0);
            }
            (fns.end)();
            (fns.end_list)();
            Some(SceneTarget {
                fns,
                program,
                u_scale,
                u_inv_gamma,
                u_tonemap,
                triangle,
                samples: samples.clamp(0, 16),
                size: (0, 0),
                ms: (0, 0, 0),
                view: None,
                resolved: false,
                params: PresentParams::default(),
                broken: false,
            })
        }
    }

    pub(crate) fn set_params(&mut self, params: PresentParams) {
        self.params = params;
    }

    /// Frees the buffers.
    fn release(&mut self) {
        let f = &self.fns;
        // SAFETY: the owning context is current
        unsafe {
            (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            if let Some(v) = self.view.take() {
                (f.delete_framebuffers)(2, [v.fbo, v.color_fbo].as_ptr());
                (f.delete_textures)(2, [v.color, v.depth].as_ptr());
            }
            let (fbo, c, d) = self.ms;
            if fbo != 0 {
                (f.delete_framebuffers)(1, &fbo);
                (f.delete_renderbuffers)(2, [c, d].as_ptr());
            }
        }
        self.ms = (0, 0, 0);
        self.size = (0, 0);
    }

    /// (Re)creates the buffers for a `w` x `h` drawable.
    ///
    /// # Safety
    /// The context is current; texture unit 0's binding is saved.
    unsafe fn resize(&mut self, w: i32, h: i32) -> bool {
        self.release();
        let f = &self.fns;
        // SAFETY: current context (the caller's contract)
        unsafe {
            let texture = |internal: GLint, format: GLenum, ty: GLenum, filter: GLint| {
                let mut t = 0;
                (f.gen_textures)(1, &mut t);
                (f.bind_texture)(GL_TEXTURE_2D, t);
                (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
                (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);
                (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                if format == GL_DEPTH_STENCIL {
                    (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_COMPARE_MODE, 0);
                }
                (f.tex_image_2d)(GL_TEXTURE_2D, 0, internal, w, h, 0, format, ty, std::ptr::null());
                t
            };
            let color = texture(GL_RGBA16F, GL_RGBA, GL_FLOAT, GL_LINEAR);
            let depth = texture(GL_DEPTH24_STENCIL8, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, GL_NEAREST);
            let mut fbos = [0; 2];
            (f.gen_framebuffers)(2, fbos.as_mut_ptr());
            let complete = || (f.check_framebuffer_status)(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
            (f.bind_framebuffer)(GL_FRAMEBUFFER, fbos[0]);
            (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, color, 0);
            (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACHMENT, GL_TEXTURE_2D, depth, 0);
            let mut ok = complete();
            (f.bind_framebuffer)(GL_FRAMEBUFFER, fbos[1]);
            (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, color, 0);
            ok &= complete();
            self.view = Some(SceneView { color, depth, color_fbo: fbos[1], fbo: fbos[0], size: (w, h) });
            self.size = (w, h);
            if ok && self.samples > 1 {
                let mut rb = [0; 2];
                (f.gen_renderbuffers)(2, rb.as_mut_ptr());
                for (r, format) in rb.iter().zip([GL_RGBA16F, GL_DEPTH24_STENCIL8]) {
                    (f.bind_renderbuffer)(GL_RENDERBUFFER, *r);
                    (f.renderbuffer_storage_multisample)(GL_RENDERBUFFER, self.samples, format, w, h);
                }
                (f.bind_renderbuffer)(GL_RENDERBUFFER, 0);
                let mut fbo = 0;
                (f.gen_framebuffers)(1, &mut fbo);
                (f.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
                (f.framebuffer_renderbuffer)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rb[0]);
                (f.framebuffer_renderbuffer)(GL_FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACHMENT, GL_RENDERBUFFER, rb[1]);
                self.ms = (fbo, rb[0], rb[1]);
                ok &= complete();
            }
            (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            ok
        }
    }

    /// Whether the scene buffer is in use: false once it failed.
    pub(crate) fn active(&self) -> bool {
        !self.broken
    }

    /// Starts a frame of a `w` x `h` drawable: binds the buffer the frame is
    /// drawn into. False if the buffers could not be made (the frame then
    /// goes to the window as in retail, from now on).
    pub(crate) fn begin(&mut self, w: i32, h: i32) -> bool {
        if self.broken || w <= 0 || h <= 0 {
            return false;
        }
        // SAFETY: current context; the texture binding is restored
        unsafe {
            if self.size != (w, h) {
                (self.fns.push_attrib)(GL_TEXTURE_BIT);
                (self.fns.active_texture)(GL_TEXTURE0);
                let ok = self.resize(w, h);
                (self.fns.pop_attrib)();
                if !ok {
                    self.release();
                    self.broken = true;
                    com_printf!("WARNING: r_fbo: can't create the scene buffer, drawing to the window\n");
                    return false;
                }
            }
            let fbo = if self.ms.0 != 0 { self.ms.0 } else { self.view.map_or(0, |v| v.fbo) };
            (self.fns.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
        }
        self.resolved = false;
        true
    }

    /// The scene so far, resolved into textures: drawing goes on in the
    /// resolved buffer (so the multisampling of the rest of the frame is
    /// lost: the 2D needs none). Also makes the depth readable for
    /// `glReadPixels` (flares).
    pub(crate) fn resolve(&mut self) -> Option<SceneView> {
        let v = self.view?;
        if self.broken {
            return None;
        }
        if self.ms.0 != 0 && !self.resolved {
            let f = &self.fns;
            let (w, h) = v.size;
            // SAFETY: current context; both buffers are w x h
            unsafe {
                (f.bind_framebuffer)(GL_READ_FRAMEBUFFER, self.ms.0);
                (f.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, v.fbo);
                (f.blit_framebuffer)(0, 0, w, h, 0, 0, w, h, GL_COLOR_BUFFER_BIT_MASK, GL_NEAREST as GLenum);
                (f.blit_framebuffer)(0, 0, w, h, 0, 0, w, h, GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT, GL_NEAREST as GLenum);
                (f.bind_framebuffer)(GL_FRAMEBUFFER, v.fbo);
            }
        }
        self.resolved = true;
        Some(v)
    }

    /// Draws the frame into the window's back buffer through overbright,
    /// gamma and tonemapping, and leaves the window's framebuffer bound.
    /// `w` x `h` is the drawable.
    pub(crate) fn present(&mut self, w: i32, h: i32) {
        let Some(v) = self.resolve() else { return };
        let f = &self.fns;
        let p = self.params;
        // SAFETY: current context; every state change but the program and
        // the framebuffer binding (the window's from now on) is undone by
        // the pop
        unsafe {
            (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            (f.draw_buffer)(GL_BACK);
            (f.read_buffer)(GL_BACK);
            (f.push_attrib)(GL_CURRENT_BIT | GL_POLYGON_BIT | GL_VIEWPORT_BIT | GL_ENABLE_BIT | GL_COLOR_BUFFER_BIT | GL_TEXTURE_BIT);
            for cap in [GL_DEPTH_TEST, GL_BLEND, GL_ALPHA_TEST, GL_CULL_FACE, GL_SCISSOR_TEST, GL_STENCIL_TEST, GL_FOG, GL_CLIP_PLANE0] {
                (f.disable)(cap);
            }
            (f.color_mask)(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
            (f.polygon_mode)(GL_FRONT_AND_BACK, GL_FILL);
            (f.viewport)(0, 0, w, h);
            (f.use_program)(self.program);
            (f.uniform1f)(self.u_scale, (1 << p.overbright_bits.clamp(0, 4)) as f32);
            (f.uniform1f)(self.u_inv_gamma, 1.0 / p.gamma.clamp(0.5, 3.0));
            (f.uniform1f)(self.u_tonemap, if p.tonemap { 1.0 } else { 0.0 });
            (f.active_texture)(GL_TEXTURE0);
            (f.bind_texture)(GL_TEXTURE_2D, v.color);
            (f.call_list)(self.triangle);
            (f.use_program)(0);
            (f.pop_attrib)();
        }
    }
}

impl SceneTarget {
    /// `r_supersample`: after [`SceneTarget::present`], point
    /// `glReadPixels` at the full-size scene (the next frame's
    /// [`SceneTarget::begin`] binds both targets again).
    pub(crate) fn read_from_scene(&mut self) {
        if let Some(v) = self.view {
            // SAFETY: current context; `v.fbo` is the resolved buffer
            unsafe { (self.fns.bind_framebuffer)(GL_READ_FRAMEBUFFER, v.fbo) };
        }
    }
}

impl Drop for SceneTarget {
    fn drop(&mut self) {
        self.release();
        let f = &self.fns;
        // SAFETY: the owning context is still current (see PlatformWindow)
        unsafe {
            (f.delete_program)(self.program);
            (f.delete_lists)(self.triangle, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The present shader's curve, evaluated as the shader does, against
    /// the renderer's byte ramp for retail settings.
    fn shade(c: f32, p: PresentParams) -> f32 {
        let y = c.max(0.0).powf(1.0 / p.gamma) * (1 << p.overbright_bits) as f32;
        if p.tonemap {
            let k = TONEMAP_KNEE;
            if y < k { y } else { k + (1.0 - k) * (1.0 - (-(y - k) / (1.0 - k)).exp()) }
        } else {
            y.min(1.0)
        }
    }

    #[test]
    fn present_curve_matches_the_retail_ramp() {
        for (gamma, bits) in [(1.0, 1), (1.8, 1), (1.3, 0)] {
            let p = PresentParams { gamma, overbright_bits: bits, tonemap: false };
            for i in 0..256 {
                let retail = {
                    let inf = if gamma == 1.0 {
                        i
                    } else {
                        (255.0 * ((i as f32 / 255.0) as f64).powf((1.0 / gamma) as f64) + 0.5) as i32
                    };
                    (inf << bits).clamp(0, 255)
                };
                let ours = (shade(i as f32 / 255.0, p) * 255.0).round() as i32;
                assert!((ours - retail).abs() <= 2, "{gamma} {bits} {i}: {ours} vs {retail}");
            }
        }
    }

    #[test]
    fn present_shader_names_its_knee() {
        assert!(present_src().contains("const float k = 0.7500;"));
        let p = PresentParams { gamma: 1.0, overbright_bits: 2, tonemap: true };
        // four times white (full input at two overbright bits) stays below it
        assert!(shade(1.0, p) < 1.0 && shade(1.0, p) > 0.99);
    }
}
