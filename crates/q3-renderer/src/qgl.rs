//! OpenGL 1.x bindings: the `qgl*` function pointers of `qgl.h`.
//!
//! [`Gl`] holds the entry points the renderer calls, loaded through
//! [`GlWindow::get_proc_address`](crate::glimp::GlWindow::get_proc_address)
//! (`QGL_Init`). A missing core function is an error; the extensions
//! (`GL_ARB_multitexture`, `GL_EXT_compiled_vertex_array`) are optional and
//! loaded separately by `R_InitExtensions` (tr_init), which decides from the
//! extension string and the `r_ext_*` cvars whether to use them.
//!
//! Every wrapper is a thin `unsafe fn`: the caller guarantees that the GL
//! context the functions were loaded from is current on this thread, and
//! that pointer arguments are valid for what GL reads or writes (vertex
//! arrays must stay alive until the draw call that uses them returns —
//! `tess` is boxed, so its arrays never move).

use std::ffi::{CStr, c_void};

pub type GLenum = u32;
pub type GLboolean = u8;
pub type GLbitfield = u32;
pub type GLint = i32;
pub type GLuint = u32;
pub type GLsizei = i32;
pub type GLfloat = f32;
pub type GLclampf = f32;
pub type GLdouble = f64;
pub type GLclampd = f64;
pub type GLubyte = u8;

// boolean
pub const GL_FALSE: GLboolean = 0;
pub const GL_TRUE: GLboolean = 1;

// errors
pub const GL_NO_ERROR: GLenum = 0;
pub const GL_INVALID_ENUM: GLenum = 0x0500;
pub const GL_INVALID_VALUE: GLenum = 0x0501;
pub const GL_INVALID_OPERATION: GLenum = 0x0502;
pub const GL_STACK_OVERFLOW: GLenum = 0x0503;
pub const GL_STACK_UNDERFLOW: GLenum = 0x0504;
pub const GL_OUT_OF_MEMORY: GLenum = 0x0505;

// primitives
pub const GL_POINTS: GLenum = 0x0000;
pub const GL_LINES: GLenum = 0x0001;
pub const GL_LINE_LOOP: GLenum = 0x0002;
pub const GL_LINE_STRIP: GLenum = 0x0003;
pub const GL_TRIANGLES: GLenum = 0x0004;
pub const GL_TRIANGLE_STRIP: GLenum = 0x0005;
pub const GL_TRIANGLE_FAN: GLenum = 0x0006;
pub const GL_QUADS: GLenum = 0x0007;
pub const GL_POLYGON: GLenum = 0x0009;

// blending factors
pub const GL_ZERO: GLenum = 0;
pub const GL_ONE: GLenum = 1;
pub const GL_SRC_COLOR: GLenum = 0x0300;
pub const GL_ONE_MINUS_SRC_COLOR: GLenum = 0x0301;
pub const GL_SRC_ALPHA: GLenum = 0x0302;
pub const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
pub const GL_DST_ALPHA: GLenum = 0x0304;
pub const GL_ONE_MINUS_DST_ALPHA: GLenum = 0x0305;
pub const GL_DST_COLOR: GLenum = 0x0306;
pub const GL_ONE_MINUS_DST_COLOR: GLenum = 0x0307;
pub const GL_SRC_ALPHA_SATURATE: GLenum = 0x0308;

// comparison functions
pub const GL_NEVER: GLenum = 0x0200;
pub const GL_LESS: GLenum = 0x0201;
pub const GL_EQUAL: GLenum = 0x0202;
pub const GL_LEQUAL: GLenum = 0x0203;
pub const GL_GREATER: GLenum = 0x0204;
pub const GL_NOTEQUAL: GLenum = 0x0205;
pub const GL_GEQUAL: GLenum = 0x0206;
pub const GL_ALWAYS: GLenum = 0x0207;

// buffers
pub const GL_FRONT_LEFT: GLenum = 0x0400;
pub const GL_FRONT_RIGHT: GLenum = 0x0401;
pub const GL_BACK_LEFT: GLenum = 0x0402;
pub const GL_BACK_RIGHT: GLenum = 0x0403;
pub const GL_FRONT: GLenum = 0x0404;
pub const GL_BACK: GLenum = 0x0405;
pub const GL_FRONT_AND_BACK: GLenum = 0x0408;

