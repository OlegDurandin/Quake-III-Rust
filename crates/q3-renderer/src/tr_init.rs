//! Renderer start-up and shutdown, GL setup (`InitOpenGL`, extensions,
//! `GL_SetDefaultState`), console commands (screenshots, `gfxinfo`, ...)
//! and the client interface (`GetRefAPI` → `impl Renderer`). Port of
//! `tr_init.c`. Group C.
//!
//! `R_Init` registers the renderer's commands with owner
//! `CmdOwner::Client`; the client hands unknown commands to
//! [`Renderer::execute_command`], which dispatches in
//! [`TrRenderer::r_execute_command`]. `glConfig.vidWidth/vidHeight` come
//! from the [`ContextInfo`](crate::glimp::ContextInfo) of `set_mode`
//! (physical pixels: a retina 640x480 window is 1280x960).
//!
//! `GLimp_Init` (platform code in C) is split: the window and context come
//! from [`GlWindow::set_mode`](crate::GlWindow::set_mode), the rest
//! (`QGL_Init`, the extension checks of `GLW_InitExtensions` with ioq3's
//! `GLimp_InitExtensions` preferences, hardware gamma detection, the swap
//! interval) is done here in `init_opengl`.

use std::sync::atomic::{AtomicI32, Ordering};

use q3_client::refapi::{
    FontInfo, GlConfig, MarkFragment, Orientation, PolyVert, RefDef, RefEntity, Renderer,
    StereoFrame,
};
use q3_common::common::{CmdOwner, Common};
use q3_common::cvar::CvarRef;
use q3_common::error::Q3Result;
use q3_common::fatal_error;
use q3_shared::math::Vec3;
use q3_shared::{com_printf, latin1};

use crate::glimp::{ContextInfo, VideoMode};
use crate::qgl::{
    CompiledVertexArrayFns, GL_FILL, GL_FRONT, GL_FRONT_AND_BACK, GL_INVALID_ENUM,
    GL_INVALID_OPERATION, GL_INVALID_VALUE, GL_LEQUAL, GL_MAX_TEXTURE_SIZE,
    GL_MAX_TEXTURE_UNITS_ARB, GL_MODULATE, GL_NO_ERROR, GL_OUT_OF_MEMORY, GL_PACK_ALIGNMENT,
    GL_RGB, GL_SMOOTH, GL_STACK_OVERFLOW, GL_STACK_UNDERFLOW, GL_TEXTURE_2D, GL_TRUE,
    GL_UNSIGNED_BYTE, GL_VERTEX_ARRAY, Gl, MultitextureFns,
};
use crate::{
    BackEndState, CullType, FUNCTABLE_SIZE, GLS_DEPTHMASK_TRUE, GLS_DEPTHTEST_DISABLE, GlState,
    MAX_POLYS, MAX_POLYVERTS, RenderCommand, RendererCvars, ShaderCommands, TrGlobals, TrRenderer,
};

/// The commands `R_Register` adds (`imagelist`, ...).
pub const RENDERER_COMMANDS: &[&str] = &[
    "imagelist",
    "shaderlist",
    "skinlist",
    "modellist",
    "modelist",
    "screenshot",
    "screenshotJPEG",
    "gfxinfo",
];

// glDriverType_t
/// `GLDRV_ICD`: a full OpenGL driver.
pub const GLDRV_ICD: i32 = 0;

// glHardwareType_t (only `GLHW_GENERIC` is ever detected; the others keep
// the C special cases compiling)
pub const GLHW_GENERIC: i32 = 0;
pub const GLHW_3DFX_2D3D: i32 = 1;
pub const GLHW_RAGEPRO: i32 = 2;
pub const GLHW_RIVA128: i32 = 3;
pub const GLHW_PERMEDIA2: i32 = 4;

// textureCompression_t
pub const TC_NONE: i32 = 0;
/// `GL_S3_s3tc`.
pub const TC_S3TC: i32 = 1;
/// ioq3: `GL_EXT_texture_compression_s3tc` (DXT1).
pub const TC_S3TC_ARB: i32 = 2;

/// `vidmode_t`.
struct VidMode {
    description: &'static str,
    width: i32,
    height: i32,
    /// Pixel width / height.
    pixel_aspect: f32,
}

/// `r_vidModes`.
const R_VID_MODES: [VidMode; 12] = [
    VidMode {
        description: "Mode  0: 320x240",
        width: 320,
        height: 240,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  1: 400x300",
        width: 400,
        height: 300,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  2: 512x384",
        width: 512,
        height: 384,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  3: 640x480",
        width: 640,
        height: 480,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  4: 800x600",
        width: 800,
        height: 600,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  5: 960x720",
        width: 960,
        height: 720,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  6: 1024x768",
        width: 1024,
        height: 768,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  7: 1152x864",
        width: 1152,
        height: 864,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  8: 1280x1024",
        width: 1280,
        height: 1024,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode  9: 1600x1200",
        width: 1600,
        height: 1200,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode 10: 2048x1536",
        width: 2048,
        height: 1536,
        pixel_aspect: 1.0,
    },
    VidMode {
        description: "Mode 11: 856x480 (wide)",
        width: 856,
        height: 480,
        pixel_aspect: 1.0,
    },
];

/// The `lastNumber` statics of `R_ScreenShot_f` / `R_ScreenShotJPEG_f`
/// (like C, never reset, e.g. on `fs_game` changes).
static LAST_SHOT_TGA: AtomicI32 = AtomicI32::new(-1);
static LAST_SHOT_JPG: AtomicI32 = AtomicI32::new(-1);

/// `AssertCvarRange`. ioq3 fix: `r_znear` isn't forced integral (retail
/// passed `qtrue`; the default 4 is unaffected).
fn assert_cvar_range(com: &mut Common, cv: &CvarRef, min: f32, max: f32, integral: bool) {
    if integral && cv.value() as i32 != cv.integer() {
        com_printf!(
            "WARNING: cvar '{}' must be integral ({:.6})\n",
            cv.name(),
            cv.value()
        );
        com.cvars.set(cv.name(), &cv.integer().to_string());
    }
    if cv.value() < min {
        com_printf!(
            "WARNING: cvar '{}' out of range ({:.6} < {:.6})\n",
            cv.name(),
            cv.value(),
            min
        );
        com.cvars.set(cv.name(), &format!("{min:.6}"));
    } else if cv.value() > max {
        com_printf!(
            "WARNING: cvar '{}' out of range ({:.6} > {:.6})\n",
            cv.name(),
            cv.value(),
            max
        );
        com.cvars.set(cv.name(), &format!("{max:.6}"));
    }
}

