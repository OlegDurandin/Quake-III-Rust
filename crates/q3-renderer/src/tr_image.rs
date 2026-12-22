//! Images, gamma, the fog table and skins. Port of `tr_image.c` (the
//! format loaders are in `tr_image_*`). Group A.
//!
//! Textures are prepared on the CPU by [`prepare_upload32`] (power of two
//! resampling, picmip, mipmaps, light scaling: everything `Upload32` does
//! before `glTexImage2D`), then uploaded by [`TrRenderer::r_create_image`].

use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::strings::{eq_nocase, truncate};
use q3_shared::{MAX_QPATH, MAX_TOKEN_CHARS, com_dprintf, com_printf};

use crate::qfiles::MD3_MAX_SURFACES;
use crate::qgl::*;
use crate::{
    FOG_TABLE_SIZE, Image, ImageIndex, LIGHTMAP_NONE, MAX_DRAWIMAGES, MAX_SKINS, Skin,
    SkinSurface, TrRenderer,
};

/// `FILE_HASH_SIZE` of tr_image.c.
pub const IMAGE_FILE_HASH_SIZE: usize = 1024;

/// `GLHW_3DFX_2D3D` (`glHardwareType_t`).
const GLHW_3DFX_2D3D: i32 = 1;
/// `TC_S3TC` (`textureCompression_t`).
const TC_S3TC: i32 = 1;

/// A decoded image: `width * height` RGBA pixels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawImage {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

/// The statics of tr_image.c.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageModState {
    /// `hashTable`: image indexes per name hash (C chains through
    /// `image_t.next`, newest first: here newest last).
    pub hash_table: Vec<Vec<ImageIndex>>,
    pub gamma_table: [u8; 256],
    /// The hardware gamma ramp: `gamma_table`, or its `r_tonemap` form
    /// (screenshots apply it, so they match the screen).
    pub display_table: [u8; 256],
    pub intensity_table: [u8; 256],
    /// `gl_filter_min`, set by `GL_TextureMode`.
    pub gl_filter_min: u32,
    /// `gl_filter_max`.
    pub gl_filter_max: u32,
    /// ioq3 `maxAnisotropy` when `textureFilterAnisotropic` (0: off).
    pub max_anisotropy: i32,
    /// Our extension: images decoded ahead of the map's shaders
    /// ([`crate::tr_image_prefetch`]), by the name they are asked for.
    pub prefetched: std::collections::HashMap<String, RawImage>,
    /// Their `Upload32` plans for a mipmapped, picmipped image, made on
    /// the same threads (a backend renderer only).
    pub prefetched_plans: std::collections::HashMap<String, UploadPlan>,
}

impl Default for ImageModState {
    fn default() -> Self {
        ImageModState {
            hash_table: vec![Vec::new(); IMAGE_FILE_HASH_SIZE],
            gamma_table: [0; 256],
            display_table: [0; 256],
            intensity_table: [0; 256],
            gl_filter_min: GL_LINEAR_MIPMAP_NEAREST,
            gl_filter_max: GL_LINEAR,
            max_anisotropy: 0,
            prefetched: Default::default(),
            prefetched_plans: Default::default(),
        }
    }
}

/// `generateHashValue` of tr_image.c: case-insensitive, stops at the
/// extension, `\` counts as `/`.
fn generate_hash_value(fname: &str) -> usize {
    let mut hash: i64 = 0;
    for (i, b) in fname.bytes().enumerate() {
        let mut letter = b.to_ascii_lowercase();
        if letter == b'.' {
            break;
        }
        if letter == b'\\' {
            letter = b'/';
        }
        // C `char` is signed
        hash = hash.wrapping_add((letter as i8 as i64) * (i as i64 + 119));
    }
    (hash & (IMAGE_FILE_HASH_SIZE as i64 - 1)) as usize
}

/// `textureMode_t modes[]`.
const MODES: [(&str, u32, u32); 6] = [
    ("GL_NEAREST", GL_NEAREST, GL_NEAREST),
    ("GL_LINEAR", GL_LINEAR, GL_LINEAR),
    ("GL_NEAREST_MIPMAP_NEAREST", GL_NEAREST_MIPMAP_NEAREST, GL_NEAREST),
    ("GL_LINEAR_MIPMAP_NEAREST", GL_LINEAR_MIPMAP_NEAREST, GL_LINEAR),
    ("GL_NEAREST_MIPMAP_LINEAR", GL_NEAREST_MIPMAP_LINEAR, GL_NEAREST),
    ("GL_LINEAR_MIPMAP_LINEAR", GL_LINEAR_MIPMAP_LINEAR, GL_LINEAR),
];

/// The wrap mode handed to GL. ioq3 fix: `GL_CLAMP` is uploaded as
/// `GL_CLAMP_TO_EDGE` (no border colour bleeding into sky box seams and
/// clamped pics); `image_t.wrapClampMode` keeps the C value.
fn gl_wrap_mode(mode: u32) -> u32 {
    if mode == GL_CLAMP { GL_CLAMP_TO_EDGE } else { mode }
}

// ===========================================================================
// CPU-side texture processing (Upload32 and its helpers)
// ===========================================================================

/// Darkens the colour of every mip level of `plan` by the occlusion of
/// its material map (the ORM's red, at the size of level 0), by
/// `strength` (0 none, 1 all of it): the crevices and joints of a
/// texture take less of the light, ambient and direct alike, as the
/// lightmaps mix the two (our extension, stage 5; glTF's occlusion only
/// damps the ambient). Each level takes the occlusion averaged over the
/// texels of level 0 it covers. Nothing without an ORM map, or when all
/// of it is unoccluded.
pub fn apply_occlusion(plan: &mut UploadPlan, strength: f32) {
    let strength = strength.clamp(0.0, 1.0);
    let Some(orm) = plan.material.as_ref().and_then(|m| m.orm.as_deref()) else { return };
    let Some(base) = plan.levels.first() else { return };
    let (mut w, mut h) = (base.width.max(1) as usize, base.height.max(1) as usize);
    if strength <= 0.0 || orm.len() < w * h * 4 || orm.as_chunks::<4>().0.iter().take(w * h).all(|p| p[0] == 255) {
        return;
    }
    // the factor per texel of level 0: 1 - strength * (1 - occlusion)
    let mut ao: Vec<f32> = orm.as_chunks::<4>().0.iter().take(w * h).map(|p| 1.0 - strength * (1.0 - p[0] as f32 / 255.0)).collect();
    for level in &mut plan.levels {
        let (lw, lh) = (level.width.max(1) as usize, level.height.max(1) as usize);
        if (lw, lh) != (w, h) {
            // each texel averages the 2x2 (or 2x1, at a side of 1) block
            // of the level above
            let mut next = vec![0f32; lw * lh];
            for (y, row) in next.chunks_exact_mut(lw).enumerate() {
                for (x, v) in row.iter_mut().enumerate() {
                    let (x0, y0) = ((x * w / lw).min(w - 1), (y * h / lh).min(h - 1));
                    let (x1, y1) = ((x0 + w / lw - 1).min(w - 1), (y0 + h / lh - 1).min(h - 1));
                    *v = (ao[y0 * w + x0] + ao[y0 * w + x1] + ao[y1 * w + x0] + ao[y1 * w + x1]) * 0.25;
                }
            }
            (ao, w, h) = (next, lw, lh);
        }
        for (p, a) in level.data.as_chunks_mut::<4>().0.iter_mut().zip(&ao) {
            for c in &mut p[..3] {
                *c = (*c as f32 * a).round() as u8;
            }
        }
    }
}

/// The material maps resampled to the first mip level of `plan`: a
/// smaller map is enlarged bilinearly ([`magnify_bilinear`]), as the
/// material maps of hires textures are made at the retail size
/// (`tools/upscale`); `ResampleTexture` would leave steps a retail texel
/// wide in the highlights.
fn fit_material(maps: [Option<RawImage>; 2], plan: &UploadPlan) -> Q3Result<Option<Box<MaterialMaps>>> {
    let Some(base) = plan.levels.first() else { return Ok(None) };
    let (w, h) = (base.width.max(1) as usize, base.height.max(1) as usize);
    let fit = |m: Option<RawImage>| -> Q3Result<Option<Vec<u8>>> {
        let Some(m) = m else { return Ok(None) };
        let (mw, mh) = (m.width.max(1) as usize, m.height.max(1) as usize);
        if m.data.len() < mw * mh * 4 {
            return Ok(None);
        }
        if (mw, mh) == (w, h) {
            return Ok(Some(m.data));
        }
        if mw <= w && mh <= h {
            return Ok(Some(magnify_bilinear(&m.data, mw, mh, w, h)));
        }
        resample_texture(&m.data, mw, mh, w, h).map(Some)
    };
    let [n, orm] = maps;
    let (normal, orm) = (fit(n)?, fit(orm)?);
    Ok((normal.is_some() || orm.is_some()).then(|| Box::new(MaterialMaps { width: w as i32, height: h as i32, normal, orm })))
}

/// Our extension: the mean of channel `c` of RGBA bytes, 0..1 (at most
/// 65536 pixels read, evenly spread).
pub fn mean_channel(rgba: &[u8], c: usize) -> f32 {
    let n = rgba.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let step = n.div_ceil(1 << 16);
    let (sum, count) = rgba.as_chunks::<4>().0.iter().step_by(step).fold((0u64, 0u64), |(s, k), p| (s + p[c] as u64, k + 1));
    sum as f32 / (count.max(1) as f32 * 255.0)
}

