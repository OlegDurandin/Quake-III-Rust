//! The passes on a headless wgpu device, against known inputs. Skipped
//! silently without an adapter. Every test fails on a validation error
//! (an error scope around the work, and a panicking uncaptured-error
//! handler).

use super::ssao::tests::gl_projection;
use super::*;
use std::sync::Arc;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    device.on_uncaptured_error(Arc::new(|e| panic!("wgpu: {e}")));
    Some(Gpu { device, queue })
}

impl Gpu {
    /// Runs `f` on an encoder, submits and waits; panics on a validation
    /// error.
    fn run(&self, f: impl FnOnce(&mut wgpu::CommandEncoder)) {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        f(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        if let Some(e) = pollster::block_on(scope.pop()) {
            panic!("validation: {e}");
        }
    }

    fn texture(&self, w: u32, h: u32, format: wgpu::TextureFormat) -> (wgpu::Texture, wgpu::TextureView) {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        target(&self.device, "test", (w, h), format, usage)
    }

    /// A scene texture holding `rgb` (row-major, top row first), alpha 1.
    fn scene(&self, w: u32, h: u32, rgb: &[[f32; 3]]) -> (wgpu::Texture, wgpu::TextureView) {
        let (tex, view) = self.texture(w, h, SCENE_FORMAT);
        let data: Vec<u16> = rgb.iter().flat_map(|c| [f16(c[0]), f16(c[1]), f16(c[2]), f16(1.0)]).collect();
        self.queue.write_texture(
            tex.as_image_copy(),
            bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(h) },
            tex.size(),
        );
        (tex, view)
    }

    /// A `Depth32Float` texture holding `depth`, drawn by a pass writing
    /// `frag_depth` (depth textures can't be copied into).
    fn depth(&self, w: u32, h: u32, depth: &[f32]) -> (wgpu::Texture, wgpu::TextureView) {
        let (src, src_view) = self.texture(w, h, wgpu::TextureFormat::R32Float);
        self.queue.write_texture(
            src.as_image_copy(),
            bytemuck::cast_slice(depth),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            src.size(),
        );
        let (tex, view) = self.texture(w, h, wgpu::TextureFormat::Depth32Float);
        let d = &self.device;
        let module = module(
            d,
            "test depth",
            "@group(0) @binding(0) var src: texture_2d<f32>;
			@fragment fn fs_main(in: VsOut) -> @builtin(frag_depth) f32 { return textureLoad(src, vec2<i32>(in.pos.xy), 0).r; }",
        );
        let (bgl, layout) = layout(d, "test depth", &[texture_entry(0, wgpu::TextureSampleType::Float { filterable: false })]);
        let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("test depth"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &[] }),
            multiview_mask: None,
            cache: None,
        });
        let bg = bind_group(d, "test depth", &bgl, &[wgpu::BindingResource::TextureView(&src_view)]);
        self.run(|e| {
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test depth"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        });
        (tex, view)
    }

    /// The texels of `tex` as raw bytes, `bpp` bytes each, rows packed.
    fn read(&self, tex: &wgpu::Texture, bpp: u32) -> Vec<u8> {
        let size = tex.size();
        let row = (size.width * bpp).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test readback"),
            size: (row * size.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.run(|e| {
            e.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(size.height) },
                },
                size,
            )
        });
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap();
        let mut out = Vec::new();
        for y in 0..size.height {
            let start = (y * row) as usize;
            out.extend_from_slice(&data[start..start + (size.width * bpp) as usize]);
        }
        out
    }

    /// The RGB of an `Rgba16Float` texture.
    fn read_f16(&self, tex: &wgpu::Texture) -> Vec<[f32; 3]> {
        let bytes = self.read(tex, 8);
        bytes.chunks(8).map(|c| std::array::from_fn(|i| f32_of(u16::from_le_bytes([c[2 * i], c[2 * i + 1]])))).collect()
    }

    /// The RGB of an 8-bit RGBA texture.
    fn read_u8(&self, tex: &wgpu::Texture) -> Vec<[u8; 3]> {
        self.read(tex, 4).chunks(4).map(|c| [c[0], c[1], c[2]]).collect()
    }
}

/// `x` as an IEEE half, rounded to nearest (normal range; tiny values
/// flush to zero).
fn f16(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    let mant = b & 0x7f_ffff;
    let mut h = ((exp as u32) << 10) | (mant >> 13);
    if mant & 0x1fff > 0x1000 || (mant & 0x1fff == 0x1000 && h & 1 == 1) {
        h += 1;
    }
    sign | h as u16
}