/// `R_ScreenshotFilename` / `R_ScreenshotFilenameJPEG`.
pub fn r_screenshot_filename(last_number: i32, ext: &str) -> String {
    if !(0..=9999).contains(&last_number) {
        return format!("screenshots/shot9999.{ext}");
    }
    format!("screenshots/shot{last_number:04}.{ext}")
}

/// The 18 byte header of an uncompressed 24 bit .tga (`RB_TakeScreenshot`).
pub fn tga_header(width: i32, height: i32) -> [u8; 18] {
    let mut h = [0u8; 18];
    h[2] = 2; // uncompressed type
    h[12] = (width & 255) as u8;
    h[13] = (width >> 8) as u8;
    h[14] = (height & 255) as u8;
    h[15] = (height >> 8) as u8;
    h[16] = 24; // pixel size
    h
}

/// The function tables of `R_Init` (`tr.sinTable` ...).
fn init_function_tables(tr: &mut TrGlobals) {
    for i in 0..FUNCTABLE_SIZE {
        // C: sin(DEG2RAD(i * 360.0f / (float)(FUNCTABLE_SIZE - 1))), with
        // DEG2RAD's M_PI promoting to double
        let deg = i as f32 * 360.0 / (FUNCTABLE_SIZE - 1) as f32;
        tr.sin_table[i] = (deg as f64 * std::f64::consts::PI / 180.0).sin() as f32;
        tr.square_table[i] = if i < FUNCTABLE_SIZE / 2 { 1.0 } else { -1.0 };
        tr.saw_tooth_table[i] = i as f32 / FUNCTABLE_SIZE as f32;
        tr.inverse_saw_tooth_table[i] = 1.0 - tr.saw_tooth_table[i];

        if i < FUNCTABLE_SIZE / 2 {
            if i < FUNCTABLE_SIZE / 4 {
                tr.triangle_table[i] = i as f32 / (FUNCTABLE_SIZE / 4) as f32;
            } else {
                tr.triangle_table[i] = 1.0 - tr.triangle_table[i - FUNCTABLE_SIZE / 4];
            }
        } else {
            tr.triangle_table[i] = -tr.triangle_table[i - FUNCTABLE_SIZE / 2];
        }
    }
}

/// `Q_strncpyz` of a GL string into a `glconfig_t` buffer.
fn copy_gl_string(dst: &mut [u8], s: &str) {
    dst.fill(0);
    let bytes = latin1::encode(s);
    let n = bytes.len().min(dst.len() - 1);
    dst[..n].copy_from_slice(&bytes[..n]);
}

/// Whether the extension string lists `name`.
fn has_extension(extensions: &str, name: &str) -> bool {
    extensions.split_ascii_whitespace().any(|e| e == name)
}

impl TrRenderer {
    /// `R_Register`: the cvars (with their range checks) and the commands.
    fn r_register(&mut self, com: &mut Common) {
        // our extension: before the cvars are got, so a level's latched
        // values take effect now
        crate::quality::apply(&mut com.cvars);
        self.cvars = RendererCvars::register(&mut com.cvars);
        let cv = self.cvars.clone();
        assert_cvar_range(com, &cv.r_picmip, 0.0, 16.0, true);
        assert_cvar_range(com, &cv.r_display_refresh, 0.0, 200.0, true);
        assert_cvar_range(com, &cv.r_znear, 0.001, 200.0, false);

        // every command added here is removed in RE_Shutdown
        for name in RENDERER_COMMANDS {
            com.cmds.add(name, Some(CmdOwner::Client));
        }
    }

    /// `R_Init`: registers cvars and commands, starts GL (`InitOpenGL`:
    /// `window.set_mode`, `Gl::load`, extensions, `GL_SetDefaultState`),
    /// builds the function tables and initializes images, shaders, skins,
    /// models and fonts.
    pub fn r_init(&mut self, com: &mut Common) -> Q3Result<()> {
        com_printf!("----- R_Init -----\n");

        // clear all the internal state
        self.tr = TrGlobals::default();
        self.back_end = BackEndState::default();
        self.tess = ShaderCommands::new_boxed();

        init_function_tables(&mut self.tr);

        self.r_init_fog_table();
        self.noise.init();

        self.r_register(com);

        self.max_polys = (self.cvars.r_maxpolys.integer().max(0) as usize).max(MAX_POLYS);
        self.max_polyverts =
            (self.cvars.r_maxpolyverts.integer().max(0) as usize).max(MAX_POLYVERTS);

        // C: allocated here, R_InitCommandBuffers (SMP) runs in InitOpenGL
        self.r_init_command_buffers();
        self.r_toggle_smp_frame();

        self.init_opengl(com)?;

        self.r_init_images(com)?;
        self.r_init_shaders(com)?;
        self.r_init_skins();
        self.r_model_init();
        self.r_init_free_type();

        // (no GL context with a backend)
        if let Some(gl) = self.gl.clone() {
            // SAFETY: the context created by init_opengl is current.
            let err = unsafe { gl.get_error() };
            if err != GL_NO_ERROR {
                com_printf!("glGetError() = 0x{:x}\n", err);
            }
        }

        com_printf!("----- finished R_Init -----\n");
        Ok(())
    }