/// Our extension: the mean colour of an RGBA picture in linear light,
/// each byte decoded with a gamma of 2.2 and weighted by its alpha (at
/// most 65536 pixels read, evenly spread). Black for an empty picture.
pub fn average_linear(pic: &[u8], width: i32, height: i32) -> [f32; 3] {
    static DECODE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let lut = DECODE.get_or_init(|| std::array::from_fn(|b| (b as f32 / 255.0).powf(2.2)));
    let count = (width.max(0) as usize * height.max(0) as usize).min(pic.len() / 4);
    if count == 0 {
        return [0.0; 3];
    }
    let step = count.div_ceil(1 << 16);
    let (mut sum, mut weight) = ([0.0f64; 3], 0.0f64);
    for p in pic[..count * 4].as_chunks::<4>().0.iter().step_by(step) {
        let a = p[3] as f64 / 255.0;
        for c in 0..3 {
            sum[c] += lut[p[c] as usize] as f64 * a;
        }
        weight += a;
    }
    if weight <= 0.0 {
        return [0.0; 3];
    }
    sum.map(|v| (v / weight) as f32)
}

/// RGBA `input` (`inwidth` x `inheight`) enlarged to `outwidth` x
/// `outheight` (each at least as large) by bilinear interpolation between
/// texel centres, clamped at the edges (our extension, for material maps).
/// Separable, in 8-bit fixed point, the rows in bands on every core: a
/// hires map's material maps are enlarged on the loading thread.
pub fn magnify_bilinear(input: &[u8], inwidth: usize, inheight: usize, outwidth: usize, outheight: usize) -> Vec<u8> {
    // the source coordinate of each output column or row: two texels and
    // the weight of the second, out of 256
    let taps = |n_in: usize, n_out: usize| -> Vec<(usize, usize, u32)> {
        (0..n_out)
            .map(|o| {
                let f = ((o as f32 + 0.5) * n_in as f32 / n_out as f32 - 0.5).clamp(0.0, (n_in - 1) as f32);
                let i = f.floor() as usize;
                (i, (i + 1).min(n_in - 1), ((f - i as f32) * 256.0).round() as u32)
            })
            .collect()
    };
    let (xs, ys) = (taps(inwidth, outwidth), taps(inheight, outheight));
    // the source rows widened, times 256
    let mut wide = vec![0u32; inheight * outwidth * 4];
    for (row, src) in wide.chunks_exact_mut(outwidth * 4).zip(input.chunks_exact(inwidth * 4)) {
        for (px, &(x0, x1, fx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
            for (c, v) in px.iter_mut().enumerate() {
                let (a, b) = (src[x0 * 4 + c] as u32, src[x1 * 4 + c] as u32);
                *v = a * (256 - fx) + b * fx;
            }
        }
    }
    let mut out = vec![0u8; outwidth * outheight * 4];
    let line = outwidth * 4;
    let threads = if out.len() < 1 << 18 { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let band = outheight.div_ceil(threads).max(1);
    let (wide, ys) = (&wide, &ys);
    std::thread::scope(|s| {
        for (k, chunk) in out.chunks_mut(band * line).enumerate() {
            s.spawn(move || {
                for (j, row) in chunk.chunks_exact_mut(line).enumerate() {
                    let (y0, y1, fy) = ys[k * band + j];
                    let (r0, r1) = (&wide[y0 * line..][..line], &wide[y1 * line..][..line]);
                    for ((v, &a), &b) in row.iter_mut().zip(r0).zip(r1) {
                        *v = ((a * (256 - fy) + b * fy + 32768) >> 16) as u8;
                    }
                }
            });
        }
    });
    out
}

/// `ResampleTexture`: resamples RGBA `input` to `outwidth * outheight`.
/// Only filtered properly if the new size is at least half the old one.
/// ERR_DROP if `outwidth > 2048`, as in C.
pub fn resample_texture(
    input: &[u8],
    inwidth: usize,
    inheight: usize,
    outwidth: usize,
    outheight: usize,
) -> Q3Result<Vec<u8>> {
    if outwidth > 2048 {
        drop_error!("ResampleTexture: max width");
    }
    let mut out = vec![0u8; outwidth * outheight * 4];
    let fracstep = (inwidth as u32).wrapping_mul(0x10000) / outwidth as u32;
    let mut p1 = vec![0usize; outwidth];
    let mut p2 = vec![0usize; outwidth];
    let mut frac = fracstep >> 2;
    for p in p1.iter_mut() {
        *p = 4 * (frac >> 16) as usize;
        frac = frac.wrapping_add(fracstep);
    }
    frac = 3 * (fracstep >> 2);
    for p in p2.iter_mut() {
        *p = 4 * (frac >> 16) as usize;
        frac = frac.wrapping_add(fracstep);
    }
    for i in 0..outheight {
        // (i+0.25)*inheight/outheight is double math in C
        let r1 = ((i as f64 + 0.25) * inheight as f64 / outheight as f64) as usize;
        let r2 = ((i as f64 + 0.75) * inheight as f64 / outheight as f64) as usize;
        let inrow = &input[inwidth * 4 * r1..];
        let inrow2 = &input[inwidth * 4 * r2..];
        for j in 0..outwidth {
            let o = (i * outwidth + j) * 4;
            for k in 0..4 {
                let s = inrow[p1[j] + k] as u32
                    + inrow[p2[j] + k] as u32
                    + inrow2[p1[j] + k] as u32
                    + inrow2[p2[j] + k] as u32;
                out[o + k] = (s >> 2) as u8;
            }
        }
    }
    Ok(out)
}

/// `R_LightScaleTexture`: brightens the RGB of `data` through the
/// intensity table and (without hardware gamma) the gamma table. With
/// `only_gamma` only the gamma table applies, and only without hardware
/// gamma.
pub fn r_light_scale_texture(
    data: &mut [u8],
    only_gamma: bool,
    device_supports_gamma: bool,
    gamma_table: &[u8; 256],
    intensity_table: &[u8; 256],
) {
    if only_gamma {
        if !device_supports_gamma {
            for p in data.as_chunks_mut::<4>().0 {
                for c in &mut p[..3] {
                    *c = gamma_table[*c as usize];
                }
            }
        }
    } else if device_supports_gamma {
        for p in data.as_chunks_mut::<4>().0 {
            for c in &mut p[..3] {
                *c = intensity_table[*c as usize];
            }
        }
    } else {
        for p in data.as_chunks_mut::<4>().0 {
            for c in &mut p[..3] {
                *c = gamma_table[intensity_table[*c as usize] as usize];
            }
        }
    }
}

/// `R_MipMap2`: quarters the texture in place with a proper 4x4 filter
/// (wrapping at the edges). The first `(w/2) * (h/2)` pixels of `data`
/// are overwritten, as in C.
fn r_mip_map2(data: &mut [u8], in_width: usize, in_height: usize) {
    let out_width = in_width >> 1;
    let out_height = in_height >> 1;
    let mut temp = vec![0u8; out_width * out_height * 4];
    let wmask = in_width.wrapping_sub(1) as isize;
    let hmask = in_height.wrapping_sub(1) as isize;
    const WEIGHTS: [[u32; 4]; 4] = [[1, 2, 2, 1], [2, 4, 4, 2], [2, 4, 4, 2], [1, 2, 2, 1]];
    for i in 0..out_height as isize {
        for j in 0..out_width as isize {
            let outpix = ((i as usize) * out_width + j as usize) * 4;
            for k in 0..4 {
                let mut total = 0u32;
                for (dy, wrow) in WEIGHTS.iter().enumerate() {
                    let y = ((i * 2 - 1 + dy as isize) & hmask) as usize;
                    for (dx, &wt) in wrow.iter().enumerate() {
                        let x = ((j * 2 - 1 + dx as isize) & wmask) as usize;
                        total += wt * data[(y * in_width + x) * 4 + k] as u32;
                    }
                }
                temp[outpix + k] = (total / 36) as u8;
            }
        }
    }
    data[..temp.len()].copy_from_slice(&temp);
}

/// `R_MipMap`: quarters the texture in place (a 2x2 box filter, or
/// [`r_mip_map2`] without `r_simpleMipMaps`).
fn r_mip_map(data: &mut [u8], width: usize, height: usize, simple: bool) {
    if !simple {
        r_mip_map2(data, width, height);
        return;
    }
    if width == 1 && height == 1 {
        return;
    }
    let row = width * 4;
    let (w, h) = (width >> 1, height >> 1);
    let (mut out, mut inp) = (0usize, 0usize);
    if w == 0 || h == 0 {
        // a single row or column: average pairs
        for _ in 0..w + h {
            for k in 0..4 {
                data[out + k] = ((data[inp + k] as u32 + data[inp + 4 + k] as u32) >> 1) as u8;
            }
            out += 4;
            inp += 8;
        }
        return;
    }
    for _ in 0..h {
        for _ in 0..w {
            for k in 0..4 {
                let s = data[inp + k] as u32
                    + data[inp + 4 + k] as u32
                    + data[inp + row + k] as u32
                    + data[inp + row + 4 + k] as u32;
                data[out + k] = (s >> 2) as u8;
            }
            out += 4;
            inp += 8;
        }
        inp += row;
    }
}

/// `R_BlendOverTexture`: blends `blend` over the RGB of `pixel_count`
/// pixels (`r_colorMipLevels`).
fn r_blend_over_texture(data: &mut [u8], pixel_count: usize, blend: [u8; 4]) {
    let inverse_alpha = 255 - blend[3] as u32;
    let premult = [
        blend[0] as u32 * blend[3] as u32,
        blend[1] as u32 * blend[3] as u32,
        blend[2] as u32 * blend[3] as u32,
    ];
    for p in data.as_chunks_mut::<4>().0.iter_mut().take(pixel_count) {
        for c in 0..3 {
            p[c] = ((p[c] as u32 * inverse_alpha + premult[c]) >> 9) as u8;
        }
    }
}

/// `mipBlendColors`.
const MIP_BLEND_COLORS: [[u8; 4]; 16] = [
    [0, 0, 0, 0],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
];

/// The settings `Upload32` reads from cvars and `glConfig`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UploadParams {
    /// `r_roundImagesDown`.
    pub round_images_down: bool,
    /// `r_picmip`.
    pub picmip: i32,
    /// `glConfig.maxTextureSize` (0 = no limit known).
    pub max_texture_size: i32,
    /// `glConfig.textureCompression == TC_S3TC`.
    pub s3tc: bool,
    /// `r_texturebits`.
    pub texture_bits: i32,
    /// `r_simpleMipMaps`.
    pub simple_mip_maps: bool,
    /// `r_colorMipLevels`.
    pub color_mip_levels: bool,
    /// `glConfig.deviceSupportsGamma`.
    pub device_supports_gamma: bool,
}

/// One `glTexImage2D` call of an upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MipLevel {
    pub level: i32,
    pub width: i32,
    pub height: i32,
    /// RGBA, `width * height * 4` bytes.
    pub data: Vec<u8>,
}

