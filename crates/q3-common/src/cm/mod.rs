//! The collision model: BSP clip hulls, brushes, patches, PVS and area
//! portals.
//!
//! Port of `code/qcommon/cm_load.c` and `cm_test.c`; tracing is in
//! [`trace`], curved surfaces in [`patch`].

pub mod patch;
pub mod polylib;
mod trace;

pub(crate) use trace::TraceWork;
pub use trace::Sphere;

use q3_shared::latin1;
use q3_shared::math::{Plane, Vec3, angle_vectors, plane_signbits, plane_type_for_normal};
use q3_shared::state::Trace;
use q3_shared::surfaceflags::CONTENTS_BODY;

use crate::cvar::{CvarRef, Cvars, flags};
use crate::error::Q3Result;
use crate::md4;
use patch::PatchCollide;

/// A clip model handle: 0 = world, 1.. = inline models, plus the two
/// temporary box handles.
pub type ClipHandle = i32;

pub const MAX_SUBMODELS: i32 = 256;
pub const BOX_MODEL_HANDLE: ClipHandle = 255;
pub const CAPSULE_MODEL_HANDLE: ClipHandle = 254;

/// Keep 1/8 unit away to keep the position valid before network snapping
/// and to avoid various numeric issues. A `double` in C.
pub(crate) const SURFACE_CLIP_EPSILON: f64 = 0.125;

pub const BSP_IDENT: i32 = i32::from_le_bytes(*b"IBSP");
pub const BSP_VERSION: i32 = 46;

const LUMP_ENTITIES: usize = 0;
const LUMP_SHADERS: usize = 1;
const LUMP_PLANES: usize = 2;
const LUMP_NODES: usize = 3;
const LUMP_LEAFS: usize = 4;
const LUMP_LEAFSURFACES: usize = 5;
const LUMP_LEAFBRUSHES: usize = 6;
const LUMP_MODELS: usize = 7;
const LUMP_BRUSHES: usize = 8;
const LUMP_BRUSHSIDES: usize = 9;
const LUMP_DRAWVERTS: usize = 10;
const LUMP_SURFACES: usize = 13;
const LUMP_VISIBILITY: usize = 16;
const HEADER_LUMPS: usize = 17;

const MST_PATCH: i32 = 2;
const MAX_PATCH_VERTS: usize = 1024;
const VIS_HEADER: usize = 8;

// extra entries allocated so that boxes can be treated as brush models
const BOX_BRUSHES: usize = 1;
const BOX_SIDES: usize = 6;
const BOX_LEAFS: usize = 2;
const BOX_PLANES: usize = 12;

/// `cNode_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Node {
    pub plane: usize,
    /// Negative numbers are leafs: `-1 - leafnum`.
    pub children: [i32; 2],
}

/// `cLeaf_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Leaf {
    pub cluster: i32,
    pub area: i32,
    pub first_leaf_brush: usize,
    pub num_leaf_brushes: usize,
    pub first_leaf_surface: usize,
    pub num_leaf_surfaces: usize,
}

/// `cmodel_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Model {
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Submodels don't reference the main tree.
    pub leaf: Leaf,
}

/// `dshader_t`.
#[derive(Debug, Clone, Default)]
pub struct Shader {
    pub name: String,
    pub surface_flags: i32,
    pub content_flags: i32,
}

/// `cbrushside_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BrushSide {
    pub plane: usize,
    pub surface_flags: i32,
    pub shader_num: i32,
}

/// `cbrush_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Brush {
    /// The shader that determined the contents.
    pub shader_num: i32,
    pub contents: i32,
    pub bounds: [Vec3; 2],
    pub first_side: usize,
    pub num_sides: usize,
    /// To avoid repeated testings.
    checkcount: i32,
}

/// `cPatch_t`.
#[derive(Debug, Clone)]
pub struct Patch {
    checkcount: i32,
    pub surface_flags: i32,
    pub contents: i32,
    pub pc: PatchCollide,
}

/// `cArea_t`.
#[derive(Debug, Clone, Copy, Default)]
struct Area {
    floodnum: i32,
    floodvalid: i32,
}

/// What `CM_BoxLeafnums_r` collects.
#[derive(Clone, Copy, PartialEq)]
enum StoreKind {
    Leafs,
    Brushes,
}

/// `leafList_t`.
struct LeafList {
    list: Vec<i32>,
    maxcount: usize,
    overflowed: bool,
    bounds: [Vec3; 2],
    /// For overflows where each leaf can't be stored individually.
    last_leaf: i32,
    kind: StoreKind,
}

impl LeafList {
    fn new(mins: Vec3, maxs: Vec3, maxcount: usize, kind: StoreKind) -> Self {
        LeafList { list: Vec::new(), maxcount, overflowed: false, bounds: [mins, maxs], last_leaf: 0, kind }
    }
}

/// The `cm_*` cvars.
struct CmCvars {
    no_areas: CvarRef,
    no_curves: CvarRef,
    player_curve_clip: CvarRef,
}

/// `clipMap_t`: the loaded collision world.
pub struct ClipMap {
    name: String,
    last_checksum: i32,