    /// `InitOpenGL`: starts the window and GL (`GLimp_Init`) unless already
    /// running (`glConfig.vidWidth != 0`), prints `gfxinfo` and sets the
    /// default GL state.
    ///
    /// With a [`Backend`](crate::Backend) (our extension) its
    /// [`init`](crate::Backend::init) does `GLimp_Init`, and there is no GL
    /// state to set.
    fn init_opengl(&mut self, com: &mut Common) -> Q3Result<()> {
        if self.has_backend {
            if self.gl_config.vid_width == 0 {
                match self.with_backend_mut(|b, tr| b.init(tr, com)) {
                    Some(r) => r?,
                    None => fatal_error!("InitOpenGL: the renderer backend is busy"),
                }
            }
            self.gfx_info_f(com);
            return Ok(());
        }
        if self.gl_config.vid_width == 0 || self.gl.is_none() {
            self.glimp_init(com)?;

            let gl = self.gl();
            // SAFETY: the context created by glimp_init is current.
            let max = unsafe { gl.get_integer(GL_MAX_TEXTURE_SIZE) };
            // stubbed or broken drivers may report 0
            self.gl_config.max_texture_size = max.max(0);
        }

        self.gfx_info_f(com);

        self.gl_set_default_state();
        Ok(())
    }

    /// The modes `GLimp_Init` tries, in order: `r_mode` with
    /// `r_fullscreen`, then mode 3 windowed (the safe fallback of the C
    /// platform code). Public for a [`Backend`](crate::Backend)'s `init`,
    /// with [`TrRenderer::glimp_video_mode`].
    pub fn glimp_mode_attempts(&self) -> [(i32, bool); 2] {
        [(self.cvars.r_mode.integer(), self.cvars.r_fullscreen.integer() != 0), (3, false)]
    }

    /// `GLimp_Init`'s request for mode `m`: prints `...setting mode`, and
    /// returns the video mode from the cvars with the mode's aspect, or
    /// `None` for an invalid mode.
    pub fn glimp_video_mode(&self, com: &Common, m: i32, fullscreen: bool) -> Option<(VideoMode, f32)> {
        // Retina drawables only for our own modules. The retail QVMs size
        // things from glConfig in pixels (q3_ui's player preview: its fov
        // grows with the pixel width), so they get the C engine's
        // points-sized drawable.
        let high_dpi = self.cvars.r_allow_high_dpi.integer() != 0
            && com.cvars.variable_integer("vm_ui") == 0
            && com.cvars.variable_integer("vm_cgame") == 0;
        com_printf!("...setting mode {}:", m);
        let Some((width, height, aspect)) = self.r_get_mode_info(m) else {
            com_printf!(" invalid mode\n");
            return None;
        };
        com_printf!(" {} {}\n", width, height);
        let vm = VideoMode {
            width,
            height,
            fullscreen,
            color_bits: self.cvars.r_colorbits.integer(),
            depth_bits: self.cvars.r_depthbits.integer(),
            stencil_bits: self.cvars.r_stencilbits.integer(),
            high_dpi,
            samples: self.cvars.r_ext_multisample.integer().clamp(0, 8),
            fbo: self.cvars.r_fbo.integer() != 0,
            supersample: self.cvars.r_supersample.integer().clamp(1, 2),
        };
        Some((vm, aspect))
    }

    /// The part of `GLimp_Init` after the mode is set: a fallback mode is
    /// written back to `r_mode` / `r_fullscreen`, and `glConfig` is reset
    /// and filled from what the platform made (size, aspect, bits,
    /// fullscreen, refresh). The GL strings and limits are left to the
    /// caller. Public for a [`Backend`](crate::Backend)'s `init`.
    pub fn glimp_fill_config(&mut self, com: &mut Common, mode: i32, ctx: &ContextInfo, mode_aspect: f32) {
        if mode != self.cvars.r_mode.integer() {
            com.cvars.set("r_mode", &mode.to_string());
            com.cvars.set("r_fullscreen", "0");
        }
        let c = &mut self.gl_config;
        *c = GlConfig::default();
        c.driver_type = GLDRV_ICD;
        c.hardware_type = GLHW_GENERIC;
        c.vid_width = ctx.width;
        c.vid_height = ctx.height;
        // the mode's aspect, unless the platform gave a drawable of another
        // shape (a desktop-sized fullscreen window)
        let ctx_aspect = if ctx.height > 0 {
            ctx.width as f32 / ctx.height as f32
        } else {
            0.0
        };
        c.window_aspect = if ctx_aspect > 0.0 && (ctx_aspect - mode_aspect).abs() > 0.01 {
            ctx_aspect
        } else {
            mode_aspect
        };
        c.color_bits = ctx.color_bits;
        c.depth_bits = ctx.depth_bits;
        c.stencil_bits = ctx.stencil_bits;
        c.is_fullscreen = ctx.fullscreen as i32;
        c.display_frequency = ctx.display_frequency;
        c.stereo_enabled = 0;
        c.smp_active = 0;
    }

    /// `GLimp_Init`: sets the video mode (falling back to mode 3 windowed
    /// like the platform code), loads GL, fills in `glConfig`, checks the
    /// extensions and hardware gamma, and applies `r_swapInterval`.
    fn glimp_init(&mut self, com: &mut Common) -> Q3Result<()> {
        com_printf!("Initializing OpenGL subsystem\n");

        let mut started: Option<(i32, ContextInfo, f32)> = None;
        for (m, fullscreen) in self.glimp_mode_attempts() {
            let Some((vm, aspect)) = self.glimp_video_mode(com, m, fullscreen) else { continue };
            if let Some(ctx) = self.window.set_mode(vm) {
                started = Some((m, ctx, aspect));
                break;
            }
            com_printf!("...failed to set mode {}\n", m);
        }
        let Some((mode, ctx, mode_aspect)) = started else {
            fatal_error!("GLimp_Init() - could not load OpenGL subsystem");
        };
        self.glimp_fill_config(com, mode, &ctx, mode_aspect);

        // QGL_Init
        let window = &self.window;
        let mut gl = match Gl::load(&|name| window.get_proc_address(name)) {
            Ok(gl) => gl,
            Err(e) => fatal_error!("{}", e),
        };

        let c = &mut self.gl_config;
        // SAFETY: set_mode made the new context current.
        let (vendor, renderer, version, extensions) = unsafe {
            (
                gl.get_string(crate::qgl::GL_VENDOR),
                gl.get_string(crate::qgl::GL_RENDERER),
                gl.get_string(crate::qgl::GL_VERSION),
                gl.get_string(crate::qgl::GL_EXTENSIONS),
            )
        };
        copy_gl_string(&mut c.vendor_string, &vendor);
        copy_gl_string(&mut c.renderer_string, &renderer);
        copy_gl_string(&mut c.version_string, &version);
        copy_gl_string(&mut c.extensions_string, &extensions);

        self.init_extensions(&mut gl, &extensions);
        self.gl = Some(std::rc::Rc::new(gl));

        self.init_gamma();

        let interval = self.cvars.r_swap_interval.integer();
        self.window.set_swap_interval(interval);
        self.cvars.r_swap_interval.set_modified(false);
        Ok(())
    }

