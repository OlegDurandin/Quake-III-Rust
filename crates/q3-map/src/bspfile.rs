//! Port of `common/bspfile.c` and the BSP part of `qcommon/qfiles.h`:
//! the Quake III BSP file (`IBSP`, version 46) and the entity helpers
//! (`ParseEntities`, `UnparseEntities`, `ValueForKey`, `SetKeyValue`, ...).
//!
//! The C globals (`dshaders`, `numShaders`, ...) are the fields of a
//! [`BspFile`]; their element counts are the `Vec` lengths. The C code
//! byte-swaps on big-endian hosts; here every field is read and written
//! little-endian explicitly. Floats keep their exact bit patterns.

use std::path::Path;

use crate::cmdlib::{Error, Result};
use crate::mathlib::Vec3;
use crate::scriplib::Script;

pub use q3_shared::surfaceflags;

/// `BSP_IDENT`: "IBSP" little-endian.
pub const BSP_IDENT: i32 =
    (b'P' as i32) << 24 | (b'S' as i32) << 16 | (b'B' as i32) << 8 | b'I' as i32;
/// `BSP_VERSION`.
pub const BSP_VERSION: i32 = 46;

// there shouldn't be any problem with increasing these values at the
// expense of more memory allocation in the utilities
pub const MAX_MAP_MODELS: usize = 0x400;
pub const MAX_MAP_BRUSHES: usize = 0x8000;
pub const MAX_MAP_ENTITIES: usize = 0x800;
pub const MAX_MAP_ENTSTRING: usize = 0x40000;
pub const MAX_MAP_SHADERS: usize = 0x400;
/// MAX_MAP_AREA_BYTES in q_shared must match!
pub const MAX_MAP_AREAS: usize = 0x100;
pub const MAX_MAP_FOGS: usize = 0x100;
pub const MAX_MAP_PLANES: usize = 0x20000;
pub const MAX_MAP_NODES: usize = 0x20000;
pub const MAX_MAP_BRUSHSIDES: usize = 0x20000;
pub const MAX_MAP_LEAFS: usize = 0x20000;
pub const MAX_MAP_LEAFFACES: usize = 0x20000;
pub const MAX_MAP_LEAFBRUSHES: usize = 0x40000;
pub const MAX_MAP_PORTALS: usize = 0x20000;
pub const MAX_MAP_LIGHTING: usize = 0x800000;
pub const MAX_MAP_LIGHTGRID: usize = 0x800000;
pub const MAX_MAP_VISIBILITY: usize = 0x200000;
pub const MAX_MAP_DRAW_SURFS: usize = 0x20000;
pub const MAX_MAP_DRAW_VERTS: usize = 0x80000;
pub const MAX_MAP_DRAW_INDEXES: usize = 0x80000;

/// Key / value pair sizes in the entities lump.
pub const MAX_KEY: usize = 32;
pub const MAX_VALUE: usize = 1024;

/// The editor uses these predefined yaw angles to orient entities up or down.
pub const ANGLE_UP: i32 = -1;
pub const ANGLE_DOWN: i32 = -2;

pub const LIGHTMAP_WIDTH: usize = 128;
pub const LIGHTMAP_HEIGHT: usize = 128;

pub const MAX_WORLD_COORD: i32 = 128 * 1024;
pub const MIN_WORLD_COORD: i32 = -128 * 1024;
pub const WORLD_SIZE: i32 = MAX_WORLD_COORD - MIN_WORLD_COORD;

/// `MAX_QPATH`: size of the shader name fields.
pub const MAX_QPATH: usize = 64;

pub const LUMP_ENTITIES: usize = 0;
pub const LUMP_SHADERS: usize = 1;
pub const LUMP_PLANES: usize = 2;
pub const LUMP_NODES: usize = 3;
pub const LUMP_LEAFS: usize = 4;
pub const LUMP_LEAFSURFACES: usize = 5;
pub const LUMP_LEAFBRUSHES: usize = 6;
pub const LUMP_MODELS: usize = 7;
pub const LUMP_BRUSHES: usize = 8;
pub const LUMP_BRUSHSIDES: usize = 9;
pub const LUMP_DRAWVERTS: usize = 10;
pub const LUMP_DRAWINDEXES: usize = 11;
pub const LUMP_FOGS: usize = 12;
pub const LUMP_SURFACES: usize = 13;
pub const LUMP_LIGHTMAPS: usize = 14;
pub const LUMP_LIGHTGRID: usize = 15;
pub const LUMP_VISIBILITY: usize = 16;
pub const HEADER_LUMPS: usize = 17;

/// Size of `dheader_t`.
pub const HEADER_SIZE: usize = 8 + HEADER_LUMPS * 8;

