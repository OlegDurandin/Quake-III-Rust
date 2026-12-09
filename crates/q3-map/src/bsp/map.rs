//! Port of q3map/map.c (plane finding, .map parsing, brush contents,
//! bevels, origin brushes, func_group) and brush_primit.c
//! (`ComputeAxisBase`).
//!
//! terrain.c is not ported: a `terrainDef` brush is an error, and a
//! `func_group` with `"terrain" "1"` only gets a warning instead of
//! `SetTerrainTextures` (neither appears in the retail-style maps this
//! port is tested with).

use super::fp::{cross, dot, fmadd, vector_length, vector_normalize};
use super::{BPRIMIT_NEWBRUSHES, BPRIMIT_OLDBRUSHES, BPRIMIT_UNDEFINED, Brush, Bsp, MAX_BUILD_SIDES, MapEntity, Plane, Side};
use crate::bspfile::{MAX_MAP_BRUSHSIDES, MAX_MAP_ENTITIES, MAX_MAP_PLANES, parse_epair, surfaceflags::*};
use crate::cmdlib::{Error, Result, atof, atoi};
use crate::mathlib::{Q_PI, Vec3, add_point_to_bounds, clear_bounds, plane_type_for_normal, q_rint};
use crate::scriplib::Script;
use crate::{bail, printf, qprintf};

/// `PLANE_HASHES`.
pub const PLANE_HASHES: usize = 1024;
/// `NORMAL_EPSILON`.
const NORMAL_EPSILON: f64 = 0.00001;
/// `DIST_EPSILON`.
const DIST_EPSILON: f64 = 0.01;

/// The counters of map.c.
#[derive(Debug, Clone, Default)]
pub struct MapStats {
    pub c_boxbevels: i32,
    pub c_edgebevels: i32,
    pub c_areaportals: i32,
    pub c_detail: i32,
    pub c_structural: i32,
}

/// `PlaneEqual`.
pub fn plane_equal(p: &Plane, normal: Vec3, dist: f32) -> bool {
    f64::from((p.normal[0] - normal[0]).abs()) < NORMAL_EPSILON
        && f64::from((p.normal[1] - normal[1]).abs()) < NORMAL_EPSILON
        && f64::from((p.normal[2] - normal[2]).abs()) < NORMAL_EPSILON
        && f64::from((p.dist - dist).abs()) < DIST_EPSILON
}

/// `SnapVector`.
pub fn snap_vector(normal: &mut Vec3) {
    for i in 0..3 {
        if f64::from((normal[i] - 1.0).abs()) < NORMAL_EPSILON {
            *normal = Vec3::ZERO;
            normal[i] = 1.0;
            break;
        }
        if f64::from((normal[i] - -1.0).abs()) < NORMAL_EPSILON {
            *normal = Vec3::ZERO;
            normal[i] = -1.0;
            break;
        }
    }
}

/// `SnapPlane`.
pub fn snap_plane(normal: &mut Vec3, dist: &mut f32) {
    snap_vector(normal);
    if f64::from((*dist - q_rint(*dist)).abs()) < DIST_EPSILON {
        *dist = q_rint(*dist);
    }
}

/// `hash = (int)fabs(dist) / 8 & (PLANE_HASHES-1)`.
fn plane_hash(dist: f32) -> usize {
    let h = (f64::from(dist).abs() as i32) / 8;
    (h as usize) & (PLANE_HASHES - 1)
}

