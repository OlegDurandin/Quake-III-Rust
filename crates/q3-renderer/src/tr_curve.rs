//! Patch tessellation into grids, with LOD error tables. Port of
//! `tr_curve.c`. Group B. Pure functions (the C ones only read
//! `r_subdivisions`, passed in here).
//!
//! A raw grid of control points from the map becomes a [`SrfGridMesh`]:
//! the LOD scheme is direction independent, based only on the subdivided
//! distance from the true curve.

use q3_shared::math::{Vec3, add_point_to_bounds, clear_bounds};

use crate::{DrawVert, MAX_GRID_SIZE, SrfGridMesh};

/// Side of the working control point array. One more than
/// `MAX_GRID_SIZE` so that malformed (even sized) patches, for which C
/// reads one row/column past the grid in `PutPointsOnCurve`, read a zero
/// vertex instead of going out of bounds.
const CTRL_SIZE: usize = MAX_GRID_SIZE + 1;

/// `drawVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE]` (indexed `[row][col]`).
type Ctrl = Vec<[DrawVert; CTRL_SIZE]>;

/// `float errorTable[2][MAX_GRID_SIZE]`.
type ErrorTable = [[f32; MAX_GRID_SIZE]; 2];

fn new_ctrl() -> Ctrl {
    vec![[DrawVert::default(); CTRL_SIZE]; CTRL_SIZE]
}

/// `LerpDrawVert`: the midpoint of two vertexes.
fn lerp_draw_vert(a: &DrawVert, b: &DrawVert) -> DrawVert {
    let mut out = DrawVert::default();
    for i in 0..3 {
        out.xyz[i] = 0.5f32 * (a.xyz[i] + b.xyz[i]);
    }
    for i in 0..2 {
        out.st[i] = 0.5f32 * (a.st[i] + b.st[i]);
        out.lightmap[i] = 0.5f32 * (a.lightmap[i] + b.lightmap[i]);
    }
    for i in 0..4 {
        out.color[i] = ((a.color[i] as i32 + b.color[i] as i32) >> 1) as u8;
    }
    // C leaves the normal of `out` untouched (it is recomputed later by
    // MakeMeshNormals); the callers' temporaries start zeroed.
    out
}

/// `Transpose`: swaps rows and columns of the `width x height` grid.
fn transpose(width: usize, height: usize, ctrl: &mut Ctrl) {
    if width > height {
        for i in 0..height {
            for j in i + 1..width {
                if j < height {
                    let temp = ctrl[j][i];
                    ctrl[j][i] = ctrl[i][j];
                    ctrl[i][j] = temp;
                } else {
                    ctrl[j][i] = ctrl[i][j];
                }
            }
        }
    } else {
        for i in 0..width {
            for j in i + 1..height {
                if j < width {
                    let temp = ctrl[i][j];
                    ctrl[i][j] = ctrl[j][i];
                    ctrl[j][i] = temp;
                } else {
                    ctrl[i][j] = ctrl[j][i];
                }
            }
        }
    }
}

