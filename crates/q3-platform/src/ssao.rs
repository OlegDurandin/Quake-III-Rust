//! Screen-space ambient occlusion (`r_ssao`).
//!
//! Not in Quake III 1.32: our extension. Lightmaps only darken corners a
//! map compiler put there, and models get none at all. This pass darkens
//! creases, corners and contact points of everything in the 3D view from
//! its depth buffer, like [`crate::bloom`] once the world view is drawn and
//! before the 2D. It needs GLSL 1.20 and framebuffer objects with
//! `glBlitFramebuffer`; without them it does nothing.
//!
//! 1. The depth of the view is blitted (and, with multisampling, resolved)
//!    into a depth texture.
//! 2. For each pixel the eye-space position is rebuilt from the depth and
//!    the projection, and the normal from its screen derivatives. [`SAMPLES`]
//!    points in the hemisphere above it, `radius` units out and turned by a
//!    4x4 pixel pattern, are projected back: each one behind the depth
//!    buffer is occluded, faded out where the occluder is much farther
//!    than the radius (no dark halos around things in front).
//! 3. A depth-aware 4x4 blur removes the pattern, and the result multiplies
//!    the view.
//!
//! Weapon models are drawn with the depth range squeezed into 0..0.3
//! (`RF_DEPTHHACK`) and the sky at depth 1: both are left alone.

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
const GL_TEXTURE_COMPARE_MODE: GLenum = 0x884C;
const GL_NEAREST: GLint = 0x2600;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_RGB: GLenum = 0x1907;
const GL_RGB8: GLint = 0x8051;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_DEPTH_COMPONENT: GLenum = 0x1902;
const GL_DEPTH_COMPONENT24: GLint = 0x81A6;
const GL_DEPTH_STENCIL: GLenum = 0x84F9;
const GL_DEPTH24_STENCIL8: GLint = 0x88F0;
const GL_UNSIGNED_INT: GLenum = 0x1405;
const GL_UNSIGNED_INT_24_8: GLenum = 0x84FA;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_TEXTURE1: GLenum = 0x84C1;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_FRAMEBUFFER: GLenum = 0x8D40;
const GL_READ_FRAMEBUFFER: GLenum = 0x8CA8;
const GL_DRAW_FRAMEBUFFER: GLenum = 0x8CA9;
const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
const GL_DEPTH_ATTACHMENT: GLenum = 0x8D00;
const GL_DEPTH_STENCIL_ATTACHMENT: GLenum = 0x821A;
const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
const GL_DEPTH_BUFFER_BIT: u32 = 0x0100;
const GL_NONE: GLenum = 0;
const GL_NO_ERROR: GLenum = 0;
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
const GL_SRC_COLOR: GLenum = 0x0300;
const GL_CURRENT_BIT: u32 = 0x0001;
const GL_POLYGON_BIT: u32 = 0x0008;
const GL_PIXEL_MODE_BIT: u32 = 0x0020;
const GL_VIEWPORT_BIT: u32 = 0x0800;
const GL_ENABLE_BIT: u32 = 0x2000;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_TEXTURE_BIT: u32 = 0x40000;
const GL_TRUE: u8 = 1;

/// Occlusion samples per pixel.
pub(crate) const SAMPLES: usize = 16;

const VERTEX_SRC: &str = "#version 120
void main() {
	gl_Position = gl_Vertex;
}
";

/// Shared by both fragment programs: depth to eye space.
const COMMON_SRC: &str = "
uniform sampler2D depth;
uniform vec2 inv_size;
uniform vec4 vp;
uniform vec4 proj;
uniform vec2 off;
float depth_at( vec2 fc ) { return texture2D( depth, fc * inv_size ).r; }
float eye_z( float d ) { return -proj.w / ( 2.0 * d - 1.0 + proj.z ); }
vec3 eye_pos( vec2 fc, float d ) {
	float z = eye_z( d );
	vec2 ndc = ( fc - vp.xy ) / vp.zw * 2.0 - 1.0;
	return vec3( -z * ( ndc.x + off.x ) / proj.x, -z * ( ndc.y + off.y ) / proj.y, z );
}
bool skipped( float d ) { return d < 0.3 || d >= 0.99999; }
";