/// `ComputeAxisBase` (brush_primit.c). Like C, it "cleans" `normal` in
/// place: components below 1e-6 become 0 (callers pass the map plane's
/// own normal, so this changes the plane).
pub fn compute_axis_base(normal: &mut Vec3) -> (Vec3, Vec3) {
    for i in 0..3 {
        if f64::from(normal[i].abs()) < 1e-6 {
            normal[i] = 0.0;
        }
    }
    let n = *normal;
    // compute the two rotations around Y and Z to rotate X to normal
    let h = f64::from(fmadd(n[1], n[1], n[0] * n[0])).sqrt();
    let rot_y = (-f64::from(n[2]).atan2(h)) as f32;
    let rot_z = f64::from(n[1]).atan2(f64::from(n[0])) as f32;
    let (ry, rz) = (f64::from(rot_y), f64::from(rot_z));
    // rotate (0,1,0) and (0,0,1) to compute texX and texY
    let tex_x = Vec3([(-rz.sin()) as f32, rz.cos() as f32, 0.0]);
    // the texY vector is along -Z ( T texture coorinates axis )
    let tex_y = Vec3([
        (-ry.sin() * rz.cos()) as f32,
        (-ry.sin() * rz.sin()) as f32,
        (-ry.cos()) as f32,
    ]);
    (tex_x, tex_y)
}

/// `baseaxis` of map.c.
const BASEAXIS: [[f32; 3]; 18] = [
    [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], // floor
    [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], // ceiling
    [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], // west wall
    [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], // east wall
    [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], // south wall
    [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], // north wall
];

/// `TextureAxisFromPlane`: `(xv, yv)`.
fn texture_axis_from_plane(pln: &Plane) -> (Vec3, Vec3) {
    let mut best = 0.0f32;
    let mut bestaxis = 0;
    for i in 0..6 {
        let d = dot(pln.normal, Vec3(BASEAXIS[i * 3]));
        if d > best {
            best = d;
            bestaxis = i;
        }
    }
    (Vec3(BASEAXIS[bestaxis * 3 + 1]), Vec3(BASEAXIS[bestaxis * 3 + 2]))
}

/// `QuakeTextureVecs`: world-to-texture mapping vecs for the old brush
/// format.
fn quake_texture_vecs(plane: &Plane, shift: [f32; 2], rotate: f32, mut scale: [f32; 2]) -> [[f32; 4]; 2] {
    let (x, y) = texture_axis_from_plane(plane);
    let mut vecs = [x, y];
    if scale[0] == 0.0 {
        scale[0] = 1.0;
    }
    if scale[1] == 0.0 {
        scale[1] = 1.0;
    }
    // rotate axis
    let (sinv, cosv): (f32, f32) = if rotate == 0.0 {
        (0.0, 1.0)
    } else if rotate == 90.0 {
        (1.0, 0.0)
    } else if rotate == 180.0 {
        (0.0, -1.0)
    } else if rotate == 270.0 {
        (-1.0, 0.0)
    } else {
        let ang = (f64::from(rotate / 180.0) * Q_PI) as f32;
        (f64::from(ang).sin() as f32, f64::from(ang).cos() as f32)
    };
    let sv = if vecs[0][0] != 0.0 {
        0
    } else if vecs[0][1] != 0.0 {
        1
    } else {
        2
    };
    let tv = if vecs[1][0] != 0.0 {
        0
    } else if vecs[1][1] != 0.0 {
        1
    } else {
        2
    };
    for v in vecs.iter_mut() {
        let ns = fmadd(cosv, v[sv], -(sinv * v[tv]));
        let nt = fmadd(sinv, v[sv], cosv * v[tv]);
        v[sv] = ns;
        v[tv] = nt;
    }
    let mut out = [[0.0f32; 4]; 2];
    for i in 0..2 {
        for j in 0..3 {
            out[i][j] = vecs[i][j] / scale[i];
        }
    }
    out[0][3] = shift[0];
    out[1][3] = shift[1];
    out
}

impl Bsp {
    /// `AddPlaneToHash`.
    fn add_plane_to_hash(&mut self, p: usize) {
        let hash = plane_hash(self.planes[p].dist);
        self.planes[p].hash_chain = self.plane_hash[hash];
        self.plane_hash[hash] = Some(p);
    }

