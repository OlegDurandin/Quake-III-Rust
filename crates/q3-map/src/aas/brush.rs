//! Map brushes and player-volume expansion, from map_q3.c and aas_map.c.
use super::winding::*;
use super::{config::Config, input::span, planes::Planes};
use crate::{
    Error, Result, Vec3,
    bsp::fp::dot,
    bspfile::*,
    mathlib::{add_point_to_bounds, clear_bounds},
    polylib::Winding,
};
use q3_botlib::aasfile::AasBBox;
use q3_shared::surfaceflags::*;

const LADDER: i32 = 0x20000000; // bspc's Q2 CONTENTS_LADDER bit
const WINDOW: i32 = 2;
const LIQUID: i32 = CONTENTS_WATER | CONTENTS_SLIME | CONTENTS_LAVA;
#[derive(Clone, Default)]
pub(super) struct Side {
    pub plane: usize,
    pub curve: bool,
    pub surface: i32,
    pub textured: bool,
    pub visible: bool,
    pub node: bool,
    pub winding: Option<Winding>,
}
#[derive(Clone, Default)]
pub(super) struct Brush {
    pub sides: Vec<Side>,
    pub contents: i32,
    pub presence: i32,
    pub entity: usize,
    pub model: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
}
pub(super) struct Map {
    pub planes: Planes,
    pub brushes: Vec<Brush>,
}

