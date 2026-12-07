//! MD4 skeletal models. Port of `tr_animation.c`. Group E.
//!
//! All bones should be an identity orientation to display the mesh exactly
//! as it is specified. For all other frames, the bones represent the
//! transformation from the orientation of the bone in the base frame to the
//! orientation in this frame.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::qfiles::Md4Bone;
use crate::{ModelData, ModelIndex, SurfaceRef, TrRenderer};

/// `DotProduct( bone->matrix[r], v )` (the first three columns).
#[inline]
fn row_dot(row: &[f32; 4], v: Vec3) -> f32 {
    row[0] * v[0] + row[1] * v[1] + row[2] * v[2]
}

impl TrRenderer {
    /// `R_AddAnimSurfaces`: the lod 0 surfaces of scene entity `ent`'s MD4
    /// model.
    pub fn r_add_anim_surfaces(&mut self, ent: usize) {
        let _ = ent;
        let Some(model) = self.tr.current_model else {
            return;
        };
        let ModelData::Md4(md4) = &self.tr.models[model].data else {
            return;
        };
        let md4 = md4.clone();
        // C reads lod 0 even if the file has none
        let Some(lod) = md4.lods.first() else {
            return;
        };
        for (i, surface) in lod.surfaces.iter().enumerate() {
            let shader = self.r_get_shader_by_handle(surface.shader_index as i32);
            let sref = SurfaceRef::Md4 {
                model: model as u16,
                surface: i as u16,
            };
            self.r_add_draw_surf(sref, shader, 0 /*fogNum*/, 0);
        }
    }

