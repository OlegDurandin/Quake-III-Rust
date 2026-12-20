//! Events and effects dealing with weapons (port of
//! `code/cgame/cg_weapons.c`).

use q3_bg::profile;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::state::{EntityState, PlayerState};
use q3_shared::tr_types::RefEntity;

use crate::CgameImport;
use crate::local::*;

/// The hands model Ferrovane's weapons fall back to (its `tag_weapon`
/// places the weapon in first person).
const FV_HAND: &str = "models/fv/weapons/hand.md3";

/// The reach of the beam weapon: the Arc Welder's in Ferrovane.
fn beam_range() -> i32 {
    if profile::ferrovane() { q3_bg::fv_items::FV_ARC_RANGE } else { q3_bg::LIGHTNING_RANGE }
}

impl Cg {
    /// `CG_RailTrail` (`ci` is the client index).
    pub fn rail_trail(
        &mut self,
        _imp: &mut dyn CgameImport,
        client: usize,
        start: Vec3,
        end: Vec3,
    ) -> Q3Result<()> {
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
        e.life_rate = 1. / (e.end_time - e.start_time) as f32;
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
            shader_rgba: [
                (c1[0] * 255.) as u8,
                (c1[1] * 255.) as u8,
                (c1[2] * 255.) as u8,
                255,
            ],
            ..Default::default()
        };
        if self.cv.cg_old_rail.integer == 0 {
            let up = q3_shared::math::perpendicular_vector(dir);
            for d in (0..len.min(131072.).ceil() as i32).step_by(10) {
                let radial = q3_shared::math::rotate_point_around_vector(
                    dir,
                    up,
                    ((180 + 2 * d) % 360) as f32,
                );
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
    pub fn run_missile_trail(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        weapon: usize,
    ) -> Q3Result<()> {
        let info = &self.cg_weapons[weapon];
        match info.missile_trail_func {
            MissileTrail::Rocket => self.rocket_trail(imp, cent, info.wi_trail_time, info.trail_radius),
            MissileTrail::Grenade => self.grenade_trail(imp, cent, weapon),
            MissileTrail::Plasma => self.plasma_trail(imp, cent),
            MissileTrail::Grapple => self.grapple_trail(imp, cent, weapon),
            MissileTrail::None => Ok(()),
        }
    }

    /// `CG_GrenadeTrail`.
    fn grenade_trail(&mut self, imp: &mut dyn CgameImport, cent: usize, weapon: usize) -> Q3Result<()> {
        let info = &self.cg_weapons[weapon];
        self.rocket_trail(imp, cent, info.wi_trail_time, info.trail_radius)
    }

    /// `CG_PlasmaTrail`.
    fn plasma_trail(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        if self.cv.cg_no_projectile_trail.integer != 0 || self.cv.cg_old_plasma.integer != 0 {
            return Ok(());
        }
        let c = &self.cg_entities[cent];
        let time = self.cg.time;
        let pos = q3_bg::bg_evaluate_trajectory(&c.current_state.pos, time)?;
        let axis = q3_shared::math::angles_to_axis(c.lerp_angles);
        let i = self.alloc_local_entity();
        let delta = axis[0] * (60. - 120. * self.crandom())
            + axis[1] * (40. - 80. * self.crandom())
            + axis[2] * (100. - 200. * self.crandom());
        let origin = pos + (axis[0] * 2. + axis[1] * 2. + axis[2] * 2.);
        let water =
            if self.point_contents(imp, origin, -1)? & q3_shared::surfaceflags::CONTENTS_WATER != 0
            {
                0.1
            } else {
                1.
            };
        let angles = Vec3(std::array::from_fn(|_| (self.rand() & 31) as f32));
        let color = self.cg_weapons[q3_bg::WP_PLASMAGUN as usize].flash_dlight_color;
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_MOVE_SCALE_FADE;
        e.le_flags = LEF_TUMBLE;
        e.start_time = time;
        e.end_time = time + 600;
        e.pos = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::GRAVITY,
            tr_time: time,
            tr_base: origin,
            tr_delta: delta * water,
            ..Default::default()
        };
        e.bounce_factor = 0.3;
        e.ref_entity = RefEntity {
            origin,
            axis: q3_shared::math::AXIS_DEFAULT,
            shader_time: time as f32 / 1000.,
            re_type: q3_shared::tr_types::RT_SPRITE,
            radius: 0.25,
            custom_shader: self.cgs.media.rail_rings_shader,
            shader_rgba: [
                (color[0] * 63.) as u8,
                (color[1] * 63.) as u8,
                (color[2] * 63.) as u8,
                63,
            ],
            ..Default::default()
        };
        e.color = [color[0] * 0.2, color[1] * 0.2, color[2] * 0.2, 0.25];
        e.angles = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::LINEAR,
            tr_time: time,
            tr_base: angles,
            tr_delta: Vec3([1., 0.5, 0.]),
            ..Default::default()
        };
        Ok(())
    }