fn f32_of(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let mant = (h & 0x3ff) as f32;
    sign * match exp {
        0 => mant * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + mant / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[test]
fn half_floats_round_trip() {
    for x in [0.0, 0.25, 0.5, 1.0, 1.5, 8.0, 100.0, 0.001] {
        assert!((f32_of(f16(x)) - x).abs() <= x * 1e-3, "{x}");
    }
}

/// Presents a `w` x `h` scene of `rgb` into a new `format` target.
fn present(g: &Gpu, w: u32, h: u32, rgb: &[[f32; 3]], format: wgpu::TextureFormat, s: &PostSettings) -> wgpu::Texture {
    let (_scene_tex, scene) = g.scene(w, h, rgb);
    let (out, out_view) = g.texture(w, h, format);
    let mut chain = PostChain::new(&g.device, format);
    chain.resize(&g.device, w, h);
    g.run(|e| chain.present(&g.device, e, &scene, &out_view, s));
    out
}

#[test]
fn one_overbright_bit_doubles() {
    let Some(g) = gpu() else { return };
    let s = PostSettings { overbright_bits: 1, gamma: 1.0, ..Default::default() };
    let out = present(&g, 4, 4, &[[0.25; 3]; 16], wgpu::TextureFormat::Rgba16Float, &s);
    for c in g.read_f16(&out) {
        assert!(c.iter().all(|v| (v - 0.5).abs() < 1e-3), "{c:?}");
    }
    // an sRGB output stores the same bytes as a plain one
    for format in [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb] {
        let out = present(&g, 4, 4, &[[0.25; 3]; 16], format, &s);
        for c in g.read_u8(&out) {
            assert!(c.iter().all(|&v| v == 127 || v == 128), "{format:?} {c:?}");
        }
    }
}

#[test]
fn tonemap_is_the_identity_below_the_knee_and_monotone_above() {
    let Some(g) = gpu() else { return };
    let ramp: Vec<[f32; 3]> = (0..256).map(|i| [i as f32 / 64.0; 3]).collect();
    let plain = PostSettings { overbright_bits: 1, gamma: 1.3, ..Default::default() };
    let soft = PostSettings { tonemap: true, ..plain };
    let a = g.read_f16(&present(&g, 256, 1, &ramp, wgpu::TextureFormat::Rgba16Float, &plain));
    let b = g.read_f16(&present(&g, 256, 1, &ramp, wgpu::TextureFormat::Rgba16Float, &soft));
    let mut above = 0;
    for i in 0..256 {
        let c = ramp[i][0];
        // the shader against the CPU curve (half-float output)
        assert!((a[i][0] - present_curve(c, &plain)).abs() < 2e-3, "{i}: {} vs {}", a[i][0], present_curve(c, &plain));
        assert!((b[i][0] - present_curve(c, &soft)).abs() < 2e-3, "{i}: {} vs {}", b[i][0], present_curve(c, &soft));
        if a[i][0] < TONEMAP_KNEE - 1e-3 {
            assert!((a[i][0] - b[i][0]).abs() < 1e-3, "{i}: {} vs {}", a[i][0], b[i][0]);
        } else {
            above += 1;
            assert!(b[i][0] <= 1.0 && b[i][0] >= TONEMAP_KNEE - 1e-3, "{i}: {}", b[i][0]);
        }
        if i > 0 {
            assert!(b[i][0] >= b[i - 1][0], "{i}");
        }
    }
    assert!(above > 100);
    // where plain clips, the shoulder still rises
    let first_clip = (0..256).find(|&i| a[i][0] >= 1.0).unwrap();
    assert!(b[first_clip + 10][0] > b[first_clip][0]);
}

/// A view at `vp` of a `w` x `h` scene of `rgb` with `depth`, through
/// [`PostChain::apply_view`]; the scene's RGB after.
#[allow(clippy::too_many_arguments)]
fn apply_view(g: &Gpu, w: u32, h: u32, rgb: &[[f32; 3]], depth: &[f32], vp: [u32; 4], proj: &[f32; 16], s: &PostSettings) -> Vec<[f32; 3]> {
    let (scene_tex, scene) = g.scene(w, h, rgb);
    let (_depth_tex, depth) = g.depth(w, h, depth);
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    chain.resize(&g.device, w, h);
    g.run(|e| chain.apply_view(&g.device, e, &scene, &depth, vp, proj, &ViewInputs::default(), s));
    g.read_f16(&scene_tex)
}

#[test]
fn bloom_leaves_black_black() {
    let Some(g) = gpu() else { return };
    let s = PostSettings { bloom: Some((0.0, 2.0)), ..Default::default() };
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let out = apply_view(&g, 64, 64, &[[0.0; 3]; 64 * 64], &[0.5; 64 * 64], [0, 0, 64, 64], &proj, &s);
    assert!(out.iter().all(|c| *c == [0.0; 3]));
}

/// A bright 2x2 block at the centre of a 64 x 64 view: its glow is mirror
/// symmetric. (A single pixel can't sit at the centre of the even-sized
/// downsampling pyramid, which is symmetric only about the view's
/// centre.) Each block pixel lands in a different quarter-size texel, at
/// 1/16 weight, hence the brightness. The view is inset in a larger
/// scene, which keeps the rest.
#[test]
fn bloom_spreads_a_bright_spot_symmetrically() {
    let Some(g) = gpu() else { return };
    let (w, h, ox, oy) = (80u32, 72u32, 8u32, 4u32);
    let mut rgb = vec![[0.0f32; 3]; (w * h) as usize];
    for (x, y) in [(31, 31), (32, 31), (31, 32), (32, 32)] {
        rgb[((y + oy) * w + x + ox) as usize] = [32.0, 16.0, 8.0];
    }
    let s = PostSettings { bloom: Some((1.0, 1.0)), ..Default::default() };
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let out = apply_view(&g, w, h, &rgb, &vec![0.5; (w * h) as usize], [ox, oy, 64, 64], &proj, &s);
    let at = |x: u32, y: u32| out[((y + oy) * w + x + ox) as usize];
    for y in 0..h {
        for x in 0..w {
            let inside = (ox..ox + 64).contains(&x) && (oy..oy + 64).contains(&y);
            if !inside {
                assert_eq!(out[(y * w + x) as usize], [0.0; 3], "{x} {y} outside the view");
            }
        }
    }
    let peak = at(31, 31)[0];
    assert!(peak > 32.0, "{peak}");
    for y in 0..64 {
        for x in 0..64 {
            let c = at(x, y);
            for m in [at(63 - x, y), at(x, 63 - y), at(y, x)] {
                for i in 0..3 {
                    assert!((c[i] - m[i]).abs() <= 2e-3 * peak, "{x} {y}: {c:?} vs {m:?}");
                }
            }
        }
    }
    // spreads out, fading with distance, hue kept
    let (near, far) = (at(36, 31), at(44, 31));
    assert!(near[0] > far[0] && far[0] > 0.0, "{near:?} {far:?}");
    assert!(near[0] > near[1] && near[1] > near[2], "{near:?}");
}

/// Window depths of a `w` x `h` view of the eye-space surface `z(x)`
/// (a function of eye x along each pixel's ray, solved by `t`), through
/// the remapped projection.
fn depths(w: u32, h: u32, proj: &[f32; 16], hit: impl Fn([f32; 2]) -> [f32; 3]) -> Vec<f32> {
    let r = DepthReconstruction::from_projection(proj).unwrap();
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let ndc = [(x as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
            // the ray through the pixel at eye z = -1
            let dir = [ndc[0] / r.scale[0], ndc[1] / r.scale[1]];
            out.push(r.project(hit(dir)).1);
        }
    }
    out
}

#[test]
fn ssao_leaves_a_facing_plane_and_the_sky_alone() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 96u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let mut d = depths(w, h, &proj, |[dx, dy]| [100.0 * dx, 100.0 * dy, -100.0]);
    // sky on top
    d[..(16 * w) as usize].fill(1.0);
    let s = PostSettings { ssao: Some(SsaoSettings { radius: 16.0, intensity: 1.0, show: false }), ..Default::default() };
    let out = apply_view(&g, w, h, &vec![[0.5; 3]; (w * h) as usize], &d, [0, 0, w, h], &proj, &s);
    for (i, c) in out.iter().enumerate() {
        assert!(c.iter().all(|v| (v - 0.5).abs() < 2e-3), "{} {}: {c:?}", i as u32 % w, i as u32 / w);
    }
}

#[test]
fn ssao_darkens_an_inner_corner() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 96u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    // two walls at 45 degrees meeting 100 units ahead: z = -100 + |x|
    let d = depths(w, h, &proj, |[dx, dy]| {
        let t = 100.0 / (1.0 + dx.abs());
        [t * dx, t * dy, -t]
    });
    let s = PostSettings { ssao: Some(SsaoSettings { radius: 16.0, intensity: 1.0, show: false }), ..Default::default() };
    let out = apply_view(&g, w, h, &vec![[0.5; 3]; (w * h) as usize], &d, [0, 0, w, h], &proj, &s);
    let column = |x: u32| (0..h).map(|y| out[(y * w + x) as usize][0]).sum::<f32>() / h as f32;
    let (crease, side) = ((column(63) + column(64)) / 2.0, column(8));
    assert!(crease < 0.45, "crease {crease}");
    assert!(side > 0.49, "side {side}");
    // darkest at the crease
    assert!(column(56) > crease && column(72) > crease);
}

