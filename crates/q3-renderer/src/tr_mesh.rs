//! Adding MD3 surfaces: LOD, culling, fog, shader/skin selection. Port of
//! `tr_mesh.c`. Group E.

use q3_client::refapi::{
    RDF_NOWORLDMODEL, RF_DEPTHHACK, RF_NOSHADOW, RF_SHADOW_PLANE, RF_THIRD_PERSON, RF_WRAP_FRAMES,
};
use q3_shared::com_dprintf;
use q3_shared::math::{Vec3, radius_from_bounds};

use crate::{
    CULL_CLIP, CULL_IN, CULL_OUT, Md3, ModelData, SurfaceRef, TrRefEntity, TrRenderer, myftol, sort,
};

impl TrRenderer {
    /// `ProjectRadius`: the projected size (in normalized device units) of
    /// a sphere of radius `r` at `location`; 0 if behind the view.
    fn project_radius(&self, r: f32, location: Vec3) -> f32 {
        let vp = &self.tr.view_parms;
        let c = vp.ori.axis[0].dot(vp.ori.origin);
        let dist = vp.ori.axis[0].dot(location) - c;

        if dist <= 0.0 {
            return 0.0;
        }

        let p = [0.0f32, r.abs(), -dist];
        let m = &vp.projection_matrix;
        let projected1 = p[0] * m[1] + p[1] * m[5] + p[2] * m[9] + m[13];
        let projected3 = p[0] * m[3] + p[1] * m[7] + p[2] * m[11] + m[15];

        let mut pr = projected1 / projected3;
        if pr > 1.0f32 {
            pr = 1.0f32;
        }
        pr
    }

    /// `R_CullModel`: culls the merged bounds of the entity's two frames.
    fn r_cull_model(&mut self, header: &Md3, ent: &TrRefEntity) -> i32 {
        // compute frame pointers
        let new_frame = &header.frames[ent.e.frame as usize];
        let old_frame = &header.frames[ent.e.oldframe as usize];

        // cull bounding sphere ONLY if this is not an upscaled entity
        if ent.e.non_normalized_axes == 0 {
            if ent.e.frame == ent.e.oldframe {
                match self.r_cull_local_point_and_radius(new_frame.local_origin, new_frame.radius) {
                    CULL_OUT => {
                        self.tr.pc.c_sphere_cull_md3_out += 1;
                        return CULL_OUT;
                    }
                    CULL_IN => {
                        self.tr.pc.c_sphere_cull_md3_in += 1;
                        return CULL_IN;
                    }
                    CULL_CLIP => self.tr.pc.c_sphere_cull_md3_clip += 1,
                    _ => {}
                }
            } else {
                let sphere_cull =
                    self.r_cull_local_point_and_radius(new_frame.local_origin, new_frame.radius);
                let sphere_cull_b = if std::ptr::eq(new_frame, old_frame) {
                    sphere_cull
                } else {
                    self.r_cull_local_point_and_radius(old_frame.local_origin, old_frame.radius)
                };

                if sphere_cull == sphere_cull_b {
                    if sphere_cull == CULL_OUT {
                        self.tr.pc.c_sphere_cull_md3_out += 1;
                        return CULL_OUT;
                    } else if sphere_cull == CULL_IN {
                        self.tr.pc.c_sphere_cull_md3_in += 1;
                        return CULL_IN;
                    } else {
                        self.tr.pc.c_sphere_cull_md3_clip += 1;
                    }
                }
            }
        }

        // calculate a bounding box in the current coordinate system
        let mut bounds = [Vec3::ZERO; 2];
        for i in 0..3 {
            bounds[0][i] = if old_frame.bounds[0][i] < new_frame.bounds[0][i] {
                old_frame.bounds[0][i]
            } else {
                new_frame.bounds[0][i]
            };
            bounds[1][i] = if old_frame.bounds[1][i] > new_frame.bounds[1][i] {
                old_frame.bounds[1][i]
            } else {
                new_frame.bounds[1][i]
            };
        }

        match self.r_cull_local_box(&bounds) {
            CULL_IN => {
                self.tr.pc.c_box_cull_md3_in += 1;
                CULL_IN
            }
            CULL_CLIP => {
                self.tr.pc.c_box_cull_md3_clip += 1;
                CULL_CLIP
            }
            _ => {
                self.tr.pc.c_box_cull_md3_out += 1;
                CULL_OUT
            }
        }
    }

