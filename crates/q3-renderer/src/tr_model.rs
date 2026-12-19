//! Model registration and loading (MD3, MD4; brush models come from the
//! world), tags and bounds. Port of `tr_model.c`. Group E. Also holds
//! `RE_BeginRegistration`, as in C.

use std::rc::Rc;

use q3_client::refapi::{GlConfig, Orientation};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::{MAX_QPATH, com_dprintf, com_printf};

use crate::native_math::{render_dot, render_mul_add};
use crate::qfiles::{
    MD3_FRAME_SIZE, MD3_HEADER_SIZE, MD3_IDENT, MD3_MAX_LODS, MD3_SHADER_SIZE, MD3_ST_SIZE,
    MD3_SURFACE_SIZE, MD3_TAG_SIZE, MD3_TRIANGLE_SIZE, MD3_VERSION, MD3_XYZ_NORMAL_SIZE, MD4_IDENT,
    MD4_MAX_BONES, MD4_VERSION, Md3Frame, Md3Shader, Md3Surface, Md3Tag, Md3XyzNormal, Md4Bone,
    Md4Frame, Md4Lod, Md4Surface, Md4Vertex, Md4Weight, le_f32, le_i16, le_i32, le_name, le_vec3,
};
use crate::{
    LIGHTMAP_NONE, MAX_MOD_KNOWN, Md3, Md4, Model, ModelData, ModelIndex, SHADER_MAX_INDEXES,
    SHADER_MAX_VERTEXES, TrRenderer,
};

/// `sizeof(md4Header_t)`.
const MD4_HEADER_SIZE: usize = 100;
/// `sizeof(md4Surface_t)`.
const MD4_SURFACE_SIZE: usize = 168;
/// `sizeof(md4LOD_t)`.
const MD4_LOD_SIZE: usize = 12;
/// `sizeof(md4Bone_t)`.
const MD4_BONE_SIZE: usize = 48;
/// `sizeof(md4Weight_t)`.
const MD4_WEIGHT_SIZE: usize = 20;
/// `md4Vertex_t` without its weights.
const MD4_VERTEX_SIZE: usize = 24;
/// `md4Frame_t` without its bones.
const MD4_FRAME_SIZE: usize = 40;

/// A non-negative count / offset from the file.
fn le_usize(buf: &[u8], ofs: usize) -> Option<usize> {
    usize::try_from(le_i32(buf, ofs)?).ok()
}

/// `base + ofs` for a (possibly negative) file offset, `None` if it leaves
/// `0..=len`.
fn offset(base: usize, ofs: i32, len: usize) -> Option<usize> {
    let p = base.checked_add_signed(ofs as isize)?;
    (p <= len).then_some(p)
}

/// `base + count * size` bytes must fit in `len`.
fn fits(base: usize, count: usize, size: usize, len: usize) -> bool {
    count
        .checked_mul(size)
        .and_then(|n| n.checked_add(base))
        .is_some_and(|end| end <= len)
}