    /// `CG_RocketTrail`.
    /// ioq3 fix: test interpolated water brushes at both trajectory endpoints.
    fn rocket_trail(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        duration: f32,
        radius: f32,
    ) -> Q3Result<()> {
        if self.cv.cg_no_projectile_trail.integer != 0 {
            return Ok(());
        }
        let c = &self.cg_entities[cent];
        let tr = c.current_state.pos;
        let previous = c.trail_time;
        let time = self.cg.time;
        let origin = q3_bg::bg_evaluate_trajectory(&tr, time)?;
        let contents = self.point_contents(imp, origin, -1)?;
        self.cg_entities[cent].trail_time = time;
        if tr.tr_type == q3_shared::state::tr_type::STATIONARY {
            return Ok(());
        }
        let last = q3_bg::bg_evaluate_trajectory(&tr, previous)?;
        let last_contents = self.point_contents(imp, last, -1)?;
        if contents & q3_shared::surfaceflags::MASK_WATER != 0 {
            if contents & last_contents & q3_shared::surfaceflags::CONTENTS_WATER != 0 {
                self.bubble_trail(imp, last, origin, 8.)?;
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
    pub fn grapple_trail(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        _weapon: usize,
    ) -> Q3Result<()> {
        let state = self.cg_entities[cent].current_state;
        let end = q3_bg::bg_evaluate_trajectory(&state.pos, self.cg.time)?;
        self.cg_entities[cent].trail_time = self.cg.time;
        if let Some(owner) = self.cg_entities.get(state.other_entity_num as usize) {
            let start = owner.lerp_origin + Vec3([0., 0., 26.])
                - q3_shared::math::angles_to_axis(owner.lerp_angles)[2] * 6.;
            if (start - end).length() >= 64. {
                imp.r_add_ref_entity_to_scene(&RefEntity {
                    re_type: q3_shared::tr_types::RT_LIGHTNING,
                    origin: start,
                    oldorigin: end,
                    axis: q3_shared::math::AXIS_DEFAULT,
                    shader_rgba: [255; 4],
                    custom_shader: self.cgs.media.lightning_shader,
                    ..Default::default()
                })?;
            }
        }
        Ok(())
    }

    /// `CG_RegisterWeapon`: the server says this item is used on this
    /// level. ioq3 fix: register the lightning shader for the grapple as well.
    pub fn register_weapon(&mut self, imp: &mut dyn CgameImport, weapon_num: i32) -> Q3Result<()> {
        use q3_bg::*;
        if weapon_num == WP_NONE {
            return Ok(());
        }
        // Ferrovane leaves some weapon numbers without a weapon
        if profile::ferrovane() && !q3_bg::fv_items::FV_WEAPONS.contains(&weapon_num) {
            return Ok(());
        }
        let item = bg_find_item_for_weapon(weapon_num)?;
        let slot = weapon_num as usize;
        if self.cg_weapons[slot].registered {
            return Ok(());
        }
        self.cg_weapons[slot] = WeaponInfo { registered: true, item: Some(item), ..Default::default() };
        self.register_item_visuals(imp, items::item_index(item))?;

        let info = &mut self.cg_weapons[slot];
        let path = item.world_model[0].unwrap_or_default();
        info.weapon_model = imp.r_register_model(path)?;
        let (mins, maxs) = imp.r_model_bounds(info.weapon_model);
        info.weapon_midpoint = mins + (maxs - mins) * 0.5;
        let icon = item.icon.unwrap_or_default();
        info.weapon_icon = imp.r_register_shader(icon)?;
        info.ammo_icon = imp.r_register_shader(icon)?;
        if let Some(model) = q3_bg::item_list().iter().find(|it| it.gi_type == IT_AMMO && it.gi_tag == weapon_num).and_then(|it| it.world_model[0]) {
            info.ammo_model = imp.r_register_model(model)?;
        }
        let base = path.split('.').next().unwrap_or(path);
        info.flash_model = imp.r_register_model(&format!("{base}_flash.md3"))?;
        info.barrel_model = imp.r_register_model(&format!("{base}_barrel.md3"))?;
        info.hands_model = imp.r_register_model(&format!("{base}_hand.md3"))?;
        if info.hands_model == 0 {
            let hand = if profile::ferrovane() { FV_HAND } else { "models/weapons2/shotgun/shotgun_hand.md3" };
            info.hands_model = imp.r_register_model(hand)?;
        }

        if profile::ferrovane() {
            return self.register_fv_weapon(imp, weapon_num);
        }
        let media = &mut self.cgs.media;
        match weapon_num {
            WP_GAUNTLET => {
                info.flash_dlight_color = Vec3([0.6, 0.6, 1.0]);
                info.firing_sound = imp.s_register_sound("sound/weapons/melee/fstrun.wav", false)?;
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/melee/fstatck.wav", false)?;
            }
            WP_LIGHTNING => {
                info.flash_dlight_color = Vec3([0.6, 0.6, 1.0]);
                info.ready_sound = imp.s_register_sound("sound/weapons/melee/fsthum.wav", false)?;
                info.firing_sound = imp.s_register_sound("sound/weapons/lightning/lg_hum.wav", false)?;
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/lightning/lg_fire.wav", false)?;
                media.lightning_shader = imp.r_register_shader("lightningBoltNew")?;
                media.lightning_explosion_model = imp.r_register_model("models/weaphits/crackle.md3")?;
                media.sfx_lghit1 = imp.s_register_sound("sound/weapons/lightning/lg_hit.wav", false)?;
                media.sfx_lghit2 = imp.s_register_sound("sound/weapons/lightning/lg_hit2.wav", false)?;
                media.sfx_lghit3 = imp.s_register_sound("sound/weapons/lightning/lg_hit3.wav", false)?;
            }
            WP_GRAPPLING_HOOK => {
                info.flash_dlight_color = Vec3([0.6, 0.6, 1.0]);
                info.missile_model = imp.r_register_model("models/ammo/rocket/rocket.md3")?;
                info.missile_trail_func = MissileTrail::Grapple;
                info.missile_dlight = 200.;
                info.wi_trail_time = 2000.;
                info.trail_radius = 64.;
                info.missile_dlight_color = Vec3([1.0, 0.75, 0.0]);
                info.ready_sound = imp.s_register_sound("sound/weapons/melee/fsthum.wav", false)?;
                info.firing_sound = imp.s_register_sound("sound/weapons/melee/fstrun.wav", false)?;
                media.lightning_shader = imp.r_register_shader("lightningBoltNew")?;
            }
            WP_MACHINEGUN => {
                info.flash_dlight_color = Vec3([1.0, 1.0, 0.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/machinegun/machgf1b.wav", false)?;
                info.flash_sound[1] = imp.s_register_sound("sound/weapons/machinegun/machgf2b.wav", false)?;
                info.flash_sound[2] = imp.s_register_sound("sound/weapons/machinegun/machgf3b.wav", false)?;
                info.flash_sound[3] = imp.s_register_sound("sound/weapons/machinegun/machgf4b.wav", false)?;
                info.eject_brass_func = EjectBrass::MachineGun;
                media.bullet_explosion_shader = imp.r_register_shader("bulletExplosion")?;
            }
            WP_SHOTGUN => {
                info.flash_dlight_color = Vec3([1.0, 1.0, 0.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/shotgun/sshotf1b.wav", false)?;
                info.eject_brass_func = EjectBrass::Shotgun;
            }
            WP_ROCKET_LAUNCHER => {
                info.missile_model = imp.r_register_model("models/ammo/rocket/rocket.md3")?;
                info.missile_sound = imp.s_register_sound("sound/weapons/rocket/rockfly.wav", false)?;
                info.missile_trail_func = MissileTrail::Rocket;
                info.missile_dlight = 200.;
                info.wi_trail_time = 2000.;
                info.trail_radius = 64.;
                info.missile_dlight_color = Vec3([1.0, 0.75, 0.0]);
                info.flash_dlight_color = Vec3([1.0, 0.75, 0.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/rocket/rocklf1a.wav", false)?;
                media.rocket_explosion_shader = imp.r_register_shader("rocketExplosion")?;
            }
            WP_GRENADE_LAUNCHER => {
                info.missile_model = imp.r_register_model("models/ammo/grenade1.md3")?;
                info.missile_trail_func = MissileTrail::Grenade;
                info.wi_trail_time = 700.;
                info.trail_radius = 32.;
                info.flash_dlight_color = Vec3([1.0, 0.7, 0.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/grenade/grenlf1a.wav", false)?;
                media.grenade_explosion_shader = imp.r_register_shader("grenadeExplosion")?;
            }
            WP_PLASMAGUN => {
                info.missile_trail_func = MissileTrail::Plasma;
                info.missile_sound = imp.s_register_sound("sound/weapons/plasma/lasfly.wav", false)?;
                info.flash_dlight_color = Vec3([0.6, 0.6, 1.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/plasma/hyprbf1a.wav", false)?;
                media.plasma_explosion_shader = imp.r_register_shader("plasmaExplosion")?;
                media.rail_rings_shader = imp.r_register_shader("railDisc")?;
            }
            WP_RAILGUN => {
                info.ready_sound = imp.s_register_sound("sound/weapons/railgun/rg_hum.wav", false)?;
                info.flash_dlight_color = Vec3([1.0, 0.5, 0.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/railgun/railgf1a.wav", false)?;
                media.rail_explosion_shader = imp.r_register_shader("railExplosion")?;
                media.rail_rings_shader = imp.r_register_shader("railDisc")?;
                media.rail_core_shader = imp.r_register_shader("railCore")?;
            }
            WP_BFG => {
                info.ready_sound = imp.s_register_sound("sound/weapons/bfg/bfg_hum.wav", false)?;
                info.flash_dlight_color = Vec3([1.0, 0.7, 1.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/bfg/bfg_fire.wav", false)?;
                media.bfg_explosion_shader = imp.r_register_shader("bfgExplosion")?;
                info.missile_model = imp.r_register_model("models/weaphits/bfg.md3")?;
                info.missile_sound = imp.s_register_sound("sound/weapons/rocket/rockfly.wav", false)?;
            }
            _ => {
                info.flash_dlight_color = Vec3([1.0, 1.0, 1.0]);
                info.flash_sound[0] = imp.s_register_sound("sound/weapons/rocket/rocklf1a.wav", false)?;
            }
        }
        Ok(())
    }

    /// The sounds and effects of Ferrovane's weapons (GAME.md): our own
    /// files, made by `fv-content`. The effects reuse the media slots of the
    /// code paths they share (the beam's, the piercing shot's, the
    /// explosions').
    fn register_fv_weapon(&mut self, imp: &mut dyn CgameImport, weapon_num: i32) -> Q3Result<()> {
        use q3_bg::*;
        let slot = weapon_num as usize;
        let info = &mut self.cg_weapons[slot];
        let media = &mut self.cgs.media;
        let sound = |imp: &mut dyn CgameImport, name: &str| imp.s_register_sound(&format!("sound/fv/weapons/{name}.wav"), false);
        match weapon_num {
            WP_GAUNTLET => {
                // Rivet Punch: a pneumatic hiss while held, a thump on a hit
                info.flash_dlight_color = Vec3([1.0, 0.8, 0.5]);
                info.firing_sound = sound(imp, "punch_hiss")?;
                info.flash_sound[0] = sound(imp, "punch_hit")?;
            }
            WP_MACHINEGUN => {
                // Pulse Carbine: short electric pulses, cyan flash
                info.flash_dlight_color = Vec3([0.4, 0.9, 1.0]);
                info.flash_sound[0] = sound(imp, "carbine_1")?;
                info.flash_sound[1] = sound(imp, "carbine_2")?;
                info.flash_sound[2] = sound(imp, "carbine_3")?;
                media.bullet_explosion_shader = imp.r_register_shader("fv/impact_spark")?;
            }
            WP_SHOTGUN => {
                // Scatter Coil: a deep coil discharge
                info.flash_dlight_color = Vec3([0.5, 0.8, 1.0]);
                info.flash_sound[0] = sound(imp, "scatter")?;
            }
            WP_GRENADE_LAUNCHER => {
                // Slag Lobber: a glowing glob with a hot trail
                info.missile_model = imp.r_register_model("models/fv/weapons/slag_glob.md3")?;
                info.missile_trail_func = MissileTrail::Grenade;
                info.missile_dlight = 120.;
                info.missile_dlight_color = Vec3([1.0, 0.45, 0.1]);
                info.wi_trail_time = 700.;
                info.trail_radius = 24.;
                info.flash_dlight_color = Vec3([1.0, 0.5, 0.1]);
                info.flash_sound[0] = sound(imp, "slag_lob")?;
                media.grenade_explosion_shader = imp.r_register_shader("fv/slag_burst")?;
            }
            WP_LIGHTNING => {
                // Arc Welder: a buzzing white-violet arc
                info.flash_dlight_color = Vec3([0.8, 0.7, 1.0]);
                info.ready_sound = sound(imp, "arc_idle")?;
                info.firing_sound = sound(imp, "arc_buzz")?;
                info.flash_sound[0] = sound(imp, "arc_strike")?;
                media.lightning_shader = imp.r_register_shader("fv/arc_beam")?;
                media.lightning_explosion_model = imp.r_register_model("models/fv/weapons/arc_spark.md3")?;
                media.sfx_lghit1 = sound(imp, "arc_hit_1")?;
                media.sfx_lghit2 = sound(imp, "arc_hit_2")?;
                media.sfx_lghit3 = sound(imp, "arc_hit_3")?;
            }
            WP_RAILGUN => {
                // Coil Lance: a charging whine, a hard crack, an amber core
                info.ready_sound = sound(imp, "lance_idle")?;
                info.flash_dlight_color = Vec3([1.0, 0.7, 0.2]);
                info.flash_sound[0] = sound(imp, "lance_fire")?;
                media.rail_explosion_shader = imp.r_register_shader("fv/lance_burst")?;
                media.rail_rings_shader = imp.r_register_shader("fv/lance_rings")?;
                media.rail_core_shader = imp.r_register_shader("fv/lance_core")?;
            }
            _ => {
                info.flash_dlight_color = Vec3([1.0, 1.0, 1.0]);
            }
        }
        Ok(())
    }

    /// `CG_RegisterItemVisuals`: the server says this item is used on this
    /// level.
    pub fn register_item_visuals(
        &mut self,
        imp: &mut dyn CgameImport,
        item_num: usize,
    ) -> Q3Result<()> {
        let item = q3_bg::item_list()[..q3_bg::num_items()]
            .get(item_num)
            .ok_or_else(|| imp.error("CG_RegisterItemVisuals: itemNum out of range"))?;
        let info = &mut self.cg_items[item_num];
        if info.registered {
            return Ok(());
        }
        info.registered = true;
        if let Some(model) = item.world_model[0] {
            info.models[0] = imp.r_register_model(model)?;
        }
        if let Some(icon) = item.icon {
            info.icon = imp.r_register_shader(icon)?;
        }
        if item.gi_type == q3_bg::IT_WEAPON {
            self.register_weapon(imp, item.gi_tag)?;
        }
        if matches!(
            item.gi_type,
            q3_bg::IT_POWERUP | q3_bg::IT_HEALTH | q3_bg::IT_ARMOR | q3_bg::IT_HOLDABLE
        ) && let Some(model) = item.world_model[1]
        {
            self.cg_items[item_num].models[1] = imp.r_register_model(model)?;
        }
        Ok(())
    }

    fn add_weapon_with_powerups(
        &self,
        imp: &mut dyn CgameImport,
        entity: &RefEntity,
        powerups: i32,
    ) -> Q3Result<()> {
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
    /// ioq3 fix: support left-handed and centered view weapons, tint the railgun using the client color,
    /// select the firing entity for podium players and gate flashes by muzzle time.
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
        if weapon == q3_bg::WP_RAILGUN
            && let Some(ci) = self.cgs.clientinfo.get(state.client_num as usize)
        {
            let t = self.cg.time - self.cg_entities[cent].pe.rail_fire_time;
            // Ferrovane: the Coil Lance's charge has its own colour in its
            // shader, so the ramp is white rather than the player's colour1
            let colour = if profile::ferrovane() { Vec3([1.; 3]) } else { ci.color1 };
            for k in 0..3 {
                let value = (colour[k] * 255.) as i32;
                gun.shader_rgba[k] = if t < 1500 {
                    ((value * (255 * t / 1500)) >> 8) as u8
                } else {
                    value as u8
                };
            }
            gun.shader_rgba[3] = 255;
        }
        if let Some(tag) = imp.r_lerp_tag(
            parent.h_model,
            parent.oldframe,
            parent.frame,
            1. - parent.backlerp,
            "tag_weapon",
        ) {
            gun.origin = parent.origin + parent.axis[0] * tag.origin[0];
            let side = match (ps.is_some(), self.cv.cg_draw_gun.integer) {
                (true, 2) => -tag.origin[1],
                (true, 3) => 0.,
                _ => tag.origin[1],
            };
            gun.origin += parent.axis[1] * side;
            gun.origin += parent.axis[2] * tag.origin[2];
            gun.axis = tag
                .axis
                .map(|v| parent.axis[0] * v[0] + parent.axis[1] * v[1] + parent.axis[2] * v[2]);
            gun.backlerp = parent.backlerp;
        }
        self.add_weapon_with_powerups(imp, &gun, state.powerups)?;
        let firing = ps.map_or(state.e_flags, |ps| ps.e_flags) & q3_bg::EF_FIRING != 0;
        if w.barrel_model != 0 {
            let angle = self.machinegun_spin_angle(cent);
            let mut barrel = RefEntity {
                h_model: w.barrel_model,
                axis: q3_shared::math::angles_to_axis(Vec3([0., 0., angle])),
                ..gun
            };
            self.position_rotated_entity_on_tag(imp, &mut barrel, &gun, gun.h_model, "tag_barrel");
            self.add_weapon_with_powerups(imp, &barrel, state.powerups)?;
        }

        let owner = state.number;
        let remote = if state.number == state.client_num {
            state.number as usize
        } else {
            cent
        };
        let continuous = self.cg_entities[remote].current_state.e_flags & q3_bg::EF_FIRING != 0
            && matches!(
                weapon,
                q3_bg::WP_LIGHTNING | q3_bg::WP_GAUNTLET | q3_bg::WP_GRAPPLING_HOOK
            );
        if ps.is_none() {
            let firing_sound = firing && w.firing_sound != 0;
            self.cg_entities[cent].pe.lightning_firing = i32::from(firing_sound);
            let sound = if firing_sound {
                w.firing_sound
            } else {
                w.ready_sound
            };
            if sound != 0 {
                imp.s_add_looping_sound(
                    owner,
                    self.cg_entities[cent].lerp_origin,
                    Vec3::ZERO,
                    sound,
                )?;
            }
        }
        if !continuous && self.cg.time - self.cg_entities[cent].muzzle_flash_time > 20 {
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
        if ps.is_none()
            && owner == self.cg.predicted_player_state.client_num
            && !self.cg.rendering_third_person
        {
            return Ok(());
        }
        self.lightning_bolt(imp, remote as i32, flash.origin)?;
        let Vec3([r, g, b]) = w.flash_dlight_color;
        if r != 0. || g != 0. || b != 0. {
            imp.r_add_light_to_scene(flash.origin, 300. + (self.rand() & 31) as f32, r, g, b);
        }
        Ok(())
    }

    /// `CG_LightningBolt`. ioq3 fix: lower the muzzle for crouching players.
    fn lightning_bolt(
        &mut self,
        imp: &mut dyn CgameImport,
        owner: i32,
        origin: Vec3,
    ) -> Q3Result<()> {
        let local = owner == self.cg.predicted_player_state.client_num;
        let Some(c) = self.cg_entities.get(owner as usize) else {
            return Ok(());
        };
        if c.current_state.weapon != q3_bg::WP_LIGHTNING {
            return Ok(());
        }
        let mut angles = c.lerp_angles;
        let true_lightning = self.cv.cg_true_lightning.value;
        if local && true_lightning != 0. {
            for i in 0..3 {
                let view = self.cg.refdef_view_angles[i];
                let mut delta = angles[i] - view;
                if delta > 180. { delta -= 360.; }
                if delta < -180. { delta += 360.; }
                angles[i] = view + delta * (1. - true_lightning);
                if angles[i] < 0. { angles[i] += 360.; }
                if angles[i] > 360. { angles[i] -= 360.; }
            }
        }
        let forward = q3_shared::math::angles_to_axis(angles)[0];
        let height = match c.current_state.legs_anim & !q3_bg::ANIM_TOGGLEBIT {
            q3_bg::LEGS_WALKCR | q3_bg::LEGS_IDLECR => q3_bg::CROUCH_VIEWHEIGHT,
            _ => q3_bg::DEFAULT_VIEWHEIGHT,
        };
        let start = c.lerp_origin + Vec3([0., 0., height as f32]) + forward * 14.;
        let hit = self.trace(
            imp,
            start,
            Vec3::ZERO,
            Vec3::ZERO,
            start + forward * beam_range() as f32,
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
            let angles = Vec3(std::array::from_fn(|_| (self.rand() % 360) as f32));
            imp.r_add_ref_entity_to_scene(&RefEntity {
                h_model: self.cgs.media.lightning_explosion_model,
                origin: hit.endpos - (hit.endpos - origin).normalized().0 * 16.,
                axis: q3_shared::math::angles_to_axis(angles),
                ..Default::default()
            })?;
        }
        Ok(())
    }

    /// `CG_MapTorsoToWeaponFrame`.
    fn map_torso_to_weapon_frame(ci: &ClientInfo, frame: i32) -> i32 {
        for (anim, count, base) in [
            (q3_bg::TORSO_DROP, 9, 6),
            (q3_bg::TORSO_ATTACK, 6, 1),
            (q3_bg::TORSO_ATTACK2, 6, 1),
        ] {
            let offset = frame - ci.animations[anim as usize].first_frame;
            if (0..count).contains(&offset) {
                return base + offset;
            }
        }
        0
    }

    /// `CG_CalculateWeaponPosition`.
    fn calculate_weapon_position(&self) -> (Vec3, Vec3) {
        let mut origin = self.cg.refdef.vieworg;
        let mut angles = self.cg.refdef_view_angles;
        let scale = if self.cg.bobcycle & 1 != 0 {
            -self.cg.xyspeed
        } else {
            self.cg.xyspeed
        };
        angles[2] += scale * self.cg.bobfracsin * 0.005;
        angles[1] += scale * self.cg.bobfracsin * 0.01;
        angles[0] += self.cg.xyspeed * self.cg.bobfracsin * 0.005;
        let dt = self.cg.time - self.cg.land_time;
        if dt < LAND_DEFLECT_TIME {
            origin[2] += self.cg.land_change * 0.25 * dt as f32 / LAND_DEFLECT_TIME as f32;
        } else if dt < LAND_DEFLECT_TIME + LAND_RETURN_TIME {
            origin[2] +=
                self.cg.land_change * 0.25 * (LAND_DEFLECT_TIME + LAND_RETURN_TIME - dt) as f32
                    / LAND_RETURN_TIME as f32;
        }
        let wave = (self.cg.time as f64 * 0.001).sin() as f32;
        angles += Vec3::splat((self.cg.xyspeed + 40.) * wave * 0.01);
        (origin, angles)
    }

    /// `CG_MachinegunSpinAngle`.
    fn machinegun_spin_angle(&mut self, cent: usize) -> f32 {
        let c = &mut self.cg_entities[cent];
        let pe = &mut c.pe;
        let elapsed = (self.cg.time - pe.barrel_time) as f32;
        let angle = pe.barrel_angle
            + if pe.barrel_spinning {
                elapsed * 0.9
            } else {
                let t = elapsed.min(1000.);
                t * (0.5 * (0.9 + (1000. - t) / 1000.))
            };
        let firing = c.current_state.e_flags & q3_bg::EF_FIRING != 0;
        if pe.barrel_spinning != firing {
            pe.barrel_spinning = firing;
            pe.barrel_time = self.cg.time;
            pe.barrel_angle = q3_shared::math::angle_mod(angle);
        }
        angle
    }

    /// `CG_AddViewWeapon`: add the weapon, and flash for the player's view.
    pub fn add_view_weapon(&mut self, imp: &mut dyn CgameImport, ps: &PlayerState) -> Q3Result<()> {
        if ps.persistant[q3_bg::PERS_TEAM] == q3_bg::TEAM_SPECTATOR
            || ps.pm_type == q3_bg::PM_INTERMISSION
            || self.cg.rendering_third_person
            || self.cg.test_gun
        {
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
        let (mut origin, angles) = self.calculate_weapon_position();
        let fov_offset = -0.2 * (self.cv.cg_fov.integer - 90).max(0) as f32;
        origin += rd.viewaxis[0] * self.cv.cg_gun_x.value;
        origin += rd.viewaxis[1] * self.cv.cg_gun_y.value;
        origin += rd.viewaxis[2] * (self.cv.cg_gun_z.value + fov_offset);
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
            hands.frame = Self::map_torso_to_weapon_frame(ci, torso.frame);
            hands.oldframe = Self::map_torso_to_weapon_frame(ci, torso.old_frame);
            hands.backlerp = torso.backlerp;
        }
        self.add_player_weapon(
            imp,
            &hands,
            Some(ps),
            PREDICTED_ENTITY,
            ps.persistant[q3_bg::PERS_TEAM],
        )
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
            self.draw_pic(
                imp,
                x,
                380.,
                32.,
                32.,
                self.cg_weapons[w as usize].weapon_icon,
            );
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
            self.draw_big_string(
                imp,
                320 - 8 * crate::drawtools::draw_strlen(name),
                358,
                name,
                color[3],
            );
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
        if let Some(w) = (1..q3_bg::WP_NUM_WEAPONS)
            .rev()
            .find(|&w| self.weapon_selectable(w))
        {
            self.cg.weapon_select = w;
        }
        Ok(())
    }

    /// `CG_MachineGunEjectBrass`.
    fn machinegun_eject_brass(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let brass = self.cv.cg_brass_time.integer;
        if brass <= 0 {
            return Ok(());
        }

        let i = self.alloc_local_entity();
        let velocity = Vec3([0., -50. + 40. * self.crandom(), 100. + 50. * self.crandom()]);
        let end = ((self.cg.time + brass) as f32 + (brass / 4) as f32 * self.random()) as i32;
        let time = self.cg.time - (self.rand() & 15);
        let c = &self.cg_entities[cent];
        let axis = q3_shared::math::angles_to_axis(c.lerp_angles);
        let offset = axis[0] * 8. - axis[1] * 4. + axis[2] * 24.;
        let origin = c.lerp_origin + offset;
        let water =
            if self.point_contents(imp, origin, -1)? & q3_shared::surfaceflags::CONTENTS_WATER != 0
            {
                0.1
            } else {
                1.
            };
        let angle = Vec3(std::array::from_fn(|_| (self.rand() & 31) as f32));
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_FRAGMENT;
        e.start_time = self.cg.time;
        e.end_time = end;
        e.pos = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::GRAVITY,
            tr_time: time,
            tr_base: origin,
            tr_delta: (axis[0] * velocity[0] + axis[1] * velocity[1] + axis[2] * velocity[2])
                * water,
            ..Default::default()
        };
        e.ref_entity = RefEntity {
            origin,
            axis: q3_shared::math::AXIS_DEFAULT,
            h_model: self.cgs.media.machinegun_brass_model,
            ..Default::default()
        };
        e.bounce_factor = 0.4 * water;
        e.angles = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::LINEAR,
            tr_time: self.cg.time,
            tr_base: angle,
            tr_delta: Vec3([2., 1., 0.]),
            ..Default::default()
        };
        e.le_flags = LEF_TUMBLE;
        e.le_bounce_sound_type = LEBS_BRASS;

        Ok(())
    }

    /// `CG_ShotgunEjectBrass`.
    fn shotgun_eject_brass(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let brass = self.cv.cg_brass_time.integer;
        if brass <= 0 {
            return Ok(());
        }
        for shell in 0..2 {
            let i = self.alloc_local_entity();
            let velocity = Vec3([
                60. + 60. * self.crandom(),
                (if shell == 0 { 40. } else { -40. }) + 10. * self.crandom(),
                100. + 50. * self.crandom(),
            ]);
            let end = ((self.cg.time + 3 * brass) as f32 + brass as f32 * self.random()) as i32;
            let time = self.cg.time;
            let c = &self.cg_entities[cent];
            let axis = q3_shared::math::angles_to_axis(c.lerp_angles);
            let offset = axis[0] * 8. + axis[2] * 24.;
            let origin = c.lerp_origin + offset;
            let water = if self.point_contents(imp, origin, -1)?
                & q3_shared::surfaceflags::CONTENTS_WATER
                != 0
            {
                0.1
            } else {
                1.
            };
            let angle = Vec3(std::array::from_fn(|_| (self.rand() & 31) as f32));
            let e = &mut self.local_ents.ents[i];
            e.le_type = LE_FRAGMENT;
            e.start_time = self.cg.time;
            e.end_time = end;
            e.pos = q3_shared::state::Trajectory {
                tr_type: q3_shared::state::tr_type::GRAVITY,
                tr_time: time,
                tr_base: origin,
                tr_delta: (axis[0] * velocity[0] + axis[1] * velocity[1] + axis[2] * velocity[2])
                    * water,
                ..Default::default()
            };
            e.ref_entity = RefEntity {
                origin,
                axis: q3_shared::math::AXIS_DEFAULT,
                h_model: self.cgs.media.shotgun_brass_model,
                ..Default::default()
            };
            e.bounce_factor = 0.3;
            e.angles = q3_shared::state::Trajectory {
                tr_type: q3_shared::state::tr_type::LINEAR,
                tr_time: self.cg.time,
                tr_base: angle,
                tr_delta: Vec3([1., 0.5, 0.]),
                ..Default::default()
            };
            e.le_flags = LEF_TUMBLE;
            e.le_bounce_sound_type = LEBS_BRASS;
        }
        Ok(())
    }

    /// `CG_FireWeapon`: caused by an EV_FIRE_WEAPON event.
    /// ioq3 fix: retain the rail fire time for the configured rail color.
    pub fn fire_weapon(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = self.cg_entities[cent].current_state;
        if s.weapon == q3_bg::WP_NONE {
            return Ok(());
        }
        let Some(w) = self
            .cg_weapons
            .get(s.weapon as usize)
            .copied()
            .filter(|_| s.weapon < q3_bg::WP_NUM_WEAPONS)
        else {
            return Err(imp.error("CG_FireWeapon: ent->weapon >= WP_NUM_WEAPONS"));
        };
        let owner = s.number;
        self.cg_entities[cent].muzzle_flash_time = self.cg.time;
        if s.weapon == q3_bg::WP_RAILGUN {
            self.cg_entities[cent].pe.rail_fire_time = self.cg.time;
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
        if self.cv.cg_brass_time.integer > 0 {
            match w.eject_brass_func {
                EjectBrass::MachineGun => self.machinegun_eject_brass(imp, cent)?,
                EjectBrass::Shotgun => self.shotgun_eject_brass(imp, cent)?,
                EjectBrass::None => {}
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
        // In baseq3 the C switch's default label falls through to WP_LIGHTNING.
        // Retail Weapon_LightningFire leaves weapon zero on a wall miss.
        let weapon = match weapon {
            WP_ROCKET_LAUNCHER | WP_GRENADE_LAUNCHER | WP_BFG | WP_RAILGUN |
            WP_PLASMAGUN | WP_SHOTGUN | WP_MACHINEGUN => weapon,
            _ => WP_LIGHTNING,
        };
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
            e.light_color = Vec3([
                1.,
                if weapon == WP_ROCKET_LAUNCHER {
                    0.75
                } else {
                    1.
                },
                0.,
            ]);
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
    /// ioq3 fix: include brush contents when deciding whether to emit smoke.
    pub fn shotgun_fire(&mut self, imp: &mut dyn CgameImport, es: &EntityState) -> Q3Result<()> {
        use q3_shared::surfaceflags::CONTENTS_WATER;
        let start = es.pos.tr_base;
        if self.cgs.glconfig.hardware_type != 3
            && self.point_contents(imp, start, 0)? & CONTENTS_WATER == 0
        {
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
        self.shotgun_pattern(imp, start, es.origin2, es.event_parm, es.other_entity_num)
    }

    /// `CG_ShotgunPattern`.
    fn shotgun_pattern(
        &mut self,
        imp: &mut dyn CgameImport,
        start: Vec3,
        direction: Vec3,
        mut seed: i32,
        skip: i32,
    ) -> Q3Result<()> {
        // Ferrovane's Scatter Coil: the game's flat fan
        if q3_bg::profile::ferrovane() {
            for ray_end in q3_bg::fv_items::fv_scatter_ends(start, direction, seed) {
                self.shotgun_pellet(imp, start, ray_end, skip)?;
            }
            return Ok(());
        }
        let forward = direction.normalized().0;
        let right = q3_shared::math::perpendicular_vector(forward);
        let up = forward.cross(right);
        for _ in 0..q3_bg::DEFAULT_SHOTGUN_COUNT {
            let spread = (q3_bg::DEFAULT_SHOTGUN_SPREAD * 16) as f32;
            let r = q3_shared::math::q_crandom(&mut seed) * spread;
            let u = q3_shared::math::q_crandom(&mut seed) * spread;
            let ray_end = start + forward * 131072. + right * r + up * u;
            self.shotgun_pellet(imp, start, ray_end, skip)?;
        }
        Ok(())
    }

    /// `CG_ShotgunPellet`.
    /// ioq3 fix: query interpolated brush contents at both ends of a pellet trace.
    fn shotgun_pellet(
        &mut self,
        imp: &mut dyn CgameImport,
        start: Vec3,
        ray_end: Vec3,
        skip: i32,
    ) -> Q3Result<()> {
        use q3_shared::surfaceflags::*;
        let tr = self.trace(imp, start, Vec3::ZERO, Vec3::ZERO, ray_end, skip, MASK_SHOT)?;
        let source = self.point_contents(imp, start, 0)?;
        let dest = self.point_contents(imp, tr.endpos, 0)?;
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
        if tr.surface_flags & SURF_NOIMPACT != 0 {
            return Ok(());
        }
        if self
            .cg_entities
            .get(tr.entity_num as usize)
            .is_some_and(|c| c.current_state.e_type == q3_bg::ET_PLAYER)
        {
            self.missile_hit_player(
                imp,
                q3_bg::WP_SHOTGUN,
                tr.endpos,
                tr.plane.normal,
                tr.entity_num,
            )?;
        } else {
            self.missile_hit_wall(
                imp,
                q3_bg::WP_SHOTGUN,
                0,
                tr.endpos,
                tr.plane.normal,
                if tr.surface_flags & SURF_METALSTEPS != 0 {
                    IMPACTSOUND_METAL
                } else {
                    IMPACTSOUND_DEFAULT
                },
            )?;
        }
        Ok(())
    }

    /// `CG_CalcMuzzlePoint`.
    fn calc_muzzle_point(&self, n: i32) -> Option<Vec3> {
        let ps = &self.snap().ps;
        let (p, a, h) = if n == ps.client_num {
            (ps.origin, ps.viewangles, ps.viewheight)
        } else {
            let c = self
                .cg_entities
                .get(n as usize)
                .filter(|c| c.current_valid)?;
            let s = &c.current_state;
            let h = if matches!(
                s.legs_anim & !q3_bg::ANIM_TOGGLEBIT,
                q3_bg::LEGS_WALKCR | q3_bg::LEGS_IDLECR
            ) {
                q3_bg::CROUCH_VIEWHEIGHT
            } else {
                q3_bg::DEFAULT_VIEWHEIGHT
            };
            (s.pos.tr_base, s.apos.tr_base, h)
        };
        Some(p + Vec3([0., 0., h as f32]) + q3_shared::math::angle_vectors(a).0 * 14.)
    }

    /// `CG_Tracer`.
    fn tracer(&mut self, imp: &mut dyn CgameImport, start: Vec3, end: Vec3) -> Q3Result<()> {
        use q3_shared::tr_types::PolyVert;
        let (forward, len) = (end - start).normalized();
        if len < 100. {
            return Ok(());
        }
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
            (to - right, [1., 0.]),
            (from - right, [1., 1.]),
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
        Ok(())
    }

    /// `CG_Bullet`: renders bullet effects.
    /// ioq3 fix: include brush contents when tracing water boundaries.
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
        use q3_shared::surfaceflags::CONTENTS_WATER;
        if self.cv.cg_tracer_chance.value > 0.
            && let Some(start) = self.calc_muzzle_point(source_entity_num)
        {
            let from = self.point_contents(imp, start, 0)?;
            let to = self.point_contents(imp, end, 0)?;
            if from == to {
                if from & CONTENTS_WATER != 0 {
                    self.bubble_trail(imp, start, end, 32.)?;
                }
            } else if from & CONTENTS_WATER != 0 {
                let t = imp.cm_box_trace(end, start, Vec3::ZERO, Vec3::ZERO, 0, CONTENTS_WATER)?;
                self.bubble_trail(imp, start, t.endpos, 32.)?;
            } else if to & CONTENTS_WATER != 0 {
                let t = imp.cm_box_trace(start, end, Vec3::ZERO, Vec3::ZERO, 0, CONTENTS_WATER)?;
                self.bubble_trail(imp, t.endpos, end, 32.)?;
            }
            if self.random() < self.cv.cg_tracer_chance.value {
                self.tracer(imp, start, end)?;
            }
        }
        if flesh {
            self.bleed(end, flesh_entity_num);
            Ok(())
        } else {
            self.missile_hit_wall(
                imp,
                q3_bg::WP_MACHINEGUN,
                0,
                end,
                normal,
                IMPACTSOUND_DEFAULT,
            )
        }
    }
}

impl Cg {
    /// `CG_WeaponSelectable`.
    fn weapon_selectable(&self, w: i32) -> bool {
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
            if w > q3_bg::WP_GAUNTLET && self.weapon_selectable(w) {
                self.cg.weapon_select = w;
                break;
            }
        }
    }
}
