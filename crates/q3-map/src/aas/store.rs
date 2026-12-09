//! aas_store.c. AAS signed indices, dummy records and the convex area geometry.
use super::{config::Config, planes::Planes, portals::Portals, tree::Tree};
use crate::{
    Vec3,
    mathlib::{add_point_to_bounds, clear_bounds, q_rint},
};
use q3_botlib::{aas::AasWorld, aasfile::*};
use q3_shared::surfaceflags::*;
use std::collections::HashMap;
pub(super) fn area_contents(c: i32) -> i32 {
    [
        (CONTENTS_WATER, AREACONTENTS_WATER),
        (CONTENTS_LAVA, AREACONTENTS_LAVA),
        (CONTENTS_SLIME, AREACONTENTS_SLIME),
        (CONTENTS_CLUSTERPORTAL, AREACONTENTS_CLUSTERPORTAL),
        (CONTENTS_TELEPORTER, AREACONTENTS_TELEPORTER),
        (CONTENTS_JUMPPAD, AREACONTENTS_JUMPPAD),
        (CONTENTS_MOVER, AREACONTENTS_MOVER),
        (CONTENTS_DONOTENTER, AREACONTENTS_DONOTENTER),
        (CONTENTS_NOTTEAM1, AREACONTENTS_NOTTEAM1),
        (CONTENTS_NOTTEAM2, AREACONTENTS_NOTTEAM2),
    ]
    .into_iter()
    .filter(|(a, _)| c & a != 0)
    .fold(0, |acc, (_, v)| acc | v)
}
struct Store<'a> {
    world: AasWorld,
    vertices: HashMap<[i32; 2], Vec<i32>>,
    edges: HashMap<[i32; 2], i32>,
    planes: Vec<Vec<i32>>,
    faces: Vec<i32>,
    areas: HashMap<usize, i32>,
    tree: &'a Tree,
    portals: &'a Portals,
    ps: &'a Planes,
    all: i32,
}
impl Store<'_> {
    /// `AAS_GetVertex`.
    /// Includes `AAS_HashVec`.
    fn vertex(&mut self, mut v: Vec3) -> i32 {
        for x in &mut v.0 {
            let r = q_rint(*x);
            if f64::from((*x - r).abs()) < 0.01 {
                *x = r
            }
        }
        let key = [v[0], v[1]].map(|x| (65535 + (f64::from(x) + 0.5) as i32) >> 7);
        let bin = self.vertices.entry(key).or_default();
        for &i in bin.iter().rev() {
            if (0..3).all(|k| f64::from((self.world.vertexes[i as usize][k] - v[k]).abs()) < 0.1) {
                return i;
            }
        }
        let i = self.world.vertexes.len() as i32;
        self.world.vertexes.push(v);
        bin.push(i);
        i
    }
    /// `AAS_GetEdge`.
    /// Includes `AAS_FindHashedEdge`, `AAS_AddEdgeToHash`.
    fn edge(&mut self, v: [i32; 2]) -> i32 {
        if v[0] == v[1] {
            return 0;
        }
        if let Some(&i) = self.edges.get(&v) {
            return i;
        }
        let i = self.world.edges.len() as i32;
        self.world.edges.push(AasEdge { v });
        self.edges.insert(v, i);
        self.edges.insert([v[1], v[0]], -i);
        i
    }
    /// `AAS_GetPlane`.
    /// Includes `AAS_FindHashedPlane`, `AAS_AddPlaneToHash`, `AAS_PlaneEqual`, `AAS_PlaneTypeForNormal`.
    fn plane(&mut self, id: usize) -> i32 {
        let p = self.ps.data[id];
        let h = (p.dist.abs() as usize / 8) & 1023;
        for k in [1023, 0, 1] {
            for &i in self.planes[(h + k) & 1023].iter().rev() {
                let q = self.world.planes[i as usize];
                if f64::from((q.dist - p.dist).abs()) < 0.05
                    && (0..3).all(|j| f64::from((q.normal[j] - p.normal[j]).abs()) < 0.0001)
                {
                    return i;
                }
            }
        }
        let flipped = p.kind < 3 && p.normal.0.iter().any(|&v| v < 0.);
        let inv = AasPlane {
            normal: -p.normal,
            dist: -p.dist,
            kind: p.kind,
        };
        let i = self.world.planes.len() as i32;
        self.world
            .planes
            .extend(if flipped { [inv, p] } else { [p, inv] });
        // C returns before inserting a newly flipped axial pair into the hash.
        if flipped {
            return i + 1;
        }
        self.planes[h].extend([i + 1, i]);
        i
    }

    /// `AAS_GetFace`.
    fn face(&mut self, id: usize, node: usize, area: i32) -> i32 {
        let saved = self.faces[id];
        if saved != 0 {
            self.world.faces[saved as usize].backarea = area;
            return -saved;
        }
        let p = &self.portals.faces[id];
        let side = usize::from(p.ends[1] == node);
        let pid = p.plane ^ side;
        let flags = p.flags;
        let mut winding = p.w.clone();
        if side != 0 {
            winding = winding.reverse()
        }
        let first = self.world.edgeindex.len();
        // AAS_GetEdge looks up both endpoints each time. A vertex inserted by
        // a later edge can become the newest epsilon match for the first point.
        for j in 0..winding.p.len() {
            let v1 = self.vertex(winding.p[j]);
            let v2 = self.vertex(winding.p[(j + 1) % winding.p.len()]);
            let e = self.edge([v1, v2]);
            if e != 0 {
                self.world.edgeindex.push(e)
            }
        }
        let count = self.world.edgeindex.len() - first;
        if count == 0 {
            return 0;
        }
        let i = self.world.faces.len() as i32;
        let pn = self.plane(pid);
        self.world.faces.push(AasFace {
            planenum: pn,
            faceflags: flags,
            firstedge: first as i32,
            numedges: count as i32,
            frontarea: area,
            backarea: 0,
        });
        self.faces[id] = i;
        i
    }
    /// `AAS_StoreArea`.
    /// Includes `AAS_StoreAreaSettings`, `AAS_CreateAreaSettings`.
    fn area(&mut self, node: usize) -> i32 {
        let n = &self.tree.nodes[node];
        let (mins, maxs) = clear_bounds();
        let mut a = AasArea {
            mins,
            maxs,
            areanum: self.world.areas.len() as i32,
            firstface: self.world.faceindex.len() as i32,
            ..Default::default()
        };
        let mut flags = 0;
        for &id in &self.portals.links[node] {
            let fi = self.face(id, node, a.areanum);
            if fi == 0 {
                continue;
            }
            self.world.faceindex.push(fi);
            a.numfaces += 1;
            let f = self.world.faces[fi.unsigned_abs() as usize];
            flags |= f.faceflags;
            let mut center = Vec3::ZERO;
            for &ei in
                &self.world.edgeindex[f.firstedge as usize..(f.firstedge + f.numedges) as usize]
            {
                for vi in self.world.edges[ei.unsigned_abs() as usize].v {
                    let v = self.world.vertexes[vi as usize];
                    center += v;
                    add_point_to_bounds(v, &mut a.mins, &mut a.maxs)
                }
            }
            a.center += Vec3(
                center
                    .0
                    .map(|x| (f64::from(x) * (1. / f64::from(f.numedges * 2))) as f32),
            );
        }
        if a.numfaces == 0 {
            return 0;
        }
        a.center = Vec3(
            a.center
                .0
                .map(|x| (f64::from(x) * (1. / f64::from(a.numfaces))) as f32),
        );
        self.world.areas.push(a);
        let contents = area_contents(n.contents) | ((n.model & 255) << 24);
        self.world.areasettings.push(AasAreaSettings {
            presencetype: self.all & !n.presence,
            contents,
            areaflags: i32::from(flags & FACE_GROUND != 0) * AREA_GROUNDED
                | i32::from(flags & FACE_LADDER != 0) * AREA_LADDER
                | i32::from(
                    contents & (AREACONTENTS_WATER | AREACONTENTS_SLIME | AREACONTENTS_LAVA) != 0,
                ) * AREA_LIQUID,
            ..Default::default()
        });
        -a.areanum
    }
    /// `AAS_StoreTree_r`.
    fn node(&mut self, n: usize) -> i32 {
        let node = &self.tree.nodes[n];
        if let Some(a) = node.alias {
            return self.node(a);
        }
        if let Some((id, c)) = node.branch {
            let index = self.world.nodes.len();
            self.world.nodes.push(AasNode::default());
            let pn = self.plane(id);
            let children = c.map(|k| self.node(k));
            self.world.nodes[index] = AasNode {
                planenum: pn,
                children,
            };
            index as i32
        } else if node.contents & CONTENTS_SOLID != 0 {
            0
        } else if let Some(&v) = self.areas.get(&n) {
            v
        } else {
            let v = self.area(n);
            self.areas.insert(n, v);
            v
        }
    }
}
/// `AAS_StoreFile`.
/// Includes `AAS_InitMaxAAS`, `AAS_AllocMaxAAS`, `AAS_StoreBoundingBoxes`.
pub(super) fn store(
    tree: &Tree,
    portals: &Portals,
    ps: &Planes,
    cfg: &Config,
    all: i32,
) -> AasWorld {
    let mut s = Store {
        world: AasWorld::default(),
        vertices: HashMap::new(),
        edges: HashMap::new(),
        planes: vec![vec![]; 1024],
        faces: vec![0; portals.faces.len()],
        areas: HashMap::new(),
        tree,
        portals,
        ps,
        all,
    };
    s.world.edges.push(Default::default());
    s.world.faces.push(Default::default());
    s.world.nodes.push(Default::default());
    s.world.areas.push(Default::default());
    s.world.areasettings.push(Default::default());
    s.world.bboxes = cfg.bboxes.clone();
    s.node(0);
    s.world
}
