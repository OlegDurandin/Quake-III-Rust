//! be_aas_optimize.c. Keep ladder geometry and remap signed indices.
use crate::Vec3;
use q3_botlib::{aas::AasWorld, aasfile::*};

struct Optimized {
    vertices: Vec<Vec3>,
    edges: Vec<AasEdge>,
    edge_index: Vec<i32>,
    faces: Vec<AasFace>,
    face_index: Vec<i32>,
    areas: Vec<AasArea>,
    vmap: Vec<i32>,
    emap: Vec<i32>,
    fmap: Vec<i32>,
}
impl Optimized {
    /// `AAS_OptimizeAlloc`.
    fn new(w: &AasWorld) -> Self {
        Self {
            vertices: vec![],
            edges: vec![AasEdge::default()],
            edge_index: vec![],
            faces: vec![AasFace::default()],
            face_index: vec![],
            areas: vec![AasArea::default(); w.areas.len()],
            vmap: vec![0; w.vertexes.len()],
            emap: vec![0; w.edges.len()],
            fmap: vec![0; w.faces.len()],
        }
    }
    /// `AAS_OptimizeEdge`. The C sentinel is zero even for the first output vertex.
    fn edge(&mut self, w: &AasWorld, index: i32) -> i32 {
        let i = index.unsigned_abs() as usize;
        if self.emap[i] == 0 {
            let mut edge = w.edges[i];
            for v in &mut edge.v {
                let old = *v as usize;
                if self.vmap[old] == 0 {
                    self.vmap[old] = self.vertices.len() as i32;
                    self.vertices.push(w.vertexes[old]);
                }
                *v = self.vmap[old];
            }
            self.emap[i] = self.edges.len() as i32;
            self.edges.push(edge);
        }
        if index > 0 {
            self.emap[i]
        } else {
            -self.emap[i]
        }
    }
    /// `AAS_KeepFace`.
    fn keep_face(f: &AasFace) -> bool {
        f.faceflags & FACE_LADDER != 0
    }
    /// `AAS_OptimizeFace`.
    fn face(&mut self, w: &AasWorld, index: i32) -> i32 {
        let i = index.unsigned_abs() as usize;
        let mut f = w.faces[i];
        if !Self::keep_face(&f) {
            return 0;
        }
        if self.fmap[i] == 0 {
            let old = f.firstedge;
            f.firstedge = self.edge_index.len() as i32;
            for k in old..old + f.numedges {
                let e = self.edge(w, w.edgeindex[k as usize]);
                self.edge_index.push(e);
            }
            self.fmap[i] = self.faces.len() as i32;
            self.faces.push(f);
        }
        if index > 0 {
            self.fmap[i]
        } else {
            -self.fmap[i]
        }
    }
    /// `AAS_OptimizeArea`.
    fn area(&mut self, w: &AasWorld, i: usize) {
        let mut a = w.areas[i];
        let old = a.firstface;
        a.firstface = self.face_index.len() as i32;
        for k in old..old + a.numfaces {
            let f = self.face(w, w.faceindex[k as usize]);
            if f != 0 {
                self.face_index.push(f);
            }
        }
        a.numfaces = self.face_index.len() as i32 - a.firstface;
        self.areas[i] = a;
    }
    /// `AAS_OptimizeStore`.
    fn store(self, w: &mut AasWorld) {
        w.vertexes = self.vertices;
        w.edges = self.edges;
        w.edgeindex = self.edge_index;
        w.faces = self.faces;
        w.faceindex = self.face_index;
        w.areas = self.areas;
    }
}
/// `AAS_Optimize`.
pub(super) fn optimize(w: &mut AasWorld) {
    let mut out = Optimized::new(w);
    for a in 1..w.areas.len() {
        out.area(w, a);
    }
    for r in &mut w.reachability {
        if matches!(
            r.traveltype & TRAVELTYPE_MASK,
            TRAVEL_ELEVATOR | TRAVEL_JUMPPAD | TRAVEL_FUNCBOB
        ) {
            continue;
        }
        r.facenum = r.facenum.signum() * out.fmap[r.facenum.unsigned_abs() as usize];
        r.edgenum = r.edgenum.signum() * out.emap[r.edgenum.unsigned_abs() as usize];
    }
    out.store(w);
}