/// The order in which `WriteBSPFile` writes the lumps.
pub const WRITE_ORDER: [usize; HEADER_LUMPS] = [
    LUMP_SHADERS,
    LUMP_PLANES,
    LUMP_LEAFS,
    LUMP_NODES,
    LUMP_BRUSHES,
    LUMP_BRUSHSIDES,
    LUMP_LEAFSURFACES,
    LUMP_LEAFBRUSHES,
    LUMP_MODELS,
    LUMP_DRAWVERTS,
    LUMP_SURFACES,
    LUMP_VISIBILITY,
    LUMP_LIGHTMAPS,
    LUMP_LIGHTGRID,
    LUMP_ENTITIES,
    LUMP_FOGS,
    LUMP_DRAWINDEXES,
];

/// `mapSurfaceType_t`.
pub const MST_BAD: i32 = 0;
pub const MST_PLANAR: i32 = 1;
pub const MST_PATCH: i32 = 2;
pub const MST_TRIANGLE_SOUP: i32 = 3;
pub const MST_FLARE: i32 = 4;

/// A NUL-padded `char[MAX_QPATH]`. The raw bytes are kept (also any bytes
/// after the NUL) so files round-trip exactly.
pub type QPath = [u8; MAX_QPATH];

/// Decodes a `char[]` field up to its NUL (Latin-1).
pub fn qpath_str(q: &QPath) -> String {
    q3_shared::latin1::decode_cstr(q)
}

/// Encodes a name into a `char[MAX_QPATH]` (truncated to 63 bytes,
/// NUL padded, like `strcpy` into a zeroed struct).
pub fn qpath_from_str(s: &str) -> QPath {
    let mut q = [0u8; MAX_QPATH];
    let b = q3_shared::latin1::encode(s);
    let n = b.len().min(MAX_QPATH - 1);
    q[..n].copy_from_slice(&b[..n]);
    q
}

/// `dmodel_t` (40 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DModel {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub first_surface: i32,
    pub num_surfaces: i32,
    pub first_brush: i32,
    pub num_brushes: i32,
}

/// `dshader_t` (72 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DShader {
    pub shader: QPath,
    pub surface_flags: i32,
    pub content_flags: i32,
}

impl Default for DShader {
    fn default() -> Self {
        DShader {
            shader: [0; MAX_QPATH],
            surface_flags: 0,
            content_flags: 0,
        }
    }
}

impl DShader {
    /// The shader name.
    pub fn name(&self) -> String {
        qpath_str(&self.shader)
    }
}

/// `dplane_t` (16 bytes). Planes come in pairs: `x ^ 1` is the opposite of `x`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DPlane {
    pub normal: [f32; 3],
    pub dist: f32,
}

impl DPlane {
    pub fn normal_vec(&self) -> Vec3 {
        Vec3(self.normal)
    }
}

/// `dnode_t` (36 bytes). Negative children are `-(leaf + 1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DNode {
    pub plane_num: i32,
    pub children: [i32; 2],
    pub mins: [i32; 3],
    pub maxs: [i32; 3],
}

/// `dleaf_t` (48 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DLeaf {
    /// -1 = opaque cluster.
    pub cluster: i32,
    pub area: i32,
    pub mins: [i32; 3],
    pub maxs: [i32; 3],
    pub first_leaf_surface: i32,
    pub num_leaf_surfaces: i32,
    pub first_leaf_brush: i32,
    pub num_leaf_brushes: i32,
}

/// `dbrushside_t` (8 bytes). The positive plane side faces out of the leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DBrushSide {
    pub plane_num: i32,
    pub shader_num: i32,
}

/// `dbrush_t` (12 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DBrush {
    pub first_side: i32,
    pub num_sides: i32,
    /// The shader that determines the contents flags.
    pub shader_num: i32,
}

/// `dfog_t` (72 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DFog {
    pub shader: QPath,
    pub brush_num: i32,
    /// The brush side that ray tests need to clip against (-1 == none).
    pub visible_side: i32,
}

impl Default for DFog {
    fn default() -> Self {
        DFog {
            shader: [0; MAX_QPATH],
            brush_num: 0,
            visible_side: -1,
        }
    }
}

/// `drawVert_t` (44 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DrawVert {
    pub xyz: [f32; 3],
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: [f32; 3],
    pub color: [u8; 4],
}