/// What `Upload32` hands to GL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadPlan {
    pub internal_format: i32,
    pub upload_width: i32,
    pub upload_height: i32,
    pub levels: Vec<MipLevel>,
    /// Our extension (stage 4): the image's material maps, for a back end
    /// that asks for them ([`crate::Backend::wants_material_maps`]).
    pub material: Option<Box<MaterialMaps>>,
}

/// The material maps of a colour image (our extension, stage 4), RGBA at
/// the size of its first mip level (`levels[0]`), resampled to it if they
/// were another size. Found next to the colour image by name
/// ([`material_map_names`]) or given by a glTF material.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MaterialMaps {
    pub width: i32,
    pub height: i32,
    /// A tangent-space normal map as glTF's (`_n`): x in red along +s,
    /// y in green up the image (against +t), z in blue.
    pub normal: Option<Vec<u8>>,
    /// glTF's occlusion-roughness-metallic (`_orm`): occlusion in red,
    /// roughness in green, metallic in blue.
    pub orm: Option<Vec<u8>>,
}

/// The names of the material maps of colour image `name` (with or without
/// an extension): `<stem>_n.tga` and `<stem>_orm.tga`, which load as
/// `.jpg` or `.png` too ([`TrRenderer::r_load_image`]). The suffixes are
/// ioq3 rend2's `_n` and the ORM texture of glTF.
pub fn material_map_names(name: &str) -> [String; 2] {
    let stem = match name.rfind('.') {
        Some(dot) if !name[dot..].contains('/') => &name[..dot],
        _ => name,
    };
    [format!("{stem}_n.tga"), format!("{stem}_orm.tga")]
}

/// The CPU half of `Upload32`: power of two resampling, picmip, the
/// clamp to `maxTextureSize`, the internal format, light scaling and the
/// mipmap chain. ERR_DROP from [`resample_texture`].
#[allow(clippy::too_many_arguments)]
pub fn prepare_upload32(
    pic: &[u8],
    width: i32,
    height: i32,
    mipmap: bool,
    picmip: bool,
    light_map: bool,
    params: &UploadParams,
    gamma_table: &[u8; 256],
    intensity_table: &[u8; 256],
) -> Q3Result<UploadPlan> {
    let (mut width, mut height) = (width.max(1) as usize, height.max(1) as usize);
    let mut data: Vec<u8> = pic.to_vec();
    data.resize(width * height * 4, 0);

    // convert to exact power of 2 sizes
    let mut scaled_width = width.next_power_of_two();
    let mut scaled_height = height.next_power_of_two();
    if params.round_images_down && scaled_width > width {
        scaled_width >>= 1;
    }
    if params.round_images_down && scaled_height > height {
        scaled_height >>= 1;
    }
    if scaled_width != width || scaled_height != height {
        data = resample_texture(&data, width, height, scaled_width, scaled_height)?;
        width = scaled_width;
        height = scaled_height;
    }

    // optional picmip
    if picmip {
        let shift = params.picmip.clamp(0, 31) as u32;
        scaled_width >>= shift;
        scaled_height >>= shift;
    }
    scaled_width = scaled_width.max(1);
    scaled_height = scaled_height.max(1);

    // clamp to the GL limit, scaling both axes so no half mip resampling
    // is needed
    if params.max_texture_size > 0 {
        let max = params.max_texture_size as usize;
        while scaled_width > max || scaled_height > max {
            scaled_width >>= 1;
            scaled_height >>= 1;
        }
    }

    // is the alpha channel used?
    let internal_format: i32 = if !light_map {
        let samples = if data.as_chunks::<4>().0.iter().any(|p| p[3] != 255) { 4 } else { 3 };
        if samples == 3 {
            if params.s3tc {
                GL_RGB4_S3TC as i32
            } else if params.texture_bits == 16 {
                GL_RGB5 as i32
            } else if params.texture_bits == 32 {
                GL_RGB8 as i32
            } else {
                3
            }
        } else if params.texture_bits == 16 {
            GL_RGBA4 as i32
        } else if params.texture_bits == 32 {
            GL_RGBA8 as i32
        } else {
            4
        }
    } else {
        3
    };

    let mut levels = Vec::new();
    let mut scaled: Vec<u8>;
    if scaled_width == width && scaled_height == height {
        if !mipmap {
            // uploaded as is: no light scale
            levels.push(MipLevel {
                level: 0,
                width: scaled_width as i32,
                height: scaled_height as i32,
                data,
            });
            return Ok(UploadPlan {
                internal_format,
                upload_width: scaled_width as i32,
                upload_height: scaled_height as i32,
                levels,
                material: None,
            });
        }
        scaled = data;
    } else {
        // mip down to the scaled size
        while width > scaled_width || height > scaled_height {
            r_mip_map(&mut data, width, height, params.simple_mip_maps);
            width = (width >> 1).max(1);
            height = (height >> 1).max(1);
        }
        data.truncate(width * height * 4);
        scaled = data;
    }

    r_light_scale_texture(
        &mut scaled,
        !mipmap,
        params.device_supports_gamma,
        gamma_table,
        intensity_table,
    );
    let (upload_width, upload_height) = (scaled_width as i32, scaled_height as i32);
    levels.push(MipLevel {
        level: 0,
        width: upload_width,
        height: upload_height,
        data: scaled[..scaled_width * scaled_height * 4].to_vec(),
    });

    if mipmap {
        let mut miplevel = 0;
        while scaled_width > 1 || scaled_height > 1 {
            r_mip_map(&mut scaled, scaled_width, scaled_height, params.simple_mip_maps);
            scaled_width = (scaled_width >> 1).max(1);
            scaled_height = (scaled_height >> 1).max(1);
            miplevel += 1;
            if params.color_mip_levels {
                r_blend_over_texture(
                    &mut scaled,
                    scaled_width * scaled_height,
                    MIP_BLEND_COLORS[miplevel.min(15)],
                );
            }
            levels.push(MipLevel {
                level: miplevel as i32,
                width: scaled_width as i32,
                height: scaled_height as i32,
                data: scaled[..scaled_width * scaled_height * 4].to_vec(),
            });
        }
    }

    Ok(UploadPlan { internal_format, upload_width, upload_height, levels, material: None })
}

// ===========================================================================
// skins
// ===========================================================================

/// `CommaParse`: the skin files' tokenizer (commas separate tokens).
/// Returns the token and advances `pos`.
fn comma_parse<'a>(data: &'a str, pos: &mut usize) -> &'a str {
    let b = data.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let mut p = *pos;
    let mut c;
    loop {
        // skip whitespace
        loop {
            c = at(p);
            if c > b' ' || c == 0 {
                break;
            }
            p += 1;
        }
        c = at(p);
        if c == b'/' && at(p + 1) == b'/' {
            while at(p) != 0 && at(p) != b'\n' {
                p += 1;
            }
        } else if c == b'/' && at(p + 1) == b'*' {
            while at(p) != 0 && (at(p) != b'*' || at(p + 1) != b'/') {
                p += 1;
            }
            if at(p) != 0 {
                p += 2;
            }
        } else {
            break;
        }
    }
    if c == 0 {
        *pos = p;
        return "";
    }
    if c == b'"' {
        p += 1;
        let start = p;
        while at(p) != b'"' && at(p) != 0 {
            p += 1;
        }
        let tok = &data[start..p];
        if at(p) == b'"' {
            p += 1;
        }
        *pos = p;
        return truncate_bytes(tok, MAX_TOKEN_CHARS - 1);
    }
    let start = p;
    loop {
        p += 1;
        c = at(p);
        if c <= 32 || c == b',' {
            break;
        }
    }
    *pos = p;
    let tok = &data[start..p];
    if tok.len() >= MAX_TOKEN_CHARS { "" } else { tok }
}