/// The hemisphere kernel: unit-hemisphere points around +z, at least 0.15
/// above the plane, closer to the centre for low indexes (more weight on
/// near occluders). A fixed golden-angle spiral, so runs are repeatable.
pub(crate) fn kernel() -> [[f32; 3]; SAMPLES] {
    let golden = std::f32::consts::PI * (3. - 5f32.sqrt());
    std::array::from_fn(|i| {
        let u = (i as f32 + 0.5) / SAMPLES as f32;
        let z = 0.15 + 0.85 * (1. - u);
        let r = (1. - z * z).sqrt();
        let (s, c) = (i as f32 * golden).sin_cos();
        let t = (i as f32 + 1.) / SAMPLES as f32;
        let scale = 0.1 + 0.9 * t * t;
        [r * c * scale, r * s * scale, z * scale]
    })
}

fn ao_src() -> String {
    let k: Vec<String> = kernel().iter().map(|[x, y, z]| format!("vec3( {x:.5}, {y:.5}, {z:.5} )")).collect();
    format!(
        "#version 120
{COMMON_SRC}
uniform float radius;
uniform float intensity;
const vec3 k[{SAMPLES}] = vec3[{SAMPLES}]( {kernel} );
void main() {{
	vec2 fc = gl_FragCoord.xy;
	float d = depth_at( fc );
	vec3 p = eye_pos( fc, d );
	vec3 n = normalize( cross( dFdx( p ), dFdy( p ) ) );
	if ( dot( n, p ) > 0.0 ) n = -n;
	if ( skipped( d ) ) {{
		gl_FragColor = vec4( 1.0 );
		return;
	}}
	vec2 q = mod( floor( fc ), 4.0 );
	float a = ( q.x * 4.0 + q.y + 0.5 ) * ( 6.2831853 / 16.0 );
	vec3 r = vec3( cos( a ), sin( a ), 0.0 );
	vec3 t = r - n * dot( r, n );
	t = dot( t, t ) > 1e-4 ? normalize( t ) : normalize( cross( n, vec3( 0.0, 0.0, 1.0 ) ) + vec3( 1e-3, 0.0, 0.0 ) );
	vec3 b = cross( n, t );
	float occ = 0.0;
	for ( int i = 0; i < {SAMPLES}; i++ ) {{
		vec3 s = p + ( t * k[i].x + b * k[i].y + n * k[i].z ) * radius;
		vec2 ndc = vec2( proj.x * s.x + off.x * s.z, proj.y * s.y + off.y * s.z ) / -s.z;
		float sd = depth_at( vp.xy + ( ndc * 0.5 + 0.5 ) * vp.zw );
		if ( sd < 0.3 ) continue;
		float sz = eye_z( sd );
		float range = smoothstep( 0.0, 1.0, radius / abs( p.z - sz ) );
		occ += ( sz >= s.z + 0.02 * radius ? 1.0 : 0.0 ) * range;
	}}
	float ao = clamp( 1.0 - intensity * occ / float( {SAMPLES} ), 0.0, 1.0 );
	gl_FragColor = vec4( ao, ao, ao, 1.0 );
}}
",
        kernel = k.join(", ")
    )
}

