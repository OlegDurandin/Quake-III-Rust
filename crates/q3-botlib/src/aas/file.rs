//! Loading and writing `.aas` files.
//!
//! Port of `code/botlib/be_aas_file.c`. The file is a header (ident,
//! version, BSP checksum, 14 lump directory entries) followed by the lumps,
//! all little-endian. Version 5 files have the header after the first 8
//! bytes scrambled with a simple XOR pattern (`AAS_DData`).
//!
//! The C code reads the lumps straight into memory and byte-swaps them in
//! place (`AAS_SwapAASData`); here each record is decoded field by field from
//! little-endian bytes, which gives the same result on any host. Lumps and
//! every cross-reference between them are bounds-checked after loading, so
//! the rest of the AAS code can index the arrays directly.

use q3_shared::math::Vec3;

use super::AasWorld;
use crate::aasfile::*;
use crate::{bot_print, BotImport, PRT_ERROR, PRT_MESSAGE, PRT_WARNING};
use crate::{BLERR_CANNOTOPENAASFILE, BLERR_CANNOTREADAASLUMP, BLERR_NOERROR, BLERR_WRONGAASFILEID, BLERR_WRONGAASFILEVERSION};

/// `sizeof(aas_header_t)`.
pub const AAS_HEADER_SIZE: usize = 12 + AAS_LUMPS * 8;

// on-disk record sizes (`sizeof` of the C structs)
const SIZE_BBOX: usize = 32;
const SIZE_VERTEX: usize = 12;
const SIZE_PLANE: usize = 20;
const SIZE_EDGE: usize = 8;
const SIZE_INDEX: usize = 4;
const SIZE_FACE: usize = 24;
const SIZE_AREA: usize = 48;
const SIZE_AREASETTINGS: usize = 28;
/// 42 bytes of fields, padded to a multiple of 4 by the C compiler.
const SIZE_REACHABILITY: usize = 44;
const SIZE_NODE: usize = 12;
const SIZE_PORTAL: usize = 20;
const SIZE_CLUSTER: usize = 16;

/// `AAS_DData`: the XOR scrambling of a version 5 header (applied to the
/// bytes after ident and version). Its own inverse.
pub fn aas_ddata(data: &mut [u8]) {
    for (i, b) in data.iter_mut().enumerate() {
        // C: `(unsigned char) i * 119`, stored back into a byte
        *b ^= (i as u8).wrapping_mul(119);
    }
}

/// Little-endian field reader over one record.
struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}

impl Rd<'_> {
    fn i32(&mut self) -> i32 {
        let v = i32::from_le_bytes(self.b[self.o..self.o + 4].try_into().unwrap());
        self.o += 4;
        v
    }
    fn f32(&mut self) -> f32 {
        f32::from_bits(self.i32() as u32)
    }
    fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes([self.b[self.o], self.b[self.o + 1]]);
        self.o += 2;
        v
    }
    fn vec3(&mut self) -> Vec3 {
        Vec3([self.f32(), self.f32(), self.f32()])
    }
}

/// Little-endian record writer.
struct Wr(Vec<u8>);

impl Wr {
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.i32(v.to_bits() as i32);
    }
    fn vec3(&mut self, v: Vec3) {
        for x in v.0 {
            self.f32(x);
        }
    }
}

fn read_header(data: &[u8]) -> AasHeader {
    let mut r = Rd { b: data, o: 0 };
    let mut h = AasHeader { ident: r.i32(), version: r.i32(), bspchecksum: r.i32(), ..Default::default() };
    for lump in &mut h.lumps {
        lump.fileofs = r.i32();
        lump.filelen = r.i32();
    }
    h
}

