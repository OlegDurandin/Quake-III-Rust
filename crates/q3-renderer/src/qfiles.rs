//! The file formats the renderer reads (`qcommon/qfiles.h`): MD3 and MD4
//! models and the drawing lumps of the BSP.
//!
//! The C code casts the file buffer to these structs (after `LittleLong`
//! swaps). Here the loaders (tr_model for MD3/MD4, tr_bsp for the BSP)
//! parse the little-endian bytes into the owned structs below; the record
//! sizes are given as `*_SIZE` constants for bounds checks. ioq3 adds
//! bounds checks on every offset/count from the file (the 1.32 loaders
//! trust them): adopt those.

use q3_shared::math::Vec3;

/// `SHADER_MAX_VERTEXES`: the tessellator's vertex capacity.
pub const SHADER_MAX_VERTEXES: usize = 1000;
/// `SHADER_MAX_INDEXES`.
pub const SHADER_MAX_INDEXES: usize = 6 * SHADER_MAX_VERTEXES;

// ---------------------------------------------------------------------------
// little-endian readers
// ---------------------------------------------------------------------------

/// The `i32` at byte offset `ofs`, `None` past the end.
pub fn le_i32(buf: &[u8], ofs: usize) -> Option<i32> {
    buf.get(ofs..ofs.checked_add(4)?)
        .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The `f32` at byte offset `ofs`, `None` past the end.
pub fn le_f32(buf: &[u8], ofs: usize) -> Option<f32> {
    le_i32(buf, ofs).map(|v| f32::from_bits(v as u32))
}

/// The `i16` at byte offset `ofs`, `None` past the end.
pub fn le_i16(buf: &[u8], ofs: usize) -> Option<i16> {
    buf.get(ofs..ofs.checked_add(2)?)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
}

/// Three `f32`s at byte offset `ofs`.
pub fn le_vec3(buf: &[u8], ofs: usize) -> Option<Vec3> {
    Some(Vec3::new(
        le_f32(buf, ofs)?,
        le_f32(buf, ofs + 4)?,
        le_f32(buf, ofs + 8)?,
    ))
}

/// A fixed-size NUL-padded name at byte offset `ofs` (Latin-1).
pub fn le_name(buf: &[u8], ofs: usize, len: usize) -> Option<String> {
    buf.get(ofs..ofs.checked_add(len)?)
        .map(q3_shared::latin1::decode_cstr)
}

// ---------------------------------------------------------------------------
// MD3
// ---------------------------------------------------------------------------

/// `MD3_IDENT` ("IDP3").
pub const MD3_IDENT: i32 = i32::from_le_bytes(*b"IDP3");
pub const MD3_VERSION: i32 = 15;
/// `MD3_MAX_LODS`.
pub const MD3_MAX_LODS: usize = 3;
/// Per surface.
pub const MD3_MAX_TRIANGLES: usize = 8192;
/// Per surface.
pub const MD3_MAX_VERTS: usize = 4096;
/// Per surface.
pub const MD3_MAX_SHADERS: usize = 256;
/// Per model.
pub const MD3_MAX_FRAMES: usize = 1024;
/// Per model.
pub const MD3_MAX_SURFACES: usize = 32;
/// Per frame.
pub const MD3_MAX_TAGS: usize = 16;
/// `MD3_XYZ_SCALE` (a double in C: `1.0/64`).
pub const MD3_XYZ_SCALE: f64 = 1.0 / 64.0;

/// `sizeof(md3Header_t)`.
pub const MD3_HEADER_SIZE: usize = 108;
/// `sizeof(md3Frame_t)`.
pub const MD3_FRAME_SIZE: usize = 56;
/// `sizeof(md3Tag_t)`.
pub const MD3_TAG_SIZE: usize = 112;
/// `sizeof(md3Surface_t)`.
pub const MD3_SURFACE_SIZE: usize = 108;
/// `sizeof(md3Shader_t)`.
pub const MD3_SHADER_SIZE: usize = 68;
/// `sizeof(md3Triangle_t)`.
pub const MD3_TRIANGLE_SIZE: usize = 12;
/// `sizeof(md3St_t)`.
pub const MD3_ST_SIZE: usize = 8;
/// `sizeof(md3XyzNormal_t)`.
pub const MD3_XYZ_NORMAL_SIZE: usize = 8;

/// `md3Frame_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md3Frame {
    pub bounds: [Vec3; 2],
    pub local_origin: Vec3,
    pub radius: f32,
    pub name: String,
}