/// `Q_strlwr` (ASCII, as the C locale's `tolower`).
fn strlwr(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// The parsing half of `R_LoadMD3`: the byte swapping and the surface name
/// fixups (lowercased, trailing `_1` / `_2` stripped), without registering
/// the shaders (`Md3Shader::shader_index` is left 0). `None` (after a
/// warning) if the file is bad.
///
/// ioq3 fix: a surface with `SHADER_MAX_VERTEXES` or more vertexes or
/// `SHADER_MAX_INDEXES / 3` or more triangles is a warning and fails the
/// load instead of an ERR_DROP (and the limit is `>=`: such a surface could
/// never fit a batch). Additionally every count and offset from the file is
/// bounds checked (frames, tags, surfaces, triangles, st, xyz normals) and
/// triangle indexes must be vertexes of their surface, since the 1.32
/// loader trusts them.
pub fn r_parse_md3(buf: &[u8], mod_name: &str) -> Option<Md3> {
    let bad = |what: &str| {
        com_printf!("^3WARNING: R_LoadMD3: {} has a bad {}\n", mod_name, what);
        None
    };
    let version = le_i32(buf, 4)?;
    if version != MD3_VERSION {
        com_printf!(
            "^3WARNING: R_LoadMD3: {} has wrong version ({} should be {})\n",
            mod_name,
            version,
            MD3_VERSION
        );
        return None;
    }
    if buf.len() < MD3_HEADER_SIZE {
        return bad("header");
    }
    let rd = |o: usize| le_i32(buf, o).unwrap_or(0);
    // C copies `ofsEnd` bytes of the file
    let Some(end) = usize::try_from(rd(104)).ok().filter(|&e| e <= buf.len()) else {
        return bad("size");
    };
    let buf = &buf[..end];
    let num_frames = rd(76);
    if num_frames < 1 {
        com_printf!("^3WARNING: R_LoadMD3: {} has no frames\n", mod_name);
        return None;
    }
    let num_frames = num_frames as usize;
    let (Ok(num_tags), Ok(num_surfaces)) = (usize::try_from(rd(80)), usize::try_from(rd(84)))
    else {
        return bad("count");
    };
    if num_surfaces > u8::MAX as usize + 1 {
        return bad("surface count");
    }
    let ofs_frames = usize::try_from(rd(92)).ok();
    let ofs_tags = usize::try_from(rd(96)).ok();
    let ofs_surfaces = usize::try_from(rd(100)).ok();

    // the frames
    let Some(ofs_frames) = ofs_frames.filter(|&o| fits(o, num_frames, MD3_FRAME_SIZE, end)) else {
        return bad("frame lump");
    };
    let frames = (0..num_frames)
        .map(|i| {
            let o = ofs_frames + i * MD3_FRAME_SIZE;
            Md3Frame {
                bounds: [le_vec3(buf, o).unwrap(), le_vec3(buf, o + 12).unwrap()],
                local_origin: le_vec3(buf, o + 24).unwrap(),
                radius: le_f32(buf, o + 36).unwrap(),
                name: le_name(buf, o + 40, 16).unwrap(),
            }
        })
        .collect();

    // the tags
    let num_all_tags = num_tags.checked_mul(num_frames)?;
    let Some(ofs_tags) = ofs_tags.filter(|&o| fits(o, num_all_tags, MD3_TAG_SIZE, end)) else {
        return bad("tag lump");
    };
    let tags = (0..num_all_tags)
        .map(|i| {
            let o = ofs_tags + i * MD3_TAG_SIZE;
            Md3Tag {
                name: le_name(buf, o, MAX_QPATH).unwrap(),
                origin: le_vec3(buf, o + 64).unwrap(),
                axis: [
                    le_vec3(buf, o + 76).unwrap(),
                    le_vec3(buf, o + 88).unwrap(),
                    le_vec3(buf, o + 100).unwrap(),
                ],
            }
        })
        .collect();

    // the surfaces
    let Some(mut surf) = ofs_surfaces else {
        return bad("surface lump");
    };
    let mut surfaces = Vec::with_capacity(num_surfaces);
    for _ in 0..num_surfaces {
        if !fits(surf, 1, MD3_SURFACE_SIZE, end) {
            return bad("surface");
        }
        let srd = |o: usize| le_i32(buf, surf + o).unwrap();
        let mut name = strlwr(&le_name(buf, surf + 4, MAX_QPATH).unwrap());
        let flags = srd(68);
        let (s_frames, num_shaders, num_verts, num_triangles) =
            (srd(72), srd(76), srd(80), srd(84));
        let (ofs_triangles, ofs_shaders, ofs_st, ofs_xyz, ofs_end) =
            (srd(88), srd(92), srd(96), srd(100), srd(104));

        if num_verts >= SHADER_MAX_VERTEXES as i32 {
            com_printf!(
                "^3WARNING: R_LoadMD3: {} has more than {} verts on {} ({}).\n",
                mod_name,
                SHADER_MAX_VERTEXES - 1,
                if name.is_empty() { "a surface" } else { &name },
                num_verts
            );
            return None;
        }
        if num_triangles.saturating_mul(3) >= SHADER_MAX_INDEXES as i32 {
            com_printf!(
                "^3WARNING: R_LoadMD3: {} has more than {} triangles on {} ({}).\n",
                mod_name,
                SHADER_MAX_INDEXES / 3 - 1,
                if name.is_empty() { "a surface" } else { &name },
                num_triangles
            );
            return None;
        }
        let (Ok(s_frames), Ok(num_shaders), Ok(num_verts), Ok(num_triangles)) = (
            usize::try_from(s_frames),
            usize::try_from(num_shaders),
            usize::try_from(num_verts),
            usize::try_from(num_triangles),
        ) else {
            return bad("surface count");
        };

        // strip off a trailing _1 or _2
        // this is a crutch for q3data being a mess
        let nb = name.as_bytes();
        if nb.len() > 2 && nb[nb.len() - 2] == b'_' {
            name.truncate(nb.len() - 2);
        }

        let lump = |ofs: i32, count: usize, size: usize| {
            offset(surf, ofs, end).filter(|&o| fits(o, count, size, end))
        };
        let Some(o_sh) = lump(ofs_shaders, num_shaders, MD3_SHADER_SIZE) else {
            return bad("shader lump");
        };
        let shaders = (0..num_shaders)
            .map(|j| Md3Shader {
                name: le_name(buf, o_sh + j * MD3_SHADER_SIZE, MAX_QPATH).unwrap(),
                shader_index: 0,
            })
            .collect();

        let Some(o_tri) = lump(ofs_triangles, num_triangles, MD3_TRIANGLE_SIZE) else {
            return bad("triangle lump");
        };
        let mut triangles = Vec::with_capacity(num_triangles);
        for j in 0..num_triangles {
            let o = o_tri + j * MD3_TRIANGLE_SIZE;
            let t = [
                le_i32(buf, o).unwrap(),
                le_i32(buf, o + 4).unwrap(),
                le_i32(buf, o + 8).unwrap(),
            ];
            if t.iter().any(|&v| v < 0 || v as usize >= num_verts) {
                return bad("triangle");
            }
            triangles.push(t);
        }

        let Some(o_st) = lump(ofs_st, num_verts, MD3_ST_SIZE) else {
            return bad("st lump");
        };
        let st = (0..num_verts)
            .map(|j| {
                let o = o_st + j * MD3_ST_SIZE;
                [le_f32(buf, o).unwrap(), le_f32(buf, o + 4).unwrap()]
            })
            .collect();

        let Some(num_xyz) = num_verts.checked_mul(s_frames) else {
            return bad("xyz lump");
        };
        let Some(o_xyz) = lump(ofs_xyz, num_xyz, MD3_XYZ_NORMAL_SIZE) else {
            return bad("xyz lump");
        };
        let xyz_normals = (0..num_xyz)
            .map(|j| {
                let o = o_xyz + j * MD3_XYZ_NORMAL_SIZE;
                Md3XyzNormal {
                    xyz: [
                        le_i16(buf, o).unwrap(),
                        le_i16(buf, o + 2).unwrap(),
                        le_i16(buf, o + 4).unwrap(),
                    ],
                    normal: le_i16(buf, o + 6).unwrap(),
                }
            })
            .collect();

        surfaces.push(Md3Surface {
            name,
            flags,
            num_frames: s_frames,
            num_verts,
            shaders,
            triangles,
            st,
            xyz_normals,
        });

        // find the next surface
        let Some(next) = offset(surf, ofs_end, end) else {
            return bad("surface end");
        };
        surf = next;
    }

    Some(Md3 {
        name: le_name(buf, 8, MAX_QPATH).unwrap(),
        flags: rd(72),
        num_skins: rd(88),
        frames,
        num_tags,
        tags,
        surfaces,
    })
}

/// The parsing half of `R_LoadMD4` (shaders not registered, `shader_index`
/// 0). `None` (after a warning) if the file is bad.
///
/// Like [`r_parse_md3`], every count and offset from the file is bounds
/// checked, triangle indexes must be vertexes of their surface and weight
/// bone indexes must be bones of the model (the 1.32 loader trusts them);
/// the surface size limits fail the load with a warning (ioq3 does the same
/// for MD3, and for MD4's successor MDR).
pub fn r_parse_md4(buf: &[u8], mod_name: &str) -> Option<Md4> {
    let bad = |what: &str| {
        com_printf!("^3WARNING: R_LoadMD4: {} has a bad {}\n", mod_name, what);
        None
    };
    let version = le_i32(buf, 4)?;
    if version != MD4_VERSION {
        com_printf!(
            "^3WARNING: R_LoadMD4: {} has wrong version ({} should be {})\n",
            mod_name,
            version,
            MD4_VERSION
        );
        return None;
    }
    if buf.len() < MD4_HEADER_SIZE {
        return bad("header");
    }
    let rd = |o: usize| le_i32(buf, o).unwrap_or(0);
    let Some(end) = usize::try_from(rd(96)).ok().filter(|&e| e <= buf.len()) else {
        return bad("size");
    };
    let buf = &buf[..end];
    let num_frames = rd(72);
    if num_frames < 1 {
        com_printf!("^3WARNING: R_LoadMD4: {} has no frames\n", mod_name);
        return None;
    }
    let num_frames = num_frames as usize;
    let Some(num_bones) = usize::try_from(rd(76)).ok().filter(|&n| n <= MD4_MAX_BONES) else {
        return bad("bone count");
    };
    let Ok(num_lods) = usize::try_from(rd(88)) else {
        return bad("lod count");
    };

    // the bone names aren't used by the renderer
    let bone_names = match usize::try_from(rd(80)) {
        Ok(o) if fits(o, num_bones, MAX_QPATH, end) => (0..num_bones)
            .map(|i| le_name(buf, o + i * MAX_QPATH, MAX_QPATH).unwrap())
            .collect(),
        _ => Vec::new(),
    };

    // the frames
    let frame_size = MD4_FRAME_SIZE + num_bones * MD4_BONE_SIZE;
    let Some(ofs_frames) = usize::try_from(rd(84))
        .ok()
        .filter(|&o| fits(o, num_frames, frame_size, end))
    else {
        return bad("frame lump");
    };
    let frames = (0..num_frames)
        .map(|i| {
            let o = ofs_frames + i * frame_size;
            Md4Frame {
                bounds: [le_vec3(buf, o).unwrap(), le_vec3(buf, o + 12).unwrap()],
                local_origin: le_vec3(buf, o + 24).unwrap(),
                radius: le_f32(buf, o + 36).unwrap(),
                bones: (0..num_bones)
                    .map(|b| {
                        let ob = o + MD4_FRAME_SIZE + b * MD4_BONE_SIZE;
                        Md4Bone {
                            matrix: std::array::from_fn(|r| {
                                std::array::from_fn(|c| le_f32(buf, ob + (r * 4 + c) * 4).unwrap())
                            }),
                        }
                    })
                    .collect(),
            }
        })
        .collect();

    // the LODs
    let Some(mut lod) = usize::try_from(rd(92)).ok() else {
        return bad("lod lump");
    };
    let mut lods = Vec::with_capacity(num_lods.min(16));
    for _ in 0..num_lods {
        if !fits(lod, 1, MD4_LOD_SIZE, end) {
            return bad("lod");
        }
        let num_surfaces = rd(lod);
        let Some(mut surf) = offset(lod, rd(lod + 4), end) else {
            return bad("lod surfaces");
        };
        let Some(num_surfaces) = usize::try_from(num_surfaces)
            .ok()
            .filter(|&n| n <= u16::MAX as usize + 1)
        else {
            return bad("surface count");
        };
        let mut surfaces = Vec::with_capacity(num_surfaces);
        for _ in 0..num_surfaces {
            if !fits(surf, 1, MD4_SURFACE_SIZE, end) {
                return bad("surface");
            }
            let srd = |o: usize| le_i32(buf, surf + o).unwrap();
            let name = strlwr(&le_name(buf, surf + 4, MAX_QPATH).unwrap());
            let shader = le_name(buf, surf + 68, MAX_QPATH).unwrap();
            let (num_verts, ofs_verts, num_triangles, ofs_triangles) =
                (srd(140), srd(144), srd(148), srd(152));
            let (num_bone_refs, ofs_bone_refs, ofs_end) = (srd(156), srd(160), srd(164));
            if num_verts >= SHADER_MAX_VERTEXES as i32 {
                com_printf!(
                    "^3WARNING: R_LoadMD4: {} has more than {} verts on a surface ({}).\n",
                    mod_name,
                    SHADER_MAX_VERTEXES - 1,
                    num_verts
                );
                return None;
            }
            if num_triangles.saturating_mul(3) >= SHADER_MAX_INDEXES as i32 {
                com_printf!(
                    "^3WARNING: R_LoadMD4: {} has more than {} triangles on a surface ({}).\n",
                    mod_name,
                    SHADER_MAX_INDEXES / 3 - 1,
                    num_triangles
                );
                return None;
            }
            let (Ok(num_verts), Ok(num_triangles)) =
                (usize::try_from(num_verts), usize::try_from(num_triangles))
            else {
                return bad("surface count");
            };

            let Some(o_tri) =
                offset(surf, ofs_triangles, end).filter(|&o| fits(o, num_triangles, 12, end))
            else {
                return bad("triangle lump");
            };
            let mut triangles = Vec::with_capacity(num_triangles);
            for j in 0..num_triangles {
                let o = o_tri + j * 12;
                let t = [
                    le_i32(buf, o).unwrap(),
                    le_i32(buf, o + 4).unwrap(),
                    le_i32(buf, o + 8).unwrap(),
                ];
                if t.iter().any(|&v| v < 0 || v as usize >= num_verts) {
                    return bad("triangle");
                }
                triangles.push(t);
            }

            let Some(mut v) = offset(surf, ofs_verts, end) else {
                return bad("vertex lump");
            };
            let mut verts = Vec::with_capacity(num_verts);
            for _ in 0..num_verts {
                if !fits(v, 1, MD4_VERTEX_SIZE, end) {
                    return bad("vertex");
                }
                let Some(num_weights) = le_usize(buf, v + 20) else {
                    return bad("vertex");
                };
                if !fits(v + MD4_VERTEX_SIZE, num_weights, MD4_WEIGHT_SIZE, end) {
                    return bad("vertex");
                }
                let mut weights = Vec::with_capacity(num_weights);
                for k in 0..num_weights {
                    let o = v + MD4_VERTEX_SIZE + k * MD4_WEIGHT_SIZE;
                    let w = Md4Weight {
                        bone_index: le_i32(buf, o).unwrap(),
                        bone_weight: le_f32(buf, o + 4).unwrap(),
                        offset: le_vec3(buf, o + 8).unwrap(),
                    };
                    if w.bone_index < 0 || w.bone_index as usize >= num_bones {
                        return bad("bone index");
                    }
                    weights.push(w);
                }
                verts.push(Md4Vertex {
                    normal: le_vec3(buf, v).unwrap(),
                    tex_coords: [le_f32(buf, v + 12).unwrap(), le_f32(buf, v + 16).unwrap()],
                    weights,
                });
                v += MD4_VERTEX_SIZE + num_weights * MD4_WEIGHT_SIZE;
            }

            let bone_references = match (
                usize::try_from(num_bone_refs),
                offset(surf, ofs_bone_refs, end),
            ) {
                (Ok(n), Some(o)) if fits(o, n, 4, end) => {
                    (0..n).map(|j| le_i32(buf, o + j * 4).unwrap()).collect()
                }
                _ => Vec::new(),
            };

            surfaces.push(Md4Surface {
                name,
                shader,
                shader_index: 0,
                verts,
                triangles,
                bone_references,
            });

            // find the next surface
            let Some(next) = offset(surf, ofs_end, end) else {
                return bad("surface end");
            };
            surf = next;
        }
        lods.push(Md4Lod { surfaces });

        // find the next LOD
        let Some(next) = offset(lod, rd(lod + 8), end) else {
            return bad("lod end");
        };
        lod = next;
    }

    Some(Md4 {
        name: le_name(buf, 8, MAX_QPATH).unwrap(),
        num_bones,
        bone_names,
        frames,
        lods,
    })
}

/// `R_GetTag`: the tag `tag_name` of `frame` (clamped to the last frame:
/// "it is possible to have a bad frame while changing models").
fn r_get_tag<'a>(md3: &'a Md3, frame: i32, tag_name: &str) -> Option<&'a Md3Tag> {
    let mut frame = frame;
    if frame >= md3.frames.len() as i32 {
        frame = md3.frames.len() as i32 - 1;
    }
    // negative frames would read before the tags in C
    let frame = frame.max(0) as usize;
    let start = frame * md3.num_tags;
    md3.tags
        .get(start..start + md3.num_tags)?
        .iter()
        .find(|t| t.name == tag_name)
}

