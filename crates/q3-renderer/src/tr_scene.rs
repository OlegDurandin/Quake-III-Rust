//! Scene building: entities, polys and dlights the cgame adds each frame.
//! Port of `tr_scene.c`. Group C.

use std::sync::atomic::{AtomicBool, Ordering};

use q3_client::refapi::{PolyVert, RDF_HYPERSPACE, RDF_NOWORLDMODEL, RefDef, RefEntity};
use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, add_point_to_bounds};
use q3_shared::{ENTITYNUM_WORLD, MAX_MAP_AREA_BYTES, com_dprintf, com_printf};

use crate::tr_init::{GLHW_PERMEDIA2, GLHW_RAGEPRO, GLHW_RIVA128};
use crate::tr_main::RT_MAX_REF_ENTITY_TYPE;
use crate::{Dlight, QSORT_ENTITYNUM_SHIFT, SrfPoly, SurfaceRef, TrRenderer, ViewParms};

/// The statics of tr_scene.c: the frame's counts in [`crate::BackEndData`]
/// and where the current scene starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneModState {
    pub first_scene_draw_surf: usize,
    pub num_dlights: usize,
    pub first_scene_dlight: usize,
    pub num_entities: usize,
    pub first_scene_entity: usize,
    pub num_polys: usize,
    pub first_scene_poly: usize,
    pub num_poly_verts: usize,
}

impl TrRenderer {
    /// `R_ToggleSmpFrame`: starts a new frame's back end data (no SMP: just
    /// resets the command list and the scene counts).
    pub fn r_toggle_smp_frame(&mut self) {
        self.back_end_data.commands.used = 0;
        self.back_end_data.commands.cmds.clear();
        self.scene = SceneModState::default();
    }

    /// `RE_ClearScene`: the next scene starts after the current one.
    pub fn re_clear_scene(&mut self) {
        self.scene.first_scene_dlight = self.scene.num_dlights;
        self.scene.first_scene_entity = self.scene.num_entities;
        self.scene.first_scene_poly = self.scene.num_polys;
    }

    /// `R_AddPolygonSurfaces`: draw surfaces for the scene's polys.
    pub fn r_add_polygon_surfaces(&mut self) {
        self.tr.current_entity_num = ENTITYNUM_WORLD;
        self.tr.shifted_entity_num = (ENTITYNUM_WORLD as u32) << QSORT_ENTITYNUM_SHIFT;

        let first = self.tr.refdef.first_poly;
        for i in first..first + self.tr.refdef.num_polys {
            let poly = self.back_end_data.polys[i];
            let sh = self.r_get_shader_by_handle(poly.h_shader);
            self.r_add_draw_surf(SurfaceRef::Poly(i as u32), sh, poly.fog_index, 0);
        }
    }

    /// `RE_AddPolyToScene`: `num` polys of `verts.len() / num` vertexes.
    /// A null shader is ignored with a warning (as in C).
    pub fn re_add_poly_to_scene(
        &mut self,
        h_shader: i32,
        verts: &[PolyVert],
        num: i32,
    ) -> Q3Result<()> {
        if !self.tr.registered {
            return Ok(());
        }
        if h_shader == 0 {
            com_printf!("WARNING: RE_AddPolyToScene: NULL poly shader\n");
            return Ok(());
        }
        if num <= 0 {
            return Ok(());
        }
        let num_polys = num as usize;
        let num_verts = verts.len() / num_polys;

        let max_polys = self.max_polys.min(self.back_end_data.polys.len());
        let max_polyverts = self.max_polyverts.min(self.back_end_data.poly_verts.len());

        for j in 0..num_polys {
            if self.scene.num_poly_verts + num_verts > max_polyverts
                || self.scene.num_polys >= max_polys
            {
                // this happens a lot in big fights with many particles, so
                // it is only a developer message
                com_dprintf!(
                    "WARNING: RE_AddPolyToScene: r_max_polys or r_max_polyverts reached\n"
                );
                return Ok(());
            }

            let first_vert = self.scene.num_poly_verts;
            let dst = &mut self.back_end_data.poly_verts[first_vert..first_vert + num_verts];
            dst.copy_from_slice(&verts[num_verts * j..num_verts * (j + 1)]);

            if self.gl_config.hardware_type == GLHW_RAGEPRO && num_verts > 0 {
                dst[0].modulate = [255; 4];
            }

            // find the fog volume the poly is in
            let fog_index = match self.tr.world.as_deref() {
                // no world loaded, or no fog volumes
                None => 0,
                Some(world) if world.fogs.len() <= 1 => 0,
                Some(world) => {
                    let (mut mins, mut maxs) = (dst[0].xyz, dst[0].xyz);
                    for v in &dst[1..] {
                        add_point_to_bounds(v.xyz, &mut mins, &mut maxs);
                    }
                    world
                        .fogs
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, fog)| {
                            (0..3)
                                .all(|k| maxs[k] >= fog.bounds[0][k] && mins[k] <= fog.bounds[1][k])
                        })
                        .map_or(0, |(i, _)| i as i32)
                }
            };