/// The longest prefix of `s` of at most `max` bytes (on a char boundary).
fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The `surface, shader` pairs of a .skin file (`RE_RegisterSkin`'s
/// parsing loop): surface names lowercased and limited to `MAX_QPATH`,
/// `tag_` lines skipped. Also returns the number of surfaces found before
/// the `MD3_MAX_SURFACES` limit.
pub fn parse_skin(text: &str) -> (Vec<(String, String)>, usize) {
    let mut out = Vec::new();
    let mut total = 0;
    let mut pos = 0;
    while pos < text.len() {
        let token = comma_parse(text, &mut pos);
        if token.is_empty() {
            break;
        }
        let surf_name = truncate(token, MAX_QPATH - 1).to_ascii_lowercase();
        if text.as_bytes().get(pos) == Some(&b',') {
            pos += 1;
        }
        if token.contains("tag_") {
            continue;
        }
        let shader = comma_parse(text, &mut pos).to_owned();
        if out.len() < MD3_MAX_SURFACES {
            out.push((surf_name, shader));
        }
        total += 1;
    }
    (out, total)
}

// ===========================================================================
// the renderer's image functions
// ===========================================================================

impl TrRenderer {
    /// `GL_TextureMode`: applies `r_textureMode` to all mipmapped images.
    pub fn gl_texture_mode(&mut self, string: &str) {
        let mut i = MODES.iter().position(|m| eq_nocase(m.0, string)).unwrap_or(6);

        // trilinear freaks out the voodoo driver
        if i == 5 && self.gl_config.hardware_type == GLHW_3DFX_2D3D {
            com_printf!("Refusing to set trilinear on a voodoo.\n");
            i = 3;
        }
        if i == 6 {
            com_printf!("bad filter name\n");
            return;
        }
        self.image_mod.gl_filter_min = MODES[i].1;
        self.image_mod.gl_filter_max = MODES[i].2;

        // change all the existing mipmap texture objects
        let Some(gl) = self.gl.clone() else { return };
        for idx in 0..self.tr.images.len() {
            if self.tr.images[idx].mipmap {
                self.gl_bind(idx);
                // SAFETY: the renderer's context is current while it runs.
                unsafe {
                    gl.tex_parameterf(
                        GL_TEXTURE_2D,
                        GL_TEXTURE_MIN_FILTER,
                        self.image_mod.gl_filter_min as f32,
                    );
                    gl.tex_parameterf(
                        GL_TEXTURE_2D,
                        GL_TEXTURE_MAG_FILTER,
                        self.image_mod.gl_filter_max as f32,
                    );
                }
            }
        }
    }

    /// `R_SumOfUsedImages`: texels of the images used this frame.
    pub fn r_sum_of_used_images(&self) -> i32 {
        self.tr
            .images
            .iter()
            .filter(|i| i.frame_used == self.tr.frame_count)
            .map(|i| i.upload_width * i.upload_height)
            .sum()
    }

    /// `R_ImageList_f` (`imagelist`).
    pub fn r_image_list_f(&self) {
        com_printf!("\n      -w-- -h-- -mm- -TMU- -if-- wrap --name-------\n");
        let mut texels = 0;
        for (i, image) in self.tr.images.iter().enumerate() {
            texels += image.upload_width * image.upload_height;
            let mut line = format!(
                "{:4}: {:4} {:4}  {}   {}   ",
                i,
                image.upload_width,
                image.upload_height,
                if image.mipmap { "yes" } else { "no " },
                image.tmu
            );
            let f = image.internal_format;
            line.push_str(match f {
                1 => "I    ",
                2 => "IA   ",
                3 => "RGB  ",
                4 => "RGBA ",
                _ if f == GL_RGBA8 as i32 => "RGBA8",
                _ if f == GL_RGB8 as i32 => "RGB8",
                _ if f == GL_RGB4_S3TC as i32 => "S3TC ",
                _ if f == GL_RGBA4 as i32 => "RGBA4",
                _ if f == GL_RGB5 as i32 => "RGB5 ",
                _ => "???? ",
            });
            match image.wrap_clamp_mode {
                GL_REPEAT => line.push_str("rept "),
                GL_CLAMP => line.push_str("clmp "),
                m => line.push_str(&format!("{m:4} ")),
            }
            com_printf!("{line} {}\n", image.name);
        }
        com_printf!(" ---------\n");
        com_printf!(" {texels} total texels (not including mipmaps)\n");
        com_printf!(" {} total images\n\n", self.tr.images.len());
    }

    /// The `Upload32` settings from the cvars and `glConfig`.
    pub(crate) fn upload_params(&self) -> UploadParams {
        let c = &self.cvars;
        UploadParams {
            round_images_down: c.r_round_images_down.integer() != 0,
            picmip: c.r_picmip.integer(),
            max_texture_size: self.gl_config.max_texture_size,
            s3tc: self.gl_config.texture_compression == TC_S3TC,
            texture_bits: c.r_texturebits.integer(),
            simple_mip_maps: c.r_simple_mip_maps.integer() != 0,
            color_mip_levels: c.r_color_mip_levels.integer() != 0,
            device_supports_gamma: self.gl_config.device_supports_gamma != 0,
        }
    }

    /// `Upload32`: uploads `pic` to the bound texture. Returns
    /// `(internal_format, upload_width, upload_height)`.
    fn upload32(
        &mut self,
        pic: &[u8],
        width: i32,
        height: i32,
        mipmap: bool,
        picmip: bool,
        light_map: bool,
    ) -> Q3Result<(i32, i32, i32)> {
        let plan = prepare_upload32(
            pic,
            width,
            height,
            mipmap,
            picmip,
            light_map,
            &self.upload_params(),
            &self.image_mod.gamma_table,
            &self.image_mod.intensity_table,
        )?;
        let gl = self.gl();
        // SAFETY: the context is current; each level holds width * height
        // RGBA pixels, which is what glTexImage2D reads.
        unsafe {
            for l in &plan.levels {
                gl.tex_image_2d(
                    GL_TEXTURE_2D,
                    l.level,
                    plan.internal_format,
                    l.width,
                    l.height,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    l.data.as_ptr().cast(),
                );
            }
            let (min, mag) = if mipmap {
                (self.image_mod.gl_filter_min, self.image_mod.gl_filter_max)
            } else {
                (GL_LINEAR, GL_LINEAR)
            };
            // ioq3: anisotropic filtering for mipmapped textures
            if mipmap && self.image_mod.max_anisotropy > 0 {
                let degree = self.cvars.r_ext_max_anisotropy.integer().clamp(1, self.image_mod.max_anisotropy);
                gl.tex_parameterf(GL_TEXTURE_2D, crate::qgl::GL_TEXTURE_MAX_ANISOTROPY_EXT, degree as f32);
            }
            gl.tex_parameterf(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, min as f32);
            gl.tex_parameterf(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, mag as f32);
        }
        self.gl_check_errors()?;
        Ok((plan.internal_format, plan.upload_width, plan.upload_height))
    }

    /// `R_CreateImage`: uploads RGBA `pic` (`width * height`) as a new
    /// image. ERR_DROP if `name` is too long or there are too many images.
    /// Without a GL context (tests, tools) the image is recorded but not
    /// uploaded. With a [`Backend`](crate::Backend) (our extension) the
    /// CPU half of `Upload32` runs as for GL and the backend gets the plan.
    ///
    /// ioq3 fix: the GL state cache is told that texture 0 is bound after
    /// the upload (1.32 left `glState.currenttextures` stale, so the next
    /// `GL_Bind` of this image was skipped).
    #[allow(clippy::too_many_arguments)]
    pub fn r_create_image(
        &mut self,
        name: &str,
        pic: &[u8],
        width: i32,
        height: i32,
        mipmap: bool,
        allow_picmip: bool,
        wrap_clamp_mode: u32,
    ) -> Q3Result<ImageIndex> {
        self.r_create_image_with_material(name, pic, width, height, mipmap, allow_picmip, wrap_clamp_mode, None)
    }

    /// [`Self::r_create_image`] with material maps (our extension, stage
    /// 4): `normal` and `orm` are RGBA images of any size, resampled to
    /// the first mip level and handed to the back end in the plan. Ignored
    /// without a back end, or for lightmaps.
    #[allow(clippy::too_many_arguments)]
    pub fn r_create_image_with_material(
        &mut self,
        name: &str,
        pic: &[u8],
        width: i32,
        height: i32,
        mipmap: bool,
        allow_picmip: bool,
        wrap_clamp_mode: u32,
        material: Option<[Option<RawImage>; 2]>,
    ) -> Q3Result<ImageIndex> {
        if name.len() >= MAX_QPATH {
            drop_error!("R_CreateImage: \"{name}\" is too long");
        }
        let is_lightmap = name.starts_with("*lightmap");
        let average = if is_lightmap { [0.0; 3] } else { average_linear(pic, width, height) };
        if self.tr.images.len() >= MAX_DRAWIMAGES {
            drop_error!("R_CreateImage: MAX_DRAWIMAGES hit");
        }
        let index = self.tr.images.len();
        if self.has_backend {
            // our extension: planned with the decoding when the image was
            // prefetched (same pixels, same parameters)
            let ready = (mipmap && allow_picmip && !is_lightmap).then(|| self.image_mod.prefetched_plans.remove(name)).flatten();
            let mut plan = match ready {
                Some(plan) => plan,
                None => prepare_upload32(
                    pic,
                    width,
                    height,
                    mipmap,
                    allow_picmip,
                    is_lightmap,
                    &self.upload_params(),
                    &self.image_mod.gamma_table,
                    &self.image_mod.intensity_table,
                )?,
            };
            let mut metallic = 0.0;
            if let (Some(maps), false) = (material, is_lightmap) {
                metallic = maps[1].as_ref().map_or(0.0, |m| mean_channel(&m.data, 2));
                plan.material = fit_material(maps, &plan)?;
                let occlusion = self.backend.as_ref().map_or(0.0, |b| b.material_occlusion());
                apply_occlusion(&mut plan, occlusion);
            }
            self.tr.images.push(Image {
                name: name.to_owned(),
                width,
                height,
                upload_width: plan.upload_width,
                upload_height: plan.upload_height,
                texnum: 1024 + index as u32,
                internal_format: plan.internal_format,
                // lightmaps are always allocated on TMU 1 (two units)
                tmu: if is_lightmap { 1 } else { 0 },
                mipmap,
                allow_picmip,
                wrap_clamp_mode,
                average,
                metallic,
                ..Default::default()
            });
            self.image_mod.hash_table[generate_hash_value(name)].push(index);
            let image = &self.tr.images[index];
            match &mut self.backend {
                Some(b) => b.upload_image(index, image, &plan),
                None => com_printf!("WARNING: R_CreateImage: {name} created while the backend runs\n"),
            }
            return Ok(index);
        }
        let Some(gl) = self.gl.clone() else {
            // no GL context (tests, tools): record the image unuploaded
            self.tr.images.push(Image {
                name: name.to_owned(),
                width,
                height,
                upload_width: width,
                upload_height: height,
                texnum: 1024 + index as u32,
                mipmap,
                allow_picmip,
                wrap_clamp_mode,
                average,
                ..Default::default()
            });
            self.image_mod.hash_table[generate_hash_value(name)].push(index);
            return Ok(index);
        };
        let multitexture = gl.multitexture.is_some();
        self.tr.images.push(Image {
            name: name.to_owned(),
            width,
            height,
            texnum: 1024 + index as u32,
            mipmap,
            allow_picmip,
            wrap_clamp_mode,
            average,
            // lightmaps are always allocated on TMU 1
            tmu: if multitexture && is_lightmap { 1 } else { 0 },
            ..Default::default()
        });
        let tmu = self.tr.images[index].tmu;

        if multitexture {
            self.gl_select_texture(tmu)?;
        }
        self.gl_bind(index);

        let (format, uw, uh) = self.upload32(pic, width, height, mipmap, allow_picmip, is_lightmap)?;
        let image = &mut self.tr.images[index];
        image.internal_format = format;
        image.upload_width = uw;
        image.upload_height = uh;

        let wrap = gl_wrap_mode(wrap_clamp_mode) as f32;
        // SAFETY: the context is current.
        unsafe {
            gl.tex_parameterf(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, wrap);
            gl.tex_parameterf(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, wrap);
            self.gl_state.currenttextures[(self.gl_state.currenttmu as usize).min(1)] = 0;
            gl.bind_texture(GL_TEXTURE_2D, 0);
        }
        if tmu == 1 {
            self.gl_select_texture(0)?;
        }

        self.image_mod.hash_table[generate_hash_value(name)].push(index);
        Ok(index)
    }

    /// `R_LoadImage`: loads any of the supported image types as RGBA
    /// (`.tga` falls back to `.jpg`, then to `.png` as in ioq3). `Ok(None)` if the file isn't found;
    /// format errors are ERR_DROP, as in C.
    pub fn r_load_image(&mut self, com: &mut Common, name: &str) -> Q3Result<Option<RawImage>> {
        if name == q3_shared::charset::CYRILLIC_SHADER {
            // Original 5x7 Cyrillic strokes in the same 16x16 cell grid as bigchars.
            let glyphs = include_bytes!("cyrillic.bitmap");
            let mut data = vec![255; 256 * 256 * 4];
            for (pixel, rgba) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                rgba[3] = if glyphs.get(pixel / 8).is_some_and(|b| b & (128 >> (pixel % 8)) != 0) { 255 } else { 0 };
            }
            return Ok(Some(RawImage { data, width: 256, height: 256 }));
        }
        // our extension: decoded ahead with the rest of the map's images
        if let Some(image) = self.take_prefetched_image(name) {
            return Ok(Some(image));
        }
        let len = name.len();
        if len < 5 || !name.is_char_boundary(len - 4) {
            return Ok(None);
        }
        let ext = &name[len - 4..];
        let load = |com: &mut Common, n: &str| com.fs.read_file(n);
        if eq_nocase(ext, ".tga") {
            if let Some(buf) = load(com, name) {
                return crate::tr_image_tga::load_tga(name, &buf).map(Some);
            }
            // try jpg in place of tga
            let alt = format!("{}jpg", &name[..len - 3]);
            if let Some(buf) = load(com, &alt) {
                return crate::tr_image_jpg::load_jpg(&alt, &buf).map(Some);
            }
            // ioq3: png after jpg (no retail file is one)
            let alt = format!("{}png", &name[..len - 3]);
            if let Some(buf) = load(com, &alt) {
                return crate::tr_image_png::load_png(&alt, &buf).map(Some);
            }
            Ok(None)
        } else if eq_nocase(ext, ".png") {
            match load(com, name) {
                Some(buf) => crate::tr_image_png::load_png(name, &buf).map(Some),
                None => Ok(None),
            }
        } else if eq_nocase(ext, ".pcx") {
            Ok(load(com, name).and_then(|buf| crate::tr_image_pcx::load_pcx32(name, &buf)))
        } else if eq_nocase(ext, ".bmp") {
            match load(com, name) {
                Some(buf) => crate::tr_image_bmp::load_bmp(name, &buf).map(Some),
                None => Ok(None),
            }
        } else if eq_nocase(ext, ".jpg") {
            match load(com, name) {
                Some(buf) => crate::tr_image_jpg::load_jpg(name, &buf).map(Some),
                None => Ok(None),
            }
        } else {
            Ok(None)
        }
    }

    /// The already loaded image `name` (exact match, as `strcmp`).
    pub fn r_find_loaded_image(&self, name: &str) -> Option<ImageIndex> {
        self.image_mod.hash_table[generate_hash_value(name)]
            .iter()
            .rev()
            .copied()
            .find(|&i| self.tr.images[i].name == name)
    }

    /// `R_FindImageFile`: finds or loads an image (`R_LoadImage` tries the
    /// name, then .jpg for .tga, then the upper case extension). `None` if
    /// it can't be found.
    pub fn r_find_image_file(
        &mut self,
        com: &mut Common,
        name: &str,
        mipmap: bool,
        allow_picmip: bool,
        wrap_clamp_mode: u32,
    ) -> Q3Result<Option<ImageIndex>> {
        if let Some(index) = self.r_find_loaded_image(name) {
            let image = &self.tr.images[index];
            // the white image can be used with any set of parms, but other
            // mismatches are errors
            if name != "*white" {
                if image.mipmap != mipmap {
                    com_dprintf!("WARNING: reused image {name} with mixed mipmap parm\n");
                }
                if image.allow_picmip != allow_picmip {
                    com_dprintf!("WARNING: reused image {name} with mixed allowPicmip parm\n");
                }
                if image.wrap_clamp_mode != wrap_clamp_mode {
                    com_printf!("WARNING: reused image {name} with mixed glWrapClampMode parm\n");
                }
            }
            return Ok(Some(index));
        }

        // load the pic from disk
        let mut pic = self.r_load_image(com, name)?;
        if pic.is_none() {
            // try the upper case extension for case sensitive file systems
            let len = name.len();
            if len < 3 || !name.is_char_boundary(len - 3) {
                return Ok(None);
            }
            let alt = format!("{}{}", &name[..len - 3], name[len - 3..].to_ascii_uppercase());
            com_printf!("trying {alt}...\n");
            pic = self.r_load_image(com, &alt)?;
        }
        let Some(pic) = pic else { return Ok(None) };

        // our extension (stage 4): the material maps next to it
        let material = if mipmap && allow_picmip && self.backend.as_ref().is_some_and(|b| b.wants_material_maps()) {
            let [n, orm] = material_map_names(name);
            let maps = [self.r_load_image(com, &n)?, self.r_load_image(com, &orm)?];
            maps.iter().any(Option::is_some).then_some(maps)
        } else {
            None
        };
        self.r_create_image_with_material(name, &pic.data, pic.width, pic.height, mipmap, allow_picmip, wrap_clamp_mode, material)
            .map(Some)
    }

    /// `R_CreateDlightImage`: a centered inverse-square falloff blob.
    fn r_create_dlight_image(&mut self) -> Q3Result<()> {
        self.tr.dlight_image = self.r_create_image(
            "*dlight",
            &dlight_image_data(),
            DLIGHT_SIZE as i32,
            DLIGHT_SIZE as i32,
            false,
            false,
            GL_CLAMP,
        )?;
        Ok(())
    }

    /// `R_InitFogTable`.
    pub fn r_init_fog_table(&mut self) {
        let exp = 0.5f32;
        for (i, v) in self.tr.fog_table.iter_mut().enumerate() {
            // pow() in double of float arguments
            let base = i as f32 / (FOG_TABLE_SIZE - 1) as f32;
            *v = (base as f64).powf(exp as f64) as f32;
        }
    }

    /// `R_FogFactor`: fog density (0..1) for fog texture coordinates.
    pub fn r_fog_factor(&self, s: f32, t: f32) -> f32 {
        fog_factor(&self.tr.fog_table, s, t)
    }

    /// `R_CreateFogImage`: S is distance, T is depth.
    fn r_create_fog_image(&mut self) -> Q3Result<()> {
        let data = fog_image_data(&self.tr.fog_table);
        self.tr.fog_image =
            self.r_create_image("*fog", &data, FOG_S as i32, FOG_T as i32, false, false, GL_CLAMP)?;
        // C sets a white border for GL_CLAMP; harmless with clamp to edge
        let border = [1.0f32; 4];
        if let Some(gl) = &self.gl {
            // SAFETY: the context is current; the border color is 4 floats.
            unsafe { gl.tex_parameterfv(GL_TEXTURE_2D, GL_TEXTURE_BORDER_COLOR, border.as_ptr()) };
        }
        Ok(())
    }

    /// `R_CreateDefaultImage`: a box outline, to show the texture mapping.
    fn r_create_default_image(&mut self) -> Q3Result<()> {
        self.tr.default_image = self.r_create_image(
            "*default",
            &default_image_data(),
            DEFAULT_SIZE as i32,
            DEFAULT_SIZE as i32,
            true,
            false,
            GL_REPEAT,
        )?;
        Ok(())
    }

    /// `R_CreateBuiltinImages`: default, white, identityLight, scratch,
    /// dlight and fog.
    pub fn r_create_builtin_images(&mut self) -> Q3Result<()> {
        self.r_create_default_image()?;

        // a solid white image instead of disabling texturing (C passes the
        // 16x16 buffer with a size of 8x8, i.e. its first 64 pixels)
        let white = vec![255u8; DEFAULT_SIZE * DEFAULT_SIZE * 4];
        self.tr.white_image = self.r_create_image("*white", &white, 8, 8, false, false, GL_REPEAT)?;

        // with overbright bits active, an image which is some fraction of
        // full color, for default lightmaps, etc.
        let b = self.tr.identity_light_byte as u8;
        let data: Vec<u8> = (0..DEFAULT_SIZE * DEFAULT_SIZE).flat_map(|_| [b, b, b, 255]).collect();
        self.tr.identity_light_image =
            self.r_create_image("*identityLight", &data, 8, 8, false, false, GL_REPEAT)?;

        // scratch images are usually used for cinematic drawing
        for x in 0..self.tr.scratch_image.len() {
            self.tr.scratch_image[x] = self.r_create_image(
                "*scratch",
                &data,
                DEFAULT_SIZE as i32,
                DEFAULT_SIZE as i32,
                false,
                true,
                GL_CLAMP,
            )?;
        }

        self.r_create_dlight_image()?;
        self.r_create_fog_image()
    }

    /// `R_SetColorMappings`: overbright bits, gamma and intensity tables,
    /// hardware gamma (`GLimp_SetGamma` → `window.set_gamma`, with the
    /// byte tables widened as `b << 8 | b` like the Win32 code). Clamps
    /// `r_intensity` / `r_gamma` with `Cvar_Set`.
    pub fn r_set_color_mappings(&mut self, com: &mut Common) {
        // the overbright lighting needs hardware gamma, and is never used
        // in windowed mode, unless the gamma only affects the game's
        // drawable (the C macOS build's shader gamma: there the windowed
        // check is compiled out under Q3_GL_LINKED)
        // a backend presents through its own pass (set_present), which
        // only touches the game's drawable
        let windowed_gamma = self.has_backend || self.window.windowed_gamma();
        let cfg = &self.gl_config;
        let bits = color_mapping_overbright_bits(
            self.cvars.r_over_bright_bits.integer(),
            cfg.device_supports_gamma != 0,
            cfg.is_fullscreen != 0 || windowed_gamma,
            cfg.color_bits,
        );
        self.tr.overbright_bits = bits;
        self.tr.identity_light = 1.0 / (1 << bits) as f32;
        self.tr.identity_light_byte = (255.0 * self.tr.identity_light) as i32;

        if self.cvars.r_intensity.value() <= 1.0 {
            com.cvars.set("r_intensity", "1");
        }
        if self.cvars.r_gamma.value() < 0.5 {
            com.cvars.set("r_gamma", "0.5");
        } else if self.cvars.r_gamma.value() > 3.0 {
            com.cvars.set("r_gamma", "3.0");
        }

        self.image_mod.gamma_table = gamma_table(self.cvars.r_gamma.value(), bits);
        self.image_mod.display_table = if self.cvars.r_tonemap.integer() != 0 {
            tonemap_table(self.cvars.r_gamma.value(), bits)
        } else {
            self.image_mod.gamma_table
        };
        self.image_mod.intensity_table = intensity_table(self.cvars.r_intensity.value());
        let present = crate::glimp::PresentParams {
            gamma: self.cvars.r_gamma.value(),
            overbright_bits: bits,
            tonemap: self.cvars.r_tonemap.integer() != 0,
        };
        self.window.set_present(present);
        // our extension: the backend applies the ramp itself
        if self.with_backend_mut(|b, _| b.set_present(present)).is_some() {
            return;
        }

        if self.gl_config.device_supports_gamma != 0 {
            // r_tonemap only shapes the display ramp: without hardware
            // gamma the table brightens textures, where a shoulder would
            // only dull them
            let table = &self.image_mod.display_table;
            let ramp: [u16; 256] = std::array::from_fn(|i| (table[i] as u16) << 8 | table[i] as u16);
            self.window.set_gamma(&ramp, &ramp, &ramp);
        }
    }

    /// `R_GammaCorrect`: applies the gamma table to RGB bytes (the display
    /// ramp, which is the gamma table unless `r_tonemap` is on).
    pub fn r_gamma_correct(&self, buffer: &mut [u8]) {
        for b in buffer {
            *b = self.image_mod.display_table[*b as usize];
        }
    }

    /// `R_InitImages`: clears the image hash, sets the color mappings and
    /// creates the built-in images (`R_CreateBuiltinImages`).
    pub fn r_init_images(&mut self, com: &mut Common) -> Q3Result<()> {
        for chain in &mut self.image_mod.hash_table {
            chain.clear();
        }
        self.r_set_color_mappings(com);
        self.r_create_builtin_images()
    }

    /// `R_DeleteTextures`: deletes every GL texture and forgets the images.
    pub fn r_delete_textures(&mut self) {
        let gl = self.gl.clone();
        if let Some(gl) = &gl {
            for image in &self.tr.images {
                // SAFETY: the context is current; one texture name.
                unsafe { gl.delete_textures(1, &image.texnum) };
            }
        }
        self.tr.images.clear();
        for chain in &mut self.image_mod.hash_table {
            chain.clear();
        }
        self.gl_state.currenttextures = [0; 2];
        if let Some(gl) = &gl {
            if gl.multitexture.is_some() {
                let _ = self.gl_select_texture(1);
                // SAFETY: the context is current.
                unsafe { gl.bind_texture(GL_TEXTURE_2D, 0) };
                let _ = self.gl_select_texture(0);
            }
            // SAFETY: the context is current.
            unsafe { gl.bind_texture(GL_TEXTURE_2D, 0) };
        }
    }

    /// `R_InitSkins`: skin 0 is the default skin (one surface with the
    /// default shader).
    pub fn r_init_skins(&mut self) {
        self.tr.skins.clear();
        self.tr.skins.push(Skin {
            name: "<default skin>".to_owned(),
            surfaces: vec![SkinSurface { name: String::new(), shader: self.tr.default_shader }],
        });
    }

    /// `RE_RegisterSkin`: loads a .skin file; returns the skin handle (0 on
    /// failure).
    ///
    /// ioq3 fix: at most `MD3_MAX_SURFACES` surfaces are kept (1.32 wrote
    /// past `skin_t.surfaces`), with a warning about the rest.
    pub fn re_register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        if name.is_empty() {
            com_printf!("Empty name passed to RE_RegisterSkin\n");
            return Ok(0);
        }
        if name.len() >= MAX_QPATH {
            com_printf!("Skin name exceeds MAX_QPATH\n");
            return Ok(0);
        }

        // see if the skin is already loaded
        for (h, skin) in self.tr.skins.iter().enumerate().skip(1) {
            if eq_nocase(&skin.name, name) {
                if skin.surfaces.is_empty() {
                    return Ok(0); // default skin
                }
                return Ok(h as i32);
            }
        }

        // allocate a new skin
        if self.tr.skins.len() >= MAX_SKINS {
            com_printf!("WARNING: RE_RegisterSkin( '{name}' ) MAX_SKINS hit\n");
            return Ok(0);
        }
        let h_skin = self.tr.skins.len();
        self.tr.skins.push(Skin { name: name.to_owned(), surfaces: Vec::new() });

        // make sure the render thread is stopped
        self.r_sync_render_thread(com)?;

        // if not a .skin file, load as a single shader
        if !name.ends_with(".skin") {
            let shader = self.r_find_shader(com, name, LIGHTMAP_NONE, true)?;
            self.tr.skins[h_skin].surfaces.push(SkinSurface { name: String::new(), shader });
            return Ok(h_skin as i32);
        }

        // load and parse the skin file
        let Some(text) = com.fs.read_text(name) else { return Ok(0) };
        let (pairs, total) = parse_skin(&text);
        if total > MD3_MAX_SURFACES {
            com_printf!(
                "WARNING: Ignoring excess surfaces (found {total}, max is {MD3_MAX_SURFACES}) in skin '{name}'!\n"
            );
        }
        for (surf_name, shader_name) in pairs {
            let shader = self.r_find_shader(com, &shader_name, LIGHTMAP_NONE, true)?;
            self.tr.skins[h_skin].surfaces.push(SkinSurface { name: surf_name, shader });
        }

        // never let a skin have 0 shaders
        if self.tr.skins[h_skin].surfaces.is_empty() {
            return Ok(0); // use the default skin
        }
        Ok(h_skin as i32)
    }

    /// `R_GetSkinByHandle`: out of range handles give the default skin.
    pub fn r_get_skin_by_handle(&self, h_skin: i32) -> &Skin {
        if h_skin < 1 || h_skin as usize >= self.tr.skins.len() {
            return &self.tr.skins[0];
        }
        &self.tr.skins[h_skin as usize]
    }

    /// `R_SkinList_f` (`skinlist`).
    pub fn r_skin_list_f(&self) {
        com_printf!("------------------\n");
        for (i, skin) in self.tr.skins.iter().enumerate() {
            com_printf!("{i:3}:{}\n", skin.name);
            for s in &skin.surfaces {
                let shader = self.tr.shaders.get(s.shader).map_or("", |sh| sh.name.as_str());
                com_printf!("       {} = {}\n", s.name, shader);
            }
        }
        com_printf!("------------------\n");
    }
}