fn blur_src() -> String {
    format!(
        "#version 120
{COMMON_SRC}
uniform sampler2D ao;
uniform float intensity;
void main() {{
	vec2 fc = gl_FragCoord.xy;
	float z0 = eye_z( depth_at( fc ) );
	float tol = 0.05 * abs( z0 ) + 2.0;
	float sum = 0.0;
	float wsum = 0.0;
	for ( int y = -2; y < 2; y++ ) {{
		for ( int x = -2; x < 2; x++ ) {{
			vec2 o = fc + vec2( float( x ), float( y ) );
			float w = max( 0.0, 1.0 - abs( eye_z( depth_at( o ) ) - z0 ) / tol );
			sum += texture2D( ao, o * inv_size ).r * w;
			wsum += w;
		}}
	}}
	float a = ( wsum > 0.0 ? sum / wsum : texture2D( ao, fc * inv_size ).r ) * intensity;
	gl_FragColor = vec4( a, a, a, 1.0 );
}}
"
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
    uniform2f = "glUniform2f"(l: GLint, x: f32, y: f32);
    uniform4f = "glUniform4f"(l: GLint, x: f32, y: f32, z: f32, w: f32);
    gen_textures = "glGenTextures"(n: GLsizei, t: *mut GLuint);
    delete_textures = "glDeleteTextures"(n: GLsizei, t: *const GLuint);
    bind_texture = "glBindTexture"(t: GLenum, id: GLuint);
    tex_parameteri = "glTexParameteri"(t: GLenum, p: GLenum, v: GLint);
    tex_image_2d = "glTexImage2D"(t: GLenum, l: GLint, i: GLint, w: GLsizei, h: GLsizei, b: GLint, f: GLenum, ty: GLenum, d: *const c_void);
    gen_framebuffers = "glGenFramebuffers"(n: GLsizei, f: *mut GLuint);
    delete_framebuffers = "glDeleteFramebuffers"(n: GLsizei, f: *const GLuint);
    bind_framebuffer = "glBindFramebuffer"(t: GLenum, f: GLuint);
    framebuffer_texture_2d = "glFramebufferTexture2D"(t: GLenum, a: GLenum, tt: GLenum, tex: GLuint, level: GLint);
    check_framebuffer_status = "glCheckFramebufferStatus"(t: GLenum) -> GLenum;
    blit_framebuffer = "glBlitFramebuffer"(sx0: GLint, sy0: GLint, sx1: GLint, sy1: GLint, dx0: GLint, dy0: GLint, dx1: GLint, dy1: GLint, mask: u32, filter: GLenum);
    draw_buffer = "glDrawBuffer"(m: GLenum);
    read_buffer = "glReadBuffer"(m: GLenum);
    get_error = "glGetError"() -> GLenum;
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
    vertex2f = "glVertex2f"(x: f32, y: f32);
}

/// Uniform locations of one program.
#[derive(Default)]
struct Uniforms {
    inv_size: GLint,
    vp: GLint,
    proj: GLint,
    off: GLint,
    radius: GLint,
    intensity: GLint,
}

/// Depth formats to try, matching the window's depth buffer (blits need
/// the same format): with a stencil buffer first, as the renderer asks
/// for one.
const DEPTH_FORMATS: [(GLint, GLenum, GLenum, GLenum); 2] = [
    (GL_DEPTH24_STENCIL8, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, GL_DEPTH_STENCIL_ATTACHMENT),
    (GL_DEPTH_COMPONENT24, GL_DEPTH_COMPONENT, GL_UNSIGNED_INT, GL_DEPTH_ATTACHMENT),
];

/// The compiled programs and the textures sized for the drawable.
pub(crate) struct SsaoPass {
    fns: Fns,
    ao_program: GLuint,
    blur_program: GLuint,
    ao_u: Uniforms,
    blur_u: Uniforms,
    triangle: GLuint,
    /// Depth texture and the framebuffer it is blitted into.
    depth: (GLuint, GLuint),
    /// Occlusion texture and its framebuffer.
    ao: (GLuint, GLuint),
    size: (i32, i32),
    /// Index into [`DEPTH_FORMATS`] that blits, once found.
    format: Option<usize>,
    broken: bool,
}

impl SsaoPass {
    /// Compiles the programs in the current context. `None` without GLSL
    /// 1.20 or framebuffer objects.
    pub(crate) fn new(get: &dyn Fn(&str) -> *const c_void) -> Option<SsaoPass> {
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
            let link = |fragment: &str| -> Option<GLuint> {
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
            let programs = [link(&ao_src()), link(&blur_src())];
            (fns.delete_shader)(vs);
            let [Some(ao_program), Some(blur_program)] = programs else {
                for p in programs.into_iter().flatten() {
                    (fns.delete_program)(p);
                }
                return None;
            };
            let loc = |p: GLuint, name: &std::ffi::CStr| (fns.get_uniform_location)(p, name.as_ptr());
            let uniforms = |p: GLuint| Uniforms {
                inv_size: loc(p, c"inv_size"),
                vp: loc(p, c"vp"),
                proj: loc(p, c"proj"),
                off: loc(p, c"off"),
                radius: loc(p, c"radius"),
                intensity: loc(p, c"intensity"),
            };
            let (ao_u, blur_u) = (uniforms(ao_program), uniforms(blur_program));
            (fns.use_program)(ao_program);
            (fns.uniform1i)(loc(ao_program, c"depth"), 0);
            (fns.use_program)(blur_program);
            (fns.uniform1i)(loc(blur_program, c"depth"), 0);
            (fns.uniform1i)(loc(blur_program, c"ao"), 1);
            (fns.use_program)(0);

            let triangle = (fns.gen_lists)(1);
            if triangle == 0 {
                (fns.delete_program)(ao_program);
                (fns.delete_program)(blur_program);
                return None;
            }
            // one triangle over the whole viewport; positions come from
            // gl_FragCoord
            (fns.new_list)(triangle, GL_COMPILE);
            (fns.begin)(GL_TRIANGLES);
            for (x, y) in [(-1.0, -1.0), (3.0, -1.0), (-1.0, 3.0)] {
                (fns.vertex2f)(x, y);
            }
            (fns.end)();
            (fns.end_list)();
            Some(SsaoPass {
                fns,
                ao_program,
                blur_program,
                ao_u,
                blur_u,
                triangle,
                depth: (0, 0),
                ao: (0, 0),
                size: (0, 0),
                format: None,
                broken: false,
            })
        }
    }

    /// Frees the drawable-sized textures.
    fn release(&mut self) {
        let f = &self.fns;
        // SAFETY: the owning context is current
        unsafe {
            for (tex, fbo) in [self.depth, self.ao] {
                if fbo != 0 {
                    (f.delete_framebuffers)(1, &fbo);
                }
                if tex != 0 {
                    (f.delete_textures)(1, &tex);
                }
            }
        }
        self.depth = (0, 0);
        self.ao = (0, 0);
        self.size = (0, 0);
    }

    /// A nearest-filtered, edge-clamped texture with a framebuffer drawing
    /// into it at `attachment`; `None` if the framebuffer is incomplete.
    ///
    /// # Safety
    /// The context is current and the texture binding of the active unit
    /// and the framebuffer binding are saved by the caller.
    unsafe fn target(&self, w: i32, h: i32, format: (GLint, GLenum, GLenum, GLenum)) -> Option<(GLuint, GLuint)> {
        let f = &self.fns;
        let (internal, fmt, ty, attachment) = format;
        let (mut tex, mut fbo) = (0, 0);
        // SAFETY: current context (the caller's contract)
        unsafe {
            (f.gen_textures)(1, &mut tex);
            (f.bind_texture)(GL_TEXTURE_2D, tex);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            if attachment != GL_COLOR_ATTACHMENT0 {
                (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_COMPARE_MODE, 0);
            }
            (f.tex_image_2d)(GL_TEXTURE_2D, 0, internal, w, h, 0, fmt, ty, std::ptr::null());
            (f.gen_framebuffers)(1, &mut fbo);
            (f.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
            (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, attachment, GL_TEXTURE_2D, tex, 0);
            if attachment != GL_COLOR_ATTACHMENT0 {
                (f.draw_buffer)(GL_NONE);
                (f.read_buffer)(GL_NONE);
            }
            let ok = (f.check_framebuffer_status)(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
            (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            if !ok {
                (f.delete_framebuffers)(1, &fbo);
                (f.delete_textures)(1, &tex);
                return None;
            }
        }
        Some((tex, fbo))
    }

    /// Blits the window's depth at `x`, `y`, `w` x `h` into the depth
    /// texture; false if the GL refused.
    ///
    /// # Safety
    /// The context is current.
    unsafe fn blit_depth(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let f = &self.fns;
        // SAFETY: current context (the caller's contract)
        unsafe {
            (f.bind_framebuffer)(GL_READ_FRAMEBUFFER, 0);
            (f.bind_framebuffer)(GL_DRAW_FRAMEBUFFER, self.depth.1);
            (f.blit_framebuffer)(x, y, x + w, y + h, x, y, x + w, y + h, GL_DEPTH_BUFFER_BIT, GL_NEAREST as GLenum);
            (f.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            (f.get_error)() == GL_NO_ERROR
        }
    }

    /// (Re)creates the textures for a drawable of `w` x `h`; on the first
    /// call finds the depth format the window's depth buffer blits into.
    ///
    /// # Safety
    /// The context is current and texture unit 0 is active, its binding
    /// saved by the caller.
    /// Without `probe` (`r_fbo`: the scene buffer has a depth texture)
    /// only the occlusion texture is made.
    unsafe fn resize(&mut self, w: i32, h: i32, probe: Option<[i32; 4]>) -> bool {
        self.release();
        // SAFETY: current context (the caller's contract)
        unsafe {
            let Some(ao) = self.target(w, h, (GL_RGB8, GL_RGB, GL_UNSIGNED_BYTE, GL_COLOR_ATTACHMENT0)) else {
                return false;
            };
            self.ao = ao;
            self.size = (w, h);
            let Some(probe) = probe else { return true };
            let candidates: Vec<usize> = match self.format {
                Some(i) => vec![i],
                None => (0..DEPTH_FORMATS.len()).collect(),
            };
            // earlier errors are not ours to report, but would fail the probe
            while (self.fns.get_error)() != GL_NO_ERROR {}
            for i in candidates {
                let Some(depth) = self.target(w, h, DEPTH_FORMATS[i]) else { continue };
                self.depth = depth;
                let [x, y, pw, ph] = probe;
                if self.blit_depth(x, y, pw, ph) {
                    self.format = Some(i);
                    return true;
                }
                (self.fns.delete_framebuffers)(1, &depth.1);
                (self.fns.delete_textures)(1, &depth.0);
                self.depth = (0, 0);
            }
        }
        false
    }

    /// Darkens the occluded parts of the view at `x`, `y` (lower left,
    /// window pixels), `w` x `h`, in the bound draw buffer of a drawable
    /// `size`. `proj` is the view's projection matrix (OpenGL order),
    /// `radius` the reach of the occlusion in world units. `show` replaces
    /// the view with the occlusion (`r_ssao 2`, for tuning).
    pub(crate) fn apply(
        &mut self,
        viewport: [i32; 4],
        scene: Option<SceneView>,
        size: (i32, i32),
        proj: &[f32; 16],
        radius: f32,
        intensity: f32,
        show: bool,
    ) {
        let [x, y, w, h] = viewport;
        if self.broken || w < 8 || h < 8 || intensity <= 0.0 || radius <= 0.0 || proj[11] != -1.0 {
            return;
        }
        let (sw, sh) = (size.0.max(x + w), size.1.max(y + h));
        // SAFETY: current context; every state change but the program and
        // the framebuffer bindings (reset to 0) is undone by the pop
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
            let fresh = self.size != (sw, sh);
            let restore = scene.map_or(0, |v| v.fbo);
            if fresh && !self.resize(sw, sh, scene.is_none().then_some(viewport)) {
                self.broken = true;
                self.release();
                (self.fns.pop_attrib)();
                (self.fns.bind_framebuffer)(GL_FRAMEBUFFER, restore);
                return;
            }
            let f = &self.fns;
            if scene.is_none() && !fresh && !self.blit_depth(x, y, w, h) {
                self.broken = true;
                (f.pop_attrib)();
                return;
            }

            let set = |u: &Uniforms| {
                (f.uniform2f)(u.inv_size, 1.0 / sw as f32, 1.0 / sh as f32);
                (f.uniform4f)(u.vp, x as f32, y as f32, w as f32, h as f32);
                (f.uniform4f)(u.proj, proj[0], proj[5], proj[10], proj[14]);
                (f.uniform2f)(u.off, proj[8], proj[9]);
                (f.uniform1f)(u.radius, radius);
                (f.uniform1f)(u.intensity, intensity);
            };
            (f.viewport)(x, y, w, h);
            (f.bind_texture)(GL_TEXTURE_2D, scene.map_or(self.depth.0, |v| v.depth));

            // occlusion
            (f.bind_framebuffer)(GL_FRAMEBUFFER, self.ao.1);
            (f.use_program)(self.ao_program);
            set(&self.ao_u);
            (f.call_list)(self.triangle);

            // blur, multiplied onto the view (keeping the destination alpha);
            // the scene buffer's colour alone, as its depth is being read
            (f.bind_framebuffer)(GL_FRAMEBUFFER, scene.map_or(0, |v| v.color_fbo));
            (f.use_program)(self.blur_program);
            set(&self.blur_u);
            // shown alone, halved: the overbright of the gamma pass doubles
            // it again, and anything over half would read as white
            (f.uniform1f)(self.blur_u.intensity, if show { 0.5 } else { 1.0 });
            (f.active_texture)(GL_TEXTURE1);
            (f.bind_texture)(GL_TEXTURE_2D, self.ao.0);
            (f.active_texture)(GL_TEXTURE0);
            if !show {
                (f.enable)(GL_BLEND);
                (f.blend_func_separate)(GL_ZERO, GL_SRC_COLOR, GL_ZERO, GL_ONE);
            }
            (f.call_list)(self.triangle);
            (f.use_program)(0);
            (f.pop_attrib)(); // also restores texture bindings and the active unit
            (f.bind_framebuffer)(GL_FRAMEBUFFER, restore);
        }
    }
}

impl Drop for SsaoPass {
    fn drop(&mut self) {
        self.release();
        let f = &self.fns;
        // SAFETY: the owning context is still current (see PlatformWindow)
        unsafe {
            (f.delete_program)(self.ao_program);
            (f.delete_program)(self.blur_program);
            (f.delete_lists)(self.triangle, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_lies_in_the_hemisphere() {
        let k = kernel();
        for (i, [x, y, z]) in k.iter().enumerate() {
            let len = (x * x + y * y + z * z).sqrt();
            assert!(*z > 0.0, "{i}");
            assert!(len <= 1.0 + 1e-5 && len >= 0.1 - 1e-5, "{i}: {len}");
            // at least 0.15 of its length above the surface
            assert!(*z >= 0.15 * len - 1e-5, "{i}");
        }
        // nearer samples first
        assert!(k.windows(2).all(|w| {
            let l = |v: &[f32; 3]| v.iter().map(|c| c * c).sum::<f32>();
            l(&w[0]) <= l(&w[1]) + 1e-6
        }));
    }

    /// The depth-to-eye-space formulas of the shader, against a projection
    /// like `R_SetupProjection`'s (znear 4, zfar 2048, 90 x 73.74 degrees).
    #[test]
    fn eye_space_from_depth_inverts_the_projection() {
        let (n, f) = (4.0f64, 2048.0f64);
        let (xmax, ymax) = (n, n * 0.75);
        let p0 = 2.0 * n / (2.0 * xmax);
        let p5 = 2.0 * n / (2.0 * ymax);
        let p10 = -(f + n) / (f - n);
        let p14 = -2.0 * f * n / (f - n);
        for eye in [[10.0, -5.0, -20.0], [-300.0, 200.0, -900.0], [1.0, 1.0, -4.5]] {
            let [x, y, z]: [f64; 3] = eye;
            let w = -z;
            let ndc = [p0 * x / w, p5 * y / w, (p10 * z + p14) / w];
            let d = ndc[2] * 0.5 + 0.5;
            // eye_z and eye_pos (off = 0)
            let ez = -p14 / (2.0 * d - 1.0 + p10);
            let (ex, ey) = (-ez * ndc[0] / p0, -ez * ndc[1] / p5);
            assert!((ez - z).abs() < 1e-6 * z.abs(), "{ez} {z}");
            assert!((ex - x).abs() < 1e-6 * x.abs().max(1.0) && (ey - y).abs() < 1e-6 * y.abs().max(1.0));
        }
    }

    #[test]
    fn shaders_embed_the_kernel() {
        let src = ao_src();
        assert!(src.contains(&format!("const vec3 k[{SAMPLES}]")));
        assert!(src.matches("vec3( ").count() >= SAMPLES);
        assert!(blur_src().contains("uniform sampler2D ao;"));
    }
}