/// `AAS_LoadAASLump`: the records of one lump. A lump that doesn't fit in
/// the file is an error (the C code would read past the end of the file).
fn load_lump<T>(
    data: &[u8],
    lump: AasLump,
    lastoffset: &mut usize,
    size: usize,
    decode: impl Fn(&mut Rd) -> T,
) -> Option<Vec<T>> {
    if lump.filelen == 0 {
        return Some(Vec::new());
    }
    // ioq3-style hardening: reject negative and out-of-file lumps
    if lump.fileofs < 0 || lump.filelen < 0 {
        return None;
    }
    let (ofs, len) = (lump.fileofs as usize, lump.filelen as usize);
    if ofs != *lastoffset {
        bot_print!(PRT_WARNING, "AAS file not sequentially read\n");
    }
    let end = ofs.checked_add(len)?;
    if end > data.len() {
        return None;
    }
    *lastoffset = end;
    // the record count truncates a partial trailing record, as in C
    let bytes = &data[ofs..end];
    Some((0..len / size).map(|i| decode(&mut Rd { b: &bytes[i * size..(i + 1) * size], o: 0 })).collect())
}

impl AasWorld {
    /// `AAS_DumpAASData`: drops the loaded file data.
    pub fn dump_aas_data(&mut self) {
        self.bboxes = Vec::new();
        self.vertexes = Vec::new();
        self.planes = Vec::new();
        self.edges = Vec::new();
        self.edgeindex = Vec::new();
        self.faces = Vec::new();
        self.faceindex = Vec::new();
        self.areas = Vec::new();
        self.areasettings = Vec::new();
        self.reachability = Vec::new();
        self.nodes = Vec::new();
        self.portals = Vec::new();
        self.portalindex = Vec::new();
        self.clusters = Vec::new();
        self.loaded = false;
        self.initialized = false;
        self.savefile = false;
    }

