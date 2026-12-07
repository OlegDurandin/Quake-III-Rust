//! Dynamic lights and the light grid. Port of `tr_light.c`. Group B.

use q3_client::refapi::{RDF_NOWORLDMODEL, RF_FIRST_PERSON, RF_LIGHTING_ORIGIN};
use q3_shared::com_printf;
use q3_shared::math::Vec3;

use crate::{
    Dlight, FUNCTABLE_MASK, FUNCTABLE_SIZE, OrientationR, SurfaceData, TrRefEntity, TrRenderer,
    World, myftol,
};

/// `DLIGHT_AT_RADIUS`: at the edge of a dlight's influence, this amount
/// of light is added.
const DLIGHT_AT_RADIUS: f32 = 16.0;

/// `DLIGHT_MINIMUM_RADIUS`: never calculate a range less than this, to
/// prevent huge light numbers.
const DLIGHT_MINIMUM_RADIUS: f32 = 16.0;

/// `R_TransformDlights`: each dlight's origin in the local coordinate
/// system of `ori` (`transformed`).
pub fn r_transform_dlights(dlights: &mut [Dlight], ori: &OrientationR) {
    for dl in dlights {
        let temp = dl.origin - ori.origin;
        dl.transformed = Vec3::new(
            temp.dot(ori.axis[0]),
            temp.dot(ori.axis[1]),
            temp.dot(ori.axis[2]),
        );
    }
}

/// `R_SetupEntityLightingGrid`: trilerps the light grid at the entity's
/// lighting origin into its ambient / directed light and light direction
/// (world space).
///
/// ioq3 fixes: grid samples past the last grid point are skipped instead
/// of read out of the grid (the C clamp then reads the next row or past
/// the data).
fn r_setup_entity_lighting_grid(
    world: &World,
    sin_table: &[f32; FUNCTABLE_SIZE],
    ambient_scale: f32,
    directed_scale: f32,
    ent: &mut TrRefEntity,
) {
    let light_origin = if ent.e.renderfx & RF_LIGHTING_ORIGIN != 0 {
        // separate lightOrigins are needed so an object that is sinking
        // into the ground can still be lit, and so multi-part models can
        // be lit identically
        ent.e.lighting_origin
    } else {
        ent.e.origin
    };

    let light_origin = light_origin - world.light_grid_origin;
    let bounds = world.light_grid_bounds;
    let mut pos = [0i32; 3];
    let mut frac = [0f32; 3];
    for i in 0..3 {
        let v = light_origin[i] * world.light_grid_inverse_size[i];
        pos[i] = (v as f64).floor() as i32;
        frac[i] = v - pos[i] as f32;
        if pos[i] < 0 {
            pos[i] = 0;
        } else if pos[i] > bounds[i] - 1 {
            pos[i] = bounds[i] - 1;
        }
    }

    ent.ambient_light = Vec3::ZERO;
    ent.directed_light = Vec3::ZERO;
    let mut direction = Vec3::ZERO;

    // trilerp the light value
    let grid_step = [
        8i64,
        8 * bounds[0] as i64,
        8 * bounds[0] as i64 * bounds[1] as i64,
    ];
    let grid_data =
        pos[0] as i64 * grid_step[0] + pos[1] as i64 * grid_step[1] + pos[2] as i64 * grid_step[2];

    let mut total_factor: f32 = 0.0;
    for i in 0..8 {
        let mut factor: f32 = 1.0;
        let mut data = grid_data;
        let mut inside = true;
        for j in 0..3 {
            if i & (1 << j) != 0 {
                if pos[j] + 1 > bounds[j] - 1 {
                    inside = false;
                    break; // ignore values outside the lightgrid
                }
                factor *= frac[j];
                data += grid_step[j];
            } else {
                factor *= 1.0f32 - frac[j];
            }
        }
        if !inside {
            continue;
        }
        let Some(d) = usize::try_from(data)
            .ok()
            .and_then(|d| world.light_grid_data.get(d..d + 8))
        else {
            continue;
        };

        if d[0] as i32 + d[1] as i32 + d[2] as i32 == 0 {
            continue; // ignore samples in walls
        }
        total_factor += factor;

        ent.ambient_light[0] += factor * d[0] as f32;
        ent.ambient_light[1] += factor * d[1] as f32;
        ent.ambient_light[2] += factor * d[2] as f32;

        ent.directed_light[0] += factor * d[3] as f32;
        ent.directed_light[1] += factor * d[4] as f32;
        ent.directed_light[2] += factor * d[5] as f32;

        let lat = d[7] as usize * (FUNCTABLE_SIZE / 256);
        let lng = d[6] as usize * (FUNCTABLE_SIZE / 256);

        // decode X as cos( lat ) * sin( long )
        // decode Y as sin( lat ) * sin( long )
        // decode Z as cos( long )
        let normal = Vec3::new(
            sin_table[(lat + FUNCTABLE_SIZE / 4) & FUNCTABLE_MASK] * sin_table[lng],
            sin_table[lat] * sin_table[lng],
            sin_table[(lng + FUNCTABLE_SIZE / 4) & FUNCTABLE_MASK],
        );
        direction = direction.ma(factor, normal);
    }

    if total_factor > 0.0 && (total_factor as f64) < 0.99 {
        let inv = 1.0f32 / total_factor;
        ent.ambient_light *= inv;
        ent.directed_light *= inv;
    }

    ent.ambient_light *= ambient_scale;
    ent.directed_light *= directed_scale;

    ent.light_dir = direction.normalized().0;
}

