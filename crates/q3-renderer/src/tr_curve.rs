//! Patch tessellation into grids, with LOD error tables. Port of
//! `tr_curve.c`. Group B. Pure functions (the C ones only read
//! `r_subdivisions`, passed in here).

use q3_shared::math::Vec3;

use crate::{DrawVert, SrfGridMesh};

/// `R_SubdividePatchToGrid`: tessellates a `width * height` control point
/// patch (row-major `points`) into a grid mesh, subdividing until the error
/// is below `subdivisions` (`r_subdivisions->value`).
pub fn r_subdivide_patch_to_grid(
    width: usize,
    height: usize,
    points: &[DrawVert],
    subdivisions: f32,
) -> SrfGridMesh {
    let _ = (width, height, points, subdivisions);
    todo!("R_SubdividePatchToGrid")
}

/// `R_GridInsertColumn`: a copy of `grid` with a column inserted after
/// `column` (for patch stitching); `None` if the grid would get too big.
pub fn r_grid_insert_column(
    grid: &SrfGridMesh,
    column: usize,
    row: usize,
    point: Vec3,
    loderror: f32,
) -> Option<SrfGridMesh> {
    let _ = (grid, column, row, point, loderror);
    todo!("R_GridInsertColumn")
}

/// `R_GridInsertRow`: as [`r_grid_insert_column`] for a row.
pub fn r_grid_insert_row(
    grid: &SrfGridMesh,
    row: usize,
    column: usize,
    point: Vec3,
    loderror: f32,
) -> Option<SrfGridMesh> {
    let _ = (grid, row, column, point, loderror);
    todo!("R_GridInsertRow")
}

// `R_FreeSurfaceGridMesh`: dropping the `SrfGridMesh`.