impl TrRenderer {
    /// `R_ModelInit`: model 0 is the bad model.
    pub fn r_model_init(&mut self) {
        // leave a space for NULL model
        self.tr.models.clear();
        let m = self.r_alloc_model().expect("R_ModelInit");
        self.tr.models[m].data = ModelData::Bad;
    }

    /// `RE_RegisterModel`: loads `name` (.md3 with `_1`/`_2` lods, or
    /// .md4); returns the handle, 0 if not found.
    ///
    /// Lods missing between loaded ones (or after a failed one) repeat the
    /// next lower-detail loaded lod, so every slot below `num_lods` is
    /// valid (C leaves such slots NULL or half-loaded for broken model
    /// sets; identical for complete ones).
    pub fn re_register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        if name.is_empty() {
            com_printf!("RE_RegisterModel: NULL name\n");
            return Ok(0);
        }
        if name.len() >= MAX_QPATH {
            com_printf!("Model name exceeds MAX_QPATH\n");
            return Ok(0);
        }

        // search the currently loaded models
        for (h, m) in self.tr.models.iter().enumerate().skip(1) {
            if m.name == name {
                if matches!(m.data, ModelData::Bad) {
                    return Ok(0);
                }
                return Ok(h as i32);
            }
        }

        // allocate a new model_t
        let Some(mi) = self.r_alloc_model() else {
            com_printf!(
                "^3WARNING: RE_RegisterModel: R_AllocModel() failed for '{}'\n",
                name
            );
            return Ok(0);
        };