/// `MakeMeshNormals`: vertex normals from the neighbouring points,
/// handling wrapped (closed) patches and degenerate edges.
///
/// ioq3 compares the normalized lengths against 0.001 instead of 0; the
/// 1.32 test (exact zero) is kept so retail patches get identical normals.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn make_mesh_normals(width: usize, height: usize, ctrl: &mut Ctrl) {
    const NEIGHBORS: [[i32; 2]; 8] = [
        [0, 1],
        [1, 1],
        [1, 0],
        [1, -1],
        [0, -1],
        [-1, -1],
        [-1, 0],
        [-1, 1],
    ];

    // C breaks out on `len > 1.0`, so NaN distances count as wrapped
    let wrap_width = (0..height).all(|i| {
        let delta = ctrl[i][0].xyz - ctrl[i][width - 1].xyz;
        !(delta.length_squared() as f64 > 1.0)
    });
    let wrap_height = (0..width).all(|i| {
        let delta = ctrl[0][i].xyz - ctrl[height - 1][i].xyz;
        !(delta.length_squared() as f64 > 1.0)
    });

    let (w, h) = (width as i32, height as i32);
    for i in 0..w {
        for j in 0..h {
            let base = ctrl[j as usize][i as usize].xyz;
            let mut around = [Vec3::ZERO; 8];
            let mut good = [false; 8];
            for k in 0..8 {
                for dist in 1..=3 {
                    let mut x = i + NEIGHBORS[k][0] * dist;
                    let mut y = j + NEIGHBORS[k][1] * dist;
                    if wrap_width {
                        if x < 0 {
                            x += w - 1;
                        } else if x >= w {
                            x = 1 + x - w;
                        }
                    }
                    if wrap_height {
                        if y < 0 {
                            y += h - 1;
                        } else if y >= h {
                            y = 1 + y - h;
                        }
                    }
                    if x < 0 || x >= w || y < 0 || y >= h {
                        break; // edge of patch
                    }
                    let (temp, len) = (ctrl[y as usize][x as usize].xyz - base).normalized();
                    if len == 0.0 {
                        continue; // degenerate edge, get more dist
                    }
                    good[k] = true;
                    around[k] = temp;
                    break; // good edge
                }
            }

            let mut sum = Vec3::ZERO;
            for k in 0..8 {
                if !good[k] || !good[(k + 1) & 7] {
                    continue; // didn't get two points
                }
                let (normal, len) = around[(k + 1) & 7].cross(around[k]).normalized();
                if len == 0.0 {
                    continue;
                }
                sum = normal + sum;
            }
            ctrl[j as usize][i as usize].normal = sum.normalized().0;
        }
    }
}

/// `InvertCtrl`: mirrors each row.
fn invert_ctrl(width: usize, height: usize, ctrl: &mut Ctrl) {
    for row in ctrl.iter_mut().take(height) {
        for j in 0..width / 2 {
            row.swap(j, width - 1 - j);
        }
    }
}

/// `InvertErrorTable`: the error tables after a transpose + invert.
fn invert_error_table(error_table: &mut ErrorTable, width: usize, height: usize) {
    let copy = *error_table;
    error_table[1][..width].copy_from_slice(&copy[0][..width]);
    for i in 0..height {
        error_table[0][i] = copy[1][height - 1 - i];
    }
}

/// `PutPointsOnCurve`: moves the approximating (odd) points onto the
/// curve.
fn put_points_on_curve(ctrl: &mut Ctrl, width: usize, height: usize) {
    for i in 0..width {
        let mut j = 1;
        while j < height {
            let prev = lerp_draw_vert(&ctrl[j][i], &ctrl[j + 1][i]);
            let next = lerp_draw_vert(&ctrl[j][i], &ctrl[j - 1][i]);
            ctrl[j][i] = lerp_draw_vert(&prev, &next);
            j += 2;
        }
    }
    for row in ctrl.iter_mut().take(height) {
        let mut i = 1;
        while i < width {
            let prev = lerp_draw_vert(&row[i], &row[i + 1]);
            let next = lerp_draw_vert(&row[i], &row[i - 1]);
            row[i] = lerp_draw_vert(&prev, &next);
            i += 2;
        }
    }
}