/// `dsurface_t` (104 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DSurface {
    pub shader_num: i32,
    pub fog_num: i32,
    /// `MST_*`.
    pub surface_type: i32,
    pub first_vert: i32,
    pub num_verts: i32,
    pub first_index: i32,
    pub num_indexes: i32,
    pub lightmap_num: i32,
    pub lightmap_x: i32,
    pub lightmap_y: i32,
    pub lightmap_width: i32,
    pub lightmap_height: i32,
    pub lightmap_origin: [f32; 3],
    /// For patches, `[0]` and `[1]` are lodbounds.
    pub lightmap_vecs: [[f32; 3]; 3],
    pub patch_width: i32,
    pub patch_height: i32,
}

// ---------------------------------------------------------------------------
// little-endian record coding

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl Rd<'_> {
    fn i32(&mut self) -> i32 {
        let v = i32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        v
    }
    fn f32(&mut self) -> f32 {
        f32::from_bits(self.i32() as u32)
    }
    fn i3(&mut self) -> [i32; 3] {
        [self.i32(), self.i32(), self.i32()]
    }
    fn f3(&mut self) -> [f32; 3] {
        [self.f32(), self.f32(), self.f32()]
    }
    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let v = self.b[self.p..self.p + N].try_into().unwrap();
        self.p += N;
        v
    }
}

struct Wr<'a>(&'a mut Vec<u8>);

impl Wr<'_> {
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    fn i3(&mut self, v: [i32; 3]) {
        v.iter().for_each(|&x| self.i32(x));
    }
    fn f3(&mut self, v: [f32; 3]) {
        v.iter().for_each(|&x| self.f32(x));
    }
    fn bytes(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }
}

/// A fixed-size BSP record.
trait Record: Sized {
    const SIZE: usize;
    fn read(r: &mut Rd) -> Self;
    fn write(&self, w: &mut Wr);
}

impl Record for i32 {
    const SIZE: usize = 4;
    fn read(r: &mut Rd) -> Self {
        r.i32()
    }
    fn write(&self, w: &mut Wr) {
        w.i32(*self)
    }
}