// ===========================================================================
// built-in image contents and tables (pure, for testing)
// ===========================================================================

/// `DLIGHT_SIZE`.
pub const DLIGHT_SIZE: usize = 16;
/// `DEFAULT_SIZE`.
const DEFAULT_SIZE: usize = 16;
/// `FOG_S`.
const FOG_S: usize = 256;
/// `FOG_T`.
const FOG_T: usize = 32;

/// The pixels of `*dlight` (RGBA, `DLIGHT_SIZE` square; public for the
/// wgpu renderer's per-pixel dlights, which are fitted to it).
pub fn dlight_image_data() -> Vec<u8> {
    let mut data = vec![0u8; DLIGHT_SIZE * DLIGHT_SIZE * 4];
    for x in 0..DLIGHT_SIZE {
        for y in 0..DLIGHT_SIZE {
            let dx = (DLIGHT_SIZE / 2) as f32 - 0.5 - x as f32;
            let dy = (DLIGHT_SIZE / 2) as f32 - 0.5 - y as f32;
            let d = dx * dx + dy * dy;
            let mut b = (4000.0 / d) as i32;
            if b > 255 {
                b = 255;
            } else if b < 75 {
                b = 0;
            }
            let o = (y * DLIGHT_SIZE + x) * 4;
            data[o..o + 4].copy_from_slice(&[b as u8, b as u8, b as u8, 255]);
        }
    }
    data
}

