//! q3map's BSP stage (`q3map <file.map>`): map parsing, brushes, the BSP
//! tree, portals, flood fill and leak detection, surfaces, T-junctions,
//! fog, patches, misc_model and writing the .bsp and .prt files.
//! Port of q3map/bsp.c and the files it drives (q3map/qbsp.h for the
//! types).
//!
//! | Module          | Replaces (C)                                      |
//! |-----------------|---------------------------------------------------|
//! | [`main`] (here) | bsp.c                                             |
//! | [`map`]         | map.c, brush_primit.c                             |
//! | [`shaders`]     | shaders.c                                         |
//! | [`brush`]       | brush.c                                           |
//! | [`facebsp`]     | facebsp.c                                         |
//! | [`tree`]        | tree.c                                            |
//! | [`portals`]     | portals.c                                         |
//! | [`leakfile`]    | leakfile.c                                        |
//! | [`prtfile`]     | prtfile.c                                         |
//! | [`surface`]     | surface.c                                         |
//! | [`tjunction`]   | tjunction.c (+ [`qsort`], the macOS `qsort`)      |
//! | [`fog`]         | fog.c                                             |
//! | [`mesh`], [`patch`] | mesh.c, patch.c                               |
//! | [`misc_model`]  | misc_model.c (+ common/aselib.c)                  |
//! | [`lightmaps`]   | lightmaps.c (lightmap allocation is a BSP step)   |
//! | [`writebsp`]    | writebsp.c                                        |
//! | [`fp`], [`winding`] | clang's float contraction; polylib.c copies   |
//!
//! Not ported: terrain.c (`terrainDef` brushes and `func_group` terrain
//! texturing are an error / ignored, see [`map`]), gldraw.c and glfile.c
//! (`-glview` / `-draw` debug output; the options are accepted, `-glview`
//! prints a warning), nodraw.c is empty stubs.
//!
//! # Data layout
//!
//! C's linked lists built by prepending are [`CList`]s, iterated in C
//! order. Map brushes live in one arena ([`Bsp::brushes`]); `original`
//! and entity brush lists are indices into it. Tree nodes and portals live
//! in per-tree arenas ([`Tree`]). Shader infos are indices into
//! [`Bsp::shaders`]; draw surfaces into [`Bsp::draw_surfs`].

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

pub mod brush;
pub mod facebsp;
pub mod fog;
pub mod fp;
pub mod leakfile;
pub mod lightmaps;
pub mod map;
pub mod mesh;
pub mod misc_model;
pub mod patch;
pub mod portals;
pub mod prtfile;
pub mod qsort;
pub mod shaders;
pub mod surface;
pub mod tjunction;
pub mod tree;
pub mod winding;
pub mod writebsp;

use crate::bspfile::{BspFile, DrawVert, Entity};
use crate::cmdlib::{GameDirs, Result};
use crate::mathlib::Vec3;
use crate::polylib::Winding;

pub use main_impl::main;

/// `MAX_PATCH_SIZE`.
pub const MAX_PATCH_SIZE: usize = 32;
/// `CLIP_EPSILON`.
pub const CLIP_EPSILON: f64 = 0.1;
/// `PLANENUM_LEAF`.
pub const PLANENUM_LEAF: i32 = -1;
/// `HINT_PRIORITY`.
pub const HINT_PRIORITY: i32 = 1000;
/// `MAX_BRUSH_SIDES`.
pub const MAX_BRUSH_SIDES: usize = 1024;
/// `MAX_BUILD_SIDES`.
pub const MAX_BUILD_SIDES: usize = 300;
/// `MAX_EXPANDED_AXIS` (mesh.h).
pub const MAX_EXPANDED_AXIS: usize = 128;

/// `BPRIMIT_UNDEFINED` / `BPRIMIT_OLDBRUSHES` / `BPRIMIT_NEWBRUSHES`.
pub const BPRIMIT_UNDEFINED: i32 = 0;
pub const BPRIMIT_OLDBRUSHES: i32 = 1;
pub const BPRIMIT_NEWBRUSHES: i32 = 2;

/// A C singly linked list built by prepending (`x->next = head; head = x`).
/// Stored in insertion order; [`CList::iter`] walks it in C order (the most
/// recently added first).
#[derive(Debug, Clone)]
pub struct CList<T>(pub Vec<T>);