/// `R_CreateSurfaceGridMesh`: copies the control points out to a grid and
/// computes its bounds, local origin and radius (also used as the LOD
/// origin and radius).
fn r_create_surface_grid_mesh(
    width: usize,
    height: usize,
    ctrl: &Ctrl,
    error_table: &ErrorTable,
) -> SrfGridMesh {
    let (mut mins, mut maxs) = clear_bounds();
    let mut verts = Vec::with_capacity(width * height);
    for row in ctrl.iter().take(height) {
        for v in row.iter().take(width) {
            verts.push(*v);
            add_point_to_bounds(v.xyz, &mut mins, &mut maxs);
        }
    }
    let local_origin = (mins + maxs) * 0.5f32;
    let mesh_radius = (mins - local_origin).length();
    SrfGridMesh {
        dlight_bits: 0,
        mesh_bounds: [mins, maxs],
        local_origin,
        mesh_radius,
        lod_origin: local_origin,
        lod_radius: mesh_radius,
        lod_fixed: 0,
        lod_stitched: 0,
        width,
        height,
        width_lod_error: error_table[0][..width].to_vec(),
        height_lod_error: error_table[1][..height].to_vec(),
        verts,
    }
}

/// `R_SubdividePatchToGrid`: tessellates a `width * height` control point
/// patch (row-major `points`) into a grid mesh, subdividing until the error
/// is below `subdivisions` (`r_subdivisions->value`).
///
/// The caller guarantees `1 <= width, height <= MAX_PATCH_SIZE` and
/// `points.len() >= width * height` (tr_bsp checks the file data).
#[allow(clippy::needless_range_loop)] // indexes as in C
pub fn r_subdivide_patch_to_grid(
    width: usize,
    height: usize,
    points: &[DrawVert],
    subdivisions: f32,
) -> SrfGridMesh {
    let mut width = width;
    let mut height = height;
    let mut ctrl = new_ctrl();
    let mut error_table: ErrorTable = [[0.0; MAX_GRID_SIZE]; 2];

    for i in 0..width {
        for j in 0..height {
            ctrl[j][i] = points[j * width + i];
        }
    }

    for dir in 0..2 {
        error_table[dir] = [0.0; MAX_GRID_SIZE];

        // horizontal subdivisions
        let mut j: usize = 0;
        while j + 2 < width {
            // check subdivided midpoints against control points
            let mut max_len: f32 = 0.0;
            for row in ctrl.iter().take(height) {
                // the point on the curve
                let mut midxyz = Vec3::ZERO;
                for l in 0..3 {
                    midxyz[l] =
                        (row[j].xyz[l] + row[j + 1].xyz[l] * 2.0 + row[j + 2].xyz[l]) * 0.25f32;
                }
                // how far off the line it is (dist-from-line: fewer polygons
                // than dist-from-midpoint, ignores texture warping)
                let midxyz = midxyz - row[j].xyz;
                let mut dirv = row[j + 2].xyz - row[j].xyz;
                dirv.normalize();
                let d = midxyz.dot(dirv);
                let projected = dirv * d;
                let midxyz2 = midxyz - projected;
                let len = midxyz2.length_squared(); // sqrt later
                if len > max_len {
                    max_len = len;
                }
            }

            let max_len = max_len.sqrt();

            // if all the points are on the lines, remove the entire columns
            if max_len < 0.1f32 {
                error_table[dir][j + 1] = 999.0;
                j += 2;
                continue;
            }

            // see if we want to insert subdivided columns
            if width + 2 > MAX_GRID_SIZE {
                error_table[dir][j + 1] = 1.0f32 / max_len;
                j += 2;
                continue; // can't subdivide any more
            }

            if max_len <= subdivisions {
                error_table[dir][j + 1] = 1.0f32 / max_len;
                j += 2;
                continue; // didn't need subdivision
            }

            error_table[dir][j + 2] = 1.0f32 / max_len;

            // insert two columns and replace the peak
            width += 2;
            for row in ctrl.iter_mut().take(height) {
                let prev = lerp_draw_vert(&row[j], &row[j + 1]);
                let next = lerp_draw_vert(&row[j + 1], &row[j + 2]);
                let mid = lerp_draw_vert(&prev, &next);

                let mut k = width - 1;
                while k > j + 3 {
                    row[k] = row[k - 2];
                    k -= 1;
                }
                row[j + 1] = prev;
                row[j + 2] = mid;
                row[j + 3] = next;
            }

            // back up and recheck this set again, it may need more
            // subdivision (C: `j -= 2` then the loop's `j += 2`)
        }

        transpose(width, height, &mut ctrl);
        std::mem::swap(&mut width, &mut height);
    }

    // put all the approximating points on the curve
    put_points_on_curve(&mut ctrl, width, height);

    // cull out any rows or columns that are colinear
    let mut i = 1;
    while i + 1 < width {
        if error_table[0][i] == 999.0 {
            for j in i + 1..width {
                for row in ctrl.iter_mut().take(height) {
                    row[j - 1] = row[j];
                }
                error_table[0][j - 1] = error_table[0][j];
            }
            width -= 1;
        }
        i += 1;
    }

    let mut i = 1;
    while i + 1 < height {
        if error_table[1][i] == 999.0 {
            for j in i + 1..height {
                for k in 0..width {
                    ctrl[j - 1][k] = ctrl[j][k];
                }
                error_table[1][j - 1] = error_table[1][j];
            }
            height -= 1;
        }
        i += 1;
    }

    // flip for longest tristrips as an optimization (visually identical)
    if height > width {
        transpose(width, height, &mut ctrl);
        invert_error_table(&mut error_table, width, height);
        std::mem::swap(&mut width, &mut height);
        invert_ctrl(width, height, &mut ctrl);
    }

    // calculate normals
    make_mesh_normals(width, height, &mut ctrl);

    r_create_surface_grid_mesh(width, height, &ctrl, &error_table)
}

