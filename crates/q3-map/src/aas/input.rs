//! Q3 BSP input (l_bsp_q3.c and l_bsp_ent.c).
use super::winding::*;
use crate::bsp::fp::{cross, dot, vector_normalize};
use crate::{Error, Result, Vec3, bspfile::*, polylib::Winding};
use q3_botlib::script::{
    SCFL_NOSTRINGESCAPECHARS, SCFL_NOSTRINGWHITESPACES, Script, strip_double_quotes,
};

pub(super) fn span(first: i32, count: i32, len: usize) -> Result<std::ops::Range<usize>> {
    let end = first
        .checked_add(count)
        .filter(|&v| first >= 0 && count >= 0 && v as usize <= len)
        .ok_or_else(|| Error("invalid BSP lump reference".into()))?;
    Ok(first as usize..end as usize)
}

/// `StripTrailing`.
fn strip_trailing(s: &mut String) {
    s.truncate(s.trim_end_matches(|c: char| c <= ' ').len());
}
/// `ParseEpair`.
fn parse_epair(script: &mut Script) -> Result<(String, String)> {
    let mut field = |limit| {
        let mut s = script
            .read_token()
            .ok_or_else(|| Error("unexpected end of entity pair".into()))?
            .string;
        strip_double_quotes(&mut s);
        if s.chars().count() >= limit {
            return Err(Error("oversized BSP entity key/value".into()));
        }
        strip_trailing(&mut s);
        Ok(s)
    };
    Ok((field(31)?, field(1023)?))
}
/// `ParseEntity`.
fn parse_entity(script: &mut Script) -> Result<Option<Entity>> {
    let Some(t) = script.read_token() else {
        return Ok(None);
    };
    if t.string != "{" {
        return Err(Error("missing opening entity brace".into()));
    }
    let mut epairs = vec![];
    loop {
        let t = script
            .read_token()
            .ok_or_else(|| Error("missing closing entity brace".into()))?;
        if t.string == "}" {
            break;
        }
        script.unread_last_token();
        epairs.push(parse_epair(script)?);
    }
    epairs.reverse();
    Ok(Some(Entity { epairs }))
}
/// `Q3_ParseEntities`. BSPC disables escape processing and adjacent string concatenation.
/// Includes `LoadScriptMemory`.
pub(super) fn entities(bytes: &[u8]) -> Result<Vec<Entity>> {
    let mut script = Script::load_memory(bytes, "*Quake3 bsp file");
    script.set_flags(SCFL_NOSTRINGWHITESPACES | SCFL_NOSTRINGESCAPECHARS);
    let mut out = vec![];
    while let Some(e) = parse_entity(&mut script)? {
        if out.len() == MAX_MAP_ENTITIES {
            return Err(Error("MAX_MAP_ENTITIES".into()));
        }
        out.push(e);
    }
    Ok(out)
}

struct Face<'a> {
    verts: &'a [DrawVert],
    normal: Vec3,
    dist: f32,
}
/// `Q3_SurfacePlane`.
/// Includes `VectorNormalize`, `CrossProduct`.
fn surface_plane(verts: &[DrawVert]) -> (Vec3, f32) {
    let p0 = Vec3(verts[0].xyz);
    let mut n = Vec3::ZERO;
    for pair in verts[1..].windows(2) {
        let p1 = Vec3(pair[0].xyz);
        n = vector_normalize(cross(p0 - p1, Vec3(pair[1].xyz) - p1)).0;
        if n != Vec3::ZERO {
            break;
        }
    }
    (n, dot(n, p0))
}
/// `Q3_CreatePlanarSurfacePlanes`.
fn planar_faces(b: &BspFile) -> Result<Vec<Face<'_>>> {
    let mut out = vec![];
    for s in b.surfaces.iter().filter(|s| s.surface_type == MST_PLANAR) {
        let verts = &b.draw_verts[span(s.first_vert, s.num_verts, b.draw_verts.len())?];
        if verts.len() < 3 {
            return Err(Error("short planar surface".into()));
        }
        let (normal, dist) = surface_plane(verts);
        out.push(Face {
            verts,
            normal,
            dist,
        });
    }
    Ok(out)
}
/// `Q3_FaceOnWinding`.
fn face_on_winding(face: &Face, mut w: Winding) -> Result<f32> {
    for (a, b) in face.verts.iter().zip(face.verts.iter().cycle().skip(1)) {
        let a = Vec3(a.xyz);
        let n = vector_normalize(cross(Vec3(b.xyz) - a, face.normal)).0;
        let Some(next) = chop_winding_in_place(w, n, dot(n, a), -0.1)? else {
            return Ok(0.);
        };
        w = next;
    }
    Ok(winding_area(&w))
}
/// `Q3_BrushSideWinding`.
/// Includes `CopyWinding`.
fn side_winding(planes: &[DPlane], sides: &[DBrushSide], base: usize) -> Result<Option<Winding>> {
    let p = planes[base];
    let mut w = base_winding_for_plane(p.normal_vec(), p.dist)?;
    for s in sides {
        let i = s.plane_num as usize;
        let q = planes[i];
        if i == base
            || (f64::from(dot(p.normal_vec(), q.normal_vec())) > 0.999
                && f64::from((p.dist - q.dist).abs()) < 0.01)
        {
            continue;
        }
        let q = planes[i ^ 1];
        let Some(next) = chop_winding_in_place(w, q.normal_vec(), q.dist, -0.1)? else {
            return Ok(None);
        };
        w = next;
    }
    Ok(Some(w))
}
/// `WindingIsTiny` (brushbsp.c).
pub(super) fn winding_is_tiny(w: &Winding) -> bool {
    w.p.iter()
        .zip(w.p.iter().cycle().skip(1))
        .filter(|&(&a, &b)| f64::from(crate::mathlib::vector_length(b - a) as f32) > 0.2)
        .take(3)
        .count()
        < 3
}
/// `Q3_FindVisibleBrushSides`.
/// Includes `WindingError`.
pub(super) fn visible_sides(b: &BspFile, force: bool) -> Result<Vec<bool>> {
    for s in &b.brush_sides {
        let i = s.plane_num as usize;
        if i >= b.planes.len() || (i ^ 1) >= b.planes.len() {
            return Err(Error("invalid brush plane pair".into()));
        }
    }
    let faces = planar_faces(b)?;
    let mut textured = vec![force; b.brush_sides.len()];
    for brush in &b.brushes {
        let range = span(brush.first_side, brush.num_sides, b.brush_sides.len())?;
        if force {
            continue;
        }
        for j in range.clone() {
            let i = b.brush_sides[j].plane_num as usize;
            let p = b.planes[i];
            let Some(w) = side_winding(&b.planes, &b.brush_sides[range.clone()], i)? else {
                textured[j] = true;
                continue;
            };
            if winding_is_tiny(&w)
                || matches!(
                    winding_error(&w).0,
                    WE_NOTENOUGHPOINTS | WE_SMALLAREA | WE_POINTBOGUSRANGE
                )
                || winding_area(&w) < 20.
            {
                textured[j] = true;
                continue;
            }
            for f in &faces {
                if (f64::from(p.dist.abs()) - f64::from(f.dist.abs())).abs() > 5.
                    || f64::from(dot(p.normal_vec(), f.normal).abs()) < 0.9
                {
                    continue;
                }
                if face_on_winding(f, w.clone())? != 0. {
                    textured[j] = true;
                    break;
                }
            }
        }
    }
    Ok(textured)
}