    /// `AAS_LoadAASFile`: loads `filename` through the engine file system.
    ///
    /// `bspchecksum` is the expected map checksum (C: `sv_mapChecksum`);
    /// `None` skips the check and takes the file's checksum. Returns a
    /// `BLERR_*` code.
    ///
    /// ioq3 fix: bounding box coordinates are swapped as floats
    /// (`LittleFloat`, C used `LittleLong`); decoding little-endian floats
    /// directly covers this. Added hardening: lumps must lie inside the file
    /// and all lump cross-references must be in range
    /// ([`AasWorld::validate_aas_data`]), else `BLERR_CANNOTREADAASLUMP`.
    pub fn load_aas_file(&mut self, imp: &mut dyn BotImport, filename: &str, bspchecksum: Option<i32>) -> i32 {
        bot_print!(PRT_MESSAGE, "trying to load {}\n", filename);
        self.dump_aas_data();
        let Some(data) = imp.read_file(filename) else {
            self.error(&format!("can't open {filename}\n"));
            return BLERR_CANNOTOPENAASFILE;
        };
        if data.len() < AAS_HEADER_SIZE {
            // C reads a short header as garbage; treat as not an AAS file
            self.error(&format!("{filename} is not an AAS file\n"));
            return BLERR_WRONGAASFILEID;
        }
        let mut hdr = data[..AAS_HEADER_SIZE].to_vec();
        let ident = i32::from_le_bytes(hdr[0..4].try_into().unwrap());
        if ident != AASID {
            self.error(&format!("{filename} is not an AAS file\n"));
            return BLERR_WRONGAASFILEID;
        }
        let version = i32::from_le_bytes(hdr[4..8].try_into().unwrap());
        if version != AASVERSION_OLD && version != AASVERSION {
            self.error(&format!("aas file {filename} is version {version}, not {AASVERSION}\n"));
            return BLERR_WRONGAASFILEVERSION;
        }
        if version == AASVERSION {
            aas_ddata(&mut hdr[8..]);
        }
        let header = read_header(&hdr);
        match bspchecksum {
            Some(sum) => {
                self.bspchecksum = sum;
                if header.bspchecksum != sum {
                    self.error(&format!("aas file {filename} is out of date\n"));
                    return BLERR_WRONGAASFILEVERSION;
                }
            }
            None => self.bspchecksum = header.bspchecksum,
        }

        let mut last = AAS_HEADER_SIZE;
        macro_rules! lump {
            ($field:ident, $num:expr, $size:expr, $decode:expr) => {
                match load_lump(&data, header.lumps[$num], &mut last, $size, $decode) {
                    Some(v) => self.$field = v,
                    None => {
                        self.error(&format!("can't read aas lump {} of {}\n", $num, filename));
                        self.dump_aas_data();
                        return BLERR_CANNOTREADAASLUMP;
                    }
                }
            };
        }
        lump!(bboxes, AASLUMP_BBOXES, SIZE_BBOX, |r| AasBBox {
            presencetype: r.i32(),
            flags: r.i32(),
            mins: r.vec3(),
            maxs: r.vec3(),
        });
        lump!(vertexes, AASLUMP_VERTEXES, SIZE_VERTEX, |r| r.vec3());
        lump!(planes, AASLUMP_PLANES, SIZE_PLANE, |r| AasPlane { normal: r.vec3(), dist: r.f32(), kind: r.i32() });
        lump!(edges, AASLUMP_EDGES, SIZE_EDGE, |r| AasEdge { v: [r.i32(), r.i32()] });
        lump!(edgeindex, AASLUMP_EDGEINDEX, SIZE_INDEX, |r| r.i32());
        lump!(faces, AASLUMP_FACES, SIZE_FACE, |r| AasFace {
            planenum: r.i32(),
            faceflags: r.i32(),
            numedges: r.i32(),
            firstedge: r.i32(),
            frontarea: r.i32(),
            backarea: r.i32(),
        });
        lump!(faceindex, AASLUMP_FACEINDEX, SIZE_INDEX, |r| r.i32());
        lump!(areas, AASLUMP_AREAS, SIZE_AREA, |r| AasArea {
            areanum: r.i32(),
            numfaces: r.i32(),
            firstface: r.i32(),
            mins: r.vec3(),
            maxs: r.vec3(),
            center: r.vec3(),
        });
        lump!(areasettings, AASLUMP_AREASETTINGS, SIZE_AREASETTINGS, |r| AasAreaSettings {
            contents: r.i32(),
            areaflags: r.i32(),
            presencetype: r.i32(),
            cluster: r.i32(),
            clusterareanum: r.i32(),
            numreachableareas: r.i32(),
            firstreachablearea: r.i32(),
        });
        lump!(reachability, AASLUMP_REACHABILITY, SIZE_REACHABILITY, |r| AasReachability {
            areanum: r.i32(),
            facenum: r.i32(),
            edgenum: r.i32(),
            start: r.vec3(),
            end: r.vec3(),
            traveltype: r.i32(),
            traveltime: r.u16(),
        });
        lump!(nodes, AASLUMP_NODES, SIZE_NODE, |r| AasNode { planenum: r.i32(), children: [r.i32(), r.i32()] });
        lump!(portals, AASLUMP_PORTALS, SIZE_PORTAL, |r| AasPortal {
            areanum: r.i32(),
            frontcluster: r.i32(),
            backcluster: r.i32(),
            clusterareanum: [r.i32(), r.i32()],
        });
        lump!(portalindex, AASLUMP_PORTALINDEX, SIZE_INDEX, |r| r.i32());
        lump!(clusters, AASLUMP_CLUSTERS, SIZE_CLUSTER, |r| AasCluster {
            numareas: r.i32(),
            numreachabilityareas: r.i32(),
            numportals: r.i32(),
            firstportal: r.i32(),
        });

        if let Err(what) = self.validate_aas_data() {
            self.error(&format!("aas file {filename} is corrupt: {what}\n"));
            self.dump_aas_data();
            return BLERR_CANNOTREADAASLUMP;
        }
        self.loaded = true;
        BLERR_NOERROR
    }