    /// `GLW_InitExtensions` (with ioq3's `GLimp_InitExtensions` choices:
    /// `GL_EXT_texture_compression_s3tc` before `GL_S3_s3tc`, multitexture
    /// needs at least two units).
    fn init_extensions(&mut self, gl: &mut Gl, extensions: &str) {
        let cv = &self.cvars;
        let c = &mut self.gl_config;
        c.max_active_textures = 1;
        if cv.r_allow_extensions.integer() == 0 {
            com_printf!("*** IGNORING OPENGL EXTENSIONS ***\n");
            return;
        }
        com_printf!("Initializing OpenGL extensions\n");

        // texture compression
        c.texture_compression = TC_NONE;
        if has_extension(extensions, "GL_EXT_texture_compression_s3tc") {
            if cv.r_ext_compressed_textures.value() != 0.0 {
                c.texture_compression = TC_S3TC_ARB;
                com_printf!("...using GL_EXT_texture_compression_s3tc\n");
            } else {
                com_printf!("...ignoring GL_EXT_texture_compression_s3tc\n");
            }
        } else {
            com_printf!("...GL_EXT_texture_compression_s3tc not found\n");
        }
        if c.texture_compression == TC_NONE {
            if has_extension(extensions, "GL_S3_s3tc") {
                if cv.r_ext_compressed_textures.value() != 0.0 {
                    c.texture_compression = TC_S3TC;
                    com_printf!("...using GL_S3_s3tc\n");
                } else {
                    com_printf!("...ignoring GL_S3_s3tc\n");
                }
            } else {
                com_printf!("...GL_S3_s3tc not found\n");
            }
        }

        // GL_EXT_texture_env_add
        c.texture_env_add_available = 0;
        if has_extension(extensions, "GL_EXT_texture_env_add") {
            if cv.r_ext_texture_env_add.integer() != 0 {
                c.texture_env_add_available = 1;
                com_printf!("...using GL_EXT_texture_env_add\n");
            } else {
                com_printf!("...ignoring GL_EXT_texture_env_add\n");
            }
        } else {
            com_printf!("...GL_EXT_texture_env_add not found\n");
        }

        // GL_EXT_texture_filter_anisotropic (ioq3)
        let mut max_anisotropy = 0;
        if has_extension(extensions, "GL_EXT_texture_filter_anisotropic") {
            if cv.r_ext_texture_filter_anisotropic.integer() != 0 {
                // SAFETY: the context is current.
                let max = unsafe { gl.get_integer(crate::qgl::GL_MAX_TEXTURE_MAX_ANISOTROPY_EXT) };
                if max <= 0 {
                    com_printf!("...GL_EXT_texture_filter_anisotropic not properly supported!\n");
                } else {
                    com_printf!("...using GL_EXT_texture_filter_anisotropic (max: {})\n", max);
                    max_anisotropy = max;
                }
            } else {
                com_printf!("...ignoring GL_EXT_texture_filter_anisotropic\n");
            }
        } else {
            com_printf!("...GL_EXT_texture_filter_anisotropic not found\n");
        }
        self.image_mod.max_anisotropy = max_anisotropy;
        let cv = &self.cvars;
        let c = &mut self.gl_config;

        let window = &self.window;
        let loader = |name: &str| window.get_proc_address(name);

        // GL_ARB_multitexture
        gl.multitexture = None;
        if has_extension(extensions, "GL_ARB_multitexture") {
            if cv.r_ext_multitexture.value() != 0.0 {
                if let Some(fns) = MultitextureFns::load(&loader) {
                    // SAFETY: the context is current.
                    let units = unsafe { gl.get_integer(GL_MAX_TEXTURE_UNITS_ARB) };
                    c.max_active_textures = units;
                    if units > 1 {
                        gl.multitexture = Some(fns);
                        com_printf!("...using GL_ARB_multitexture\n");
                    } else {
                        com_printf!("...not using GL_ARB_multitexture, < 2 texture units\n");
                    }
                }
            } else {
                com_printf!("...ignoring GL_ARB_multitexture\n");
            }
        } else {
            com_printf!("...GL_ARB_multitexture not found\n");
        }

        // GL_EXT_compiled_vertex_array
        gl.compiled_vertex_array = None;
        if has_extension(extensions, "GL_EXT_compiled_vertex_array") {
            if cv.r_ext_compiled_vertex_array.value() != 0.0 {
                gl.compiled_vertex_array = CompiledVertexArrayFns::load(&loader);
                if gl.compiled_vertex_array.is_some() {
                    com_printf!("...using GL_EXT_compiled_vertex_array\n");
                } else {
                    // C: ERR_FATAL "bad getprocaddress"; running without
                    // the extension is harmless
                    com_printf!("...GL_EXT_compiled_vertex_array entry points missing\n");
                }
            } else {
                com_printf!("...ignoring GL_EXT_compiled_vertex_array\n");
            }
        } else {
            com_printf!("...GL_EXT_compiled_vertex_array not found\n");
        }
        // The macOS C SDL backend supplies no-op locking hooks here.
        // Locking is optional, but R_DrawElements uses their presence to
        // select indexed triangles on Apple's OpenGL compatibility driver.
        #[cfg(target_os = "macos")]
        if gl.compiled_vertex_array.is_none() {
            unsafe extern "system" fn lock(_: i32, _: i32) {}
            unsafe extern "system" fn unlock() {}
            gl.compiled_vertex_array = Some(CompiledVertexArrayFns { lock_arrays: lock, unlock_arrays: unlock });
        }

    }

    /// `GLW_InitGamma`: hardware gamma is supported if the platform takes
    /// an identity ramp (and `r_ignorehwgamma` is off).
    fn init_gamma(&mut self) {
        self.gl_config.device_supports_gamma = 0;
        if self.cvars.r_ignorehwgamma.integer() != 0 {
            return;
        }
        let ramp: [u16; 256] = std::array::from_fn(|i| (i as u16) << 8 | i as u16);
        if self.window.set_gamma(&ramp, &ramp, &ramp) {
            self.gl_config.device_supports_gamma = 1;
        }
    }