    /// `CreateNewFloatPlane`: -1 for a bad normal.
    fn create_new_float_plane(&mut self, normal: Vec3, dist: f32) -> Result<i32> {
        if vector_length(normal) < 0.5 {
            printf!("FloatPlane: bad normal\n");
            return Ok(-1);
        }
        // create a new plane
        if self.planes.len() + 2 > MAX_MAP_PLANES {
            bail!("MAX_MAP_PLANES");
        }
        let type_ = plane_type_for_normal(normal);
        let p = Plane { normal, dist, type_, hash_chain: None };
        let q = Plane {
            normal: Vec3([0.0 - normal[0], 0.0 - normal[1], 0.0 - normal[2]]),
            dist: -dist,
            type_,
            hash_chain: None,
        };
        let n = self.planes.len();
        // allways put axial planes facing positive first
        if type_ < 3 && (normal[0] < 0.0 || normal[1] < 0.0 || normal[2] < 0.0) {
            // flip order
            self.planes.push(q);
            self.planes.push(p);
            self.add_plane_to_hash(n);
            self.add_plane_to_hash(n + 1);
            return Ok(n as i32 + 1);
        }
        self.planes.push(p);
        self.planes.push(q);
        self.add_plane_to_hash(n);
        self.add_plane_to_hash(n + 1);
        Ok(n as i32)
    }

    /// `FindFloatPlane` (the `USE_HASHING` version). Like C, `normal` is
    /// snapped in place.
    pub fn find_float_plane(&mut self, normal: &mut Vec3, mut dist: f32) -> Result<i32> {
        snap_plane(normal, &mut dist);
        let hash = plane_hash(dist);
        // search the border bins as well
        for i in -1i32..=1 {
            let h = ((hash as i32 + i) as usize) & (PLANE_HASHES - 1);
            let mut p = self.plane_hash[h];
            while let Some(pi) = p {
                if plane_equal(&self.planes[pi], *normal, dist) {
                    return Ok(pi as i32);
                }
                p = self.planes[pi].hash_chain;
            }
        }
        self.create_new_float_plane(*normal, dist)
    }

    /// `FindFloatPlane` with a copy of `normal`.
    pub fn find_float_plane_v(&mut self, mut normal: Vec3, dist: f32) -> Result<i32> {
        self.find_float_plane(&mut normal, dist)
    }

    /// `MapPlaneFromPoints`.
    fn map_plane_from_points(&mut self, p0: Vec3, p1: Vec3, p2: Vec3) -> Result<i32> {
        let t1 = p0 - p1;
        let t2 = p2 - p1;
        let (normal, _) = vector_normalize(cross(t1, t2));
        let dist = dot(p0, normal);
        self.find_float_plane_v(normal, dist)
    }

    /// `SetBrushContents`: contentShader, contents, opaque and detail from
    /// the sides.
    fn set_brush_contents(&mut self, b: &mut Brush) {
        let mut contents = b.sides[0].contents;
        b.content_shader = b.sides[0].shader;
        let mut mixed = false;
        for s in b.sides.iter().skip(1) {
            if s.shader.is_none() {
                continue;
            }
            if s.contents != contents {
                mixed = true;
            }
        }
        if mixed {
            qprintf!("Entity {}, Brush {}: mixed face contents\n", b.entitynum, b.brushnum);
        }
        if (contents & CONTENTS_DETAIL) != 0 && (contents & CONTENTS_STRUCTURAL) != 0 {
            printf!(
                "Entity {}, Brush {}: mixed CONTENTS_DETAIL and CONTENTS_STRUCTURAL\n",
                self.entities.len() as i32 - 1,
                self.entity_source_brushes
            );
            contents &= !CONTENTS_DETAIL;
        }
        // the fulldetail flag will cause detail brushes to be
        // treated like normal brushes
        if self.opt.fulldetail {
            contents &= !CONTENTS_DETAIL;
        }
        // all translucent brushes that aren't specirically made structural will
        // be detail
        if (contents & CONTENTS_TRANSLUCENT) != 0 && (contents & CONTENTS_STRUCTURAL) == 0 {
            contents |= CONTENTS_DETAIL;
        }
        if (contents & CONTENTS_DETAIL) != 0 {
            self.map_stats.c_detail += 1;
            b.detail = true;
        } else {
            self.map_stats.c_structural += 1;
            b.detail = false;
        }
        b.opaque = (contents & CONTENTS_TRANSLUCENT) == 0;
        if (contents & CONTENTS_AREAPORTAL) != 0 {
            self.map_stats.c_areaportals += 1;
        }
        b.contents = contents;
    }