/// `R_GridInsertColumn`: a copy of `grid` with a column inserted after
/// `column` (for patch stitching); `None` if the grid would get too big.
///
/// `column` must be in `1..grid.width` (as the stitching code passes).
pub fn r_grid_insert_column(
    grid: &SrfGridMesh,
    column: usize,
    row: usize,
    point: Vec3,
    loderror: f32,
) -> Option<SrfGridMesh> {
    let width = grid.width + 1;
    if width > MAX_GRID_SIZE || column == 0 || column >= width {
        return None;
    }
    let height = grid.height;
    let mut ctrl = new_ctrl();
    let mut error_table: ErrorTable = [[0.0; MAX_GRID_SIZE]; 2];
    let mut oldwidth = 0;
    for i in 0..width {
        if i == column {
            // insert the new column
            for j in 0..height {
                ctrl[j][i] = lerp_draw_vert(
                    &grid.verts[j * grid.width + i - 1],
                    &grid.verts[j * grid.width + i],
                );
                if j == row {
                    ctrl[j][i].xyz = point;
                }
            }
            error_table[0][i] = loderror;
            continue;
        }
        error_table[0][i] = grid.width_lod_error[oldwidth];
        for j in 0..height {
            ctrl[j][i] = grid.verts[j * grid.width + oldwidth];
        }
        oldwidth += 1;
    }
    error_table[1][..height].copy_from_slice(&grid.height_lod_error[..height]);
    // calculate normals
    make_mesh_normals(width, height, &mut ctrl);

    let mut out = r_create_surface_grid_mesh(width, height, &ctrl, &error_table);
    out.lod_radius = grid.lod_radius;
    out.lod_origin = grid.lod_origin;
    Some(out)
}