/// A floor 32 units below the eye up to a red wall 200 ahead, the floor
/// dark and reflective (`mask`); the scene's RGB after the reflections.
fn reflect_floor(g: &Gpu, w: u32, h: u32, mask: bool, s: &PostSettings) -> (Vec<[f32; 3]>, Vec<bool>) {
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let floor = |[_, dy]: [f32; 2]| dy < 0.0 && 32.0 / -dy < 200.0;
    let d = depths(w, h, &proj, |[dx, dy]| {
        let t = if floor([dx, dy]) { 32.0 / -dy } else { 200.0 };
        [t * dx, t * dy, -t]
    });
    let r = DepthReconstruction::from_projection(&proj).unwrap();
    let is_floor: Vec<bool> = (0..w * h)
        .map(|i| {
            let ndc = [((i % w) as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - ((i / w) as f32 + 0.5) / h as f32 * 2.0];
            floor([ndc[0] / r.scale[0], ndc[1] / r.scale[1]])
        })
        .collect();
    let rgb: Vec<[f32; 3]> = is_floor.iter().map(|&f| if f { [0.1; 3] } else { [1.0, 0.0, 0.0] }).collect();
    let (scene_tex, scene) = g.scene(w, h, &rgb);
    let (_depth_tex, depth) = g.depth(w, h, &d);
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    let m = chain.ssr_mask(&g.device, w, h).texture().clone();
    let level = (crate::reflect::ENV_REFLECT * 255.0) as u8;
    let bytes: Vec<u8> = is_floor.iter().map(|&f| if f { level } else { 0 }).collect();
    g.queue.write_texture(
        m.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
        m.size(),
    );
    g.run(|e| chain.apply_view(&g.device, e, &scene, &depth, [0, 0, w, h], &proj, &ViewInputs { reflections: mask, sun: None, probes: None, view: crate::frame::IDENTITY }, s));
    (g.read_f16(&scene_tex), is_floor)
}

#[test]
fn ssr_reflects_the_wall_in_the_floor() {
    let Some(g) = gpu() else { return };
    // 256 wide: rows are multiples of 256 bytes for the mask's copy
    let (w, h) = (256u32, 96u32);
    let s = PostSettings { ssr: Some(SsrSettings { show: false }), ..Default::default() };
    let (out, is_floor) = reflect_floor(&g, w, h, true, &s);
    let mut red = 0;
    for (i, c) in out.iter().enumerate() {
        if !is_floor[i] {
            // the wall is no reflector
            assert!((c[0] - 1.0).abs() < 2e-3 && c[1].abs() < 2e-3, "{} {}: {c:?}", i as u32 % w, i as u32 / w);
            continue;
        }
        // the floor only ever mixes in the wall: never brighter than red,
        // grey channels never above the floor's
        assert!(c[1] <= 0.1 + 2e-3 && c[2] <= 0.1 + 2e-3 && c[0] <= 1.0 + 2e-3, "{c:?}");
        if c[0] > c[1] + 0.05 {
            red += 1;
        }
    }
    // the floor in front of the wall shows it
    let floor = is_floor.iter().filter(|&&f| f).count();
    assert!(red > floor / 4, "{red} of {floor}");
    // the column's floor row nearest the wall reflects most
    let x = w / 2;
    let rows: Vec<u32> = (0..h).filter(|&y| is_floor[(y * w + x) as usize]).collect();
    let (top, bottom) = (out[(rows[0] * w + x) as usize], out[(rows[rows.len() - 1] * w + x) as usize]);
    assert!(top[0] > bottom[0], "{top:?} {bottom:?}");
    // with no reflectors recorded, nothing changes
    let (out, _) = reflect_floor(&g, w, h, false, &s);
    let grey = f32_of(f16(0.1));
    assert!(out.iter().zip(&is_floor).all(|(c, &f)| *c == if f { [grey; 3] } else { [1.0, 0.0, 0.0] }));
}

/// A wall 500 units ahead, the sun map shadowing every point left of the
/// eye (eye x < 0) and lighting the others: the air in front lights up on
/// the right half alone.
#[test]
fn volumetric_light_follows_the_sun_map() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 96u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let d = depths(w, h, &proj, |[dx, dy]| [500.0 * dx, 500.0 * dy, -500.0]);
    let (scene_tex, scene) = g.scene(w, h, &vec![[0.1; 3]; (w * h) as usize]);
    let (_depth_tex, depth) = g.depth(w, h, &d);
    // the map: depth 0 (an occluder nearest the sun) on its left half
    let (sm, smw) = (64u32, 64usize);
    let map_depths: Vec<f32> = (0..smw * smw).map(|i| if i % smw < smw / 2 { 0.0 } else { 1.0 }).collect();
    let (_map_tex, map) = g.depth(sm, sm, &map_depths);
    // eye x / 1000 to the map's x, the map's middle depth everywhere
    let mut m = [0.0f32; 16];
    m[0] = 1.0 / 1000.0;
    m[14] = 0.5;
    m[15] = 1.0;
    let sun = volumetric::SunShafts { map: &map, eye_to_light: m, sun_eye: [0.0, 0.0, -1.0], depth_scale: 1e-4, color: [1.0; 3] };
    let s = PostSettings { volumetric: Some(VolumetricSettings { intensity: 1.0, show: false }), ..Default::default() };
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    chain.resize(&g.device, w, h);
    g.run(|e| chain.apply_view(&g.device, e, &scene, &depth, [0, 0, w, h], &proj, &ViewInputs { reflections: false, sun: Some(sun), probes: None, view: crate::frame::IDENTITY }, &s));
    let out = g.read_f16(&scene_tex);
    let at = |x: u32, y: u32| out[(y * w + x) as usize];
    for y in [10, 48, 85] {
        // right: 500 units of lit air towards the sun
        let lit = at(108, y)[0] - 0.1;
        let r = DepthReconstruction::from_projection(&proj).unwrap();
        let ndc = [(108.5 / w as f32) * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
        let dir = [ndc[0] / r.scale[0], ndc[1] / r.scale[1], -1.0];
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + 1.0).sqrt();
        let expect = volumetric::phase(1.0 / len, volumetric::ANISOTROPY) * (1.0 - (-volumetric::DENSITY * 500.0 * len).exp());
        // left: in the occluder's shadow but for its first steps (the eye
        // is on the shadow's edge)
        let dark = at(20, y)[0] - 0.1;
        assert!((-2e-3..0.1 * expect).contains(&dark), "{dark} vs {expect}");
        assert!(lit > 0.5 * expect && lit < 1.5 * expect, "{lit} vs {expect}");
        // grey: the sun's colour
        assert!((at(108, y)[0] - at(108, y)[2]).abs() < 2e-3);
    }
}