impl<T> Default for CList<T> {
    fn default() -> Self {
        CList(Vec::new())
    }
}

impl<T> CList<T> {
    pub fn new() -> Self {
        CList(Vec::new())
    }
    /// `x->next = head; head = x`.
    pub fn push_front(&mut self, t: T) {
        self.0.push(t);
    }
    /// Iterates from the head (C order).
    pub fn iter(&self) -> std::iter::Rev<std::slice::Iter<'_, T>> {
        self.0.iter().rev()
    }
    /// Iterates mutably from the head (C order).
    pub fn iter_mut(&mut self) -> std::iter::Rev<std::slice::IterMut<'_, T>> {
        self.0.iter_mut().rev()
    }
    /// Takes the elements out in C order (head first).
    pub fn drain_c_order(&mut self) -> impl Iterator<Item = T> {
        let v = std::mem::take(&mut self.0);
        v.into_iter().rev()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The head (`list` itself in C).
    pub fn head(&self) -> Option<&T> {
        self.0.last()
    }
}

/// The BSP-stage command line options of `BspMain`.
#[derive(Debug, Clone)]
pub struct Options {
    pub glview: bool,
    pub nodetail: bool,
    pub fulldetail: bool,
    pub onlyents: bool,
    pub onlytextures: bool,
    pub nowater: bool,
    pub nofill: bool,
    pub noopt: bool,
    pub leaktest: bool,
    pub verboseentities: bool,
    pub no_curve_brushes: bool,
    pub fakemap: bool,
    pub notjunc: bool,
    /// `nomerge` (no option sets it in 1.0s).
    pub nomerge: bool,
    pub nofog: bool,
    pub nosubdivide: bool,
    pub test_expand: bool,
    pub showseams: bool,
    pub microvolume: f32,
    /// `samplesize` (light.c's global, default 16; `-samplesize`).
    pub samplesize: i32,
    /// `-threads N` (0 = default).
    pub threads: i32,
    /// `-tempname`.
    pub tempsource: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            glview: false,
            nodetail: false,
            fulldetail: false,
            onlyents: false,
            onlytextures: false,
            nowater: false,
            nofill: false,
            noopt: false,
            leaktest: false,
            verboseentities: false,
            no_curve_brushes: false,
            fakemap: false,
            notjunc: false,
            nomerge: false,
            nofog: false,
            nosubdivide: false,
            test_expand: false,
            showseams: false,
            microvolume: 1.0,
            samplesize: 16,
            threads: 0,
            tempsource: String::new(),
        }
    }
}

/// `plane_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
    pub type_: i32,
    /// `hash_chain`: next plane index in the hash bin.
    pub hash_chain: Option<usize>,
}

/// `shaderInfo_t`. The image pixels are not kept (only the BSP stage's
/// needs: size, `color`, `averageColor`).
#[derive(Debug, Clone, Default)]
pub struct ShaderInfo {
    pub shader: String,
    pub surface_flags: i32,
    pub contents: i32,
    pub value: i32,
    /// For surfaces that generate different front and back passes.
    pub back_shader: String,
    /// For light flares.
    pub flare_shader: String,
    /// From a `tesssize xxx`.
    pub subdivisions: f32,
    pub backsplash_fraction: f32,
    pub backsplash_distance: f32,
    pub light_subdivide: f32,
    pub lightmap_sample_size: i32,
    pub has_passes: bool,
    pub global_texture: bool,
    pub two_sided: bool,
    pub autosprite: bool,
    pub light_filter: bool,
    pub force_trace_light: bool,
    pub force_vlight: bool,
    pub patch_shadows: bool,
    pub vertex_shadows: bool,
    pub no_vertex_shadows: bool,
    pub force_sun_light: bool,
    pub notjunc: bool,
    pub vertex_scale: f32,
    pub editorimage: String,
    pub lightimage: String,
    /// `colorNormalized`.
    pub color: Vec3,
    pub average_color: Vec3,
    /// 0 until the image was looked up (C reloads while `width` is 0).
    pub width: i32,
    pub height: i32,
    pub sun_light: Vec3,
    pub sun_direction: Vec3,
}