    /// Checks every index stored in the lumps against the lump sizes (not in
    /// C, which trusts the file). Run after loading.
    pub fn validate_aas_data(&self) -> Result<(), String> {
        let range = |first: i32, num: i32, size: usize| -> bool {
            first >= 0 && num >= 0 && (first as i64 + num as i64) <= size as i64
        };
        let idx = |i: i32, size: usize| -> bool { i >= 0 && (i as usize) < size };
        let (nv, np, ne, nf, na, nn, npo, nc) = (
            self.vertexes.len(),
            self.planes.len(),
            self.edges.len(),
            self.faces.len(),
            self.areas.len(),
            self.nodes.len(),
            self.portals.len(),
            self.clusters.len(),
        );
        // the 1.32 point release (pak4) ships stripped AAS files: no
        // vertexes and only the dummy edge 0 / face 0, which point at 0
        let vert = |v: i32| idx(v, nv) || (nv == 0 && v == 0);
        for (i, e) in self.edges.iter().enumerate() {
            if !vert(e.v[0]) || !vert(e.v[1]) {
                return Err(format!("edge {i} vertex out of range"));
            }
        }
        for &e in &self.edgeindex {
            if e.unsigned_abs() as usize >= ne {
                return Err(format!("edge index {e} out of range"));
            }
        }
        for (i, f) in self.faces.iter().enumerate() {
            if !idx(f.planenum, np)
                || !range(f.firstedge, f.numedges, self.edgeindex.len())
                || !idx(f.frontarea, na.max(1))
                || !idx(f.backarea, na.max(1))
            {
                return Err(format!("face {i} out of range"));
            }
        }
        for &f in &self.faceindex {
            if f.unsigned_abs() as usize >= nf {
                return Err(format!("face index {f} out of range"));
            }
        }
        for (i, a) in self.areas.iter().enumerate() {
            if !range(a.firstface, a.numfaces, self.faceindex.len()) {
                return Err(format!("area {i} faces out of range"));
            }
        }
        if self.areasettings.len() != na {
            return Err(format!("{} area settings for {} areas", self.areasettings.len(), na));
        }
        for (i, s) in self.areasettings.iter().enumerate() {
            if !range(s.firstreachablearea, s.numreachableareas, self.reachability.len()) {
                return Err(format!("area {i} reachabilities out of range"));
            }
            let ok = if s.cluster >= 0 { (s.cluster as usize) < nc.max(1) } else { (s.cluster.unsigned_abs() as usize) < npo };
            if !ok {
                return Err(format!("area {i} cluster {} out of range", s.cluster));
            }
        }
        for (i, r) in self.reachability.iter().enumerate() {
            if !idx(r.areanum, na) {
                return Err(format!("reachability {i} area out of range"));
            }
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if !idx(n.planenum, np) {
                return Err(format!("node {i} plane out of range"));
            }
            for &c in &n.children {
                let ok = if c >= 0 { (c as usize) < nn } else { (c.unsigned_abs() as usize) < na };
                if !ok {
                    return Err(format!("node {i} child {c} out of range"));
                }
            }
        }
        for (i, p) in self.portals.iter().enumerate() {
            if !idx(p.areanum, na) || !idx(p.frontcluster, nc) || !idx(p.backcluster, nc) {
                return Err(format!("portal {i} out of range"));
            }
        }
        for &p in &self.portalindex {
            if !idx(p, npo) {
                return Err(format!("portal index {p} out of range"));
            }
        }
        for (i, c) in self.clusters.iter().enumerate() {
            if !range(c.firstportal, c.numportals, self.portalindex.len()) {
                return Err(format!("cluster {i} portals out of range"));
            }
        }
        Ok(())
    }