    /// `R_ComputeLOD`: the lod of `tr.current_model` to draw `ent` with
    /// (from the projected radius of its frame, `r_lodscale` and
    /// `r_lodbias`).
    pub fn r_compute_lod(&self, ent: &TrRefEntity) -> usize {
        let Some(model) = self.tr.current_model.map(|m| &self.tr.models[m]) else {
            return 0;
        };
        let num_lods = model.num_lods as i32;
        let mut lod: i32;

        if num_lods < 2 {
            // model has only 1 LOD level, skip computations and bias
            lod = 0;
        } else {
            // multiple LODs exist, so compute projected bounding sphere
            // and use that as a criteria for selecting LOD
            let frame = match &model.data {
                ModelData::Mesh(lods) => lods[0].frames.get(ent.e.frame as usize),
                _ => None,
            };
            let radius = frame.map_or(0.0, |f| radius_from_bounds(f.bounds[0], f.bounds[1]));

            let projected_radius = self.project_radius(radius, ent.e.origin);
            let mut flod = if projected_radius != 0.0 {
                let mut lodscale = self.cvars.r_lodscale.value();
                if lodscale > 20.0 {
                    lodscale = 20.0;
                }
                1.0f32 - projected_radius * lodscale
            } else {
                // object intersects near view plane, e.g. view weapon
                0.0
            };

            flod *= num_lods as f32;
            lod = myftol(flod);

            if lod < 0 {
                lod = 0;
            } else if lod >= num_lods {
                lod = num_lods - 1;
            }
        }

        lod += self.cvars.r_lodbias.integer();

        if lod >= num_lods {
            lod = num_lods - 1;
        }
        if lod < 0 {
            lod = 0;
        }
        lod as usize
    }

    /// `R_ComputeFogNum`: the first fog volume the bounding sphere of
    /// `ent`'s frame touches (0 = none).
    pub fn r_compute_fog_num(&self, header: &Md3, ent: &TrRefEntity) -> i32 {
        if self.tr.refdef.rdflags & RDF_NOWORLDMODEL != 0 {
            return 0;
        }
        let Some(world) = self.tr.world.as_deref() else {
            return 0;
        };

        // FIXME: non-normalized axis issues
        let md3_frame = &header.frames[ent.e.frame as usize];
        let local_origin = ent.e.origin + md3_frame.local_origin;
        for (i, fog) in world.fogs.iter().enumerate().skip(1) {
            let mut j = 0;
            while j < 3 {
                if local_origin[j] - md3_frame.radius >= fog.bounds[1][j] {
                    break;
                }
                if local_origin[j] + md3_frame.radius <= fog.bounds[0][j] {
                    break;
                }
                j += 1;
            }
            if j == 3 {
                return i as i32;
            }
        }
        0
    }