/// `R_GridInsertRow`: as [`r_grid_insert_column`] for a row.
pub fn r_grid_insert_row(
    grid: &SrfGridMesh,
    row: usize,
    column: usize,
    point: Vec3,
    loderror: f32,
) -> Option<SrfGridMesh> {
    let width = grid.width;
    let height = grid.height + 1;
    if height > MAX_GRID_SIZE || row == 0 || row >= height {
        return None;
    }
    let mut ctrl = new_ctrl();
    let mut error_table: ErrorTable = [[0.0; MAX_GRID_SIZE]; 2];
    let mut oldheight = 0;
    for i in 0..height {
        if i == row {
            // insert the new row
            for j in 0..width {
                ctrl[i][j] = lerp_draw_vert(
                    &grid.verts[(i - 1) * grid.width + j],
                    &grid.verts[i * grid.width + j],
                );
                if j == column {
                    ctrl[i][j].xyz = point;
                }
            }
            error_table[1][i] = loderror;
            continue;
        }
        error_table[1][i] = grid.height_lod_error[oldheight];
        for j in 0..width {
            ctrl[i][j] = grid.verts[oldheight * grid.width + j];
        }
        oldheight += 1;
    }
    error_table[0][..width].copy_from_slice(&grid.width_lod_error[..width]);
    // calculate normals
    make_mesh_normals(width, height, &mut ctrl);

    let mut out = r_create_surface_grid_mesh(width, height, &ctrl, &error_table);
    out.lod_radius = grid.lod_radius;
    out.lod_origin = grid.lod_origin;
    Some(out)
}

// `R_FreeSurfaceGridMesh`: dropping the `SrfGridMesh`.

#[cfg(test)]
mod tests {
    use super::*;

    fn vert(x: f32, y: f32, z: f32) -> DrawVert {
        DrawVert {
            xyz: Vec3::new(x, y, z),
            color: [255, 128, 0, 255],
            ..Default::default()
        }
    }

    #[test]
    fn flat_patch_collapses() {
        // a flat 3x3 patch: all midpoints lie on the lines, so the middle
        // row and column are removed (error 999) and a 2x2 grid remains
        let mut pts = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                pts.push(vert(i as f32 * 32.0, j as f32 * 32.0, 0.0));
            }
        }
        let g = r_subdivide_patch_to_grid(3, 3, &pts, 4.0);
        assert_eq!((g.width, g.height), (2, 2));
        assert_eq!(g.verts.len(), 4);
        assert_eq!(g.mesh_bounds[0], Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(g.mesh_bounds[1], Vec3::new(64.0, 64.0, 0.0));
        assert_eq!(g.local_origin, Vec3::new(32.0, 32.0, 0.0));
        for v in &g.verts {
            assert_eq!(v.normal, Vec3::new(0.0, 0.0, 1.0));
        }
    }

    #[test]
    fn curved_patch_subdivides() {
        // a bent 3x3 patch (an arch along x): columns get subdivided, rows
        // collapse
        let mut pts = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                let z = if i == 1 { 64.0 } else { 0.0 };
                pts.push(vert(i as f32 * 64.0, j as f32 * 64.0, z));
            }
        }
        let g = r_subdivide_patch_to_grid(3, 3, &pts, 4.0);
        assert!(g.width > 3, "width {}", g.width);
        assert_eq!(g.height, 2);
        assert_eq!(g.width % 2, 1);
        assert_eq!(g.width_lod_error.len(), g.width);
        assert_eq!(g.height_lod_error.len(), g.height);
        // the peak is on the curve: z = 32 at the middle
        let mid = g.verts[g.width / 2];
        assert!((mid.xyz[2] - 32.0).abs() < 1e-3, "{:?}", mid.xyz);
        assert!((mid.xyz[0] - 64.0).abs() < 1e-3);
        // endpoints stay
        assert_eq!(g.verts[0].xyz, Vec3::new(0.0, 0.0, 0.0));
        // stitching helpers
        let g2 = r_grid_insert_column(&g, 1, 0, Vec3::new(1.0, 2.0, 3.0), 0.5).unwrap();
        assert_eq!(g2.width, g.width + 1);
        assert_eq!(g2.verts[1].xyz, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(g2.width_lod_error[1], 0.5);
        let g3 = r_grid_insert_row(&g, 1, 0, Vec3::new(4.0, 5.0, 6.0), 0.25).unwrap();
        assert_eq!(g3.height, 3);
        assert_eq!(g3.verts[g.width].xyz, Vec3::new(4.0, 5.0, 6.0));
        assert_eq!(g3.height_lod_error[1], 0.25);
    }
}
