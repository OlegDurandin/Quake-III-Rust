//! The sky of the wgpu back end: `RB_StageIteratorSky` (tr_sky.c) for
//! the [`WgpuTessSink`].
//!
//! The front end's CPU half is shared with the GL renderer (tr_sky.rs):
//! the sky polygons of the batch are clipped onto the box sides
//! ([`SkyModState::clip_sky_polygons`](q3_renderer::tr_sky::SkyModState::clip_sky_polygons)),
//! the outer box comes as triangle strips from
//! [`SkyModState::sky_box`](q3_renderer::tr_sky::SkyModState::sky_box),
//! and the cloud layers are built into `tess` by `r_build_cloud_data` for
//! the generic stage iterator. Both are drawn at depth range 1..1 (behind
//! everything; 0..0 with `r_showsky`). There is no inner box in 1.32 (the
//! C function has only the comment).

use q3_common::error::Q3Result;
use q3_renderer::{CullType, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, TrRenderer};

use crate::WgpuTessSink;
use crate::frame::Frame;
use crate::pipelines::{StageVertex, TexEnv};
use crate::stage::{bind_opt, key};

/// `glTranslatef( x, y, z )` on the column-major modelview `m`.
pub fn translate(m: &[f32; 16], v: [f32; 3]) -> [f32; 16] {
    let mut r = *m;
    for row in 0..4 {
        r[12 + row] = m[row] * v[0] + m[4 + row] * v[1] + m[8 + row] * v[2] + m[12 + row];
    }
    r
}

/// The indexes of a `GL_TRIANGLE_STRIP` of `n` vertexes from `first` as a
/// triangle list, with GL's winding (odd triangles swap their first two
/// vertexes, so all keep the orientation of the first).
pub fn strip_indexes(first: u32, n: usize, out: &mut Vec<u32>) {
    for k in 0..n.saturating_sub(2) as u32 {
        let v = first + k;
        if k % 2 == 0 {
            out.extend_from_slice(&[v, v + 1, v + 2]);
        } else {
            out.extend_from_slice(&[v + 1, v, v + 2]);
        }
    }
}

impl WgpuTessSink {
    /// `RB_StageIteratorSky`: the outer box, the cloud layers
    /// (`R_BuildCloudData`) and the generic stages over them; nothing with
    /// `r_fastsky` (`RB_BeginDrawingView` cleared the view to black).
    ///
    /// ioq3 fix: the box is drawn front-sided (C leaves whatever culling
    /// the previous shader set), as in tr_sky.rs.
    pub(crate) fn stage_iterator_sky(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        if tr.cvars.r_fastsky.integer() != 0 {
            return Ok(());
        }

        // go through all the polygons and project them onto
        // the sky box to see which blocks on each side need
        // to be drawn
        let ni = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
        let nv = tr.tess.num_vertexes.min(SHADER_MAX_VERTEXES);
        let view_origin = tr.back_end.view_parms.ori.origin;
        tr.sky.clip_sky_polygons(&tr.tess.xyz[..nv], &tr.tess.indexes[..ni], view_origin)?;

        // r_showsky will let all the sky blocks be drawn in
        // front of everything to allow developers to see how
        // much sky is getting sucked in
        let viewport = frame.viewport_value();
        if tr.cvars.r_showsky.integer() != 0 {
            frame.set_depth_range(0.0, 0.0);
        } else {
            frame.set_depth_range(1.0, 1.0);
        }

        // draw the outer skybox
        let outerbox = tr.tr.shaders[tr.tess.shader].sky.outerbox;
        if let Some(o) = outerbox[0]
            && o != tr.tr.default_image
        {
            // glColor3f( tr.identityLight ), GL_State( 0 ), the modelview
            // translated to the view origin
            let il = (tr.tr.identity_light * 255.0).round().clamp(0.0, 255.0) as u8;
            let color = [il, il, il, 255];
            let k = key(tr, frame, 0, CullType::FrontSided, false, TexEnv::None);
            let uniforms = frame.uniforms_value();
            frame.set_modelview(translate(&uniforms.modelview, view_origin.0));

            let z_far = tr.back_end.view_parms.z_far;
            let mut indexes = Vec::new();
            for side in tr.sky.sky_box(z_far) {
                // DrawSkySide
                let t0 = bind_opt(tr, frame, outerbox[side.image]);
                indexes.clear();
                let mut n = 0;
                for strip in &side.strips {
                    strip_indexes(n, strip.len(), &mut indexes);
                    n += strip.len() as u32;
                }
                let verts = side.strips.iter().flatten().map(|v| StageVertex { position: v.xyz, tc0: v.st, tc1: v.st, color });
                let base = frame.push_vertices(verts);
                let indices = frame.push_indices(&indexes);
                frame.draw(k, t0, None, indices, base);
            }

            frame.set_uniforms(uniforms);
        }

        // generate the vertexes for all the clouds, which will be drawn
        // by the generic shader routine
        tr.r_build_cloud_data()?;
        frame.batch_indices = None;

        self.stage_iterator_generic(tr, frame)?;

        // draw the inner skybox

        // back to normal depth range
        frame.set_depth_range(viewport.min_depth, viewport.max_depth);

        // note that sky was drawn so we will draw a sun later
        tr.back_end.sky_rendered_this_view = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_keep_their_winding() {
        let mut out = Vec::new();
        strip_indexes(10, 5, &mut out);
        assert_eq!(out, [10, 11, 12, 12, 11, 13, 12, 13, 14]);
        out.clear();
        strip_indexes(0, 2, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn translation() {
        // the world matrix of a view at the origin looking down +x
        let flip = q3_renderer::tr_backend::S_FLIP_MATRIX;
        let m = translate(&flip, [1.0, 2.0, 3.0]);
        // the origin of the box lands where (1, 2, 3) does
        let p = |m: &[f32; 16], v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r]) };
        assert_eq!(p(&m, [0.0; 3]), p(&flip, [1.0, 2.0, 3.0]));
        assert_eq!(p(&m, [1.0, 0.0, 0.0]), p(&flip, [2.0, 2.0, 3.0]));
    }
}