/// The pixels of `*default`: grey with a white border.
fn default_image_data() -> Vec<u8> {
    let mut data = vec![32u8; DEFAULT_SIZE * DEFAULT_SIZE * 4];
    let mut set = |x: usize, y: usize| {
        let o = (y * DEFAULT_SIZE + x) * 4;
        data[o..o + 4].copy_from_slice(&[255; 4]);
    };
    for x in 0..DEFAULT_SIZE {
        set(x, 0);
        set(0, x);
        set(x, DEFAULT_SIZE - 1);
        set(DEFAULT_SIZE - 1, x);
    }
    data
}

/// `R_FogFactor` on `fog_table`.
pub fn fog_factor(fog_table: &[f32; FOG_TABLE_SIZE], s: f32, t: f32) -> f32 {
    // s -= 1.0/512 and the comparisons are double math in C
    let mut s = (s as f64 - 1.0 / 512.0) as f32;
    if s < 0.0 {
        return 0.0;
    }
    if (t as f64) < 1.0 / 32.0 {
        return 0.0;
    }
    if (t as f64) < 31.0 / 32.0 {
        s *= (t - 1.0 / 32.0) / (30.0 / 32.0);
    }
    // we need to leave a lot of clamp range
    s *= 8.0;
    if s > 1.0 {
        s = 1.0;
    }
    fog_table[(s * (FOG_TABLE_SIZE - 1) as f32) as usize]
}

