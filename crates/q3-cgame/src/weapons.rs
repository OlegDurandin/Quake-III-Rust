//! Events and effects dealing with weapons (port of
//! `code/cgame/cg_weapons.c`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::state::{EntityState, PlayerState};
use q3_shared::tr_types::RefEntity;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_RailTrail` (`ci` is the client index).
    pub fn rail_trail(&mut self, _imp: &mut dyn CgameImport, client: usize, start: Vec3, end: Vec3) -> Q3Result<()> {
        let start = start - Vec3([0., 0., 4.]);
        let (dir, len) = (end - start).normalized();
        let ci = self.cgs.clientinfo.get(client);
        let c1 = ci.map_or(Vec3([1.; 3]), |c| c.color1);
        let c2 = ci.map_or(Vec3([1.; 3]), |c| c.color2);
        let i = self.alloc_local_entity();
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_FADE_RGB;
        e.color = [c1[0] * 0.75, c1[1] * 0.75, c1[2] * 0.75, 1.];
        e.start_time = self.cg.time;
        e.end_time = e.start_time + self.cv.cg_rail_trail_time.integer.max(1);
        let shift = if self.cv.cg_old_rail.integer != 0 {
            Vec3([0., 0., -8.])
        } else {
            Vec3::ZERO
        };
        e.ref_entity = RefEntity {
            re_type: q3_shared::tr_types::RT_RAIL_CORE,
            shader_time: self.cg.time as f32 * 0.001,
            origin: start + shift,
            oldorigin: end + shift,
            axis: q3_shared::math::AXIS_DEFAULT,
            custom_shader: self.cgs.media.rail_core_shader,
            shader_rgba: [(c1[0] * 255.) as u8, (c1[1] * 255.) as u8, (c1[2] * 255.) as u8, 255],
            ..Default::default()
        };
        if self.cv.cg_old_rail.integer == 0 {
            let up = q3_shared::math::perpendicular_vector(dir);
            for d in (0..len.min(131072.).ceil() as i32).step_by(10) {
                let radial = q3_shared::math::rotate_point_around_vector(dir, up, ((180 + 2 * d) % 360) as f32);
                let ring = self.smoke_puff(
                    start + dir * (20. + d as f32) + radial * 4.,
                    radial * 6.,
                    1.1,
                    c2[0],
                    c2[1],
                    c2[2],
                    1.,
                    (600 + d / 2) as f32,
                    self.cg.time,
                    0,
                    LEF_PUFF_DONT_SCALE,
                    self.cgs.media.rail_rings_shader,
                );
                let ring = &mut self.local_ents.ents[ring];
                ring.radius = 0.;
                ring.ref_entity.rotation = 0.;
            }
        }
        Ok(())
    }

    /// `weaponInfo_t.missileTrailFunc( cent, &cg_weapons[weapon] )`.
    pub fn run_missile_trail(&mut self, imp: &mut dyn CgameImport, cent: usize, weapon: usize) -> Q3Result<()> {
        if self.cv.cg_no_projectile_trail.integer != 0 {
            return Ok(());
        }
        let c = &mut self.cg_entities[cent];
        let tr = c.current_state.pos;
        let time = self.cg.time;
        let previous = c.trail_time.max(tr.tr_time).max(time - 2000);
        c.trail_time = time;
        if tr.tr_type == q3_shared::state::tr_type::STATIONARY {
            return Ok(());
        }
        if weapon as i32 == q3_bg::WP_PLASMAGUN {
            if self.cv.cg_old_plasma.integer != 0 {
                return Ok(());
            }
            let axes = q3_shared::math::angles_to_axis(c.lerp_angles);
            let origin = q3_bg::bg_evaluate_trajectory(&tr, time)? + (axes[0] + axes[1] + axes[2]) * 2.;
            let water = self.point_contents(imp, origin, -1)? & q3_shared::surfaceflags::CONTENTS_WATER != 0;
            let velocity = axes[0] * (60. - 120. * self.crandom())
                + axes[1] * (40. - 80. * self.crandom())
                + axes[2] * (100. - 200. * self.crandom());
            let i = self.smoke_puff(
                origin,
                velocity * if water { 0.1 } else { 1. },
                0.25,
                0.12,
                0.12,
                0.2,
                0.25,
                600.,
                time,
                0,
                LEF_TUMBLE,
                self.cgs.media.rail_rings_shader,
            );
            let angles = Vec3([
                (self.rand() & 31) as f32,
                (self.rand() & 31) as f32,
                (self.rand() & 31) as f32,
            ]);
            let p = &mut self.local_ents.ents[i];
            p.angles = q3_shared::state::Trajectory {
                tr_type: q3_shared::state::tr_type::LINEAR,
                tr_time: time,
                tr_base: angles,
                tr_delta: Vec3([1., 0.5, 0.]),
                ..Default::default()
            };
            p.pos.tr_type = q3_shared::state::tr_type::GRAVITY;
            p.radius = 0.;
            p.ref_entity.rotation = 0.;
            p.ref_entity.shader_rgba = [37, 37, 63, 63];
            return Ok(());
        }
        let (duration, radius) = match weapon as i32 {
            q3_bg::WP_GRENADE_LAUNCHER => (700., 32.),
            q3_bg::WP_ROCKET_LAUNCHER => (2000., 64.),
            _ => return Ok(()),
        };
        let origin = q3_bg::bg_evaluate_trajectory(&tr, time)?;
        let contents = imp.cm_point_contents(origin, 0)?;
        if contents & q3_shared::surfaceflags::MASK_WATER != 0 {
            let start = q3_bg::bg_evaluate_trajectory(&tr, previous)?;
            if contents & imp.cm_point_contents(start, 0)? & q3_shared::surfaceflags::CONTENTS_WATER != 0 {
                self.bubble_trail(imp, start, origin, 8.)?;
            }
            return Ok(());
        }
        for t in ((previous / 50 + 1) * 50..=time).step_by(50) {
            let pos = q3_bg::bg_evaluate_trajectory(&tr, t)?;
            let puff = self.smoke_puff(
                pos,
                Vec3::ZERO,
                radius,
                1.,
                1.,
                1.,
                0.33,
                duration,
                t,
                0,
                0,
                self.cgs.media.smoke_puff_shader,
            );
            self.local_ents.ents[puff].le_type = LE_SCALE_FADE;
        }
        Ok(())
    }

    /// `CG_GrappleTrail`.
    pub fn grapple_trail(&mut self, imp: &mut dyn CgameImport, cent: usize, _weapon: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        if let Some(owner) = self.cg_entities.get(c.current_state.other_entity_num as usize) {
            let start =
                owner.lerp_origin + Vec3([0., 0., 26.]) - q3_shared::math::angles_to_axis(owner.lerp_angles)[2] * 6.;
            if (start - c.lerp_origin).length() > 64. {
                imp.r_add_ref_entity_to_scene(&RefEntity {
                    re_type: q3_shared::tr_types::RT_LIGHTNING,
                    origin: start,
                    oldorigin: c.lerp_origin,
                    custom_shader: self.cgs.media.lightning_shader,
                    ..Default::default()
                })?;
            }
        }
        Ok(())
    }

    /// `CG_RegisterWeapon`: the server says this item is used on this
    /// level.
    pub fn register_weapon(&mut self, imp: &mut dyn CgameImport, weapon_num: i32) -> Q3Result<()> {
        let Some(info) = self.cg_weapons.get_mut(weapon_num as usize) else {
            return Ok(());
        };
        if !(1..q3_bg::WP_NUM_WEAPONS).contains(&weapon_num) || info.registered {
            return Ok(());
        }
        let item = q3_bg::bg_find_item_for_weapon(weapon_num)?;
        if let Some(path) = item.world_model[0] {
            info.weapon_model = imp.r_register_model(path)?;
            let (mins, maxs) = imp.r_model_bounds(info.weapon_model);
            info.weapon_midpoint = (mins + maxs) * 0.5;
            let base = path.trim_end_matches(".md3");
            if matches!(weapon_num, q3_bg::WP_MACHINEGUN | q3_bg::WP_GAUNTLET | q3_bg::WP_BFG) {
                info.barrel_model = imp.r_register_model(&format!("{base}_barrel.md3"))?;
            }
            info.flash_model = imp.r_register_model(&format!("{base}_flash.md3"))?;
            info.hands_model = imp.r_register_model(&format!("{base}_hand.md3"))?;
        }
        let (shot, missile) = match weapon_num {
            q3_bg::WP_MACHINEGUN => ("sound/weapons/machinegun/machgf1b.wav", ""),
            q3_bg::WP_ROCKET_LAUNCHER => ("sound/weapons/rocket/rocklf1a.wav", "models/ammo/rocket/rocket.md3"),
            q3_bg::WP_RAILGUN => ("sound/weapons/railgun/railgf1a.wav", ""),
            q3_bg::WP_SHOTGUN => ("sound/weapons/shotgun/sshotf1b.wav", ""),
            q3_bg::WP_PLASMAGUN => ("sound/weapons/plasma/hyprbf1a.wav", ""),
            q3_bg::WP_GRENADE_LAUNCHER => ("sound/weapons/grenade/grenlf1a.wav", "models/ammo/grenade1.md3"),
            q3_bg::WP_BFG => ("sound/weapons/bfg/bfg_fire.wav", "models/weaphits/bfg.md3"),
            q3_bg::WP_LIGHTNING => ("sound/weapons/lightning/lg_fire.wav", ""),
            q3_bg::WP_GAUNTLET => ("sound/weapons/melee/fstatck.wav", ""),
            q3_bg::WP_GRAPPLING_HOOK => ("", "models/ammo/rocket/rocket.md3"),
            _ => ("", ""),
        };
        if !shot.is_empty() {
            info.flash_sound[0] = imp.s_register_sound(shot, false)?;
        }
        if weapon_num == q3_bg::WP_MACHINEGUN {
            for i in 1..4 {
                info.flash_sound[i] =
                    imp.s_register_sound(&format!("sound/weapons/machinegun/machgf{}b.wav", i + 1), false)?;
            }
        }
        info.flash_dlight_color = Vec3(match weapon_num {
            q3_bg::WP_LIGHTNING | q3_bg::WP_PLASMAGUN | q3_bg::WP_GAUNTLET | q3_bg::WP_GRAPPLING_HOOK => [0.6, 0.6, 1.],
            q3_bg::WP_ROCKET_LAUNCHER | q3_bg::WP_GRENADE_LAUNCHER => [1., 0.75, 0.],
            q3_bg::WP_RAILGUN => [1., 0.5, 0.],
            q3_bg::WP_BFG => [1., 0.7, 1.],
            _ => [1., 1., 0.],
        });
        let hum = match weapon_num {
            q3_bg::WP_RAILGUN => "sound/weapons/railgun/rg_hum.wav",
            q3_bg::WP_BFG => "sound/weapons/bfg/bfg_hum.wav",
            q3_bg::WP_LIGHTNING | q3_bg::WP_GRAPPLING_HOOK => "sound/weapons/melee/fsthum.wav",
            _ => "",
        };
        if !hum.is_empty() {
            info.ready_sound = imp.s_register_sound(hum, false)?;
        }
        if matches!(weapon_num, q3_bg::WP_GAUNTLET | q3_bg::WP_GRAPPLING_HOOK) {
            info.firing_sound = imp.s_register_sound("sound/weapons/melee/fstrun.wav", false)?;
        }
        if weapon_num == q3_bg::WP_LIGHTNING {
            info.firing_sound = imp.s_register_sound("sound/weapons/lightning/lg_hum.wav", false)?;
        }
        if !missile.is_empty() {
            info.missile_model = imp.r_register_model(missile)?;
        }
        let flight = match weapon_num {
            q3_bg::WP_ROCKET_LAUNCHER | q3_bg::WP_BFG => "sound/weapons/rocket/rockfly.wav",
            q3_bg::WP_PLASMAGUN => "sound/weapons/plasma/lasfly.wav",
            _ => "",
        };
        if !flight.is_empty() {
            info.missile_sound = imp.s_register_sound(flight, false)?;
        }
        if let Some(icon) = item.icon {
            info.weapon_icon = imp.r_register_shader_no_mip(icon)?;
        }
        if let Some(ammo) = q3_bg::BG_ITEMLIST
            .iter()
            .find(|i| i.gi_type == q3_bg::IT_AMMO && i.gi_tag == weapon_num)
        {
            if let Some(path) = ammo.world_model[0] {
                info.ammo_model = imp.r_register_model(path)?;
            }
            if let Some(icon) = ammo.icon {
                info.ammo_icon = imp.r_register_shader_no_mip(icon)?;
            }
        }
        info.item = Some(item);
        info.registered = true;
        Ok(())
    }

    /// `CG_RegisterItemVisuals`: the server says this item is used on this
    /// level.
    pub fn register_item_visuals(&mut self, imp: &mut dyn CgameImport, item_num: usize) -> Q3Result<()> {
        let Some(item) = q3_bg::BG_ITEMLIST.get(item_num) else {
            return Ok(());
        };
        let info = &mut self.cg_items[item_num];
        if info.registered {
            return Ok(());
        }
        for (i, path) in item.world_model.iter().enumerate() {
            if let Some(path) = path {
                info.models[i] = imp.r_register_model(path)?;
            }
        }
        if let Some(icon) = item.icon {
            info.icon = imp.r_register_shader_no_mip(icon)?;
        }
        info.registered = true;
        Ok(())
    }

    fn add_weapon_with_powerups(&self, imp: &mut dyn CgameImport, entity: &RefEntity, powerups: i32) -> Q3Result<()> {
        let media = &self.cgs.media;
        if powerups & (1 << q3_bg::PW_INVIS) != 0 {
            return imp.r_add_ref_entity_to_scene(&RefEntity {
                custom_shader: media.invis_shader,
                ..*entity
            });
        }
        imp.r_add_ref_entity_to_scene(entity)?;
        for (powerup, shader) in [
            (q3_bg::PW_BATTLESUIT, media.battle_weapon_shader),
            (q3_bg::PW_QUAD, media.quad_weapon_shader),
        ] {
            if powerups & (1 << powerup) != 0 {
                imp.r_add_ref_entity_to_scene(&RefEntity {
                    custom_shader: shader,
                    ..*entity
                })?;
            }
        }
        Ok(())
    }

    /// `CG_AddPlayerWeapon`: used for both the view weapon (`ps` is valid)
    /// and the world model of other characters (`ps` is `None`). The main
    /// player will have this called for BOTH cases, so effects like light
    /// and sound should only be done on the world model case.
    pub fn add_player_weapon(
        &mut self,
        imp: &mut dyn CgameImport,
        parent: &RefEntity,
        ps: Option<&PlayerState>,
        cent: usize,
        _team: i32,
    ) -> Q3Result<()> {
        let state = self.cg_entities[cent].current_state;
        let weapon = ps.map_or(state.weapon, |ps| ps.weapon);
        self.register_weapon(imp, weapon)?;
        let Some(w) = self
            .cg_weapons
            .get(weapon as usize)
            .copied()
            .filter(|w| w.weapon_model != 0)
        else {
            return Ok(());
        };
        let mut gun = RefEntity {
            h_model: w.weapon_model,
            renderfx: parent.renderfx,
            lighting_origin: parent.lighting_origin,
            shadow_plane: parent.shadow_plane,
            shader_rgba: [255; 4],
            ..Default::default()
        };
        if let Some(ps) = ps.filter(|ps| ps.weapon == q3_bg::WP_RAILGUN && ps.weaponstate == q3_bg::WEAPON_FIRING) {
            let refire = (255. * (1. - ps.weapon_time as f32 / 1500.)) as u8;
            gun.shader_rgba = [refire, 0, refire, 0];
        }
        self.position_entity_on_tag(imp, &mut gun, parent, parent.h_model, "tag_weapon");
        self.add_weapon_with_powerups(imp, &gun, state.powerups)?;
        let firing = ps.map_or(state.e_flags, |ps| ps.e_flags) & q3_bg::EF_FIRING != 0;
        if w.barrel_model != 0 {
            let pe = &mut self.cg_entities[cent].pe;
            let elapsed = (self.cg.time - pe.barrel_time).max(0) as f32;
            let angle = pe.barrel_angle
                + if pe.barrel_spinning {
                    elapsed * 0.9
                } else {
                    let t = elapsed.min(1000.);
                    t * 0.5 * (0.9 + (1000. - t) / 1000.)
                };
            if pe.barrel_spinning != firing {
                pe.barrel_spinning = firing;
                pe.barrel_time = self.cg.time;
                pe.barrel_angle = angle.rem_euclid(360.);
            }
            let mut barrel = RefEntity {
                h_model: w.barrel_model,
                axis: q3_shared::math::angles_to_axis(Vec3([0., 0., angle])),
                ..gun
            };
            self.position_rotated_entity_on_tag(imp, &mut barrel, &gun, gun.h_model, "tag_barrel");
            self.add_weapon_with_powerups(imp, &barrel, state.powerups)?;
        }

        let owner = ps.map_or(state.number, |ps| ps.client_num);
        let continuous = firing
            && matches!(
                weapon,
                q3_bg::WP_LIGHTNING | q3_bg::WP_GAUNTLET | q3_bg::WP_GRAPPLING_HOOK
            );
        self.cg_entities[cent].pe.lightning_firing = i32::from(firing && weapon == q3_bg::WP_LIGHTNING);
        let loop_sound = if firing && w.firing_sound != 0 {
            w.firing_sound
        } else {
            w.ready_sound
        };
        if ps.is_none() && loop_sound != 0 {
            imp.s_add_looping_sound(owner, self.cg_entities[cent].lerp_origin, Vec3::ZERO, loop_sound)?;
        }
        let muzzle_time = self.cg_entities.get(owner as usize).map_or(0, |c| c.muzzle_flash_time);
        if !continuous && (muzzle_time <= 0 || self.cg.time - muzzle_time > 20) {
            return Ok(());
        }
        if w.flash_model == 0 {
            return Ok(());
        }
        let mut flash = RefEntity {
            h_model: w.flash_model,
            renderfx: parent.renderfx,
            shadow_plane: parent.shadow_plane,
            lighting_origin: parent.lighting_origin,
            axis: q3_shared::math::angles_to_axis(Vec3([0., 0., self.crandom() * 10.])),
            ..Default::default()
        };
        if weapon == q3_bg::WP_RAILGUN
            && let Some(ci) = self.cgs.clientinfo.get(state.client_num as usize)
        {
            for i in 0..3 {
                flash.shader_rgba[i] = (255. * ci.color1[i]) as u8;
            }
        }
        self.position_rotated_entity_on_tag(imp, &mut flash, &gun, gun.h_model, "tag_flash");
        imp.r_add_ref_entity_to_scene(&flash)?;
        if ps.is_none() && cent == PREDICTED_ENTITY && !self.cg.rendering_third_person {
            return Ok(());
        }
        let Vec3([r, g, b]) = w.flash_dlight_color;
        imp.r_add_light_to_scene(flash.origin, 300. + (self.rand() & 31) as f32, r, g, b);
        if weapon == q3_bg::WP_LIGHTNING {
            self.lightning_bolt(imp, owner, flash.origin)?;
        }
        Ok(())
    }

    fn lightning_bolt(&mut self, imp: &mut dyn CgameImport, owner: i32, origin: Vec3) -> Q3Result<()> {
        let local = owner == self.cg.predicted_player_state.client_num;
        let Some(c) = self.cg_entities.get(owner as usize) else {
            return Ok(());
        };
        let (position, mut angles) = if local && !c.current_valid {
            (self.snap().ps.origin, self.snap().ps.viewangles)
        } else {
            (c.lerp_origin, c.lerp_angles)
        };
        if local {
            for i in 0..3 {
                angles[i] = q3_shared::math::lerp_angle(
                    angles[i],
                    self.cg.refdef_view_angles[i],
                    self.cv.cg_true_lightning.value,
                );
            }
        }
        let forward = q3_shared::math::angles_to_axis(angles)[0];
        let start = position + Vec3([0., 0., q3_bg::DEFAULT_VIEWHEIGHT as f32]) + forward * 14.;
        let hit = self.trace(
            imp,
            start,
            Vec3::ZERO,
            Vec3::ZERO,
            start + forward * q3_bg::LIGHTNING_RANGE as f32,
            owner,
            q3_shared::surfaceflags::MASK_SHOT,
        )?;
        imp.r_add_ref_entity_to_scene(&RefEntity {
            re_type: q3_shared::tr_types::RT_LIGHTNING,
            origin,
            oldorigin: hit.endpos,
            custom_shader: self.cgs.media.lightning_shader,
            ..Default::default()
        })?;
        if hit.fraction < 1. {
            let angles = Vec3([self.random() * 360., self.random() * 360., self.random() * 360.]);
            imp.r_add_ref_entity_to_scene(&RefEntity {
                h_model: self.cgs.media.lightning_explosion_model,
                origin: hit.endpos - (hit.endpos - origin).normalized().0 * 16.,
                axis: q3_shared::math::angles_to_axis(angles),
                ..Default::default()
            })?;
        }
        Ok(())
    }

    /// `CG_AddViewWeapon`: add the weapon, and flash for the player's view.
    pub fn add_view_weapon(&mut self, imp: &mut dyn CgameImport, ps: &PlayerState) -> Q3Result<()> {
        if ps.pm_type != q3_bg::PM_NORMAL || ps.weapon <= 0 {
            return Ok(());
        }
        if self.cv.cg_draw_gun.integer == 0 {
            if ps.weapon == q3_bg::WP_LIGHTNING && ps.e_flags & q3_bg::EF_FIRING != 0 {
                self.lightning_bolt(
                    imp,
                    ps.client_num,
                    self.cg.refdef.vieworg - self.cg.refdef.viewaxis[2] * 8.,
                )?;
            }
            return Ok(());
        }
        self.register_weapon(imp, ps.weapon)?;
        let Some(w) = self.cg_weapons.get(ps.weapon as usize) else {
            return Ok(());
        };
        if w.weapon_model == 0 {
            return Ok(());
        }
        let rd = &self.cg.refdef;
        let mut origin = rd.vieworg
            + rd.viewaxis[0] * self.cv.cg_gun_x.value
            + rd.viewaxis[1] * self.cv.cg_gun_y.value
            + rd.viewaxis[2] * (self.cv.cg_gun_z.value - 0.2 * (rd.fov_x - 90.).max(0.));
        let speed = self.cg.xyspeed;
        let bob = self.cg.bobfracsin * speed;
        let signed = if self.cg.bobcycle & 1 != 0 { -bob } else { bob };
        let drift = (speed + 40.) * (self.cg.time as f32 * 0.001).sin() * 0.01;
        let angles =
            self.cg.refdef_view_angles + Vec3([bob * 0.005 + drift, signed * 0.01 + drift, signed * 0.005 + drift]);
        let delta = (self.cg.time - self.cg.land_time).max(0);
        let fraction = if delta < LAND_DEFLECT_TIME {
            delta as f32 / LAND_DEFLECT_TIME as f32
        } else {
            ((LAND_DEFLECT_TIME + LAND_RETURN_TIME - delta) as f32 / LAND_RETURN_TIME as f32).max(0.)
        };
        origin[2] += self.cg.land_change * 0.25 * fraction;
        let hands = q3_shared::tr_types::RefEntity {
            origin,
            oldorigin: origin,
            axis: q3_shared::math::angles_to_axis(angles),
            h_model: w.hands_model,
            renderfx: q3_shared::tr_types::RF_DEPTHHACK
                | q3_shared::tr_types::RF_FIRST_PERSON
                | q3_shared::tr_types::RF_MINLIGHT,
            ..Default::default()
        };
        let mut hands = hands;
        if let Some(ci) = self.cgs.clientinfo.get(ps.client_num as usize) {
            let torso = &self.cg_entities[PREDICTED_ENTITY].pe.torso;
            let hand_frame = |frame| {
                for (anim, count, base) in [
                    (q3_bg::TORSO_DROP, 9, 6),
                    (q3_bg::TORSO_ATTACK, 6, 1),
                    (q3_bg::TORSO_ATTACK2, 6, 1),
                ] {
                    let a = ci.animations[anim as usize];
                    let offset = frame - a.first_frame;
                    if a.num_frames > 0 && (0..count).contains(&offset) {
                        return base + offset;
                    }
                }
                0
            };
            hands.frame = hand_frame(torso.frame);
            hands.oldframe = hand_frame(torso.old_frame);
            hands.backlerp = torso.backlerp;
        }
        self.add_player_weapon(imp, &hands, Some(ps), PREDICTED_ENTITY, ps.persistant[q3_bg::PERS_TEAM])
    }

    /// `CG_DrawWeaponSelect`.
    pub fn draw_weapon_select(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let Some(color) = self.fade_color(self.cg.weapon_select_time, 1400) else {
            return Ok(());
        };
        let ps = self.snap().ps;
        if ps.stats[q3_bg::STAT_HEALTH] <= 0 {
            return Ok(());
        }
        self.cg.item_pickup_time = 0;
        let owned = ps.stats[q3_bg::STAT_WEAPONS];
        let mut x = 320. - owned.count_ones() as f32 * 20.;
        imp.r_set_color(Some(color));
        for w in 1..q3_bg::WP_NUM_WEAPONS {
            if owned & (1 << w) == 0 {
                continue;
            }
            self.register_weapon(imp, w)?;
            self.draw_pic(imp, x, 380., 32., 32., self.cg_weapons[w as usize].weapon_icon);
            if w == self.cg.weapon_select {
                self.draw_pic(imp, x - 4., 376., 40., 40., self.cgs.media.select_shader);
            }
            if ps.ammo[w as usize] == 0 {
                self.draw_pic(imp, x, 380., 32., 32., self.cgs.media.noammo_shader);
            }
            x += 40.;
        }
        if let Some(name) = self
            .cg_weapons
            .get(self.cg.weapon_select as usize)
            .and_then(|w| w.item)
            .and_then(|i| i.pickup_name)
        {
            self.draw_big_string(imp, 320 - 8 * crate::drawtools::draw_strlen(name), 358, name, color[3]);
        }
        imp.r_set_color(None);
        Ok(())
    }

    /// `CG_NextWeapon_f`.
    pub fn next_weapon_f(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.cycle_weapon(1);
        Ok(())
    }

    /// `CG_PrevWeapon_f`.
    pub fn prev_weapon_f(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.cycle_weapon(-1);
        Ok(())
    }

    /// `CG_Weapon_f`.
    pub fn weapon_f(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cg.snap.is_none() || self.snap().ps.pm_flags & q3_bg::PMF_FOLLOW != 0 {
            return Ok(());
        }
        if let Ok(w) = imp.argv(1).parse::<i32>()
            && (1..q3_bg::WP_NUM_WEAPONS).contains(&w)
        {
            self.cg.weapon_select_time = self.cg.time;
            if self.snap().ps.stats[q3_bg::STAT_WEAPONS] & (1 << w) != 0 {
                self.cg.weapon_select = w;
            }
        }
        Ok(())
    }

    /// `CG_OutOfAmmoChange`: the current weapon has just run out of ammo.
    pub fn out_of_ammo_change(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.cg.weapon_select_time = self.cg.time;
        if let Some(w) = (1..q3_bg::WP_NUM_WEAPONS).rev().find(|&w| self.selectable(w)) {
            self.cg.weapon_select = w;
        }
        Ok(())
    }

    /// `CG_FireWeapon`: caused by an EV_FIRE_WEAPON event.
    pub fn fire_weapon(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = self.cg_entities[cent].current_state;
        let owner = if s.e_flags & q3_bg::EF_PLAYER_EVENT != 0 {
            s.other_entity_num
        } else {
            s.number
        };
        self.register_weapon(imp, s.weapon)?;
        let Some(w) = self.cg_weapons.get(s.weapon as usize).copied() else {
            return Ok(());
        };
        self.cg_entities[cent].muzzle_flash_time = self.cg.time;
        if let Some(c) = self.cg_entities.get_mut(owner as usize) {
            c.muzzle_flash_time = self.cg.time;
        }
        if s.weapon == q3_bg::WP_LIGHTNING && self.cg_entities[cent].pe.lightning_firing != 0 {
            return Ok(());
        }
        if s.powerups & (1 << q3_bg::PW_QUAD) != 0 {
            imp.s_start_sound(None, owner, CHAN_ITEM, self.cgs.media.quad_sound)?;
        }
        let count = w.flash_sound.iter().take_while(|&&h| h != 0).count();
        if count > 0 {
            let sound = w.flash_sound[self.rand() as usize % count];
            imp.s_start_sound(None, owner, CHAN_WEAPON, sound)?;
        }
        if self.cv.cg_brass_time.integer > 0 && matches!(s.weapon, q3_bg::WP_MACHINEGUN | q3_bg::WP_SHOTGUN) {
            let c = &self.cg_entities[cent];
            let axis = q3_shared::math::angles_to_axis(c.lerp_angles);
            let shotgun = s.weapon == q3_bg::WP_SHOTGUN;
            let origin = c.lerp_origin + axis[0] * 8. + axis[1] * if shotgun { 0. } else { -4. } + axis[2] * 24.;
            let water_scale = if self.point_contents(imp, origin, -1)? & q3_shared::surfaceflags::CONTENTS_WATER != 0 {
                0.1
            } else {
                1.
            };
            let brass_time = self.cv.cg_brass_time.integer;
            for shell in 0..if shotgun { 2 } else { 1 } {
                let (velocity, duration, offset, spin, bounce, model) = if shotgun {
                    let v = axis[0] * (60. + 60. * self.crandom())
                        + axis[1] * ((if shell == 0 { 40. } else { -40. }) + 10. * self.crandom())
                        + axis[2] * (100. + 50. * self.crandom());
                    (
                        v,
                        brass_time
                            .saturating_mul(3)
                            .saturating_add((brass_time as f32 * self.random()) as i32),
                        0,
                        1.,
                        0.3,
                        self.cgs.media.shotgun_brass_model,
                    )
                } else {
                    let v = axis[1] * (-50. + 40. * self.crandom()) + axis[2] * (100. + 50. * self.crandom());
                    (
                        v,
                        brass_time.saturating_add(((brass_time / 4) as f32 * self.random()) as i32),
                        self.rand() & 15,
                        2.,
                        0.4 * water_scale,
                        self.cgs.media.machinegun_brass_model,
                    )
                };
                let angles = Vec3(std::array::from_fn(|_| (self.rand() & 31) as f32));
                let i = self.alloc_local_entity();
                let e = &mut self.local_ents.ents[i];
                e.le_type = LE_FRAGMENT;
                e.start_time = self.cg.time;
                e.end_time = self.cg.time.saturating_add(duration);
                e.pos = q3_shared::state::Trajectory {
                    tr_type: q3_shared::state::tr_type::GRAVITY,
                    tr_time: self.cg.time - offset,
                    tr_base: origin,
                    tr_delta: velocity * water_scale,
                    ..Default::default()
                };
                e.angles = q3_shared::state::Trajectory {
                    tr_type: q3_shared::state::tr_type::LINEAR,
                    tr_time: self.cg.time,
                    tr_base: angles,
                    tr_delta: Vec3([spin, spin * 0.5, 0.]),
                    ..Default::default()
                };
                e.bounce_factor = bounce;
                e.le_flags = LEF_TUMBLE;
                e.le_bounce_sound_type = LEBS_BRASS;
                e.ref_entity = RefEntity {
                    origin,
                    h_model: model,
                    axis: q3_shared::math::AXIS_DEFAULT,
                    ..Default::default()
                };
            }
        }
        Ok(())
    }

    /// `CG_MissileHitWall`: caused by an EV_MISSILE_MISS event, or directly
    /// by local bullet tracing. `sound_type` is `IMPACTSOUND_*`.
    #[allow(clippy::too_many_arguments)]
    pub fn missile_hit_wall(
        &mut self,
        imp: &mut dyn CgameImport,
        weapon: i32,
        client_num: i32,
        origin: Vec3,
        dir: Vec3,
        _sound_type: i32,
    ) -> Q3Result<()> {
        use q3_bg::*;
        let roll = if matches!(weapon, WP_MACHINEGUN | WP_LIGHTNING) {
            self.rand() & 3
        } else {
            0
        };
        let m = &self.cgs.media;
        let (model, shader, mark, radius, sound, sprite, light, duration) = match weapon {
            WP_ROCKET_LAUNCHER => (
                m.dish_flash_model,
                m.rocket_explosion_shader,
                m.burn_mark_shader,
                64.,
                m.sfx_rockexp,
                true,
                300.,
                1000,
            ),
            WP_GRENADE_LAUNCHER => (
                m.dish_flash_model,
                m.grenade_explosion_shader,
                m.burn_mark_shader,
                64.,
                m.sfx_rockexp,
                true,
                300.,
                600,
            ),
            WP_BFG => (
                m.dish_flash_model,
                m.bfg_explosion_shader,
                m.burn_mark_shader,
                32.,
                m.sfx_rockexp,
                true,
                0.,
                600,
            ),
            WP_RAILGUN => (
                m.ring_flash_model,
                m.rail_explosion_shader,
                m.energy_mark_shader,
                24.,
                m.sfx_plasmaexp,
                false,
                0.,
                600,
            ),
            WP_PLASMAGUN => (
                m.ring_flash_model,
                m.plasma_explosion_shader,
                m.energy_mark_shader,
                16.,
                m.sfx_plasmaexp,
                false,
                0.,
                600,
            ),
            WP_LIGHTNING => (
                0,
                0,
                m.hole_mark_shader,
                12.,
                [m.sfx_lghit2, m.sfx_lghit2, m.sfx_lghit1, m.sfx_lghit3][roll as usize],
                false,
                0.,
                600,
            ),
            WP_SHOTGUN => (
                m.bullet_flash_model,
                m.bullet_explosion_shader,
                m.bullet_mark_shader,
                4.,
                0,
                false,
                0.,
                600,
            ),
            WP_MACHINEGUN => (
                m.bullet_flash_model,
                m.bullet_explosion_shader,
                m.bullet_mark_shader,
                8.,
                [m.sfx_ric1, m.sfx_ric2, m.sfx_ric3, m.sfx_ric3][roll as usize],
                false,
                0.,
                600,
            ),
            _ => return Ok(()),
        };
        if weapon == WP_ROCKET_LAUNCHER && self.cv.cg_old_rocket.integer == 0 {
            self.particle_explosion(imp, "explode1", origin + dir * 24., dir * 64., 1400, 20, 30)?;
        }
        if sound != 0 {
            imp.s_start_sound(Some(origin), q3_shared::ENTITYNUM_WORLD, CHAN_AUTO, sound)?;
        }
        if model != 0 {
            let i = self.make_explosion(origin, dir, model, shader, duration, sprite);
            let e = &mut self.local_ents.ents[i];
            e.light = light;
            e.light_color = Vec3([1., if weapon == WP_ROCKET_LAUNCHER { 0.75 } else { 1. }, 0.]);
        }
        let color = if weapon == WP_RAILGUN {
            self.cgs
                .clientinfo
                .get(client_num as usize)
                .map(|ci| ci.color2)
                .unwrap_or(Vec3([1.; 3]))
        } else {
            Vec3([1.; 3])
        };
        let angle = self.random() * 360.;
        self.impact_mark(
            imp,
            mark,
            origin,
            dir,
            angle,
            color[0],
            color[1],
            color[2],
            1.,
            mark == self.cgs.media.energy_mark_shader,
            radius,
            false,
        )
    }

    /// `CG_MissileHitPlayer`.
    pub fn missile_hit_player(
        &mut self,
        imp: &mut dyn CgameImport,
        weapon: i32,
        origin: Vec3,
        dir: Vec3,
        entity_num: i32,
    ) -> Q3Result<()> {
        self.bleed(origin, entity_num);
        if matches!(
            weapon,
            q3_bg::WP_ROCKET_LAUNCHER | q3_bg::WP_GRENADE_LAUNCHER | q3_bg::WP_BFG
        ) {
            self.missile_hit_wall(imp, weapon, 0, origin, dir, IMPACTSOUND_FLESH)?;
        }
        Ok(())
    }

    /// `CG_ShotgunFire`.
    pub fn shotgun_fire(&mut self, imp: &mut dyn CgameImport, es: &EntityState) -> Q3Result<()> {
        use q3_shared::{
            math::{perpendicular_vector, q_crandom},
            surfaceflags::*,
        };
        let start = es.pos.tr_base;
        let forward = es.origin2.normalized().0;
        let right = perpendicular_vector(forward);
        let up = forward.cross(right);
        if imp.cm_point_contents(start, 0)? & CONTENTS_WATER == 0 {
            self.smoke_puff(
                start + (es.origin2 - start).normalized().0 * 32.,
                Vec3([0., 0., 8.]),
                32.,
                1.,
                1.,
                1.,
                0.33,
                900.,
                self.cg.time,
                0,
                LEF_PUFF_DONT_SCALE,
                self.cgs.media.shotgun_smoke_puff_shader,
            );
        }
        let mut seed = es.event_parm;
        for _ in 0..q3_bg::DEFAULT_SHOTGUN_COUNT {
            let spread = (q3_bg::DEFAULT_SHOTGUN_SPREAD * 16) as f32;
            let r = q_crandom(&mut seed) * spread;
            let u = q_crandom(&mut seed) * spread;
            let ray_end = start + forward * 131072. + right * r + up * u;
            let tr = self.trace(
                imp,
                start,
                Vec3::ZERO,
                Vec3::ZERO,
                ray_end,
                es.other_entity_num,
                MASK_SHOT,
            )?;
            let source = imp.cm_point_contents(start, 0)?;
            let dest = imp.cm_point_contents(tr.endpos, 0)?;
            if source == dest && source & CONTENTS_WATER != 0 {
                self.bubble_trail(imp, start, tr.endpos, 32.)?;
            } else if source != dest && (source | dest) & CONTENTS_WATER != 0 {
                let (dry, wet, trail_start) = if source & CONTENTS_WATER != 0 {
                    (ray_end, start, start)
                } else {
                    (start, ray_end, tr.endpos)
                };
                let surface = imp.cm_box_trace(dry, wet, Vec3::ZERO, Vec3::ZERO, 0, CONTENTS_WATER)?;
                self.bubble_trail(imp, trail_start, surface.endpos, 32.)?;
            }
            if tr.fraction == 1. || tr.surface_flags & SURF_NOIMPACT != 0 {
                continue;
            }
            if self
                .cg_entities
                .get(tr.entity_num as usize)
                .is_some_and(|c| c.current_valid && c.current_state.e_type == q3_bg::ET_PLAYER)
            {
                self.missile_hit_player(imp, q3_bg::WP_SHOTGUN, tr.endpos, tr.plane.normal, tr.entity_num)?;
            } else {
                self.missile_hit_wall(
                    imp,
                    q3_bg::WP_SHOTGUN,
                    0,
                    tr.endpos,
                    tr.plane.normal,
                    IMPACTSOUND_DEFAULT,
                )?;
            }
        }
        Ok(())
    }

    /// `CG_Bullet`: renders bullet effects.
    #[allow(clippy::too_many_arguments)]
    pub fn bullet(
        &mut self,
        imp: &mut dyn CgameImport,
        end: Vec3,
        source_entity_num: i32,
        normal: Vec3,
        flesh: bool,
        flesh_entity_num: i32,
    ) -> Q3Result<()> {
        use q3_shared::{surfaceflags::CONTENTS_WATER, tr_types::PolyVert};
        let ps = &self.snap().ps;
        if self.cv.cg_tracer_chance.value > 0.
            && let Some(c) = self
                .cg_entities
                .get(source_entity_num as usize)
                .filter(|c| c.current_valid || ps.client_num == source_entity_num)
        {
            let (org, angles, height) = if ps.client_num == source_entity_num {
                (ps.origin, ps.viewangles, ps.viewheight as f32)
            } else {
                let s = &c.current_state;
                let crouched = matches!(
                    s.legs_anim & !q3_bg::ANIM_TOGGLEBIT,
                    q3_bg::LEGS_WALKCR | q3_bg::LEGS_IDLECR
                );
                (
                    s.pos.tr_base,
                    s.apos.tr_base,
                    if crouched {
                        q3_bg::CROUCH_VIEWHEIGHT
                    } else {
                        q3_bg::DEFAULT_VIEWHEIGHT
                    } as f32,
                )
            };
            let start = org + Vec3([0., 0., height]) + q3_shared::math::angles_to_axis(angles)[0] * 14.;
            let wet = imp.cm_point_contents(start, 0)? & CONTENTS_WATER != 0;
            let end_wet = imp.cm_point_contents(end, 0)? & CONTENTS_WATER != 0;
            if wet && end_wet {
                self.bubble_trail(imp, start, end, 32.)?;
            } else if wet != end_wet {
                let (dry, submerged) = if wet { (end, start) } else { (start, end) };
                let water = imp.cm_box_trace(dry, submerged, Vec3::ZERO, Vec3::ZERO, 0, CONTENTS_WATER)?;
                self.bubble_trail(imp, water.endpos, submerged, 32.)?;
            }
            let (forward, len) = (end - start).normalized();
            if self.random() < self.cv.cg_tracer_chance.value && len >= 100. {
                let d = 50. + self.random() * (len - 60.);
                let from = start + forward * d;
                let to = start + forward * (d + self.cv.cg_tracer_length.value).min(len);
                let axis = self.cg.refdef.viewaxis;
                let right = (axis[1] * forward.dot(axis[2]) - axis[2] * forward.dot(axis[1]))
                    .normalized()
                    .0
                    * self.cv.cg_tracer_width.value;
                let verts = [
                    (to + right, [0., 1.]),
                    (to - right, [1., 1.]),
                    (from - right, [1., 0.]),
                    (from + right, [0., 0.]),
                ]
                .map(|(xyz, st)| PolyVert {
                    xyz,
                    st,
                    modulate: [255; 4],
                });
                imp.r_add_poly_to_scene(self.cgs.media.tracer_shader, &verts)?;
                imp.s_start_sound(
                    Some((from + to) * 0.5),
                    q3_shared::ENTITYNUM_WORLD,
                    CHAN_AUTO,
                    self.cgs.media.tracer_sound,
                )?;
            }
        }
        if flesh {
            self.bleed(end, flesh_entity_num);
            Ok(())
        } else {
            self.missile_hit_wall(imp, q3_bg::WP_MACHINEGUN, 0, end, normal, IMPACTSOUND_DEFAULT)
        }
    }
}

impl Cg {
    fn selectable(&self, w: i32) -> bool {
        let ps = &self.snap().ps;
        ps.stats[q3_bg::STAT_WEAPONS] & (1 << w) != 0 && ps.ammo[w as usize] != 0
    }
    fn cycle_weapon(&mut self, direction: i32) {
        if self.cg.snap.is_none() || self.snap().ps.pm_flags & q3_bg::PMF_FOLLOW != 0 {
            return;
        }
        self.cg.weapon_select_time = self.cg.time;
        for step in 1..q3_bg::WP_NUM_WEAPONS {
            let w = (self.cg.weapon_select + direction * step).rem_euclid(q3_bg::WP_NUM_WEAPONS);
            if w > q3_bg::WP_GAUNTLET && self.selectable(w) {
                self.cg.weapon_select = w;
                break;
            }
        }
    }
}