    /// `AddBrushBevels`: adds the planes needed to expand the brush against
    /// axial bounding boxes.
    fn add_brush_bevels(&mut self, b: &mut Brush) -> Result<()> {
        // add the axial planes
        let mut order = 0usize;
        for axis in 0..3 {
            for dir in [-1.0f32, 1.0] {
                // see if the plane is allready present
                let mut i = 0;
                while i < b.sides.len() {
                    if self.planes[b.sides[i].planenum as usize].normal[axis] == dir {
                        break;
                    }
                    i += 1;
                }
                if i == b.sides.len() {
                    // add a new side
                    if b.sides.len() == MAX_BUILD_SIDES {
                        bail!("MAX_BUILD_SIDES");
                    }
                    let mut normal = Vec3::ZERO;
                    normal[axis] = dir;
                    let dist = if dir == 1.0 { b.maxs[axis] } else { -b.mins[axis] };
                    let planenum = self.find_float_plane_v(normal, dist)?;
                    b.sides.push(Side {
                        planenum,
                        contents: b.sides[0].contents,
                        bevel: true,
                        ..Default::default()
                    });
                    self.map_stats.c_boxbevels += 1;
                }
                // if the plane is not in it canonical order, swap it
                if i != order {
                    b.sides.swap(order, i);
                }
                order += 1;
            }
        }

        // add the edge bevels
        if b.sides.len() == 6 {
            return Ok(()); // pure axial
        }
        // test the non-axial plane edges
        // this code tends to cause some problems...
        let mut i = 6;
        while i < b.sides.len() {
            let Some(w) = b.sides[i].winding.clone() else {
                i += 1;
                continue;
            };
            let n = w.p.len();
            for j in 0..n {
                let k = (j + 1) % n;
                let (mut vec, len) = vector_normalize(w.p[j] - w.p[k]);
                if f64::from(len) < 0.5 {
                    continue;
                }
                snap_vector(&mut vec);
                if (0..3).any(|k| vec[k] == -1.0 || vec[k] == 1.0) {
                    continue; // only test non-axial edges
                }
                // try the six possible slanted axials from this edge
                for axis in 0..3 {
                    for dir in [-1.0f32, 1.0] {
                        // construct a plane
                        let mut vec2 = Vec3::ZERO;
                        vec2[axis] = dir;
                        let (normal, len) = vector_normalize(cross(vec, vec2));
                        if f64::from(len) < 0.5 {
                            continue;
                        }
                        let dist = dot(w.p[j], normal);
                        // if all the points on all the sides are
                        // behind this plane, it is a proper edge bevel
                        let mut k = 0;
                        while k < b.sides.len() {
                            // if this plane has allready been used, skip it
                            if plane_equal(&self.planes[b.sides[k].planenum as usize], normal, dist) {
                                break;
                            }
                            if let Some(w2) = &b.sides[k].winding {
                                let front = w2.p.iter().any(|p| f64::from(dot(*p, normal) - dist) > 0.1);
                                if front {
                                    break; // point in front
                                }
                            }
                            k += 1;
                        }
                        if k != b.sides.len() {
                            continue; // wasn't part of the outer hull
                        }
                        // add this plane
                        if b.sides.len() == MAX_BUILD_SIDES {
                            bail!("MAX_BUILD_SIDES");
                        }
                        let planenum = self.find_float_plane_v(normal, dist)?;
                        b.sides.push(Side {
                            planenum,
                            contents: b.sides[0].contents,
                            bevel: true,
                            ..Default::default()
                        });
                        self.map_stats.c_edgebevels += 1;
                    }
                }
            }
            i += 1;
        }
        Ok(())
    }

