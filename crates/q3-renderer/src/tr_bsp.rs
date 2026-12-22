//! World map loading: lightmaps, shaders, surfaces (faces, patches with
//! stitching, triangle soups, flares), nodes, fogs, light grid, entities.
//! Port of `tr_bsp.c`. Group B.
//!
//! Raw pointers into the file buffer become owned data
//! in [`World`](crate::World). Patch grids are tessellated with
//! [`tr_curve`](crate::tr_curve).
//!
//! The parsing itself is [`r_load_world_data`], which reaches the rest of
//! the renderer (shader lookup, lightmap upload, brush model slots, shader
//! remaps) only through [`WorldLoadEnv`], so it can run without GL.
//!
//! Every offset and count read from the file is checked (the 1.32 loader
//! trusts them); bad data gives ERR_DROP instead of reading out of bounds.
//! For valid maps the result is the same as C's.

use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::math::{Plane, Vec3, add_point_to_bounds, clear_bounds, color_bytes4};
use q3_shared::parse::Parser;
use q3_shared::strings::{eq_nocase, skip_path, strip_extension};
use q3_shared::surfaceflags::SURF_NODRAW;
use q3_shared::{com_dprintf, com_printf};

use crate::lightmap_upsample;
use crate::qfiles::*;
use crate::tr_curve::{r_grid_insert_column, r_grid_insert_row, r_subdivide_patch_to_grid};
use crate::{
    BModel, CONTENTS_NODE, Fog, FogParms, ImageIndex, LIGHTMAP_BY_VERTEX, LIGHTMAP_NONE,
    LIGHTMAP_WHITEIMAGE, MAX_FACE_POINTS, MAX_GRID_SIZE, MAX_PATCH_SIZE, MNode, MSurface,
    ModelData, ShaderIndex, SrfFlare, SrfGridMesh, SrfSurfaceFace, SrfTriangles, SurfaceData,
    TrRenderer, VERTEXSIZE, World,
};

/// `GLHW_PERMEDIA2` (`glConfig.hardwareType`): no lightmaps.
const GLHW_PERMEDIA2: i32 = 3;

/// `LIGHTMAP_SIZE`.
const LIGHTMAP_SIZE: usize = 128;

/// `sizeof(dheader_t)`.
const DHEADER_SIZE: usize = 8 + HEADER_LUMPS * 8;

// ===========================================================================
// the loader's view of the renderer
// ===========================================================================

/// The cvar / `tr` values the loader reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspLoadParams {
    /// `r_mapOverBrightBits->integer`.
    pub map_over_bright_bits: i32,
    /// `tr.overbrightBits`.
    pub overbright_bits: i32,
    /// `r_vertexLight->integer || glConfig.hardwareType == GLHW_PERMEDIA2`.
    pub vertex_light: bool,
    /// `r_fullbright->integer`.
    pub fullbright: bool,
    /// `r_singleShader->integer`.
    pub single_shader: bool,
    /// `r_lightmap->integer` (2 = color coded intensity).
    pub lightmap_mode: i32,
    /// `r_subdivisions->value`.
    pub subdivisions: f32,
    /// `tr.identityLight`.
    pub identity_light: f32,
    /// Our extension: the lightmap pages are made this many times larger,
    /// smoothed ([`crate::Backend::lightmap_scale`]); 1 is retail.
    pub lightmap_scale: usize,
}

impl Default for BspLoadParams {
    /// The default cvar values with hardware gamma (overbright bits 1).
    fn default() -> Self {
        BspLoadParams {
            map_over_bright_bits: 2,
            overbright_bits: 1,
            vertex_light: false,
            fullbright: false,
            single_shader: false,
            lightmap_mode: 0,
            subdivisions: 4.0,
            identity_light: 0.5,
            lightmap_scale: 1,
        }
    }
}

/// What the loader needs to know about a shader it looked up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShaderInfo {
    pub index: ShaderIndex,
    /// `shader->defaultShader`: it failed to load.
    pub default_shader: bool,
    pub is_sky: bool,
    pub fog_parms: FogParms,
}

/// The renderer services `RE_LoadWorldMap` uses while it parses.
pub trait WorldLoadEnv {
    /// `R_FindShader(name, lightmap_index, qtrue)`.
    fn find_shader(&mut self, name: &str, lightmap_index: i32) -> Q3Result<ShaderInfo>;
    /// `tr.defaultShader`.
    fn default_shader(&self) -> ShaderIndex;
    /// Before the lightmaps are created (`R_SyncRenderThread`); the old
    /// `tr.lightmaps` are forgotten.
    fn begin_lightmaps(&mut self) -> Q3Result<()>;
    /// `tr.lightmaps[index] = R_CreateImage("*lightmap<index>", rgba, 128,
    /// 128, qfalse, qfalse, GL_CLAMP)`; called with `index` 0, 1, 2, ...
    /// `size` is 128, or more for smoothed pages
    /// ([`crate::lightmap_upsample`]).
    fn create_lightmap(&mut self, index: usize, rgba: &[u8], size: usize) -> Q3Result<ImageIndex>;
    /// `R_RemapShader(old, new, "0")` for the worldspawn `remapshader`
    /// keys.
    fn remap_shader(&mut self, old: &str, new: &str) -> Q3Result<()>;
    /// `R_AllocModel` for submodel `bmodel` (`MOD_BRUSH`, named
    /// `*<bmodel>`).
    fn alloc_brush_model(&mut self, bmodel: usize) -> Q3Result<()>;
}

/// [`WorldLoadEnv`] of the real renderer.
struct TrLoadEnv<'a> {
    tr: &'a mut TrRenderer,
    com: &'a mut Common,
}

impl WorldLoadEnv for TrLoadEnv<'_> {
    fn find_shader(&mut self, name: &str, lightmap_index: i32) -> Q3Result<ShaderInfo> {
        let index = self
            .tr
            .r_find_shader(self.com, name, lightmap_index, true)?;
        let sh = &self.tr.tr.shaders[index];
        Ok(ShaderInfo {
            index,
            default_shader: sh.default_shader,
            is_sky: sh.is_sky,
            fog_parms: sh.fog_parms,
        })
    }

    fn default_shader(&self) -> ShaderIndex {
        self.tr.tr.default_shader
    }

    fn begin_lightmaps(&mut self) -> Q3Result<()> {
        // we are about to upload textures
        self.tr.r_sync_render_thread(self.com)?;
        self.tr.tr.lightmaps.clear();
        Ok(())
    }

    fn create_lightmap(&mut self, index: usize, rgba: &[u8], size: usize) -> Q3Result<ImageIndex> {
        let image = self.tr.r_create_image(
            &format!("*lightmap{index}"),
            rgba,
            size as i32,
            size as i32,
            false,
            false,
            crate::qgl::GL_CLAMP,
        )?;
        self.tr.tr.lightmaps.push(image);
        Ok(image)
    }

    fn remap_shader(&mut self, old: &str, new: &str) -> Q3Result<()> {
        self.tr.r_remap_shader(self.com, old, new, "0")
    }

    fn alloc_brush_model(&mut self, bmodel: usize) -> Q3Result<()> {
        // ioq3 fix: ERR_DROP instead of an assert when the models run out
        let Some(index) = self.tr.r_alloc_model() else {
            drop_error!("R_LoadSubmodels: R_AllocModel() failed");
        };
        if let Some(model) = self.tr.tr.models.get_mut(index) {
            model.data = ModelData::Brush(bmodel);
            model.name = format!("*{bmodel}");
        }
        Ok(())
    }
}

// ===========================================================================
// helpers
// ===========================================================================

/// `HSVtoRGB` (for `r_lightmap 2`).
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h * 5.0;
    let i = (h as f64).floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        5 => [v, p, q],
        // ioq3: `out` starts zeroed
        _ => [0.0; 3],
    }
}

/// `R_ColorShiftLightingBytes`: shifts an RGB(A) color by the overbright
/// range the map was lit for, normalizing by color instead of saturating
/// to white. `input[3]` (if present) is copied.
///
/// A negative shift (`r_mapOverBrightBits` below `tr.overbrightBits`,
/// undefined in C) shifts right.
pub fn r_color_shift_lighting_bytes(params: &BspLoadParams, input: &[u8]) -> [u8; 4] {
    let shift = params.map_over_bright_bits - params.overbright_bits;
    let sh = |c: u8| -> i32 {
        let c = c as i32;
        if shift >= 0 {
            c << shift.min(23)
        } else {
            c >> (-shift).min(31)
        }
    };
    let (mut r, mut g, mut b) = (sh(input[0]), sh(input[1]), sh(input[2]));
    if (r | g | b) > 255 {
        let max = r.max(g).max(b);
        r = r * 255 / max;
        g = g * 255 / max;
        b = b * 255 / max;
    }
    let a = input.get(3).copied().unwrap_or(0);
    [r as u8, g as u8, b as u8, a]
}

fn i32_at(b: &[u8], ofs: usize) -> i32 {
    le_i32(b, ofs).unwrap_or(0)
}

fn f32_at(b: &[u8], ofs: usize) -> f32 {
    le_f32(b, ofs).unwrap_or(0.0)
}

fn vec3_at(b: &[u8], ofs: usize) -> Vec3 {
    le_vec3(b, ofs).unwrap_or(Vec3::ZERO)
}

