//! Standard q3map 1.0s light stage. Experimental lightv.c and soundv.c
//! implement separate volume-lighting modes and are intentionally excluded.
//! lightmaps.c allocates atlas rectangles in the BSP stage; here TraceLtm
//! consumes those rectangles. CreateFilters returns immediately in 1.0s.
use crate::bspfile::surfaceflags::*;
use crate::{
    Error, Result, Vec3,
    bsp::{Bsp, Mesh, MeshTables, ShaderInfo, fp::*},
    bspfile::*,
    cmdlib::GameDirs,
    imagelib::{self, Image},
    polylib::Winding,
    threads::Threads,
};
use std::{path::Path, sync::OnceLock};
mod bounce;
mod dirt;
mod lights;
mod samples;
mod trace;
mod validate;
use lights::Light;
use trace::{Tracer, Work};
struct Options {
    threads: Threads,
    extra: bool,
    wide: bool,
    sample: i32,
    area: f32,
    point: f32,
    nogrid: bool,
    novertex: bool,
    notrace: bool,
    patch: bool,
    nosurf: bool,
    border: bool,
    dump: bool,
    /// `-dirty`: ambient occlusion (an extension, see dirt.rs).
    dirt: Option<dirt::DirtOptions>,
    /// `-bounce`: bounced light (an extension, see bounce.rs).
    bounce: Option<bounce::BounceOptions>,
}
struct Material {
    info: ShaderInfo,
    image: Option<Image>,
}
struct Context<'a> {
    b: &'a BspFile,
    o: Options,
    materials: Vec<Material>,
    tr: Tracer,
    sky: Vec<(Vec3, Vec3)>,
    sun: Vec3,
    sun_color: Vec3,
    ambient: Vec3,
    lights: Vec<Light>,
    offset: Vec<Vec3>,
}
fn range(start: i32, count: i32) -> std::ops::Range<usize> {
    start as usize..start as usize + count as usize
}
fn verts<'a>(b: &'a BspFile, s: &DSurface) -> &'a [DrawVert] {
    &b.draw_verts[range(s.first_vert, s.num_verts)]
}
fn ma(a: Vec3, t: f32, b: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|j| t.mul_add(b[j], a[j])))
}
fn vma(a: Vec3, t: f32, b: Vec3) -> Vec3 {
    vector_ma(a, f64::from(t), b)
}
/// `LoadShaderInfo`, `ShaderInfoForShader`. The BSP-stage shaders.c port
/// supplies surfaceparms, q3map directives and image averages. Retain the
/// actual pixels as well for alpha-shadow traces.
fn materials(b: &BspFile, dirs: GameDirs) -> Result<Vec<Material>> {
    let dir = dirs.gamedir.clone();
    let mut reader = Bsp::new(Default::default(), dirs);
    reader.load_shader_info()?;
    b.shaders
        .iter()
        .map(|s| {
            let i = reader.shader_info_for_shader(&qpath_str(&s.shader))?;
            let info = reader.shaders[i].clone();
            let image = if info.surface_flags & SURF_ALPHASHADOW != 0 {
                Some(
                    imagelib::load_shader_image(
                        &mut imagelib::DirSource(Path::new(&dir)),
                        &info.lightimage,
                        &info.editorimage,
                        &info.shader,
                    )?
                    .map(|(_, i)| i)
                    .unwrap_or_else(imagelib::missing_image),
                )
            } else {
                None
            };
            Ok(Material { info, image })
        })
        .collect()
}
/// `SetEntityOrigins`.
fn entity_origins(b: &BspFile, entities: &[Entity]) -> Result<Vec<Vec3>> {
    let mut offsets = vec![Vec3::ZERO; b.surfaces.len()];
    for e in entities {
        if let Some(num) = e.value_for_key("model").strip_prefix('*') {
            let m = num
                .parse::<usize>()
                .ok()
                .and_then(|i| b.models.get(i))
                .ok_or_else(|| Error("invalid inline model".into()))?;
            offsets
                .get_mut(range(m.first_surface, m.num_surfaces))
                .ok_or_else(|| Error("invalid model surfaces".into()))?
                .fill(e.vector_for_key("origin"));
        }
    }
    Ok(offsets)
}
/// `FindSkyBrushes`.
fn sky_brushes(b: &BspFile) -> Vec<(Vec3, Vec3)> {
    let mut sky = vec![];
    for brush in &b.brushes {
        let sides = &b.brush_sides[range(brush.first_side, brush.num_sides)];
        if sides.len() >= 6
            && sides
                .iter()
                .any(|s| b.shaders[s.shader_num as usize].surface_flags & SURF_SKY != 0)
        {
            let d = |i: usize| b.planes[sides[i].plane_num as usize].dist;
            sky.push((
                Vec3(std::array::from_fn(|i| -d(2 * i) - 1.)),
                Vec3(std::array::from_fn(|i| d(2 * i + 1) + 1.)),
            ))
        }
    }
    sky
}
/// `CountLightmaps`.
fn count_lightmaps(b: &BspFile) -> Result<usize> {
    let n = (b
        .surfaces
        .iter()
        .map(|s| s.lightmap_num)
        .max()
        .unwrap_or(0)
        .max(0) as usize
        + 1)
        * 128
        * 128
        * 3;
    if n > MAX_MAP_LIGHTING {
        Err(Error("MAX_MAP_LIGHTING".into()))
    } else {
        Ok(n)
    }
}
/// `RunThreadsOnIndividual` with one independently published result per job.
fn parallel<T: Send + Sync>(t: Threads, n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let slots: Vec<_> = (0..n).map(|_| OnceLock::new()).collect();
    t.run_on_individual(n, false, |i| {
        slots[i].get_or_init(|| f(i));
    });
    slots.into_iter().map(|s| s.into_inner().unwrap()).collect()
}
/// `LightMain`.
pub fn main(args: &[String]) -> Result<()> {
    let (name, args) = args
        .split_last()
        .ok_or_else(|| Error("missing BSP filename".into()))?;
    let mut o = Options {
        threads: Threads::default(),
        extra: false,
        wide: false,
        sample: 16,
        area: 0.25,
        point: 7500.,
        nogrid: false,
        novertex: false,
        notrace: false,
        patch: false,
        nosurf: false,
        border: false,
        dump: false,
        dirt: None,
        bounce: None,
    };
    let mut dirty = false;
    let mut dirt = dirt::DirtOptions::default();
    let mut bounce = bounce::BounceOptions {
        passes: 0,
        scale: 1.,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .ok_or_else(|| Error(format!("missing argument to {a}")))
        };
        match a.as_str() {
            "-threads" => o.threads = Threads::from_arg(crate::cmdlib::atoi(val()?)),
            "-extra" => o.extra = true,
            "-extrawide" => {
                o.extra = true;
                o.wide = true
            }
            "-samplesize" => o.sample = crate::cmdlib::atoi(val()?).max(1),
            "-area" => o.area = (o.area as f64 * crate::cmdlib::atof(val()?)) as f32,
            "-point" => o.point = (o.point as f64 * crate::cmdlib::atof(val()?)) as f32,
            "-v" => crate::cmdlib::set_verbose(true),
            "-notrace" => o.notrace = true,
            "-patchshadows" => o.patch = true,
            "-nogrid" => o.nogrid = true,
            "-novertex" => o.novertex = true,
            "-nosurf" => o.nosurf = true,
            "-border" => o.border = true,
            "-dump" => o.dump = true,
            "-dirty" => dirty = true,
            "-dirtdepth" => dirt.depth = (crate::cmdlib::atof(val()?) as f32).max(1.),
            "-dirtscale" => dirt.scale = (crate::cmdlib::atof(val()?) as f32).max(0.),
            "-dirtgain" => dirt.gain = (crate::cmdlib::atof(val()?) as f32).max(0.01),
            "-bounce" => bounce.passes = crate::cmdlib::atoi(val()?).clamp(0, 16) as usize,
            "-bouncescale" => bounce.scale = (crate::cmdlib::atof(val()?) as f32).max(0.),
            "-tempname" => {
                val()?;
            }
            _ => return Err(Error(format!("unknown light option {a}"))),
        }
    }
    if dirty {
        o.dirt = Some(dirt)
    }
    if bounce.passes > 0 {
        o.bounce = Some(bounce)
    }
    let path = std::path::absolute(name)
        .map_err(|e| Error(e.to_string()))?
        .with_extension("bsp");
    let dirs = GameDirs::set_qdir_from_path(&path.to_string_lossy(), None)?;
    let mut b = BspFile::load_file(&path)?;
    light_world(&mut b, dirs, o)?;
    b.write_file(path)
}