#[test]
fn ssao_skips_non_perspective_views() {
    let Some(g) = gpu() else { return };
    let mut ortho = [0.0f32; 16];
    ortho[0] = 1.0;
    ortho[5] = 1.0;
    ortho[10] = -0.5;
    ortho[14] = 0.5;
    ortho[15] = 1.0;
    let s = PostSettings { ssao: Some(SsaoSettings { radius: 16.0, intensity: 1.0, show: true }), ..Default::default() };
    let out = apply_view(&g, 16, 16, &[[0.5; 3]; 256], &[0.5; 256], [0, 0, 16, 16], &ortho, &s);
    assert!(out.iter().all(|c| *c == [0.5; 3]));
}

/// Gamma-space bytes straight through: no overbright, gamma 1.
fn plain() -> PostSettings {
    PostSettings::default()
}

#[test]
fn fxaa_leaves_a_flat_image_alone() {
    let Some(g) = gpu() else { return };
    let rgb = vec![[0.4, 0.5, 0.6]; 32 * 32];
    let off = g.read_u8(&present(&g, 32, 32, &rgb, wgpu::TextureFormat::Rgba8Unorm, &plain()));
    let on = g.read_u8(&present(&g, 32, 32, &rgb, wgpu::TextureFormat::Rgba8Unorm, &PostSettings { fxaa: true, ..plain() }));
    assert_eq!(off, on);
}

#[test]
fn fxaa_softens_a_hard_diagonal_edge() {
    let Some(g) = gpu() else { return };
    let (w, h) = (64u32, 64u32);
    // a shallow staircase: white below y = x / 3 + 10
    let rgb: Vec<[f32; 3]> = (0..w * h).map(|i| if (i / w) as f32 > (i % w) as f32 / 3.0 + 10.0 { [1.0; 3] } else { [0.0; 3] }).collect();
    let off = g.read_u8(&present(&g, w, h, &rgb, wgpu::TextureFormat::Rgba8Unorm, &plain()));
    let on = g.read_u8(&present(&g, w, h, &rgb, wgpu::TextureFormat::Rgba8Unorm, &PostSettings { fxaa: true, ..plain() }));
    assert!(off.iter().all(|c| c[0] == 0 || c[0] == 255));
    let blended = on.iter().filter(|c| c[0] > 16 && c[0] < 239).count();
    assert!(blended >= 40, "{blended} blended pixels");
    // away from the edge nothing changes
    for y in 0..h {
        for x in 0..w {
            let edge = x as f32 / 3.0 + 10.0;
            if (y as f32 - edge).abs() > 3.0 {
                assert_eq!(on[(y * w + x) as usize], off[(y * w + x) as usize], "{x} {y}");
            }
        }
    }
}

/// A deterministic textured image in 0..1.
fn noise(w: u32, h: u32) -> Vec<[f32; 3]> {
    let mut s = 0x1234_5678u32;
    (0..w * h)
        .map(|_| {
            std::array::from_fn(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s >> 8) as f32 / (1 << 24) as f32
            })
        })
        .collect()
}