/// The bytes of lump `index`. ERR_DROP if it lies outside the file.
fn lump<'a>(buf: &'a [u8], index: usize, name: &str) -> Q3Result<&'a [u8]> {
    let ofs = i32_at(buf, 8 + index * 8);
    let len = i32_at(buf, 12 + index * 8);
    if ofs < 0 || len < 0 || ofs as usize + len as usize > buf.len() {
        drop_error!("LoadMap: lump {index} out of range in {name}");
    }
    Ok(&buf[ofs as usize..ofs as usize + len as usize])
}

/// The record count of a lump of `size`-byte records ("funny lump size"
/// if it isn't a multiple).
fn records(l: &[u8], size: usize, name: &str) -> Q3Result<usize> {
    if !l.len().is_multiple_of(size) {
        drop_error!("LoadMap: funny lump size in {name}");
    }
    Ok(l.len() / size)
}

/// A `drawVert_t` of the lump (no color shift).
fn draw_vert_at(verts: &[u8], i: usize) -> DrawVert {
    let o = i * DRAWVERT_SIZE;
    DrawVert {
        xyz: vec3_at(verts, o),
        st: [f32_at(verts, o + 12), f32_at(verts, o + 16)],
        lightmap: [f32_at(verts, o + 20), f32_at(verts, o + 24)],
        normal: vec3_at(verts, o + 28),
        color: [verts[o + 40], verts[o + 41], verts[o + 42], verts[o + 43]],
    }
}

/// A `dsurface_t`.
fn dsurface_at(l: &[u8], i: usize) -> DSurface {
    let o = i * DSURFACE_SIZE;
    let int = |k: usize| i32_at(l, o + k * 4);
    DSurface {
        shader_num: int(0),
        fog_num: int(1),
        surface_type: int(2),
        first_vert: int(3),
        num_verts: int(4),
        first_index: int(5),
        num_indexes: int(6),
        lightmap_num: int(7),
        lightmap_x: int(8),
        lightmap_y: int(9),
        lightmap_width: int(10),
        lightmap_height: int(11),
        lightmap_origin: vec3_at(l, o + 48),
        lightmap_vecs: [vec3_at(l, o + 60), vec3_at(l, o + 72), vec3_at(l, o + 84)],
        patch_width: int(24),
        patch_height: int(25),
    }
}

/// Whether `ds` draws with its lightmap: planar faces and patches
/// (triangle soups and flares are lit by vertex).
fn lightmapped_type(ds: &DSurface) -> bool {
    matches!(MapSurfaceType::from_i32(ds.surface_type), MapSurfaceType::Planar | MapSurfaceType::Patch)
}

/// The lightmap block of `ds`, if it has a sane one.
fn lightmap_block(ds: &DSurface) -> Option<lightmap_upsample::Block> {
    let n = |v: i32| usize::try_from(v).ok();
    Some(lightmap_upsample::Block { x: n(ds.lightmap_x)?, y: n(ds.lightmap_y)?, w: n(ds.lightmap_width)?, h: n(ds.lightmap_height)? })
}

/// The lightmap blocks on page `page` of the surfaces lump `surfs`.
fn lightmap_blocks(surfs: &[u8], page: usize) -> Vec<lightmap_upsample::Block> {
    (0..surfs.len() / DSURFACE_SIZE)
        .map(|i| dsurface_at(surfs, i))
        .filter(|ds| ds.lightmap_num == page as i32 && lightmapped_type(ds))
        .filter_map(|ds| lightmap_block(&ds))
        .collect()
}

/// Checks `first..first + num` against a lump of `total` records.
fn range(first: i32, num: i32, total: usize, what: &str) -> Q3Result<std::ops::Range<usize>> {
    if first < 0 || num < 0 || first as usize + num as usize > total {
        drop_error!("LoadMap: bad {what} range ({first}, {num})");
    }
    Ok(first as usize..first as usize + num as usize)
}

// ===========================================================================
// the loader
// ===========================================================================

/// The input lumps of the drawing surfaces.
struct SurfaceLumps<'a> {
    surfs: &'a [u8],
    verts: &'a [u8],
    num_verts: usize,
    indexes: &'a [u8],
    num_indexes: usize,
}

/// `s_worldData` while it is loaded.
struct Loader<'e> {
    w: World,
    name: String,
    p: BspLoadParams,
    env: &'e mut dyn WorldLoadEnv,
}