    /// `R_AddMD3Surfaces`: the surfaces of scene entity `ent` (an index
    /// into `back_end_data.entities`; it is `tr.current_entity`, and its
    /// model is `tr.current_model`).
    pub fn r_add_md3_surfaces(&mut self, ent: usize) {
        let Some(model_index) = self.tr.current_model else {
            return;
        };
        let lods = match &self.tr.models[model_index].data {
            ModelData::Mesh(lods) if !lods.is_empty() => lods.clone(),
            _ => return,
        };

        // don't add third_person objects if not in a portal
        let personal_model = {
            let e = &self.back_end_data.entities[ent].e;
            e.renderfx & RF_THIRD_PERSON != 0 && !self.tr.view_parms.is_portal
        };

        let num_frames = lods[0].frames.len() as i32;
        {
            let model_name = &self.tr.models[model_index].name;
            let e = &mut self.back_end_data.entities[ent].e;
            if e.renderfx & RF_WRAP_FRAMES != 0 {
                e.frame %= num_frames;
                e.oldframe %= num_frames;
            }

            // Validate the frames so there is no chance of a crash.
            // This will write directly into the entity structure, so
            // when the surfaces are rendered, they don't need to be
            // range checked again.
            if e.frame >= num_frames || e.frame < 0 || e.oldframe >= num_frames || e.oldframe < 0 {
                com_dprintf!(
                    "R_AddMD3Surfaces: no such frame {} to {} for '{}'\n",
                    e.oldframe,
                    e.frame,
                    model_name
                );
                e.frame = 0;
                e.oldframe = 0;
            }
        }

        // compute LOD
        let ent_copy = self.back_end_data.entities[ent];
        let lod = self.r_compute_lod(&ent_copy).min(lods.len() - 1);
        let header = lods[lod].clone();

        // the lods may have fewer frames than lod 0 (not in valid models)
        if ent_copy.e.frame as usize >= header.frames.len()
            || ent_copy.e.oldframe as usize >= header.frames.len()
        {
            let e = &mut self.back_end_data.entities[ent].e;
            e.frame = 0;
            e.oldframe = 0;
        }
        let ent_copy = self.back_end_data.entities[ent];

        // cull the entire model if merged bounding box of both frames
        // is outside the view frustum.
        let cull = self.r_cull_model(&header, &ent_copy);
        if cull == CULL_OUT {
            return;
        }

        // set up lighting now that we know we aren't culled
        let shadows = self.cvars.r_shadows.integer();
        if !personal_model || shadows > 1 {
            self.r_setup_entity_lighting(ent);
        }

        // see if we are in a fog volume
        let fog_num = self.r_compute_fog_num(&header, &ent_copy);

        // draw all surfaces
        let e = &ent_copy.e;
        for (i, surface) in header.surfaces.iter().enumerate() {
            let shader = if e.custom_shader != 0 {
                self.r_get_shader_by_handle(e.custom_shader)
            } else if e.custom_skin > 0 && (e.custom_skin as usize) < self.tr.skins.len() {
                let skin = self.r_get_skin_by_handle(e.custom_skin);

                // match the surface name to something in the skin file
                let mut shader = self.tr.default_shader;
                // the names have both been lowercased
                if let Some(s) = skin.surfaces.iter().find(|s| s.name == surface.name) {
                    shader = s.shader;
                }
                if shader == self.tr.default_shader {
                    com_dprintf!(
                        "WARNING: no shader for surface {} in skin {}\n",
                        surface.name,
                        skin.name
                    );
                } else if self.tr.shaders[shader].default_shader {
                    com_dprintf!(
                        "WARNING: shader {} in skin {} not found\n",
                        self.tr.shaders[shader].name,
                        skin.name
                    );
                }
                shader
            } else if surface.shaders.is_empty() {
                self.tr.default_shader
            } else {
                // C's % can go negative for a negative skinNum (an out of
                // bounds read); wrap it instead
                let n = e.skin_num.rem_euclid(surface.shaders.len() as i32) as usize;
                surface.shaders[n].shader_index
            };

            let sref = SurfaceRef::Md3 {
                model: model_index as u16,
                lod: lod as u8,
                surface: i as u8,
            };
            let opaque = self.tr.shaders[shader].sort == sort::SS_OPAQUE;

            // we will add shadows even if the main object isn't visible in the view

            // stencil shadows can't do personal models unless I polyhedron clip
            if !personal_model
                && shadows == 2
                && fog_num == 0
                && e.renderfx & (RF_NOSHADOW | RF_DEPTHHACK) == 0
                && opaque
            {
                self.r_add_draw_surf(sref, self.tr.shadow_shader, 0, 0);
            }

            // projection shadows work fine with personal models
            if shadows == 3 && fog_num == 0 && e.renderfx & RF_SHADOW_PLANE != 0 && opaque {
                self.r_add_draw_surf(sref, self.tr.projection_shadow_shader, 0, 0);
            }

            // don't add third_person objects if not viewing through a portal
            if !personal_model {
                self.r_add_draw_surf(sref, shader, fog_num, 0);
            }
        }
    }
}
