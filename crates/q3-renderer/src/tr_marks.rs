//! Mark (decal) fragments: projects a polygon onto world surfaces. Port of
//! `tr_marks.c`. Group B.

use q3_client::refapi::MarkFragment;
use q3_shared::math::Vec3;

use crate::TrRenderer;

impl TrRenderer {
    /// `R_MarkFragments`: clips the polygon `points` projected along
    /// `projection` against the world; fills `point_buffer` and
    /// `fragment_buffer` (their lengths are `maxPoints` / `maxFragments`)
    /// and returns the number of fragments.
    pub fn r_mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32 {
        let _ = (points, projection, point_buffer, fragment_buffer);
        todo!("R_MarkFragments")
    }
}
