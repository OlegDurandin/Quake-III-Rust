//! Per-vertex deforms, colors and texture coordinates for the stages of
//! `tess`. Port of `tr_shade_calc.c`. Group D.
//!
//! C passes the destination array; here it is always
//! `tess.svars.colors` (color functions) or `tess.svars.texcoords[bundle]`
//! (texture coordinate functions). Wave forms and texmods are `Copy`, so
//! callers copy them out of the shader stage before calling.
//!
//! The texture coordinate math lives in free functions over slices
//! (`calc_*_tex_coords`) so it can be tested without a renderer.
//!
//! ioq3 fixes adopted throughout: the wave table index is computed in 64
//! bits from the double `tess.shader_time` (`WAVEVALUE`), and the
//! time-based texmods (scroll, rotate, turbulent) and the bulge deform use
//! double precision time, so shader animation stays smooth after long
//! uptimes. For the times retail runs at the results are the same.
//!
//! `TableForFunc` with an invalid function (`GF_NONE`, or `GF_NOISE`
//! outside of `rgbGen wave noise`) is an ERR_DROP in C. These functions
//! can't return an error (their signatures are fixed), so the error is
//! recorded in [`ShadeModState::pending_error`](crate::tr_shade::ShadeModState)
//! and `rb_end_surface` raises it after the batch; the wave evaluates to
//! its base meanwhile.

use q3_shared::com_printf;
use q3_shared::math::{Vec3, q_rsqrt};

use crate::native_math::{render_dot, render_mul_add, render_normalize_fast};
use crate::{
    Deform, DeformStage, EntityRef, FUNCTABLE_MASK, FUNCTABLE_SIZE, GenFunc, SHADER_MAX_VERTEXES,
    TexModInfo, TrGlobals, TrRenderer, WaveForm, myftol,
};

/// The function tables of `R_Init` (`tr.sinTable` ... `tr.triangleTable`),
/// built exactly as tr_init.c does. tr_init may call this (or build them
/// itself; the values are the same).
pub fn init_function_tables(tr: &mut TrGlobals) {
    for i in 0..FUNCTABLE_SIZE {
        // sin( DEG2RAD( i * 360.0f / ( float )( FUNCTABLE_SIZE - 1 ) ) ):
        // DEG2RAD is `a * M_PI / 180.0F`, all promoted to double
        let deg = i as f32 * 360.0f32 / (FUNCTABLE_SIZE - 1) as f32;
        tr.sin_table[i] = ((deg as f64 * std::f64::consts::PI) / 180.0f32 as f64).sin() as f32;
        tr.square_table[i] = if i < FUNCTABLE_SIZE / 2 { 1.0 } else { -1.0 };
        tr.saw_tooth_table[i] = i as f32 / FUNCTABLE_SIZE as f32;
        tr.inverse_saw_tooth_table[i] = 1.0 - tr.saw_tooth_table[i];

        if i < FUNCTABLE_SIZE / 2 {
            if i < FUNCTABLE_SIZE / 4 {
                tr.triangle_table[i] = i as f32 / (FUNCTABLE_SIZE / 4) as f32;
            } else {
                tr.triangle_table[i] = 1.0 - tr.triangle_table[i - FUNCTABLE_SIZE / 4];
            }
        } else {
            tr.triangle_table[i] = -tr.triangle_table[i - FUNCTABLE_SIZE / 2];
        }
    }
}

/// `TableForFunc`: `None` for `GF_NONE` / `GF_NOISE` (an ERR_DROP in C).
pub fn table_for_func(tr: &TrGlobals, func: GenFunc) -> Option<&[f32; FUNCTABLE_SIZE]> {
    match func {
        GenFunc::Sin => Some(&tr.sin_table),
        GenFunc::Triangle => Some(&tr.triangle_table),
        GenFunc::Square => Some(&tr.square_table),
        GenFunc::Sawtooth => Some(&tr.saw_tooth_table),
        GenFunc::InverseSawtooth => Some(&tr.inverse_saw_tooth_table),
        GenFunc::None | GenFunc::Noise => None,
    }
}

/// `WAVEVALUE( table, base, amplitude, phase, freq )`.
///
/// ioq3 fix: the table index is truncated to 64 bits (the 32 bit `myftol`
/// overflows for large shader times).
#[inline]
pub fn wave_value(
    table: &[f32; FUNCTABLE_SIZE],
    base: f32,
    amplitude: f32,
    phase: f32,
    freq: f32,
    shader_time: f64,
) -> f32 {
    let idx = ((phase as f64 + shader_time * freq as f64) * FUNCTABLE_SIZE as f64) as i64;
    base + table[(idx as usize) & FUNCTABLE_MASK] * amplitude
}

/// `RB_CalcTransformTexCoords` on a texture coordinate array.
pub fn calc_transform_tex_coords(tmi: &TexModInfo, st: &mut [[f32; 2]]) {
    for c in st {
        let (s, t) = (c[0], c[1]);
        c[0] = render_mul_add(s, tmi.matrix[0][0], t * tmi.matrix[1][0]) + tmi.translate[0];
        c[1] = render_mul_add(s, tmi.matrix[0][1], t * tmi.matrix[1][1]) + tmi.translate[1];
    }
}

/// `RB_CalcScaleTexCoords` on a texture coordinate array.
pub fn calc_scale_tex_coords(scale: [f32; 2], st: &mut [[f32; 2]]) {
    for c in st {
        c[0] *= scale[0];
        c[1] *= scale[1];
    }
}

/// `RB_CalcScrollTexCoords` on a texture coordinate array.
///
/// ioq3 fix: the scroll is computed in double precision.
pub fn calc_scroll_tex_coords(scroll: [f32; 2], shader_time: f64, st: &mut [[f32; 2]]) {
    let time_scale = shader_time;
    let mut adjusted_s = scroll[0] as f64 * time_scale;
    let mut adjusted_t = scroll[1] as f64 * time_scale;

    // clamp so coordinates don't continuously get larger, causing problems
    // with hardware limits
    adjusted_s -= adjusted_s.floor();
    adjusted_t -= adjusted_t.floor();

    for c in st {
        c[0] = (c[0] as f64 + adjusted_s) as f32;
        c[1] = (c[1] as f64 + adjusted_t) as f32;
    }
}

/// `RB_CalcRotateTexCoords` on a texture coordinate array.
///
/// ioq3 fix: the angle and table index are computed in double / 64 bits.
pub fn calc_rotate_tex_coords(
    sin_table: &[f32; FUNCTABLE_SIZE],
    degs_per_second: f32,
    shader_time: f64,
    st: &mut [[f32; 2]],
) {
    let time_scale = shader_time;
    let degs = -(degs_per_second as f64) * time_scale;
    let index = (degs * (FUNCTABLE_SIZE as f32 / 360.0f32) as f64) as i64;

    let sin_value = sin_table[(index as usize) & FUNCTABLE_MASK];
    let cos_value = sin_table[((index + FUNCTABLE_SIZE as i64 / 4) as usize) & FUNCTABLE_MASK];

    let (sv, cv) = (sin_value as f64, cos_value as f64);
    let tmi = TexModInfo {
        matrix: [[cos_value, sin_value], [-sin_value, cos_value]],
        translate: [
            (0.5 - 0.5 * cv + 0.5 * sv) as f32,
            (0.5 - 0.5 * sv - 0.5 * cv) as f32,
        ],
        ..Default::default()
    };
    calc_transform_tex_coords(&tmi, st);
}