    /// `RB_SurfaceAnim`: tessellates MD4 surface `surface` (lod 0) of
    /// `model` for `backEnd.currentEntity`.
    ///
    /// ioq3 fix (`RB_MDRSurfaceAnim`): the triangle indexes are offset by
    /// the first vertex of the surface in `tess` (1.32 adds the first
    /// *index*, which only works for the first surface of a batch). The
    /// entity's frames are clamped to the model's (C doesn't check them).
    pub fn rb_surface_anim(&mut self, model: ModelIndex, surface: usize) -> Q3Result<()> {
        let ModelData::Md4(header) = &self.tr.models[model].data else {
            return Ok(());
        };
        let header = header.clone();
        let Some(surface) = header.lods.first().and_then(|l| l.surfaces.get(surface)) else {
            return Ok(());
        };
        let e = self.entity(self.back_end.current_entity).e;

        let (backlerp, frontlerp) = if e.oldframe == e.frame {
            (0.0f32, 1.0f32)
        } else {
            (e.backlerp, 1.0f32 - e.backlerp)
        };

        let last = header.frames.len() as i32 - 1;
        let frame = &header.frames[e.frame.clamp(0, last) as usize];
        let old_frame = &header.frames[e.oldframe.clamp(0, last) as usize];

        self.rb_check_overflow(surface.verts.len(), surface.triangles.len() * 3)?;

        let tess = &mut *self.tess;
        let base_index = tess.num_indexes;
        let base_vertex = tess.num_vertexes;
        for (j, t) in surface.triangles.iter().enumerate() {
            for k in 0..3 {
                tess.indexes[base_index + j * 3 + k] = (base_vertex as i32 + t[k]) as u32;
            }
        }
        tess.num_indexes += surface.triangles.len() * 3;

        // lerp all the needed bones
        let lerped: Vec<Md4Bone>;
        let bones: &[Md4Bone] = if backlerp == 0.0 {
            // no lerping needed
            &frame.bones
        } else {
            lerped = frame
                .bones
                .iter()
                .zip(&old_frame.bones)
                .map(|(b, ob)| Md4Bone {
                    matrix: std::array::from_fn(|r| {
                        std::array::from_fn(|c| {
                            frontlerp * b.matrix[r][c] + backlerp * ob.matrix[r][c]
                        })
                    }),
                })
                .collect();
            &lerped
        };

        // deform the vertexes by the lerped bones
        for (j, v) in surface.verts.iter().enumerate() {
            let mut temp_vert = Vec3::ZERO;
            let mut temp_normal = Vec3::ZERO;
            for w in &v.weights {
                let bone = &bones[w.bone_index as usize];
                for r in 0..3 {
                    temp_vert[r] +=
                        w.bone_weight * (row_dot(&bone.matrix[r], w.offset) + bone.matrix[r][3]);
                    temp_normal[r] += w.bone_weight * row_dot(&bone.matrix[r], v.normal);
                }
            }

            let n = base_vertex + j;
            tess.xyz[n][..3].copy_from_slice(&temp_vert.0);
            tess.normal[n][..3].copy_from_slice(&temp_normal.0);
            tess.tex_coords[n][0] = v.tex_coords;
        }

        tess.num_vertexes += surface.verts.len();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::EntityRef;
    use crate::qfiles::MD4_IDENT;
    use crate::tr_model::r_parse_md4;
    use crate::tr_model::test_util::renderer;

    fn i32s(out: &mut Vec<u8>, v: &[i32]) {
        v.iter()
            .for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
    }
    fn f32s(out: &mut Vec<u8>, v: &[f32]) {
        v.iter()
            .for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
    }
    fn name(out: &mut Vec<u8>, s: &str) {
        let mut b = [0u8; 64];
        b[..s.len()].copy_from_slice(s.as_bytes());
        out.extend_from_slice(&b);
    }

    /// An MD4 with two frames of one bone (frame 1 translates by +8 x),
    /// one lod with one triangle surface.
    fn md4_file() -> Vec<u8> {
        let mut b = Vec::new();
        // header (100 bytes): frames at 100, lods after the frames
        let frame_size = 40 + 48;
        let ofs_lods = 100 + 2 * frame_size;
        i32s(&mut b, &[MD4_IDENT, 1]);
        name(&mut b, "test.md4");
        i32s(&mut b, &[2, 1, 0, 100, 1, ofs_lods as i32, 0]);
        for dx in [0.0, 8.0] {
            f32s(
                &mut b,
                &[-1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0],
            );
            f32s(
                &mut b,
                &[1.0, 0.0, 0.0, dx, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            );
        }
        // lod: surfaces right after it
        i32s(&mut b, &[1, 12, 0]);
        let surf = b.len();
        let verts_ofs = 168;
        let vert_size = 24 + 20;
        let tri_ofs = verts_ofs + 3 * vert_size;
        let end = tri_ofs + 12;
        i32s(&mut b, &[MD4_IDENT]);
        name(&mut b, "Body");
        name(&mut b, "textures/test");
        i32s(
            &mut b,
            &[0, -(surf as i32), 3, verts_ofs, 1, tri_ofs, 0, 0, end],
        );
        for (k, p) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .iter()
            .enumerate()
        {
            f32s(&mut b, &[0.0, 0.0, 1.0, k as f32, 0.5]);
            i32s(&mut b, &[1, 0]);
            f32s(&mut b, &[1.0, p[0], p[1], p[2]]);
        }
        i32s(&mut b, &[0, 1, 2]);
        let total = b.len() as i32;
        b[96..100].copy_from_slice(&total.to_le_bytes());
        let lod_end = (total - ofs_lods as i32).to_le_bytes();
        b[ofs_lods + 8..ofs_lods + 12].copy_from_slice(&lod_end);
        b
    }

    #[test]
    fn md4_parse_and_tessellate() {
        let buf = md4_file();
        let md4 = r_parse_md4(&buf, "test.md4").unwrap();
        assert_eq!((md4.frames.len(), md4.num_bones, md4.lods.len()), (2, 1, 1));
        let s = &md4.lods[0].surfaces[0];
        assert_eq!(
            (s.name.as_str(), s.shader.as_str()),
            ("body", "textures/test")
        );
        assert_eq!(s.verts.len(), 3);
        assert_eq!(s.triangles, vec![[0, 1, 2]]);
        assert!(r_parse_md4(&buf[..buf.len() - 4], "short").is_none());

        let mut r = renderer();
        let m = r.r_alloc_model().unwrap();
        r.tr.models[m].data = ModelData::Md4(Rc::new(md4));
        r.back_end.current_entity = EntityRef::Scene(0);
        r.tess.num_vertexes = 5;
        r.tess.num_indexes = 3;
        {
            let e = &mut r.back_end_data.entities[0].e;
            e.frame = 1;
            e.oldframe = 0;
            e.backlerp = 0.5;
        }
        r.rb_surface(SurfaceRef::Md4 {
            model: m as u16,
            surface: 0,
        })
        .unwrap();
        assert_eq!((r.tess.num_vertexes, r.tess.num_indexes), (8, 6));
        // ioq3 fix: indexes are offset by the first vertex
        assert_eq!(&r.tess.indexes[3..6], &[5, 6, 7]);
        // halfway between dx 0 and 8
        assert_eq!(&r.tess.xyz[5][..3], &[5.0, 0.0, 0.0]);
        assert_eq!(&r.tess.xyz[7][..3], &[4.0, 0.0, 1.0]);
        assert_eq!(&r.tess.normal[6][..3], &[0.0, 0.0, 1.0]);
        assert_eq!(r.tess.tex_coords[7][0], [2.0, 0.5]);
    }
}