/// `LightWorld`. Complete tracing before publishing worker output into BSP lumps.
fn light_world(b: &mut BspFile, dirs: GameDirs, o: Options) -> Result<()> {
    let entities = parse_entities(&b.entities)?;
    let world = entities
        .first()
        .ok_or_else(|| Error("missing worldspawn".into()))?;
    validate::check(b)?;
    let n = count_lightmaps(b)?;
    let materials = materials(b, dirs)?;
    let tr = Tracer::new(b, &materials);
    let (sun, sun_color) = b
        .surfaces
        .iter()
        .map(|s| &materials[s.shader_num as usize].info)
        .find(|s| s.surface_flags & SURF_SKY != 0)
        .map(|s| (s.sun_direction, s.sun_light))
        .unwrap_or_else(|| {
            (
                vector_normalize(Vec3([0.45, 0.3, 0.9])).0,
                Vec3([100., 100., 50.]),
            )
        });
    let mut ctx = Context {
        b,
        o,
        materials,
        tr,
        sky: sky_brushes(b),
        sun,
        sun_color,
        ambient: world.vector_for_key("_color") * world.float_for_key("ambient"),
        lights: vec![],
        offset: entity_origins(b, &entities)?,
    };
    ctx.surface_lights()?;
    ctx.entity_lights(&entities);
    ctx.lights.reverse();
    let grid = ctx.grid(world)?;
    let mut results = parallel(ctx.o.threads, b.surfaces.len(), |i| ctx.trace_ltm(i))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    if let Some(o) = ctx.o.bounce {
        let mut emit: Vec<Vec<Vec3>> = results
            .iter()
            .map(|(_, l)| l.iter().map(|&c| bounce::emitted(c, ctx.ambient)).collect())
            .collect();
        for pass in 1..=o.passes {
            crate::printf!("--- bounce {} ---\n", pass);
            let added = parallel(ctx.o.threads, b.surfaces.len(), |i| ctx.bounce(i, &emit));
            for ((_, l), a) in results.iter_mut().zip(&added) {
                for (c, &d) in l.iter_mut().zip(a) {
                    *c += d
                }
            }
            emit = added;
        }
    }
    let border = ctx.o.border;
    drop(ctx);
    b.light_grid = grid;
    b.lightmaps.resize(n, 0);
    for (s, r) in b.surfaces.iter().zip(results) {
        let (colors, luxels) = r;
        for (v, c) in b.draw_verts[range(s.first_vert, s.num_verts)]
            .iter_mut()
            .zip(colors)
        {
            v.color[..3].copy_from_slice(&c)
        }
        if !luxels.is_empty() {
            let w = s.lightmap_width as usize;
            let h = s.lightmap_height as usize;
            let pixels: Vec<u8> = luxels
                .iter()
                .enumerate()
                .flat_map(|(k, &c)| {
                    let (x, y) = (k % w, k / w);
                    if border && (x == 0 || y == 0 || x + 1 == w || y + 1 == h) {
                        [255, 0, 0]
                    } else {
                        samples::color_bytes(c)
                    }
                })
                .collect();
            for (y, row) in pixels.chunks_exact(w * 3).enumerate() {
                let off = ((s.lightmap_num as usize * 128 + s.lightmap_y as usize + y) * 128
                    + s.lightmap_x as usize)
                    * 3;
                b.lightmaps[off..off + row.len()].copy_from_slice(row)
            }
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