/// `md3Tag_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md3Tag {
    pub name: String,
    pub origin: Vec3,
    pub axis: [Vec3; 3],
}

/// `md3Shader_t`: `shader_index` is the renderer's shader for the name,
/// set at load time (`R_LoadMD3`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md3Shader {
    pub name: String,
    /// `shaderIndex`: a `tr.shaders` index.
    pub shader_index: usize,
}

/// `md3XyzNormal_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Md3XyzNormal {
    pub xyz: [i16; 3],
    /// Latitude/longitude encoded normal (high byte lat, low byte lng).
    pub normal: i16,
}

/// `md3Surface_t` and the arrays that follow it in the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md3Surface {
    /// Polyset name (lowercased by `R_LoadMD3`, `_1`/`_2` lod suffixes
    /// stripped).
    pub name: String,
    pub flags: i32,
    pub num_frames: usize,
    pub num_verts: usize,
    pub shaders: Vec<Md3Shader>,
    pub triangles: Vec<[i32; 3]>,
    /// Texture coordinates, common for all frames (`numVerts`).
    pub st: Vec<[f32; 2]>,
    /// `numVerts * numFrames`, frame-major.
    pub xyz_normals: Vec<Md3XyzNormal>,
}

/// `md3Header_t` and everything it points at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md3 {
    pub name: String,
    pub flags: i32,
    pub num_skins: i32,
    pub frames: Vec<Md3Frame>,
    pub num_tags: usize,
    /// `numFrames * numTags`, frame-major.
    pub tags: Vec<Md3Tag>,
    pub surfaces: Vec<Md3Surface>,
}

// ---------------------------------------------------------------------------
// MD4
// ---------------------------------------------------------------------------

/// `MD4_IDENT` ("IDP4").
pub const MD4_IDENT: i32 = i32::from_le_bytes(*b"IDP4");
pub const MD4_VERSION: i32 = 1;
pub const MD4_MAX_BONES: usize = 128;

/// `md4Weight_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Md4Weight {
    pub bone_index: i32,
    pub bone_weight: f32,
    pub offset: Vec3,
}

/// `md4Vertex_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md4Vertex {
    pub normal: Vec3,
    pub tex_coords: [f32; 2],
    pub weights: Vec<Md4Weight>,
}

/// `md4Surface_t` and its arrays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md4Surface {
    pub name: String,
    pub shader: String,
    /// `shaderIndex`: a `tr.shaders` index, set at load time.
    pub shader_index: usize,
    pub verts: Vec<Md4Vertex>,
    pub triangles: Vec<[i32; 3]>,
    pub bone_references: Vec<i32>,
}

/// `md4Bone_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Md4Bone {
    pub matrix: [[f32; 4]; 3],
}

/// `md4Frame_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md4Frame {
    pub bounds: [Vec3; 2],
    pub local_origin: Vec3,
    pub radius: f32,
    /// `numBones`.
    pub bones: Vec<Md4Bone>,
}

/// `md4LOD_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md4Lod {
    pub surfaces: Vec<Md4Surface>,
}

/// `md4Header_t` and everything it points at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Md4 {
    pub name: String,
    pub num_bones: usize,
    pub bone_names: Vec<String>,
    pub frames: Vec<Md4Frame>,
    pub lods: Vec<Md4Lod>,
}

// ---------------------------------------------------------------------------
// BSP
// ---------------------------------------------------------------------------

/// `BSP_IDENT` ("IBSP").
pub const BSP_IDENT: i32 = i32::from_le_bytes(*b"IBSP");
pub const BSP_VERSION: i32 = 46;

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

