//! Modern lighting (our extension, wgpu only; nothing like it in the C
//! renderer or ioq3). Every feature is behind a cvar that defaults to off,
//! and with all of them off the stage iterators draw exactly what retail
//! does.
//!
//! - **`r_dlightMode 1`**: per-pixel dynamic lights. Instead of
//!   `ProjectDlightTexture`'s falloff texture blended `GL_DST_COLOR, GL_ONE`
//!   (light in proportion to what is already on screen), one additive pass
//!   per affecting dlight (as retail, one per light) computes per fragment
//!   a spherical falloff ([`dlight_falloff`]), `N·L` with the vertex normal
//!   (or the normal map), and the light colour times the albedo of the
//!   shader's first texture ([`crate::stage`] picks it), or without the
//!   albedo for additive dlights (`RE_AddAdditiveLightToScene`), as retail
//!   adds those with `GL_ONE, GL_ONE`. Models keep retail's per-vertex
//!   lighting from `R_SetupEntityLighting`, which already folds the dlights
//!   in (their surfaces carry no dlight bits, as in retail).
//! - **`r_normalMapping 1`** (latched): normal maps generated at upload
//!   from the luminance of the colour image ([`crate::normalmap`]), with
//!   strength **`r_normalMapStrength`** (default 1, latched). On its own it
//!   changes nothing; the dlights, the static bump and the specular use it.
//! - **`r_deluxeLight 1`** (needs `r_normalMapping`): bumps under the
//!   static light. Lightmaps have no direction, so each vertex of a
//!   lightmapped world surface takes one from the light grid
//!   (`R_LightForPoint`: ambient, directed, direction), and a pass after
//!   the lightmap-times-diffuse stage multiplies it by [`deluxe_ratio`]:
//!   the bumped shading over the flat shading, so a flat normal map leaves
//!   the image unchanged.
//! - **`r_specular 1`**: Blinn-Phong highlights ([`specular`]) on opaque
//!   lightmapped world stages (from the light-grid direction, coloured by
//!   the lightmap), on the per-pixel dlights, and on models' diffuse
//!   (`rgbGen lightingDiffuse`) stages (from the entity's light direction
//!   and directed light); the gloss comes from the texture's luminance,
//!   the strength from **`r_specularScale`** (default 0.25).
//!
//! The cvars are registered by [`register`] at each [`Backend::init`]
//! (`vid_restart` applies the latched ones) and read through a
//! thread-local, so the sink, the textures and the back end share them
//! without new plumbing; the renderer runs on one thread. The shader math
//! is in `shaders/lit.wgsl`; the functions here are its CPU mirror, for
//! the tests and the documentation.
//!
//! [`Backend::init`]: q3_renderer::Backend::init

use std::cell::RefCell;

use q3_common::cvar::{CvarRef, Cvars, flags};

/// The lighting cvars (all our extensions).
#[derive(Debug, Clone)]
pub struct LightingCvars {
    pub r_dlight_mode: CvarRef,
    pub r_normal_mapping: CvarRef,
    pub r_normal_map_strength: CvarRef,
    pub r_deluxe_light: CvarRef,
    pub r_specular: CvarRef,
    pub r_specular_scale: CvarRef,
}

thread_local! {
    static CVARS: RefCell<Option<LightingCvars>> = const { RefCell::new(None) };
}

/// Registers the lighting cvars (`Cvar_Get`, which also applies latched
/// values); called at each renderer init.
pub fn register(cvars: &mut Cvars) {
    use flags::{ARCHIVE, LATCH};
    let c = LightingCvars {
        r_dlight_mode: cvars.get("r_dlightMode", "0", ARCHIVE),
        r_normal_mapping: cvars.get("r_normalMapping", "0", ARCHIVE | LATCH),
        r_normal_map_strength: cvars.get("r_normalMapStrength", "1", ARCHIVE | LATCH),
        r_deluxe_light: cvars.get("r_deluxeLight", "0", ARCHIVE),
        r_specular: cvars.get("r_specular", "0", ARCHIVE),
        r_specular_scale: cvars.get("r_specularScale", "0.25", ARCHIVE),
    };
    CVARS.with(|v| *v.borrow_mut() = Some(c));
}

