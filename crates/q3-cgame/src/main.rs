//! Initialization and the entry points of the cgame (port of
//! `code/cgame/cg_main.c`, retail baseq3).

use q3_bg::items::{BG_ITEMLIST, BG_NUM_ITEMS};
use q3_bg::{CS_GAME_VERSION, CS_ITEMS, CS_LEVEL_START_TIME, CS_MODELS, CS_MUSIC, CS_PLAYERS, CS_SOUNDS, GAME_VERSION};
use q3_bg::{GT_CTF, GT_TEAM, PERS_ATTACKER, TEAM_SPECTATOR, WP_MACHINEGUN};
use q3_common::error::Q3Result;
use q3_shared::parse::Parser;
use q3_shared::strings::atoi;
use q3_shared::tr_types::{RefDef, StereoFrame};
use q3_shared::{MAX_CLIENTS, MAX_MODELS, MAX_QPATH, MAX_SOUNDS};

use crate::local::*;
use crate::{CgameExport, CgameImport};

/// `sb_nums` of `CG_RegisterGraphics`.
const SB_NUMS: [&str; 11] = [
    "gfx/2d/numbers/zero_32b",
    "gfx/2d/numbers/one_32b",
    "gfx/2d/numbers/two_32b",
    "gfx/2d/numbers/three_32b",
    "gfx/2d/numbers/four_32b",
    "gfx/2d/numbers/five_32b",
    "gfx/2d/numbers/six_32b",
    "gfx/2d/numbers/seven_32b",
    "gfx/2d/numbers/eight_32b",
    "gfx/2d/numbers/nine_32b",
    "gfx/2d/numbers/minus_32b",
];

impl Cg {
    /// `CG_RegisterCvars`.
    /// ioq3 fix: register server-controlled movement variables with CVAR_SYSTEMINFO.
    pub fn register_cvars(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.cv
            .for_each(|cv, name, default, flags| imp.cvar_register(Some(cv), name, default, flags))?;

        // see if we are also running the server on this machine
        let var = imp.cvar_variable_string("sv_running");
        self.cgs.local_server = atoi(&var) != 0;

        self.force_model_modification_count = self.cv.cg_force_model.modification_count;

        imp.cvar_register(None, "model", DEFAULT_MODEL, CVAR_USERINFO | CVAR_ARCHIVE)?;
        imp.cvar_register(None, "headmodel", DEFAULT_MODEL, CVAR_USERINFO | CVAR_ARCHIVE)?;
        imp.cvar_register(None, "team_model", DEFAULT_TEAM_MODEL, CVAR_USERINFO | CVAR_ARCHIVE)?;
        imp.cvar_register(None, "team_headmodel", DEFAULT_TEAM_HEAD, CVAR_USERINFO | CVAR_ARCHIVE)?;
        Ok(())
    }

    /// `CG_ForceModelChange`.
    fn force_model_change(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        for i in 0..MAX_CLIENTS {
            if self.config_string(CS_PLAYERS + i).is_empty() {
                continue;
            }
            self.new_client_info(imp, i)?;
        }
        Ok(())
    }

    /// `CG_UpdateCvars`.
    /// ioq3 fix: honor a disabled team overlay in userinfo.
    pub fn update_cvars(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.cv.for_each(|cv, _, _, _| imp.cvar_update(cv))?;

        // check for modifications here

        // If team overlay is on, ask for updates from the server. If it's
        // off, let the server know so we don't receive it
        if self.draw.draw_team_overlay_modification_count != self.cv.cg_draw_team_overlay.modification_count {
            self.draw.draw_team_overlay_modification_count = self.cv.cg_draw_team_overlay.modification_count;

            if self.cv.cg_draw_team_overlay.integer > 0 {
                imp.cvar_set("teamoverlay", "1");
            } else {
                imp.cvar_set("teamoverlay", "0");
            }
        }

        // if force model changed
        if self.force_model_modification_count != self.cv.cg_force_model.modification_count {
            self.force_model_modification_count = self.cv.cg_force_model.modification_count;
            self.force_model_change(imp)?;
        }
        Ok(())
    }