pub const MAX_MAP_FOGS: usize = 0x100;
pub const LIGHTMAP_WIDTH: usize = 128;
pub const LIGHTMAP_HEIGHT: usize = 128;
pub const MAX_WORLD_COORD: i32 = 128 * 1024;
pub const MIN_WORLD_COORD: i32 = -128 * 1024;
pub const WORLD_SIZE: i32 = MAX_WORLD_COORD - MIN_WORLD_COORD;

/// `sizeof(dmodel_t)`.
pub const DMODEL_SIZE: usize = 40;
/// `sizeof(dshader_t)`.
pub const DSHADER_SIZE: usize = 72;
/// `sizeof(dplane_t)`.
pub const DPLANE_SIZE: usize = 16;
/// `sizeof(dnode_t)`.
pub const DNODE_SIZE: usize = 36;
/// `sizeof(dleaf_t)`.
pub const DLEAF_SIZE: usize = 48;
/// `sizeof(dbrushside_t)`.
pub const DBRUSHSIDE_SIZE: usize = 8;
/// `sizeof(dbrush_t)`.
pub const DBRUSH_SIZE: usize = 12;
/// `sizeof(dfog_t)`.
pub const DFOG_SIZE: usize = 72;
/// `sizeof(drawVert_t)`.
pub const DRAWVERT_SIZE: usize = 44;
/// `sizeof(dsurface_t)`.
pub const DSURFACE_SIZE: usize = 104;

/// `dshader_t`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DShader {
    pub shader: String,
    pub surface_flags: i32,
    pub content_flags: i32,
}

/// `dfog_t`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DFog {
    pub shader: String,
    pub brush_num: i32,
    /// The brush side that ray tests clip against (-1 = none).
    pub visible_side: i32,
}

/// `drawVert_t`. `repr(C)` with the file's layout (44 bytes), so a lump
/// of them can also be handed to GL as an interleaved array.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DrawVert {
    pub xyz: Vec3,
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: Vec3,
    pub color: [u8; 4],
}

/// `mapSurfaceType_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum MapSurfaceType {
    #[default]
    Bad = 0,
    Planar = 1,
    Patch = 2,
    TriangleSoup = 3,
    Flare = 4,
}

impl MapSurfaceType {
    pub fn from_i32(v: i32) -> MapSurfaceType {
        match v {
            1 => MapSurfaceType::Planar,
            2 => MapSurfaceType::Patch,
            3 => MapSurfaceType::TriangleSoup,
            4 => MapSurfaceType::Flare,
            _ => MapSurfaceType::Bad,
        }
    }
}

/// `dsurface_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DSurface {
    pub shader_num: i32,
    pub fog_num: i32,
    /// `mapSurfaceType_t` as in the file (`MapSurfaceType::from_i32`).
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
    pub lightmap_origin: Vec3,
    /// For patches, [0] and [1] are the lod bounds.
    pub lightmap_vecs: [Vec3; 3],
    pub patch_width: i32,
    pub patch_height: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_sizes_and_readers() {
        assert_eq!(size_of::<DrawVert>(), DRAWVERT_SIZE);
        assert_eq!(
            MD3_IDENT,
            (b'3' as i32) << 24 | (b'P' as i32) << 16 | (b'D' as i32) << 8 | b'I' as i32
        );
        assert_eq!(
            BSP_IDENT,
            (b'P' as i32) << 24 | (b'S' as i32) << 16 | (b'B' as i32) << 8 | b'I' as i32
        );
        let buf = [1u8, 0, 0, 0, 0, 0, 0x80, 0x3f, b'a', b'b', 0, b'z'];
        assert_eq!(le_i32(&buf, 0), Some(1));
        assert_eq!(le_f32(&buf, 4), Some(1.0));
        assert_eq!(le_name(&buf, 8, 4).as_deref(), Some("ab"));
        assert_eq!(le_i32(&buf, 10), None);
        assert_eq!(le_i32(&buf, usize::MAX), None);
    }
}