    /// `FinishBrush`: makes the final brush from the build brush and links
    /// it to the current entity. `None` if it is not kept.
    fn finish_brush(&mut self, mut b: Brush) -> Result<Option<usize>> {
        let num_entities = self.entities.len();
        // liquids may need to have extra sides created for back sides
        // (AddBackSides is commented out in C)

        // create windings for sides and bounds for brush
        if !self.create_brush_windings(&mut b)? {
            // don't keep this brush
            return Ok(None);
        }
        // brushes that will not be visible at all are forced to be detail
        if (b.contents & (CONTENTS_PLAYERCLIP | CONTENTS_MONSTERCLIP)) != 0 {
            b.detail = true;
            self.map_stats.c_detail += 1;
        }
        // origin brushes are removed, but they set
        // the rotation origin for the rest of the brushes
        // in the entity.  After the entire entity is parsed,
        // the planenums and texinfos will be adjusted for
        // the origin brush
        if (b.contents & CONTENTS_ORIGIN) != 0 {
            if num_entities == 1 {
                printf!(
                    "Entity {}, Brush {}: origin brushes not allowed in world\n",
                    num_entities - 1,
                    self.entity_source_brushes
                );
                return Ok(None);
            }
            let sum = b.mins + b.maxs;
            let origin = Vec3(std::array::from_fn(|i| (0.5 * f64::from(sum[i])) as f32));
            let string = format!("{} {} {}", origin[0] as i32, origin[1] as i32, origin[2] as i32);
            let e = &mut self.entities[num_entities - 1];
            e.ent.set_key_value("origin", &string);
            e.origin = origin;
            // don't keep this brush
            return Ok(None);
        }
        if (b.contents & CONTENTS_AREAPORTAL) != 0 && num_entities != 1 {
            printf!(
                "Entity {}, Brush {}: areaportals only allowed in world\n",
                num_entities - 1,
                self.entity_source_brushes
            );
            return Ok(None);
        }
        self.add_brush_bevels(&mut b)?;
        // keep it
        b.entitynum = num_entities as i32 - 1;
        b.brushnum = self.entity_source_brushes;
        let index = self.brushes.len();
        b.original = index;
        self.brushes.push(b);
        self.entities[num_entities - 1].brushes.push_front(index);
        Ok(Some(index))
    }