/// The lighting settings of the moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LightingSettings {
    /// `r_dlightMode 1`.
    pub per_pixel_dlights: bool,
    /// `r_normalMapping` as latched: the normal maps exist.
    pub normal_mapping: bool,
    /// `r_normalMapStrength`, as latched.
    pub normal_map_strength: f32,
    /// `r_deluxeLight` with `r_normalMapping`.
    pub deluxe: bool,
    /// `r_specular`.
    pub specular: bool,
    /// `r_specularScale`, 0..4.
    pub specular_scale: f32,
}

impl LightingSettings {
    /// Whether the lightmapped stages get the static pass (bump or
    /// specular).
    pub fn static_pass(&self) -> bool {
        self.deluxe || self.specular
    }
}

/// The current settings; all off before [`register`] (and in tests).
pub fn settings() -> LightingSettings {
    CVARS.with(|v| {
        let v = v.borrow();
        let Some(c) = v.as_ref() else { return LightingSettings::default() };
        let normal_mapping = c.r_normal_mapping.integer() != 0;
        LightingSettings {
            per_pixel_dlights: c.r_dlight_mode.integer() == 1,
            normal_mapping,
            normal_map_strength: c.r_normal_map_strength.value().clamp(0.0, 16.0),
            deluxe: normal_mapping && c.r_deluxe_light.integer() != 0,
            specular: c.r_specular.integer() != 0,
            specular_scale: c.r_specular_scale.value().clamp(0.0, 4.0),
        }
    })
}

// ---------------------------------------------------------------------------
// The shader math (mirrors lit.wgsl)
// ---------------------------------------------------------------------------

/// The per-pixel dlight's falloff at distance `d` from a light of
/// `radius`: `(1 - (d/r)²)²`, 1 at the light, 0 from the radius on, smooth
/// at both ends (`dlight_falloff` in lit.wgsl).
///
/// Retail's projected texture (`R_CreateDlightImage`: `4000 / d²`, cut
/// below 75) times `ProjectDlightTexture`'s height modulate reaches about
/// half the radius across the surface and the whole radius along local z;
/// the sphere here keeps the radius and the quadratic shape, and its
/// brightness at half the radius (0.56) is close to retail's there.
pub fn dlight_falloff(d: f32, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let x = (d / radius).clamp(0.0, 1.0);
    let f = 1.0 - x * x;
    f * f
}

/// Small bias of [`deluxe_ratio`]'s quotient: where both shadings are 0
/// (facing away from the grid light, no ambient) the ratio is 1.
pub const DELUXE_EPSILON: f32 = 0.05;

/// The static bump of `r_deluxeLight`: with `ambient` the ambient fraction
/// of the light grid at the vertex, `nb_l` = `N_bump · L` and `ng_l` =
/// `N_geometry · L`, the lightmapped colour is multiplied by
/// `(a + (1-a) max(nb_l, 0)) / (a + (1-a) max(ng_l, 0))` clamped to
/// 0.5..1.5 (`deluxe_ratio` in lit.wgsl). Exactly 1 for a flat normal map.
pub fn deluxe_ratio(ambient: f32, nb_l: f32, ng_l: f32) -> f32 {
    let a = ambient.clamp(0.0, 1.0);
    let bumped = a + (1.0 - a) * nb_l.max(0.0) + DELUXE_EPSILON;
    let flat = a + (1.0 - a) * ng_l.max(0.0) + DELUXE_EPSILON;
    (bumped / flat).clamp(0.5, 1.5)
}