impl Loader<'_> {
    /// `R_LoadLightmaps`. Our extension: with `lightmap_scale` over 1 the
    /// pages are enlarged and smoothed ([`crate::lightmap_upsample`])
    /// within the blocks of the surfaces lump `surfs`.
    fn load_lightmaps(&mut self, l: &[u8], surfs: &[u8]) -> Q3Result<()> {
        if l.is_empty() {
            return Ok(());
        }
        let size = LIGHTMAP_SIZE * LIGHTMAP_SIZE * 3;
        self.env.begin_lightmaps()?;

        // create all the lightmaps
        let mut num_lightmaps = l.len() / size;
        if num_lightmaps == 1 {
            // C hack: maps with only one lightmap turn up fullbright for
            // some reason; it creates a second one from the bytes after
            // the lump. Here the missing bytes read as black.
            num_lightmaps += 1;
        }

        // in r_vertexLight mode the lightmaps aren't needed at all
        if self.p.vertex_light {
            return Ok(());
        }

        let mut max_intensity: f32 = 0.0;
        let mut image = vec![0u8; LIGHTMAP_SIZE * LIGHTMAP_SIZE * 4];
        for i in 0..num_lightmaps {
            // expand the 24 bit on-disk to 32 bit
            let start = (i * size).min(l.len());
            let src = &l[start..(start + size).min(l.len())];
            let byte = |k: usize| src.get(k).copied().unwrap_or(0);
            for j in 0..LIGHTMAP_SIZE * LIGHTMAP_SIZE {
                let rgb = [byte(j * 3), byte(j * 3 + 1), byte(j * 3 + 2)];
                if self.p.lightmap_mode == 2 {
                    // color code by intensity as development tool
                    let (r, g, b) = (rgb[0] as f32, rgb[1] as f32, rgb[2] as f32);
                    let mut intensity = 0.33f32 * r + 0.685f32 * g + 0.063f32 * b;
                    if intensity > 255.0 {
                        intensity = 1.0;
                    } else {
                        intensity /= 255.0;
                    }
                    if intensity > max_intensity {
                        max_intensity = intensity;
                    }
                    let out = hsv_to_rgb(intensity, 1.00, 0.50);
                    image[j * 4] = (out[0] * 255.0) as i32 as u8;
                    image[j * 4 + 1] = (out[1] * 255.0) as i32 as u8;
                    image[j * 4 + 2] = (out[2] * 255.0) as i32 as u8;
                } else {
                    let c = r_color_shift_lighting_bytes(&self.p, &rgb);
                    image[j * 4..j * 4 + 3].copy_from_slice(&c[..3]);
                }
                image[j * 4 + 3] = 255;
            }
            let scale = self.p.lightmap_scale.clamp(1, 8);
            if scale > 1 {
                let blocks = lightmap_blocks(surfs, i);
                let big = lightmap_upsample::upsample(&image, &blocks, scale);
                self.env.create_lightmap(i, &big, LIGHTMAP_SIZE * scale)?;
            } else {
                self.env.create_lightmap(i, &image, LIGHTMAP_SIZE)?;
            }
        }

        if self.p.lightmap_mode == 2 {
            com_printf!(
                "Brightest lightmap value: {}\n",
                (max_intensity * 255.0) as i32
            );
        }
        Ok(())
    }

    /// `R_LoadShaders`.
    fn load_shaders(&mut self, l: &[u8]) -> Q3Result<()> {
        let count = records(l, DSHADER_SIZE, &self.name)?;
        self.w.shaders = (0..count)
            .map(|i| {
                let o = i * DSHADER_SIZE;
                DShader {
                    shader: le_name(l, o, 64).unwrap_or_default(),
                    surface_flags: i32_at(l, o + 64),
                    content_flags: i32_at(l, o + 68),
                }
            })
            .collect();
        Ok(())
    }

    /// `R_LoadPlanes`.
    fn load_planes(&mut self, l: &[u8]) -> Q3Result<()> {
        let count = records(l, DPLANE_SIZE, &self.name)?;
        self.w.planes = (0..count)
            .map(|i| {
                let o = i * DPLANE_SIZE;
                Plane::new(vec3_at(l, o), f32_at(l, o + 12))
            })
            .collect();
        Ok(())
    }

    /// `R_LoadFogs`.
    fn load_fogs(&mut self, l: &[u8], brushes: &[u8], sides: &[u8]) -> Q3Result<()> {
        let count = records(l, DFOG_SIZE, &self.name)?;

        // fog 0 is "no fog"
        self.w.fogs = vec![Fog::default(); count + 1];
        if count == 0 {
            return Ok(());
        }

        let brushes_count = records(brushes, DBRUSH_SIZE, &self.name)?;
        let sides_count = records(sides, DBRUSHSIDE_SIZE, &self.name)?;
        let num_planes = self.w.planes.len();
        // ioq3-style check: plane numbers of the sides are in range
        let side_plane = |side: usize| -> Q3Result<usize> {
            let p = i32_at(sides, side * DBRUSHSIDE_SIZE);
            if p < 0 || p as usize >= num_planes {
                drop_error!("fog brush plane out of range");
            }
            Ok(p as usize)
        };

        for i in 0..count {
            let o = i * DFOG_SIZE;
            let shader_name = le_name(l, o, 64).unwrap_or_default();
            let brush_num = i32_at(l, o + 64);
            let visible_side = i32_at(l, o + 68);

            let mut out = Fog {
                original_brush_number: brush_num,
                ..Default::default()
            };
            if brush_num < 0 || brush_num as usize >= brushes_count {
                drop_error!("fog brushNumber out of range");
            }
            let first_side = i32_at(brushes, brush_num as usize * DBRUSH_SIZE);
            // C's unsigned compare lets sidesCount < 6 through
            if first_side < 0 || first_side as usize + 6 > sides_count {
                drop_error!("fog brush sideNumber out of range");
            }
            let first_side = first_side as usize;

            // brushes are always sorted with the axial sides first
            for axis in 0..3 {
                let p0 = side_plane(first_side + axis * 2)?;
                let p1 = side_plane(first_side + axis * 2 + 1)?;
                out.bounds[0][axis] = -self.w.planes[p0].dist;
                out.bounds[1][axis] = self.w.planes[p1].dist;
            }

            // get information from the shader for fog parameters
            let shader = self.env.find_shader(&shader_name, LIGHTMAP_NONE)?;
            out.parms = shader.fog_parms;
            let il = self.p.identity_light;
            out.color_int = color_bytes4(
                shader.fog_parms.color[0] * il,
                shader.fog_parms.color[1] * il,
                shader.fog_parms.color[2] * il,
                1.0,
            );
            let d = if shader.fog_parms.depth_for_opaque < 1.0 {
                1.0
            } else {
                shader.fog_parms.depth_for_opaque
            };
            out.tc_scale = 1.0f32 / (d * 8.0);

            // set the gradient vector
            if visible_side == -1 {
                out.has_surface = false;
            } else {
                let side = first_side as i64 + visible_side as i64;
                if side < 0 || side as usize >= sides_count {
                    drop_error!("fog visibleSide out of range");
                }
                let p = side_plane(side as usize)?;
                let plane = self.w.planes[p];
                out.has_surface = true;
                let n = Vec3::ZERO - plane.normal;
                out.surface = [n[0], n[1], n[2], -plane.dist];
            }
            self.w.fogs[i + 1] = out;
        }
        Ok(())
    }

    /// `ShaderForShaderNum` (plus the `r_singleShader` override of the
    /// parse functions).
    fn shader_for_shader_num(
        &mut self,
        shader_num: i32,
        lightmap_num: i32,
    ) -> Q3Result<ShaderIndex> {
        if shader_num < 0 || shader_num as usize >= self.w.shaders.len() {
            drop_error!("ShaderForShaderNum: bad num {shader_num}");
        }
        let mut lightmap_num = lightmap_num;
        if self.p.vertex_light {
            lightmap_num = LIGHTMAP_BY_VERTEX;
        }
        if self.p.fullbright {
            lightmap_num = LIGHTMAP_WHITEIMAGE;
        }
        let name = self.w.shaders[shader_num as usize].shader.clone();
        let sh = self.env.find_shader(&name, lightmap_num)?;
        // if the shader had errors, just use the default shader
        let (index, is_sky) = if sh.default_shader {
            (self.env.default_shader(), false)
        } else {
            (sh.index, sh.is_sky)
        };
        if self.p.single_shader && !is_sky {
            return Ok(self.env.default_shader());
        }
        Ok(index)
    }

    /// `surf->fogIndex = fogNum + 1`, checked against the fog count.
    fn fog_index(&self, fog_num: i32) -> i32 {
        let f = fog_num.wrapping_add(1);
        if f < 0 || f as usize >= self.w.fogs.len() {
            com_dprintf!("WARNING: bad fog number {fog_num}\n");
            return 0;
        }
        f
    }

    /// `ParseFace`.
    fn parse_face(
        &mut self,
        ds: &DSurface,
        sl: &SurfaceLumps,
        surf: &mut MSurface,
    ) -> Q3Result<()> {
        surf.fog_index = self.fog_index(ds.fog_num);
        surf.shader = self.shader_for_shader_num(ds.shader_num, ds.lightmap_num)?;

        let vrange = range(ds.first_vert, ds.num_verts, sl.num_verts, "face vertex")?;
        let mut num_points = vrange.len();
        if num_points > MAX_FACE_POINTS {
            com_printf!("WARNING: MAX_FACE_POINTS exceeded: {num_points}\n");
            num_points = MAX_FACE_POINTS;
            surf.shader = self.env.default_shader();
        }
        let irange = range(ds.first_index, ds.num_indexes, sl.num_indexes, "face index")?;

        let points: Vec<[f32; VERTEXSIZE]> = (0..num_points)
            .map(|i| {
                let v = draw_vert_at(sl.verts, vrange.start + i);
                let color = r_color_shift_lighting_bytes(&self.p, &v.color);
                let mut pt = [0f32; VERTEXSIZE];
                pt[..3].copy_from_slice(&v.xyz.0);
                pt[3] = v.st[0];
                pt[4] = v.st[1];
                pt[5] = v.lightmap[0];
                pt[6] = v.lightmap[1];
                // the color bytes packed into the 8th float, as C does
                pt[7] = f32::from_ne_bytes(color);
                pt
            })
            .collect();

        let mut indices: Vec<i32> = irange.map(|i| i32_at(sl.indexes, i * 4)).collect();
        // Not in C: triangles with indexes past the points (e.g. of a face
        // clamped to MAX_FACE_POINTS) would be read out of bounds; drop
        // them.
        if indices.iter().any(|&i| i < 0 || i as usize >= num_points) {
            com_printf!("WARNING: bad index in face surface\n");
            indices = indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|t| t.iter().all(|&i| i >= 0 && (i as usize) < num_points))
                .flatten()
                .copied()
                .collect();
        }

        // take the plane information from the lightmap vector
        let normal = ds.lightmap_vecs[2];
        let p0 = points
            .first()
            .map_or(Vec3::ZERO, |p| Vec3::new(p[0], p[1], p[2]));
        let cv = SrfSurfaceFace {
            plane: Plane::new(normal, p0.dot(normal)),
            dlight_bits: 0,
            points,
            indices,
        };

        surf.data = SurfaceData::Face(Box::new(cv));
        Ok(())
    }

    /// `ParseMesh`.
    fn parse_mesh(
        &mut self,
        ds: &DSurface,
        sl: &SurfaceLumps,
        surf: &mut MSurface,
    ) -> Q3Result<()> {
        surf.fog_index = self.fog_index(ds.fog_num);
        surf.shader = self.shader_for_shader_num(ds.shader_num, ds.lightmap_num)?;

        // nodraw surfaces may still be around for movement clipping
        if self.w.shaders[ds.shader_num as usize].surface_flags & SURF_NODRAW != 0 {
            surf.data = SurfaceData::Skip;
            return Ok(());
        }

        let (width, height) = (ds.patch_width, ds.patch_height);
        // ioq3-style check (C overflows its MAX_PATCH_SIZE^2 buffer)
        if width < 1
            || height < 1
            || width as usize > MAX_PATCH_SIZE
            || height as usize > MAX_PATCH_SIZE
        {
            drop_error!("ParseMesh: bad size {width}x{height}");
        }
        let num_points = (width * height) as usize;
        let vrange = range(
            ds.first_vert,
            num_points as i32,
            sl.num_verts,
            "patch vertex",
        )?;
        let points: Vec<DrawVert> = vrange
            .map(|i| {
                let mut v = draw_vert_at(sl.verts, i);
                v.color = r_color_shift_lighting_bytes(&self.p, &v.color);
                v
            })
            .collect();

        // pre-tesselate
        let mut grid = r_subdivide_patch_to_grid(
            width as usize,
            height as usize,
            &points,
            self.p.subdivisions,
        );

        // the LOD origin is the center of the group of all curves that must
        // subdivide the same to avoid cracking
        let b0 = ds.lightmap_vecs[0];
        let b1 = b0 + ds.lightmap_vecs[1];
        grid.lod_origin = b1 * 0.5f32;
        grid.lod_radius = (b0 - grid.lod_origin).length();

        surf.data = SurfaceData::Grid(Box::new(grid));
        Ok(())
    }

    /// `ParseTriSurf`.
    fn parse_tri_surf(
        &mut self,
        ds: &DSurface,
        sl: &SurfaceLumps,
        surf: &mut MSurface,
    ) -> Q3Result<()> {
        surf.fog_index = self.fog_index(ds.fog_num);
        surf.shader = self.shader_for_shader_num(ds.shader_num, LIGHTMAP_BY_VERTEX)?;

        let vrange = range(ds.first_vert, ds.num_verts, sl.num_verts, "triangle vertex")?;
        let irange = range(
            ds.first_index,
            ds.num_indexes,
            sl.num_indexes,
            "triangle index",
        )?;
        let num_verts = vrange.len();

        let mut tri = SrfTriangles::default();
        let (mut mins, mut maxs) = clear_bounds();
        tri.verts = vrange
            .map(|i| {
                let mut v = draw_vert_at(sl.verts, i);
                add_point_to_bounds(v.xyz, &mut mins, &mut maxs);
                v.color = r_color_shift_lighting_bytes(&self.p, &v.color);
                v
            })
            .collect();
        tri.bounds = [mins, maxs];

        tri.indexes = Vec::with_capacity(irange.len());
        for i in irange {
            let index = i32_at(sl.indexes, i * 4);
            if index < 0 || index as usize >= num_verts {
                drop_error!("Bad index in triangle surface");
            }
            tri.indexes.push(index);
        }

        surf.data = SurfaceData::Triangles(Box::new(tri));
        Ok(())
    }

    /// `ParseFlare`.
    fn parse_flare(&mut self, ds: &DSurface, surf: &mut MSurface) -> Q3Result<()> {
        surf.fog_index = self.fog_index(ds.fog_num);
        surf.shader = self.shader_for_shader_num(ds.shader_num, LIGHTMAP_BY_VERTEX)?;
        surf.data = SurfaceData::Flare(SrfFlare {
            origin: ds.lightmap_origin,
            color: ds.lightmap_vecs[0],
            normal: ds.lightmap_vecs[2],
        });
        Ok(())
    }

    /// `R_LoadSurfaces`.
    fn load_surfaces(&mut self, surfs: &[u8], verts: &[u8], indexes: &[u8]) -> Q3Result<()> {
        let count = records(surfs, DSURFACE_SIZE, &self.name)?;
        let num_verts = records(verts, DRAWVERT_SIZE, &self.name)?;
        let num_indexes = records(indexes, 4, &self.name)?;
        let sl = SurfaceLumps {
            surfs,
            verts,
            num_verts,
            indexes,
            num_indexes,
        };

        let (mut num_faces, mut num_meshes, mut num_tri_surfs, mut num_flares) = (0, 0, 0, 0);
        let mut surfaces = Vec::with_capacity(count);
        for i in 0..count {
            let ds = dsurface_at(sl.surfs, i);
            let mut out = MSurface::default();
            match MapSurfaceType::from_i32(ds.surface_type) {
                MapSurfaceType::Patch => {
                    self.parse_mesh(&ds, &sl, &mut out)?;
                    num_meshes += 1;
                }
                MapSurfaceType::TriangleSoup => {
                    self.parse_tri_surf(&ds, &sl, &mut out)?;
                    num_tri_surfs += 1;
                }
                MapSurfaceType::Planar => {
                    self.parse_face(&ds, &sl, &mut out)?;
                    num_faces += 1;
                }
                MapSurfaceType::Flare => {
                    self.parse_flare(&ds, &mut out)?;
                    num_flares += 1;
                }
                MapSurfaceType::Bad => drop_error!("Bad surfaceType"),
            }
            surfaces.push(out);
        }

        // PATCH_STITCHING
        r_stitch_all_patches(&mut surfaces);
        r_fix_shared_vertex_lod_error(&mut surfaces);
        // R_MovePatchSurfacesToHunk: the grids are owned already. ioq3 fix:
        // preserve heightLodError as well as widthLodError in the final mesh.
        // The 1.32 height-table memcpy mistakenly writes back to its source.

        com_printf!(
            "...loaded {num_faces} faces, {num_meshes} meshes, {num_tri_surfs} trisurfs, {num_flares} flares\n"
        );
        self.w.surfaces = surfaces;
        Ok(())
    }

    /// `R_LoadMarksurfaces`.
    fn load_marksurfaces(&mut self, l: &[u8]) -> Q3Result<()> {
        let count = records(l, 4, &self.name)?;
        let num_surfaces = self.w.surfaces.len();
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let j = i32_at(l, i * 4);
            if j < 0 || j as usize >= num_surfaces {
                drop_error!("LoadMap: bad surface number in {}", self.name);
            }
            out.push(j as usize);
        }
        self.w.mark_surfaces = out;
        Ok(())
    }

    /// `R_LoadNodesAndLeafs` (and `R_SetParent`).
    fn load_nodes_and_leafs(&mut self, node_lump: &[u8], leaf_lump: &[u8]) -> Q3Result<()> {
        let num_nodes = records(node_lump, DNODE_SIZE, &self.name)?;
        let num_leafs = records(leaf_lump, DLEAF_SIZE, &self.name)?;
        let total = num_nodes + num_leafs;
        if total == 0 {
            drop_error!("LoadMap: no nodes in {}", self.name);
        }
        let mut nodes = Vec::with_capacity(total);

        // load nodes
        for i in 0..num_nodes {
            let o = i * DNODE_SIZE;
            let mut out = MNode {
                contents: CONTENTS_NODE, // differentiate from leafs
                ..Default::default()
            };
            for j in 0..3 {
                out.mins[j] = i32_at(node_lump, o + 12 + j * 4) as f32;
                out.maxs[j] = i32_at(node_lump, o + 24 + j * 4) as f32;
            }
            let p = i32_at(node_lump, o);
            if p < 0 || p as usize >= self.w.planes.len() {
                drop_error!("LoadMap: bad plane number in {}", self.name);
            }
            out.plane = p as usize;
            for (j, c) in out.children.iter_mut().enumerate() {
                let p = i32_at(node_lump, o + 4 + j * 4) as i64;
                let child = if p >= 0 {
                    p
                } else {
                    num_nodes as i64 + (-1 - p)
                };
                if child < 0 || child as usize >= total {
                    drop_error!("LoadMap: bad node child in {}", self.name);
                }
                *c = child as usize;
            }
            nodes.push(out);
        }

        // load leafs
        for i in 0..num_leafs {
            let o = i * DLEAF_SIZE;
            let mut out = MNode::default();
            for j in 0..3 {
                out.mins[j] = i32_at(leaf_lump, o + 8 + j * 4) as f32;
                out.maxs[j] = i32_at(leaf_lump, o + 20 + j * 4) as f32;
            }
            out.cluster = i32_at(leaf_lump, o);
            out.area = i32_at(leaf_lump, o + 4);
            if out.cluster >= self.w.num_clusters {
                self.w.num_clusters = out.cluster + 1;
            }
            let marks = range(
                i32_at(leaf_lump, o + 32),
                i32_at(leaf_lump, o + 36),
                self.w.mark_surfaces.len(),
                "leaf surface",
            )?;
            out.first_mark_surface = marks.start;
            out.num_mark_surfaces = marks.len();
            nodes.push(out);
        }

        // chain descendants (R_SetParent, iteratively; a node reached twice
        // means the file's tree is malformed)
        let mut seen = vec![false; total];
        let mut stack = vec![(0usize, None)];
        while let Some((n, parent)) = stack.pop() {
            if std::mem::replace(&mut seen[n], true) {
                drop_error!("LoadMap: bad node tree in {}", self.name);
            }
            nodes[n].parent = parent;
            if nodes[n].contents != CONTENTS_NODE {
                continue;
            }
            let [c0, c1] = nodes[n].children;
            stack.push((c1, Some(n)));
            stack.push((c0, Some(n)));
        }

        self.w.nodes = nodes;
        self.w.num_decision_nodes = num_nodes;
        Ok(())
    }

    /// `R_LoadSubmodels`.
    fn load_submodels(&mut self, l: &[u8]) -> Q3Result<()> {
        let count = records(l, DMODEL_SIZE, &self.name)?;
        if count == 0 {
            // C dereferences bmodels[0] for the light grid
            drop_error!("LoadMap: no models in {}", self.name);
        }
        for i in 0..count {
            let o = i * DMODEL_SIZE;
            self.env.alloc_brush_model(i)?;
            let surfs = range(
                i32_at(l, o + 24),
                i32_at(l, o + 28),
                self.w.surfaces.len(),
                "model surface",
            )?;
            self.w.bmodels.push(BModel {
                bounds: [vec3_at(l, o), vec3_at(l, o + 12)],
                first_surface: surfs.start,
                num_surfaces: surfs.len(),
            });
        }
        Ok(())
    }

    /// `R_LoadVisibility`. `external` is `tr.externalVisData` (the
    /// collision model's copy of the PVS rows).
    fn load_visibility(&mut self, l: &[u8], external: Option<&[u8]>) -> Q3Result<()> {
        let len = ((self.w.num_clusters.max(0) + 63) & !63) as usize;
        self.w.novis = vec![0xff; len];

        if l.is_empty() {
            return Ok(());
        }
        if l.len() < 8 {
            drop_error!("LoadMap: funny lump size in {}", self.name);
        }
        self.w.num_clusters = i32_at(l, 0);
        self.w.cluster_bytes = i32_at(l, 4);

        // a vis header with more clusters than the leafs: keep novis wide
        // enough for every cluster bit
        let need = (self.w.num_clusters.max(0) as usize).div_ceil(8);
        if self.w.novis.len() < need {
            self.w.novis.resize(need, 0xff);
        }

        // CM_LoadMap should have given us the vis data to share
        self.w.vis = Some(match external {
            Some(v) => v.to_vec(),
            None => l[8..].to_vec(),
        });
        Ok(())
    }

    /// `R_LoadEntities`: keeps the entity string and parses the worldspawn
    /// keys (`gridsize`, `remapshader`, `vertexremapshader`).
    fn load_entities(&mut self, l: &[u8]) -> Q3Result<()> {
        self.w.light_grid_size = Vec3::new(64.0, 64.0, 128.0);

        // store for reference by the cgame
        self.w.entity_string = q3_shared::latin1::decode_cstr(l);
        self.w.entity_parse_point = 0;

        let text = self.w.entity_string.clone();
        let mut p = Parser::new(&self.name, &text);
        let token = p.parse_ext(true);
        if !token.starts_with('{') {
            return Ok(());
        }

        // only parse the world spawn
        loop {
            // parse key
            let keyname = p.parse_ext(true);
            if keyname.is_empty() || keyname.starts_with('}') {
                break;
            }
            // parse value
            let value = p.parse_ext(true);
            if value.is_empty() || value.starts_with('}') {
                break;
            }

            // check for remapping of shaders for vertex lighting
            if keyname.starts_with("vertexremapshader") {
                let Some((old, new)) = value.split_once(';') else {
                    com_printf!("WARNING: no semi colon in vertexshaderremap '{value}'\n");
                    break;
                };
                if self.p.vertex_light {
                    self.env.remap_shader(old, new)?;
                }
                continue;
            }
            // check for remapping of shaders
            if keyname.starts_with("remapshader") {
                let Some((old, new)) = value.split_once(';') else {
                    com_printf!("WARNING: no semi colon in shaderremap '{value}'\n");
                    break;
                };
                self.env.remap_shader(old, new)?;
                continue;
            }
            // check for a different grid size
            if eq_nocase(keyname, "gridsize") {
                // sscanf( value, "%f %f %f", ... ): stops at the first
                // field that doesn't parse
                for (i, f) in value.split_ascii_whitespace().take(3).enumerate() {
                    match scan_float(f) {
                        Some(v) => self.w.light_grid_size[i] = v,
                        None => break,
                    }
                }
                continue;
            }
        }
        Ok(())
    }

    /// `R_LoadLightGrid`.
    fn load_light_grid(&mut self, l: &[u8]) -> Q3Result<()> {
        let w = &mut self.w;
        for i in 0..3 {
            w.light_grid_inverse_size[i] = 1.0f32 / w.light_grid_size[i];
        }

        let w_mins = w.bmodels[0].bounds[0];
        let w_maxs = w.bmodels[0].bounds[1];

        let mut maxs = Vec3::ZERO;
        for i in 0..3 {
            let size = w.light_grid_size[i];
            // float / float, then double ceil/floor and double multiply
            w.light_grid_origin[i] = (size as f64 * ((w_mins[i] / size) as f64).ceil()) as f32;
            maxs[i] = (size as f64 * ((w_maxs[i] / size) as f64).floor()) as f32;
            w.light_grid_bounds[i] = ((maxs[i] - w.light_grid_origin[i]) / size + 1.0) as i32;
        }

        let num_grid_points = w
            .light_grid_bounds
            .iter()
            .map(|&b| b as i64)
            .product::<i64>();

        if w.light_grid_bounds.iter().any(|&b| b <= 0) || l.len() as i64 != num_grid_points * 8 {
            com_printf!("WARNING: light grid mismatch\n");
            w.light_grid_data = Vec::new();
            return Ok(());
        }

        let mut data = l.to_vec();
        // deal with overbright bits
        for i in 0..num_grid_points as usize {
            let a = r_color_shift_lighting_bytes(&self.p, &data[i * 8..i * 8 + 3]);
            data[i * 8..i * 8 + 3].copy_from_slice(&a[..3]);
            let d = r_color_shift_lighting_bytes(&self.p, &data[i * 8 + 3..i * 8 + 6]);
            data[i * 8 + 3..i * 8 + 6].copy_from_slice(&d[..3]);
        }
        self.w.light_grid_data = data;
        Ok(())
    }
}