    /// `ParseRawBrush`: just parses the sides, no validation.
    fn parse_raw_brush(&mut self, script: &mut Script) -> Result<Brush> {
        let mut b = Brush::default();
        if self.brush_primit == BPRIMIT_NEWBRUSHES {
            script.match_token("{")?;
        }
        loop {
            if !script.get_token(true)? {
                break;
            }
            if script.token() == "}" {
                break;
            }
            // brush primitive : here we may have to jump over brush epairs
            // ( only used in editor )
            if self.brush_primit == BPRIMIT_NEWBRUSHES {
                loop {
                    if script.token() != "(" {
                        script.get_token(false)?;
                    } else {
                        break;
                    }
                    script.get_token(true)?;
                }
            }
            script.unget_token();

            if b.sides.len() == MAX_BUILD_SIDES {
                bail!("MAX_BUILD_SIDES");
            }
            let mut side = Side::default();

            // read the three point plane definition
            let mut planepts = [Vec3::ZERO; 3];
            for p in planepts.iter_mut() {
                let m = script.parse_1d_matrix(3)?;
                *p = Vec3([m[0], m[1], m[2]]);
            }
            if self.brush_primit == BPRIMIT_NEWBRUSHES {
                // read the texture matrix
                let m = script.parse_2d_matrix(2, 3)?;
                side.tex_mat = [[m[0], m[1], m[2]], [m[3], m[4], m[5]]];
            }
            // read the texturedef
            script.get_token(false)?;
            let name = script.token().to_owned();

            // save the shader name for retexturing
            if self.map_indexed_shaders.len() == MAX_MAP_BRUSHSIDES {
                bail!("MAX_MAP_BRUSHSIDES");
            }
            self.map_indexed_shaders.push(name.clone());

            let mut shift = [0.0f32; 2];
            let mut rotate = 0.0f32;
            let mut scale = [0.0f32; 2];
            if self.brush_primit == BPRIMIT_OLDBRUSHES {
                script.get_token(false)?;
                shift[0] = atoi(script.token()) as f32;
                script.get_token(false)?;
                shift[1] = atoi(script.token()) as f32;
                script.get_token(false)?;
                rotate = atoi(script.token()) as f32;
                script.get_token(false)?;
                scale[0] = atof(script.token()) as f32;
                script.get_token(false)?;
                scale[1] = atof(script.token()) as f32;
            }

            // find default flags and values
            let si = self.shader_info_for_shader(&format!("textures/{name}"))?;
            side.shader = Some(si);
            side.surface_flags = self.shaders[si].surface_flags;
            side.value = self.shaders[si].value;
            side.contents = self.shaders[si].contents;

            // allow override of default flags and values
            // in Q3, the only thing you can override is DETAIL
            if script.token_available()? {
                script.get_token(false)?;
                let flags = atoi(script.token());
                if (flags & CONTENTS_DETAIL) != 0 {
                    side.contents |= CONTENTS_DETAIL;
                }
                script.get_token(false)?;
                script.get_token(false)?;
            }

            // find the plane number
            let planenum = self.map_plane_from_points(planepts[0], planepts[1], planepts[2])?;
            side.planenum = planenum;

            if self.brush_primit == BPRIMIT_OLDBRUSHES && planenum >= 0 {
                // get the texture mapping for this texturedef / plane combination
                // (C reads mapplanes[-1] for a bad plane; that side is
                // removed by RemoveDuplicateBrushPlanes anyway)
                side.vecs = quake_texture_vecs(&self.planes[planenum as usize], shift, rotate, scale);
            }
            b.sides.push(side);
        }
        if self.brush_primit == BPRIMIT_NEWBRUSHES {
            script.unget_token();
            script.match_token("}")?;
            script.match_token("}")?;
        }
        Ok(b)
    }

