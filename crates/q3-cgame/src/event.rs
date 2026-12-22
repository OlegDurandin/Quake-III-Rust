//! Handle entity events at snapshot or playerstate transitions (port of
//! `code/cgame/cg_event.c`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::CgameImport;
use crate::local::*;

/// `CG_PlaceString`: "1st", "2nd", "Tied for 3rd", ... with color codes.
pub fn place_string(rank: i32) -> String {
    let tied = rank & q3_bg::RANK_TIED_FLAG != 0;
    let n = rank & !q3_bg::RANK_TIED_FLAG;
    let place = match n {
        1 => "^41st^7".to_owned(),
        2 => "^12nd^7".to_owned(),
        3 => "^33rd^7".to_owned(),
        _ => {
            let suffix = if (11..=13).contains(&(n % 100)) {
                "th"
            } else {
                match n % 10 {
                    1 => "st",
                    2 => "nd",
                    3 => "rd",
                    _ => "th",
                }
            };
            format!("{n}{suffix}")
        }
    };
    if tied {
        format!("Tied for {place}")
    } else {
        place
    }
}

impl Cg {
    /// `CG_PainEvent`: also called by playerstate transition.
    pub fn pain_event(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        health: i32,
    ) -> Q3Result<()> {
        let c = &mut self.cg_entities[cent];
        if self.cg.time - c.pe.pain_time < 500 {
            return Ok(());
        }
        c.pe.pain_time = self.cg.time;
        c.pe.pain_direction ^= 1;
        let client = c.current_state.client_num;
        let entity = c.current_state.number;
        let level = match health {
            ..=24 => 25,
            25..=49 => 50,
            50..=74 => 75,
            _ => 100,
        };
        let sound = self.custom_sound(imp, client, &format!("*pain{level}_1.wav"))?;
        imp.s_start_sound(None, entity, CHAN_VOICE, sound)
    }

    /// `CG_UseItem`.
    fn use_item(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        use q3_bg::*;
        let s = self.cg_entities[cent].current_state;
        let number = (s.event & !EV_EVENT_BITS) - EV_USE_ITEM0;
        let number = if (0..=HI_NUM_HOLDABLE).contains(&number) {
            number
        } else {
            0
        };
        if s.number == self.snap().ps.client_num {
            let item = q3_bg::item_list()
                .iter()
                .find(|it| it.gi_type == IT_HOLDABLE && it.gi_tag == number)
                .and_then(|it| it.pickup_name);
            let msg =
                item.map_or_else(|| "No item to use".to_owned(), |name| format!("Use {name}"));
            self.center_print(&msg, 144, 16);
        }
        let sound = match number {
            HI_TELEPORTER => return Ok(()),
            HI_MEDKIT => {
                if let Some(ci) = self.cgs.clientinfo.get_mut(s.client_num as usize) {
                    ci.medkit_usage_time = self.cg.time;
                }
                self.cgs.media.medkit_sound
            }
            _ => self.cgs.media.use_nothing_sound,
        };
        imp.s_start_sound(None, s.number, CHAN_BODY, sound)
    }

    /// `CG_ItemPickup`.
    fn item_pickup(&mut self, number: usize) {
        let item = &q3_bg::item_list()[number];
        self.cg.item_pickup = number as i32;
        self.cg.item_pickup_time = self.cg.time;
        self.cg.item_pickup_blend_time = self.cg.time;
        if item.gi_type == q3_bg::IT_WEAPON
            && item.gi_tag != q3_bg::WP_MACHINEGUN
            && self.cv.cg_autoswitch.integer != 0
        {
            self.cg.weapon_select_time = self.cg.time;
            self.cg.weapon_select = item.gi_tag;
        }
    }