        // only set the name after the model has been successfully loaded
        self.tr.models[mi].name = name.to_string();

        // make sure the render thread is stopped
        self.r_sync_render_thread(com)?;

        self.tr.models[mi].num_lods = 0;

        // our extension (stage 4): a glTF model, one lod
        if crate::tr_model_gltf::is_gltf(name) {
            let md3 = match com.fs.read_file(name) {
                Some(buf) => self.r_load_gltf(com, &buf, name)?,
                None => {
                    com_dprintf!("^3WARNING: RE_RegisterModel: couldn't load {}\n", name);
                    None
                }
            };
            let m = &mut self.tr.models[mi];
            return Ok(match md3 {
                Some(md3) => {
                    m.num_lods = 1;
                    m.data = ModelData::Mesh(vec![Rc::new(md3)]);
                    mi as i32
                }
                None => {
                    m.data = ModelData::Bad;
                    0
                }
            });
        }

        // load the files
        let mut md3s: [Option<Rc<Md3>>; MD3_MAX_LODS] = Default::default();
        let mut num_loaded = 0;
        let mut failed = false;
        for lod in (0..MD3_MAX_LODS).rev() {
            let filename = if lod != 0 {
                let base = match name.rfind('.') {
                    Some(p) => &name[..p],
                    None => name,
                };
                format!("{}_{}.md3", base, lod)
            } else {
                name.to_string()
            };

            let Some(buf) = com.fs.read_file(&filename) else {
                continue;
            };

            let ident = le_i32(&buf, 0).unwrap_or(0);
            let loaded = if ident == MD4_IDENT {
                self.r_load_md4(com, mi, &buf, name)?
            } else {
                if ident != MD3_IDENT {
                    com_printf!("^3WARNING: RE_RegisterModel: unknown fileid for {}\n", name);
                    failed = true;
                    break;
                }
                match self.r_load_md3(com, mi, &buf, name)? {
                    Some(md3) => {
                        md3s[lod] = Some(Rc::new(md3));
                        true
                    }
                    None => false,
                }
            };

            if !loaded {
                if lod == 0 {
                    failed = true;
                }
                break;
            }
            self.tr.models[mi].num_lods += 1;
            num_loaded += 1;
        }