/// The pixels of `*fog`.
fn fog_image_data(fog_table: &[f32; FOG_TABLE_SIZE]) -> Vec<u8> {
    let mut data = vec![0u8; FOG_S * FOG_T * 4];
    for x in 0..FOG_S {
        for y in 0..FOG_T {
            let d = fog_factor(fog_table, (x as f32 + 0.5) / FOG_S as f32, (y as f32 + 0.5) / FOG_T as f32);
            let o = (y * FOG_S + x) * 4;
            data[o..o + 4].copy_from_slice(&[255, 255, 255, (255.0 * d) as u8]);
        }
    }
    data
}

/// `s_gammatable` for gamma `g` and `shift` overbright bits.
/// The overbright part of `R_SetColorMappings`: `r_overBrightBits` needs
/// hardware gamma and fullscreen (or gamma that only affects the game's
/// drawable), 2 bits at most in 24 bit color, 1 in 16 bit.
fn color_mapping_overbright_bits(cvar: i32, device_supports_gamma: bool, fullscreen: bool, color_bits: i32) -> i32 {
    let mut bits = cvar;
    if !device_supports_gamma || !fullscreen {
        bits = 0;
    }
    // allow 2 overbright bits in 24 bit, but only 1 in 16 bit
    bits.min(if color_bits > 16 { 2 } else { 1 }).max(0)
}

fn gamma_table(g: f32, shift: i32) -> [u8; 256] {
    std::array::from_fn(|i| {
        let mut inf = if g == 1.0 {
            i as i32
        } else {
            // 255 * pow(i/255.0f, 1.0f/g) + 0.5f: pow in double
            (255.0 * ((i as f32 / 255.0) as f64).powf((1.0 / g) as f64) + 0.5) as i32
        };
        inf <<= shift;
        inf.clamp(0, 255) as u8
    })
}

/// Where [`tonemap_table`] leaves the straight line, as a fraction of
/// full output.
const TONEMAP_KNEE: f64 = 0.75;

/// [`gamma_table`] with a soft shoulder in place of the clip (`r_tonemap`,
/// our extension). Output below the knee is the retail ramp; above it,
/// light that would have been clipped is rolled off exponentially towards
/// white, with the same slope at the knee, so overbright highlights keep
/// their gradients and hue instead of flattening to 255.
/// Without overbright bits nothing clips, and the retail ramp is kept.
fn tonemap_table(g: f32, shift: i32) -> [u8; 256] {
    if shift <= 0 {
        return gamma_table(g, shift);
    }
    let k = TONEMAP_KNEE;
    std::array::from_fn(|i| {
        let x = (i as f64 / 255.0).powf(if g == 1.0 { 1.0 } else { (1.0 / g) as f64 });
        let y = x * f64::from(1 << shift.max(0));
        let y = if y <= k { y } else { k + (1.0 - k) * (1.0 - (-(y - k) / (1.0 - k)).exp()) };
        (255.0 * y + 0.5).clamp(0.0, 255.0) as u8
    })
}

/// `s_intensitytable` for intensity `r`.
fn intensity_table(r: f32) -> [u8; 256] {
    std::array::from_fn(|i| ((i as f32 * r) as i32).min(255) as u8)
}

#[cfg(test)]
mod tests {
    #[test]
    fn occlusion_darkens_every_mip_level() {
        use super::{MaterialMaps, MipLevel, UploadPlan, apply_occlusion};
        let level = |l: i32, s: i32| MipLevel { level: l, width: s, height: s, data: [200u8, 100, 50, 255].repeat((s * s) as usize) };
        // the left half of a 4x4 image half occluded, the right half open
        let orm: Vec<u8> = (0..16).flat_map(|i| [if i % 4 < 2 { 127 } else { 255 }, 128, 0, 255]).collect();
        let plan = |orm: Vec<u8>| UploadPlan {
            internal_format: 0,
            upload_width: 4,
            upload_height: 4,
            levels: vec![level(0, 4), level(1, 2), level(2, 1)],
            material: Some(Box::new(MaterialMaps { width: 4, height: 4, normal: None, orm: Some(orm) })),
        };
        let mut p = plan(orm.clone());
        apply_occlusion(&mut p, 1.0);
        assert_eq!(&p.levels[0].data[0..4], &[100, 50, 25, 255]);
        assert_eq!(&p.levels[0].data[3 * 4..3 * 4 + 4], &[200, 100, 50, 255]);
        assert_eq!(&p.levels[1].data[0..4], &[100, 50, 25, 255]);
        assert_eq!(&p.levels[1].data[4..8], &[200, 100, 50, 255]);
        // the last level averages both halves
        assert_eq!(&p.levels[2].data[0..4], &[150, 75, 37, 255]);
        // half strength: half the darkening
        let mut p = plan(orm.clone());
        apply_occlusion(&mut p, 0.5);
        assert_eq!(&p.levels[0].data[0..3], &[150, 75, 37]);
        // none at 0, or without occlusion in the map
        let mut p = plan(orm);
        apply_occlusion(&mut p, 0.0);
        assert_eq!(p, plan((0..16).flat_map(|i| [if i % 4 < 2 { 127 } else { 255 }, 128, 0, 255]).collect()));
        let open: Vec<u8> = [255u8, 128, 0, 255].repeat(16);
        let mut p = plan(open.clone());
        apply_occlusion(&mut p, 1.0);
        assert_eq!(p, plan(open));
    }