    /// Serializes the loaded data as a version 5 AAS file (header scrambled
    /// with [`aas_ddata`]): the body of `AAS_WriteAASFile` and
    /// `AAS_WriteAASLump`.
    pub fn aas_file_bytes(&self) -> Vec<u8> {
        let mut w = Wr(vec![0u8; AAS_HEADER_SIZE]);
        let mut lumps = [AasLump::default(); AAS_LUMPS];
        let mut lump = |w: &mut Wr, num: usize, body: &dyn Fn(&mut Wr)| {
            let start = w.0.len();
            body(w);
            lumps[num] = AasLump { fileofs: start as i32, filelen: (w.0.len() - start) as i32 };
        };
        lump(&mut w, AASLUMP_BBOXES, &|w| {
            for b in &self.bboxes {
                w.i32(b.presencetype);
                w.i32(b.flags);
                w.vec3(b.mins);
                w.vec3(b.maxs);
            }
        });
        lump(&mut w, AASLUMP_VERTEXES, &|w| self.vertexes.iter().for_each(|&v| w.vec3(v)));
        lump(&mut w, AASLUMP_PLANES, &|w| {
            for p in &self.planes {
                w.vec3(p.normal);
                w.f32(p.dist);
                w.i32(p.kind);
            }
        });
        lump(&mut w, AASLUMP_EDGES, &|w| {
            for e in &self.edges {
                w.i32(e.v[0]);
                w.i32(e.v[1]);
            }
        });
        lump(&mut w, AASLUMP_EDGEINDEX, &|w| self.edgeindex.iter().for_each(|&i| w.i32(i)));
        lump(&mut w, AASLUMP_FACES, &|w| {
            for f in &self.faces {
                for v in [f.planenum, f.faceflags, f.numedges, f.firstedge, f.frontarea, f.backarea] {
                    w.i32(v);
                }
            }
        });
        lump(&mut w, AASLUMP_FACEINDEX, &|w| self.faceindex.iter().for_each(|&i| w.i32(i)));
        lump(&mut w, AASLUMP_AREAS, &|w| {
            for a in &self.areas {
                w.i32(a.areanum);
                w.i32(a.numfaces);
                w.i32(a.firstface);
                w.vec3(a.mins);
                w.vec3(a.maxs);
                w.vec3(a.center);
            }
        });
        lump(&mut w, AASLUMP_AREASETTINGS, &|w| {
            for s in &self.areasettings {
                for v in [
                    s.contents,
                    s.areaflags,
                    s.presencetype,
                    s.cluster,
                    s.clusterareanum,
                    s.numreachableareas,
                    s.firstreachablearea,
                ] {
                    w.i32(v);
                }
            }
        });
        lump(&mut w, AASLUMP_REACHABILITY, &|w| {
            for r in &self.reachability {
                w.i32(r.areanum);
                w.i32(r.facenum);
                w.i32(r.edgenum);
                w.vec3(r.start);
                w.vec3(r.end);
                w.i32(r.traveltype);
                w.0.extend_from_slice(&r.traveltime.to_le_bytes());
                // struct padding
                w.0.extend_from_slice(&[0, 0]);
            }
        });
        lump(&mut w, AASLUMP_NODES, &|w| {
            for n in &self.nodes {
                w.i32(n.planenum);
                w.i32(n.children[0]);
                w.i32(n.children[1]);
            }
        });
        lump(&mut w, AASLUMP_PORTALS, &|w| {
            for p in &self.portals {
                for v in [p.areanum, p.frontcluster, p.backcluster, p.clusterareanum[0], p.clusterareanum[1]] {
                    w.i32(v);
                }
            }
        });
        lump(&mut w, AASLUMP_PORTALINDEX, &|w| self.portalindex.iter().for_each(|&i| w.i32(i)));
        lump(&mut w, AASLUMP_CLUSTERS, &|w| {
            for c in &self.clusters {
                for v in [c.numareas, c.numreachabilityareas, c.numportals, c.firstportal] {
                    w.i32(v);
                }
            }
        });

        let mut hdr = Wr(Vec::with_capacity(AAS_HEADER_SIZE));
        hdr.i32(AASID);
        hdr.i32(AASVERSION);
        hdr.i32(self.bspchecksum);
        for l in &lumps {
            hdr.i32(l.fileofs);
            hdr.i32(l.filelen);
        }
        aas_ddata(&mut hdr.0[8..]);
        w.0[..AAS_HEADER_SIZE].copy_from_slice(&hdr.0);
        w.0
    }