        if !failed && num_loaded > 0 {
            if let ModelData::Md4(_) = self.tr.models[mi].data {
                return Ok(mi as i32);
            }
            // duplicate into higher lod spots that weren't
            // loaded, in case the user changes r_lodbias on the fly
            let top = (0..MD3_MAX_LODS)
                .rev()
                .find(|&l| md3s[l].is_some())
                .unwrap();
            let mut lods = Vec::with_capacity(top + 1);
            let mut next: Option<Rc<Md3>> = None;
            for l in (0..=top).rev() {
                if let Some(m) = &md3s[l] {
                    next = Some(m.clone());
                }
                lods.push(next.clone().unwrap());
            }
            lods.reverse();
            let m = &mut self.tr.models[mi];
            m.num_lods = lods.len();
            m.data = ModelData::Mesh(lods);
            return Ok(mi as i32);
        }
        if !failed {
            com_dprintf!("^3WARNING: RE_RegisterModel: couldn't load {}\n", name);
        }

        // we still keep the model_t around, so if the model name is asked for
        // again, we won't bother scanning the filesystem
        self.tr.models[mi].data = ModelData::Bad;
        Ok(0)
    }

    /// `R_LoadMD3`: parses the file ([`r_parse_md3`]) and registers the
    /// surface shaders (`R_FindShader(name, LIGHTMAP_NONE, qtrue)`, index 0
    /// for a default shader). Adds the file size to the model's
    /// `data_size`. `None` if the file is bad.
    fn r_load_md3(
        &mut self,
        com: &mut Common,
        model: ModelIndex,
        buf: &[u8],
        mod_name: &str,
    ) -> Q3Result<Option<Md3>> {
        let Some(mut md3) = r_parse_md3(buf, mod_name) else {
            return Ok(None);
        };
        self.tr.models[model].data_size += le_i32(buf, 104).unwrap_or(0);
        // r_smoothModels (our extension): rounder models
        if self.cvars.r_smooth_models.integer() != 0 {
            crate::tr_model_smooth::smooth_md3(&mut md3);
        }

        // register the shaders
        for surf in &mut md3.surfaces {
            for sh in &mut surf.shaders {
                let s = self.r_find_shader(com, &sh.name, LIGHTMAP_NONE, true)?;
                sh.shader_index = if self.tr.shaders[s].default_shader {
                    0
                } else {
                    s
                };
            }
        }
        Ok(Some(md3))
    }

    /// `R_LoadMD4`: parses the file ([`r_parse_md4`]), registers the
    /// surface shaders and stores it in `model`. False if the file is bad.
    fn r_load_md4(
        &mut self,
        com: &mut Common,
        model: ModelIndex,
        buf: &[u8],
        mod_name: &str,
    ) -> Q3Result<bool> {
        let Some(mut md4) = r_parse_md4(buf, mod_name) else {
            return Ok(false);
        };
        self.tr.models[model].data_size += le_i32(buf, 96).unwrap_or(0);

        // register the shaders
        for lod in &mut md4.lods {
            for surf in &mut lod.surfaces {
                let s = self.r_find_shader(com, &surf.shader, LIGHTMAP_NONE, true)?;
                surf.shader_index = if self.tr.shaders[s].default_shader {
                    0
                } else {
                    s
                };
            }
        }
        self.tr.models[model].data = ModelData::Md4(Rc::new(md4));
        Ok(true)
    }

    /// `R_AllocModel`: a new empty model; `None` if there are
    /// `MAX_MOD_KNOWN` already. Brush models are allocated by tr_bsp.
    pub fn r_alloc_model(&mut self) -> Option<ModelIndex> {
        if self.tr.models.len() >= MAX_MOD_KNOWN {
            return None;
        }
        let index = self.tr.models.len();
        self.tr.models.push(Model {
            index,
            ..Default::default()
        });
        Some(index)
    }

    /// `R_GetModelByHandle`: out of range handles give model 0.
    pub fn r_get_model_by_handle(&self, h_model: i32) -> &Model {
        // out of range gets the default model
        if h_model < 1 || h_model as usize >= self.tr.models.len() {
            return &self.tr.models[0];
        }
        &self.tr.models[h_model as usize]
    }

    /// `R_LerpTag`: the interpolated tag `tag_name` of an MD3; `None` if
    /// not found.
    pub fn r_lerp_tag(
        &self,
        handle: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
    ) -> Option<Orientation> {
        let model = self.r_get_model_by_handle(handle);
        let ModelData::Mesh(lods) = &model.data else {
            return None;
        };
        let md3 = lods.first()?;
        let start = r_get_tag(md3, start_frame, tag_name)?;
        let end = r_get_tag(md3, end_frame, tag_name)?;

        let front_lerp = frac;
        let back_lerp = 1.0f32 - frac;
        let mut tag = Orientation::default();
        for i in 0..3 {
            tag.origin[i] = render_mul_add(start.origin[i], back_lerp, end.origin[i] * front_lerp);
            for a in 0..3 {
                tag.axis[a][i] = render_mul_add(start.axis[a][i], back_lerp, end.axis[a][i] * front_lerp);
            }
        }
        for a in &mut tag.axis {
            let length = render_dot(*a, *a).sqrt();
            if length != 0.0 {
                *a *= 1.0 / length;
            }
        }
        Some(tag)
    }

    /// `R_ModelBounds`: `(mins, maxs)` (frame 0 for MD3).
    pub fn r_model_bounds(&self, handle: i32) -> (Vec3, Vec3) {
        let model = self.r_get_model_by_handle(handle);
        match &model.data {
            ModelData::Brush(b) => match self.tr.world.as_deref().and_then(|w| w.bmodels.get(*b)) {
                Some(bm) => (bm.bounds[0], bm.bounds[1]),
                None => (Vec3::ZERO, Vec3::ZERO),
            },
            ModelData::Mesh(lods) => match lods.first().and_then(|m| m.frames.first()) {
                Some(f) => (f.bounds[0], f.bounds[1]),
                None => (Vec3::ZERO, Vec3::ZERO),
            },
            _ => (Vec3::ZERO, Vec3::ZERO),
        }
    }

    /// `R_Modellist_f` (`modellist`).
    pub fn r_modellist_f(&self) {
        let mut total = 0;
        for m in self.tr.models.iter().skip(1) {
            let mut lods = 1;
            if let ModelData::Mesh(md3) = &m.data {
                for j in 1..md3.len() {
                    if !Rc::ptr_eq(&md3[j], &md3[j - 1]) {
                        lods += 1;
                    }
                }
            }
            com_printf!("{:8} : ({}) {}\n", m.data_size, lods, m.name);
            total += m.data_size;
        }
        com_printf!("{:8} : Total models\n", total);
    }

    /// `RE_BeginRegistration`: `R_Init`, then returns `glConfig`; clears
    /// the scene and flares and resets `tr.view_cluster`.
    pub fn re_begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig> {
        self.r_init(com)?;

        let gl_config = self.gl_config;

        self.r_sync_render_thread(com)?;

        self.tr.view_cluster = -1; // force markleafs to regenerate
        self.r_clear_flares();
        self.re_clear_scene();

        self.tr.registered = true;

        // NOTE: this sucks, for some reason the first stretch pic is never drawn
        // without this we'd see a white flash on a level load because the very
        // first time the level shot would not be drawn
        self.re_stretch_pic(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0);
        Ok(gl_config)
    }
}