/// `side_t`.
#[derive(Debug, Clone, Default)]
pub struct Side {
    /// May be -1 (degenerate plane) while parsing.
    pub planenum: i32,
    /// Brush primitive texture matrix.
    pub tex_mat: [[f32; 3]; 2],
    /// Texture coordinate mapping (old brush format).
    pub vecs: [[f32; 4]; 2],
    pub winding: Option<Winding>,
    /// Convex hull of all visible fragments.
    pub visible_hull: Option<Winding>,
    pub shader: Option<usize>,
    pub contents: i32,
    pub surface_flags: i32,
    pub value: i32,
    /// Choose visible planes first.
    pub visible: bool,
    /// Never used for BSP splitting, and no winding is made for it.
    pub bevel: bool,
    /// Generated side for a `q3map_backShader`.
    pub back_side: bool,
}

/// `bspbrush_t`.
#[derive(Debug, Clone, Default)]
pub struct Brush {
    pub entitynum: i32,
    pub brushnum: i32,
    pub content_shader: Option<usize>,
    pub contents: i32,
    pub detail: bool,
    pub opaque: bool,
    /// Set when the brush is written to the file list.
    pub output_number: i32,
    pub portalareas: [i32; 2],
    /// Index of the map brush in [`Bsp::brushes`] this was chopped from.
    pub original: usize,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub sides: Vec<Side>,
}

/// `mesh_t`.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub width: usize,
    pub height: usize,
    pub verts: Vec<DrawVert>,
}

/// `originalWidths` / `originalHeights` of mesh.c (globals shared by the
/// mesh subdivision functions and the patch lightmap allocator).
#[derive(Debug, Clone)]
pub struct MeshTables {
    pub widths: [i32; MAX_EXPANDED_AXIS],
    pub heights: [i32; MAX_EXPANDED_AXIS],
}

impl Default for MeshTables {
    fn default() -> Self {
        MeshTables {
            widths: [0; MAX_EXPANDED_AXIS],
            heights: [0; MAX_EXPANDED_AXIS],
        }
    }
}

/// `parseMesh_t`.
#[derive(Debug, Clone, Default)]
pub struct ParseMesh {
    pub mesh: Mesh,
    pub shader: usize,
    /// Used during shared edge grouping.
    pub grouped: bool,
}

/// `entity_t` plus its brushes and patches.
#[derive(Debug, Clone, Default)]
pub struct MapEntity {
    pub ent: Entity,
    pub origin: Vec3,
    /// Indices into [`Bsp::brushes`].
    pub brushes: CList<usize>,
    pub patches: CList<ParseMesh>,
    pub first_draw_surf: usize,
}

/// The side a draw surface was made from (`ds->side`): a copy of the
/// side's fields DrawSurfaceForSide reads, and its index in the brush
/// (`None` for the reversed fog side ClipSidesIntoTree allocates, which is
/// not part of the brush).
#[derive(Debug, Clone, Default)]
pub struct DsSide {
    pub index: Option<usize>,
    pub planenum: i32,
    pub shader: Option<usize>,
    pub vecs: [[f32; 4]; 2],
    pub tex_mat: [[f32; 3]; 2],
}

/// `mapDrawSurface_t`. `numVerts` is `verts.len()`; `numIndexes` is
/// `indexes.len()`.
#[derive(Debug, Clone, Default)]
pub struct MapDrawSurface {
    pub shader: usize,
    /// Map brush (not valid for patches).
    pub map_brush: Option<usize>,
    /// Not valid for patches.
    pub side: Option<DsSide>,
    /// Set by FogDrawSurfs.
    pub fog_num: i32,
    /// -1 = no lightmap.
    pub lightmap_num: i32,
    pub lightmap_x: i32,
    pub lightmap_y: i32,
    pub lightmap_width: i32,
    pub lightmap_height: i32,
    pub verts: Vec<DrawVert>,
    pub indexes: Vec<i32>,
    /// Also used for flares.
    pub lightmap_origin: Vec3,
    /// Also used for flares.
    pub lightmap_vecs: [Vec3; 3],
    pub patch: bool,
    pub patch_width: i32,
    pub patch_height: i32,
    pub misc_model: bool,
    pub flare_surface: bool,
}