// clear bits
pub const GL_DEPTH_BUFFER_BIT: GLbitfield = 0x0000_0100;
pub const GL_STENCIL_BUFFER_BIT: GLbitfield = 0x0000_0400;
pub const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;

// capabilities
pub const GL_CULL_FACE: GLenum = 0x0B44;
pub const GL_DEPTH_TEST: GLenum = 0x0B71;
pub const GL_STENCIL_TEST: GLenum = 0x0B90;
pub const GL_ALPHA_TEST: GLenum = 0x0BC0;
pub const GL_BLEND: GLenum = 0x0BE2;
pub const GL_SCISSOR_TEST: GLenum = 0x0C11;
pub const GL_TEXTURE_2D: GLenum = 0x0DE1;
pub const GL_POLYGON_OFFSET_FILL: GLenum = 0x8037;
pub const GL_CLIP_PLANE0: GLenum = 0x3000;
pub const GL_FOG: GLenum = 0x0B60;

// client arrays
pub const GL_VERTEX_ARRAY: GLenum = 0x8074;
pub const GL_NORMAL_ARRAY: GLenum = 0x8075;
pub const GL_COLOR_ARRAY: GLenum = 0x8076;
pub const GL_TEXTURE_COORD_ARRAY: GLenum = 0x8078;

// data types
pub const GL_UNSIGNED_BYTE: GLenum = 0x1401;
pub const GL_UNSIGNED_SHORT: GLenum = 0x1403;
pub const GL_INT: GLenum = 0x1404;
pub const GL_UNSIGNED_INT: GLenum = 0x1405;
pub const GL_FLOAT: GLenum = 0x1406;

/// `GL_INDEX_TYPE`: the type of `glIndex_t` (tess.indexes).
pub const GL_INDEX_TYPE: GLenum = GL_UNSIGNED_INT;

// matrix modes
pub const GL_MODELVIEW: GLenum = 0x1700;
pub const GL_PROJECTION: GLenum = 0x1701;

// pixel formats
pub const GL_STENCIL_INDEX: GLenum = 0x1901;
pub const GL_DEPTH_COMPONENT: GLenum = 0x1902;
pub const GL_ALPHA: GLenum = 0x1906;
pub const GL_RGB: GLenum = 0x1907;
pub const GL_RGBA: GLenum = 0x1908;
pub const GL_LUMINANCE: GLenum = 0x1909;
pub const GL_LUMINANCE_ALPHA: GLenum = 0x190A;

// internal texture formats
pub const GL_RGB5: GLenum = 0x8050;
pub const GL_RGB8: GLenum = 0x8051;
pub const GL_RGBA4: GLenum = 0x8056;
pub const GL_RGBA8: GLenum = 0x8058;
pub const GL_INTENSITY: GLenum = 0x8049;
pub const GL_INTENSITY8: GLenum = 0x804B;
pub const GL_LUMINANCE8: GLenum = 0x8040;
pub const GL_LUMINANCE8_ALPHA8: GLenum = 0x8045;
/// `GL_S3_s3tc`.
pub const GL_RGB_S3TC: GLenum = 0x83A0;
pub const GL_RGB4_S3TC: GLenum = 0x83A1;
/// `GL_EXT_texture_compression_s3tc` (ioq3 prefers it over S3_s3tc).
pub const GL_COMPRESSED_RGB_S3TC_DXT1_EXT: GLenum = 0x83F0;
pub const GL_COMPRESSED_RGBA_S3TC_DXT1_EXT: GLenum = 0x83F1;

// polygon modes, shading
pub const GL_LINE: GLenum = 0x1B01;
pub const GL_FILL: GLenum = 0x1B02;
pub const GL_FLAT: GLenum = 0x1D00;
pub const GL_SMOOTH: GLenum = 0x1D01;

// stencil ops
pub const GL_KEEP: GLenum = 0x1E00;
pub const GL_REPLACE: GLenum = 0x1E01;
pub const GL_INCR: GLenum = 0x1E02;
pub const GL_DECR: GLenum = 0x1E03;