/// Helpers for the group E tests: a renderer without a window and the
/// retail file system.
#[cfg(test)]
pub(crate) mod test_util {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    use q3_common::common::Common;
    use q3_common::cvar::Cvars;
    use q3_common::fs::{FileSystem, FsConfig};

    use crate::glimp::{ContextInfo, GlWindow, VideoMode};
    use crate::{FUNCTABLE_SIZE, Shader, TrRenderer};

    /// A window that never creates a context (CPU-side tests only).
    pub struct NoWindow;

    impl GlWindow for NoWindow {
        fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (640, 480)
        }
        fn get_proc_address(&self, _name: &str) -> *const c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    /// A renderer with model 0, a default shader 0, the sine table and
    /// a 640x480 view looking down +X from the origin.
    pub fn renderer() -> TrRenderer {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.r_model_init();
        r.tr.shaders.push(Shader {
            name: "<default>".into(),
            default_shader: true,
            ..Default::default()
        });
        for (i, s) in r.tr.sin_table.iter_mut().enumerate() {
            *s = (i as f64 * 2.0 * std::f64::consts::PI / FUNCTABLE_SIZE as f64).sin() as f32;
        }
        r.back_end.view_parms.ori.axis = q3_shared::math::AXIS_DEFAULT;
        r
    }