    #[test]
    fn material_maps_are_enlarged_smoothly() {
        // a 2x1 ramp 0 -> 200, enlarged to 8x2: the inner texels in between,
        // the edges clamped, and a constant stays constant
        let src = [0u8, 0, 0, 0, 200, 200, 200, 200];
        let out = super::magnify_bilinear(&src, 2, 1, 8, 2);
        let row: Vec<u8> = out[..32].iter().step_by(4).copied().collect();
        assert_eq!(row, [0, 0, 25, 75, 125, 175, 200, 200]);
        assert_eq!(&out[..32], &out[32..]);
        let flat = super::magnify_bilinear(&[7u8; 16], 2, 2, 8, 8);
        assert!(flat.iter().all(|&v| v == 7));
    }

    use super::*;

    #[test]
    fn tonemap_keeps_the_ramp_below_the_knee_and_rolls_off_above() {
        for g in [1.0, 1.3, 1.8] {
            let plain = gamma_table(g, 1);
            let soft = tonemap_table(g, 1);
            let knee = (255.0 * TONEMAP_KNEE) as u8;
            for i in 0..256 {
                if plain[i] < knee - 1 {
                    assert!(plain[i].abs_diff(soft[i]) <= 1, "{g} {i}");
                }
                if i > 0 {
                    assert!(soft[i] >= soft[i - 1], "{g} {i}");
                }
            }
            // where the retail ramp is flat at 255, the shoulder still rises
            let clipped = (0..256).filter(|&i| plain[i] == 255).count();
            assert!(clipped > 64, "{g}");
            let distinct = soft.iter().collect::<std::collections::BTreeSet<_>>().len();
            let before = plain.iter().collect::<std::collections::BTreeSet<_>>().len();
            assert!(distinct > before + 20, "{g}: {distinct} vs {before}");
            assert!(soft[255] >= 250);
        }
        assert_eq!(tonemap_table(1.0, 0), gamma_table(1.0, 0));
        assert_eq!(tonemap_table(1.5, 0), gamma_table(1.5, 0));
    }

    fn params() -> UploadParams {
        UploadParams {
            round_images_down: true,
            picmip: 0,
            max_texture_size: 2048,
            s3tc: false,
            texture_bits: 0,
            simple_mip_maps: true,
            color_mip_levels: false,
            device_supports_gamma: true,
        }
    }

    #[test]
    fn overbright_bits_of_color_mappings() {
        // retail defaults in a window without display-wide gamma: none
        assert_eq!(color_mapping_overbright_bits(1, true, false, 24), 0);
        // fullscreen, or the macOS shader gamma in a window
        assert_eq!(color_mapping_overbright_bits(1, true, true, 24), 1);
        assert_eq!(color_mapping_overbright_bits(1, false, true, 24), 0);
        assert_eq!(color_mapping_overbright_bits(3, true, true, 24), 2);
        assert_eq!(color_mapping_overbright_bits(3, true, true, 16), 1);
        assert_eq!(color_mapping_overbright_bits(-1, true, true, 24), 0);
        // one overbright bit doubles the gamma ramp
        assert_eq!(gamma_table(1.0, 1)[100], 200);
        assert_eq!(gamma_table(1.0, 1)[200], 255);
    }

    #[test]
    fn hash_ignores_case_and_extension() {
        assert_eq!(generate_hash_value("Textures/Foo.tga"), generate_hash_value("textures/foo.jpg"));
        assert_eq!(generate_hash_value("a\\b"), generate_hash_value("a/b"));
        assert!(generate_hash_value("textures/base_wall/foo") < IMAGE_FILE_HASH_SIZE);
    }

    #[test]
    fn upload_power_of_two_and_mipmaps() {
        let ident: [u8; 256] = std::array::from_fn(|i| i as u8);
        // 3x5 rounds down to 2x4
        let pic: Vec<u8> = (0..3 * 5).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let plan = prepare_upload32(&pic, 3, 5, true, true, false, &params(), &ident, &ident).unwrap();
        assert_eq!((plan.upload_width, plan.upload_height), (2, 4));
        assert_eq!(plan.internal_format, 3);
        let sizes: Vec<_> = plan.levels.iter().map(|l| (l.level, l.width, l.height)).collect();
        assert_eq!(sizes, vec![(0, 2, 4), (1, 1, 2), (2, 1, 1)]);
        for l in &plan.levels {
            assert_eq!(l.data.len(), (l.width * l.height * 4) as usize);
        }

        // picmip and alpha
        let pic = vec![128u8; 64 * 32 * 4];
        let mut p = params();
        p.picmip = 1;
        let plan = prepare_upload32(&pic, 64, 32, false, true, false, &p, &ident, &ident).unwrap();
        assert_eq!((plan.upload_width, plan.upload_height), (32, 16));
        assert_eq!(plan.internal_format, 4);
        assert_eq!(plan.levels.len(), 1);
        assert!(plan.levels[0].data.iter().all(|&b| b == 128));

        // exact size without mipmaps is uploaded untouched
        let gamma: [u8; 256] = std::array::from_fn(|i| (i as u8).saturating_add(1));
        let pic = vec![10u8; 4 * 4 * 4];
        let plan = prepare_upload32(&pic, 4, 4, false, false, true, &params(), &gamma, &gamma).unwrap();
        assert_eq!(plan.levels[0].data, pic);
        // ... but light scaled with mipmaps
        let plan = prepare_upload32(&pic, 4, 4, true, false, true, &params(), &gamma, &gamma).unwrap();
        assert_eq!(&plan.levels[0].data[..4], &[11, 11, 11, 10]);
    }

    #[test]
    fn mipmap_filters() {
        let mut d: Vec<u8> = vec![0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0];
        r_mip_map(&mut d, 2, 2, true);
        assert_eq!(&d[..4], &[127, 127, 127, 127]);
        let mut d = vec![100u8; 4 * 4 * 4];
        r_mip_map(&mut d, 4, 4, false);
        assert!(d[..16].iter().all(|&b| b == 100));
        let out = resample_texture(&[50u8; 3 * 3 * 4], 3, 3, 4, 4).unwrap();
        assert!(out.iter().all(|&b| b == 50));
        assert!(resample_texture(&[0; 4], 1, 1, 4096, 1).is_err());
    }

    #[test]
    fn tables_and_builtins() {
        let g = gamma_table(1.0, 1);
        assert_eq!((g[0], g[100], g[200]), (0, 200, 255));
        let g = gamma_table(2.0, 0);
        assert_eq!(g[64], (255.0 * (64.0f64 / 255.0).sqrt() + 0.5) as u8);
        let it = intensity_table(1.5);
        assert_eq!((it[10], it[200]), (15, 255));

        let mut table = [0f32; FOG_TABLE_SIZE];
        for (i, v) in table.iter_mut().enumerate() {
            *v = ((i as f32 / 255.0) as f64).sqrt() as f32;
        }
        assert_eq!(fog_factor(&table, 0.0, 0.5), 0.0);
        assert_eq!(fog_factor(&table, 0.5, 0.01), 0.0);
        assert_eq!(fog_factor(&table, 1.0, 1.0), 1.0);
        let fog = fog_image_data(&table);
        assert_eq!(fog.len(), FOG_S * FOG_T * 4);
        assert_eq!(fog[3], 0);

        let d = dlight_image_data();
        // the center is bright, the corners black
        let c = (8 * DLIGHT_SIZE + 8) * 4;
        assert_eq!(d[c], 255);
        assert_eq!(d[0], 0);
        let def = default_image_data();
        assert_eq!(&def[0..4], &[255; 4]);
        assert_eq!(&def[(DEFAULT_SIZE + 1) * 4..(DEFAULT_SIZE + 2) * 4], &[32; 4]);
    }

    #[test]
    fn skin_files() {
        let text = "tag_head,\nh_head,models/players/x/head.tga\n// c\n\"U_Torso\",\"models/a b.tga\"\nl_legs,";
        let (pairs, total) = parse_skin(text);
        assert_eq!(total, 3);
        assert_eq!(pairs[0], ("h_head".to_owned(), "models/players/x/head.tga".to_owned()));
        assert_eq!(pairs[1], ("u_torso".to_owned(), "models/a b.tga".to_owned()));
        assert_eq!(pairs[2], ("l_legs".to_owned(), String::new()));
    }
}