#[test]
fn sharpen_at_zero_is_the_identity() {
    let Some(g) = gpu() else { return };
    let (w, h) = (32u32, 32u32);
    let rgb = noise(w, h);
    let reference = g.read_u8(&present(&g, w, h, &rgb, wgpu::TextureFormat::Rgba8Unorm, &plain()));
    // the sharpen pass itself, forced on at strength 0 and 1
    let (_scene_tex, scene) = g.scene(w, h, &rgb);
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    chain.resize(&g.device, w, h);
    chain.resize_inter(&g.device, (w, h));
    let sharpened = |strength: f32| {
        let (out, out_view) = g.texture(w, h, wgpu::TextureFormat::Rgba8Unorm);
        let (_, i0) = &chain.inter.as_ref().unwrap()[0];
        g.run(|e| {
            chain.present.apply(&g.device, e, &chain.sampler, &scene, Dest::Inter(i0), &plain());
            chain.sharpen.apply(&g.device, e, i0, &out_view, strength, 1.0);
        });
        g.read_u8(&out)
    };
    assert_eq!(sharpened(0.0), reference);
    let strong = sharpened(1.0);
    let changed = strong.iter().zip(&reference).filter(|(a, b)| a != b).count();
    assert!(changed > (w * h / 2) as usize, "{changed}");
    // and through present()
    let full = g.read_u8(&present(&g, w, h, &rgb, wgpu::TextureFormat::Rgba8Unorm, &PostSettings { sharpen: 1.0, ..plain() }));
    assert_eq!(full, strong);
}

/// `r_supersample 2`: a scene twice the output's size comes out as the
/// average of each 2x2 block, and FXAA and sharpening run at the output's
/// size.
#[test]
fn a_double_size_scene_is_averaged_down() {
    let Some(g) = gpu() else { return };
    let (w, h) = (8u32, 6u32);
    let rgb = noise(2 * w, 2 * h);
    let (_scene_tex, scene) = g.scene(2 * w, 2 * h, &rgb);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut chain = PostChain::new(&g.device, format);
    chain.resize(&g.device, 2 * w, 2 * h);
    let (out, out_view) = g.texture(w, h, format);
    g.run(|e| chain.present(&g.device, e, &scene, &out_view, &plain()));
    for (i, c) in g.read_u8(&out).into_iter().enumerate() {
        let (x, y) = (2 * (i as u32 % w), 2 * (i as u32 / w));
        for (k, &v) in c.iter().enumerate() {
            // the scene holds half floats
            let block = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].map(|(sx, sy)| f32_of(f16(rgb[(sy * 2 * w + sx) as usize][k])));
            let want = block.iter().sum::<f32>() / 4.0 * 255.0;
            assert!((v as f32 - want).abs() <= 1.0, "{i} {k}: {v} vs {want}");
        }
    }
    // the present chain's intermediates follow the output
    let (_out2, out_view2) = g.texture(w, h, format);
    g.run(|e| chain.present(&g.device, e, &scene, &out_view2, &PostSettings { fxaa: true, sharpen: 0.5, ..plain() }));
    assert_eq!(chain.inter_size, (w, h));
}

#[test]
fn neutral_grading_is_the_identity_and_zero_saturation_is_grey() {
    let Some(g) = gpu() else { return };
    let rgb = noise(16, 16);
    let reference = g.read_u8(&present(&g, 16, 16, &rgb, wgpu::TextureFormat::Rgba8Unorm, &plain()));
    for (c, v) in reference.iter().zip(&rgb) {
        for i in 0..3 {
            assert!((c[i] as f32 - v[i] * 255.0).abs() <= 1.0, "{c:?} {v:?}");
        }
    }
    let grey = g.read_u8(&present(&g, 16, 16, &rgb, wgpu::TextureFormat::Rgba8Unorm, &PostSettings { saturation: 0.0, ..plain() }));
    assert!(grey.iter().all(|c| c[0] == c[1] && c[1] == c[2]));
    let flat = g.read_u8(&present(&g, 16, 16, &rgb, wgpu::TextureFormat::Rgba8Unorm, &PostSettings { contrast: 0.0, ..plain() }));
    assert!(flat.iter().all(|c| c.iter().all(|&v| v == 127 || v == 128)));
}

#[test]
fn all_passes_together_validate() {
    let Some(g) = gpu() else { return };
    let (w, h) = (96u32, 64u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.02));
    let d = depths(w, h, &proj, |[dx, dy]| {
        let t = 100.0 / (1.0 + dx.abs());
        [t * dx, t * dy, -t]
    });
    let (_scene_tex, scene) = g.scene(w, h, &noise(w, h));
    let (_depth_tex, depth) = g.depth(w, h, &d);
    let s = PostSettings {
        overbright_bits: 1,
        gamma: 1.4,
        tonemap: true,
        bloom: Some((0.5, 0.5)),
        ssao: Some(SsaoSettings { radius: 12.0, intensity: 1.5, show: false }),
        ssr: Some(SsrSettings { show: false }),
        volumetric: Some(VolumetricSettings { intensity: 1.0, show: false }),
        taa: true,
        camera: CameraSettings { dof: 1.0, motion_blur: 1.0, vignette: 0.3, grain: 0.05, chromatic: 2.0 },
        fxaa: true,
        sharpen: 0.5,
        saturation: 1.2,
        contrast: 1.1,
        hdr_peak: 4.0,
    };
    // Rgba16Float: the r_hdr surface (and its half-float intermediates)
    for format in [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Rgba16Float] {
        let (_out, out_view) = g.texture(w, h, format);
        let mut chain = PostChain::new(&g.device, format);
        chain.resize(&g.device, w, h);
        g.run(|e| {
            chain.apply_view(&g.device, e, &scene, &depth, [4, 4, 80, 56], &proj, &ViewInputs::default(), &s);
            chain.apply_camera(&g.device, e, &scene, &depth, [4, 4, 80, 56], &proj, (&taa::tests::view_at([0.0; 3], 0), 0), &s);
            chain.apply_camera(&g.device, e, &scene, &depth, [4, 4, 80, 56], &proj, (&taa::tests::view_at([4.0, 2.0, 0.0], 1), 16), &s);
            chain.present(&g.device, e, &scene, &out_view, &s);
            // a second view in the same encoder, and the shown occlusion
            let shown = PostSettings { ssao: Some(SsaoSettings { show: true, ..s.ssao.unwrap() }), ..s };
            chain.apply_view(&g.device, e, &scene, &depth, [0, 0, w, h], &proj, &ViewInputs::default(), &shown);
            chain.present(&g.device, e, &scene, &out_view, &PostSettings { fxaa: false, ..s });
            chain.present(&g.device, e, &scene, &out_view, &PostSettings { sharpen: 0.0, ..s });
        });
    }
}