/// A `%f` conversion of `sscanf`: the longest float prefix of `s`.
fn scan_float(s: &str) -> Option<f32> {
    let mut end = s.len();
    while end > 0 {
        if let Ok(v) = s[..end].parse::<f32>() {
            return Some(v);
        }
        end -= 1;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
    }
    None
}

/// The BSP in `buf` (`maps/<name>.bsp`) parsed into a [`World`]: the
/// body of `RE_LoadWorldMap` after the file is read. `external_vis` is
/// `tr.externalVisData`. Lightmaps, shaders and the brush models are
/// created through `env`.
pub fn r_load_world_data(
    buf: &[u8],
    name: &str,
    params: &BspLoadParams,
    external_vis: Option<&[u8]>,
    env: &mut dyn WorldLoadEnv,
) -> Q3Result<World> {
    let mut world = World {
        name: name.to_owned(),
        base_name: strip_extension(skip_path(name)).to_owned(),
        ..Default::default()
    };

    if buf.len() < DHEADER_SIZE {
        drop_error!("RE_LoadWorldMap: {name} is too short");
    }
    let version = i32_at(buf, 4);
    if version != BSP_VERSION {
        drop_error!(
            "RE_LoadWorldMap: {name} has wrong version number ({version} should be {BSP_VERSION})"
        );
    }
    world.data_size = buf.len() as i32;

    let lumps: Vec<&[u8]> = (0..HEADER_LUMPS)
        .map(|i| lump(buf, i, name))
        .collect::<Q3Result<_>>()?;

    let mut ld = Loader {
        w: world,
        name: name.to_owned(),
        p: *params,
        env,
    };

    // load into heap
    ld.load_shaders(lumps[LUMP_SHADERS])?;
    ld.load_lightmaps(lumps[LUMP_LIGHTMAPS], lumps[LUMP_SURFACES])?;
    ld.load_planes(lumps[LUMP_PLANES])?;
    ld.load_fogs(
        lumps[LUMP_FOGS],
        lumps[LUMP_BRUSHES],
        lumps[LUMP_BRUSHSIDES],
    )?;
    ld.load_surfaces(
        lumps[LUMP_SURFACES],
        lumps[LUMP_DRAWVERTS],
        lumps[LUMP_DRAWINDEXES],
    )?;
    ld.load_marksurfaces(lumps[LUMP_LEAFSURFACES])?;
    ld.load_nodes_and_leafs(lumps[LUMP_NODES], lumps[LUMP_LEAFS])?;
    ld.load_submodels(lumps[LUMP_MODELS])?;
    ld.load_visibility(lumps[LUMP_VISIBILITY], external_vis)?;
    ld.load_entities(lumps[LUMP_ENTITIES])?;
    ld.load_light_grid(lumps[LUMP_LIGHTGRID])?;

    Ok(ld.w)
}