/// `node_t`.
#[derive(Debug, Clone, Default)]
pub struct Node {
    /// -1 = leaf node.
    pub planenum: i32,
    pub parent: Option<usize>,
    /// Valid after portalization.
    pub mins: Vec3,
    pub maxs: Vec3,
    // nodes only
    pub children: [usize; 2],
    pub hint: bool,
    pub tinyportals: i32,
    pub referencepoint: Vec3,
    // leafs only
    /// View can never be inside.
    pub opaque: bool,
    pub areaportal: bool,
    /// For portalfile writing.
    pub cluster: i32,
    /// For areaportals.
    pub area: i32,
    /// Fragments of all brushes in this leaf.
    pub brushlist: CList<Brush>,
    /// `drawSurfReferences`: output numbers of draw surfaces.
    pub draw_surf_refs: CList<i32>,
    /// 1 or greater can reach entity.
    pub occupied: i32,
    /// Entity index, for leak file testing.
    pub occupant: Option<usize>,
    /// Head of the portal list (also on nodes during construction).
    pub portals: Option<usize>,
}

/// `portal_t`.
#[derive(Debug, Clone, Default)]
pub struct Portal {
    pub plane: Plane,
    /// `None` = outside box.
    pub onnode: Option<usize>,
    /// `[0]` = front side of plane.
    pub nodes: [Option<usize>; 2],
    pub next: [Option<usize>; 2],
    pub winding: Option<Winding>,
    pub hint: bool,
}

/// `tree_t` with its node and portal arenas.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub portals: Vec<Portal>,
    pub headnode: usize,
    pub outside_node: usize,
    pub mins: Vec3,
    pub maxs: Vec3,
}

impl Tree {
    /// `AllocTree`: an empty tree (bounds cleared) whose arena holds the
    /// outside node.
    pub fn new() -> Self {
        let (mins, maxs) = crate::mathlib::clear_bounds();
        Tree {
            nodes: vec![Node::default()],
            portals: Vec::new(),
            headnode: 0,
            outside_node: 0,
            mins,
            maxs,
        }
    }

    /// `AllocNode`.
    pub fn alloc_node(&mut self) -> usize {
        self.nodes.push(Node::default());
        self.nodes.len() - 1
    }
}

/// The C globals of the BSP stage.
#[derive(Default)]
pub struct Bsp {
    pub opt: Options,
    pub dirs: GameDirs,
    /// `source`: the map path without extension.
    pub source: String,
    /// `mapplanes`: `planes[n ^ 1]` is the mirror of `planes[n]`.
    pub planes: Vec<Plane>,
    /// `planehash`.
    pub plane_hash: Vec<Option<usize>>,
    /// `shaderInfo[]`.
    pub shaders: Vec<ShaderInfo>,
    /// `entities[]`.
    pub entities: Vec<MapEntity>,
    /// Every map brush (the `original` of all fragments).
    pub brushes: Vec<Brush>,
    /// `mapDrawSurfs[]`.
    pub draw_surfs: Vec<MapDrawSurface>,
    /// The output BSP arrays.
    pub out: BspFile,
    /// `g_bBrushPrimit`.
    pub brush_primit: i32,
    pub map_mins: Vec3,
    pub map_maxs: Vec3,
    /// `entity_num`: the entity being processed.
    pub entity_num: usize,
    /// `entitySourceBrushes`.
    pub entity_source_brushes: i32,
    pub num_map_patches: i32,
    /// `mapIndexedShaders`.
    pub map_indexed_shaders: Vec<String>,
    /// `originalWidths` / `originalHeights`.
    pub mesh_tables: MeshTables,
    pub map_stats: map::MapStats,
    pub portal_stats: portals::PortalStats,
    pub prt: prtfile::PrtStats,
    pub surf_stats: surface::SurfaceStats,
    pub lm: lightmaps::LightmapState,
    pub tj: tjunction::TjState,
    pub fog: fog::FogState,
    pub models: misc_model::ModelState,
    pub shader_state: shaders::ShaderState,
}

impl Bsp {
    /// A fresh BSP stage with the given options.
    pub fn new(opt: Options, dirs: GameDirs) -> Self {
        Bsp {
            opt,
            dirs,
            plane_hash: vec![None; map::PLANE_HASHES],
            lm: lightmaps::LightmapState::new(),
            ..Default::default()
        }
    }
}

#[path = "bsp_main.rs"]
mod main_impl;

/// Result alias re-exported for the submodules.
pub type BspResult<T> = Result<T>;