    /// `RE_Shutdown`: removes the commands, deletes the textures, and with
    /// `destroy_window` shuts the GL context down (`GLimp_Shutdown`, which
    /// also clears `glConfig` so the next `R_Init` starts GL again).
    /// Clears `tr.registered`.
    pub fn re_shutdown(&mut self, com: &mut Common, destroy_window: bool) {
        com_printf!("RE_Shutdown( {} )\n", destroy_window as i32);

        for name in RENDERER_COMMANDS {
            com.cmds.remove(name);
        }
        com.cmds.remove("shaderstate");

        if self.tr.registered {
            if let Err(e) = self.r_sync_render_thread(com) {
                com_printf!("RE_Shutdown: {}\n", e);
            }
            self.r_shutdown_command_buffers();
            self.r_delete_textures();
        }

        self.r_done_free_type();

        // our extension: the backend drops its textures (and with
        // destroy_window its device and window)
        self.with_backend_mut(|b, _| b.shutdown(destroy_window));

        // shut down the platform specific OpenGL stuff
        if destroy_window {
            self.window.shutdown(true);
            self.gl = None;
            self.gl_config = GlConfig::default();
            self.gl_state = GlState::default();
        }

        self.tr.registered = false;
    }

    /// `RE_EndRegistration`: touches all images (`RB_ShowImages`) so they
    /// are resident.
    pub fn re_end_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        self.r_sync_render_thread(com)?;
        // a backend's textures are resident when uploaded
        if self.has_backend {
            return Ok(());
        }
        self.rb_show_images()
    }

    /// `GL_CheckErrors`: ERR_FATAL on a GL error unless
    /// `r_ignoreGLErrors`.
    pub fn gl_check_errors(&mut self) -> Q3Result<()> {
        let gl = self.gl();
        // SAFETY: the renderer's context is current.
        let err = unsafe { gl.get_error() };
        if err == GL_NO_ERROR {
            return Ok(());
        }
        if self.cvars.r_ignore_gl_errors.integer() != 0 {
            return Ok(());
        }
        let s = match err {
            GL_INVALID_ENUM => "GL_INVALID_ENUM".to_string(),
            GL_INVALID_VALUE => "GL_INVALID_VALUE".to_string(),
            GL_INVALID_OPERATION => "GL_INVALID_OPERATION".to_string(),
            GL_STACK_OVERFLOW => "GL_STACK_OVERFLOW".to_string(),
            GL_STACK_UNDERFLOW => "GL_STACK_UNDERFLOW".to_string(),
            GL_OUT_OF_MEMORY => "GL_OUT_OF_MEMORY".to_string(),
            _ => err.to_string(),
        };
        fatal_error!("GL_CheckErrors: {}", s);
    }

    /// `GL_SetDefaultState`.
    pub fn gl_set_default_state(&mut self) {
        let gl = self.gl();
        // SAFETY: the renderer's context is current.
        unsafe {
            gl.clear_depth(1.0);
            gl.cull_face(GL_FRONT);
            gl.color4f(1.0, 1.0, 1.0, 1.0);
        }

        let mode = self.cvars.r_texture_mode.string().clone();

        // initialize the downstream texture unit for multitexturing
        if gl.multitexture.is_some() {
            // units 0 and 1 and GL_MODULATE are always valid
            let _ = self.gl_select_texture(1);
            self.gl_texture_mode(&mode);
            let _ = self.gl_tex_env(GL_MODULATE);
            // SAFETY: as above.
            unsafe { gl.disable(GL_TEXTURE_2D) };
            let _ = self.gl_select_texture(0);
        }

        // SAFETY: as above.
        unsafe { gl.enable(GL_TEXTURE_2D) };
        self.gl_texture_mode(&mode);
        let _ = self.gl_tex_env(GL_MODULATE);

        // SAFETY: as above.
        unsafe {
            gl.shade_model(GL_SMOOTH);
            gl.depth_func(GL_LEQUAL);

            // the vertex array is always enabled, the color and texture
            // arrays are enabled and disabled around the draw calls
            gl.enable_client_state(GL_VERTEX_ARRAY);
        }

        // make sure the GL state vector is right
        self.gl_state.gl_state_bits = GLS_DEPTHTEST_DISABLE | GLS_DEPTHMASK_TRUE;
        // SAFETY: as above.
        unsafe {
            gl.polygon_mode(GL_FRONT_AND_BACK, GL_FILL);
            gl.depth_mask(GL_TRUE);
            gl.disable(crate::qgl::GL_DEPTH_TEST);
            gl.enable(crate::qgl::GL_SCISSOR_TEST);
            gl.disable(crate::qgl::GL_CULL_FACE);
            gl.disable(crate::qgl::GL_BLEND);
        }
        // C leaves glState.faceCulling at its (zeroed) default
        self.gl_state.face_culling = CullType::default();
    }

    /// `R_GetModeInfo`: `(width, height, window_aspect)` of video mode
    /// `mode` (-1 = `r_customwidth`/`r_customheight`); `None` if invalid.
    pub fn r_get_mode_info(&self, mode: i32) -> Option<(i32, i32, f32)> {
        if mode < -1 || mode >= R_VID_MODES.len() as i32 {
            return None;
        }
        if mode == -1 {
            return Some((
                self.cvars.r_customwidth.integer(),
                self.cvars.r_customheight.integer(),
                self.cvars.r_customaspect.value(),
            ));
        }
        let vm = &R_VID_MODES[mode as usize];
        Some((
            vm.width,
            vm.height,
            vm.width as f32 / (vm.height as f32 * vm.pixel_aspect),
        ))
    }

    /// `R_ModeList_f` (`modelist`).
    fn r_mode_list_f(&self) {
        com_printf!("\n");
        for vm in &R_VID_MODES {
            com_printf!("{}\n", vm.description);
        }
        com_printf!("\n");
    }

    /// Reads `width * height` RGB pixels (bottom-up rows) from the frame
    /// buffer. ioq3 fix: rows are read tightly packed (`GL_PACK_ALIGNMENT`
    /// 1) instead of assuming the alignment fits.
    fn read_pixels_rgb(&self, x: i32, y: i32, width: i32, height: i32) -> Vec<u8> {
        let gl = self.gl();
        let mut buf = vec![0u8; width.max(0) as usize * height.max(0) as usize * 3];
        // SAFETY: the context is current and `buf` holds width * height
        // tightly packed RGB pixels.
        unsafe {
            let align = gl.get_integer(GL_PACK_ALIGNMENT);
            gl.pixel_storei(GL_PACK_ALIGNMENT, 1);
            gl.read_pixels(
                x,
                y,
                width,
                height,
                GL_RGB,
                GL_UNSIGNED_BYTE,
                buf.as_mut_ptr().cast(),
            );
            gl.pixel_storei(GL_PACK_ALIGNMENT, align);
        }
        buf
    }

    /// `RB_TakeScreenshotCmd` (the back end half of `screenshot`): reads
    /// the framebuffer and writes a .tga (or .jpg) with `com.fs`.
    ///
    /// ioq3 fix: gamma correction covers the shot's pixels (C used the
    /// whole video size).
    #[allow(clippy::too_many_arguments)]
    pub fn rb_take_screenshot_cmd(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        file_name: &str,
        jpeg: bool,
    ) -> Q3Result<()> {
        let pixels = self.read_pixels_rgb(x, y, width, height);
        // r_fbo: read after the present pass, the pixels are final
        let gamma = self.tr.overbright_bits > 0 && self.gl_config.device_supports_gamma != 0 && !self.presented;
        self.r_write_screenshot(com, width, height, pixels, file_name, jpeg, gamma);
        Ok(())
    }

    /// The file half of `RB_TakeScreenshot` / `RB_TakeScreenshotJPEG`:
    /// writes `width * height` RGB `pixels` (bottom row first, as
    /// `glReadPixels` returns them) as a .tga (BGR) or a .jpg, gamma
    /// corrected with `gamma`. Shared with the [`Backend`](crate::Backend)s.
    #[allow(clippy::too_many_arguments)]
    pub fn r_write_screenshot(&self, com: &mut Common, width: i32, height: i32, mut pixels: Vec<u8>, file_name: &str, jpeg: bool, gamma: bool) {
        if jpeg {
            // RB_TakeScreenshotJPEG
            if gamma {
                self.r_gamma_correct(&mut pixels);
            }
            let data = crate::tr_image_jpg::save_jpg(95, width, height, &pixels);
            com.fs.write_file(file_name, &data);
        } else {
            // RB_TakeScreenshot: swap rgb to bgr
            for p in pixels.as_chunks_mut::<3>().0 {
                p.swap(0, 2);
            }
            if gamma {
                self.r_gamma_correct(&mut pixels);
            }
            let mut data = Vec::with_capacity(18 + pixels.len());
            data.extend_from_slice(&tga_header(width, height));
            data.extend_from_slice(&pixels);
            com.fs.write_file(file_name, &data);
        }
    }

    /// `R_TakeScreenshot`: queues a screenshot of the whole screen.
    fn r_take_screenshot(&mut self, file_name: String, jpeg: bool) {
        let (width, height) = (self.gl_config.vid_width, self.gl_config.vid_height);
        self.r_get_command_buffer(RenderCommand::Screenshot {
            x: 0,
            y: 0,
            width,
            height,
            file_name,
            jpeg,
        });
    }

    /// `R_LevelShot`: a 128x128 thumbnail for the menus, sampled down from
    /// the (512x384-distorted) full screen.
    fn r_level_shot(&mut self, com: &mut Common) {
        let Some(base_name) = self.tr.world.as_deref().map(|w| w.base_name.clone()) else {
            // C dereferences tr.world
            com_printf!("levelshot: no map loaded\n");
            return;
        };
        let checkname = format!("levelshots/{base_name}.tga");

        let (vw, vh) = (self.gl_config.vid_width, self.gl_config.vid_height);
        // our extension: a backend reads its last frame, already presented
        let source = if self.has_backend {
            match self.with_backend_mut(|b, tr| b.read_pixels(tr)).flatten() {
                Some(p) => p,
                None => {
                    com_printf!("levelshot: the renderer can't read the frame back\n");
                    return;
                }
            }
        } else {
            self.window.prepare_read();
            self.read_pixels_rgb(0, 0, vw, vh)
        };

        let mut buffer = vec![0u8; 18 + 128 * 128 * 3];
        buffer[..18].copy_from_slice(&tga_header(128, 128));

        // resample from the source
        let x_scale = vw as f32 / 512.0;
        let y_scale = vh as f32 / 384.0;
        for y in 0..128 {
            for x in 0..128 {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for yy in 0..3 {
                    for xx in 0..4 {
                        let sy = ((y * 3 + yy) as f32 * y_scale) as usize;
                        let sx = ((x * 4 + xx) as f32 * x_scale) as usize;
                        let src = 3 * (vw as usize * sy + sx);
                        if let Some(p) = source.get(src..src + 3) {
                            r += p[0] as u32;
                            g += p[1] as u32;
                            b += p[2] as u32;
                        }
                    }
                }
                let dst = 18 + 3 * (y * 128 + x);
                buffer[dst] = (b / 12) as u8;
                buffer[dst + 1] = (g / 12) as u8;
                buffer[dst + 2] = (r / 12) as u8;
            }
        }

        // gamma correct (a backend's frame is already)
        if self.tr.overbright_bits > 0 && self.gl_config.device_supports_gamma != 0 && !self.has_backend {
            self.r_gamma_correct(&mut buffer[18..]);
        }

        com.fs.write_file(&checkname, &buffer);
        com_printf!("Wrote {}\n", checkname);
    }

    /// `R_ScreenShot_f` / `R_ScreenShotJPEG_f`: `screenshot`,
    /// `screenshot silent`, `screenshot levelshot`,
    /// `screenshot <filename>` (no message with a second argument).
    fn r_screen_shot_f(&mut self, com: &mut Common, jpeg: bool) {
        let arg1 = com.args.argv(1).to_string();
        if arg1 == "levelshot" {
            self.r_level_shot(com);
            return;
        }
        let silent = arg1 == "silent";
        let ext = if jpeg { "jpg" } else { "tga" };

        let checkname = if com.args.argc() == 2 && !silent {
            // explicit filename
            format!("screenshots/{arg1}.{ext}")
        } else {
            // scan for a free filename; after a saved screenshot don't scan
            // again, because recording demo avis can involve thousands of
            // shots
            let last = if jpeg { &LAST_SHOT_JPG } else { &LAST_SHOT_TGA };
            let mut last_number = last.load(Ordering::Relaxed).max(0);
            let mut name = String::new();
            while last_number <= 9999 {
                name = r_screenshot_filename(last_number, ext);
                if !com.fs.file_exists(&name) {
                    break; // the file doesn't exist
                }
                last_number += 1;
            }
            // C: the .tga scan gives up at 9999, the .jpg one at 10000
            let full = if jpeg {
                last_number == 10000
            } else {
                last_number >= 9999
            };
            last.store(last_number, Ordering::Relaxed);
            if full {
                com_printf!("ScreenShot: Couldn't create a file\n");
                return;
            }
            last.store(last_number + 1, Ordering::Relaxed);
            name
        };

        self.r_take_screenshot(checkname.clone(), jpeg);

        if !silent {
            com_printf!("Wrote {}\n", checkname);
        }
    }

    /// `GfxInfo_f` (`gfxinfo`).
    fn gfx_info_f(&self, com: &Common) {
        let c = &self.gl_config;
        let cv = &self.cvars;
        let enabled = |b: bool| if b { "enabled" } else { "disabled" };
        com_printf!("\nGL_VENDOR: {}\n", latin1::decode_cstr(&c.vendor_string));
        com_printf!("GL_RENDERER: {}\n", latin1::decode_cstr(&c.renderer_string));
        com_printf!("GL_VERSION: {}\n", latin1::decode_cstr(&c.version_string));
        com_printf!(
            "GL_EXTENSIONS: {}\n",
            latin1::decode_cstr(&c.extensions_string)
        );
        com_printf!("GL_MAX_TEXTURE_SIZE: {}\n", c.max_texture_size);
        com_printf!("GL_MAX_ACTIVE_TEXTURES_ARB: {}\n", c.max_active_textures);
        com_printf!(
            "\nPIXELFORMAT: color({}-bits) Z({}-bit) stencil({}-bits)\n",
            c.color_bits,
            c.depth_bits,
            c.stencil_bits
        );
        com_printf!(
            "MODE: {}, {} x {} {} hz:",
            cv.r_mode.integer(),
            c.vid_width,
            c.vid_height,
            if cv.r_fullscreen.integer() == 1 {
                "fullscreen"
            } else {
                "windowed"
            }
        );
        if c.display_frequency != 0 {
            com_printf!("{}\n", c.display_frequency);
        } else {
            com_printf!("N/A\n");
        }
        if c.device_supports_gamma != 0 {
            com_printf!(
                "GAMMA: hardware w/ {} overbright bits\n",
                self.tr.overbright_bits
            );
        } else {
            com_printf!(
                "GAMMA: software w/ {} overbright bits\n",
                self.tr.overbright_bits
            );
        }
        com_printf!("CPU: {}\n", com.cvars.variable_string("sys_cpustring"));

        // rendering primitives: triangles by default if compiled vertex
        // arrays are present
        let (multitexture, cva) = match &self.gl {
            Some(gl) => (
                gl.multitexture.is_some(),
                gl.compiled_vertex_array.is_some(),
            ),
            // a backend has two texture units (has_multitexture)
            None => (self.has_backend, false),
        };
        com_printf!("rendering primitives: ");
        let mut primitives = cv.r_primitives.integer();
        if primitives == 0 {
            primitives = if cva { 2 } else { 1 };
        }
        match primitives {
            -1 => com_printf!("none\n"),
            2 => com_printf!("single glDrawElements\n"),
            1 => com_printf!("multiple glArrayElement\n"),
            3 => com_printf!("multiple glColor4ubv + glTexCoord2fv + glVertex3fv\n"),
            _ => {}
        }

        com_printf!("texturemode: {}\n", cv.r_texture_mode.string());
        com_printf!("picmip: {}\n", cv.r_picmip.integer());
        com_printf!("texture bits: {}\n", cv.r_texturebits.integer());
        com_printf!("multitexture: {}\n", enabled(multitexture));
        com_printf!("compiled vertex arrays: {}\n", enabled(cva));
        com_printf!(
            "texenv add: {}\n",
            enabled(c.texture_env_add_available != 0)
        );
        com_printf!(
            "compressed textures: {}\n",
            enabled(c.texture_compression != TC_NONE)
        );
        if cv.r_vertex_light.integer() != 0 || c.hardware_type == GLHW_PERMEDIA2 {
            com_printf!("HACK: using vertex lightmap approximation\n");
        }
        if c.hardware_type == GLHW_RAGEPRO {
            com_printf!("HACK: ragePro approximations\n");
        }
        if c.hardware_type == GLHW_RIVA128 {
            com_printf!("HACK: riva128 approximations\n");
        }
        if c.smp_active != 0 {
            com_printf!("Using dual processor acceleration\n");
        }
        if cv.r_finish.integer() != 0 {
            com_printf!("Forcing glFinish\n");
        }
    }

    /// Runs renderer console command `name` (arguments in `com.args`):
    /// `R_ImageList_f`, `R_ShaderList_f`, `R_SkinList_f`, `R_Modellist_f`,
    /// `R_ModeList_f`, `R_ScreenShot_f`, `R_ScreenShotJPEG_f`, `GfxInfo_f`.
    /// False if it isn't one of [`RENDERER_COMMANDS`].
    pub fn r_execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        let Some(&cmd) = RENDERER_COMMANDS
            .iter()
            .find(|c| c.eq_ignore_ascii_case(name))
        else {
            return Ok(false);
        };
        match cmd {
            "imagelist" => self.r_image_list_f(),
            "shaderlist" => self.r_shader_list_f(),
            "skinlist" => self.r_skin_list_f(),
            "modellist" => self.r_modellist_f(),
            "modelist" => self.r_mode_list_f(),
            "screenshot" => self.r_screen_shot_f(com, false),
            "screenshotJPEG" => self.r_screen_shot_f(com, true),
            "gfxinfo" => self.gfx_info_f(com),
            _ => unreachable!(),
        }
        Ok(true)
    }
}