/// Cost per frame at 1600 x 1200 (`cargo test -p q3-renderer-wgpu
/// --release -- --ignored --nocapture bench`): a batch of frames in one
/// submit, timed while recording, in `finish` + `submit` (wgpu's CPU side)
/// and waiting for the GPU. The view passes work in place, so each of their
/// frames first restores the scene by a copy (else bloom feeds on itself
/// into inf and NaN, which are slow). Metal's stage-boundary timestamps
/// were tried and over-count on Apple GPUs (passes overlap), so this uses
/// wall time.
#[test]
#[ignore]
fn bench_passes_at_1600x1200() {
    let Some(g) = gpu() else { return };
    let (w, h) = (1600u32, 1200u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let d = depths(w, h, &proj, |[dx, dy]| {
        let t = 100.0 / (1.0 + dx.abs());
        [t * dx, t * dy, -t]
    });
    let (pristine, _) = g.scene(w, h, &noise(w, h));
    let (scene_tex, scene) = g.texture(w, h, SCENE_FORMAT);
    let (_depth_tex, depth) = g.depth(w, h, &d);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let (_out, out_view) = g.texture(w, h, format);
    let mut chain = PostChain::new(&g.device, format);
    chain.resize(&g.device, w, h);
    let base = PostSettings { overbright_bits: 1, ..Default::default() };
    let ao = Some(SsaoSettings { radius: 16.0, intensity: 1.0, show: false });
    let cases: [(&str, bool, PostSettings); 5] = [
        ("present + fxaa + sharpen", false, PostSettings { tonemap: true, fxaa: true, sharpen: 0.5, saturation: 1.1, ..base }),
        ("present alone", false, PostSettings { tonemap: true, ..base }),
        ("scene copy (view baseline)", true, base),
        ("ssao", true, PostSettings { ssao: ao, ..base }),
        ("bloom", true, PostSettings { bloom: Some((0.5, 0.5)), ..base }),
    ];
    const FRAMES: u32 = 20;
    for (name, view, s) in cases {
        // milliseconds per frame recording, in finish + submit, waiting
        let mut frames = |n: u32| -> [f64; 3] {
            let t0 = std::time::Instant::now();
            let mut e = g.device.create_command_encoder(&Default::default());
            for _ in 0..n {
                if view {
                    e.copy_texture_to_texture(pristine.as_image_copy(), scene_tex.as_image_copy(), scene_tex.size());
                    chain.apply_view(&g.device, &mut e, &scene, &depth, [0, 0, w, h], &proj, &ViewInputs { reflections: true, sun: None, probes: None, view: crate::frame::IDENTITY }, &s);
                } else {
                    chain.present(&g.device, &mut e, &scene, &out_view, &s);
                }
            }
            let t1 = std::time::Instant::now();
            g.queue.submit([e.finish()]);
            let t2 = std::time::Instant::now();
            g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let t3 = std::time::Instant::now();
            [t1 - t0, t2 - t1, t3 - t2].map(|d| d.as_secs_f64() * 1000.0 / n as f64)
        };
        frames(2);
        let [record, submit, wait] = frames(FRAMES);
        println!("{name}: per frame {record:.3} ms recording, {submit:.3} ms finish + submit, {wait:.3} ms waiting for the GPU");
    }
}

/// Runs `frames` frames of TAA on a `w` x `h` view: frame `i` shows
/// `rgb(i)` at `depth(i)` from camera `view(i)`. The scene of the last.
fn taa_frames(
    g: &Gpu,
    w: u32,
    h: u32,
    frames: u64,
    rgb: impl Fn(u64) -> Vec<[f32; 3]>,
    depth: impl Fn(u64) -> Vec<f32>,
    view: impl Fn(u64) -> TaaView,
) -> Vec<[f32; 3]> {
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    chain.resize(&g.device, w, h);
    let mut out = Vec::new();
    for i in 0..frames {
        let (scene_tex, scene) = g.scene(w, h, &rgb(i));
        let (_depth_tex, d) = g.depth(w, h, &depth(i));
        g.run(|e| chain.apply_taa(&g.device, e, &scene, &d, [0, 0, w, h], &view(i), None));
        out = g.read_f16(&scene_tex);
    }
    out
}

/// A hard slanted edge drawn with 16 jittered frames converges to the
/// 4x4 supersampled box average of the same edge, far closer than the
/// aliased frame is.
#[test]
fn taa_converges_to_the_supersampled_edge() {
    let Some(g) = gpu() else { return };
    let (w, h) = (48u32, 32u32);
    // white below the line y = 0.37 x + 9.3 (pixel units, y down)
    let edge = |x: f32, y: f32| if y > 0.37 * x + 9.3 { 1.0 } else { 0.0 };
    // a pixel's centre sees the content moved by the jitter
    let frame = |i: u64| -> Vec<[f32; 3]> {
        let [jx, jy] = taa::jitter(i);
        (0..w * h).map(|k| [edge((k % w) as f32 + 0.5 - jx, (k / w) as f32 + 0.5 - jy); 3]).collect()
    };
    let reference: Vec<f32> = (0..w * h)
        .map(|k| {
            let (x, y) = ((k % w) as f32, (k / w) as f32);
            (0..16).map(|s| edge(x + (s % 4) as f32 / 4.0 + 0.125, y + (s / 4) as f32 / 4.0 + 0.125)).sum::<f32>() / 16.0
        })
        .collect();
    let edge_px: Vec<usize> = (0..reference.len()).filter(|&k| reference[k] > 0.0 && reference[k] < 1.0).collect();
    assert!(edge_px.len() > 40);
    let err = |img: &[[f32; 3]]| edge_px.iter().map(|&k| (img[k][0] - reference[k]).abs()).sum::<f32>() / edge_px.len() as f32;
    let aliased: Vec<[f32; 3]> = (0..w * h).map(|k| [edge((k % w) as f32 + 0.5, (k / w) as f32 + 0.5); 3]).collect();
    let out = taa_frames(&g, w, h, JITTER, frame, |_| vec![0.5; (w * h) as usize], |i| taa::tests::view_at([0.0; 3], i));
    let (e_taa, e_aliased) = (err(&out), err(&aliased));
    println!("edge error: taa {e_taa:.4}, aliased {e_aliased:.4}");
    assert!(e_taa < 0.08, "{e_taa}");
    assert!(e_taa < e_aliased / 3.0, "{e_taa} vs {e_aliased}");
    // over the whole view too, and nothing far from the edge changes
    let all = out.iter().zip(&reference).map(|(c, r)| (c[0] - r).abs()).sum::<f32>() / reference.len() as f32;
    assert!(all < 0.02, "{all}");
    for (k, c) in out.iter().enumerate() {
        if reference[k] == 0.0 || reference[k] == 1.0 {
            let (x, y) = ((k as u32 % w) as f32 + 0.5, (k as u32 / w) as f32 + 0.5);
            if (y - (0.37 * x + 9.3)).abs() > 2.5 {
                assert!((c[0] - reference[k]).abs() < 1e-3, "{k}: {c:?}");
            }
        }
    }
}

const JITTER: u64 = taa::JITTER_SAMPLES as u64;

/// A flat image stays flat (and HDR values survive the highlight squeeze).
#[test]
fn taa_leaves_a_flat_image_alone() {
    let Some(g) = gpu() else { return };
    let (w, h) = (16u32, 16u32);
    for c in [[0.4, 0.5, 0.6], [3.0, 1.5, 0.25]] {
        let out = taa_frames(&g, w, h, 20, |_| vec![c; (w * h) as usize], |_| vec![0.5; (w * h) as usize], |i| taa::tests::view_at([0.0; 3], i));
        for v in out {
            for k in 0..3 {
                assert!((v[k] - c[k]).abs() <= 2e-3 * c[k].max(1.0), "{v:?} vs {c:?}");
            }
        }
    }
}

/// The weapon (depth below 0.3) takes no history; a camera cut and a
/// frame without the view reset it: the current frame alone comes out.
#[test]
fn taa_rejects_the_weapon_and_resets_on_cuts() {
    let Some(g) = gpu() else { return };
    let (w, h) = (16u32, 16u32);
    let n = (w * h) as usize;
    let colour = |i: u64| if i < 6 { [0.2, 0.2, 0.2] } else { [0.9, 0.6, 0.3] };
    let flat = |i: u64| vec![colour(i); n];
    let near = |_| vec![0.5; n];
    let only = |out: Vec<[f32; 3]>, c: [f32; 3]| out.iter().all(|v| (0..3).all(|k| (v[k] - c[k]).abs() < 2e-3));
    // a cut: the camera jumps at frame 6
    let jump = |i: u64| taa::tests::view_at([if i < 6 { 0.0 } else { 500.0 }, 0.0, 0.0], i);
    assert!(only(taa_frames(&g, w, h, 7, flat, near, jump), colour(6)));
    // a gap in the frame counter at frame 6
    let gap = |i: u64| taa::tests::view_at([0.0; 3], if i < 6 { i } else { i + 5 });
    assert!(only(taa_frames(&g, w, h, 7, flat, near, gap), colour(6)));
    // without a cut the old colour lingers (clamped to the new
    // neighbourhood, which is flat: it is the new one); a two-tone frame
    // with the weapon in the left half keeps the weapon exact
    let still = |i: u64| taa::tests::view_at([0.0; 3], i);
    let tones = |i: u64| (0..n).map(|k| if (k as u32 % w) < 8 { colour(i) } else { [0.5; 3] }).collect::<Vec<_>>();
    let weapon = |i: u64| (0..n).map(|k| if (k as u32 % w) < 8 && i >= 3 { 0.2 } else { 0.5 }).collect::<Vec<_>>();
    let out = taa_frames(&g, w, h, 7, tones, weapon, still);
    for (k, v) in out.iter().enumerate() {
        if (k as u32 % w) < 8 {
            assert!((0..3).all(|c| (v[c] - colour(6)[c]).abs() < 2e-3), "{k}: {v:?}");
        }
    }
}

/// Runs the camera's effects on frames `views` (camera, game time) of a
/// `w` x `h` view of `rgb` at `depth`; the scene of the last.
fn camera_frames(g: &Gpu, w: u32, h: u32, rgb: &[[f32; 3]], depth: &[f32], views: &[(TaaView, i32)], s: &CameraSettings) -> Vec<[f32; 3]> {
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let s = PostSettings { camera: *s, ..PostSettings::default() };
    let mut chain = PostChain::new(&g.device, wgpu::TextureFormat::Rgba8Unorm);
    chain.resize(&g.device, w, h);
    let (_depth_tex, d) = g.depth(w, h, depth);
    let mut out = Vec::new();
    for (view, time) in views {
        let (scene_tex, scene) = g.scene(w, h, rgb);
        g.run(|e| chain.apply_camera(&g.device, e, &scene, &d, [0, 0, w, h], &proj, (view, *time), &s));
        out = g.read_f16(&scene_tex);
    }
    out
}

/// Vertical stripes two pixels wide, 0.1 and 0.9.
fn stripes(w: u32, h: u32) -> Vec<[f32; 3]> {
    (0..w * h).map(|k| if (k % w) / 2 % 2 == 0 { [0.1; 3] } else { [0.9; 3] }).collect()
}

/// The mean distance from 0.5 of the red channel over pixels `px`: 0.4
/// for sharp stripes, 0 when averaged out.
fn contrast(img: &[[f32; 3]], px: impl Iterator<Item = usize>) -> f32 {
    let v: Vec<f32> = px.map(|k| (img[k][0] - 0.5).abs()).collect();
    v.iter().sum::<f32>() / v.len() as f32
}

/// Depth of field focuses on the view's centre: a near square there stays
/// sharp, the far background around it blurs, the weapon stays sharp.
#[test]
fn dof_keeps_the_focus_sharp_and_blurs_the_rest() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 128u32);
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let mut d = depths(w, h, &proj, |[dx, dy]| {
        let t = if dx.abs() < 0.25 && dy.abs() < 0.25 { 100.0 } else { 1500.0 };
        [t * dx, t * dy, -t]
    });
    // the weapon over the bottom rows
    for k in (w * (h - 8)) as usize..(w * h) as usize {
        d[k] = 0.2;
    }
    let rgb = stripes(w, h);
    let out = camera_frames(&g, w, h, &rgb, &d, &[(taa::tests::view_at([0.0; 3], 0), 0)], &CameraSettings { dof: 4.0, ..Default::default() });
    let at = |x: u32, y: u32| (y * w + x) as usize;
    // the centre (well inside the square) as it was
    for y in 56..72 {
        for x in 56..72 {
            assert!((out[at(x, y)][0] - rgb[at(x, y)][0]).abs() < 2e-3, "{x} {y}: {:?}", out[at(x, y)]);
        }
    }
    let corner = contrast(&out, (8..24).flat_map(|y| (8..24).map(move |x| at(x, y))));
    println!("background contrast {corner}");
    assert!(corner < 0.15, "{corner}");
    let weapon = contrast(&out, (h - 6..h).flat_map(|y| (8..120).map(move |x| at(x, y))));
    assert!(weapon > 0.399, "{weapon}");
}