// strings
pub const GL_VENDOR: GLenum = 0x1F00;
pub const GL_RENDERER: GLenum = 0x1F01;
pub const GL_VERSION: GLenum = 0x1F02;
pub const GL_EXTENSIONS: GLenum = 0x1F03;

// texture environment
pub const GL_ADD: GLenum = 0x0104;
pub const GL_MODULATE: GLenum = 0x2100;
pub const GL_DECAL: GLenum = 0x2101;
pub const GL_TEXTURE_ENV_MODE: GLenum = 0x2200;
pub const GL_TEXTURE_ENV: GLenum = 0x2300;

// texture parameters
pub const GL_NEAREST: GLenum = 0x2600;
pub const GL_LINEAR: GLenum = 0x2601;
pub const GL_NEAREST_MIPMAP_NEAREST: GLenum = 0x2700;
pub const GL_LINEAR_MIPMAP_NEAREST: GLenum = 0x2701;
pub const GL_NEAREST_MIPMAP_LINEAR: GLenum = 0x2702;
pub const GL_LINEAR_MIPMAP_LINEAR: GLenum = 0x2703;
pub const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
pub const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
pub const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
pub const GL_TEXTURE_BORDER_COLOR: GLenum = 0x1004;
pub const GL_CLAMP: GLenum = 0x2900;
pub const GL_REPEAT: GLenum = 0x2901;
/// OpenGL 1.2; ioq3 uses it instead of `GL_CLAMP` (no border blending).
pub const GL_CLAMP_TO_EDGE: GLenum = 0x812F;
/// `GL_EXT_texture_filter_anisotropic` (ioq3 `r_ext_max_anisotropy`).
pub const GL_TEXTURE_MAX_ANISOTROPY_EXT: GLenum = 0x84FE;
pub const GL_MAX_TEXTURE_MAX_ANISOTROPY_EXT: GLenum = 0x84FF;

// queries
pub const GL_MAX_TEXTURE_SIZE: GLenum = 0x0D33;
pub const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
pub const GL_PACK_ALIGNMENT: GLenum = 0x0D05;

// GL_ARB_multitexture
pub const GL_TEXTURE0_ARB: GLenum = 0x84C0;
pub const GL_TEXTURE1_ARB: GLenum = 0x84C1;
pub const GL_MAX_TEXTURE_UNITS_ARB: GLenum = 0x84E2;
/// `GL_MAX_ACTIVE_TEXTURES_ARB` (`qgl.h` name for `GL_MAX_TEXTURE_UNITS_ARB`).
pub const GL_MAX_ACTIVE_TEXTURES_ARB: GLenum = GL_MAX_TEXTURE_UNITS_ARB;