// ===========================================================================
// patch stitching and LOD error sharing
// ===========================================================================

/// `fabs(a - b) > .1` for any component.
fn far_apart(a: Vec3, b: Vec3) -> bool {
    (0..3).any(|i| ((a[i] - b[i]).abs() as f64) > 0.1)
}

/// `fabs(a - b) < .01` for all components.
fn same_point(a: Vec3, b: Vec3) -> bool {
    (0..3).all(|i| ((a[i] - b[i]).abs() as f64) < 0.01)
}

fn grid_of(s: &MSurface) -> Option<&SrfGridMesh> {
    match &s.data {
        SurfaceData::Grid(g) => Some(g),
        _ => None,
    }
}

fn grid_of_mut(s: &mut MSurface) -> Option<&mut SrfGridMesh> {
    match &mut s.data {
        SurfaceData::Grid(g) => Some(g),
        _ => None,
    }
}

/// One edge of a grid: the vertex at step `k` is
/// `verts[offset + k * stride]`, for `k < len`.
#[derive(Clone, Copy)]
struct Edge {
    offset: usize,
    stride: usize,
    len: usize,
}

impl Edge {
    /// Edge `n` (0 = first, 1 = last) along the width (a row) or the
    /// height (a column).
    fn of(grid: &SrfGridMesh, along_width: bool, n: usize) -> Edge {
        if along_width {
            Edge {
                offset: if n == 1 {
                    (grid.height - 1) * grid.width
                } else {
                    0
                },
                stride: 1,
                len: grid.width,
            }
        } else {
            Edge {
                offset: if n == 1 { grid.width - 1 } else { 0 },
                stride: grid.width,
                len: grid.height,
            }
        }
    }

    fn at(&self, grid: &SrfGridMesh, k: usize) -> Vec3 {
        grid.verts[self.offset + k * self.stride].xyz
    }
}

/// `R_MergedWidthPoints` / `R_MergedHeightPoints`: true if two interior
/// points of the edge coincide.
fn merged_points(grid: &SrfGridMesh, e: Edge) -> bool {
    let end = e.len.saturating_sub(1);
    for i in 1..end {
        for j in i + 1..end {
            if !far_apart(e.at(grid, i), e.at(grid, j)) {
                return true;
            }
        }
    }
    false
}

/// `R_MergedWidthPoints`: there are grid points merged on a width edge
/// starting at vertex `offset`.
pub fn r_merged_width_points(grid: &SrfGridMesh, offset: usize) -> bool {
    merged_points(
        grid,
        Edge {
            offset,
            stride: 1,
            len: grid.width,
        },
    )
}

/// `R_MergedHeightPoints`: as [`r_merged_width_points`] for a height edge.
pub fn r_merged_height_points(grid: &SrfGridMesh, offset: usize) -> bool {
    merged_points(
        grid,
        Edge {
            offset,
            stride: grid.width,
            len: grid.height,
        },
    )
}

/// Same LOD group: exactly the same LOD radius and origin.
fn same_lod_group(a: &SrfGridMesh, b: &SrfGridMesh) -> bool {
    a.lod_radius == b.lod_radius && a.lod_origin == b.lod_origin
}