/// `AAS_AlwaysTriggered_r`.
fn always_triggered_r(es: &[Entity], target: &str, marked: &mut [bool]) -> bool {
    if target.is_empty() {
        return false;
    }
    for (i, e) in es.iter().enumerate() {
        if e.value_for_key("target") == target
            && crate::cmdlib::atoi(e.value_for_key("spawnflags")) & 2048 == 0
        {
            if e.value_for_key("classname") == "trigger_always" {
                return true;
            }
            if marked[i] {
                return false;
            }
            marked[i] = true;
            if always_triggered_r(es, e.value_for_key("targetname"), marked) {
                return true;
            }
        }
    }
    false
}
/// `AAS_ValidEntity`.
/// Includes `AAS_AlwaysTriggered`.
fn valid_entity(es: &[Entity], i: usize) -> bool {
    let e = &es[i];
    if i == 0 {
        return true;
    }
    let dm = crate::cmdlib::atoi(e.value_for_key("spawnflags")) & 2048 == 0;
    match e.value_for_key("classname") {
        "func_wall" => dm,
        "func_door_rotating" => {
            dm && always_triggered_r(
                es,
                e.value_for_key("targetname"),
                &mut vec![false; es.len()],
            )
        }
        "trigger_multiple" => es.iter().any(|t| {
            t.value_for_key("targetname") == e.value_for_key("target")
                && t.value_for_key("classname") == "target_teleporter"
        }),
        "trigger_hurt" | "trigger_push" | "trigger_teleport" | "func_static" | "func_door" => true,
        _ => false,
    }
}
/// `BoxOriginDistanceFromPlane`.
fn box_offset(n: Vec3, b: &AasBBox) -> f32 {
    let corner = Vec3(std::array::from_fn(|i| {
        if f64::from(n[i]) > 0.0001 {
            b.mins[i]
        } else if f64::from(n[i]) < -0.0001 {
            b.maxs[i]
        } else {
            0.
        }
    }));
    dot(corner, -n)
}
/// `CapsuleOriginDistanceFromPlane`.
fn capsule_offset(n: Vec3, b: &AasBBox) -> f32 {
    let r = (b.maxs[0] - b.mins[0]).min(b.maxs[2] - b.mins[2]) * 0.5;
    if n[2] > 0. {
        n[2].mul_add(-b.mins[2] - r, r)
    } else {
        (-n[2]).mul_add(b.maxs[2] - r, r)
    }
}
/// `AAS_ExpandMapBrush`.
fn expand(planes: &mut Planes, b: &mut Brush, bbox: &AasBBox, capsule: bool) -> Result<()> {
    for s in &mut b.sides {
        let p = planes.data[s.plane];
        let d = if capsule {
            capsule_offset(p.normal, bbox)
        } else {
            box_offset(p.normal, bbox)
        };
        s.plane = planes.find(p.normal, p.dist + d)?;
        s.surface &= !SURF_SKIP;
    }
    Ok(())
}
/// `AAS_MakeBrushWindings`.
/// Includes `FreeBrushWindings`, `WindingBounds`.
pub(super) fn make_windings(planes: &Planes, b: &mut Brush) -> Result<()> {
    (b.mins, b.maxs) = clear_bounds();
    for i in 0..b.sides.len() {
        let p = planes.data[b.sides[i].plane];
        let mut w = Some(base_winding_for_plane(p.normal, p.dist)?);
        for (j, s) in b.sides.iter().enumerate() {
            if i == j {
                continue;
            }
            let Some(poly) = w else { break };
            let p = planes.data[s.plane ^ 1];
            w = chop_winding_in_place(poly, p.normal, p.dist, 0.)?;
        }
        if let Some(poly) = &w {
            b.sides[i].visible = true;
            for &v in &poly.p {
                add_point_to_bounds(v, &mut b.mins, &mut b.maxs)
            }
        }
        b.sides[i].winding = w;
    }
    if (0..3).any(|i| b.mins[i].abs() > 65535. || b.maxs[i].abs() > 65535.) {
        b.sides.clear()
    }
    Ok(())
}
/// `AddBrushBevels` (map.c).
fn bevels(ps: &mut Planes, b: &mut Brush) -> Result<()> {
    for axis in 0..3 {
        for (j, dir) in [-1., 1.].into_iter().enumerate() {
            let order = 2 * axis + j;
            let found = b
                .sides
                .iter()
                .position(|s| ps.data[s.plane].normal[axis] == dir);
            let i = if let Some(i) = found {
                i
            } else {
                let mut n = Vec3::ZERO;
                n[axis] = dir;
                let d = if dir == 1. {
                    b.maxs[axis]
                } else {
                    -b.mins[axis]
                };
                let i = b.sides.len();
                b.sides.push(Side {
                    plane: ps.find(n, d)?,
                    textured: true,
                    ..Default::default()
                });
                i
            };
            b.sides.swap(i, order);
        }
    }
    let orig = b.sides.len();
    for i in 6..orig {
        let Some(w) = b.sides[i].winding.clone() else {
            continue;
        };
        for j in 0..w.p.len() {
            let (mut edge, len) =
                crate::bsp::fp::vector_normalize(w.p[j] - w.p[(j + 1) % w.p.len()]);
            if len < 0.5 {
                continue;
            }
            super::planes::snap_vector(&mut edge);
            if edge.0.iter().any(|v| v.abs() == 1.) {
                continue;
            }
            for axis in 0..3 {
                for sign in [-1., 1.] {
                    let mut axial = Vec3::ZERO;
                    axial[axis] = sign;
                    let (n, len) =
                        crate::bsp::fp::vector_normalize(crate::bsp::fp::cross(edge, axial));
                    if len < 0.5 {
                        continue;
                    }
                    let d = dot(w.p[j], n);
                    if b.sides.iter().any(|s| {
                        super::planes::plane_equal(ps.data[s.plane], n, d)
                            || s.winding.as_ref().is_some_and(|w| {
                                w.p.iter().any(|&v| f64::from(dot(v, n) - d) > 0.1)
                            })
                    }) {
                        continue;
                    }
                    b.sides.push(Side {
                        plane: ps.find(n, d)?,
                        textured: true,
                        ..Default::default()
                    });
                }
            }
        }
    }
    Ok(())
}
/// `AAS_TransformPlane`.
fn transform(ps: &mut Planes, id: usize, origin: Vec3, angles: Vec3) -> Result<usize> {
    let p = ps.data[id];
    let matrix = q3_shared::math::angles_to_axis(angles);
    let n = Vec3(matrix.map(|axis| dot(axis, p.normal)));
    ps.find(n, p.dist + dot(n, origin))
}
/// `AAS_PositionFuncRotatingBrush`.
fn rotate_door(ps: &mut Planes, b: &mut Brush, e: &Entity) -> Result<()> {
    let flags = e.float_for_key("spawnflags") as i32;
    let axis = if flags & 64 != 0 {
        2
    } else if flags & 128 != 0 {
        0
    } else {
        1
    };
    let mut angles = e.vector_for_key("angles");
    let mut d = e.float_for_key("distance");
    if d == 0. {
        d = 90.
    }
    if flags & 1 == 0 {
        angles[axis] += if flags & 2 != 0 { d } else { -d }
    }
    for s in &mut b.sides {
        s.plane = transform(ps, s.plane, e.vector_for_key("origin"), angles)?
    }
    make_windings(ps, b)?;
    if !b.sides.is_empty() {
        bevels(ps, b)?;
    }
    for s in &mut b.sides {
        s.winding = None;
    }
    Ok(())
}
/// `AAS_PositionBrush`.
/// Includes `GetVectorForKey`, `ValueForKey`, `FloatForKey`.
fn position(planes: &mut Planes, b: &mut Brush, e: &Entity, model: usize) -> Result<()> {
    let origin = e.vector_for_key("origin");
    if e.value_for_key("classname") == "func_door_rotating" {
        return rotate_door(planes, b, e);
    }
    if origin != Vec3::ZERO {
        for s in &mut b.sides {
            let p = planes.data[s.plane];
            s.plane = planes.find(p.normal, p.dist + dot(p.normal, origin))?;
        }
    }
    match e.value_for_key("classname") {
        "trigger_hurt" => {
            b.contents |= match e.float_for_key("bot_notteam") as i32 {
                1 => CONTENTS_NOTTEAM1,
                2 => CONTENTS_NOTTEAM2,
                _ => CONTENTS_LAVA,
            }
        }
        "trigger_push" => b.contents = CONTENTS_JUMPPAD,
        "trigger_teleport" | "trigger_multiple" => b.contents = CONTENTS_TELEPORTER,
        "func_door" => {
            b.contents = CONTENTS_MOVER;
            b.model = model as i32;
        }
        _ => (),
    }
    Ok(())
}
/// `AAS_SetTexinfo`.
fn set_texinfo(b: &mut Brush) {
    let always = b.contents
        & (LADDER
            | CONTENTS_AREAPORTAL
            | CONTENTS_CLUSTERPORTAL
            | CONTENTS_TELEPORTER
            | CONTENTS_JUMPPAD
            | CONTENTS_DONOTENTER
            | LIQUID
            | WINDOW
            | CONTENTS_PLAYERCLIP)
        != 0;
    for s in &mut b.sides {
        s.node = !always && !s.textured;
    }
}
impl Map {
    /// `BrushExists`: compare plane sets against the brushes already in the map.
    fn brush_exists(&self, b: &Brush) -> bool {
        self.brushes.iter().any(|o| {
            o.entity == b.entity
                && o.sides.len() == b.sides.len()
                && b.sides
                    .iter()
                    .all(|s| o.sides.iter().any(|t| s.plane >> 1 == t.plane >> 1))
        })
    }
    /// `AAS_CreateMapBrushes`.
    /// Includes `AAS_CopyMapBrush`.
    fn create_brushes(
        &mut self,
        mut b: Brush,
        e: &Entity,
        model: usize,
        cfg: &Config,
        capsule: bool,
    ) -> Result<()> {
        position(&mut self.planes, &mut b, e, model)?;
        set_texinfo(&mut b);
        b.contents &= !CONTENTS_DETAIL;
        if b.contents & (CONTENTS_AREAPORTAL | CONTENTS_CLUSTERPORTAL) != 0 {
            b.contents = CONTENTS_CLUSTERPORTAL;
        }
        if b.contents & (WINDOW | CONTENTS_PLAYERCLIP) != 0 {
            b.contents = (b.contents & !(WINDOW | CONTENTS_PLAYERCLIP)) | CONTENTS_SOLID;
        }
        if b.contents & CONTENTS_BOTCLIP != 0 {
            b.contents = CONTENTS_SOLID
        }
        let single = b.contents
            & (LIQUID
                | CONTENTS_TELEPORTER
                | CONTENTS_JUMPPAD
                | CONTENTS_DONOTENTER
                | CONTENTS_MOVER
                | CONTENTS_CLUSTERPORTAL)
            != 0;
        if !single && b.contents & (CONTENTS_SOLID | LADDER) == 0 {
            return Ok(());
        }
        let count = if single { 1 } else { cfg.bboxes.len() };
        for bbox in &cfg.bboxes[..count] {
            let mut hull = b.clone();
            hull.presence = if single { 0 } else { bbox.presencetype };
            expand(&mut self.planes, &mut hull, bbox, capsule)?;
            make_windings(&self.planes, &mut hull)?;
            self.brushes.push(hull);
        }
        Ok(())
    }
    /// `Q3_BSPBrushToMapBrush`.
    /// Includes `Q3_BrushContents`.
    fn from_brush(
        &mut self,
        bsp: &BspFile,
        brush: &DBrush,
        ei: usize,
        visible: &[bool],
    ) -> Result<Brush> {
        let shader = bsp
            .shaders
            .get(brush.shader_num as usize)
            .ok_or_else(|| Error("invalid brush shader".into()))?;
        let mut b = Brush {
            contents: shader.content_flags & !(LADDER | CONTENTS_FOG | CONTENTS_STRUCTURAL),
            entity: ei,
            ..Default::default()
        };
        for i in span(brush.first_side, brush.num_sides, bsp.brush_sides.len())? {
            let s = bsp.brush_sides[i];
            let p = bsp.planes[s.plane_num as usize];
            let j = self.planes.find(p.normal_vec(), p.dist)?;
            if b.sides.iter().any(|s| s.plane >> 1 == j >> 1) {
                continue;
            }
            let mut surface = 0;
            if s.shader_num >= 0 {
                let sh = bsp
                    .shaders
                    .get(s.shader_num as usize)
                    .ok_or_else(|| Error("invalid side shader".into()))?;
                surface = sh.surface_flags;
                if qpath_str(&sh.shader).contains("common/hint") {
                    surface |= SURF_HINT
                }
            }
            let textured = visible[i] || surface & SURF_NODRAW != 0;
            b.sides.push(Side {
                plane: j,
                surface,
                textured,
                visible: textured,
                ..Default::default()
            });
        }
        Ok(b)
    }
    /// `Q3_LoadMapFromBSP`.
    /// Includes `Q3_ParseBSPBrushes`, `Q3_ParseBSPEntity`, `LoadMapFromBSP`, `Q3_ResetMapLoading`, `ResetMapLoading`.
    pub fn load(
        bsp: &BspFile,
        es: &[Entity],
        visible: &[bool],
        cfg: &Config,
        capsule: bool,
    ) -> Result<Self> {
        let mut out = Self {
            planes: Planes::default(),
            brushes: vec![],
        };
        for (ei, e) in es.iter().enumerate() {
            let model = if e.value_for_key("classname") == "worldspawn" {
                0
            } else if let Some(v) = e.value_for_key("model").strip_prefix('*') {
                crate::cmdlib::atoi(v)
            } else {
                continue;
            };
            if model < 0 {
                continue;
            }
            let m = bsp
                .models
                .get(model as usize)
                .ok_or_else(|| Error("invalid inline model".into()))?;
            let valid = valid_entity(es, ei);
            for brush in &bsp.brushes[span(m.first_brush, m.num_brushes, bsp.brushes.len())?] {
                let b = out.from_brush(bsp, brush, ei, visible)?;
                if valid && !out.brush_exists(&b) {
                    out.create_brushes(b, e, model as usize, cfg, capsule)?;
                }
            }
        }
        out.curve_brushes(
            bsp,
            es.first()
                .ok_or_else(|| Error("missing world entity".into()))?,
            cfg,
            capsule,
        )?;
        Ok(out)
    }
    /// `AAS_CreateCurveBrushes`.
    fn curve_brushes(
        &mut self,
        b: &BspFile,
        e: &Entity,
        cfg: &Config,
        capsule: bool,
    ) -> Result<()> {
        use q3_common::cm::patch::PatchCollide;
        for s in b.surfaces.iter().filter(|s| s.patch_width > 0) {
            let contents = b
                .shaders
                .get(s.shader_num as usize)
                .ok_or_else(|| Error("invalid patch shader".into()))?
                .content_flags;
            if contents & (CONTENTS_SOLID | CONTENTS_PLAYERCLIP) == 0
                || contents & CONTENTS_NOBOTCLIP != 0
            {
                continue;
            }
            let n = s
                .patch_width
                .checked_mul(s.patch_height)
                .filter(|n| (1..=1024).contains(n))
                .ok_or_else(|| Error("invalid patch dimensions".into()))?;
            let points: Vec<_> = b.draw_verts[span(s.first_vert, n, b.draw_verts.len())?]
                .iter()
                .map(|p| Vec3(p.xyz))
                .collect();
            let patch = PatchCollide::generate_with::<BspcGeometry>(
                s.patch_width as usize,
                s.patch_height as usize,
                &points,
            )
            .map_err(|e| Error(e.to_string()))?;
            for f in &patch.facets {
                let mut plane = |i: i32| {
                    let [x, y, z, d] = patch.planes[i as usize].plane;
                    self.planes.find(Vec3([x, y, z]), d)
                };
                let front = plane(f.surface_plane)?;
                let count = f.num_borders;
                let mut sides = vec![Side::default(); count + 2];
                sides[0] = Side {
                    plane: front,
                    textured: true,
                    visible: true,
                    ..Default::default()
                };
                sides[1].plane = front ^ 1;
                for k in 0..count {
                    if f.border_planes[k] != f.surface_plane {
                        sides[2 + k] = Side {
                            plane: plane(f.border_planes[k])? ^ usize::from(f.border_inward[k]),
                            textured: true,
                            ..Default::default()
                        };
                    }
                }
                let p = self.planes.data[front ^ 1];
                let mut w = Some(base_winding_for_plane(p.normal, p.dist)?);
                for k in 0..count {
                    if f.border_planes[k] == f.surface_plane {
                        continue;
                    }
                    let Some(poly) = w else { break };
                    let p = self.planes.data[sides[2 + k].plane ^ 1];
                    w = chop_winding_in_place(poly, p.normal, p.dist, 0.1)?;
                }
                for side in &mut sides {
                    side.curve = true;
                }
                if w.is_some() {
                    self.create_brushes(
                        Brush {
                            sides,
                            contents: CONTENTS_SOLID,
                            ..Default::default()
                        },
                        e,
                        0,
                        cfg,
                        capsule,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// `CM_GeneratePatchCollide` in bspc is linked against l_math.c and l_poly.c.
struct BspcGeometry;
type PatchWinding = q3_common::cm::polylib::Winding;
use q3_common::error::{ComError, Q3Result};
impl q3_common::cm::patch::PatchGeometry for BspcGeometry {
    const BACK_PLANE: bool = false;

    fn dot(a: Vec3, b: Vec3) -> f32 {
        dot(a, b)
    }
    fn cross(a: Vec3, b: Vec3) -> Vec3 {
        crate::bsp::fp::cross(a, b)
    }
    fn normalize(v: &mut Vec3) -> f32 {
        let (unit, len) = crate::bsp::fp::vector_normalize(*v);
        *v = unit;
        len
    }
    fn base(n: Vec3, d: f32) -> Q3Result<PatchWinding> {
        base_winding_for_plane(n, d)
            .map(|w| PatchWinding { p: w.p })
            .map_err(|e| ComError::drop(e.0))
    }
    fn chop(w: PatchWinding, n: Vec3, d: f32) -> Q3Result<Option<PatchWinding>> {
        chop_winding_in_place(Winding { p: w.p }, n, d, 0.1)
            .map(|w| w.map(|w| PatchWinding { p: w.p }))
            .map_err(|e| ComError::drop(e.0))
    }
}