/// `GetRefAPI`: the client's view of the renderer.
impl Renderer for TrRenderer {
    fn shutdown(&mut self, com: &mut Common, destroy_window: bool) {
        self.re_shutdown(com, destroy_window)
    }
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig> {
        self.re_begin_registration(com)
    }
    fn register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_model(com, name)
    }
    fn register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_skin(com, name)
    }
    fn register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_shader(com, name)
    }
    fn register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_shader_no_mip(com, name)
    }
    fn load_world(&mut self, com: &mut Common, name: &str) -> Q3Result<()> {
        self.re_load_world_map(com, name)
    }
    fn set_world_vis_data(&mut self, vis: &[u8]) {
        self.re_set_world_vis_data(vis)
    }
    fn end_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        self.re_end_registration(com)
    }
    fn clear_scene(&mut self) {
        self.re_clear_scene()
    }
    fn add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()> {
        self.re_add_ref_entity_to_scene(re)
    }
    fn add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()> {
        self.re_add_poly_to_scene(shader, verts, num)
    }
    fn light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        self.r_light_for_point(point)
    }
    fn add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.re_add_light_to_scene(org, intensity, r, g, b)
    }
    fn add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.re_add_additive_light_to_scene(org, intensity, r, g, b)
    }
    fn render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()> {
        self.re_render_scene(com, fd)
    }
    fn set_color(&mut self, rgba: Option<[f32; 4]>) {
        self.re_set_color(rgba)
    }
    fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        shader: i32,
    ) {
        self.re_stretch_pic(x, y, w, h, s1, t1, s2, t2, shader)
    }
    fn draw_stretch_raw(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) -> Q3Result<()> {
        self.re_stretch_raw(com, x, y, w, h, cols, rows, data, client, dirty)
    }
    fn upload_cinematic(
        &mut self,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) {
        self.re_upload_cinematic(w, h, cols, rows, data, client, dirty)
    }
    fn begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()> {
        self.re_begin_frame(com, stereo)
    }
    fn end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)> {
        self.re_end_frame(com)
    }
    fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32 {
        self.r_mark_fragments(points, projection, point_buffer, fragment_buffer)
    }
    fn lerp_tag(
        &mut self,
        model: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
    ) -> Option<Orientation> {
        self.r_lerp_tag(model, start_frame, end_frame, frac, tag_name)
    }
    fn model_bounds(&mut self, model: i32) -> (Vec3, Vec3) {
        self.r_model_bounds(model)
    }
    fn register_font(
        &mut self,
        com: &mut Common,
        font_name: &str,
        point_size: i32,
    ) -> Q3Result<FontInfo> {
        self.re_register_font(com, font_name, point_size)
    }
    fn remap_shader(
        &mut self,
        com: &mut Common,
        old_shader: &str,
        new_shader: &str,
        offset_time: &str,
    ) -> Q3Result<()> {
        self.r_remap_shader(com, old_shader, new_shader, offset_time)
    }
    fn get_entity_token(&mut self) -> Option<String> {
        self.r_get_entity_token()
    }
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        self.r_in_pvs(p1, p2)
    }
    fn execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        self.r_execute_command(com, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glimp::GlWindow;

    struct NoWindow;
    impl GlWindow for NoWindow {
        fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (0, 0)
        }
        fn get_proc_address(&self, _name: &str) -> *const std::ffi::c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    #[test]
    fn mode_info() {
        let r = TrRenderer::new(Box::new(NoWindow));
        assert_eq!(r.r_get_mode_info(3), Some((640, 480, 640.0 / 480.0)));
        assert_eq!(r.r_get_mode_info(11), Some((856, 480, 856.0 / 480.0)));
        assert_eq!(r.r_get_mode_info(12), None);
        assert_eq!(r.r_get_mode_info(-2), None);
        assert_eq!(r.r_get_mode_info(-1), Some((1600, 1024, 1.0)));
    }

    #[test]
    fn function_tables() {
        let mut tr = TrGlobals::default();
        init_function_tables(&mut tr);
        assert_eq!(tr.sin_table[0], 0.0);
        // index 1023 is 360 degrees, 256 just past 90
        assert!(tr.sin_table[FUNCTABLE_SIZE - 1].abs() < 1e-6);
        assert!(tr.sin_table[256] > 0.999_99 && tr.sin_table[256] < 1.0);
        assert_eq!(tr.square_table[511], 1.0);
        assert_eq!(tr.square_table[512], -1.0);
        assert_eq!(tr.triangle_table[0], 0.0);
        assert_eq!(tr.triangle_table[256], 1.0);
        assert_eq!(tr.triangle_table[384], 0.5);
        assert_eq!(tr.triangle_table[768], -1.0);
        assert_eq!(tr.saw_tooth_table[512], 0.5);
        assert_eq!(tr.inverse_saw_tooth_table[256], 0.75);
    }

    #[test]
    fn screenshot_names_and_header() {
        assert_eq!(r_screenshot_filename(0, "tga"), "screenshots/shot0000.tga");
        assert_eq!(
            r_screenshot_filename(1234, "jpg"),
            "screenshots/shot1234.jpg"
        );
        assert_eq!(
            r_screenshot_filename(10000, "tga"),
            "screenshots/shot9999.tga"
        );
        let h = tga_header(1280, 960);
        assert_eq!(h[2], 2);
        assert_eq!(u16::from_le_bytes([h[12], h[13]]), 1280);
        assert_eq!(u16::from_le_bytes([h[14], h[15]]), 960);
        assert_eq!(h[16], 24);
    }

    #[test]
    fn gl_strings_and_extensions() {
        let mut buf = [0xffu8; 8];
        copy_gl_string(&mut buf, "Vendor Name");
        assert_eq!(&buf, b"Vendor \0");
        assert!(has_extension(
            "GL_ARB_multitexture GL_EXT_texture_env_add",
            "GL_EXT_texture_env_add"
        ));
        assert!(!has_extension(
            "GL_ARB_multitexture_x",
            "GL_ARB_multitexture"
        ));
    }
}