/// Motion blur smears along the camera's motion: none for a still camera,
/// stripes across the motion averaged out, none over a cut or for the
/// weapon.
#[test]
fn motion_blur_follows_the_camera() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 96u32);
    let n = (w * h) as usize;
    let mut d = vec![0.0; n];
    let proj = gl_to_wgpu_projection(&gl_projection(0.0));
    let wall = depths(w, h, &proj, |[dx, dy]| [200.0 * dx, 200.0 * dy, -200.0]);
    for k in 0..n {
        d[k] = if k >= (w * (h - 8)) as usize { 0.2 } else { wall[k] };
    }
    let rgb = stripes(w, h);
    let s = CameraSettings { motion_blur: 1.0, ..Default::default() };
    let view = |y: f32, frame: u64| taa::tests::view_at([0.0, y, 0.0], frame);
    let rows = |a: u32, b: u32| (a..b).flat_map(move |y| (8..w - 8).map(move |x| (y * w + x) as usize));
    // still: the stripes as they were
    let out = camera_frames(&g, w, h, &rgb, &d, &[(view(0.0, 0), 0), (view(0.0, 1), 16)], &s);
    assert!(contrast(&out, rows(0, h)) > 0.399);
    // a sideways step of 10 units at 200 is about 4 pixels here
    let out = camera_frames(&g, w, h, &rgb, &d, &[(view(0.0, 0), 0), (view(10.0, 1), 16)], &s);
    let moving = contrast(&out, rows(8, h - 16));
    println!("moving contrast {moving}");
    assert!(moving < 0.2, "{moving}");
    assert!(contrast(&out, rows(h - 6, h)) > 0.399);
    // a cut, a gap in the frames, and no game time passing: no blur
    for views in [[(view(0.0, 0), 0), (view(500.0, 1), 16)], [(view(0.0, 0), 0), (view(10.0, 3), 16)], [(view(0.0, 0), 16), (view(10.0, 1), 16)]] {
        assert!(contrast(&camera_frames(&g, w, h, &rgb, &d, &views, &s), rows(0, h)) > 0.399);
    }
}