    pub shaders: Vec<Shader>,
    /// Includes `BOX_SIDES` extra entries at the end.
    brushsides: Vec<BrushSide>,
    num_brush_sides: usize,
    /// Includes `BOX_PLANES` extra entries at the end.
    pub planes: Vec<Plane>,
    num_planes: usize,
    pub nodes: Vec<Node>,
    /// Includes `BOX_LEAFS` extra entries at the end.
    pub leafs: Vec<Leaf>,
    num_leafs: usize,
    /// Map leaf brushes, then the box brush, then the submodel lists.
    leafbrushes: Vec<i32>,
    num_leaf_brushes: usize,
    /// Map leaf surfaces, then the submodel lists.
    leafsurfaces: Vec<i32>,
    pub cmodels: Vec<Model>,
    /// Includes `BOX_BRUSHES` extra entries at the end.
    brushes: Vec<Brush>,
    num_brushes: usize,

    num_clusters: i32,
    cluster_bytes: usize,
    visibility: Vec<u8>,
    /// If false, visibility is just a single cluster of ffs.
    vised: bool,

    entity_string: String,

    num_areas: usize,
    areas: Vec<Area>,
    /// `[num_areas * num_areas]` reference counts.
    area_portals: Vec<i32>,

    /// Non-patches are `None`.
    surfaces: Vec<Option<Patch>>,

    floodvalid: i32,
    /// Incremented on each trace.
    checkcount: i32,

    box_model: Model,
    /// Index of the first box plane in `planes`.
    box_planes: usize,
    /// Index of the box brush in `brushes`.
    box_brush: usize,

    cvars: CmCvars,
}

/// Little-endian lump reader.
struct Lumps<'a> {
    buf: &'a [u8],
    lumps: [(usize, usize); HEADER_LUMPS],
}

impl<'a> Lumps<'a> {
    /// A lump of `size`-byte records: (data, count).
    fn get(&self, n: usize, size: usize) -> Q3Result<(&'a [u8], usize)> {
        let (ofs, len) = self.lumps[n];
        if len % size != 0 {
            crate::drop_error!("CMod_Load: funny lump size");
        }
        Ok((&self.buf[ofs..ofs + len], len / size))
    }
}

#[inline]
fn le_i32(b: &[u8], ofs: usize) -> i32 {
    i32::from_le_bytes(b[ofs..ofs + 4].try_into().unwrap())
}

#[inline]
fn le_f32(b: &[u8], ofs: usize) -> f32 {
    f32::from_le_bytes(b[ofs..ofs + 4].try_into().unwrap())
}

fn le_vec3(b: &[u8], ofs: usize) -> Vec3 {
    Vec3::new(le_f32(b, ofs), le_f32(b, ofs + 4), le_f32(b, ofs + 8))
}

/// `CM_BoundsIntersect` (from ioq3): boxes overlap within
/// `SURFACE_CLIP_EPSILON`.
pub(crate) fn bounds_intersect(mins: Vec3, maxs: Vec3, mins2: Vec3, maxs2: Vec3) -> bool {
    let e = SURFACE_CLIP_EPSILON as f32;
    !(0..3).any(|i| maxs[i] < mins2[i] - e || mins[i] > maxs2[i] + e)
}

/// `CM_BoundsIntersectPoint` (from ioq3).
pub(crate) fn bounds_intersect_point(mins: Vec3, maxs: Vec3, p: Vec3) -> bool {
    bounds_intersect(mins, maxs, p, p)
}

/// Checks `0 <= v < limit` for an index read from the map file.
fn index(v: i32, limit: usize, what: &str) -> Q3Result<usize> {
    if v < 0 || v as usize >= limit {
        crate::drop_error!("CM_LoadMap: bad {what} index {v}");
    }
    Ok(v as usize)
}

impl ClipMap {
    /// An empty clip map (`CM_ClearMap`). Registers the `cm_*` cvars.
    pub fn new(cvars: &mut Cvars) -> Self {
        let cvars = CmCvars {
            no_areas: cvars.get("cm_noAreas", "0", flags::CHEAT),
            no_curves: cvars.get("cm_noCurves", "0", flags::CHEAT),
            player_curve_clip: cvars.get("cm_playerCurveClip", "1", flags::ARCHIVE | flags::CHEAT),
        };
        ClipMap {
            name: String::new(),
            last_checksum: 0,
            shaders: Vec::new(),
            brushsides: Vec::new(),
            num_brush_sides: 0,
            planes: Vec::new(),
            num_planes: 0,
            nodes: Vec::new(),
            leafs: Vec::new(),
            num_leafs: 0,
            leafbrushes: Vec::new(),
            num_leaf_brushes: 0,
            leafsurfaces: Vec::new(),
            cmodels: Vec::new(),
            brushes: Vec::new(),
            num_brushes: 0,
            num_clusters: 0,
            cluster_bytes: 0,
            visibility: Vec::new(),
            vised: false,
            entity_string: String::new(),
            num_areas: 0,
            areas: Vec::new(),
            area_portals: Vec::new(),
            surfaces: Vec::new(),
            floodvalid: 0,
            checkcount: 0,
            box_model: Model::default(),
            box_planes: 0,
            box_brush: 0,
            cvars,
        }
    }