/// `LogLight` (`r_debugLight`), for first person entities.
fn log_light(ent: &TrRefEntity) {
    if ent.e.renderfx & RF_FIRST_PERSON == 0 {
        return;
    }
    // C's "else if": the blue channel only counts if green isn't larger
    let max_of = |v: Vec3| -> i32 {
        let mut max = v[0] as i32;
        if v[1] > max as f32 {
            max = v[1] as i32;
        } else if v[2] > max as f32 {
            max = v[2] as i32;
        }
        max
    };
    com_printf!(
        "amb:{}  dir:{}\n",
        max_of(ent.ambient_light),
        max_of(ent.directed_light)
    );
}

impl TrRenderer {
    /// `R_DlightBmodel`: dlight bits of brush model `bmodel` (an index into
    /// `tr.world.bmodels`) for `tr.current_entity`.
    pub fn r_dlight_bmodel(&mut self, bmodel: usize) {
        let first = self.tr.refdef.first_dlight;
        let num = self.tr.refdef.num_dlights;
        let ori = self.tr.ori;
        let dlights = &mut self.back_end_data.dlights[first..first + num];

        // transform all the lights
        r_transform_dlights(dlights, &ori);

        let Some(world) = self.tr.world.as_deref_mut() else {
            return;
        };
        let Some(bm) = world.bmodels.get(bmodel).copied() else {
            return;
        };

        let mut mask = 0i32;
        for (i, dl) in dlights.iter().enumerate() {
            // see if the point is close enough to the bounds to matter
            let outside = (0..3).any(|j| {
                dl.transformed[j] - bm.bounds[1][j] > dl.radius
                    || bm.bounds[0][j] - dl.transformed[j] > dl.radius
            });
            if outside {
                continue;
            }
            // we need to check this light
            mask |= 1 << i;
        }

        // set the dlight bits in all the surfaces
        for surf in &mut world.surfaces[bm.first_surface..bm.first_surface + bm.num_surfaces] {
            match &mut surf.data {
                SurfaceData::Face(f) => f.dlight_bits = mask,
                SurfaceData::Grid(g) => g.dlight_bits = mask,
                SurfaceData::Triangles(t) => t.dlight_bits = mask,
                _ => {}
            }
        }

        let current = self.tr.current_entity;
        self.entity_mut(current).need_dlights = mask != 0;
    }

    /// `R_SetupEntityLighting`: ambient/directed light and direction of
    /// scene entity `ent` (index into `back_end_data.entities`) from the
    /// light grid of `tr.refdef` and its dlights.
    pub fn r_setup_entity_lighting(&mut self, ent: usize) {
        if self.back_end_data.entities[ent].lighting_calculated {
            return;
        }

        let refdef = &self.tr.refdef;
        let first = refdef.first_dlight;
        let num = refdef.num_dlights;
        let rdflags = refdef.rdflags;
        let identity_light = self.tr.identity_light;
        let identity_light_byte = self.tr.identity_light_byte;
        let sun_direction = self.tr.sun_direction;
        let ambient_scale = self.cvars.r_ambient_scale.value();
        let directed_scale = self.cvars.r_directed_scale.value();
        let debug_light = self.cvars.r_debug_light.integer() != 0;

        let (entities, dlights) = (
            &mut self.back_end_data.entities,
            &self.back_end_data.dlights[first..first + num],
        );
        let e = &mut entities[ent];
        e.lighting_calculated = true;

        // trace a sample point down to find ambient light
        let light_origin = if e.e.renderfx & RF_LIGHTING_ORIGIN != 0 {
            e.e.lighting_origin
        } else {
            e.e.origin
        };

        // if NOWORLDMODEL, only use dynamic lights (menu system, etc)
        match self.tr.world.as_deref() {
            Some(world) if rdflags & RDF_NOWORLDMODEL == 0 && !world.light_grid_data.is_empty() => {
                r_setup_entity_lighting_grid(
                    world,
                    &self.tr.sin_table,
                    ambient_scale,
                    directed_scale,
                    e,
                );
            }
            _ => {
                e.ambient_light = Vec3::splat(identity_light * 150.0);
                e.directed_light = Vec3::splat(identity_light * 150.0);
                e.light_dir = sun_direction;
            }
        }

        // give everything a minimum light add (C: `if ( 1 /* RF_MINLIGHT */ )`)
        for i in 0..3 {
            e.ambient_light[i] += identity_light * 32.0;
        }

        // modify the light by dynamic lights
        let d = e.directed_light.length();
        let mut light_dir = e.light_dir * d;

        for dl in dlights {
            let mut dir = dl.origin - light_origin;
            let mut d = dir.normalize();
            let power = DLIGHT_AT_RADIUS * (dl.radius * dl.radius);
            if d < DLIGHT_MINIMUM_RADIUS {
                d = DLIGHT_MINIMUM_RADIUS;
            }
            let d = power / (d * d);
            e.directed_light = e.directed_light.ma(d, dl.color);
            light_dir = light_dir.ma(d, dir);
        }

        // clamp ambient
        for i in 0..3 {
            if e.ambient_light[i] > identity_light_byte as f32 {
                e.ambient_light[i] = identity_light_byte as f32;
            }
        }

        if debug_light {
            log_light(e);
        }

        // save out the byte packet version
        e.ambient_light_int = [
            myftol(e.ambient_light[0]) as u8,
            myftol(e.ambient_light[1]) as u8,
            myftol(e.ambient_light[2]) as u8,
            0xff,
        ];

        // transform the direction to local space
        light_dir.normalize();
        e.light_dir = Vec3::new(
            light_dir.dot(e.e.axis[0]),
            light_dir.dot(e.e.axis[1]),
            light_dir.dot(e.e.axis[2]),
        );
    }