    /// `AAS_WriteAASFile`: writes the loaded data to `filename` through the
    /// engine. Unlike C, the in-memory data stays usable afterwards (it is
    /// not byte-swapped in place).
    pub fn write_aas_file(&self, imp: &mut dyn BotImport, filename: &str) -> bool {
        bot_print!(PRT_MESSAGE, "writing {}\n", filename);
        let bytes = self.aas_file_bytes();
        if !imp.write_file(filename, &bytes) {
            bot_print!(PRT_ERROR, "error opening {}\n", filename);
            return false;
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::BspTrace;
    use q3_common::fs::pk3::ZipArchive;
    use std::path::PathBuf;

    /// A `BotImport` serving files from pak0.pk3 with an empty world.
    pub(crate) struct PakImport {
        pub pak: ZipArchive,
    }

    impl BotImport for PakImport {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace { fraction: 1.0, endpos: end, ..Default::default() }
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace { fraction: 1.0, endpos: end, ..Default::default() }
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> String {
            String::new()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            Default::default()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
            let e = self.pak.find(qpath)?.clone();
            self.pak.read(&e).ok()
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    pub(crate) fn pak_import() -> Option<PakImport> {
        pak_import_named("pak0.pk3")
    }

    /// An import reading from one retail pak only.
    pub(crate) fn pak_import_named(pak: &str) -> Option<PakImport> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3").join(pak);
        if !p.exists() {
            return None;
        }
        Some(PakImport { pak: ZipArchive::open(&p).ok()? })
    }

    #[test]
    fn ddata_roundtrip() {
        let mut b: Vec<u8> = (0..=255).collect();
        aas_ddata(&mut b);
        assert_eq!(b[1], 1 ^ 119);
        aas_ddata(&mut b);
        assert!(b.iter().enumerate().all(|(i, &x)| x as usize == i));
    }

    #[test]
    fn load_q3dm17_and_rewrite() {
        let Some(mut imp) = pak_import() else { return };
        let mut aas = AasWorld::default();
        assert_eq!(aas.load_aas_file(&mut imp, "maps/q3dm17.aas", None), BLERR_NOERROR);
        assert!(aas.loaded);
        assert!(aas.areas.len() > 100);
        assert_eq!(aas.areas.len(), aas.areasettings.len());
        assert!(aas.nodes.len() > 1 && aas.planes.len() > 1 && !aas.reachability.is_empty());
        assert!(aas.clusters.len() > 1);
        // the area numbers stored in the records match their index
        assert!(aas.areas.iter().enumerate().skip(1).all(|(i, a)| a.areanum == i as i32));

        // a wrong checksum is rejected
        let sum = aas.bspchecksum;
        let mut other = AasWorld::default();
        assert_eq!(other.load_aas_file(&mut imp, "maps/q3dm17.aas", Some(sum ^ 1)), BLERR_WRONGAASFILEVERSION);

        // the written file has the original's lumps; its header is always
        // version 5 (scrambled) while the retail file may be version 4
        let orig = imp.read_file("maps/q3dm17.aas").unwrap();
        let ours = aas.aas_file_bytes();
        assert_eq!(ours.len(), orig.len());
        let diff = ours[AAS_HEADER_SIZE..].iter().zip(&orig[AAS_HEADER_SIZE..]).position(|(a, b)| a != b);
        assert!(diff.is_none(), "first lump byte difference at {diff:?}");
        let decode = |b: &[u8]| {
            let mut h = b[..AAS_HEADER_SIZE].to_vec();
            if i32::from_le_bytes(h[4..8].try_into().unwrap()) == AASVERSION {
                aas_ddata(&mut h[8..]);
            }
            let mut hdr = read_header(&h);
            hdr.version = 0;
            hdr
        };
        assert_eq!(decode(&ours), decode(&orig));
        assert_eq!(i32::from_le_bytes(ours[4..8].try_into().unwrap()), AASVERSION);
    }
}