            self.back_end_data.polys[self.scene.num_polys] = SrfPoly {
                h_shader,
                fog_index,
                first_vert,
                num_verts,
            };
            self.scene.num_polys += 1;
            self.scene.num_poly_verts += num_verts;
        }
        Ok(())
    }

    /// `RE_AddRefEntityToScene`. ERR_DROP for a bad `reType`.
    ///
    /// ioq3 fix: entities with a NaN origin are dropped (with a warning
    /// the first time).
    pub fn re_add_ref_entity_to_scene(&mut self, ent: &RefEntity) -> Q3Result<()> {
        static NAN_WARNED: AtomicBool = AtomicBool::new(false);

        if !self.tr.registered {
            return Ok(());
        }
        // id bug 402: the last entity number is the world's sort key
        if self.scene.num_entities >= ENTITYNUM_WORLD as usize
            || self.scene.num_entities >= self.back_end_data.entities.len()
        {
            return Ok(());
        }
        if ent.origin.0.iter().any(|v| v.is_nan()) {
            if !NAN_WARNED.swap(true, Ordering::Relaxed) {
                com_printf!(
                    "WARNING: RE_AddRefEntityToScene passed a refEntity which has an origin with a NaN component\n"
                );
            }
            return Ok(());
        }
        if ent.re_type < 0 || ent.re_type >= RT_MAX_REF_ENTITY_TYPE {
            drop_error!("RE_AddRefEntityToScene: bad reType {}", ent.re_type);
        }

        let e = &mut self.back_end_data.entities[self.scene.num_entities];
        e.e = *ent;
        e.lighting_calculated = false;

        self.scene.num_entities += 1;
        Ok(())
    }

    /// `RE_AddDynamicLightToScene`.
    fn re_add_dynamic_light_to_scene(
        &mut self,
        org: Vec3,
        intensity: f32,
        r: f32,
        g: f32,
        b: f32,
        additive: bool,
    ) {
        if !self.tr.registered {
            return;
        }
        if self.scene.num_dlights >= self.back_end_data.dlights.len() {
            return;
        }
        if intensity <= 0.0 {
            return;
        }
        // these cards don't have the correct blend mode
        let hw = self.gl_config.hardware_type;
        if hw == GLHW_RIVA128 || hw == GLHW_PERMEDIA2 {
            return;
        }
        self.back_end_data.dlights[self.scene.num_dlights] = Dlight {
            origin: org,
            color: Vec3::new(r, g, b),
            radius: intensity,
            additive,
            ..self.back_end_data.dlights[self.scene.num_dlights]
        };
        self.scene.num_dlights += 1;
    }

    /// `RE_AddLightToScene`.
    pub fn re_add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.re_add_dynamic_light_to_scene(org, intensity, r, g, b, false);
    }

    /// `RE_AddAdditiveLightToScene`.
    pub fn re_add_additive_light_to_scene(
        &mut self,
        org: Vec3,
        intensity: f32,
        r: f32,
        g: f32,
        b: f32,
    ) {
        self.re_add_dynamic_light_to_scene(org, intensity, r, g, b, true);
    }

    /// `RE_RenderScene`: renders the scene into `fd`'s viewport (a 3D view
    /// into part of the window, possibly with more views for mirrors).
    /// ERR_DROP without a world model unless `RDF_NOWORLDMODEL`.
    ///
    /// ioq3 fix: `floatTime` is computed in double precision.
    pub fn re_render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()> {
        if !self.tr.registered {
            return Ok(());
        }
        if self.cvars.r_norefresh.integer() != 0 {
            return Ok(());
        }

        let start_time = self.milliseconds();

        if self.tr.world.is_none() && fd.rdflags & RDF_NOWORLDMODEL == 0 {
            drop_error!("R_RenderScene: NULL worldmodel");
        }
        // our extension: the world's static props join the scene
        if fd.rdflags & RDF_NOWORLDMODEL == 0 {
            self.r_add_props()?;
        }

        let rd = &mut self.tr.refdef;
        rd.text = fd.text;
        rd.x = fd.x;
        rd.y = fd.y;
        rd.width = fd.width;
        rd.height = fd.height;
        rd.fov_x = fd.fov_x;
        rd.fov_y = fd.fov_y;
        rd.vieworg = fd.vieworg;
        rd.viewaxis = fd.viewaxis;
        rd.time = fd.time;
        rd.rdflags = fd.rdflags;

        // copy the areamask and note if it changed, which forces a reset of
        // the visible leafs even if the view hasn't moved
        rd.areamask_modified = false;
        if rd.rdflags & RDF_NOWORLDMODEL == 0 {
            let mut area_diff = 0u8;
            for i in 0..MAX_MAP_AREA_BYTES {
                area_diff |= rd.areamask[i] ^ fd.areamask[i];
                rd.areamask[i] = fd.areamask[i];
            }
            if area_diff != 0 {
                // a door just opened or something
                rd.areamask_modified = true;
            }
        }

        // derived info
        rd.float_time = rd.time as f64 * 0.001;

        let sc = self.scene;
        rd.num_draw_surfs = sc.first_scene_draw_surf;
        rd.first_entity = sc.first_scene_entity;
        rd.num_entities = sc.num_entities - sc.first_scene_entity;
        rd.first_dlight = sc.first_scene_dlight;
        rd.num_dlights = sc.num_dlights - sc.first_scene_dlight;
        rd.first_poly = sc.first_scene_poly;
        rd.num_polys = sc.num_polys - sc.first_scene_poly;

        // turn off dynamic lighting globally by clearing all the dlights if
        // it is disabled or vertex lighting is on
        if self.cvars.r_dynamiclight.integer() == 0
            || self.cvars.r_vertex_light.integer() == 1
            || self.gl_config.hardware_type == GLHW_PERMEDIA2
        {
            rd.num_dlights = 0;
        }

        // a frame may draw several scenes (3D view, 3D status bar models,
        // 3D menus): the flare code tells them apart, since a surface's
        // visibility may differ between them
        self.tr.frame_scene_num += 1;
        self.tr.scene_count += 1;

        // our extension: a few faces of the reflection probes first
        if rd.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) == 0 {
            self.r_capture_probes(com)?;
        }
        let rd = &mut self.tr.refdef;

        // the initial view; the refdef has 0-at-the-top y coordinates, GL
        // has 0 at the bottom
        let mut parms = ViewParms {
            viewport_x: rd.x,
            viewport_y: self.gl_config.vid_height - (rd.y + rd.height),
            viewport_width: rd.width,
            viewport_height: rd.height,
            is_portal: false,
            fov_x: rd.fov_x,
            fov_y: rd.fov_y,
            pvs_origin: fd.vieworg,
            ..ViewParms::default()
        };
        parms.ori.origin = fd.vieworg;
        parms.ori.axis = fd.viewaxis;

        self.r_render_view(com, &parms)?;

        // the next scene rendered in this frame tacks on after this one
        self.scene.first_scene_draw_surf = self.tr.refdef.num_draw_surfs;
        self.scene.first_scene_entity = self.scene.num_entities;
        self.scene.first_scene_dlight = self.scene.num_dlights;
        self.scene.first_scene_poly = self.scene.num_polys;

        self.tr.front_end_msec += self.milliseconds() - start_time;
        Ok(())
    }
}