    /// `CG_EntityEvent`: an entity has an event value; also called by
    /// `CG_CheckPlayerstateEvents`.
    pub fn entity_event(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        position: Vec3,
    ) -> Q3Result<()> {
        use q3_bg::*;

        let s = self.cg_entities[cent].current_state;
        let event = (if s.e_type >= ET_EVENTS {
            s.e_type - ET_EVENTS
        } else {
            s.event
        }) & !EV_EVENT_BITS;
        let owner = if s.e_flags & EF_PLAYER_EVENT != 0 {
            s.other_entity_num
        } else {
            s.number
        };
        let media = &self.cgs.media;
        if self.cv.cg_debug_events.integer != 0 {
            imp.print(&format!("ent:{} event:{}\n", s.number, event));
        }
        let sound = match event {
            EV_FIRE_WEAPON => {
                self.fire_weapon(imp, cent)?;
                0
            }
            EV_ITEM_PICKUP | EV_GLOBAL_ITEM_PICKUP => {
                let index = s.event_parm as usize;
                if !(1..q3_bg::num_items()).contains(&index) {
                    return Ok(());
                }
                let item = &q3_bg::item_list()[index];
                let sound =
                    if event == EV_ITEM_PICKUP && matches!(item.gi_type, IT_POWERUP | IT_TEAM) {
                        media.n_health_sound
                    } else if event == EV_ITEM_PICKUP && item.gi_type == IT_PERSISTANT_POWERUP {
                        0
                    } else if let Some(path) = item.pickup_sound {
                        imp.s_register_sound(path, false)?
                    } else {
                        0
                    };
                if sound != 0 {
                    let source = if event == EV_GLOBAL_ITEM_PICKUP {
                        self.snap().ps.client_num
                    } else {
                        s.number
                    };
                    imp.s_start_sound(None, source, CHAN_AUTO, sound)?;
                }
                if s.number == self.snap().ps.client_num {
                    self.item_pickup(index);
                }
                0
            }
            EV_ITEM_RESPAWN => {
                self.cg_entities[cent].item_respawn_time = Some(self.cg.time);
                media.respawn_sound
            }
            EV_JUMP_PAD => {
                let shader = media.smoke_puff_shader;
                let sound = media.jump_pad_sound;
                self.smoke_puff(
                    position,
                    q3_shared::math::Vec3([0., 0., 1.]),
                    32.,
                    1.,
                    1.,
                    1.,
                    0.33,
                    1000.,
                    self.cg.time,
                    0,
                    LEF_PUFF_DONT_SCALE,
                    shader,
                );
                imp.s_start_sound(Some(position), -1, CHAN_VOICE, sound)?;
                self.custom_sound(imp, owner, "*jump1.wav")?
            }
            EV_FALL_SHORT | EV_FALL_MEDIUM | EV_FALL_FAR => {
                if owner == self.snap().ps.client_num {
                    self.cg.land_change = match event {
                        EV_FALL_SHORT => -8.,
                        EV_FALL_MEDIUM => -16.,
                        _ => -24.,
                    };
                    self.cg.land_time = self.cg.time;
                }
                match event {
                    EV_FALL_SHORT => self.cgs.media.land_sound,
                    EV_FALL_MEDIUM => self.custom_sound(imp, s.client_num, "*pain100_1.wav")?,
                    _ => self.custom_sound(imp, s.client_num, "*fall1.wav")?,
                }
            }
            EV_STEP_4..=EV_STEP_16 => {
                if owner == self.snap().ps.client_num
                    && !self.cg.demo_playback
                    && self.snap().ps.pm_flags & PMF_FOLLOW == 0
                    && self.cv.cg_nopredict.integer == 0
                    && self.cv.cg_synchronous_clients.integer == 0
                {
                    let prev = (1. - (self.cg.time - self.cg.step_time) as f32 / STEP_TIME as f32)
                        .clamp(0., 1.)
                        * self.cg.step_change;
                    self.cg.step_change = (prev + 4. * (event - EV_STEP_4 + 1) as f32).min(32.);
                    self.cg.step_time = self.cg.time;
                }
                0
            }
            EV_PLAYER_TELEPORT_IN => {
                self.spawn_effect(position);
                self.cgs.media.tele_in_sound
            }
            EV_PLAYER_TELEPORT_OUT => {
                self.spawn_effect(position);
                self.cgs.media.tele_out_sound
            }
            EV_CHANGE_WEAPON => media.select_sound,
            EV_NOAMMO => {
                if owner == self.snap().ps.client_num {
                    self.out_of_ammo_change(imp)?;
                }
                self.cgs.media.no_ammo_sound
            }
            EV_JUMP => self.custom_sound(imp, s.client_num, "*jump1.wav")?,
            EV_DEATH1 | EV_DEATH2 | EV_DEATH3 => self.custom_sound(
                imp,
                s.client_num,
                &format!("*death{}.wav", event - EV_DEATH1 + 1),
            )?,
            EV_PAIN => {
                if owner != self.cg.predicted_player_state.client_num {
                    self.pain_event(imp, cent, s.event_parm)?;
                }
                0
            }
            EV_GIB_PLAYER => {
                self.gib_player(imp, position)?;
                if s.e_flags & EF_KAMIKAZE == 0 {
                    self.cgs.media.gib_sound
                } else {
                    0
                }
            }
            EV_FOOTSTEP | EV_FOOTSTEP_METAL | EV_FOOTSPLASH | EV_FOOTWADE | EV_SWIM => {
                if self.cv.cg_footsteps.integer == 0 {
                    return Ok(());
                }
                let kind = match event {
                    EV_FOOTSTEP => self
                        .cgs
                        .clientinfo
                        .get(s.client_num as usize)
                        .map_or(FOOTSTEP_NORMAL, |ci| ci.footsteps),
                    EV_FOOTSTEP_METAL => FOOTSTEP_METAL,
                    _ => FOOTSTEP_SPLASH,
                };
                let variant = (self.rand() & 3) as usize;
                self.cgs.media.footsteps[kind][variant]
            }
            EV_TAUNT => self.custom_sound(imp, s.client_num, "*taunt.wav")?,
            EV_WATER_CLEAR => self.custom_sound(imp, s.client_num, "*gasp.wav")?,
            EV_USE_ITEM0..=EV_USE_ITEM15 => {
                self.use_item(imp, cent)?;
                0
            }
            EV_POWERUP_QUAD | EV_POWERUP_BATTLESUIT | EV_POWERUP_REGEN => {
                let (pw, sound) = match event {
                    EV_POWERUP_QUAD => (PW_QUAD, media.quad_sound),
                    EV_POWERUP_REGEN => (PW_REGEN, media.regen_sound),
                    _ => (PW_BATTLESUIT, media.protect_sound),
                };
                if owner == self.snap().ps.client_num {
                    self.cg.powerup_active = pw;
                    self.cg.powerup_time = self.cg.time;
                }
                sound
            }
            EV_STOPLOOPINGSOUND => {
                imp.s_stop_looping_sound(owner);
                self.cg_entities[cent].current_state.loop_sound = 0;
                0
            }
            EV_DEBUG_LINE => {
                self.beam(imp, cent)?;
                0
            }
            EV_ITEM_POP => media.respawn_sound,
            EV_WATER_TOUCH => media.watr_in_sound,
            EV_WATER_LEAVE => media.watr_out_sound,
            EV_WATER_UNDER => media.watr_un_sound,
            EV_GENERAL_SOUND | EV_GLOBAL_SOUND => {
                if let Some(&h) = self.cgs.game_sounds.get(s.event_parm as usize) {
                    if h != 0 {
                        h
                    } else {
                        let path = self.config_string(CS_SOUNDS + s.event_parm as usize);
                        if path.is_empty() {
                            0
                        } else {
                            self.custom_sound(imp, s.client_num, path)?
                        }
                    }
                } else {
                    0
                }
            }

            EV_RAILTRAIL => {
                self.rail_trail(imp, s.client_num as usize, s.origin2, s.pos.tr_base)?;
                if s.event_parm != 255 {
                    self.missile_hit_wall(
                        imp,
                        WP_RAILGUN,
                        s.client_num,
                        position,
                        q3_shared::math::byte_to_dir(s.event_parm),
                        IMPACTSOUND_DEFAULT,
                    )?;
                }
                0
            }
            EV_MISSILE_HIT => {
                self.missile_hit_player(
                    imp,
                    s.weapon,
                    position,
                    q3_shared::math::byte_to_dir(s.event_parm),
                    s.other_entity_num,
                )?;
                0
            }
            EV_MISSILE_MISS | EV_MISSILE_MISS_METAL => {
                self.missile_hit_wall(
                    imp,
                    s.weapon,
                    s.client_num,
                    position,
                    q3_shared::math::byte_to_dir(s.event_parm),
                    if event == EV_MISSILE_MISS_METAL {
                        IMPACTSOUND_METAL
                    } else {
                        IMPACTSOUND_DEFAULT
                    },
                )?;
                0
            }
            EV_BULLET_HIT_WALL | EV_BULLET_HIT_FLESH => {
                self.bullet(
                    imp,
                    s.pos.tr_base,
                    s.other_entity_num,
                    q3_shared::math::byte_to_dir(s.event_parm),
                    event == EV_BULLET_HIT_FLESH,
                    s.event_parm,
                )?;
                0
            }
            EV_SHOTGUN => {
                self.shotgun_fire(imp, &s)?;
                0
            }
            EV_GLOBAL_TEAM_SOUND => {
                let team = self
                    .cgs
                    .clientinfo
                    .get(self.cg.client_num as usize)
                    .map_or(TEAM_SPECTATOR, |ci| ci.team);
                let powerups = &self.snap().ps.powerups;
                let snd = match s.event_parm {
                    GTS_RED_CAPTURE | GTS_BLUE_CAPTURE => {
                        if team
                            == if s.event_parm == GTS_RED_CAPTURE {
                                TEAM_RED
                            } else {
                                TEAM_BLUE
                            }
                        {
                            media.capture_your_team_sound
                        } else {
                            media.capture_opponent_sound
                        }
                    }
                    GTS_RED_RETURN | GTS_BLUE_RETURN => {
                        if team
                            == if s.event_parm == GTS_RED_RETURN {
                                TEAM_RED
                            } else {
                                TEAM_BLUE
                            }
                        {
                            media.return_your_team_sound
                        } else {
                            media.return_opponent_sound
                        }
                    }
                    GTS_RED_TAKEN | GTS_BLUE_TAKEN => {
                        let (taker, flag) = if s.event_parm == GTS_RED_TAKEN {
                            (TEAM_RED, PW_BLUEFLAG)
                        } else {
                            (TEAM_BLUE, PW_REDFLAG)
                        };
                        if !matches!(team, TEAM_RED | TEAM_BLUE)
                            || powerups[flag as usize] != 0
                            || powerups[PW_NEUTRALFLAG as usize] != 0
                        {
                            0
                        } else if team == taker {
                            media.your_team_took_enemy_flag_sound
                        } else {
                            media.enemy_took_your_flag_sound
                        }
                    }
                    GTS_REDTEAM_SCORED => media.red_scored_sound,
                    GTS_BLUETEAM_SCORED => media.blue_scored_sound,
                    GTS_REDTEAM_TOOK_LEAD => media.red_leads_sound,
                    GTS_BLUETEAM_TOOK_LEAD => media.blue_leads_sound,
                    GTS_TEAMS_ARE_TIED => media.teams_tied_sound,
                    _ => 0,
                };
                let returned = match s.event_parm {
                    GTS_RED_RETURN => media.blue_flag_returned_sound,
                    GTS_BLUE_RETURN => media.red_flag_returned_sound,
                    _ => 0,
                };
                self.add_buffered_sound(snd);
                self.add_buffered_sound(returned);
                0
            }
            EV_OBITUARY => {
                self.obituary(imp, &s);
                0
            }
            EV_SCOREPLUM => {
                self.score_plum(s.other_entity_num, position, s.time);
                0
            }
            EV_GRENADE_BOUNCE => {
                if self.rand() & 1 != 0 {
                    self.cgs.media.hgrenb1a_sound
                } else {
                    self.cgs.media.hgrenb2a_sound
                }
            }
            _ => 0,
        };
        if sound != 0 && matches!(event, EV_GLOBAL_SOUND | EV_GLOBAL_ITEM_PICKUP) {
            imp.s_start_sound(None, self.snap().ps.client_num, CHAN_AUTO, sound)?;
        } else if sound != 0 {
            let channel = match event {
                EV_FOOTSTEP | EV_FOOTSTEP_METAL | EV_FOOTSPLASH | EV_FOOTWADE | EV_SWIM
                | EV_GIB_PLAYER => CHAN_BODY,
                EV_JUMP | EV_JUMP_PAD | EV_TAUNT | EV_FALL_MEDIUM | EV_DEATH1 | EV_DEATH2
                | EV_DEATH3 | EV_GENERAL_SOUND => CHAN_VOICE,
                EV_POWERUP_QUAD | EV_POWERUP_BATTLESUIT | EV_POWERUP_REGEN => CHAN_ITEM,
                _ => CHAN_AUTO,
            };
            imp.s_start_sound(None, owner, channel, sound)?;
        }
        Ok(())
    }