/// `(&surfaces[a] grid, &mut surfaces[b] grid)` for `a != b`.
fn two_grids(surfaces: &mut [MSurface], a: usize, b: usize) -> (&SrfGridMesh, &mut SrfGridMesh) {
    assert_ne!(a, b);
    let (sa, sb) = if a < b {
        let (lo, hi) = surfaces.split_at_mut(b);
        (&lo[a], &mut hi[0])
    } else {
        let (lo, hi) = surfaces.split_at_mut(a);
        (&hi[0], &mut lo[b])
    };
    (grid_of(sa).expect("grid"), grid_of_mut(sb).expect("grid"))
}

/// `R_FixSharedVertexLodError_r`: gives the points of the grids of
/// `grid1`'s LOD group that coincide with its edge points the same LOD
/// error. Never syncs through grid edges with merged points.
#[allow(clippy::needless_range_loop)] // indexes as in C
fn r_fix_shared_vertex_lod_error_r(surfaces: &mut [MSurface], start: usize, grid1: usize) {
    for j in start..surfaces.len() {
        let Some(grid2) = grid_of(&surfaces[j]) else {
            continue;
        };
        // the LOD errors are already fixed for this patch
        if grid2.lod_fixed == 2 {
            continue;
        }
        let Some(g1) = grid_of(&surfaces[grid1]) else {
            return;
        };
        if !same_lod_group(g1, grid2) {
            continue;
        }

        let mut touch = false;
        {
            let (g1, g2) = two_grids(surfaces, grid1, j);
            for along1 in [true, false] {
                for n in 0..2 {
                    let e1 = Edge::of(g1, along1, n);
                    if merged_points(g1, e1) {
                        continue;
                    }
                    let err1 = if along1 {
                        &g1.width_lod_error
                    } else {
                        &g1.height_lod_error
                    };
                    for k in 1..e1.len.saturating_sub(1) {
                        let p1 = e1.at(g1, k);
                        for along2 in [true, false] {
                            for m in 0..2 {
                                let e2 = Edge::of(g2, along2, m);
                                if merged_points(g2, e2) {
                                    continue;
                                }
                                for l in 1..e2.len.saturating_sub(1) {
                                    if far_apart(p1, e2.at(g2, l)) {
                                        continue;
                                    }
                                    // the points are equal and should
                                    // have the same lod error
                                    if along2 {
                                        g2.width_lod_error[l] = err1[k];
                                    } else {
                                        g2.height_lod_error[l] = err1[k];
                                    }
                                    touch = true;
                                }
                            }
                        }
                    }
                }
            }
            if touch {
                g2.lod_fixed = 2;
            }
        }
        if touch {
            r_fix_shared_vertex_lod_error_r(surfaces, start, j);
        }
    }
}

/// `R_FixSharedVertexLodError`. Assumes the patches of a LOD group are
/// stitched together at the highest LOD.
pub fn r_fix_shared_vertex_lod_error(surfaces: &mut [MSurface]) {
    for i in 0..surfaces.len() {
        let Some(grid1) = grid_of_mut(&mut surfaces[i]) else {
            continue;
        };
        if grid1.lod_fixed != 0 {
            continue;
        }
        grid1.lod_fixed = 2;
        // recursively fix other patches in the same LOD group
        r_fix_shared_vertex_lod_error_r(surfaces, i + 1, i);
    }
}