impl Record for DModel {
    const SIZE: usize = 40;
    fn read(r: &mut Rd) -> Self {
        DModel {
            mins: r.f3(),
            maxs: r.f3(),
            first_surface: r.i32(),
            num_surfaces: r.i32(),
            first_brush: r.i32(),
            num_brushes: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.f3(self.mins);
        w.f3(self.maxs);
        w.i32(self.first_surface);
        w.i32(self.num_surfaces);
        w.i32(self.first_brush);
        w.i32(self.num_brushes);
    }
}

impl Record for DShader {
    const SIZE: usize = 72;
    fn read(r: &mut Rd) -> Self {
        DShader {
            shader: r.bytes(),
            surface_flags: r.i32(),
            content_flags: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.bytes(&self.shader);
        w.i32(self.surface_flags);
        w.i32(self.content_flags);
    }
}

impl Record for DPlane {
    const SIZE: usize = 16;
    fn read(r: &mut Rd) -> Self {
        DPlane {
            normal: r.f3(),
            dist: r.f32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.f3(self.normal);
        w.f32(self.dist);
    }
}

impl Record for DNode {
    const SIZE: usize = 36;
    fn read(r: &mut Rd) -> Self {
        DNode {
            plane_num: r.i32(),
            children: [r.i32(), r.i32()],
            mins: r.i3(),
            maxs: r.i3(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.i32(self.plane_num);
        w.i32(self.children[0]);
        w.i32(self.children[1]);
        w.i3(self.mins);
        w.i3(self.maxs);
    }
}

impl Record for DLeaf {
    const SIZE: usize = 48;
    fn read(r: &mut Rd) -> Self {
        DLeaf {
            cluster: r.i32(),
            area: r.i32(),
            mins: r.i3(),
            maxs: r.i3(),
            first_leaf_surface: r.i32(),
            num_leaf_surfaces: r.i32(),
            first_leaf_brush: r.i32(),
            num_leaf_brushes: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.i32(self.cluster);
        w.i32(self.area);
        w.i3(self.mins);
        w.i3(self.maxs);
        w.i32(self.first_leaf_surface);
        w.i32(self.num_leaf_surfaces);
        w.i32(self.first_leaf_brush);
        w.i32(self.num_leaf_brushes);
    }
}

impl Record for DBrushSide {
    const SIZE: usize = 8;
    fn read(r: &mut Rd) -> Self {
        DBrushSide {
            plane_num: r.i32(),
            shader_num: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.i32(self.plane_num);
        w.i32(self.shader_num);
    }
}

impl Record for DBrush {
    const SIZE: usize = 12;
    fn read(r: &mut Rd) -> Self {
        DBrush {
            first_side: r.i32(),
            num_sides: r.i32(),
            shader_num: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.i32(self.first_side);
        w.i32(self.num_sides);
        w.i32(self.shader_num);
    }
}

impl Record for DFog {
    const SIZE: usize = 72;
    fn read(r: &mut Rd) -> Self {
        DFog {
            shader: r.bytes(),
            brush_num: r.i32(),
            visible_side: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.bytes(&self.shader);
        w.i32(self.brush_num);
        w.i32(self.visible_side);
    }
}

impl Record for DrawVert {
    const SIZE: usize = 44;
    fn read(r: &mut Rd) -> Self {
        DrawVert {
            xyz: r.f3(),
            st: [r.f32(), r.f32()],
            lightmap: [r.f32(), r.f32()],
            normal: r.f3(),
            color: r.bytes(),
        }
    }
    fn write(&self, w: &mut Wr) {
        w.f3(self.xyz);
        w.f32(self.st[0]);
        w.f32(self.st[1]);
        w.f32(self.lightmap[0]);
        w.f32(self.lightmap[1]);
        w.f3(self.normal);
        w.bytes(&self.color);
    }
}

impl Record for DSurface {
    const SIZE: usize = 104;
    fn read(r: &mut Rd) -> Self {
        DSurface {
            shader_num: r.i32(),
            fog_num: r.i32(),
            surface_type: r.i32(),
            first_vert: r.i32(),
            num_verts: r.i32(),
            first_index: r.i32(),
            num_indexes: r.i32(),
            lightmap_num: r.i32(),
            lightmap_x: r.i32(),
            lightmap_y: r.i32(),
            lightmap_width: r.i32(),
            lightmap_height: r.i32(),
            lightmap_origin: r.f3(),
            lightmap_vecs: [r.f3(), r.f3(), r.f3()],
            patch_width: r.i32(),
            patch_height: r.i32(),
        }
    }
    fn write(&self, w: &mut Wr) {
        for v in [
            self.shader_num,
            self.fog_num,
            self.surface_type,
            self.first_vert,
            self.num_verts,
            self.first_index,
            self.num_indexes,
            self.lightmap_num,
            self.lightmap_x,
            self.lightmap_y,
            self.lightmap_width,
            self.lightmap_height,
        ] {
            w.i32(v);
        }
        w.f3(self.lightmap_origin);
        for v in self.lightmap_vecs {
            w.f3(v);
        }
        w.i32(self.patch_width);
        w.i32(self.patch_height);
    }
}

// ---------------------------------------------------------------------------

/// A BSP file in memory: the C globals of bspfile.c.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BspFile {
    /// `dentdata[entdatasize]`: the entity string. As written by
    /// `UnparseEntities` it ends with a NUL that counts in the size.
    pub entities: Vec<u8>,
    pub shaders: Vec<DShader>,
    pub planes: Vec<DPlane>,
    pub nodes: Vec<DNode>,
    pub leafs: Vec<DLeaf>,
    pub leaf_surfaces: Vec<i32>,
    pub leaf_brushes: Vec<i32>,
    pub models: Vec<DModel>,
    pub brushes: Vec<DBrush>,
    pub brush_sides: Vec<DBrushSide>,
    pub draw_verts: Vec<DrawVert>,
    pub draw_indexes: Vec<i32>,
    pub fogs: Vec<DFog>,
    pub surfaces: Vec<DSurface>,
    /// `lightBytes`: `LIGHTMAP_WIDTH * LIGHTMAP_HEIGHT * 3` bytes per lightmap.
    pub lightmaps: Vec<u8>,
    /// `gridData`: 8 bytes per grid point (`numGridPoints = len / 8`).
    pub light_grid: Vec<u8>,
    /// `visBytes`: `numClusters`, `clusterBytes` (little-endian ints), then
    /// the cluster bit rows.
    pub visibility: Vec<u8>,
}

/// One lump's `(fileofs, filelen)`.
pub type Lump = (i32, i32);

/// Reads the 17 lump directory entries of a BSP header (after checking
/// ident and version).
pub fn read_header(bytes: &[u8]) -> Result<[Lump; HEADER_LUMPS]> {
    if bytes.len() < HEADER_SIZE {
        return Err(Error::new("LoadBSPFile: file too short"));
    }
    let mut r = Rd { b: bytes, p: 0 };
    let ident = r.i32();
    let version = r.i32();
    if ident != BSP_IDENT {
        return Err(Error::new("is not a IBSP file"));
    }
    if version != BSP_VERSION {
        return Err(Error(format!("is version {version}, not {BSP_VERSION}")));
    }
    let mut lumps = [(0, 0); HEADER_LUMPS];
    for l in &mut lumps {
        *l = (r.i32(), r.i32());
    }
    Ok(lumps)
}

/// `CopyLump`: the bytes of a lump, checking that its length is a multiple
/// of `size` ("LoadBSPFile: odd lump size").
fn lump_bytes<'a>(
    bytes: &'a [u8],
    lumps: &[Lump; HEADER_LUMPS],
    lump: usize,
    size: usize,
) -> Result<&'a [u8]> {
    let (ofs, len) = lumps[lump];
    if ofs < 0 || len < 0 {
        return Err(Error::new("LoadBSPFile: bad lump"));
    }
    let (ofs, len) = (ofs as usize, len as usize);
    if len % size != 0 {
        return Err(Error::new("LoadBSPFile: odd lump size"));
    }
    bytes
        .get(ofs..ofs + len)
        .ok_or_else(|| Error::new("LoadBSPFile: lump past end of file"))
}

fn copy_lump<T: Record>(bytes: &[u8], lumps: &[Lump; HEADER_LUMPS], lump: usize) -> Result<Vec<T>> {
    let b = lump_bytes(bytes, lumps, lump, T::SIZE)?;
    let mut r = Rd { b, p: 0 };
    Ok((0..b.len() / T::SIZE).map(|_| T::read(&mut r)).collect())
}

fn records<T: Record>(v: &[T]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * T::SIZE);
    let mut w = Wr(&mut out);
    for x in v {
        x.write(&mut w);
    }
    out
}

impl BspFile {
    /// `LoadBSPFile` from memory.
    pub fn load(bytes: &[u8]) -> Result<BspFile> {
        let lumps = read_header(bytes)?;
        Ok(BspFile {
            shaders: copy_lump(bytes, &lumps, LUMP_SHADERS)?,
            models: copy_lump(bytes, &lumps, LUMP_MODELS)?,
            planes: copy_lump(bytes, &lumps, LUMP_PLANES)?,
            leafs: copy_lump(bytes, &lumps, LUMP_LEAFS)?,
            nodes: copy_lump(bytes, &lumps, LUMP_NODES)?,
            leaf_surfaces: copy_lump(bytes, &lumps, LUMP_LEAFSURFACES)?,
            leaf_brushes: copy_lump(bytes, &lumps, LUMP_LEAFBRUSHES)?,
            brushes: copy_lump(bytes, &lumps, LUMP_BRUSHES)?,
            brush_sides: copy_lump(bytes, &lumps, LUMP_BRUSHSIDES)?,
            draw_verts: copy_lump(bytes, &lumps, LUMP_DRAWVERTS)?,
            surfaces: copy_lump(bytes, &lumps, LUMP_SURFACES)?,
            fogs: copy_lump(bytes, &lumps, LUMP_FOGS)?,
            draw_indexes: copy_lump(bytes, &lumps, LUMP_DRAWINDEXES)?,
            visibility: lump_bytes(bytes, &lumps, LUMP_VISIBILITY, 1)?.to_vec(),
            lightmaps: lump_bytes(bytes, &lumps, LUMP_LIGHTMAPS, 1)?.to_vec(),
            entities: lump_bytes(bytes, &lumps, LUMP_ENTITIES, 1)?.to_vec(),
            light_grid: lump_bytes(bytes, &lumps, LUMP_LIGHTGRID, 8)?.to_vec(),
        })
    }

    /// `LoadBSPFile`.
    pub fn load_file(path: impl AsRef<Path>) -> Result<BspFile> {
        let p = path.as_ref();
        let bytes = crate::cmdlib::load_file(p)?;
        BspFile::load(&bytes).map_err(|e| Error(format!("{}: {}", p.display(), e)))
    }

    /// The serialized contents of lump `lump` (`LUMP_*`), unpadded.
    pub fn lump_data(&self, lump: usize) -> Vec<u8> {
        match lump {
            LUMP_ENTITIES => self.entities.clone(),
            LUMP_SHADERS => records(&self.shaders),
            LUMP_PLANES => records(&self.planes),
            LUMP_NODES => records(&self.nodes),
            LUMP_LEAFS => records(&self.leafs),
            LUMP_LEAFSURFACES => records(&self.leaf_surfaces),
            LUMP_LEAFBRUSHES => records(&self.leaf_brushes),
            LUMP_MODELS => records(&self.models),
            LUMP_BRUSHES => records(&self.brushes),
            LUMP_BRUSHSIDES => records(&self.brush_sides),
            LUMP_DRAWVERTS => records(&self.draw_verts),
            LUMP_DRAWINDEXES => records(&self.draw_indexes),
            LUMP_FOGS => records(&self.fogs),
            LUMP_SURFACES => records(&self.surfaces),
            LUMP_LIGHTMAPS => self.lightmaps.clone(),
            LUMP_LIGHTGRID => self.light_grid.clone(),
            LUMP_VISIBILITY => self.visibility.clone(),
            _ => panic!("bad lump {lump}"),
        }
    }

    /// `WriteBSPFile` to memory: the header, then the lumps in
    /// [`WRITE_ORDER`], each padded to 4 bytes with zeros (`AddLump`
    /// writes `(len+3)&~3` bytes; the length field is unpadded).
    pub fn write(&self) -> Vec<u8> {
        let mut out = vec![0u8; HEADER_SIZE];
        let mut lumps = [(0i32, 0i32); HEADER_LUMPS];
        for lump in WRITE_ORDER {
            let data = self.lump_data(lump);
            lumps[lump] = (out.len() as i32, data.len() as i32);
            out.extend_from_slice(&data);
            out.resize(out.len() + ((4 - data.len() % 4) % 4), 0);
        }
        let mut header = Vec::with_capacity(HEADER_SIZE);
        let mut w = Wr(&mut header);
        w.i32(BSP_IDENT);
        w.i32(BSP_VERSION);
        for (ofs, len) in lumps {
            w.i32(ofs);
            w.i32(len);
        }
        out[..HEADER_SIZE].copy_from_slice(&header);
        out
    }

    /// `WriteBSPFile`.
    pub fn write_file(&self, path: impl AsRef<Path>) -> Result<()> {
        crate::cmdlib::save_file(path, &self.write())
    }

    /// `numGridPoints`.
    pub fn num_grid_points(&self) -> usize {
        self.light_grid.len() / 8
    }

    /// `ParseEntities` on this file's entity string.
    pub fn parse_entities(&self) -> Result<Vec<Entity>> {
        parse_entities(&self.entities)
    }

    /// `UnparseEntities` into this file's entity string.
    pub fn unparse_entities(&mut self, entities: &[Entity]) -> Result<()> {
        self.entities = unparse_entities(entities)?;
        Ok(())
    }

    /// `PrintBSPFileSizes` (`num_entities` is passed in, as C parses the
    /// entities first if needed).
    pub fn print_sizes(&self, num_entities: usize) {
        let p = |n: usize, what: &str, size: usize| {
            crate::printf!("{:6} {:<12} {:7}\n", n, what, n * size)
        };
        p(self.models.len(), "models", DModel::SIZE);
        p(self.shaders.len(), "shaders", DShader::SIZE);
        p(self.brushes.len(), "brushes", DBrush::SIZE);
        p(self.brush_sides.len(), "brushsides", DBrushSide::SIZE);
        p(self.fogs.len(), "fogs", DFog::SIZE);
        p(self.planes.len(), "planes", DPlane::SIZE);
        crate::printf!(
            "{:6} entdata      {:7}\n",
            num_entities,
            self.entities.len()
        );
        crate::printf!("\n");
        p(self.nodes.len(), "nodes", DNode::SIZE);
        p(self.leafs.len(), "leafs", DLeaf::SIZE);
        p(self.leaf_surfaces.len(), "leafsurfaces", 4);
        p(self.leaf_brushes.len(), "leafbrushes", 4);
        p(self.draw_verts.len(), "drawverts", DrawVert::SIZE);
        p(self.draw_indexes.len(), "drawindexes", 4);
        p(self.surfaces.len(), "drawsurfaces", DSurface::SIZE);
        crate::printf!(
            "{:6} lightmaps    {:7}\n",
            self.lightmaps.len() / (LIGHTMAP_WIDTH * LIGHTMAP_HEIGHT * 3),
            self.lightmaps.len()
        );
        crate::printf!("       visibility   {:7}\n", self.visibility.len());
    }
}

// ---------------------------------------------------------------------------
// entities

/// `entity_t`'s key/value pairs (the compiler-side fields of `entity_t`,
/// such as brushes and patches, belong to the tools).
///
/// `epairs` is in C list order: index 0 is the list head. C prepends each
/// parsed pair (`e->next = mapent->epairs`), so after `ParseEntities` the
/// pairs are in *reverse* file order, `UnparseEntities` writes them in list
/// order (so a parse/unparse cycle reverses the keys of every entity), and
/// `SetKeyValue` of a new key inserts at index 0. Lookups take the first
/// match from index 0, i.e. the last occurrence in the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entity {
    pub epairs: Vec<(String, String)>,
}

impl Entity {
    /// `ValueForKey`: `""` if absent.
    pub fn value_for_key(&self, key: &str) -> &str {
        self.epairs
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    /// `SetKeyValue`: replaces the value of the first pair with `key`, or
    /// prepends a new pair.
    pub fn set_key_value(&mut self, key: &str, value: &str) {
        if let Some(e) = self.epairs.iter_mut().find(|(k, _)| k == key) {
            e.1 = value.to_owned();
            return;
        }
        self.epairs.insert(0, (key.to_owned(), value.to_owned()));
    }

    /// `FloatForKey`: `atof` of the value, as a `vec_t`.
    pub fn float_for_key(&self, key: &str) -> f32 {
        crate::cmdlib::atof(self.value_for_key(key)) as f32
    }

    /// `GetVectorForKey`: `sscanf("%lf %lf %lf")` (missing numbers are 0).
    pub fn vector_for_key(&self, key: &str) -> Vec3 {
        let mut v = [0.0f64; 3];
        crate::cmdlib::scan_doubles(self.value_for_key(key), &mut v);
        Vec3([v[0] as f32, v[1] as f32, v[2] as f32])
    }

    /// `PrintEntity`.
    pub fn print(&self) {
        crate::printf!("------- entity -------\n");
        for (k, v) in &self.epairs {
            crate::printf!("{} = {}\n", k, v);
        }
    }
}

/// `StripTrailing`: removes trailing bytes `<= 32` as signed chars (so
/// also Latin-1 characters `>= 0x80`).
pub fn strip_trailing(s: &mut String) {
    while let Some(c) = s.chars().last() {
        if (c as u32) <= 32 || (c as u32) >= 0x80 {
            s.pop();
        } else {
            break;
        }
    }
}

/// `ParseEpair`: the current token is the key; reads the value from the
/// same line.
pub fn parse_epair(script: &mut Script) -> Result<(String, String)> {
    if script.token_bytes().len() >= MAX_KEY - 1 {
        return Err(Error::new("ParseEpar: token too long"));
    }
    let mut key = script.token().to_owned();
    script.get_token(false)?;
    if script.token_bytes().len() >= MAX_VALUE - 1 {
        return Err(Error::new("ParseEpar: token too long"));
    }
    let mut value = script.token().to_owned();
    // strip trailing spaces that sometimes get accidentally
    // added in the editor
    strip_trailing(&mut key);
    strip_trailing(&mut value);
    Ok((key, value))
}

/// `ParseEntity`: `None` at the end of the script.
pub fn parse_entity(script: &mut Script, num_entities: usize) -> Result<Option<Entity>> {
    if !script.get_token(true)? {
        return Ok(None);
    }
    if script.token() != "{" {
        return Err(Error::new("ParseEntity: { not found"));
    }
    if num_entities == MAX_MAP_ENTITIES {
        return Err(Error::new("num_entities == MAX_MAP_ENTITIES"));
    }
    let mut ent = Entity::default();
    loop {
        if !script.get_token(true)? {
            return Err(Error::new("ParseEntity: EOF without closing brace"));
        }
        if script.token() == "}" {
            break;
        }
        let e = parse_epair(script)?;
        ent.epairs.insert(0, e);
    }
    Ok(Some(ent))
}

/// `ParseEntities`: parses an entity string (`dentdata`).
pub fn parse_entities(data: &[u8]) -> Result<Vec<Entity>> {
    let mut script = Script::from_memory(data);
    let mut ents = Vec::new();
    while let Some(e) = parse_entity(&mut script, ents.len())? {
        ents.push(e);
    }
    Ok(ents)
}

/// `UnparseEntities`: `{\n"key" "value"\n...}\n` per entity (entities with
/// no pairs are skipped, keys and values are `StripTrailing`ed), plus the
/// terminating NUL, which C counts in `entdatasize`.
pub fn unparse_entities(entities: &[Entity]) -> Result<Vec<u8>> {
    let mut buf: Vec<u8> = Vec::new();
    for ent in entities {
        if ent.epairs.is_empty() {
            continue; // ent got removed
        }
        buf.extend_from_slice(b"{\n");
        for (k, v) in &ent.epairs {
            let mut key = k.clone();
            strip_trailing(&mut key);
            let mut value = v.clone();
            strip_trailing(&mut value);
            buf.push(b'"');
            buf.extend(q3_shared::latin1::encode(&key));
            buf.extend_from_slice(b"\" \"");
            buf.extend(q3_shared::latin1::encode(&value));
            buf.extend_from_slice(b"\"\n");
        }
        buf.extend_from_slice(b"}\n");
        if buf.len() > MAX_MAP_ENTSTRING {
            return Err(Error::new("Entity text too long"));
        }
    }
    buf.push(0);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_order_and_keys() {
        let text = b"{\n\"classname\" \"worldspawn\"\n\"message\" \"hi  \"\n}\n{\n\"origin\" \"1 2.5 -3\"\n\"classname\" \"light\"\n\"light\" \"300\"\n\"light\" \"400\"\n}\n\0";
        let mut ents = parse_entities(text).unwrap();
        assert_eq!(ents.len(), 2);
        // reversed (C prepends), trailing space stripped
        assert_eq!(
            ents[0].epairs,
            vec![
                ("message".into(), "hi".into()),
                ("classname".into(), "worldspawn".into())
            ]
        );
        assert_eq!(ents[1].value_for_key("light"), "400");
        assert_eq!(ents[1].float_for_key("light"), 400.0);
        assert_eq!(ents[1].vector_for_key("origin"), Vec3([1.0, 2.5, -3.0]));
        assert_eq!(ents[1].vector_for_key("nothing"), Vec3::ZERO);
        assert_eq!(ents[0].value_for_key("nothing"), "");
        ents[0].set_key_value("message", "x");
        ents[0].set_key_value("_color", "1 0 0");
        assert_eq!(ents[0].epairs[0].0, "_color");
        assert_eq!(ents[0].epairs[1], ("message".into(), "x".into()));
        let mut gone = Entity::default();
        gone.epairs.clear();
        ents.push(gone);
        let out = unparse_entities(&ents).unwrap();
        assert_eq!(
            out,
            b"{\n\"_color\" \"1 0 0\"\n\"message\" \"x\"\n\"classname\" \"worldspawn\"\n}\n{\n\"light\" \"400\"\n\"light\" \"300\"\n\"classname\" \"light\"\n\"origin\" \"1 2.5 -3\"\n}\n\0"
        );
        // parse -> unparse -> parse -> unparse restores the original text
        // (without trailing spaces, which the first parse strips)
        let clean = b"{\n\"classname\" \"worldspawn\"\n}\n{\n\"a\" \"1\"\n\"b\" \"2\"\n}\n\0";
        let once = unparse_entities(&parse_entities(clean).unwrap()).unwrap();
        assert_eq!(
            once,
            b"{\n\"classname\" \"worldspawn\"\n}\n{\n\"b\" \"2\"\n\"a\" \"1\"\n}\n\0".to_vec()
        );
        let twice = unparse_entities(&parse_entities(&once).unwrap()).unwrap();
        assert_eq!(twice, clean.to_vec());
        assert_eq!(unparse_entities(&[]).unwrap(), vec![0]);
        assert!(parse_entities(b"{ \"a\" \"b\"").is_err());
        assert!(parse_entities(b"x").is_err());
    }

    #[test]
    fn synthetic_round_trip() {
        let mut bsp = BspFile::default();
        bsp.shaders.push(DShader {
            shader: qpath_from_str("textures/a/b"),
            surface_flags: 4,
            content_flags: 1,
        });
        bsp.planes.push(DPlane {
            normal: [0.0, 0.0, 1.0],
            dist: 64.0,
        });
        bsp.planes.push(DPlane {
            normal: [0.0, 0.0, -1.0],
            dist: -64.0,
        });
        bsp.nodes.push(DNode {
            plane_num: 0,
            children: [-1, -2],
            mins: [-8; 3],
            maxs: [8; 3],
        });
        bsp.leafs.push(DLeaf {
            cluster: -1,
            ..Default::default()
        });
        bsp.draw_verts.push(DrawVert {
            xyz: [1.0, 2.0, 3.0],
            color: [1, 2, 3, 4],
            ..Default::default()
        });
        bsp.surfaces.push(DSurface {
            surface_type: MST_PLANAR,
            lightmap_num: -1,
            ..Default::default()
        });
        bsp.fogs.push(DFog::default());
        bsp.visibility = vec![1, 0, 0, 0, 1, 0, 0, 0, 0xff];
        bsp.light_grid = vec![9; 16];
        bsp.unparse_entities(&[Entity {
            epairs: vec![("classname".into(), "worldspawn".into())],
        }])
        .unwrap();
        let bytes = bsp.write();
        assert_eq!(bytes.len() % 4, 0);
        let lumps = read_header(&bytes).unwrap();
        // the first lump written is the shaders, right after the header
        assert_eq!(lumps[LUMP_SHADERS], (HEADER_SIZE as i32, 72));
        assert_eq!(lumps[LUMP_VISIBILITY].1, 9);
        let back = BspFile::load(&bytes).unwrap();
        assert_eq!(back, bsp);
        assert_eq!(back.write(), bytes);
        assert_eq!(back.shaders[0].name(), "textures/a/b");
        assert_eq!(back.num_grid_points(), 2);
        assert!(BspFile::load(&bytes[..100]).is_err());
    }
}