    /// `CG_CheckEvents`.
    pub fn check_events(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let time = self.snap().server_time;
        let c = &mut self.cg_entities[cent];
        let s = &mut c.current_state;
        if s.e_type > q3_bg::ET_EVENTS {
            if c.previous_event != 0 {
                return Ok(());
            }
            if s.e_flags & q3_bg::EF_PLAYER_EVENT != 0 {
                s.number = s.other_entity_num;
            }
            s.event = s.e_type - q3_bg::ET_EVENTS;
            c.previous_event = 1;
        } else {
            if c.previous_event == s.event {
                return Ok(());
            }
            c.previous_event = s.event;
            if s.event & !q3_bg::EV_EVENT_BITS == 0 {
                return Ok(());
            }
        }
        let origin = q3_bg::bg_evaluate_trajectory(&s.pos, time)?;
        c.lerp_origin = origin;
        self.set_entity_sound_position(imp, cent)?;
        self.entity_event(imp, cent, origin)
    }
}

impl Cg {
    /// `CG_Obituary`. Under the Ferrovane profile, its own lines for its
    /// weapons, the slag and falls.
    fn obituary(&mut self, imp: &mut dyn CgameImport, s: &q3_shared::state::EntityState) {
        use q3_bg::*;
        let Some(ci) = self.cgs.clientinfo.get(s.other_entity_num as usize) else {
            return;
        };
        let victim = format!("{}^7", ci.name);
        let cause = s.event_parm;
        let killer = self
            .cgs
            .clientinfo
            .get(s.other_entity_num2 as usize)
            .map(|ci| format!("{}^7", ci.name));
        if s.other_entity_num == s.other_entity_num2 {
            let (possessive, reflexive) = match ci.gender {
                GENDER_FEMALE => ("her", "herself"),
                GENDER_NEUTER => ("its", "itself"),
                _ => ("his", "himself"),
            };
            let fv = matches!(q3_bg::profile::get(), q3_bg::profile::Profile::Ferrovane);
            let msg = match cause {
                MOD_GRENADE_SPLASH if fv => format!("stepped in {possessive} own slag"),
                MOD_GRENADE_SPLASH => format!("tripped on {possessive} own grenade"),
                MOD_ROCKET_SPLASH => format!("blew {reflexive} up"),
                MOD_PLASMA_SPLASH => format!("melted {reflexive}"),
                MOD_BFG_SPLASH => "should have used a smaller gun".to_owned(),
                _ => format!("killed {reflexive}"),
            };
            imp.print(&format!("{victim} {msg}.\n"));
            return;
        }
        let fv = matches!(q3_bg::profile::get(), q3_bg::profile::Profile::Ferrovane);
        let single = match cause {
            MOD_LAVA if fv => "fell into the slag",
            MOD_FALLING if fv => "broke its legs",
            MOD_SUICIDE => "suicides",
            MOD_FALLING => "cratered",
            MOD_CRUSH => "was squished",
            MOD_WATER => "sank like a rock",
            MOD_SLIME => "melted",
            MOD_LAVA => "does a back flip into the lava",
            MOD_TARGET_LASER => "saw the light",
            MOD_TRIGGER_HURT => "was in the wrong place",
            _ => "",
        };
        if !single.is_empty() {
            imp.print(&format!("{victim} {single}.\n"));
            return;
        }
        let Some(killer) = killer else {
            imp.print(&format!("{victim} died.\n"));
            return;
        };
        let ps = self.snap().ps;
        if s.other_entity_num2 == ps.client_num {
            let mut msg = format!("You fragged {victim}");
            if self.cgs.gametype < GT_TEAM {
                msg.push_str(&format!(
                    "\n{} place with {}",
                    place_string(ps.persistant[PERS_RANK] + 1),
                    ps.persistant[PERS_SCORE]
                ));
            }
            self.center_print(&msg, 144, 16);
        }
        if s.other_entity_num == ps.client_num {
            self.cg.killer_name = killer.clone();
        }
        // Ferrovane's weapons (GAME.md) share these means of death
        let (verb, object) = match cause {
            MOD_GAUNTLET if fv => ("was riveted by", ""),
            MOD_MACHINEGUN if fv => ("was perforated by", "'s carbine"),
            MOD_SHOTGUN if fv => ("caught", "'s scatter"),
            MOD_GRENADE if fv => ("was cast in", "'s slag"),
            MOD_GRENADE_SPLASH if fv => ("was spattered by", "'s slag"),
            MOD_RAILGUN if fv => ("was skewered by", "'s lance"),
            MOD_LIGHTNING if fv => ("was welded by", ""),
            MOD_TELEFRAG if fv => ("was overwritten by", ""),
            MOD_GRAPPLE => ("was caught by", ""),
            MOD_GAUNTLET => ("was pummeled by", ""),
            MOD_MACHINEGUN => ("was machinegunned by", ""),
            MOD_SHOTGUN => ("was gunned down by", ""),
            MOD_GRENADE => ("ate", "'s grenade"),
            MOD_GRENADE_SPLASH => ("was shredded by", "'s shrapnel"),
            MOD_ROCKET => ("ate", "'s rocket"),
            MOD_ROCKET_SPLASH => ("almost dodged", "'s rocket"),
            MOD_PLASMA | MOD_PLASMA_SPLASH => ("was melted by", "'s plasmagun"),
            MOD_RAILGUN => ("was railed by", ""),
            MOD_LIGHTNING => ("was electrocuted by", ""),
            MOD_BFG | MOD_BFG_SPLASH => ("was blasted by", "'s BFG"),
            MOD_TELEFRAG => ("tried to invade", "'s personal space"),
            _ => ("was killed by", ""),
        };
        imp.print(&format!("{victim} {verb} {killer}{object}\n"));
    }
}