    /// `ParseBrush`.
    fn parse_brush(&mut self, script: &mut Script) -> Result<()> {
        let mut b = self.parse_raw_brush(script)?;
        b.portalareas = [-1, -1];
        b.entitynum = self.entities.len() as i32 - 1;
        b.brushnum = self.entity_source_brushes;

        // if there are mirrored planes, the entire brush is invalid
        if !remove_duplicate_brush_planes(&mut b) {
            return Ok(());
        }
        if b.sides.is_empty() {
            // C would read garbage from side 0 here
            return Ok(());
        }
        // get the content for the entire brush
        self.set_brush_contents(&mut b);

        // allow detail brushes to be removed
        if self.opt.nodetail && (b.contents & CONTENTS_DETAIL) != 0 {
            return Ok(());
        }
        // allow water brushes to be removed
        if self.opt.nowater && (b.contents & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER)) != 0 {
            return Ok(());
        }
        self.finish_brush(b)?;
        Ok(())
    }

    /// `MoveBrushesToWorld`: used by func_group.
    fn move_brushes_to_world(&mut self, e: usize) {
        let brushes: Vec<usize> = self.entities[e].brushes.drain_c_order().collect();
        for b in brushes {
            self.entities[0].brushes.push_front(b);
        }
        // move patches: the group's list goes in front of the world's
        let patches = std::mem::take(&mut self.entities[e].patches.0);
        self.entities[0].patches.0.extend(patches);
    }

    /// `AdjustBrushesForOrigin`.
    fn adjust_brushes_for_origin(&mut self, e: usize) -> Result<()> {
        let origin = self.entities[e].origin;
        let list: Vec<usize> = self.entities[e].brushes.iter().copied().collect();
        for bi in list {
            let mut b = std::mem::take(&mut self.brushes[bi]);
            for s in b.sides.iter_mut() {
                let pn = s.planenum as usize;
                let plane = self.planes[pn];
                let newdist = plane.dist - dot(plane.normal, origin);
                let mut normal = plane.normal;
                s.planenum = self.find_float_plane(&mut normal, newdist)?;
                // FindFloatPlane snaps the normal it was passed: the plane's own
                self.planes[pn].normal = normal;
            }
            self.create_brush_windings(&mut b)?;
            self.brushes[bi] = b;
        }
        for p in self.entities[e].patches.iter_mut() {
            for v in p.mesh.verts.iter_mut() {
                for i in 0..3 {
                    v.xyz[i] -= origin[i];
                }
            }
        }
        Ok(())
    }

    /// `ParseMapEntity`: `false` at the end of the file.
    fn parse_map_entity(&mut self, script: &mut Script) -> Result<bool> {
        if !script.get_token(true)? {
            return Ok(false);
        }
        if script.token() != "{" {
            let o = self.entities.last().map_or(Vec3::ZERO, |e| e.origin);
            bail!(
                "ParseEntity: {{ not found, found {} on line {} - last entity was at: <{:4.2}, {:4.2}, {:4.2}>...",
                script.token(),
                script.scriptline,
                o[0],
                o[1],
                o[2]
            );
        }
        if self.entities.len() == MAX_MAP_ENTITIES {
            bail!("num_entities == MAX_MAP_ENTITIES");
        }
        self.entity_source_brushes = 0;
        self.entities.push(MapEntity::default());
        let e = self.entities.len() - 1;

        loop {
            if !script.get_token(true)? {
                bail!("ParseEntity: EOF without closing brace");
            }
            if script.token() == "}" {
                break;
            }
            if script.token() == "{" {
                // parse a brush or patch
                if !script.get_token(true)? {
                    break;
                }
                match script.token() {
                    "patchDef2" => {
                        self.num_map_patches += 1;
                        self.parse_patch(script)?;
                    }
                    "terrainDef" => {
                        bail!("terrainDef: terrain is not supported (q3map/terrain.c is not ported)");
                    }
                    "brushDef" => {
                        if self.brush_primit == BPRIMIT_OLDBRUSHES {
                            bail!("old brush format not allowed in new brush format map");
                        }
                        self.brush_primit = BPRIMIT_NEWBRUSHES;
                        // parse brush primitive
                        self.parse_brush(script)?;
                    }
                    _ => {
                        if self.brush_primit == BPRIMIT_NEWBRUSHES {
                            bail!("new brush format not allowed in old brush format map");
                        }
                        self.brush_primit = BPRIMIT_OLDBRUSHES;
                        // parse old brush format
                        script.unget_token();
                        self.parse_brush(script)?;
                    }
                }
                self.entity_source_brushes += 1;
            } else {
                // parse a key / value pair
                let ep = parse_epair(script)?;
                self.entities[e].ent.epairs.insert(0, ep);
            }
        }

        self.entities[e].origin = self.entities[e].ent.vector_for_key("origin");

        // if there was an origin brush, offset all of the planes and texinfo
        // for all the brushes in the entity
        let o = self.entities[e].origin;
        if o[0] != 0.0 || o[1] != 0.0 || o[2] != 0.0 {
            self.adjust_brushes_for_origin(e)?;
        }

        // group_info entities are just for editor grouping
        // ignored
        if self.entities[e].ent.value_for_key("classname") == "group_info" {
            self.entities.pop();
            return Ok(true);
        }

        // group entities are just for editor convenience
        // toss all brushes into the world entity
        if self.entities[e].ent.value_for_key("classname") == "func_group" {
            if self.entities[e].ent.value_for_key("terrain") == "1" {
                printf!("WARNING: func_group terrain texturing is not supported (terrain.c is not ported)\n");
            }
            self.move_brushes_to_world(e);
            self.entities.pop();
            return Ok(true);
        }
        Ok(true)
    }

    /// `LoadMapFile`.
    pub fn load_map_file(&mut self, filename: &str) -> Result<()> {
        qprintf!("--- LoadMapFile ---\n");
        printf!("Loading map file {}\n", filename);

        let mut script = Script::load_file(filename, None)?;

        self.entities.clear();
        self.draw_surfs.clear();
        self.map_stats.c_detail = 0;
        self.brush_primit = BPRIMIT_UNDEFINED;

        while self.parse_map_entity(&mut script)? {}

        if self.entities.is_empty() {
            return Err(Error::new("LoadMapFile: no entities"));
        }
        let (mut mins, mut maxs) = clear_bounds();
        for &b in self.entities[0].brushes.iter() {
            add_point_to_bounds(self.brushes[b].mins, &mut mins, &mut maxs);
            add_point_to_bounds(self.brushes[b].maxs, &mut mins, &mut maxs);
        }
        self.map_mins = mins;
        self.map_maxs = maxs;

        qprintf!("{:5} total world brushes\n", self.entities[0].brushes.len());
        qprintf!("{:5} detail brushes\n", self.map_stats.c_detail);
        qprintf!("{:5} patches\n", self.num_map_patches);
        qprintf!("{:5} boxbevels\n", self.map_stats.c_boxbevels);
        qprintf!("{:5} edgebevels\n", self.map_stats.c_edgebevels);
        qprintf!("{:5} entities\n", self.entities.len());
        qprintf!("{:5} planes\n", self.planes.len());
        qprintf!("{:5} areaportals\n", self.map_stats.c_areaportals);
        qprintf!(
            "size: {:5.0},{:5.0},{:5.0} to {:5.0},{:5.0},{:5.0}\n",
            mins[0],
            mins[1],
            mins[2],
            maxs[0],
            maxs[1],
            maxs[2]
        );

        if self.opt.fakemap {
            let list: Vec<usize> = self.entities[0].brushes.iter().copied().collect();
            self.write_bsp_brush_map("fakemap.map", &list)?;
        }
        if self.opt.test_expand {
            self.test_expand_brushes()?;
        }
        Ok(())
    }

    /// `TestExpandBrushes`: expands all the brush planes and saves
    /// expanded.map to inspect the clipping bevels, then stops.
    fn test_expand_brushes(&mut self) -> Result<()> {
        let list: Vec<usize> = self.entities[0].brushes.iter().copied().collect();
        for &bi in &list {
            for i in 0..self.brushes[bi].sides.len() {
                let plane = self.planes[self.brushes[bi].sides[i].planenum as usize];
                let mut dist = plane.dist;
                for j in 0..3 {
                    dist = (f64::from(dist) + f64::from((16.0 * plane.normal[j]).abs())) as f32;
                }
                let pn = self.brushes[bi].sides[i].planenum as usize;
                let mut normal = plane.normal;
                let np = self.find_float_plane(&mut normal, dist)?;
                self.planes[pn].normal = normal;
                self.brushes[bi].sides[i].planenum = np;
            }
        }
        self.write_bsp_brush_map("expanded.map", &list)?;
        bail!("can't proceed after expanding brushes")
    }
}

/// `RemoveDuplicateBrushPlanes`: `false` if the brush has a mirrored set of
/// planes (encloses no volume). Also removes degenerate planes.
pub fn remove_duplicate_brush_planes(b: &mut Brush) -> bool {
    let mut i = 1;
    while i < b.sides.len() {
        // check for a degenerate plane
        if b.sides[i].planenum == -1 {
            printf!("Entity {}, Brush {}: degenerate plane\n", b.entitynum, b.brushnum);
            // remove it
            b.sides.remove(i);
            continue;
        }
        // check for duplication and mirroring
        let mut removed = false;
        for j in 0..i {
            if b.sides[i].planenum == b.sides[j].planenum {
                printf!("Entity {}, Brush {}: duplicate plane\n", b.entitynum, b.brushnum);
                // remove the second duplicate
                b.sides.remove(i);
                removed = true;
                break;
            }
            if b.sides[i].planenum == (b.sides[j].planenum ^ 1) {
                // mirror plane, brush is invalid
                printf!("Entity {}, Brush {}: mirrored plane\n", b.entitynum, b.brushnum);
                return false;
            }
        }
        if !removed {
            i += 1;
        }
    }
    true
}