    /// `CG_CrosshairPlayer`.
    pub fn crosshair_player_num(&self) -> i32 {
        if self.cg.time > self.cg.crosshair_client_time + 1000 {
            return -1;
        }
        self.cg.crosshair_client_num
    }

    /// `CG_LastAttacker`.
    pub fn last_attacker_num(&self) -> i32 {
        if self.cg.attacker_time == 0 {
            return -1;
        }
        self.snap().ps.persistant[PERS_ATTACKER]
    }

    /// `CG_RegisterItemSounds`: the server says this item is used on this
    /// level.
    fn register_item_sounds(&mut self, imp: &mut dyn CgameImport, item_num: usize) -> Q3Result<()> {
        let item = &BG_ITEMLIST[item_num];

        if let Some(s) = item.pickup_sound {
            imp.s_register_sound(s, false)?;
        }

        // parse the space separated precache string for other media
        let s = item.sounds;
        if s.is_empty() {
            return Ok(());
        }
        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            while i < bytes.len() && bytes[i] != b' ' {
                i += 1;
            }
            let len = i - start;
            if !(5..MAX_QPATH).contains(&len) {
                return Err(imp.error(&format!(
                    "PrecacheItem: {} has bad precache string",
                    item.classname.unwrap_or("")
                )));
            }
            let data = &s[start..i];
            if i < bytes.len() {
                i += 1;
            }
            if data.ends_with("wav") {
                imp.s_register_sound(data, false)?;
            }
        }
        Ok(())
    }

    /// `CG_RegisterSounds`: called during a precache command.
    fn register_sounds(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let build = self.cv.cg_build_script.integer != 0;
        let gametype = self.cgs.gametype;
        let m = &mut self.cgs.media;
        let mut snd = |name: &str, compressed: bool| imp.s_register_sound(name, compressed);

        m.one_minute_sound = snd("sound/feedback/1_minute.wav", true)?;
        m.five_minute_sound = snd("sound/feedback/5_minute.wav", true)?;
        m.sudden_death_sound = snd("sound/feedback/sudden_death.wav", true)?;
        m.one_frag_sound = snd("sound/feedback/1_frag.wav", true)?;
        m.two_frag_sound = snd("sound/feedback/2_frags.wav", true)?;
        m.three_frag_sound = snd("sound/feedback/3_frags.wav", true)?;
        m.count3_sound = snd("sound/feedback/three.wav", true)?;
        m.count2_sound = snd("sound/feedback/two.wav", true)?;
        m.count1_sound = snd("sound/feedback/one.wav", true)?;
        m.count_fight_sound = snd("sound/feedback/fight.wav", true)?;
        m.count_prepare_sound = snd("sound/feedback/prepare.wav", true)?;

        if gametype >= GT_TEAM || build {
            m.capture_award_sound = snd("sound/teamplay/flagcapture_yourteam.wav", true)?;
            m.red_leads_sound = snd("sound/feedback/redleads.wav", true)?;
            m.blue_leads_sound = snd("sound/feedback/blueleads.wav", true)?;
            m.teams_tied_sound = snd("sound/feedback/teamstied.wav", true)?;
            m.hit_team_sound = snd("sound/feedback/hit_teammate.wav", true)?;

            m.red_scored_sound = snd("sound/teamplay/voc_red_scores.wav", true)?;
            m.blue_scored_sound = snd("sound/teamplay/voc_blue_scores.wav", true)?;

            m.capture_your_team_sound = snd("sound/teamplay/flagcapture_yourteam.wav", true)?;
            m.capture_opponent_sound = snd("sound/teamplay/flagcapture_opponent.wav", true)?;

            m.return_your_team_sound = snd("sound/teamplay/flagreturn_yourteam.wav", true)?;
            m.return_opponent_sound = snd("sound/teamplay/flagreturn_opponent.wav", true)?;

            m.taken_your_team_sound = snd("sound/teamplay/flagtaken_yourteam.wav", true)?;
            m.taken_opponent_sound = snd("sound/teamplay/flagtaken_opponent.wav", true)?;

            if gametype == GT_CTF || build {
                m.red_flag_returned_sound = snd("sound/teamplay/voc_red_returned.wav", true)?;
                m.blue_flag_returned_sound = snd("sound/teamplay/voc_blue_returned.wav", true)?;
                m.enemy_took_your_flag_sound = snd("sound/teamplay/voc_enemy_flag.wav", true)?;
                m.your_team_took_enemy_flag_sound = snd("sound/teamplay/voc_team_flag.wav", true)?;
            }

            m.you_have_flag_sound = snd("sound/teamplay/voc_you_flag.wav", true)?;
            m.holy_shit_sound = snd("sound/feedback/voc_holyshit.wav", true)?;
            m.neutral_flag_returned_sound = snd("sound/teamplay/flagreturn_opponent.wav", true)?;
            m.your_team_took_the_flag_sound = snd("sound/teamplay/voc_team_1flag.wav", true)?;
            m.enemy_took_the_flag_sound = snd("sound/teamplay/voc_enemy_1flag.wav", true)?;
        }

        m.tracer_sound = snd("sound/weapons/machinegun/buletby1.wav", false)?;
        m.select_sound = snd("sound/weapons/change.wav", false)?;
        m.wear_off_sound = snd("sound/items/wearoff.wav", false)?;
        m.use_nothing_sound = snd("sound/items/use_nothing.wav", false)?;
        m.gib_sound = snd("sound/player/gibsplt1.wav", false)?;
        m.gib_bounce1_sound = snd("sound/player/gibimp1.wav", false)?;
        m.gib_bounce2_sound = snd("sound/player/gibimp2.wav", false)?;
        m.gib_bounce3_sound = snd("sound/player/gibimp3.wav", false)?;

        m.tele_in_sound = snd("sound/world/telein.wav", false)?;
        m.tele_out_sound = snd("sound/world/teleout.wav", false)?;
        m.respawn_sound = snd("sound/items/respawn1.wav", false)?;

        m.no_ammo_sound = snd("sound/weapons/noammo.wav", false)?;

        m.talk_sound = snd("sound/player/talk.wav", false)?;
        m.land_sound = snd("sound/player/land1.wav", false)?;

        m.hit_sound = snd("sound/feedback/hit.wav", false)?;

        m.impressive_sound = snd("sound/feedback/impressive.wav", true)?;
        m.excellent_sound = snd("sound/feedback/excellent.wav", true)?;
        m.denied_sound = snd("sound/feedback/denied.wav", true)?;
        m.humiliation_sound = snd("sound/feedback/humiliation.wav", true)?;
        m.assist_sound = snd("sound/feedback/assist.wav", true)?;
        m.defend_sound = snd("sound/feedback/defense.wav", true)?;

        m.taken_lead_sound = snd("sound/feedback/takenlead.wav", true)?;
        m.tied_lead_sound = snd("sound/feedback/tiedlead.wav", true)?;
        m.lost_lead_sound = snd("sound/feedback/lostlead.wav", true)?;

        m.watr_in_sound = snd("sound/player/watr_in.wav", false)?;
        m.watr_out_sound = snd("sound/player/watr_out.wav", false)?;
        m.watr_un_sound = snd("sound/player/watr_un.wav", false)?;

        m.jump_pad_sound = snd("sound/world/jumppad.wav", false)?;

        for i in 0..4 {
            let n = i + 1;
            m.footsteps[FOOTSTEP_NORMAL][i] = snd(&format!("sound/player/footsteps/step{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_BOOT][i] = snd(&format!("sound/player/footsteps/boot{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_FLESH][i] = snd(&format!("sound/player/footsteps/flesh{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_MECH][i] = snd(&format!("sound/player/footsteps/mech{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_ENERGY][i] = snd(&format!("sound/player/footsteps/energy{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_SPLASH][i] = snd(&format!("sound/player/footsteps/splash{n}.wav"), false)?;
            m.footsteps[FOOTSTEP_METAL][i] = snd(&format!("sound/player/footsteps/clank{n}.wav"), false)?;
        }

        // only register the items that the server says we need (retail
        // registers all item sounds; the CS_ITEMS check is commented out)
        for i in 1..BG_NUM_ITEMS {
            self.register_item_sounds(imp, i)?;
        }

        for i in 1..MAX_SOUNDS {
            let sound_name = self.config_string(CS_SOUNDS + i);
            if sound_name.is_empty() {
                break;
            }
            if sound_name.starts_with('*') {
                continue; // custom sound
            }
            let sound_name = sound_name.to_owned();
            self.cgs.game_sounds[i] = imp.s_register_sound(&sound_name, false)?;
        }

        // FIXME: only needed with item
        let m = &mut self.cgs.media;
        let mut snd = |name: &str| imp.s_register_sound(name, false);
        m.flight_sound = snd("sound/items/flight.wav")?;
        m.medkit_sound = snd("sound/items/use_medkit.wav")?;
        m.quad_sound = snd("sound/items/damage3.wav")?;
        m.sfx_lghit1 = snd("sound/weapons/lightning/lg_hit.wav")?;
        m.sfx_lghit2 = snd("sound/weapons/lightning/lg_hit2.wav")?;
        m.sfx_lghit3 = snd("sound/weapons/lightning/lg_hit3.wav")?;
        m.sfx_ric1 = snd("sound/weapons/machinegun/ric1.wav")?;
        m.sfx_ric2 = snd("sound/weapons/machinegun/ric2.wav")?;
        m.sfx_ric3 = snd("sound/weapons/machinegun/ric3.wav")?;
        m.sfx_railg = snd("sound/weapons/railgun/railgf1a.wav")?;
        m.sfx_rockexp = snd("sound/weapons/rocket/rocklx1a.wav")?;
        m.sfx_plasmaexp = snd("sound/weapons/plasma/plasmx1a.wav")?;

        m.regen_sound = snd("sound/items/regen.wav")?;
        m.protect_sound = snd("sound/items/protect3.wav")?;
        m.n_health_sound = snd("sound/items/n_health.wav")?;
        m.hgrenb1a_sound = snd("sound/weapons/grenade/hgrenb1a.wav")?;
        m.hgrenb2a_sound = snd("sound/weapons/grenade/hgrenb2a.wav")?;
        Ok(())
    }

    /// `CG_RegisterGraphics`: this function may execute for a couple of
    /// minutes with a slow disk.
    fn register_graphics(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        // clear any references to old media
        self.cg.refdef = RefDef::default();
        imp.r_clear_scene();

        let mapname = self.cgs.mapname.clone();
        self.loading_string(imp, &mapname)?;

        imp.r_load_world_map(&mapname)?;

        // precache status bar pics
        self.loading_string(imp, "game media")?;

        let build = self.cv.cg_build_script.integer != 0;
        let gametype = self.cgs.gametype;
        {
            let m = &mut self.cgs.media;
            for (i, name) in SB_NUMS.iter().enumerate() {
                m.number_shaders[i] = imp.r_register_shader(name)?;
            }

            m.bot_skill_shaders[0] = imp.r_register_shader("menu/art/skill1.tga")?;
            m.bot_skill_shaders[1] = imp.r_register_shader("menu/art/skill2.tga")?;
            m.bot_skill_shaders[2] = imp.r_register_shader("menu/art/skill3.tga")?;
            m.bot_skill_shaders[3] = imp.r_register_shader("menu/art/skill4.tga")?;
            m.bot_skill_shaders[4] = imp.r_register_shader("menu/art/skill5.tga")?;

            m.view_blood_shader = imp.r_register_shader("viewBloodBlend")?;

            m.defer_shader = imp.r_register_shader_no_mip("gfx/2d/defer.tga")?;

            m.scoreboard_name = imp.r_register_shader_no_mip("menu/tab/name.tga")?;
            m.scoreboard_ping = imp.r_register_shader_no_mip("menu/tab/ping.tga")?;
            m.scoreboard_score = imp.r_register_shader_no_mip("menu/tab/score.tga")?;
            m.scoreboard_time = imp.r_register_shader_no_mip("menu/tab/time.tga")?;

            m.rail_core_shader = imp.r_register_shader("railCore")?;
            m.rail_rings_shader = imp.r_register_shader("railDisc")?;
            m.bullet_explosion_shader = imp.r_register_shader("bulletExplosion")?;
            m.rail_explosion_shader = imp.r_register_shader("railExplosion")?;
            m.grenade_explosion_shader = imp.r_register_shader("grenadeExplosion")?;
            m.bfg_explosion_shader = imp.r_register_shader("bfgExplosion")?;
            m.plasma_explosion_shader = imp.r_register_shader("plasmaExplosion")?;
            m.lightning_shader = imp.r_register_shader("lightningBoltNew")?;
            m.lightning_explosion_model = imp.r_register_model("models/weaphits/crackle.md3")?;
            m.rocket_explosion_shader = imp.r_register_shader("rocketExplosion")?;
            m.smoke_puff_shader = imp.r_register_shader("smokePuff")?;
            m.smoke_puff_rage_pro_shader = imp.r_register_shader("smokePuffRagePro")?;
            m.shotgun_smoke_puff_shader = imp.r_register_shader("shotgunSmokePuff")?;
            m.plasma_ball_shader = imp.r_register_shader("sprites/plasma1")?;
            m.blood_trail_shader = imp.r_register_shader("bloodTrail")?;
            m.lagometer_shader = imp.r_register_shader("lagometer")?;
            m.connection_shader = imp.r_register_shader("disconnected")?;

            m.water_bubble_shader = imp.r_register_shader("waterBubble")?;

            m.tracer_shader = imp.r_register_shader("gfx/misc/tracer")?;
            m.select_shader = imp.r_register_shader("gfx/2d/select")?;

            for (i, shader) in m.crosshair_shader.iter_mut().enumerate() {
                let c = (b'a' + i as u8) as char;
                *shader = imp.r_register_shader(&format!("gfx/2d/crosshair{c}"))?;
            }

            m.back_tile_shader = imp.r_register_shader("gfx/2d/backtile")?;
            m.noammo_shader = imp.r_register_shader("icons/noammo")?;

            // powerup shaders
            m.quad_shader = imp.r_register_shader("powerups/quad")?;
            m.quad_weapon_shader = imp.r_register_shader("powerups/quadWeapon")?;
            m.battle_suit_shader = imp.r_register_shader("powerups/battleSuit")?;
            m.battle_weapon_shader = imp.r_register_shader("powerups/battleWeapon")?;
            m.invis_shader = imp.r_register_shader("powerups/invisibility")?;
            m.regen_shader = imp.r_register_shader("powerups/regen")?;
            m.haste_puff_shader = imp.r_register_shader("hasteSmokePuff")?;

            if gametype == GT_CTF || build {
                m.red_cube_model = imp.r_register_model("models/powerups/orb/r_orb.md3")?;
                m.blue_cube_model = imp.r_register_model("models/powerups/orb/b_orb.md3")?;
                m.red_cube_icon = imp.r_register_shader("icons/skull_red")?;
                m.blue_cube_icon = imp.r_register_shader("icons/skull_blue")?;
            }

            if gametype == GT_CTF || build {
                m.red_flag_model = imp.r_register_model("models/flags/r_flag.md3")?;
                m.blue_flag_model = imp.r_register_model("models/flags/b_flag.md3")?;
                m.red_flag_shader[0] = imp.r_register_shader_no_mip("icons/iconf_red1")?;
                m.red_flag_shader[1] = imp.r_register_shader_no_mip("icons/iconf_red2")?;
                m.red_flag_shader[2] = imp.r_register_shader_no_mip("icons/iconf_red3")?;
                m.blue_flag_shader[0] = imp.r_register_shader_no_mip("icons/iconf_blu1")?;
                m.blue_flag_shader[1] = imp.r_register_shader_no_mip("icons/iconf_blu2")?;
                m.blue_flag_shader[2] = imp.r_register_shader_no_mip("icons/iconf_blu3")?;
            }

            if gametype >= GT_TEAM || build {
                m.friend_shader = imp.r_register_shader("sprites/foe")?;
                m.red_quad_shader = imp.r_register_shader("powerups/blueflag")?;
                m.team_status_bar = imp.r_register_shader("gfx/2d/colorbar.tga")?;
            }

            m.armor_model = imp.r_register_model("models/powerups/armor/armor_yel.md3")?;
            m.armor_icon = imp.r_register_shader_no_mip("icons/iconr_yellow")?;

            m.machinegun_brass_model = imp.r_register_model("models/weapons2/shells/m_shell.md3")?;
            m.shotgun_brass_model = imp.r_register_model("models/weapons2/shells/s_shell.md3")?;

            m.gib_abdomen = imp.r_register_model("models/gibs/abdomen.md3")?;
            m.gib_arm = imp.r_register_model("models/gibs/arm.md3")?;
            m.gib_chest = imp.r_register_model("models/gibs/chest.md3")?;
            m.gib_fist = imp.r_register_model("models/gibs/fist.md3")?;
            m.gib_foot = imp.r_register_model("models/gibs/foot.md3")?;
            m.gib_forearm = imp.r_register_model("models/gibs/forearm.md3")?;
            m.gib_intestine = imp.r_register_model("models/gibs/intestine.md3")?;
            m.gib_leg = imp.r_register_model("models/gibs/leg.md3")?;
            m.gib_skull = imp.r_register_model("models/gibs/skull.md3")?;
            m.gib_brain = imp.r_register_model("models/gibs/brain.md3")?;

            m.smoke2 = imp.r_register_model("models/weapons2/shells/s_shell.md3")?;

            m.balloon_shader = imp.r_register_shader("sprites/balloon3")?;

            m.blood_explosion_shader = imp.r_register_shader("bloodExplosion")?;

            m.bullet_flash_model = imp.r_register_model("models/weaphits/bullet.md3")?;
            m.ring_flash_model = imp.r_register_model("models/weaphits/ring02.md3")?;
            m.dish_flash_model = imp.r_register_model("models/weaphits/boom01.md3")?;
            m.teleport_effect_model = imp.r_register_model("models/misc/telep.md3")?;
            m.teleport_effect_shader = imp.r_register_shader("teleportEffect")?;

            m.invulnerability_powerup_model = imp.r_register_model("models/powerups/shield/shield.md3")?;
            m.medal_impressive = imp.r_register_shader_no_mip("medal_impressive")?;
            m.medal_excellent = imp.r_register_shader_no_mip("medal_excellent")?;
            m.medal_gauntlet = imp.r_register_shader_no_mip("medal_gauntlet")?;
            m.medal_defend = imp.r_register_shader_no_mip("medal_defend")?;
            m.medal_assist = imp.r_register_shader_no_mip("medal_assist")?;
            m.medal_capture = imp.r_register_shader_no_mip("medal_capture")?;
        }

        self.cg_items.iter_mut().for_each(|i| *i = ItemInfo::default());
        self.cg_weapons.iter_mut().for_each(|w| *w = WeaponInfo::default());

        // only register the items that the server says we need
        let items = self.config_string(CS_ITEMS).as_bytes().to_vec();
        for i in 1..BG_NUM_ITEMS {
            if items.get(i) == Some(&b'1') || build {
                self.loading_item(imp, i)?;
                self.register_item_visuals(imp, i)?;
            }
        }

        // wall marks
        {
            let m = &mut self.cgs.media;
            m.bullet_mark_shader = imp.r_register_shader("gfx/damage/bullet_mrk")?;
            m.burn_mark_shader = imp.r_register_shader("gfx/damage/burn_med_mrk")?;
            m.hole_mark_shader = imp.r_register_shader("gfx/damage/hole_lg_mrk")?;
            m.energy_mark_shader = imp.r_register_shader("gfx/damage/plasma_mrk")?;
            m.shadow_mark_shader = imp.r_register_shader("markShadow")?;
            m.wake_mark_shader = imp.r_register_shader("wake")?;
            m.blood_mark_shader = imp.r_register_shader("bloodMark")?;
        }

        // register the inline models
        self.cgs.num_inline_models = imp.cm_num_inline_models();
        for i in 1..self.cgs.num_inline_models.clamp(0, MAX_MODELS as i32) as usize {
            let name = format!("*{i}");
            self.cgs.inline_draw_model[i] = imp.r_register_model(&name)?;
            let (mins, maxs) = imp.r_model_bounds(self.cgs.inline_draw_model[i]);
            for j in 0..3 {
                self.cgs.inline_model_midpoints[i][j] = mins[j] + 0.5 * (maxs[j] - mins[j]);
            }
        }

        // register all the server specified models
        for i in 1..MAX_MODELS {
            let model_name = self.config_string(CS_MODELS + i);
            if model_name.is_empty() {
                break;
            }
            let model_name = model_name.to_owned();
            self.cgs.game_models[i] = imp.r_register_model(&model_name)?;
        }

        self.clear_particles(imp)?;
        Ok(())
    }

    /// `CG_BuildSpectatorString`.
    pub fn build_spectator_string(&mut self) {
        let mut list = String::new();
        for ci in &self.cgs.clientinfo {
            if ci.info_valid && ci.team == TEAM_SPECTATOR {
                list.push_str(&ci.name);
                list.push_str("     ");
            }
        }
        // Q_strcat into a MAX_STRING_CHARS buffer
        let mut end = list.len().min(q3_shared::MAX_STRING_CHARS - 1);
        while !list.is_char_boundary(end) {
            end -= 1;
        }
        list.truncate(end);
        self.cg.spectator_list = list;
        let i = self.cg.spectator_list.len() as i32;
        if i != self.cg.spectator_len {
            self.cg.spectator_len = i;
            self.cg.spectator_width = -1.0;
        }
    }

    /// `CG_RegisterClients`.
    fn register_clients(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let me = self.cg.client_num.clamp(0, MAX_CLIENTS as i32 - 1) as usize;
        self.loading_client(imp, me)?;
        self.new_client_info(imp, me)?;

        for i in 0..MAX_CLIENTS {
            if me == i {
                continue;
            }
            if self.config_string(CS_PLAYERS + i).is_empty() {
                continue;
            }
            self.loading_client(imp, i)?;
            self.new_client_info(imp, i)?;
        }
        self.build_spectator_string();
        Ok(())
    }

    /// `CG_StartMusic`.
    pub fn start_music(&mut self, imp: &mut dyn CgameImport) {
        // start the background music
        let s = self.config_string(CS_MUSIC).to_owned();
        let mut p = Parser::new("music", &s);
        let parm1 = q3_shared::strings::truncate(p.parse(), MAX_QPATH - 1).to_owned();
        let parm2 = q3_shared::strings::truncate(p.parse(), MAX_QPATH - 1).to_owned();
        imp.s_start_background_track(&parm1, &parm2);
    }

    /// `CG_Init`: called after every level change or subsystem restart.
    /// Will perform callbacks to make the loading info screen update.
    pub fn cg_init(
        &mut self,
        imp: &mut dyn CgameImport,
        server_message_num: i32,
        server_command_sequence: i32,
        client_num: i32,
    ) -> Q3Result<()> {
        // clear everything
        let (rand_seed, puff_seed) = (self.rand_seed, self.puff_seed);
        *self = Cg::new();
        self.rand_seed = rand_seed;
        self.puff_seed = puff_seed;

        self.cg.client_num = client_num;

        self.cgs.processed_snapshot_num = server_message_num;
        self.cgs.server_command_sequence = server_command_sequence;

        // load a few needed things before we do any screen updates
        self.cgs.media.charset_shader = imp.r_register_shader("gfx/2d/bigchars")?;
        self.cgs.media.white_shader = imp.r_register_shader("white")?;
        self.cgs.media.charset_prop = imp.r_register_shader_no_mip("menu/art/font1_prop.tga")?;
        self.cgs.media.charset_prop_glow = imp.r_register_shader_no_mip("menu/art/font1_prop_glo.tga")?;
        self.cgs.media.charset_prop_b = imp.r_register_shader_no_mip("menu/art/font2_prop.tga")?;

        self.register_cvars(imp)?;

        self.init_console_commands(imp);

        self.cg.weapon_select = WP_MACHINEGUN;

        // for compatibility, default to unset for old servers
        self.cgs.redflag = -1;
        self.cgs.blueflag = -1;
        self.cgs.flag_status = -1;

        // get the rendering configuration from the client system
        *self.cgs.glconfig = imp.get_glconfig();
        self.cgs.screen_x_scale = self.cgs.glconfig.vid_width as f32 / 640.0;
        self.cgs.screen_y_scale = self.cgs.glconfig.vid_height as f32 / 480.0;

        // get the gamestate from the client system
        self.cgs.game_state = imp.get_game_state();

        // check version
        let s = self.config_string(CS_GAME_VERSION);
        if s != GAME_VERSION {
            let msg = format!("Client/Server game mismatch: {GAME_VERSION}/{s}");
            return Err(imp.error(&msg));
        }

        self.cgs.level_start_time = atoi(self.config_string(CS_LEVEL_START_TIME));

        self.parse_serverinfo(imp);

        // load the new map
        self.loading_string(imp, "collision map")?;

        let mapname = self.cgs.mapname.clone();
        imp.cm_load_map(&mapname)?;

        self.cg.loading = true; // force players to load instead of defer

        self.loading_string(imp, "sounds")?;

        self.register_sounds(imp)?;

        self.loading_string(imp, "graphics")?;

        self.register_graphics(imp)?;

        self.loading_string(imp, "clients")?;

        self.register_clients(imp)?; // if low on memory, some clients will be deferred

        self.cg.loading = false; // future players will be deferred

        self.init_local_entities();

        self.init_mark_polys();

        // remove the last loading update
        self.cg.info_screen_text.clear();

        // Make sure we have update values (scores)
        self.set_config_values(imp);

        self.start_music(imp);

        self.loading_string(imp, "")?;

        self.shader_state_changed(imp)?;

        imp.s_clear_looping_sounds(true);
        Ok(())
    }
}

impl CgameExport for Cg {
    fn init(
        &mut self,
        imp: &mut dyn CgameImport,
        server_message_num: i32,
        server_command_sequence: i32,
        client_num: i32,
    ) -> Q3Result<()> {
        self.cg_init(imp, server_message_num, server_command_sequence, client_num)
    }

    /// `CG_Shutdown`: some mods may need to do cleanup work here, like
    /// closing files or archiving session data.
    fn shutdown(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<()> {
        Ok(())
    }

    fn console_command(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
        self.cg_console_command(imp)
    }

    fn draw_active_frame(
        &mut self,
        imp: &mut dyn CgameImport,
        server_time: i32,
        stereo_view: StereoFrame,
        demo_playback: bool,
    ) -> Q3Result<()> {
        self.cg_draw_active_frame(imp, server_time, stereo_view, demo_playback)
    }

    fn crosshair_player(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<i32> {
        Ok(self.crosshair_player_num())
    }

    fn last_attacker(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<i32> {
        Ok(self.last_attacker_num())
    }

    /// `CG_KeyEvent`: empty without `MISSIONPACK`.
    fn key_event(&mut self, _imp: &mut dyn CgameImport, _key: i32, _down: bool) -> Q3Result<()> {
        Ok(())
    }

    /// `CG_MouseEvent`: empty without `MISSIONPACK`.
    fn mouse_event(&mut self, _imp: &mut dyn CgameImport, _dx: i32, _dy: i32) -> Q3Result<()> {
        Ok(())
    }

    /// `CG_EventHandling`: empty without `MISSIONPACK`.
    fn event_handling(&mut self, _imp: &mut dyn CgameImport, _kind: i32) -> Q3Result<()> {
        Ok(())
    }
}