/// `R_StitchPatches`: inserts one row or column into grid `grid2num` where
/// an edge of grid `grid1num` has a point its matching edge lacks. True if
/// it did.
///
/// Where C reads the LOD error one past the end of grid1's table (the
/// backward edge walks use `lodError[k + 1]` with `k = len - 1`), the error
/// of the inserted point (`k - 1`) is used.
pub fn r_stitch_patches(surfaces: &mut [MSurface], grid1num: usize, grid2num: usize) -> bool {
    let Some(grid1) = grid_of(&surfaces[grid1num]).cloned() else {
        return false;
    };
    // (along the width, walking backwards), in C's order
    for (along1, backward) in [(true, false), (false, false), (true, true), (false, true)] {
        for n in 0..2 {
            let e1 = Edge::of(&grid1, along1, n);
            if merged_points(&grid1, e1) {
                continue;
            }
            let err1 = if along1 {
                &grid1.width_lod_error
            } else {
                &grid1.height_lod_error
            };
            // (k, the other end, the point in between, its LOD error)
            let steps: Vec<(usize, usize, usize, f32)> = if backward {
                (2..e1.len)
                    .rev()
                    .step_by(2)
                    .map(|k| {
                        (
                            k,
                            k - 2,
                            k - 1,
                            err1.get(k + 1).copied().unwrap_or(err1[k - 1]),
                        )
                    })
                    .collect()
            } else {
                (0..e1.len.saturating_sub(2))
                    .step_by(2)
                    .map(|k| (k, k + 2, k + 1, err1[k + 1]))
                    .collect()
            };
            for (k, k2, kmid, err) in steps {
                let (pa, pb, pmid) = (e1.at(&grid1, k), e1.at(&grid1, k2), e1.at(&grid1, kmid));
                let Some(grid2) = grid_of(&surfaces[grid2num]) else {
                    return false;
                };
                // a column into grid2 (matching one of its width edges),
                // then a row (matching a height edge)
                for along2 in [true, false] {
                    let full = if along2 { grid2.width } else { grid2.height };
                    if full >= MAX_GRID_SIZE {
                        continue;
                    }
                    for m in 0..2 {
                        let e2 = Edge::of(grid2, along2, m);
                        for l in 0..e2.len.saturating_sub(1) {
                            if far_apart(pa, e2.at(grid2, l)) {
                                continue;
                            }
                            if far_apart(pb, e2.at(grid2, l + 1)) {
                                continue;
                            }
                            if same_point(e2.at(grid2, l), e2.at(grid2, l + 1)) {
                                continue;
                            }
                            // found a highest LoD crack between two patches
                            let new = if along2 {
                                // insert column right after column l
                                let row = if m == 1 { grid2.height - 1 } else { 0 };
                                r_grid_insert_column(grid2, l + 1, row, pmid, err)
                            } else {
                                // insert row right after row l
                                let column = if m == 1 { grid2.width - 1 } else { 0 };
                                r_grid_insert_row(grid2, l + 1, column, pmid, err)
                            };
                            // ioq3 fix: a failed insert stops the stitching
                            let Some(mut new) = new else {
                                return false;
                            };
                            new.lod_stitched = 0;
                            surfaces[grid2num].data = SurfaceData::Grid(Box::new(new));
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// `R_TryStitchingPatch`: stitches the patches of `grid1num`'s LOD group
/// to it at the highest LOD. Only single missing vertex cracks are fixed.
/// Returns the number of stitches.
pub fn r_try_stitching_patch(surfaces: &mut [MSurface], grid1num: usize) -> i32 {
    let mut numstitches = 0;
    for j in 0..surfaces.len() {
        let (Some(grid1), Some(grid2)) = (grid_of(&surfaces[grid1num]), grid_of(&surfaces[j]))
        else {
            continue;
        };
        if !same_lod_group(grid1, grid2) {
            continue;
        }
        while r_stitch_patches(surfaces, grid1num, j) {
            numstitches += 1;
        }
    }
    numstitches
}

/// `R_StitchAllPatches`.
pub fn r_stitch_all_patches(surfaces: &mut [MSurface]) {
    let mut numstitches = 0;
    loop {
        let mut stitched = false;
        for i in 0..surfaces.len() {
            let Some(grid1) = grid_of_mut(&mut surfaces[i]) else {
                continue;
            };
            if grid1.lod_stitched != 0 {
                continue;
            }
            grid1.lod_stitched = 1;
            stitched = true;
            numstitches += r_try_stitching_patch(surfaces, i);
        }
        if !stitched {
            break;
        }
    }
    com_printf!("stitched {numstitches} LoD cracks\n");
}

// ===========================================================================
// the renderer API
// ===========================================================================

impl TrRenderer {
    /// The [`BspLoadParams`] of the current cvars.
    pub fn bsp_load_params(&self) -> BspLoadParams {
        let c = &self.cvars;
        BspLoadParams {
            map_over_bright_bits: c.r_map_over_bright_bits.integer(),
            overbright_bits: self.tr.overbright_bits,
            vertex_light: c.r_vertex_light.integer() != 0
                || self.gl_config.hardware_type == GLHW_PERMEDIA2,
            fullbright: c.r_fullbright.integer() != 0,
            single_shader: c.r_single_shader.integer() != 0,
            lightmap_mode: c.r_lightmap.integer(),
            subdivisions: c.r_subdivisions.value(),
            identity_light: self.tr.identity_light,
            lightmap_scale: self.backend.as_ref().map_or(1, |b| b.lightmap_scale()),
        }
    }

    /// `RE_LoadWorldMap`: loads `name` (e.g. `maps/q3dm17.bsp`) into
    /// `tr.world`, creating its lightmaps and shaders. ERR_DROP if a world
    /// is already loaded, the file is missing or has the wrong version.
    pub fn re_load_world_map(&mut self, com: &mut Common, name: &str) -> Q3Result<()> {
        if self.tr.world_map_loaded {
            drop_error!("ERROR: attempted to redundantly load world map");
        }

        // default sun direction, if a sky shader doesn't override it
        let mut sun = Vec3::new(0.45f32, 0.3f32, 0.9f32);
        sun.normalize();
        self.tr.sun_direction = sun;

        self.tr.world_map_loaded = true;

        // load it
        let Some(buffer) = com.fs.read_file(name) else {
            drop_error!("RE_LoadWorldMap: {name} not found");
        };

        // clear tr.world so if the level fails to load, the next try will
        // not look at the partially loaded version
        self.tr.world = None;
        self.tr.probes = Default::default();

        // our extension: decode the map's images on every core first
        self.prefetch_world_images(com, &buffer);

        let params = self.bsp_load_params();
        let external = self.tr.external_vis_data.take();
        let result = {
            let mut env = TrLoadEnv { tr: self, com };
            r_load_world_data(&buffer, name, &params, external.as_deref(), &mut env)
        };
        self.tr.external_vis_data = external;
        // what the map didn't use
        self.image_mod.prefetched.clear();
        self.image_mod.prefetched_plans.clear();

        // only set tr.world now that we know the entire level has loaded
        // properly
        self.tr.world = Some(Box::new(result?));
        // our extension: bounced light
        self.bounce_light(&buffer, &params);
        // our extension: the static props
        self.r_register_props(com)

    }

    /// Our extension: bakes the bounced static light into the world just
    /// loaded from `buf` when the back end asks for it
    /// ([`crate::light_bounce`]), and uploads the lightmaps again.
    fn bounce_light(&mut self, buf: &[u8], params: &BspLoadParams) {
        let Some(bp) = self.backend.as_ref().and_then(|b| b.light_bounce()) else { return };
        if params.vertex_light || params.fullbright || params.lightmap_mode != 0 || bp.bounces == 0 {
            return;
        }
        let Some(world) = self.tr.world.as_deref() else { return };
        let (Ok(lightmaps), Ok(surfs)) = (lump(buf, LUMP_LIGHTMAPS, &world.name), lump(buf, LUMP_SURFACES, &world.name)) else { return };
        let pages = (lightmaps.len() / (LIGHTMAP_SIZE * LIGHTMAP_SIZE * 3)).min(self.tr.lightmaps.len());
        let lightmaps = &lightmaps[..pages * LIGHTMAP_SIZE * LIGHTMAP_SIZE * 3];
        let blocks: Vec<_> = (0..pages).map(|p| lightmap_blocks(surfs, p)).collect();
        let start = std::time::Instant::now();
        let input = crate::light_bounce::BounceInput {
            world,
            shaders: &self.tr.shaders,
            images: &self.tr.images,
            lightmaps,
            blocks: &blocks,
            map_over_bright_bits: params.map_over_bright_bits,
            overbright_bits: params.overbright_bits,
        };
        let out = crate::light_bounce::bake(&input, &bp);
        com_printf!(
            "light bounce: {} texels, {} vertices, {} grid points, {:.1}M rays, {:.2} seconds\n",
            out.texels,
            out.vertices,
            out.grid_points,
            out.rays as f64 / 1e6,
            start.elapsed().as_secs_f64()
        );
        let scale = params.lightmap_scale.clamp(1, 8);
        for (i, page) in out.pages.iter().enumerate() {
            let Some(&image) = self.tr.lightmaps.get(i) else { break };
            let (rgba, size) = if scale > 1 { (lightmap_upsample::upsample(page, &blocks[i], scale), LIGHTMAP_SIZE * scale) } else { (page.clone(), LIGHTMAP_SIZE) };
            if let Some(b) = self.backend.as_mut() {
                b.update_image(image, size as i32, size as i32, &rgba);
            }
        }
        let Some(world) = self.tr.world.as_deref_mut() else { return };
        if let Some(grid) = out.grid {
            world.light_grid_data = grid;
        }
        for (s, colors) in out.vertex_colors {
            let set = |c: &mut [u8; 4], k: usize| {
                if let Some(n) = colors.get(k) {
                    c[..3].copy_from_slice(n);
                }
            };
            match world.surfaces.get_mut(s).map(|s| &mut s.data) {
                Some(SurfaceData::Triangles(t)) => t.verts.iter_mut().enumerate().for_each(|(k, v)| set(&mut v.color, k)),
                Some(SurfaceData::Grid(g)) => g.verts.iter_mut().enumerate().for_each(|(k, v)| set(&mut v.color, k)),
                Some(SurfaceData::Face(f)) => f.points.iter_mut().enumerate().for_each(|(k, p)| {
                    let mut c = p[7].to_ne_bytes();
                    set(&mut c, k);
                    p[7] = f32::from_ne_bytes(c);
                }),
                _ => {}
            }
        }
    }

    /// `RE_SetWorldVisData`: the collision model's PVS, used instead of the
    /// BSP's own visibility lump when present.
    pub fn re_set_world_vis_data(&mut self, vis: &[u8]) {
        self.tr.external_vis_data = Some(vis.to_vec());
    }

    /// `R_GetEntityToken`: the next token of the world's entity string
    /// (`COM_Parse`); `None` at the end.
    ///
    /// ioq3 fix: only the end of the text ends the walk (1.32 also stops
    /// at an empty quoted token). At the end the walk restarts from the
    /// beginning.
    pub fn r_get_entity_token(&mut self) -> Option<String> {
        let w = self.tr.world.as_deref_mut()?;
        let start = w.entity_parse_point.min(w.entity_string.len());
        let rest = &w.entity_string[start..];
        let mut p = Parser::new("entities", rest);
        let token = p.parse().to_owned();
        match p.position() {
            None if token.is_empty() => {
                w.entity_parse_point = 0;
                None
            }
            None => {
                w.entity_parse_point = w.entity_string.len();
                Some(token)
            }
            Some(ofs) => {
                w.entity_parse_point = start + ofs;
                Some(token)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A [`WorldLoadEnv`] without GL: shader `i` is the `i`th distinct
    /// (name, lightmap) looked up; nothing is a default or sky shader.
    #[derive(Default)]
    pub(crate) struct MockEnv {
        pub shaders: Vec<(String, i32)>,
        pub lightmaps: usize,
        /// The side of each lightmap page created.
        pub lightmap_sizes: Vec<usize>,
        pub models: Vec<usize>,
        pub remaps: Vec<(String, String)>,
    }

    impl WorldLoadEnv for MockEnv {
        fn find_shader(&mut self, name: &str, lightmap_index: i32) -> Q3Result<ShaderInfo> {
            let key = (name.to_owned(), lightmap_index);
            let index = match self.shaders.iter().position(|s| *s == key) {
                Some(i) => i,
                None => {
                    self.shaders.push(key);
                    self.shaders.len() - 1
                }
            };
            Ok(ShaderInfo {
                index: index + 1,
                ..Default::default()
            })
        }
        fn default_shader(&self) -> ShaderIndex {
            0
        }
        fn begin_lightmaps(&mut self) -> Q3Result<()> {
            self.lightmaps = 0;
            Ok(())
        }
        fn create_lightmap(&mut self, index: usize, rgba: &[u8], size: usize) -> Q3Result<ImageIndex> {
            assert_eq!(index, self.lightmaps);
            assert_eq!(rgba.len(), size * size * 4);
            self.lightmaps += 1;
            self.lightmap_sizes.push(size);
            Ok(100 + index)
        }
        fn remap_shader(&mut self, old: &str, new: &str) -> Q3Result<()> {
            self.remaps.push((old.to_owned(), new.to_owned()));
            Ok(())
        }
        fn alloc_brush_model(&mut self, bmodel: usize) -> Q3Result<()> {
            self.models.push(bmodel);
            Ok(())
        }
    }

    /// `maps/<map>.bsp` from the retail pak0.pk3, if present.
    pub(crate) fn retail_bsp(map: &str) -> Option<Vec<u8>> {
        let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../Quake-III-Arena/build/baseq3/pak0.pk3");
        let zip = q3_common::fs::pk3::ZipArchive::open(&pak).ok()?;
        let e = zip.find(&format!("maps/{map}.bsp"))?;
        zip.read(e).ok()
    }

    /// q3dm17 loaded with the mock environment.
    pub(crate) fn load_q3dm17() -> Option<(World, MockEnv)> {
        let buf = retail_bsp("q3dm17")?;
        let mut env = MockEnv::default();
        let w = r_load_world_data(
            &buf,
            "maps/q3dm17.bsp",
            &BspLoadParams::default(),
            None,
            &mut env,
        )
        .expect("load q3dm17");
        Some((w, env))
    }

    /// Smoothed lightmaps (`lightmap_scale`) on retail maps: every page
    /// is made 4x larger.
    #[test]
    fn smoothed_lightmaps_of_retail_maps() {
        let p = BspLoadParams { lightmap_scale: 4, ..BspLoadParams::default() };
        for map in ["q3dm1", "q3dm7", "q3dm17", "q3tourney2"] {
            let Some(buf) = retail_bsp(map) else {
                continue;
            };
            let mut env = MockEnv::default();
            r_load_world_data(&buf, &format!("maps/{map}.bsp"), &p, None, &mut env).expect(map);
            assert!(env.lightmap_sizes.len() > 1);
            assert!(env.lightmap_sizes.iter().all(|&s| s == 4 * LIGHTMAP_SIZE), "{map}");
        }
    }

    #[test]
    fn color_shift() {
        let p = BspLoadParams::default(); // shift 1
        assert_eq!(
            r_color_shift_lighting_bytes(&p, &[10, 20, 30, 40]),
            [20, 40, 60, 40]
        );
        // normalized by color, not saturated
        assert_eq!(
            r_color_shift_lighting_bytes(&p, &[255, 128, 0]),
            [255, 128, 0, 0]
        );
        assert_eq!(
            r_color_shift_lighting_bytes(&p, &[200, 100, 50]),
            [255, 127, 63, 0]
        );
        let p0 = BspLoadParams {
            overbright_bits: 2,
            ..p
        };
        assert_eq!(
            r_color_shift_lighting_bytes(&p0, &[10, 20, 30]),
            [10, 20, 30, 0]
        );
    }

    #[test]
    fn hsv() {
        assert_eq!(hsv_to_rgb(0.0, 1.0, 0.5), [0.5, 0.0, 0.0]);
        assert_eq!(hsv_to_rgb(1.0, 1.0, 0.5), [0.5, 0.0, 0.5]);
    }

    #[test]
    fn bad_files() {
        let mut env = MockEnv::default();
        let p = BspLoadParams::default();
        assert!(r_load_world_data(&[0; 10], "x", &p, None, &mut env).is_err());
        let mut buf = vec![0u8; DHEADER_SIZE];
        buf[4..8].copy_from_slice(&45i32.to_le_bytes());
        assert!(r_load_world_data(&buf, "x", &p, None, &mut env).is_err());
        buf[4..8].copy_from_slice(&BSP_VERSION.to_le_bytes());
        // a lump past the end
        buf[8..12].copy_from_slice(&1000i32.to_le_bytes());
        buf[12..16].copy_from_slice(&4i32.to_le_bytes());
        assert!(r_load_world_data(&buf, "x", &p, None, &mut env).is_err());
        // all lumps empty: no nodes
        buf[8..16].fill(0);
        assert!(r_load_world_data(&buf, "x", &p, None, &mut env).is_err());
    }

    #[test]
    fn q3dm17() {
        let Some((w, env)) = load_q3dm17() else {
            return;
        };
        assert_eq!(w.base_name, "q3dm17");
        // compare with the collision model's view of the same file
        let buf = retail_bsp("q3dm17").unwrap();
        let lump_len = |i: usize| i32_at(&buf, 12 + i * 8) as usize;
        assert_eq!(w.shaders.len(), lump_len(LUMP_SHADERS) / DSHADER_SIZE);
        assert_eq!(w.planes.len(), lump_len(LUMP_PLANES) / DPLANE_SIZE);
        assert_eq!(w.surfaces.len(), lump_len(LUMP_SURFACES) / DSURFACE_SIZE);
        let num_nodes = lump_len(LUMP_NODES) / DNODE_SIZE;
        let num_leafs = lump_len(LUMP_LEAFS) / DLEAF_SIZE;
        assert_eq!(w.num_decision_nodes, num_nodes);
        assert_eq!(w.nodes.len(), num_nodes + num_leafs);
        assert_eq!(w.mark_surfaces.len(), lump_len(LUMP_LEAFSURFACES) / 4);
        assert_eq!(env.lightmaps, lump_len(LUMP_LIGHTMAPS) / (128 * 128 * 3));
        assert!(env.lightmaps > 1);
        assert_eq!(env.models.len(), w.bmodels.len());
        assert_eq!(w.bmodels[0].first_surface, 0);
        assert!(!w.fogs.is_empty());

        let count = |t: crate::SurfaceType| {
            w.surfaces
                .iter()
                .filter(|s| s.data.surface_type() == t)
                .count()
        };
        let faces = count(crate::SurfaceType::Face);
        let grids = count(crate::SurfaceType::Grid);
        let tris = count(crate::SurfaceType::Triangles);
        let skips = count(crate::SurfaceType::Skip);
        assert!(faces > 1000, "{faces} faces");
        assert!(grids > 10, "{grids} grids");
        assert!(tris > 0, "{tris} trisurfs");
        assert_eq!(
            faces + grids + tris + skips + count(crate::SurfaceType::Flare),
            w.surfaces.len()
        );
        assert_eq!(count(crate::SurfaceType::Bad), 0);

        // tessellated patches are sane
        for s in &w.surfaces {
            if let SurfaceData::Grid(g) = &s.data {
                assert!(g.width >= 2 && g.height >= 1 && g.width <= MAX_GRID_SIZE);
                assert!(g.height <= MAX_GRID_SIZE);
                assert_eq!(g.verts.len(), g.width * g.height);
                assert_eq!(g.width_lod_error.len(), g.width);
                assert_eq!(g.height_lod_error.len(), g.height);
                assert_eq!(g.lod_fixed, 2);
                assert_eq!(g.lod_stitched, 1);
                for v in &g.verts {
                    for i in 0..3 {
                        assert!(v.xyz[i] >= g.mesh_bounds[0][i] && v.xyz[i] <= g.mesh_bounds[1][i]);
                    }
                    let l = v.normal.length();
                    assert!(l == 0.0 || (l - 1.0).abs() < 1e-3, "normal {l}");
                }
            }
            if let SurfaceData::Face(f) = &s.data {
                assert!(f.points.len() <= MAX_FACE_POINTS);
                assert!(f.indices.len() % 3 == 0);
                assert!((f.plane.normal.length() - 1.0).abs() < 1e-3);
            }
        }

        // the tree: parents are consistent; only leaves q3map left
        // unreferenced have none (20 in q3dm17)
        assert_eq!(w.nodes[0].parent, None);
        let mut orphans = 0usize;
        for (i, n) in w.nodes.iter().enumerate().skip(1) {
            match n.parent {
                Some(parent) => assert!(w.nodes[parent].children.contains(&i)),
                None => {
                    assert!(i >= w.num_decision_nodes, "orphan node {i}");
                    orphans += 1;
                }
            }
        }
        assert!(orphans < w.nodes.len() - w.num_decision_nodes);
        {}
        assert!(w.num_clusters > 0);
        let vis = w.vis.as_ref().expect("vis");
        assert!(vis.len() >= (w.num_clusters * w.cluster_bytes) as usize);

        // light grid
        assert!(!w.light_grid_data.is_empty());
        let n: i32 = w.light_grid_bounds.iter().product();
        assert_eq!(w.light_grid_data.len(), n as usize * 8);
        assert!(w.entity_string.contains("worldspawn"));
    }

    #[test]
    fn entity_tokens() {
        let Some((w, _)) = load_q3dm17() else {
            return;
        };
        let mut r = TrRenderer::new(Box::new(crate::tr_world::tests::NoWindow));
        r.tr.world = Some(Box::new(w));
        assert_eq!(r.r_get_entity_token().as_deref(), Some("{"));
        let mut n = 1;
        while r.r_get_entity_token().is_some() {
            n += 1;
        }
        assert!(n > 100);
        // wraps around to the start
        assert_eq!(r.r_get_entity_token().as_deref(), Some("{"));
    }

    /// A grid of `rows` (each a row of points), in one LOD group.
    fn grid(rows: &[&[(f32, f32)]]) -> MSurface {
        let width = rows[0].len();
        let verts = rows
            .iter()
            .flat_map(|r| r.iter())
            .map(|&(x, y)| DrawVert {
                xyz: Vec3::new(x, y, 0.0),
                ..Default::default()
            })
            .collect();
        MSurface {
            data: SurfaceData::Grid(Box::new(SrfGridMesh {
                width,
                height: rows.len(),
                width_lod_error: vec![0.25; width],
                height_lod_error: vec![0.5; rows.len()],
                verts,
                lod_radius: 10.0,
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    #[test]
    fn stitching() {
        // grid 0 has a point at x = 1 on the edge it shares with grid 1,
        // which lacks it: a column is inserted into grid 1
        let mut surfaces = vec![
            grid(&[
                &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)],
                &[(0.0, 1.0), (1.0, 1.0), (2.0, 1.0)],
            ]),
            grid(&[&[(0.0, 0.0), (2.0, 0.0)], &[(0.0, -1.0), (2.0, -1.0)]]),
            MSurface::default(),
        ];
        r_stitch_all_patches(&mut surfaces);
        let g = grid_of(&surfaces[1]).unwrap();
        assert_eq!((g.width, g.height), (3, 2));
        assert_eq!(g.verts[1].xyz, Vec3::new(1.0, 0.0, 0.0));
        // the new column of the other row is the midpoint
        assert_eq!(g.verts[4].xyz, Vec3::new(1.0, -1.0, 0.0));
        assert_eq!(g.width_lod_error, vec![0.25; 3]);
        assert_eq!(g.lod_radius, 10.0);
        assert_eq!(grid_of(&surfaces[0]).unwrap().width, 3);

        // then the shared points get the same LOD error
        if let SurfaceData::Grid(g) = &mut surfaces[0].data {
            g.width_lod_error[1] = 0.75;
        }
        r_fix_shared_vertex_lod_error(&mut surfaces);
        let g = grid_of(&surfaces[1]).unwrap();
        assert_eq!(g.width_lod_error[1], 0.75);
        assert_eq!(g.lod_fixed, 2);

        // a different LOD group is left alone
        let mut surfaces = vec![
            grid(&[
                &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)],
                &[(0.0, 1.0), (1.0, 1.0), (2.0, 1.0)],
            ]),
            grid(&[&[(0.0, 0.0), (2.0, 0.0)], &[(0.0, -1.0), (2.0, -1.0)]]),
        ];
        if let SurfaceData::Grid(g) = &mut surfaces[1].data {
            g.lod_radius = 11.0;
        }
        r_stitch_all_patches(&mut surfaces);
        assert_eq!(grid_of(&surfaces[1]).unwrap().width, 2);
    }
}