    /// `R_LightForPoint`: `(ambient, directed, dir)` from the light grid;
    /// `None` without a world light grid.
    pub fn r_light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        let world = self.tr.world.as_deref()?;
        // C segfaulted with -nolight maps before this check
        if world.light_grid_data.is_empty() {
            return None;
        }
        let mut ent = TrRefEntity::default();
        ent.e.origin = point;
        r_setup_entity_lighting_grid(
            world,
            &self.tr.sin_table,
            self.cvars.r_ambient_scale.value(),
            self.cvars.r_directed_scale.value(),
            &mut ent,
        );
        Some((ent.ambient_light, ent.directed_light, ent.light_dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tr_bsp::tests::load_q3dm17;
    use crate::tr_world::tests::NoWindow;

    fn sin_table() -> [f32; FUNCTABLE_SIZE] {
        let mut t = [0f32; FUNCTABLE_SIZE];
        for (i, v) in t.iter_mut().enumerate() {
            *v = (i as f64 * 2.0 * std::f64::consts::PI / FUNCTABLE_SIZE as f64).sin() as f32;
        }
        t
    }

    #[test]
    fn transform_dlights() {
        let mut dl = [Dlight {
            origin: Vec3::new(10.0, 20.0, 30.0),
            ..Default::default()
        }];
        let ori = OrientationR {
            origin: Vec3::new(10.0, 0.0, 0.0),
            axis: [
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ],
            ..Default::default()
        };
        r_transform_dlights(&mut dl, &ori);
        assert_eq!(dl[0].transformed, Vec3::new(20.0, 0.0, 30.0));
    }

    #[test]
    fn light_grid_q3dm17() {
        let Some((w, _)) = load_q3dm17() else {
            return;
        };
        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.tr.sin_table = sin_table();
        // a point well inside the grid, in an open leaf
        let leaf = (w.num_decision_nodes..w.nodes.len())
            .map(|i| w.nodes[i])
            .find(|n| n.cluster >= 0 && n.num_mark_surfaces > 0 && n.maxs[2] - n.mins[2] > 64.0)
            .expect("a leaf");
        let p = (leaf.mins + leaf.maxs) * 0.5;
        r.tr.world = Some(Box::new(w));
        let (amb, dir_light, dir) = r.r_light_for_point(p).expect("light grid");
        // r_ambientScale 0.6 / r_directedScale 1 of colors <= 255
        for i in 0..3 {
            assert!(amb[i] >= 0.0 && amb[i] <= 255.0, "{amb:?}");
            assert!(dir_light[i] >= 0.0 && dir_light[i] <= 255.0 * 1.01);
        }
        let l = dir.length();
        assert!(l == 0.0 || (l - 1.0).abs() < 1e-3, "{dir:?}");
        // far outside the grid: clamped, no panic
        assert!(r.r_light_for_point(Vec3::splat(1e6)).is_some());
        assert!(r.r_light_for_point(Vec3::splat(-1e6)).is_some());

        // an entity there, with a dlight
        r.tr.identity_light = 0.5;
        r.tr.identity_light_byte = 127;
        r.back_end_data = crate::BackEndData::new(1, 1);
        r.back_end_data.dlights[0] = Dlight {
            origin: p + Vec3::new(0.0, 0.0, 32.0),
            color: Vec3::new(1.0, 0.0, 0.0),
            radius: 200.0,
            ..Default::default()
        };
        r.tr.refdef.num_dlights = 1;
        let ent = &mut r.back_end_data.entities[0];
        ent.e.origin = p;
        ent.e.axis = q3_shared::math::AXIS_DEFAULT;
        r.r_setup_entity_lighting(0);
        let e = r.back_end_data.entities[0];
        assert!(e.lighting_calculated);
        assert!(e.ambient_light[0] <= 127.0);
        assert_eq!(e.ambient_light_int[3], 0xff);
        assert!(e.directed_light[0] > e.directed_light[1]); // the red dlight
        assert!(e.light_dir[2] > 0.5, "{:?}", e.light_dir); // pulled up to the dlight
    }
}