    /// `CM_ClearMap`.
    pub fn clear(&mut self) {
        let mut cleared = ClipMap::new(&mut Cvars::new());
        std::mem::swap(&mut cleared.cvars, &mut self.cvars);
        *self = cleared;
    }

    /// `CM_LoadMap`: loads the map and all submodels, returning the map
    /// checksum. `read` loads a file (normally `FileSystem::read_file`).
    ///
    /// A client load of the map the server already loaded is a no-op.
    pub fn load_map(&mut self, name: &str, clientload: bool, read: impl FnOnce(&str) -> Option<Vec<u8>>) -> Q3Result<i32> {
        if name.is_empty() {
            crate::drop_error!("CM_LoadMap: NULL name");
        }
        q3_shared::com_dprintf!("CM_LoadMap( {}, {} )\n", name, clientload as i32);

        if self.name == name && clientload {
            return Ok(self.last_checksum);
        }

        // free old stuff
        self.clear();

        let Some(buf) = read(name) else {
            crate::drop_error!("Couldn't load {name}");
        };
        let checksum = md4::block_checksum(&buf) as i32;

        if buf.len() < 8 + HEADER_LUMPS * 8 {
            crate::drop_error!("CM_LoadMap: {name} is too short");
        }
        let version = le_i32(&buf, 4);
        if version != BSP_VERSION {
            crate::drop_error!("CM_LoadMap: {name} has wrong version number ({version} should be {BSP_VERSION})");
        }
        let mut lumps = [(0, 0); HEADER_LUMPS];
        for (i, l) in lumps.iter_mut().enumerate() {
            let ofs = le_i32(&buf, 8 + i * 8);
            let len = le_i32(&buf, 12 + i * 8);
            if ofs < 0 || len < 0 || ofs as usize + len as usize > buf.len() {
                crate::drop_error!("CM_LoadMap: {name} has a bad lump {i}");
            }
            *l = (ofs as usize, len as usize);
        }
        let lumps = Lumps { buf: &buf, lumps };

        // load into heap
        self.load_shaders(&lumps)?;
        self.load_leafs(&lumps)?;
        self.load_leaf_brushes(&lumps)?;
        self.load_leaf_surfaces(&lumps)?;
        self.load_planes(&lumps)?;
        self.load_brush_sides(&lumps)?;
        self.load_brushes(&lumps)?;
        self.load_submodels(&lumps)?;
        self.load_nodes(&lumps)?;
        self.load_entity_string(&lumps);
        self.load_visibility(&lumps)?;
        self.load_patches(&lumps)?;
        self.validate_references()?;

        self.init_box_hull();
        self.flood_area_connections()?;

        self.last_checksum = checksum;
        // allow this to be cached if it is loaded by the server
        if !clientload {
            self.name = name.to_string();
        }
        Ok(checksum)
    }