/// Declares the [`Gl`] struct with one function pointer per entry, its
/// loader and an `unsafe` wrapper method of the same name per entry.
macro_rules! gl_functions {
    ($( $(#[$doc:meta])* $field:ident = $name:literal ( $($arg:ident : $ty:ty),* ) $(-> $ret:ty)? ;)*) => {
        /// The OpenGL 1.1 entry points (`qgl*`) plus the optional
        /// extensions. See the module docs for the safety contract.
        pub struct Gl {
            $( $field: unsafe extern "system" fn($($ty),*) $(-> $ret)?, )*
            /// `GL_ARB_multitexture`, if loaded and enabled.
            pub multitexture: Option<MultitextureFns>,
            /// `GL_EXT_compiled_vertex_array`, if loaded and enabled.
            pub compiled_vertex_array: Option<CompiledVertexArrayFns>,
        }

        impl Gl {
            /// `QGL_Init`: loads the core entry points. Fails with the name
            /// of the first missing function. The extensions start out
            /// unloaded (see [`MultitextureFns::load`],
            /// [`CompiledVertexArrayFns::load`]).
            pub fn load(loader: &dyn Fn(&str) -> *const c_void) -> Result<Gl, String> {
                Ok(Gl {
                    $( $field: {
                        let p = loader($name);
                        if p.is_null() {
                            return Err(format!("QGL_Init: missing OpenGL function {}", $name));
                        }
                        // SAFETY: the platform returned the entry point for
                        // this exact GL function, whose C signature this is.
                        unsafe {
                            std::mem::transmute::<*const c_void, unsafe extern "system" fn($($ty),*) $(-> $ret)?>(p)
                        }
                    }, )*
                    multitexture: None,
                    compiled_vertex_array: None,
                })
            }

            $(
                $(#[$doc])*
                #[doc = concat!("`", $name, "`.")]
                ///
                /// # Safety
                /// The context must be current; pointer arguments must be
                /// valid for what GL reads or writes (see the module docs).
                #[inline]
                #[allow(clippy::too_many_arguments)]
                pub unsafe fn $field(&self, $($arg: $ty),*) $(-> $ret)? {
                    // SAFETY: the caller upholds the module's contract.
                    unsafe { (self.$field)($($arg),*) }
                }
            )*
        }
    };
}

gl_functions! {
    alpha_func = "glAlphaFunc"(func: GLenum, reference: GLclampf);
    array_element = "glArrayElement"(i: GLint);
    begin = "glBegin"(mode: GLenum);
    bind_texture = "glBindTexture"(target: GLenum, texture: GLuint);
    blend_func = "glBlendFunc"(sfactor: GLenum, dfactor: GLenum);
    call_list = "glCallList"(list: GLuint);
    clear = "glClear"(mask: GLbitfield);
    clear_color = "glClearColor"(red: GLclampf, green: GLclampf, blue: GLclampf, alpha: GLclampf);
    clear_depth = "glClearDepth"(depth: GLclampd);
    clear_stencil = "glClearStencil"(s: GLint);
    clip_plane = "glClipPlane"(plane: GLenum, equation: *const GLdouble);
    color3f = "glColor3f"(red: GLfloat, green: GLfloat, blue: GLfloat);
    color3fv = "glColor3fv"(v: *const GLfloat);
    color4f = "glColor4f"(red: GLfloat, green: GLfloat, blue: GLfloat, alpha: GLfloat);
    color4ubv = "glColor4ubv"(v: *const GLubyte);
    color_mask = "glColorMask"(red: GLboolean, green: GLboolean, blue: GLboolean, alpha: GLboolean);
    color_pointer = "glColorPointer"(size: GLint, kind: GLenum, stride: GLsizei, pointer: *const c_void);
    cull_face = "glCullFace"(mode: GLenum);
    delete_textures = "glDeleteTextures"(n: GLsizei, textures: *const GLuint);
    depth_func = "glDepthFunc"(func: GLenum);
    depth_mask = "glDepthMask"(flag: GLboolean);
    depth_range = "glDepthRange"(z_near: GLclampd, z_far: GLclampd);
    disable = "glDisable"(cap: GLenum);
    disable_client_state = "glDisableClientState"(array: GLenum);
    draw_arrays = "glDrawArrays"(mode: GLenum, first: GLint, count: GLsizei);
    draw_buffer = "glDrawBuffer"(mode: GLenum);
    draw_elements = "glDrawElements"(mode: GLenum, count: GLsizei, kind: GLenum, indices: *const c_void);
    enable = "glEnable"(cap: GLenum);
    enable_client_state = "glEnableClientState"(array: GLenum);
    end = "glEnd"();
    finish = "glFinish"();
    flush = "glFlush"();
    gen_textures = "glGenTextures"(n: GLsizei, textures: *mut GLuint);
    get_error = "glGetError"() -> GLenum;
    get_integerv = "glGetIntegerv"(pname: GLenum, params: *mut GLint);
    get_string_raw = "glGetString"(name: GLenum) -> *const GLubyte;
    line_width = "glLineWidth"(width: GLfloat);
    load_identity = "glLoadIdentity"();
    load_matrixf = "glLoadMatrixf"(m: *const GLfloat);
    matrix_mode = "glMatrixMode"(mode: GLenum);
    ortho = "glOrtho"(left: GLdouble, right: GLdouble, bottom: GLdouble, top: GLdouble, z_near: GLdouble, z_far: GLdouble);
    pixel_storei = "glPixelStorei"(pname: GLenum, param: GLint);
    polygon_mode = "glPolygonMode"(face: GLenum, mode: GLenum);
    polygon_offset = "glPolygonOffset"(factor: GLfloat, units: GLfloat);
    pop_matrix = "glPopMatrix"();
    push_matrix = "glPushMatrix"();
    read_buffer = "glReadBuffer"(mode: GLenum);
    read_pixels = "glReadPixels"(x: GLint, y: GLint, width: GLsizei, height: GLsizei, format: GLenum, kind: GLenum, pixels: *mut c_void);
    scissor = "glScissor"(x: GLint, y: GLint, width: GLsizei, height: GLsizei);
    shade_model = "glShadeModel"(mode: GLenum);
    stencil_func = "glStencilFunc"(func: GLenum, reference: GLint, mask: GLuint);
    stencil_mask = "glStencilMask"(mask: GLuint);
    stencil_op = "glStencilOp"(fail: GLenum, zfail: GLenum, zpass: GLenum);
    tex_coord2f = "glTexCoord2f"(s: GLfloat, t: GLfloat);
    tex_coord2fv = "glTexCoord2fv"(v: *const GLfloat);
    tex_coord_pointer = "glTexCoordPointer"(size: GLint, kind: GLenum, stride: GLsizei, pointer: *const c_void);
    tex_envf = "glTexEnvf"(target: GLenum, pname: GLenum, param: GLfloat);
    tex_envi = "glTexEnvi"(target: GLenum, pname: GLenum, param: GLint);
    tex_image_2d = "glTexImage2D"(target: GLenum, level: GLint, internal_format: GLint, width: GLsizei, height: GLsizei, border: GLint, format: GLenum, kind: GLenum, pixels: *const c_void);
    tex_parameterf = "glTexParameterf"(target: GLenum, pname: GLenum, param: GLfloat);
    tex_parameterfv = "glTexParameterfv"(target: GLenum, pname: GLenum, params: *const GLfloat);
    tex_parameteri = "glTexParameteri"(target: GLenum, pname: GLenum, param: GLint);
    tex_sub_image_2d = "glTexSubImage2D"(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, width: GLsizei, height: GLsizei, format: GLenum, kind: GLenum, pixels: *const c_void);
    translatef = "glTranslatef"(x: GLfloat, y: GLfloat, z: GLfloat);
    vertex2f = "glVertex2f"(x: GLfloat, y: GLfloat);
    vertex3f = "glVertex3f"(x: GLfloat, y: GLfloat, z: GLfloat);
    vertex3fv = "glVertex3fv"(v: *const GLfloat);
    vertex_pointer = "glVertexPointer"(size: GLint, kind: GLenum, stride: GLsizei, pointer: *const c_void);
    viewport = "glViewport"(x: GLint, y: GLint, width: GLsizei, height: GLsizei);
}

impl Gl {
    /// `glGetString` as a Rust string ("" if GL returns null).
    ///
    /// # Safety
    /// The context must be current.
    pub unsafe fn get_string(&self, name: GLenum) -> String {
        // SAFETY: the caller guarantees a current context.
        let p = unsafe { self.get_string_raw(name) };
        if p.is_null() {
            return String::new();
        }
        // SAFETY: GL returns a NUL-terminated static string.
        let s = unsafe { CStr::from_ptr(p.cast()) };
        q3_shared::latin1::decode(s.to_bytes())
    }

    /// `glGetIntegerv` for a single value.
    ///
    /// # Safety
    /// The context must be current and `pname` must return one value.
    pub unsafe fn get_integer(&self, pname: GLenum) -> GLint {
        let mut v = 0;
        // SAFETY: the caller guarantees a current context and a
        // single-valued pname.
        unsafe { self.get_integerv(pname, &mut v) };
        v
    }

    /// `qglActiveTextureARB`; a no-op without multitexture (the C code only
    /// calls it when the pointer is set).
    ///
    /// # Safety
    /// The context must be current.
    #[inline]
    pub unsafe fn active_texture_arb(&self, texture: GLenum) {
        if let Some(m) = &self.multitexture {
            // SAFETY: loaded from the current context.
            unsafe { (m.active_texture)(texture) }
        }
    }

    /// `qglClientActiveTextureARB`; a no-op without multitexture.
    ///
    /// # Safety
    /// The context must be current.
    #[inline]
    pub unsafe fn client_active_texture_arb(&self, texture: GLenum) {
        if let Some(m) = &self.multitexture {
            // SAFETY: loaded from the current context.
            unsafe { (m.client_active_texture)(texture) }
        }
    }

    /// `qglMultiTexCoord2fARB`; a no-op without multitexture.
    ///
    /// # Safety
    /// The context must be current.
    #[inline]
    pub unsafe fn multi_tex_coord2f_arb(&self, texture: GLenum, s: GLfloat, t: GLfloat) {
        if let Some(m) = &self.multitexture {
            // SAFETY: loaded from the current context.
            unsafe { (m.multi_tex_coord2f)(texture, s, t) }
        }
    }

    /// `qglLockArraysEXT`; a no-op without compiled vertex arrays.
    ///
    /// # Safety
    /// The context must be current and the enabled arrays valid for
    /// `first..first + count`.
    #[inline]
    pub unsafe fn lock_arrays_ext(&self, first: GLint, count: GLsizei) {
        if let Some(c) = &self.compiled_vertex_array {
            // SAFETY: see above.
            unsafe { (c.lock_arrays)(first, count) }
        }
    }

    /// `qglUnlockArraysEXT`; a no-op without compiled vertex arrays.
    ///
    /// # Safety
    /// The context must be current.
    #[inline]
    pub unsafe fn unlock_arrays_ext(&self) {
        if let Some(c) = &self.compiled_vertex_array {
            // SAFETY: loaded from the current context.
            unsafe { (c.unlock_arrays)() }
        }
    }
}

/// Loads an optional entry point, trying each name in turn.
fn load_optional<F: Copy>(loader: &dyn Fn(&str) -> *const c_void, names: &[&str]) -> Option<F> {
    assert_eq!(size_of::<F>(), size_of::<*const c_void>());
    names
        .iter()
        .map(|n| loader(n))
        .find(|p| !p.is_null())
        .map(|p| {
            // SAFETY: F is the function pointer type of the named entry point
            // (pointer-sized, checked above).
            unsafe { std::mem::transmute_copy::<*const c_void, F>(&p) }
        })
}

/// `GL_ARB_multitexture` entry points.
#[derive(Clone, Copy)]
pub struct MultitextureFns {
    pub active_texture: unsafe extern "system" fn(GLenum),
    pub client_active_texture: unsafe extern "system" fn(GLenum),
    pub multi_tex_coord2f: unsafe extern "system" fn(GLenum, GLfloat, GLfloat),
}

impl MultitextureFns {
    /// Loads the ARB names, falling back to the GL 1.3 core names.
    pub fn load(loader: &dyn Fn(&str) -> *const c_void) -> Option<Self> {
        Some(MultitextureFns {
            active_texture: load_optional(loader, &["glActiveTextureARB", "glActiveTexture"])?,
            client_active_texture: load_optional(
                loader,
                &["glClientActiveTextureARB", "glClientActiveTexture"],
            )?,
            multi_tex_coord2f: load_optional(
                loader,
                &["glMultiTexCoord2fARB", "glMultiTexCoord2f"],
            )?,
        })
    }
}

/// `GL_EXT_compiled_vertex_array` entry points.
#[derive(Clone, Copy)]
pub struct CompiledVertexArrayFns {
    pub lock_arrays: unsafe extern "system" fn(GLint, GLsizei),
    pub unlock_arrays: unsafe extern "system" fn(),
}

impl CompiledVertexArrayFns {
    pub fn load(loader: &dyn Fn(&str) -> *const c_void) -> Option<Self> {
        Some(CompiledVertexArrayFns {
            lock_arrays: load_optional(loader, &["glLockArraysEXT"])?,
            unlock_arrays: load_optional(loader, &["glUnlockArraysEXT"])?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system" fn dummy() {}

    #[test]
    fn load_reports_missing_and_finds_all() {
        let err = Gl::load(&|_| std::ptr::null()).err().unwrap();
        assert!(err.contains("glAlphaFunc"), "{err}");
        // any non-null pointer satisfies the loader (never called)
        let gl = Gl::load(&|_| dummy as *const c_void).unwrap();
        assert!(gl.multitexture.is_none() && gl.compiled_vertex_array.is_none());
        assert!(
            MultitextureFns::load(&|n| if n.ends_with("ARB") {
                dummy as *const c_void
            } else {
                std::ptr::null()
            })
            .is_some()
        );
        assert!(CompiledVertexArrayFns::load(&|_| std::ptr::null()).is_none());
    }
}