/// `RB_CalcStretchTexCoords` with the evaluated wave `wave`.
pub fn calc_stretch_tex_coords(wave: f32, st: &mut [[f32; 2]]) {
    let p = 1.0f32 / wave;
    let tmi = TexModInfo {
        matrix: [[p, 0.0], [0.0, p]],
        translate: [0.5f32 - 0.5f32 * p, 0.5f32 - 0.5f32 * p],
        ..Default::default()
    };
    calc_transform_tex_coords(&tmi, st);
}

/// `RB_CalcTurbulentTexCoords` on a texture coordinate array.
///
/// ioq3 fix: `now` is a double and the table index 64 bits.
pub fn calc_turbulent_tex_coords(
    sin_table: &[f32; FUNCTABLE_SIZE],
    wf: &WaveForm,
    shader_time: f64,
    xyz: &[[f32; 4]],
    st: &mut [[f32; 2]],
) {
    let now = wf.phase as f64 + shader_time * wf.frequency as f64;
    for (c, v) in st.iter_mut().zip(xyz) {
        let (s, t) = (c[0], c[1]);
        let i0 = ((((v[0] + v[2]) as f64 * 1.0 / 128.0 * 0.125 + now) * FUNCTABLE_SIZE as f64)
            as i64) as usize
            & FUNCTABLE_MASK;
        let i1 = (((v[1] as f64 * 1.0 / 128.0 * 0.125 + now) * FUNCTABLE_SIZE as f64) as i64)
            as usize
            & FUNCTABLE_MASK;
        c[0] = render_mul_add(sin_table[i0], wf.amplitude, s);
        c[1] = render_mul_add(sin_table[i1], wf.amplitude, t);
    }
}

/// `RB_CalcEnvironmentTexCoords` for vertexes `xyz` / `normal` seen from
/// `view_origin`.
pub fn calc_environment_tex_coords(
    view_origin: Vec3,
    xyz: &[[f32; 4]],
    normal: &[[f32; 4]],
    st: &mut [[f32; 2]],
) {
    for ((c, v), n) in st.iter_mut().zip(xyz).zip(normal) {
        let mut viewer = view_origin - Vec3::new(v[0], v[1], v[2]);
        render_normalize_fast(&mut viewer);

        let n = Vec3::new(n[0], n[1], n[2]);
        let d = render_dot(n, viewer);

        let reflected = Vec3::new(
            render_mul_add(n[0] * 2.0, d, -viewer[0]),
            render_mul_add(n[1] * 2.0, d, -viewer[1]),
            render_mul_add(n[2] * 2.0, d, -viewer[2]),
        );

        c[0] = (0.5 + reflected[1] as f64 * 0.5) as f32;
        c[1] = (0.5 - reflected[2] as f64 * 0.5) as f32;
    }
}

/// `Q_acos`.
pub(crate) fn q_acos(c: f32) -> f32 {
    let angle = (c as f64).acos() as f32;
    if angle > std::f32::consts::PI {
        return std::f32::consts::PI;
    }
    if angle < -std::f32::consts::PI {
        return std::f32::consts::PI;
    }
    angle
}

/// `lightOrigin` of `RB_CalcSpecularAlpha` ("FIXME: track dynamically").
const SPECULAR_LIGHT_ORIGIN: Vec3 = Vec3::new(-960.0, 1980.0, 96.0);

/// `edgeVerts`: the six edges of a quad.
const EDGE_VERTS: [[usize; 2]; 6] = [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]];