/// The Blinn-Phong exponent for a texel of luminance `lum` (0..1): duller
/// texels get broader highlights.
pub fn specular_exponent(lum: f32) -> f32 {
    8.0 + 40.0 * lum.clamp(0.0, 1.0)
}

/// The highlight strength for luminance `lum` and `r_specularScale`
/// `scale`: the gloss is the luminance, so bright metal shines and dark
/// stone barely does.
pub fn specular_gloss(lum: f32, scale: f32) -> f32 {
    scale * lum.clamp(0.0, 1.0)
}

/// Blinn-Phong: `gloss · (s + 8) / 8π · max(N·H, 0)^s · max(N·L, 0)`
/// (energy-normalised so the narrower highlights of glossy texels are not
/// also dimmer), for unit `n_h`, `n_l` products (`specular` in lit.wgsl).
pub fn specular(n_h: f32, n_l: f32, lum: f32, scale: f32) -> f32 {
    if n_l <= 0.0 {
        return 0.0;
    }
    let s = specular_exponent(lum);
    specular_gloss(lum, scale) * (s + 8.0) / (8.0 * std::f32::consts::PI) * n_h.max(0.0).powf(s) * n_l
}

/// The ambient fraction of a light-grid sample: the share of the ambient
/// light in the total (sums of the channels); 1 without light.
pub fn ambient_fraction(ambient: [f32; 3], directed: [f32; 3]) -> f32 {
    let a = ambient[0] + ambient[1] + ambient[2];
    let d = directed[0] + directed[1] + directed[2];
    if a + d <= 0.0 { 1.0 } else { (a / (a + d)).clamp(0.0, 1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dlight_falloff_shape() {
        assert_eq!(dlight_falloff(0.0, 200.0), 1.0);
        assert_eq!(dlight_falloff(200.0, 200.0), 0.0);
        assert_eq!(dlight_falloff(300.0, 200.0), 0.0);
        assert_eq!(dlight_falloff(10.0, 0.0), 0.0);
        assert!((dlight_falloff(100.0, 200.0) - 0.5625).abs() < 1e-6);
        // monotonic, and flat at both ends
        let mut last = 1.0;
        for i in 1..=100 {
            let f = dlight_falloff(i as f32, 100.0);
            assert!(f <= last);
            last = f;
        }
        assert!(1.0 - dlight_falloff(1.0, 100.0) < 1e-3);
        assert!(dlight_falloff(99.0, 100.0) < 1e-3);
    }

    #[test]
    fn deluxe_ratio_is_one_when_flat() {
        for a in [0.0, 0.3, 1.0] {
            for nl in [-1.0, -0.2, 0.0, 0.4, 1.0] {
                assert_eq!(deluxe_ratio(a, nl, nl), 1.0, "a {a} nl {nl}");
            }
        }
        // all ambient: no bump
        assert_eq!(deluxe_ratio(1.0, 1.0, 0.0), 1.0);
        // tilted away from the light: darker, towards it: brighter, clamped
        assert!(deluxe_ratio(0.3, 0.5, 0.8) < 1.0);
        assert!(deluxe_ratio(0.3, 0.9, 0.6) > 1.0);
        assert_eq!(deluxe_ratio(0.0, 1.0, 0.0), 1.5);
        assert_eq!(deluxe_ratio(0.0, 0.0, 1.0), 0.5);
    }

    #[test]
    fn specular_terms() {
        assert_eq!(specular(1.0, 0.0, 1.0, 0.25), 0.0);
        assert_eq!(specular(1.0, 1.0, 0.0, 0.25), 0.0);
        assert!(specular(1.0, 1.0, 1.0, 0.25) > specular(0.9, 1.0, 1.0, 0.25));
        assert!(specular(1.0, 1.0, 1.0, 0.25) > specular(1.0, 1.0, 0.5, 0.25));
        assert_eq!(ambient_fraction([0.0; 3], [0.0; 3]), 1.0);
        assert!((ambient_fraction([10.0; 3], [30.0; 3]) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn settings_default_off() {
        let s = settings();
        assert_eq!(s, LightingSettings::default());
        assert!(!s.static_pass());
        let mut cv = Cvars::new();
        register(&mut cv);
        assert_eq!(settings(), LightingSettings { normal_map_strength: 1.0, specular_scale: 0.25, ..Default::default() });
        // deluxe needs the normal maps
        cv.set("r_deluxeLight", "1");
        assert!(!settings().deluxe);
    }

    /// The lit pipelines on a headless device (skipped without one): every
    /// variant compiles, and the static pass over a flat normal map leaves
    /// the lightmapped stage's image bit for bit unchanged.
    mod gpu {
        use std::sync::Arc;

        use q3_renderer::{CullType, GLS_DEPTHMASK_TRUE};

        use crate::frame::IDENTITY;
        use crate::pipelines::*;

        const W: u32 = 32;

        fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
            device.on_uncaptured_error(Arc::new(|e| panic!("wgpu: {e}")));
            Some((device, queue))
        }

        fn targets() -> TargetFormats {
            TargetFormats { color: wgpu::TextureFormat::Rgba16Float, sample_count: 1, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) }
        }

        fn texture(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, w: u32, data: &[u8]) -> wgpu::TextureView {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("test"),
                size: wgpu::Extent3d { width: w, height: w, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                t.as_image_copy(),
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(w) },
                t.size(),
            );
            t.create_view(&Default::default())
        }

        #[test]
        fn variants_compile() {
            let Some((device, _queue)) = device() else { return };
            let mut cache = PipelineCache::new(&device, PolygonOffset::default());
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            for pass in [LitPass::Dlight, LitPass::Static, LitPass::ModelSpecular] {
                for bits in 0..16u32 {
                    let lit = LitKey { pass, normal_map: bits & 1 != 0, specular: bits & 2 != 0, deluxe: bits & 4 != 0, specular_scale: 250 };
                    let k = PipelineKey::new(q3_renderer::GLS_DEPTHFUNC_EQUAL, CullType::FrontSided, false, false, TexEnv::None, bits & 8 != 0, targets());
                    cache.get(&device, k.with_lit(lit));
                }
            }
            assert!(pollster::block_on(scope.pop()).is_none());
        }

        /// Draws a lightmapped quad, then (with `normals`) the static pass
        /// with that normal map; returns the scene's texels.
        fn draw(normals: Option<&[u8]>) -> Option<Vec<u8>> {
            let (device, queue) = device()?;
            let mut cache = PipelineCache::new(&device, PolygonOffset::default());
            let albedo: Vec<u8> = (0..W * W).flat_map(|i| [(i * 7 % 256) as u8, (i * 13 % 256) as u8, (i * 29 % 256) as u8, 255]).collect();
            let light: Vec<u8> = (0..W * W).flat_map(|i| [(i % 200) as u8 + 30, 120, (i * 3 % 256) as u8, 255]).collect();
            let albedo = texture(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, W, &albedo);
            let lightmap = texture(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, W, &light);
            let sampler = device.create_sampler(&SamplerKey::default().descriptor());
            let group = |t0: &wgpu::TextureView, t1: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: cache.texture_bind_group_layout(),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(t0) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(t1) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sampler) },
                    ],
                })
            };
            let stage_group = group(&albedo, &lightmap);
            let lit_group = normals.map(|n| group(&texture(&device, &queue, wgpu::TextureFormat::Rgba8Snorm, W, n), &lightmap));

            // a quad over the target in clip space, a little slanted in depth
            let corners = [[-1.0f32, -1.0, 0.3], [1.0, -1.0, 0.5], [1.0, 1.0, 0.7], [-1.0, 1.0, 0.5]];
            let uv = [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            let mut verts: Vec<StageVertex> =
                (0..4).map(|i| StageVertex { position: corners[i], tc0: uv[i], tc1: uv[i], color: [255; 4] }).collect();
            let lit: Vec<LitVertex> = (0..4)
                .map(|i| LitVertex {
                    position: corners[i],
                    tc0: uv[i],
                    tc1: uv[i],
                    normal: [0, 0, -127, 0],
                    light: [0.3, 0.2 * i as f32, -0.9],
                    light_param: 0.35,
                    color: [0; 4],
                    view: [0.0, 0.0, -10.0],
                })
                .collect();
            verts.extend_from_slice(bytemuck::cast_slice(&lit));
            let vbuf = wgpu::util::DeviceExt::create_buffer_init(&device, &wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ibuf = wgpu::util::DeviceExt::create_buffer_init(&device, &wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
                usage: wgpu::BufferUsages::INDEX,
            });
            let u = DrawUniforms { modelview: IDENTITY, projection: IDENTITY, clip_plane: [0.0; 4] };
            let ubuf = wgpu::util::DeviceExt::create_buffer_init(&device, &wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::bytes_of(&u),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let ugroup = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: cache.view_bind_group_layout(),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: std::num::NonZeroU64::new(DRAW_UNIFORMS_SIZE) }),
                }],
            });

            let target = |format, usage| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: W, height: W, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let color = target(wgpu::TextureFormat::Rgba16Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let depth = target(wgpu::TextureFormat::Depth24PlusStencil8, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let (cv, dv) = (color.create_view(&Default::default()), depth.create_view(&Default::default()));

            let stage_key = PipelineKey::new(GLS_DEPTHMASK_TRUE, CullType::TwoSided, false, false, TexEnv::Modulate, false, targets());
            let stage_pipeline = cache.get(&device, stage_key).clone();
            let lit_key = LitKey { pass: LitPass::Static, normal_map: true, specular: false, deluxe: true, specular_scale: 250 };
            let static_key = PipelineKey::new(q3_renderer::GLS_DEPTHFUNC_EQUAL, CullType::TwoSided, false, false, TexEnv::None, false, targets()).with_lit(lit_key);
            let static_pipeline = cache.get(&device, static_key).clone();

            let mut e = device.create_command_encoder(&Default::default());
            {
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &cv,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.1, g: 0.2, b: 0.3, a: 1.0 }), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &dv,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                p.set_vertex_buffer(0, vbuf.slice(..));
                p.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);
                p.set_bind_group(0, &ugroup, &[0]);
                p.set_pipeline(&stage_pipeline);
                p.set_bind_group(1, &stage_group, &[]);
                p.draw_indexed(0..6, 0, 0..1);
                if let Some(g) = &lit_group {
                    p.set_pipeline(&static_pipeline);
                    p.set_bind_group(1, g, &[]);
                    // the lit vertexes start at stage slot 4 = lit vertex 2
                    p.draw_indexed(0..6, 2, 0..1);
                }
            }
            let row = W * 8;
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (row * W) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            e.copy_texture_to_buffer(
                color.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(W) } },
                color.size(),
            );
            queue.submit([e.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let data = buf.slice(..).get_mapped_range().unwrap().to_vec();
            Some(data)
        }

        #[test]
        fn flat_normal_map_changes_nothing() {
            let Some(plain) = draw(None) else { return };
            let flat: Vec<u8> = (0..W * W).flat_map(|i| [0u8, 0, 127, (i % 128) as u8]).collect();
            let with_flat = draw(Some(&flat)).unwrap();
            assert!(plain == with_flat, "a flat normal map changed the image");
            // a bumpy one does change it
            let bumpy: Vec<u8> = (0..W * W).flat_map(|i| if i % 3 == 0 { [60i8 as u8, (-40i8) as u8, 100, 64] } else { [0, 0, 127, 64] }).collect();
            let with_bumps = draw(Some(&bumpy)).unwrap();
            assert!(plain != with_bumps);
        }
    }
}