/// The vignette darkens the corners and not the centre, the grain keeps
/// the mean, the chromatic aberration parts red and blue at the edges.
#[test]
fn the_lens_darkens_the_corners_and_parts_the_colours() {
    let Some(g) = gpu() else { return };
    let (w, h) = (128u32, 128u32);
    let n = (w * h) as usize;
    let d = vec![0.5; n];
    let view = [(taa::tests::view_at([0.0; 3], 0), 0)];
    let at = |x: u32, y: u32| (y * w + x) as usize;
    let grey = vec![[0.5; 3]; n];
    let out = camera_frames(&g, w, h, &grey, &d, &view, &CameraSettings { vignette: 0.5, ..Default::default() });
    assert!((out[at(64, 64)][0] - 0.5).abs() < 2e-3);
    assert!(out[at(0, 0)][0] < 0.28 && out[at(0, 0)][0] > 0.24, "{:?}", out[at(0, 0)]);
    assert!(out[at(0, 64)][0] < out[at(32, 64)][0]);
    let out = camera_frames(&g, w, h, &grey, &d, &view, &CameraSettings { grain: 0.1, ..Default::default() });
    let mean = out.iter().map(|c| c[0]).sum::<f32>() / n as f32;
    assert!((mean - 0.5).abs() < 0.005, "{mean}");
    assert!(out.iter().all(|c| (c[0] - 0.5).abs() <= 0.051));
    assert!(out.iter().any(|c| (c[0] - 0.5).abs() > 0.03));
    // white from x = 96 on: red reaches out left of the edge, blue stays
    // behind it; at the centre (half a pixel off the axis) nearly nothing
    // parts
    let edge: Vec<[f32; 3]> = (0..n).map(|k| if k as u32 % w >= 96 || (k as u32 % w == 64) { [1.0; 3] } else { [0.0; 3] }).collect();
    let out = camera_frames(&g, w, h, &edge, &d, &view, &CameraSettings { chromatic: 16.0, ..Default::default() });
    let p = out[at(95, 64)];
    assert!(p[0] > 0.2 && p[2] < 0.01 && p[1] < 0.01, "{p:?}");
    let c = out[at(64, 64)];
    assert!((c[0] - 1.0).abs() < 0.03 && (c[2] - 1.0).abs() < 0.03, "{c:?}");
}