    /// `build/` of the C tree (holding `baseq3/pak*.pk3`), if present.
    pub fn retail_base() -> Option<PathBuf> {
        let build = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
        build.join("baseq3/pak0.pk3").is_file().then_some(build)
    }

    /// The retail file system, `None` without the test data.
    pub fn retail_common() -> Option<Common> {
        let base = retail_base()?;
        let mut cvars = Cvars::new();
        let path = base.to_string_lossy().into_owned();
        let cfg = FsConfig {
            base_path: path.clone(),
            home_path: path,
        };
        let fs = FileSystem::new(&mut cvars, &cfg).ok()?;
        Some(Common::new(cvars, fs))
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::*;
    use super::*;

    /// Reads `name` from the retail paks and parses it.
    fn load(com: &mut Common, name: &str) -> Md3 {
        let buf = com
            .fs
            .read_file(name)
            .unwrap_or_else(|| panic!("{name} missing"));
        r_parse_md3(&buf, name).unwrap_or_else(|| panic!("{name} didn't parse"))
    }

    /// Puts `lods` into the renderer as a mesh model; returns its handle.
    fn add_mesh(r: &mut TrRenderer, name: &str, lods: Vec<Md3>) -> i32 {
        let m = r.r_alloc_model().unwrap();
        let model = &mut r.tr.models[m];
        model.name = name.into();
        model.num_lods = lods.len();
        model.data = ModelData::Mesh(lods.into_iter().map(Rc::new).collect());
        m as i32
    }

    #[test]
    fn sarge_models() {
        let Some(mut com) = retail_common() else {
            return;
        };

        let upper = load(&mut com, "models/players/sarge/upper.md3");
        assert_eq!(upper.frames.len(), 153);
        let tags: Vec<&str> = upper.tags[..upper.num_tags]
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(tags, ["tag_head", "tag_weapon", "tag_torso"]);
        assert_eq!(upper.tags.len(), upper.num_tags * upper.frames.len());
        for s in &upper.surfaces {
            assert_eq!(s.num_frames, upper.frames.len());
            assert_eq!(s.xyz_normals.len(), s.num_verts * s.num_frames);
            assert_eq!(s.st.len(), s.num_verts);
            assert!(!s.shaders.is_empty());
            assert_eq!(s.name, s.name.to_ascii_lowercase());
        }
        assert!(upper.surfaces.iter().any(|s| s.name == "u_torso"));

        let lower = load(&mut com, "models/players/sarge/lower.md3");
        assert_eq!(lower.tags[..lower.num_tags][0].name, "tag_torso");
        assert!(lower.frames.len() > 150);

        let head = load(&mut com, "models/players/sarge/head.md3");
        assert_eq!(head.frames.len(), 1);
        assert!(head.surfaces.iter().any(|s| s.name == "h_head"));

        // the lower lods have fewer vertexes, same frames and tags
        let upper2 = load(&mut com, "models/players/sarge/upper_2.md3");
        assert_eq!(upper2.frames.len(), upper.frames.len());
        assert_eq!(upper2.num_tags, upper.num_tags);
        let verts = |m: &Md3| m.surfaces.iter().map(|s| s.num_verts).sum::<usize>();
        assert!(verts(&upper2) < verts(&upper));
        // `_1` / `_2` surface name suffixes are stripped
        for (a, b) in upper.surfaces.iter().zip(&upper2.surfaces) {
            assert_eq!(a.name, b.name);
        }

        let rail = load(&mut com, "models/weapons2/railgun/railgun.md3");
        assert_eq!(rail.frames.len(), 1);
        assert!(rail.tags.iter().any(|t| t.name == "tag_flash"));
        for s in &rail.surfaces {
            for t in &s.triangles {
                assert!(t.iter().all(|&v| (v as usize) < s.num_verts));
            }
        }

        // a truncated file is rejected, not a panic
        let buf = com
            .fs
            .read_file("models/weapons2/railgun/railgun.md3")
            .unwrap();
        assert!(r_parse_md3(&buf[..buf.len() / 2], "half").is_none());
        assert!(r_parse_md3(&buf[..50], "header").is_none());
    }

    #[test]
    fn lerp_tag_and_bounds() {
        let Some(mut com) = retail_common() else {
            return;
        };
        let mut r = renderer();
        let lower = load(&mut com, "models/players/sarge/lower.md3");
        let f0 = lower.frames[0].bounds;
        let t = |m: &Md3, f: usize| m.tags[f * m.num_tags].clone();
        let (t0, t1) = (t(&lower, 0), t(&lower, 1));
        let h = add_mesh(&mut r, "models/players/sarge/lower.md3", vec![lower]);

        // exact frames
        let o = r.r_lerp_tag(h, 0, 1, 0.0, "tag_torso").unwrap();
        assert_eq!(o.origin, t0.origin);
        let o = r.r_lerp_tag(h, 0, 1, 1.0, "tag_torso").unwrap();
        assert_eq!(o.origin, t1.origin);
        // halfway: lerped origin, normalized axes
        let o = r.r_lerp_tag(h, 0, 1, 0.5, "tag_torso").unwrap();
        for k in 0..3 {
            let want = t0.origin[k] * 0.5 + t1.origin[k] * 0.5;
            assert!((o.origin[k] - want).abs() < 1e-4);
        }
        for a in &o.axis {
            assert!((a.length() - 1.0).abs() < 1e-5);
        }
        // a frame past the end is clamped to the last one
        assert!(r.r_lerp_tag(h, 100_000, 0, 0.0, "tag_torso").is_some());
        assert!(r.r_lerp_tag(h, 0, 0, 0.0, "tag_nothere").is_none());
        assert!(r.r_lerp_tag(0, 0, 0, 0.0, "tag_torso").is_none());

        assert_eq!(r.r_model_bounds(h), (f0[0], f0[1]));
        assert_eq!(r.r_model_bounds(999), (Vec3::ZERO, Vec3::ZERO));
        assert_eq!(r.r_get_model_by_handle(-1).index, 0);
    }

    #[test]
    fn alloc_limit() {
        let mut r = renderer();
        assert_eq!(r.tr.models.len(), 1);
        while r.r_alloc_model().is_some() {}
        assert_eq!(r.tr.models.len(), MAX_MOD_KNOWN);
        assert_eq!(r.tr.models[MAX_MOD_KNOWN - 1].index, MAX_MOD_KNOWN - 1);
    }
}