    /// `CMod_LoadShaders`.
    fn load_shaders(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_SHADERS, 72)?;
        if count < 1 {
            crate::drop_error!("Map with no shaders");
        }
        self.shaders = data
            .as_chunks::<72>().0.iter()
            .map(|c| Shader {
                name: latin1::decode_cstr(&c[..64]),
                surface_flags: le_i32(c, 64),
                content_flags: le_i32(c, 68),
            })
            .collect();
        Ok(())
    }

    /// `CMod_LoadSubmodels`.
    fn load_submodels(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_MODELS, 40)?;
        if count < 1 {
            crate::drop_error!("Map with no models");
        }
        if count > MAX_SUBMODELS as usize {
            crate::drop_error!("MAX_SUBMODELS exceeded");
        }
        for (i, c) in data.as_chunks::<40>().0.iter().enumerate() {
            let mut m = Model {
                // spread the mins / maxs by a pixel
                mins: le_vec3(c, 0) - Vec3::splat(1.0),
                maxs: le_vec3(c, 12) + Vec3::splat(1.0),
                ..Default::default()
            };
            if i > 0 {
                // make a "leaf" just to hold the model's brushes and surfaces
                let first_surface = le_i32(c, 24);
                let num_surfaces = le_i32(c, 28).max(0);
                let first_brush = le_i32(c, 32);
                let num_brushes = le_i32(c, 36).max(0);

                m.leaf.num_leaf_brushes = num_brushes as usize;
                m.leaf.first_leaf_brush = self.leafbrushes.len();
                self.leafbrushes.extend((0..num_brushes).map(|j| first_brush + j));

                m.leaf.num_leaf_surfaces = num_surfaces as usize;
                m.leaf.first_leaf_surface = self.leafsurfaces.len();
                self.leafsurfaces.extend((0..num_surfaces).map(|j| first_surface + j));
            }
            self.cmodels.push(m);
        }
        Ok(())
    }

    /// `CMod_LoadNodes`.
    fn load_nodes(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_NODES, 36)?;
        if count < 1 {
            crate::drop_error!("Map has no nodes");
        }
        self.nodes = data
            .as_chunks::<36>().0.iter()
            .map(|c| -> Q3Result<Node> {
                Ok(Node {
                    plane: index(le_i32(c, 0), self.num_planes, "node plane")?,
                    children: [le_i32(c, 4), le_i32(c, 8)],
                })
            })
            .collect::<Q3Result<_>>()?;
        Ok(())
    }

    /// `CMod_LoadBrushes` (with `CM_BoundBrush`).
    fn load_brushes(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_BRUSHES, 12)?;
        self.brushes = Vec::with_capacity(count + BOX_BRUSHES);
        for c in data.as_chunks::<12>().0.iter() {
            let first_side = le_i32(c, 0);
            let num_sides = le_i32(c, 4);
            let shader_num = le_i32(c, 8);
            if shader_num < 0 || shader_num as usize >= self.shaders.len() {
                crate::drop_error!("CMod_LoadBrushes: bad shaderNum: {shader_num}");
            }
            if first_side < 0 || num_sides < 6 || (first_side + num_sides) as usize > self.num_brush_sides {
                crate::drop_error!("CMod_LoadBrushes: bad brush sides");
            }
            let first_side = first_side as usize;
            let dist = |k: usize| self.planes[self.brushsides[first_side + k].plane].dist;
            self.brushes.push(Brush {
                shader_num,
                contents: self.shaders[shader_num as usize].content_flags,
                bounds: [Vec3::new(-dist(0), -dist(2), -dist(4)), Vec3::new(dist(1), dist(3), dist(5))],
                first_side,
                num_sides: num_sides as usize,
                checkcount: 0,
            });
        }
        self.num_brushes = count;
        self.brushes.resize(count + BOX_BRUSHES, Brush::default());
        Ok(())
    }

    /// `CMod_LoadLeafs`.
    fn load_leafs(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_LEAFS, 48)?;
        if count < 1 {
            crate::drop_error!("Map with no leafs");
        }
        let mut num_areas = 0;
        for c in data.as_chunks::<48>().0.iter() {
            let leaf = Leaf {
                cluster: le_i32(c, 0),
                area: le_i32(c, 4),
                first_leaf_surface: le_i32(c, 32).max(0) as usize,
                num_leaf_surfaces: le_i32(c, 36).max(0) as usize,
                first_leaf_brush: le_i32(c, 40).max(0) as usize,
                num_leaf_brushes: le_i32(c, 44).max(0) as usize,
            };
            if leaf.cluster >= self.num_clusters {
                self.num_clusters = leaf.cluster + 1;
            }
            if leaf.area >= num_areas {
                num_areas = leaf.area + 1;
            }
            self.leafs.push(leaf);
        }
        self.num_leafs = count;
        self.leafs.resize(count + BOX_LEAFS, Leaf::default());
        self.num_areas = num_areas as usize;
        self.areas = vec![Area::default(); self.num_areas];
        self.area_portals = vec![0; self.num_areas * self.num_areas];
        Ok(())
    }

    /// `CMod_LoadPlanes`.
    fn load_planes(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_PLANES, 16)?;
        if count < 1 {
            crate::drop_error!("Map with no planes");
        }
        self.planes = data
            .as_chunks::<16>().0.iter()
            .map(|c| {
                let normal = le_vec3(c, 0);
                Plane {
                    normal,
                    dist: le_f32(c, 12),
                    kind: plane_type_for_normal(normal),
                    signbits: plane_signbits(normal),
                    pad: [0; 2],
                }
            })
            .collect();
        self.num_planes = count;
        self.planes.resize(count + BOX_PLANES, Plane::default());
        Ok(())
    }

    /// `CMod_LoadLeafBrushes`. One extra slot is reserved for the box brush.
    fn load_leaf_brushes(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_LEAFBRUSHES, 4)?;
        self.leafbrushes = data.as_chunks::<4>().0.iter().map(|c| le_i32(c, 0)).collect();
        self.num_leaf_brushes = count;
        self.leafbrushes.resize(count + BOX_BRUSHES, 0);
        Ok(())
    }

    /// `CMod_LoadLeafSurfaces`.
    fn load_leaf_surfaces(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, _) = l.get(LUMP_LEAFSURFACES, 4)?;
        self.leafsurfaces = data.as_chunks::<4>().0.iter().map(|c| le_i32(c, 0)).collect();
        Ok(())
    }

    /// `CMod_LoadBrushSides`.
    fn load_brush_sides(&mut self, l: &Lumps) -> Q3Result<()> {
        let (data, count) = l.get(LUMP_BRUSHSIDES, 8)?;
        self.brushsides = Vec::with_capacity(count + BOX_SIDES);
        for c in data.as_chunks::<8>().0.iter() {
            let plane = index(le_i32(c, 0), self.num_planes, "brush side plane")?;
            let shader_num = le_i32(c, 4);
            if shader_num < 0 || shader_num as usize >= self.shaders.len() {
                crate::drop_error!("CMod_LoadBrushSides: bad shaderNum: {shader_num}");
            }
            self.brushsides.push(BrushSide {
                plane,
                shader_num,
                surface_flags: self.shaders[shader_num as usize].surface_flags,
            });
        }
        self.num_brush_sides = count;
        self.brushsides.resize(count + BOX_SIDES, BrushSide::default());
        Ok(())
    }

    /// `CMod_LoadEntityString`.
    fn load_entity_string(&mut self, l: &Lumps) {
        let (ofs, len) = l.lumps[LUMP_ENTITIES];
        self.entity_string = latin1::decode_cstr(&l.buf[ofs..ofs + len]);
    }

    /// `CMod_LoadVisibility`.
    fn load_visibility(&mut self, l: &Lumps) -> Q3Result<()> {
        let (ofs, len) = l.lumps[LUMP_VISIBILITY];
        if len == 0 {
            self.cluster_bytes = ((self.num_clusters.max(0) + 31) & !31) as usize;
            self.visibility = vec![255; self.cluster_bytes];
            return Ok(());
        }
        if len < VIS_HEADER {
            crate::drop_error!("CMod_LoadVisibility: funny lump size");
        }
        let buf = &l.buf[ofs..ofs + len];
        self.vised = true;
        self.num_clusters = le_i32(buf, 0);
        let cluster_bytes = le_i32(buf, 4);
        if self.num_clusters < 0 || cluster_bytes < 0 {
            crate::drop_error!("CMod_LoadVisibility: bad header");
        }
        self.cluster_bytes = cluster_bytes as usize;
        self.visibility = buf[VIS_HEADER..].to_vec();
        if self.visibility.len() < self.num_clusters as usize * self.cluster_bytes {
            crate::drop_error!("CMod_LoadVisibility: lump too short");
        }
        Ok(())
    }

    /// `CMod_LoadPatches`: only patch surfaces collide; planar faces are
    /// covered by brushes.
    fn load_patches(&mut self, l: &Lumps) -> Q3Result<()> {
        let (surfs, count) = l.get(LUMP_SURFACES, 104)?;
        let (verts, num_verts) = l.get(LUMP_DRAWVERTS, 44)?;
        self.surfaces = Vec::with_capacity(count);

        for s in surfs.as_chunks::<104>().0.iter() {
            if le_i32(s, 8) != MST_PATCH {
                self.surfaces.push(None); // ignore other surfaces
                continue;
            }
            // load the full drawverts
            let width = le_i32(s, 96);
            let height = le_i32(s, 100);
            let first_vert = le_i32(s, 12);
            if width < 0 || height < 0 || (width * height) as usize > MAX_PATCH_VERTS {
                crate::drop_error!("ParseMesh: MAX_PATCH_VERTS");
            }
            let c = (width * height) as usize;
            if first_vert < 0 || first_vert as usize + c > num_verts {
                crate::drop_error!("ParseMesh: bad vertex range");
            }
            let points: Vec<Vec3> = (0..c).map(|j| le_vec3(verts, (first_vert as usize + j) * 44)).collect();

            let shader = &self.shaders[index(le_i32(s, 0), self.shaders.len(), "surface shader")?];
            let contents = shader.content_flags;
            let surface_flags = shader.surface_flags;

            // create the internal facet structure
            let pc = PatchCollide::generate(width as usize, height as usize, &points)?;
            self.surfaces.push(Some(Patch { checkcount: 0, surface_flags, contents, pc }));
        }
        Ok(())
    }

    /// Range checks the C code leaves out, so a bad map is an error rather
    /// than a crash.
    fn validate_references(&self) -> Q3Result<()> {
        for &b in &self.leafbrushes[..self.num_leaf_brushes] {
            index(b, self.num_brushes, "leaf brush")?;
        }
        for &b in &self.leafbrushes[self.num_leaf_brushes + BOX_BRUSHES..] {
            index(b, self.num_brushes, "model brush")?;
        }
        for &s in &self.leafsurfaces {
            index(s, self.surfaces.len(), "leaf surface")?;
        }
        for leaf in &self.leafs[..self.num_leafs] {
            if leaf.first_leaf_brush + leaf.num_leaf_brushes > self.num_leaf_brushes
                || leaf.first_leaf_surface + leaf.num_leaf_surfaces > self.leafsurfaces.len()
            {
                crate::drop_error!("CM_LoadMap: bad leaf");
            }
        }
        for node in &self.nodes {
            for &c in &node.children {
                let ok = if c >= 0 { (c as usize) < self.nodes.len() } else { ((-1 - c) as usize) < self.num_leafs };
                if !ok {
                    crate::drop_error!("CM_LoadMap: bad node child {c}");
                }
            }
        }
        Ok(())
    }

    /// `CM_InitBoxHull`: sets up the planes and nodes so that the six floats
    /// of a bounding box can just be stored out and get a proper clipping
    /// hull structure.
    fn init_box_hull(&mut self) {
        self.box_planes = self.num_planes;
        self.box_brush = self.num_brushes;

        let b = &mut self.brushes[self.box_brush];
        b.num_sides = 6;
        b.first_side = self.num_brush_sides;
        b.contents = CONTENTS_BODY;

        self.box_model.leaf.num_leaf_brushes = 1;
        self.box_model.leaf.first_leaf_brush = self.num_leaf_brushes;
        self.leafbrushes[self.num_leaf_brushes] = self.num_brushes as i32;

        for i in 0..6 {
            let side = i & 1;
            // brush sides
            let s = &mut self.brushsides[self.num_brush_sides + i];
            s.plane = self.num_planes + i * 2 + side;
            s.surface_flags = 0;

            // planes
            let axis = i >> 1;
            let p = &mut self.planes[self.box_planes + i * 2];
            p.kind = axis as u8;
            p.signbits = 0;
            p.normal = Vec3::ZERO;
            p.normal[axis] = 1.0;

            let p = &mut self.planes[self.box_planes + i * 2 + 1];
            p.kind = 3 + axis as u8;
            p.normal = Vec3::ZERO;
            p.normal[axis] = -1.0;
            p.signbits = plane_signbits(p.normal);
        }
    }

    /// `CM_TempBoxModel`: to keep everything uniform, bounding boxes are
    /// turned into small BSP trees instead of being compared directly.
    /// Capsules are handled differently though.
    pub fn temp_box_model(&mut self, mins: Vec3, maxs: Vec3, capsule: bool) -> ClipHandle {
        self.box_model.mins = mins;
        self.box_model.maxs = maxs;
        if capsule {
            return CAPSULE_MODEL_HANDLE;
        }
        if self.planes.len() < self.box_planes + BOX_PLANES {
            return BOX_MODEL_HANDLE; // no map loaded
        }
        let p = &mut self.planes[self.box_planes..self.box_planes + BOX_PLANES];
        for axis in 0..3 {
            p[axis * 4].dist = maxs[axis];
            p[axis * 4 + 1].dist = -maxs[axis];
            p[axis * 4 + 2].dist = mins[axis];
            p[axis * 4 + 3].dist = -mins[axis];
        }
        self.brushes[self.box_brush].bounds = [mins, maxs];
        BOX_MODEL_HANDLE
    }

    /// `CM_ClipHandleToModel`.
    ///
    /// Unlike the original, `CAPSULE_MODEL_HANDLE` resolves to the temporary
    /// box model (its bounds describe the capsule); 1.32 errored out here,
    /// which made capsule traces unusable.
    pub fn clip_handle_to_model(&self, handle: ClipHandle) -> Q3Result<&Model> {
        if handle < 0 {
            crate::drop_error!("CM_ClipHandleToModel: bad handle {handle}");
        }
        if (handle as usize) < self.cmodels.len() {
            return Ok(&self.cmodels[handle as usize]);
        }
        if handle == BOX_MODEL_HANDLE || handle == CAPSULE_MODEL_HANDLE {
            return Ok(&self.box_model);
        }
        if handle < MAX_SUBMODELS {
            crate::drop_error!(
                "CM_ClipHandleToModel: bad handle {} < {} < {}",
                self.cmodels.len(),
                handle,
                MAX_SUBMODELS
            );
        }
        crate::drop_error!("CM_ClipHandleToModel: bad handle {}", handle + MAX_SUBMODELS);
    }

    /// `CM_InlineModel`: 0 = world, 1+ = bmodels.
    pub fn inline_model(&self, index: i32) -> Q3Result<ClipHandle> {
        if index < 0 || index as usize >= self.cmodels.len() {
            crate::drop_error!("CM_InlineModel: bad number");
        }
        Ok(index)
    }

    /// `CM_ModelBounds`.
    pub fn model_bounds(&self, model: ClipHandle) -> Q3Result<(Vec3, Vec3)> {
        let m = self.clip_handle_to_model(model)?;
        Ok((m.mins, m.maxs))
    }

    /// `CM_NumClusters`.
    pub fn num_clusters(&self) -> i32 {
        self.num_clusters
    }

    /// `CM_NumInlineModels`.
    pub fn num_inline_models(&self) -> usize {
        self.cmodels.len()
    }

    /// `CM_EntityString`.
    pub fn entity_string(&self) -> &str {
        &self.entity_string
    }

    /// Number of areas in the map.
    pub fn num_areas(&self) -> usize {
        self.num_areas
    }

    /// The name of the loaded map (empty for client loads).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `CM_LeafCluster`.
    pub fn leaf_cluster(&self, leafnum: i32) -> Q3Result<i32> {
        Ok(self.leafs[index(leafnum, self.num_leafs, "leaf (CM_LeafCluster)")?].cluster)
    }

    /// `CM_LeafArea`.
    pub fn leaf_area(&self, leafnum: i32) -> Q3Result<i32> {
        Ok(self.leafs[index(leafnum, self.num_leafs, "leaf (CM_LeafArea)")?].area)
    }

    // =======================================================================
    // point / leaf tests (cm_test.c)
    // =======================================================================

    /// `CM_PointLeafnum_r`.
    fn point_leafnum_r(&self, p: Vec3, mut num: i32) -> i32 {
        while num >= 0 {
            let node = &self.nodes[num as usize];
            let plane = &self.planes[node.plane];
            let d = if plane.kind < 3 {
                p[plane.kind as usize] - plane.dist
            } else {
                plane.normal.dot(p) - plane.dist
            };
            num = if d < 0.0 { node.children[1] } else { node.children[0] };
        }
        -1 - num
    }

    /// `CM_PointLeafnum`.
    pub fn point_leafnum(&self, p: Vec3) -> i32 {
        if self.nodes.is_empty() {
            return 0; // map not loaded
        }
        self.point_leafnum_r(p, 0)
    }

    /// `CM_StoreLeafs` / `CM_StoreBrushes`.
    fn store(&mut self, ll: &mut LeafList, nodenum: i32) {
        let leafnum = (-1 - nodenum) as usize;
        match ll.kind {
            StoreKind::Leafs => {
                // store the lastLeaf even if the list is overflowed
                if self.leafs[leafnum].cluster != -1 {
                    ll.last_leaf = leafnum as i32;
                }
                if ll.list.len() >= ll.maxcount {
                    ll.overflowed = true;
                    return;
                }
                ll.list.push(leafnum as i32);
            }
            StoreKind::Brushes => {
                let leaf = self.leafs[leafnum];
                for k in 0..leaf.num_leaf_brushes {
                    let brushnum = self.leafbrushes[leaf.first_leaf_brush + k] as usize;
                    let b = &mut self.brushes[brushnum];
                    if b.checkcount == self.checkcount {
                        continue; // already checked this brush in another leaf
                    }
                    b.checkcount = self.checkcount;
                    if (0..3).any(|i| b.bounds[0][i] >= ll.bounds[1][i] || b.bounds[1][i] <= ll.bounds[0][i]) {
                        continue;
                    }
                    if ll.list.len() >= ll.maxcount {
                        ll.overflowed = true;
                        return;
                    }
                    ll.list.push(brushnum as i32);
                }
            }
        }
    }

    /// `CM_BoxLeafnums_r`: fills in a list of all the leafs touched.
    fn box_leafnums_r(&mut self, ll: &mut LeafList, mut nodenum: i32) {
        loop {
            if nodenum < 0 {
                self.store(ll, nodenum);
                return;
            }
            let node = self.nodes[nodenum as usize];
            match self.planes[node.plane].box_on_side(ll.bounds[0], ll.bounds[1]) {
                1 => nodenum = node.children[0],
                2 => nodenum = node.children[1],
                _ => {
                    // go down both
                    self.box_leafnums_r(ll, node.children[0]);
                    nodenum = node.children[1];
                }
            }
        }
    }

    /// `CM_BoxLeafnums`: only returns non-solid leafs. Returns the leafs
    /// (at most `listsize`) and the last leaf touched with a cluster; the
    /// list overflowed if it is full and the last leaf isn't its last entry.
    pub fn box_leafnums(&mut self, mins: Vec3, maxs: Vec3, listsize: usize) -> (Vec<i32>, i32) {
        if self.nodes.is_empty() {
            return (Vec::new(), 0);
        }
        self.checkcount += 1;
        let mut ll = LeafList::new(mins, maxs, listsize, StoreKind::Leafs);
        self.box_leafnums_r(&mut ll, 0);
        (ll.list, ll.last_leaf)
    }

    /// `CM_BoxBrushes`: brush numbers whose bounds touch the box.
    pub fn box_brushes(&mut self, mins: Vec3, maxs: Vec3, listsize: usize) -> Vec<i32> {
        if self.nodes.is_empty() {
            return Vec::new();
        }
        self.checkcount += 1;
        let mut ll = LeafList::new(mins, maxs, listsize, StoreKind::Brushes);
        self.box_leafnums_r(&mut ll, 0);
        ll.list
    }

    /// The planes of a brush.
    pub fn brush_sides(&self, brushnum: usize) -> impl Iterator<Item = (&Plane, &BrushSide)> {
        let b = &self.brushes[brushnum];
        self.brushsides[b.first_side..b.first_side + b.num_sides].iter().map(|s| (&self.planes[s.plane], s))
    }

    /// `CM_PointContents`: an ORed contents mask.
    pub fn point_contents(&self, p: Vec3, model: ClipHandle) -> Q3Result<i32> {
        if self.nodes.is_empty() {
            return Ok(0); // map not loaded
        }
        let leaf = if model != 0 {
            self.clip_handle_to_model(model)?.leaf
        } else {
            self.leafs[self.point_leafnum_r(p, 0) as usize]
        };

        let mut contents = 0;
        for k in 0..leaf.num_leaf_brushes {
            let b = &self.brushes[self.leafbrushes[leaf.first_leaf_brush + k] as usize];
            // ioq3: CM_BoundsIntersectPoint early out
            if !bounds_intersect_point(b.bounds[0], b.bounds[1], p) {
                continue;
            }
            // see if the point is in the brush
            let inside = self.brushsides[b.first_side..b.first_side + b.num_sides]
                .iter()
                .all(|s| p.dot(self.planes[s.plane].normal) <= self.planes[s.plane].dist);
            if inside {
                contents |= b.contents;
            }
        }
        Ok(contents)
    }

    /// `CM_TransformedPointContents`: handles offsetting and rotation of the
    /// point for moving and rotating entities.
    pub fn transformed_point_contents(&self, p: Vec3, model: ClipHandle, origin: Vec3, angles: Vec3) -> Q3Result<i32> {
        // subtract origin offset
        let mut p_l = p - origin;
        // rotate into the model's frame of reference
        if model != BOX_MODEL_HANDLE && (angles[0] != 0.0 || angles[1] != 0.0 || angles[2] != 0.0) {
            let (forward, right, up) = angle_vectors(angles);
            let temp = p_l;
            p_l = Vec3::new(temp.dot(forward), -temp.dot(right), temp.dot(up));
        }
        self.point_contents(p_l, model)
    }

    // =======================================================================
    // PVS
    // =======================================================================

    /// `CM_ClusterPVS`: the visibility bit row of a cluster.
    pub fn cluster_pvs(&self, cluster: i32) -> &[u8] {
        if cluster < 0 || cluster >= self.num_clusters || !self.vised {
            return &self.visibility[..self.cluster_bytes.min(self.visibility.len())];
        }
        let start = cluster as usize * self.cluster_bytes;
        &self.visibility[start..start + self.cluster_bytes]
    }

    // =======================================================================
    // area portals
    // =======================================================================

    /// `CM_FloodArea_r`.
    fn flood_area_r(&mut self, area_num: usize, floodnum: i32) -> Q3Result<()> {
        let area = &mut self.areas[area_num];
        if area.floodvalid == self.floodvalid {
            if area.floodnum == floodnum {
                return Ok(());
            }
            crate::drop_error!("FloodArea_r: reflooded");
        }
        area.floodnum = floodnum;
        area.floodvalid = self.floodvalid;
        for i in 0..self.num_areas {
            if self.area_portals[area_num * self.num_areas + i] > 0 {
                self.flood_area_r(i, floodnum)?;
            }
        }
        Ok(())
    }

    /// `CM_FloodAreaConnections`.
    fn flood_area_connections(&mut self) -> Q3Result<()> {
        // all current floods are now invalid
        self.floodvalid += 1;
        let mut floodnum = 0;
        for i in 0..self.num_areas {
            if self.areas[i].floodvalid == self.floodvalid {
                continue; // already flooded into
            }
            floodnum += 1;
            self.flood_area_r(i, floodnum)?;
        }
        Ok(())
    }

    /// `CM_AdjustAreaPortalState`.
    pub fn adjust_area_portal_state(&mut self, area1: i32, area2: i32, open: bool) -> Q3Result<()> {
        if area1 < 0 || area2 < 0 {
            return Ok(());
        }
        let (a1, a2) = (area1 as usize, area2 as usize);
        if a1 >= self.num_areas || a2 >= self.num_areas {
            crate::drop_error!("CM_ChangeAreaPortalState: bad area number");
        }
        let n = self.num_areas;
        if open {
            self.area_portals[a1 * n + a2] += 1;
            self.area_portals[a2 * n + a1] += 1;
        } else {
            self.area_portals[a1 * n + a2] -= 1;
            self.area_portals[a2 * n + a1] -= 1;
            if self.area_portals[a2 * n + a1] < 0 {
                crate::drop_error!("CM_AdjustAreaPortalState: negative reference count");
            }
        }
        self.flood_area_connections()
    }

    /// `CM_AreasConnected`.
    pub fn areas_connected(&self, area1: i32, area2: i32) -> Q3Result<bool> {
        if self.cvars.no_areas.integer() != 0 {
            return Ok(true);
        }
        if area1 < 0 || area2 < 0 {
            return Ok(false);
        }
        let (a1, a2) = (area1 as usize, area2 as usize);
        if a1 >= self.num_areas || a2 >= self.num_areas {
            crate::drop_error!("area >= cm.numAreas");
        }
        Ok(self.areas[a1].floodnum == self.areas[a2].floodnum)
    }

    /// `CM_WriteAreaBits`: ORs in the bits of all the areas in the same
    /// flood as `area` (all of them for -1) and returns the number of bytes
    /// needed to hold all the bits. Used to cull non-visible entities from
    /// snapshots.
    pub fn write_area_bits(&self, buffer: &mut [u8], area: i32) -> usize {
        let bytes = (self.num_areas + 7) >> 3;
        if self.cvars.no_areas.integer() != 0 || area < 0 || area as usize >= self.num_areas {
            // for debugging, send everything
            buffer[..bytes].fill(255);
        } else {
            let floodnum = self.areas[area as usize].floodnum;
            for i in 0..self.num_areas {
                if self.areas[i].floodnum == floodnum {
                    buffer[i >> 3] |= 1 << (i & 7);
                }
            }
        }
        bytes
    }

    /// Placeholder result for an unloaded map.
    fn empty_trace() -> Trace {
        Trace { fraction: 1.0, ..Default::default() }
    }
}

#[cfg(test)]
mod tests;