#[inline]
fn v3(a: &[f32; 4]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

#[inline]
fn set_v3(a: &mut [f32; 4], v: Vec3) {
    a[0] = v[0];
    a[1] = v[1];
    a[2] = v[2];
}

impl TrRenderer {
    /// Records the ERR_DROP of `TableForFunc` (raised by `rb_end_surface`).
    fn table_for_func_error(&mut self, func: GenFunc) {
        if self.shade.pending_error.is_none() {
            let name = self
                .tr
                .shaders
                .get(self.tess.shader)
                .map(|s| s.name.as_str())
                .unwrap_or("");
            self.shade.pending_error = Some(format!(
                "TableForFunc called with invalid function '{}' in shader '{}'",
                func as i32, name
            ));
        }
    }

    /// `WAVEVALUE` with `TableForFunc` (error recorded, base returned).
    fn wave_value_checked(
        &mut self,
        func: GenFunc,
        base: f32,
        amplitude: f32,
        phase: f32,
        freq: f32,
    ) -> f32 {
        match table_for_func(&self.tr, func) {
            Some(table) => wave_value(table, base, amplitude, phase, freq, self.tess.shader_time),
            None => {
                self.table_for_func_error(func);
                base
            }
        }
    }

    /// `EvalWaveForm`.
    pub fn eval_wave_form(&mut self, wf: &WaveForm) -> f32 {
        self.wave_value_checked(wf.func, wf.base, wf.amplitude, wf.phase, wf.frequency)
    }

    /// `EvalWaveFormClamped`.
    pub fn eval_wave_form_clamped(&mut self, wf: &WaveForm) -> f32 {
        let glow = self.eval_wave_form(wf);
        if glow < 0.0 {
            return 0.0;
        }
        if glow > 1.0 {
            return 1.0;
        }
        glow
    }

    // =======================================================================
    // deformations
    // =======================================================================

    /// `RB_CalcDeformVertexes`.
    fn rb_calc_deform_vertexes(&mut self, ds: &DeformStage) {
        let n = self.tess.num_vertexes;
        let wave = ds.deformation_wave;
        if wave.frequency == 0.0 {
            let scale = self.eval_wave_form(&wave);
            let tess = &mut *self.tess;
            for i in 0..n {
                let offset = v3(&tess.normal[i]) * scale;
                tess.xyz[i][0] += offset[0];
                tess.xyz[i][1] += offset[1];
                tess.xyz[i][2] += offset[2];
            }
        } else {
            let Some(table) = table_for_func(&self.tr, wave.func) else {
                self.table_for_func_error(wave.func);
                return;
            };
            let tess = &mut *self.tess;
            for i in 0..n {
                let xyz = tess.xyz[i];
                let off = (xyz[0] + xyz[1] + xyz[2]) * ds.deformation_spread;
                let scale = wave_value(
                    table,
                    wave.base,
                    wave.amplitude,
                    wave.phase + off,
                    wave.frequency,
                    tess.shader_time,
                );
                let offset = v3(&tess.normal[i]) * scale;
                tess.xyz[i][0] += offset[0];
                tess.xyz[i][1] += offset[1];
                tess.xyz[i][2] += offset[2];
            }
        }
    }

    /// `RB_CalcDeformNormals`: wiggles the normals for wavy environment
    /// mapping.
    fn rb_calc_deform_normals(&mut self, ds: &DeformStage) {
        let n = self.tess.num_vertexes;
        let wave = ds.deformation_wave;
        let t = (self.tess.shader_time * wave.frequency as f64) as f32;
        for i in 0..n {
            let xyz = self.tess.xyz[i];
            let scale = 0.98f32;
            let s0 = self.r_noise_get4f(xyz[0] * scale, xyz[1] * scale, xyz[2] * scale, t);
            let s1 = self.r_noise_get4f(100.0 + xyz[0] * scale, xyz[1] * scale, xyz[2] * scale, t);
            let s2 = self.r_noise_get4f(200.0 + xyz[0] * scale, xyz[1] * scale, xyz[2] * scale, t);
            let normal = &mut self.tess.normal[i];
            normal[0] += wave.amplitude * s0;
            normal[1] += wave.amplitude * s1;
            normal[2] += wave.amplitude * s2;
            let mut nv = v3(normal);
            nv.normalize_fast();
            set_v3(normal, nv);
        }
    }

    /// `RB_CalcBulgeVertexes`.
    ///
    /// ioq3 fix: `now` is a double and the table index 64 bits.
    fn rb_calc_bulge_vertexes(&mut self, ds: &DeformStage) {
        let now = self.back_end.refdef.time as f64 * 0.001 * ds.bulge_speed as f64;
        let k = (FUNCTABLE_SIZE as f64 / (std::f64::consts::PI * 2.0)) as f32 as f64;
        let tess = &mut *self.tess;
        for i in 0..tess.num_vertexes {
            let st0 = tess.tex_coords[i][0][0];
            let off = (k * ((st0 * ds.bulge_width) as f64 + now)) as i64;
            let scale = self.tr.sin_table[(off as usize) & FUNCTABLE_MASK] * ds.bulge_height;
            let normal = tess.normal[i];
            tess.xyz[i][0] += normal[0] * scale;
            tess.xyz[i][1] += normal[1] * scale;
            tess.xyz[i][2] += normal[2] * scale;
        }
    }

    /// `RB_CalcMoveVertexes`: moves an entire surface along a wave path.
    fn rb_calc_move_vertexes(&mut self, ds: &DeformStage) {
        let wave = ds.deformation_wave;
        let Some(table) = table_for_func(&self.tr, wave.func) else {
            self.table_for_func_error(wave.func);
            return;
        };
        let scale = wave_value(
            table,
            wave.base,
            wave.amplitude,
            wave.phase,
            wave.frequency,
            self.tess.shader_time,
        );
        let offset = ds.move_vector * scale;
        let tess = &mut *self.tess;
        for i in 0..tess.num_vertexes {
            let v = v3(&tess.xyz[i]) + offset;
            set_v3(&mut tess.xyz[i], v);
        }
    }

    /// `DeformText`: changes a polygon into a bunch of text polygons
    /// (`text` is NUL-terminated or full length).
    fn deform_text(&mut self, text: &[u8]) {
        let mut height = Vec3::new(0.0, 0.0, -1.0);
        let mut width = v3(&self.tess.normal[0]).cross(height);

        // find the midpoint of the box
        let mut mid = Vec3::ZERO;
        let mut bottom = 999999.0f32;
        let mut top = -999999.0f32;
        for x in &self.tess.xyz[..4] {
            let p = v3(x);
            mid = p + mid;
            if p[2] < bottom {
                bottom = p[2];
            }
            if p[2] > top {
                top = p[2];
            }
        }
        let mut origin = mid * 0.25;

        // determine the individual character size
        height = Vec3::new(0.0, 0.0, (top - bottom) * 0.5);

        width *= height[2] * -0.75;

        // determine the starting position
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        origin = origin.ma((len as i32 - 1) as f32, width);

        // clear the shader indexes
        self.tess.num_indexes = 0;
        self.tess.num_vertexes = 0;

        let color = [255u8; 4];

        // draw each character
        for &ch in &text[..len] {
            if ch != b' ' {
                let row = (ch >> 4) as i32;
                let col = (ch & 15) as i32;

                let frow = row as f32 * 0.0625;
                let fcol = col as f32 * 0.0625;
                let size = 0.0625f32;

                self.rb_add_quad_stamp_ext(
                    origin,
                    width,
                    height,
                    color,
                    fcol,
                    frow,
                    fcol + size,
                    frow + size,
                );
            }
            origin = origin.ma(-2.0, width);
        }
    }

    /// `GlobalVectorToLocal` (with `backEnd.or`).
    fn global_vector_to_local(&self, v: Vec3) -> Vec3 {
        let axis = &self.back_end.ori.axis;
        Vec3::new(v.dot(axis[0]), v.dot(axis[1]), v.dot(axis[2]))
    }

    /// `AutospriteDeform`: assuming all the triangles of this shader are
    /// independent quads, rebuilds them as forward facing sprites.
    fn autosprite_deform(&mut self) {
        let name = || self.tr.shaders[self.tess.shader].name.clone();
        if self.tess.num_vertexes & 3 != 0 {
            com_printf!("WARNING: Autosprite shader {} had odd vertex count\n", name());
        }
        if self.tess.num_indexes != (self.tess.num_vertexes >> 2) * 6 {
            com_printf!("WARNING: Autosprite shader {} had odd index count\n", name());
        }

        let old_verts = self.tess.num_vertexes;
        self.tess.num_vertexes = 0;
        self.tess.num_indexes = 0;

        let view_axis = self.back_end.view_parms.ori.axis;
        let (left_dir, up_dir) = if self.back_end.current_entity != EntityRef::World {
            (
                self.global_vector_to_local(view_axis[1]),
                self.global_vector_to_local(view_axis[2]),
            )
        } else {
            (view_axis[1], view_axis[2])
        };

        let ent = self.entity(self.back_end.current_entity).e;
        let is_mirror = self.back_end.view_parms.is_mirror;

        let mut i = 0;
        // (bounded by the array: C reads past it for a bad count)
        while i < old_verts && i + 3 < SHADER_MAX_VERTEXES {
            // find the midpoint
            let p = [
                v3(&self.tess.xyz[i]),
                v3(&self.tess.xyz[i + 1]),
                v3(&self.tess.xyz[i + 2]),
                v3(&self.tess.xyz[i + 3]),
            ];
            let mid = Vec3::new(
                0.25f32 * (p[0][0] + p[1][0] + p[2][0] + p[3][0]),
                0.25f32 * (p[0][1] + p[1][1] + p[2][1] + p[3][1]),
                0.25f32 * (p[0][2] + p[1][2] + p[2][2] + p[3][2]),
            );

            let delta = p[0] - mid;
            let radius = delta.length() * 0.707f32; // / sqrt(2)

            let mut left = left_dir * radius;
            let mut up = up_dir * radius;

            if is_mirror {
                left = Vec3::ZERO - left;
            }

            // compensate for scale in the axes if necessary
            if ent.non_normalized_axes != 0 {
                let mut axis_length = ent.axis[0].length();
                if axis_length == 0.0 {
                    axis_length = 0.0;
                } else {
                    axis_length = 1.0f32 / axis_length;
                }
                left *= axis_length;
                up *= axis_length;
            }

            let color = self.tess.vertex_colors[i];
            self.rb_add_quad_stamp(mid, left, up, color);
            i += 4;
        }
    }

    /// `Autosprite2Deform`: pivots a rectangular quad along the center of
    /// its long axis.
    fn autosprite2_deform(&mut self) {
        let name = || self.tr.shaders[self.tess.shader].name.clone();
        if self.tess.num_vertexes & 3 != 0 {
            com_printf!("WARNING: Autosprite2 shader {} had odd vertex count\n", name());
        }
        if self.tess.num_indexes != (self.tess.num_vertexes >> 2) * 6 {
            com_printf!("WARNING: Autosprite2 shader {} had odd index count\n", name());
        }

        let view_forward = self.back_end.view_parms.ori.axis[0];
        let forward = if self.back_end.current_entity != EntityRef::World {
            self.global_vector_to_local(view_forward)
        } else {
            view_forward
        };

        let tess = &mut *self.tess;
        // this is a lot of work for two triangles...
        // we could precalculate a lot of it is an issue, but it would mess up
        // the shader abstraction
        let mut i = 0;
        let mut indexes = 0;
        // ioq3-style bounds safety: only whole quads (C reads past the end
        // of an odd count)
        while i + 4 <= tess.num_vertexes {
            // identify the two shortest edges
            let mut nums = [0usize; 2];
            let mut lengths = [999999.0f32; 2];

            for (j, e) in EDGE_VERTS.iter().enumerate() {
                let v1 = v3(&tess.xyz[i + e[0]]);
                let v2 = v3(&tess.xyz[i + e[1]]);
                let temp = v1 - v2;
                let l = temp.dot(temp);
                if l < lengths[0] {
                    nums[1] = nums[0];
                    lengths[1] = lengths[0];
                    nums[0] = j;
                    lengths[0] = l;
                } else if l < lengths[1] {
                    nums[1] = j;
                    lengths[1] = l;
                }
            }

            let mut mid = [Vec3::ZERO; 2];
            for j in 0..2 {
                let v1 = tess.xyz[i + EDGE_VERTS[nums[j]][0]];
                let v2 = tess.xyz[i + EDGE_VERTS[nums[j]][1]];
                mid[j] = Vec3::new(
                    0.5f32 * (v1[0] + v2[0]),
                    0.5f32 * (v1[1] + v2[1]),
                    0.5f32 * (v1[2] + v2[2]),
                );
            }

            // find the vector of the major axis
            let major = mid[1] - mid[0];

            // cross this with the view direction to get minor axis
            let mut minor = major.cross(forward);
            minor.normalize();

            // re-project the points
            for j in 0..2 {
                let e = EDGE_VERTS[nums[j]];
                let l = (0.5 * (lengths[j] as f64).sqrt()) as f32;

                // we need to see which direction this edge
                // is used to determine direction of projection
                let mut k = 0;
                while k < 5 {
                    let a = tess.indexes.get(indexes + k).copied();
                    let b = tess.indexes.get(indexes + k + 1).copied();
                    if a == Some((i + e[0]) as u32) && b == Some((i + e[1]) as u32) {
                        break;
                    }
                    k += 1;
                }

                let (p1, p2) = if k == 5 {
                    (mid[j].ma(l, minor), mid[j].ma(-l, minor))
                } else {
                    (mid[j].ma(-l, minor), mid[j].ma(l, minor))
                };
                set_v3(&mut tess.xyz[i + e[0]], p1);
                set_v3(&mut tess.xyz[i + e[1]], p2);
            }
            i += 4;
            indexes += 6;
        }
    }

    /// `RB_DeformTessGeometry`: applies the shader's deforms to `tess`.
    pub fn rb_deform_tess_geometry(&mut self) {
        let num_deforms = self.tr.shaders[self.tess.shader].deforms.len();
        for i in 0..num_deforms {
            let ds = self.tr.shaders[self.tess.shader].deforms[i];
            match ds.deformation {
                Deform::None => {}
                Deform::Normals => self.rb_calc_deform_normals(&ds),
                Deform::Wave => self.rb_calc_deform_vertexes(&ds),
                Deform::Bulge => self.rb_calc_bulge_vertexes(&ds),
                Deform::Move => self.rb_calc_move_vertexes(&ds),
                Deform::ProjectionShadow => self.rb_projection_shadow_deform(),
                Deform::Autosprite => self.autosprite_deform(),
                Deform::Autosprite2 => self.autosprite2_deform(),
                Deform::Text(n) => {
                    let line = (n as usize).min(self.back_end.refdef.text.len() - 1);
                    let text = self.back_end.refdef.text[line];
                    self.deform_text(&text);
                }
            }
        }
    }

    // =======================================================================
    // colors
    // =======================================================================

    /// `RB_CalcColorFromEntity`.
    pub fn rb_calc_color_from_entity(&mut self) {
        let c = self.entity(self.back_end.current_entity).e.shader_rgba;
        let n = self.tess.num_vertexes;
        self.tess.svars.colors[..n].fill(c);
    }

    /// `RB_CalcColorFromOneMinusEntity`.
    ///
    /// ioq3 fix: `invModulate` has four bytes (C writes past a 3 byte
    /// array; the alpha is fixed up by the alphaGen anyway).
    pub fn rb_calc_color_from_one_minus_entity(&mut self) {
        let e = self.entity(self.back_end.current_entity).e.shader_rgba;
        let inv = [255 - e[0], 255 - e[1], 255 - e[2], 255 - e[3]];
        let n = self.tess.num_vertexes;
        self.tess.svars.colors[..n].fill(inv);
    }

    /// `RB_CalcAlphaFromEntity`.
    pub fn rb_calc_alpha_from_entity(&mut self) {
        let a = self.entity(self.back_end.current_entity).e.shader_rgba[3];
        let n = self.tess.num_vertexes;
        for c in &mut self.tess.svars.colors[..n] {
            c[3] = a;
        }
    }

    /// `RB_CalcAlphaFromOneMinusEntity`.
    pub fn rb_calc_alpha_from_one_minus_entity(&mut self) {
        let a = 0xff - self.entity(self.back_end.current_entity).e.shader_rgba[3];
        let n = self.tess.num_vertexes;
        for c in &mut self.tess.svars.colors[..n] {
            c[3] = a;
        }
    }

    /// `RB_CalcWaveColor`.
    pub fn rb_calc_wave_color(&mut self, wf: &WaveForm) {
        let glow = if wf.func == GenFunc::Noise {
            wf.base
                + self.r_noise_get4f(
                    0.0,
                    0.0,
                    0.0,
                    ((self.tess.shader_time + wf.phase as f64) * wf.frequency as f64) as f32,
                ) * wf.amplitude
        } else {
            self.eval_wave_form(wf) * self.tr.identity_light
        };

        let glow = glow.clamp(0.0, 1.0);

        let v = myftol(255.0 * glow) as u8;
        let n = self.tess.num_vertexes;
        self.tess.svars.colors[..n].fill([v, v, v, 255]);
    }

    /// `RB_CalcWaveAlpha`.
    pub fn rb_calc_wave_alpha(&mut self, wf: &WaveForm) {
        let glow = self.eval_wave_form_clamped(wf);
        let v = (255.0 * glow) as i32 as u8;
        let n = self.tess.num_vertexes;
        for c in &mut self.tess.svars.colors[..n] {
            c[3] = v;
        }
    }

    /// The fog texture coordinates of `RB_CalcFogTexCoords` in the scratch
    /// buffer `shade.fog_tex_coords` (taken out of `self` while in use).
    fn fog_tex_coords_scratch(&mut self) -> Vec<[f32; 2]> {
        let mut buf = std::mem::take(&mut self.shade.fog_tex_coords);
        buf.clear();
        buf.resize(SHADER_MAX_VERTEXES, [0.0; 2]);
        self.calc_fog_tex_coords(&mut buf);
        buf
    }

    /// `RB_CalcModulateColorsByFog`.
    pub fn rb_calc_modulate_colors_by_fog(&mut self) {
        // calculate texcoords so we can derive density
        let tc = self.fog_tex_coords_scratch();
        for i in 0..self.tess.num_vertexes {
            let f = 1.0f32 - self.r_fog_factor(tc[i][0], tc[i][1]);
            let c = &mut self.tess.svars.colors[i];
            c[0] = (c[0] as f32 * f) as u8;
            c[1] = (c[1] as f32 * f) as u8;
            c[2] = (c[2] as f32 * f) as u8;
        }
        self.shade.fog_tex_coords = tc;
    }

    /// `RB_CalcModulateAlphasByFog`.
    pub fn rb_calc_modulate_alphas_by_fog(&mut self) {
        let tc = self.fog_tex_coords_scratch();
        for i in 0..self.tess.num_vertexes {
            let f = 1.0f32 - self.r_fog_factor(tc[i][0], tc[i][1]);
            let c = &mut self.tess.svars.colors[i];
            c[3] = (c[3] as f32 * f) as u8;
        }
        self.shade.fog_tex_coords = tc;
    }

    /// `RB_CalcModulateRGBAsByFog`.
    pub fn rb_calc_modulate_rgbas_by_fog(&mut self) {
        let tc = self.fog_tex_coords_scratch();
        for i in 0..self.tess.num_vertexes {
            let f = 1.0f32 - self.r_fog_factor(tc[i][0], tc[i][1]);
            let c = &mut self.tess.svars.colors[i];
            for b in c.iter_mut() {
                *b = (*b as f32 * f) as u8;
            }
        }
        self.shade.fog_tex_coords = tc;
    }

    // =======================================================================
    // texture coordinates
    // =======================================================================

    /// `RB_CalcFogTexCoords` into `st` (one entry per vertex of `tess`).
    ///
    /// ioq3 fix: `fogDepthVector` is zeroed for fogs without a surface
    /// (C reads it uninitialized; `eyeT` is 1 then, so every point gets
    /// t = 31/32 as with a zero vector). A fog number outside the world's
    /// fogs (or no world) leaves `st` unchanged.
    pub fn calc_fog_tex_coords(&self, st: &mut [[f32; 2]]) {
        let Some(fog) = self
            .tr
            .world
            .as_deref()
            .and_then(|w| w.fogs.get(self.tess.fog_num as usize))
        else {
            return;
        };
        let ori = &self.back_end.ori;
        let view = &self.back_end.view_parms.ori;

        // all fogging distance is based on world Z units
        let local = ori.origin - view.origin;
        let mut dist = [
            -ori.model_matrix[2],
            -ori.model_matrix[6],
            -ori.model_matrix[10],
            local.dot(view.axis[0]),
        ];

        // scale the fog vectors based on the fog's thickness
        for d in &mut dist {
            *d *= fog.tc_scale;
        }

        // rotate the gradient vector for this orientation
        let mut depth = [0.0f32; 4];
        let eye_t = if fog.has_surface {
            let s = &fog.surface;
            for (k, d) in depth.iter_mut().take(3).enumerate() {
                *d = s[0] * ori.axis[k][0] + s[1] * ori.axis[k][1] + s[2] * ori.axis[k][2];
            }
            depth[3] = -s[3] + ori.origin.dot(Vec3::new(s[0], s[1], s[2]));
            ori.view_origin.dot(Vec3::new(depth[0], depth[1], depth[2])) + depth[3]
        } else {
            1.0 // non-surface fog always has eye inside
        };

        // see if the viewpoint is outside
        // this is needed for clipping distance even for constant fog
        let eye_outside = eye_t < 0.0;

        dist[3] = (dist[3] as f64 + 1.0 / 512.0) as f32;

        // calculate density for each point
        let n = self.tess.num_vertexes.min(st.len());
        for (i, out) in st.iter_mut().enumerate().take(n) {
            let v = v3(&self.tess.xyz[i]);
            // calculate the length in fog
            let s = v.dot(Vec3::new(dist[0], dist[1], dist[2])) + dist[3];
            let mut t = v.dot(Vec3::new(depth[0], depth[1], depth[2])) + depth[3];

            // partially clipped fogs use the T axis
            if eye_outside {
                if (t as f64) < 1.0 {
                    t = (1.0f64 / 32.0) as f32; // point is outside, so no fogging
                } else {
                    // cut the distance at the fog plane
                    t = (1.0 / 32.0 + 30.0 / 32.0 * t as f64 / (t - eye_t) as f64) as f32;
                }
            } else if t < 0.0 {
                t = (1.0f64 / 32.0) as f32; // point is outside, so no fogging
            } else {
                t = (31.0f64 / 32.0) as f32;
            }

            out[0] = s;
            out[1] = t;
        }
    }

    /// `RB_CalcFogTexCoords`.
    pub fn rb_calc_fog_tex_coords(&mut self, bundle: usize) {
        let tc = self.fog_tex_coords_scratch();
        let n = self.tess.num_vertexes;
        self.tess.svars.texcoords[bundle][..n].copy_from_slice(&tc[..n]);
        self.shade.fog_tex_coords = tc;
    }

    /// `RB_CalcEnvironmentTexCoords`.
    pub fn rb_calc_environment_tex_coords(&mut self, bundle: usize) {
        let n = self.tess.num_vertexes;
        let view_origin = self.back_end.ori.view_origin;
        let tess = &mut *self.tess;
        calc_environment_tex_coords(
            view_origin,
            &tess.xyz[..n],
            &tess.normal[..n],
            &mut tess.svars.texcoords[bundle][..n],
        );
    }

    /// `RB_CalcScrollTexCoords`.
    pub fn rb_calc_scroll_tex_coords(&mut self, scroll: [f32; 2], bundle: usize) {
        let n = self.tess.num_vertexes;
        let t = self.tess.shader_time;
        calc_scroll_tex_coords(scroll, t, &mut self.tess.svars.texcoords[bundle][..n]);
    }

    /// `RB_CalcRotateTexCoords`.
    pub fn rb_calc_rotate_tex_coords(&mut self, rot_speed: f32, bundle: usize) {
        let n = self.tess.num_vertexes;
        let t = self.tess.shader_time;
        calc_rotate_tex_coords(
            &self.tr.sin_table,
            rot_speed,
            t,
            &mut self.tess.svars.texcoords[bundle][..n],
        );
    }

    /// `RB_CalcScaleTexCoords`.
    pub fn rb_calc_scale_tex_coords(&mut self, scale: [f32; 2], bundle: usize) {
        let n = self.tess.num_vertexes;
        calc_scale_tex_coords(scale, &mut self.tess.svars.texcoords[bundle][..n]);
    }

    /// `RB_CalcTurbulentTexCoords`.
    pub fn rb_calc_turbulent_tex_coords(&mut self, wf: &WaveForm, bundle: usize) {
        let n = self.tess.num_vertexes;
        let t = self.tess.shader_time;
        let tess = &mut *self.tess;
        calc_turbulent_tex_coords(
            &self.tr.sin_table,
            wf,
            t,
            &tess.xyz[..n],
            &mut tess.svars.texcoords[bundle][..n],
        );
    }

    /// `RB_CalcTransformTexCoords`.
    pub fn rb_calc_transform_tex_coords(&mut self, tmi: &TexModInfo, bundle: usize) {
        let n = self.tess.num_vertexes;
        calc_transform_tex_coords(tmi, &mut self.tess.svars.texcoords[bundle][..n]);
    }

    /// `RB_CalcStretchTexCoords`.
    pub fn rb_calc_stretch_tex_coords(&mut self, wf: &WaveForm, bundle: usize) {
        let wave = self.eval_wave_form(wf);
        let n = self.tess.num_vertexes;
        calc_stretch_tex_coords(wave, &mut self.tess.svars.texcoords[bundle][..n]);
    }

    // =======================================================================
    // lighting
    // =======================================================================

    /// `RB_CalcSpecularAlpha`: the specular coefficient in the alpha
    /// channel.
    pub fn rb_calc_specular_alpha(&mut self) {
        let view_origin = self.back_end.ori.view_origin;
        let tess = &mut *self.tess;
        for i in 0..tess.num_vertexes {
            let v = v3(&tess.xyz[i]);
            let normal = v3(&tess.normal[i]);

            let mut light_dir = SPECULAR_LIGHT_ORIGIN - v;
            light_dir.normalize_fast();

            // calculate the specular color
            let d = normal.dot(light_dir);

            // we don't optimize for the d < 0 case since this tends to
            // cause visual artifacts such as faceted "snapping"
            let reflected = Vec3::new(
                normal[0] * 2.0 * d - light_dir[0],
                normal[1] * 2.0 * d - light_dir[1],
                normal[2] * 2.0 * d - light_dir[2],
            );

            let viewer = view_origin - v;
            let ilength = q_rsqrt(viewer.dot(viewer));
            let mut l = reflected.dot(viewer);
            l *= ilength;

            let b = if l < 0.0 {
                0
            } else {
                l = l * l;
                l = l * l;
                ((l * 255.0) as i32).min(255)
            };

            tess.svars.colors[i][3] = b as u8;
        }
    }

    /// `RB_CalcDiffuseColor`: the basic vertex lighting calc.
    pub fn rb_calc_diffuse_color(&mut self) {
        let ent = *self.entity(self.back_end.current_entity);
        let ambient_light_int = ent.ambient_light_int;
        let ambient_light = ent.ambient_light;
        let directed_light = ent.directed_light;
        let light_dir = ent.light_dir;

        let tess = &mut *self.tess;
        for i in 0..tess.num_vertexes {
            let normal = v3(&tess.normal[i]);
            let incoming = render_dot(normal, light_dir);
            if incoming <= 0.0 {
                tess.svars.colors[i] = ambient_light_int;
                continue;
            }
            let c = &mut tess.svars.colors[i];
            for k in 0..3 {
                let j = myftol(render_mul_add(incoming, directed_light[k], ambient_light[k])).min(255);
                c[k] = j as u8;
            }
            c[3] = 255;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::glimp::{ContextInfo, GlWindow, VideoMode};
    use crate::{Shader, ShaderIndex};
    use std::ffi::c_void;

    /// A window that never opens (the CPU-side code never touches GL).
    pub(crate) struct NoWindow;
    impl GlWindow for NoWindow {
        fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (0, 0)
        }
        fn get_proc_address(&self, _name: &str) -> *const c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    /// A renderer with the function tables and one shader (index 0).
    pub(crate) fn renderer() -> TrRenderer {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        init_function_tables(&mut r.tr);
        r.tr.shaders.push(Shader { name: "test".into(), ..Default::default() });
        r.tr.identity_light = 0.5;
        r
    }

    fn set_shader(r: &mut TrRenderer, sh: Shader) -> ShaderIndex {
        r.tr.shaders.push(sh);
        let i = r.tr.shaders.len() - 1;
        r.tess.shader = i;
        i
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn function_tables() {
        let r = renderer();
        let tr = &r.tr;
        assert_eq!(tr.sin_table[0], 0.0);
        // the C table spans 0..=360 degrees over FUNCTABLE_SIZE - 1 steps
        assert!(approx(tr.sin_table[FUNCTABLE_SIZE - 1], 0.0));
        assert!((tr.sin_table[256] - 1.0).abs() < 1e-5);
        assert_eq!(tr.square_table[0], 1.0);
        assert_eq!(tr.square_table[512], -1.0);
        assert_eq!(tr.triangle_table[256], 1.0);
        assert_eq!(tr.triangle_table[128], 0.5);
        assert_eq!(tr.triangle_table[384], 0.5);
        assert_eq!(tr.triangle_table[768], -1.0);
        assert_eq!(tr.saw_tooth_table[512], 0.5);
        assert_eq!(tr.inverse_saw_tooth_table[256], 0.75);
    }

    #[test]
    fn wave_evaluation() {
        let mut r = renderer();
        let wf = WaveForm {
            func: GenFunc::Sawtooth,
            base: 1.0,
            amplitude: 2.0,
            phase: 0.25,
            frequency: 0.5,
        };
        // (0.25 + 0.5 * 0.5) * 1024 = 512 -> saw 0.5 -> 1 + 2 * 0.5
        r.tess.shader_time = 0.5;
        assert_eq!(r.eval_wave_form(&wf), 2.0);
        // wraps around the table
        r.tess.shader_time = 2.5;
        assert_eq!(r.eval_wave_form(&wf), 2.0);
        let sq = WaveForm { func: GenFunc::Square, base: 0.0, amplitude: 1.0, phase: 0.0, frequency: 1.0 };
        r.tess.shader_time = 0.75;
        assert_eq!(r.eval_wave_form(&sq), -1.0);
        assert_eq!(r.eval_wave_form_clamped(&sq), 0.0);
        let tri = WaveForm { func: GenFunc::Triangle, base: 0.5, amplitude: 1.0, ..sq };
        r.tess.shader_time = 0.25;
        assert_eq!(r.eval_wave_form_clamped(&tri), 1.0);

        // huge times don't overflow (ioq3 64 bit index)
        r.tess.shader_time = 1.0e9;
        let _ = r.eval_wave_form(&wf);

        // an invalid function evaluates to the base and records the error
        assert!(r.shade.pending_error.is_none());
        let bad = WaveForm { func: GenFunc::None, ..wf };
        assert_eq!(r.eval_wave_form(&bad), 1.0);
        assert!(r.shade.pending_error.as_deref().unwrap().contains("TableForFunc"));
    }

    #[test]
    fn wave_colors_and_alphas() {
        let mut r = renderer();
        r.tess.num_vertexes = 3;
        let wf = WaveForm { func: GenFunc::Sawtooth, base: 0.0, amplitude: 1.0, phase: 0.5, frequency: 0.0 };
        r.rb_calc_wave_color(&wf);
        // 0.5 * identity light 0.5 -> 0.25 -> 63
        assert_eq!(r.tess.svars.colors[2], [63, 63, 63, 255]);
        r.rb_calc_wave_alpha(&wf);
        assert_eq!(r.tess.svars.colors[1], [63, 63, 63, 127]);
        assert_eq!(r.tess.svars.colors[3], [0, 0, 0, 0]);
    }

    #[test]
    fn entity_colors() {
        let mut r = renderer();
        r.tess.num_vertexes = 2;
        r.tr.world_entity.e.shader_rgba = [10, 20, 30, 40];
        r.back_end.current_entity = EntityRef::World;
        r.rb_calc_color_from_entity();
        assert_eq!(r.tess.svars.colors[1], [10, 20, 30, 40]);
        r.rb_calc_color_from_one_minus_entity();
        assert_eq!(r.tess.svars.colors[0], [245, 235, 225, 215]);
        r.rb_calc_alpha_from_entity();
        assert_eq!(r.tess.svars.colors[0][3], 40);
        r.rb_calc_alpha_from_one_minus_entity();
        assert_eq!(r.tess.svars.colors[1][3], 215);
    }

    #[test]
    fn diffuse_and_specular() {
        let mut r = renderer();
        r.tess.num_vertexes = 2;
        r.tess.normal[0] = [0.0, 0.0, 1.0, 0.0];
        r.tess.normal[1] = [0.0, 0.0, -1.0, 0.0];
        let e = &mut r.tr.world_entity;
        e.light_dir = Vec3::new(0.0, 0.0, 1.0);
        e.ambient_light = Vec3::new(10.0, 20.0, 30.0);
        e.directed_light = Vec3::new(100.0, 250.0, 50.0);
        e.ambient_light_int = [10, 20, 30, 255];
        r.rb_calc_diffuse_color();
        assert_eq!(r.tess.svars.colors[0], [110, 255, 80, 255]);
        assert_eq!(r.tess.svars.colors[1], [10, 20, 30, 255]);

        // viewer straight along the reflection of the light: full alpha
        r.tess.num_vertexes = 1;
        r.tess.xyz[0] = [0.0, 0.0, 0.0, 0.0];
        r.tess.normal[0] = [0.0, 0.0, 1.0, 0.0];
        let l = SPECULAR_LIGHT_ORIGIN;
        r.back_end.ori.view_origin = Vec3::new(-l[0], -l[1], l[2]);
        r.rb_calc_specular_alpha();
        assert!(r.tess.svars.colors[0][3] >= 250);
        r.back_end.ori.view_origin = Vec3::new(0.0, 0.0, -100.0);
        r.rb_calc_specular_alpha();
        assert_eq!(r.tess.svars.colors[0][3], 0);
    }

    #[test]
    fn tcmods() {
        let mut st = [[0.25f32, 0.5], [1.0, -1.0]];
        calc_scale_tex_coords([2.0, 3.0], &mut st);
        assert_eq!(st, [[0.5, 1.5], [2.0, -3.0]]);

        // scroll keeps only the fractional part of the offset
        let mut st = [[0.0f32, 0.0]];
        calc_scroll_tex_coords([0.5, -0.25], 3.0, &mut st);
        assert_eq!(st, [[0.5, 0.25]]);

        let tmi = TexModInfo {
            matrix: [[1.0, 2.0], [3.0, 4.0]],
            translate: [0.5, -0.5],
            ..Default::default()
        };
        let mut st = [[1.0f32, 1.0]];
        calc_transform_tex_coords(&tmi, &mut st);
        assert_eq!(st, [[4.5, 5.5]]);

        // stretch by 2 around the center
        let mut st = [[0.0f32, 1.0], [0.5, 0.5]];
        calc_stretch_tex_coords(2.0, &mut st);
        assert_eq!(st, [[0.25, 0.75], [0.5, 0.5]]);

        // rotate: the center is fixed, a quarter turn maps (1, 0.5) to
        // (0.5, 0) or (0.5, 1)
        let r = renderer();
        let mut st = [[0.5f32, 0.5], [1.0, 0.5]];
        calc_rotate_tex_coords(&r.tr.sin_table, 90.0, 1.0, &mut st);
        assert!(approx(st[0][0], 0.5) && approx(st[0][1], 0.5), "{st:?}");
        assert!(approx(st[1][0], 0.5), "{st:?}");
        assert!(approx((st[1][1] - 0.5).abs(), 0.5), "{st:?}");
        // no rotation at time 0
        let mut st = [[0.1f32, 0.7]];
        calc_rotate_tex_coords(&r.tr.sin_table, 90.0, 0.0, &mut st);
        assert!(approx(st[0][0], 0.1) && approx(st[0][1], 0.7));

        // turbulence: amplitude times the sine table at the phase
        let wf = WaveForm { func: GenFunc::Sin, base: 0.0, amplitude: 0.5, phase: 0.25, frequency: 0.0 };
        let mut st = [[0.0f32, 0.0]];
        calc_turbulent_tex_coords(&r.tr.sin_table, &wf, 10.0, &[[0.0; 4]], &mut st);
        assert!(approx(st[0][0], 0.5 * r.tr.sin_table[256]));
        assert!(approx(st[0][1], 0.5 * r.tr.sin_table[256]));
    }

    #[test]
    fn environment_mapping() {
        // looking straight down the normal: reflection is the normal itself
        let mut st = [[0.0f32; 2]];
        calc_environment_tex_coords(
            Vec3::new(100.0, 0.0, 0.0),
            &[[0.0; 4]],
            &[[1.0, 0.0, 0.0, 0.0]],
            &mut st,
        );
        assert!(approx(st[0][0], 0.5) && approx(st[0][1], 0.5), "{st:?}");
        let mut st = [[0.0f32; 2]];
        calc_environment_tex_coords(
            Vec3::new(0.0, 0.0, 50.0),
            &[[0.0; 4]],
            &[[0.0, 0.0, 1.0, 0.0]],
            &mut st,
        );
        assert!(st[0][1].abs() < 1e-3 && approx(st[0][0], 0.5), "{st:?}");
    }

    #[test]
    fn deform_wave_move_bulge() {
        let mut r = renderer();
        let wave = WaveForm { func: GenFunc::Square, base: 2.0, amplitude: 1.0, phase: 0.0, frequency: 0.0 };
        let sh = Shader {
            deforms: vec![DeformStage { deformation: Deform::Wave, deformation_wave: wave, ..Default::default() }],
            ..Default::default()
        };
        set_shader(&mut r, sh);
        r.tess.num_vertexes = 2;
        r.tess.xyz[0] = [1.0, 2.0, 3.0, 0.0];
        r.tess.xyz[1] = [0.0, 0.0, 0.0, 0.0];
        r.tess.normal[0] = [0.0, 0.0, 1.0, 0.0];
        r.tess.normal[1] = [1.0, 0.0, 0.0, 0.0];
        r.rb_deform_tess_geometry();
        // base 2 + square(0) = 3 along the normal
        assert_eq!(r.tess.xyz[0], [1.0, 2.0, 6.0, 0.0]);
        assert_eq!(r.tess.xyz[1], [3.0, 0.0, 0.0, 0.0]);

        // per-vertex spread: phase offset by (x + y + z) * spread
        let wave = WaveForm { func: GenFunc::Sawtooth, base: 0.0, amplitude: 1.0, phase: 0.0, frequency: 1.0 };
        let i = set_shader(&mut r, Shader {
            deforms: vec![DeformStage {
                deformation: Deform::Wave,
                deformation_wave: wave,
                deformation_spread: 0.125,
                ..Default::default()
            }],
            ..Default::default()
        });
        r.tess.shader = i;
        r.tess.shader_time = 0.0;
        r.tess.xyz[0] = [2.0, 0.0, 0.0, 0.0];
        r.tess.normal[0] = [0.0, 1.0, 0.0, 0.0];
        r.tess.num_vertexes = 1;
        r.rb_deform_tess_geometry();
        assert_eq!(r.tess.xyz[0], [2.0, 0.25, 0.0, 0.0]);

        // move
        let wave = WaveForm { func: GenFunc::Sin, base: 1.0, amplitude: 0.0, phase: 0.0, frequency: 1.0 };
        set_shader(&mut r, Shader {
            deforms: vec![DeformStage {
                deformation: Deform::Move,
                deformation_wave: wave,
                move_vector: Vec3::new(0.0, 0.0, 8.0),
                ..Default::default()
            }],
            ..Default::default()
        });
        r.tess.xyz[0] = [0.0, 0.0, 0.0, 0.0];
        r.rb_deform_tess_geometry();
        assert_eq!(r.tess.xyz[0], [0.0, 0.0, 8.0, 0.0]);

        // bulge: sin of (st.s * width + now) scaled by height
        set_shader(&mut r, Shader {
            deforms: vec![DeformStage {
                deformation: Deform::Bulge,
                bulge_width: std::f32::consts::FRAC_PI_2,
                bulge_height: 4.0,
                bulge_speed: 0.0,
                ..Default::default()
            }],
            ..Default::default()
        });
        r.tess.xyz[0] = [0.0, 0.0, 0.0, 0.0];
        r.tess.normal[0] = [0.0, 0.0, 1.0, 0.0];
        r.tess.tex_coords[0][0] = [1.0, 0.0];
        r.rb_deform_tess_geometry();
        assert!((r.tess.xyz[0][2] - 4.0).abs() < 1e-3, "{:?}", r.tess.xyz[0]);
    }

    #[test]
    fn autosprite2_pivots_long_quad() {
        let mut r = renderer();
        set_shader(&mut r, Shader {
            deforms: vec![DeformStage { deformation: Deform::Autosprite2, ..Default::default() }],
            ..Default::default()
        });
        // a 2 x 32 quad in the xz plane, viewed along +y: unchanged width
        // direction is perpendicular to both the long axis and the view
        r.back_end.view_parms.ori.axis = [
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        r.back_end.current_entity = EntityRef::World;
        let quad = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 32.0], [-1.0, 0.0, 32.0]];
        for (i, q) in quad.iter().enumerate() {
            r.tess.xyz[i] = [q[0], q[1], q[2], 0.0];
        }
        r.tess.indexes[..6].copy_from_slice(&[0, 1, 2, 0, 2, 3]);
        r.tess.num_vertexes = 4;
        r.tess.num_indexes = 6;
        r.rb_deform_tess_geometry();
        let mut got: Vec<[f32; 3]> =
            (0..4).map(|i| [r.tess.xyz[i][0], r.tess.xyz[i][1], r.tess.xyz[i][2]]).collect();
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut want: Vec<[f32; 3]> = quad.to_vec();
        want.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for (g, w) in got.iter().zip(&want) {
            for k in 0..3 {
                assert!(approx(g[k], w[k]), "{got:?}");
            }
        }

        // viewed along the long axis' perpendicular in the plane, the quad
        // turns to face the viewer (x width becomes y width)
        r.back_end.view_parms.ori.axis[0] = Vec3::new(1.0, 0.0, 0.0);
        r.rb_deform_tess_geometry();
        for x in &r.tess.xyz[..4] {
            assert!(x[0].abs() < 1e-5, "{x:?}");
            assert!(approx(x[1].abs(), 1.0), "{x:?}");
        }
    }

    #[test]
    fn fog_tex_coords() {
        let mut r = renderer();
        let mut world = crate::World::default();
        world.fogs.push(crate::Fog::default());
        world.fogs.push(crate::Fog {
            tc_scale: 1.0 / 64.0,
            has_surface: true,
            // fog below z = 0
            surface: [0.0, 0.0, 1.0, 0.0],
            ..Default::default()
        });
        r.tr.world = Some(Box::new(world));
        r.tess.fog_num = 1;
        r.tess.num_vertexes = 2;
        // world orientation: view looking down +x from the origin
        let axis = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        r.back_end.ori.axis = axis;
        r.back_end.view_parms.ori.axis = axis;
        // model matrix rows 2, 6, 10: minus the view forward (GL eye -z)
        r.back_end.ori.model_matrix[2] = -1.0;
        r.back_end.ori.view_origin = Vec3::new(0.0, 0.0, 10.0);
        r.tess.xyz[0] = [64.0, 0.0, -8.0, 0.0];
        r.tess.xyz[1] = [64.0, 0.0, 8.0, 0.0];
        let mut st = [[0.0f32; 2]; 2];
        r.calc_fog_tex_coords(&mut st);
        // s: distance along the view axis scaled by tcScale
        assert!(approx(st[0][0], 1.0 + 1.0 / 512.0), "{st:?}");
        // eye inside the fog (above the plane): points outside get 1/32,
        // points inside 31/32
        assert!(approx(st[0][1], 1.0 / 32.0), "{st:?}");
        assert!(approx(st[1][1], 31.0 / 32.0), "{st:?}");
        // eye outside: the distance is cut at the fog plane
        r.back_end.ori.view_origin = Vec3::new(0.0, 0.0, -10.0);
        r.calc_fog_tex_coords(&mut st);
        assert!(approx(st[0][1], 1.0 / 32.0), "{st:?}");
        assert!(approx(st[1][1], 1.0 / 32.0 + 30.0 / 32.0 * 8.0 / 18.0), "{st:?}");
    }
}
