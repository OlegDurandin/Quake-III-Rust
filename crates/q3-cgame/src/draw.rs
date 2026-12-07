//! Draw all of the graphical elements during active (after loading)
//! gameplay (port of `code/cgame/cg_draw.c`, retail: no `MISSIONPACK`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::tr_types::StereoFrame;

use crate::CgameImport;
use crate::local::*;

/// cg_draw.c's globals.
#[derive(Debug, Clone)]
pub struct DrawState {
    pub(crate) loading_item_icons: Vec<i32>,
    pub(crate) loading_client_icons: Vec<i32>,
    frame_samples: [i32; 128],
    snapshot_samples: [(i32, i32); 128],
    frame_count: usize,
    fps_times: [i32; 4],
    fps_frames: usize,
    previous_msec: Option<i32>,
    snapshot_count: usize,
    /// `drawTeamOverlayModificationCount`.
    pub draw_team_overlay_modification_count: i32,
    /// `sortedTeamPlayers`.
    pub sorted_team_players: [i32; TEAM_MAXOVERLAY_LEN],
    /// `numSortedTeamPlayers`.
    pub num_sorted_team_players: i32,
    /// `systemChat`.
    pub system_chat: String,
    /// `teamChat1`.
    pub team_chat1: String,
    /// `teamChat2`.
    pub team_chat2: String,
}

impl Default for DrawState {
    fn default() -> Self {
        DrawState {
            loading_item_icons: Vec::new(),
            loading_client_icons: Vec::new(),
            frame_samples: [0; 128],
            snapshot_samples: [(0, 0); 128],
            frame_count: 0,
            fps_times: [0; 4],
            fps_frames: 0,
            previous_msec: None,
            snapshot_count: 0,
            draw_team_overlay_modification_count: -1,
            sorted_team_players: [0; TEAM_MAXOVERLAY_LEN],
            num_sorted_team_players: 0,
            system_chat: String::new(),
            team_chat1: String::new(),
            team_chat2: String::new(),
        }
    }
}

impl Cg {
    /// `CG_Draw3DModel`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_3d_model(
        &self,
        imp: &mut dyn CgameImport,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        model: i32,
        skin: i32,
        origin: Vec3,
        angles: Vec3,
    ) -> Q3Result<()> {
        use q3_shared::tr_types::*;
        if self.cv.cg_draw_icons.integer == 0 || self.cv.cg_draw_3d_icons.integer == 0 || model == 0 {
            return Ok(());
        }
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        self.adjust_from_640(&mut x, &mut y, &mut w, &mut h);
        if w < 1. || h < 1. {
            return Ok(());
        }
        let rd = RefDef {
            x: x as i32,
            y: y as i32,
            width: w as i32,
            height: h as i32,
            fov_x: 30.,
            fov_y: 30.,
            viewaxis: q3_shared::math::AXIS_DEFAULT,
            rdflags: RDF_NOWORLDMODEL,
            time: self.cg.time,
            ..Default::default()
        };
        imp.r_clear_scene();
        imp.r_add_ref_entity_to_scene(&RefEntity {
            axis: q3_shared::math::angles_to_axis(angles),
            origin,
            h_model: model,
            custom_skin: skin,
            renderfx: RF_NOSHADOW,
            ..Default::default()
        })?;
        imp.r_render_scene(&rd)
    }

    /// `CG_DrawHead`: used for both the status bar and the scoreboard.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_head(
        &mut self,
        imp: &mut dyn CgameImport,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        client_num: i32,
        head_angles: Vec3,
    ) -> Q3Result<()> {
        let Some(ci) = self.cgs.clientinfo.get(client_num as usize) else {
            return Ok(());
        };
        if self.cv.cg_draw_3d_icons.integer != 0 && ci.head_model != 0 {
            let (min, max) = imp.r_model_bounds(ci.head_model);
            let origin = Vec3([
                0.7 * (max[2] - min[2]) / 0.268,
                0.5 * (min[1] + max[1]),
                -0.5 * (min[2] + max[2]),
            ]) + ci.head_offset;
            self.draw_3d_model(imp, x, y, w, h, ci.head_model, ci.head_skin, origin, head_angles)?;
        } else if self.cv.cg_draw_icons.integer != 0 && ci.model_icon != 0 {
            self.draw_pic(imp, x, y, w, h, ci.model_icon);
        }
        Ok(())
    }

    /// `CG_DrawFlagModel`: used for both the status bar and the scoreboard.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_flag_model(
        &mut self,
        imp: &mut dyn CgameImport,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        team: i32,
        force_2d: bool,
    ) -> Q3Result<()> {
        let (model, power) = match team {
            q3_bg::TEAM_RED => (self.cgs.media.red_flag_model, q3_bg::PW_REDFLAG),
            q3_bg::TEAM_BLUE => (self.cgs.media.blue_flag_model, q3_bg::PW_BLUEFLAG),
            q3_bg::TEAM_FREE => (self.cgs.media.neutral_flag_model, q3_bg::PW_NEUTRALFLAG),
            _ => return Ok(()),
        };
        if !force_2d && self.cv.cg_draw_3d_icons.integer != 0 {
            let (min, max) = imp.r_model_bounds(model);
            let origin = Vec3([
                (max[2] - min[2]) * 0.5 / 0.268,
                (min[1] + max[1]) * 0.5,
                -(min[2] + max[2]) * 0.5,
            ]);
            self.draw_3d_model(
                imp,
                x,
                y,
                w,
                h,
                model,
                0,
                origin,
                Vec3([0., 60. * (self.cg.time as f32 / 2000.).sin(), 0.]),
            )?;
        } else if self.cv.cg_draw_icons.integer != 0
            && let Some(item) = q3_bg::bg_find_item_for_powerup(power)
        {
            let i = q3_bg::items::item_index(item);
            self.register_item_visuals(imp, i)?;
            self.draw_pic(imp, x, y, w, h, self.cg_items[i].icon);
        }
        Ok(())
    }

    /// `CG_DrawTeamBackground`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_team_background(
        &self,
        imp: &mut dyn CgameImport,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        alpha: f32,
        team: i32,
    ) {
        let color = match team {
            q3_bg::TEAM_RED => [1., 0., 0., alpha],
            q3_bg::TEAM_BLUE => [0., 0., 1., alpha],
            _ => return,
        };
        imp.r_set_color(Some(color));
        self.draw_pic(
            imp,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            self.cgs.media.team_status_bar,
        );
        imp.r_set_color(None);
    }

    /// `CG_AddLagometerFrameInfo`: adds the current interpolate /
    /// extrapolate bar for this frame.
    pub fn add_lagometer_frame_info(&mut self) {
        let i = self.draw.frame_count % 128;
        self.draw.frame_samples[i] = self.cg.time - self.cg.latest_snapshot_time;
        self.draw.frame_count = self.draw.frame_count.wrapping_add(1);
    }

    /// `CG_AddLagometerSnapshotInfo`: each time a snapshot is received,
    /// log its ping time and the number of snapshots that were dropped
    /// before it. `snap` is `(ping, snapFlags)`, `None` for a dropped
    /// snapshot (C passes NULL).
    pub fn add_lagometer_snapshot_info(&mut self, snap: Option<(i32, i32)>) {
        let i = self.draw.snapshot_count % 128;
        self.draw.snapshot_samples[i] = snap.unwrap_or((-1, 0));
        self.draw.snapshot_count = self.draw.snapshot_count.wrapping_add(1);
    }

    /// `CG_CenterPrint`: called for important messages that should stay in
    /// the center of the screen for a few moments.
    pub fn center_print(&mut self, s: &str, y: i32, char_width: i32) {
        self.cg.center_print = s.to_owned();
        self.cg.center_print_lines = s.split('\n').count() as i32;
        self.cg.center_print_char_width = char_width;
        self.cg.center_print_y = y;
        self.cg.center_print_time = self.cg.time;
    }

    /// `CG_DrawActive`: perform all drawing needed to completely fill the
    /// screen.
    pub fn draw_active(&mut self, imp: &mut dyn CgameImport, stereo_view: StereoFrame) -> Q3Result<()> {
        self.tile_clear(imp);
        let mut rd = self.cg.refdef;
        let sep = match stereo_view {
            StereoFrame::Center => 0.,
            StereoFrame::Left => -0.5,
            StereoFrame::Right => 0.5,
        };
        rd.vieworg -= rd.viewaxis[1] * (sep * self.cv.cg_stereo_separation.value);
        imp.r_render_scene(&rd)?;
        if self.cg.level_shot || self.cv.cg_draw_2d.integer == 0 {
            return Ok(());
        }
        let ps = self.cg.predicted_player_state;
        if ps.pm_flags & q3_bg::PMF_SCOREBOARD != 0 && ps.persistant[q3_bg::PERS_TEAM] == q3_bg::TEAM_SPECTATOR {
            return self.draw_old_tourney_scoreboard(imp);
        }
        let scores = self.draw_old_scoreboard(imp)?;
        if !scores {
            if ps.pm_flags & q3_bg::PMF_FOLLOW != 0
                && let Some(ci) = self.cgs.clientinfo.get(ps.client_num as usize)
            {
                self.draw_big_string(imp, 320 - 8 * 9, 24, "following", 1.);
                self.draw_big_string(imp, 320 - 8 * crate::drawtools::draw_strlen(&ci.name), 40, &ci.name, 1.);
            }
            let cross_target = self.trace(
                imp,
                self.cg.refdef.vieworg,
                Vec3::ZERO,
                Vec3::ZERO,
                self.cg.refdef.vieworg + self.cg.refdef.viewaxis[0] * 131072.,
                ps.client_num,
                q3_shared::surfaceflags::MASK_SHOT,
            )?;
            if let Some(ci) = self
                .cgs
                .clientinfo
                .get(cross_target.entity_num as usize)
                .filter(|c| c.info_valid)
                && ci.powerups & (1 << q3_bg::PW_INVIS) == 0
                && imp.cm_point_contents(cross_target.endpos, 0)? & q3_shared::surfaceflags::CONTENTS_FOG == 0
            {
                self.cg.crosshair_client_num = cross_target.entity_num;
                self.cg.crosshair_client_time = self.cg.time;
            }
            if self.cv.cg_draw_crosshair_names.integer != 0
                && let Some(color) = self.fade_color(self.cg.crosshair_client_time, 1000)
                && let Some(ci) = self.cgs.clientinfo.get(self.cg.crosshair_client_num as usize)
            {
                self.draw_big_string(
                    imp,
                    320 - 8 * crate::drawtools::draw_strlen(&ci.name),
                    170,
                    &ci.name,
                    color[3] * 0.5,
                );
            }
            let cross = self.cv.cg_draw_crosshair.integer;
            if cross > 0
                && !self.cg.rendering_third_person
                && ps.persistant[q3_bg::PERS_TEAM] != q3_bg::TEAM_SPECTATOR
                && ps.stats[q3_bg::STAT_HEALTH] > 0
            {
                let size = self.cv.cg_crosshair_size.value;
                let shader = self.cgs.media.crosshair_shader[cross as usize % NUM_CROSSHAIRS];
                if self.cv.cg_crosshair_health.integer != 0 {
                    imp.r_set_color(Some(self.color_for_health()));
                }
                self.draw_pic(
                    imp,
                    320. + self.cv.cg_crosshair_x.value - size * 0.5,
                    240. + self.cv.cg_crosshair_y.value - size * 0.5,
                    size,
                    size,
                    shader,
                );
                imp.r_set_color(None);
            }
            if ps.persistant[q3_bg::PERS_TEAM] == q3_bg::TEAM_SPECTATOR {
                self.draw_big_string(imp, 248, 440, "SPECTATOR", 1.);
            } else {
                self.draw_status(imp)?;
            }
            if let Some(color) =
                self.fade_color(self.cg.center_print_time, (self.cv.cg_centertime.value * 1000.) as i32)
            {
                let width = self.cg.center_print_char_width;
                let height = width * 3 / 2;
                let mut y = self.cg.center_print_y - self.cg.center_print_lines * 8;
                for line in self.cg.center_print.split('\n') {
                    let end = line.char_indices().nth(50).map_or(line.len(), |(i, _)| i);
                    let line = &line[..end];
                    let x = (640 - width * crate::drawtools::draw_strlen(line)) / 2;
                    self.draw_string_ext(imp, x, y, line, &color, false, true, width, height, 0);
                    y += height;
                }
            }
        }
        if !scores && self.cv.cg_draw_rewards.integer != 0 {
            if self.fade_color(self.cg.reward_time, REWARD_TIME).is_none() && self.cg.reward_stack > 0 {
                self.cg.reward_shader.rotate_left(1);
                self.cg.reward_count.rotate_left(1);
                self.cg.reward_sound.rotate_left(1);
                self.cg.reward_stack -= 1;
                self.cg.reward_time = self.cg.time;
                imp.s_start_local_sound(self.cg.reward_sound[0], CHAN_ANNOUNCER)?;
            }
            if let Some(color) = self.fade_color(self.cg.reward_time, REWARD_TIME) {
                let count = self.cg.reward_count[0];
                let n = if count >= 10 { 1 } else { count };
                imp.r_set_color(Some(color));
                for j in 0..n {
                    self.draw_pic(
                        imp,
                        (320 - 24 * n + j * 48) as f32,
                        56.,
                        44.,
                        44.,
                        self.cg.reward_shader[0],
                    );
                }
                imp.r_set_color(None);
                if count >= 10 {
                    self.draw_small_string(imp, 312, 104, &count.to_string(), color[3]);
                }
            }
        }
        self.draw_match_info(imp)?;
        if !scores && !self.cg.show_scores && self.cg.predicted_player_state.pm_type != q3_bg::PM_INTERMISSION {
            self.draw_weapon_select(imp)?;
        }
        Ok(())
    }
}

impl Cg {
    fn draw_team_overlay(&self, imp: &mut dyn CgameImport, team: i32) -> Q3Result<i32> {
        use crate::drawtools::{draw_strlen, get_color_for_health};
        use q3_bg::*;
        let mode = self.cv.cg_draw_team_overlay.integer;
        if !(1..=3).contains(&mode) || !matches!(team, TEAM_RED | TEAM_BLUE) {
            return Ok(0);
        }
        let indices = &self.draw.sorted_team_players[..self.draw.num_sorted_team_players.clamp(0, 8) as usize];
        let players = indices
            .iter()
            .filter_map(|&i| self.cgs.clientinfo.get(i as usize))
            .filter(|ci| ci.info_valid && ci.team == team);
        let count = players.clone().count() as i32;
        if count == 0 {
            return Ok(0);
        }
        let names = players
            .clone()
            .map(|ci| draw_strlen(&ci.name))
            .max()
            .unwrap_or(0)
            .min(12);
        let locations = (1..q3_shared::MAX_LOCATIONS)
            .map(|i| draw_strlen(self.config_string(CS_LOCATIONS + i)))
            .max()
            .unwrap_or(0)
            .min(16);
        let w = (names + locations + 11) * 8;
        let x = if mode == 3 { 0 } else { 640 - w };
        let h = count * 8;
        let mut y = if mode == 1 { 0 } else { 480 - ICON_SIZE - h };
        let tint = if team == TEAM_RED {
            [1., 0., 0., 0.33]
        } else {
            [0., 0., 1., 0.33]
        };
        imp.r_set_color(Some(tint));
        self.draw_pic(
            imp,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            self.cgs.media.team_status_bar,
        );
        imp.r_set_color(None);
        for ci in players {
            self.draw_string_ext(imp, x + 8, y, &ci.name, &[1.; 4], false, false, 8, 8, 12);
            if locations > 0 {
                let location = if (0..q3_shared::MAX_LOCATIONS as i32).contains(&ci.location) {
                    self.config_string(CS_LOCATIONS + ci.location as usize)
                } else {
                    ""
                };
                self.draw_string_ext(
                    imp,
                    x + 16 + names * 8,
                    y,
                    if location.is_empty() { "unknown" } else { location },
                    &[1.; 4],
                    false,
                    false,
                    8,
                    8,
                    16,
                );
            }
            let xx = x + 24 + (names + locations) * 8;
            self.draw_string_ext(
                imp,
                xx,
                y,
                &format!("{:3} {:3}", ci.health, ci.armor),
                &get_color_for_health(ci.health, ci.armor),
                false,
                false,
                8,
                8,
                0,
            );
            let weapon = self
                .cg_weapons
                .get(ci.cur_weapon as usize)
                .map(|w| w.weapon_icon)
                .filter(|&w| w != 0)
                .unwrap_or(self.cgs.media.defer_shader);
            self.draw_pic(imp, (xx + 24) as f32, y as f32, 8., 8., weapon);
            let mut px = if mode == 3 { x + w - 8 } else { x };
            for power in 0..PW_NUM_POWERUPS {
                if ci.powerups & (1 << power) != 0
                    && let Some(icon) = bg_find_item_for_powerup(power).and_then(|i| i.icon)
                {
                    let shader = imp.r_register_shader(icon)?;
                    self.draw_pic(imp, px as f32, y as f32, 8., 8., shader);
                    px += if mode == 3 { 8 } else { -8 };
                }
            }
            y += 8;
        }
        Ok(h)
    }

    fn draw_powerups(&mut self, imp: &mut dyn CgameImport, mut y: i32) -> Q3Result<()> {
        let ps = self.snap().ps;
        if ps.stats[q3_bg::STAT_HEALTH] <= 0 {
            return Ok(());
        }
        let mut timers: Vec<_> = ps
            .powerups
            .iter()
            .enumerate()
            .filter_map(|(i, &t)| {
                let left = t.saturating_sub(self.cg.time);
                (t != 0 && (0..=999000).contains(&left)).then_some((left, i))
            })
            .collect();
        timers.sort_by_key(|&(t, i)| (t, std::cmp::Reverse(i)));
        for (left, i) in timers {
            let Some(icon) = q3_bg::bg_find_item_for_powerup(i as i32).and_then(|it| it.icon) else {
                continue;
            };
            y -= ICON_SIZE;
            let digits = (left / 1000).min(99).to_string();
            imp.r_set_color(Some([1., 0.2, 0.2, 1.]));
            let mut x = 640 - ICON_SIZE - CHAR_WIDTH * digits.len() as i32 + 2;
            for digit in digits.bytes() {
                self.draw_pic(
                    imp,
                    x as f32,
                    y as f32,
                    CHAR_WIDTH as f32,
                    CHAR_HEIGHT as f32,
                    self.cgs.media.number_shaders[(digit - b'0') as usize],
                );
                x += CHAR_WIDTH;
            }
            let tint = (left < POWERUP_BLINKS * POWERUP_BLINK_TIME)
                .then_some([(left % POWERUP_BLINK_TIME) as f32 / POWERUP_BLINK_TIME as f32; 4]);
            imp.r_set_color(tint);
            let age = (self.cg.time - self.cg.powerup_time).max(0);
            let scale = if self.cg.powerup_active == i as i32 && age < PULSE_TIME {
                1. + (PULSE_SCALE - 1.) * (1. - age as f32 / PULSE_TIME as f32)
            } else {
                1.
            };
            let size = ICON_SIZE as f32 * scale;
            let shader = imp.r_register_shader(icon)?;
            self.draw_pic(
                imp,
                640. - size,
                y as f32 + (ICON_SIZE as f32 - size) * 0.5,
                size,
                size,
                shader,
            );
        }
        imp.r_set_color(None);
        Ok(())
    }

    fn draw_match_info(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_bg::*;
        let ps = self.cg.predicted_player_state;
        let mut upper_y = 0;
        let mut right_y = 480 - ICON_SIZE;
        let mut left_y = 480 - ICON_SIZE;
        if self.cgs.gametype >= GT_TEAM {
            let height = self.draw_team_overlay(imp, ps.persistant[PERS_TEAM])?;
            match self.cv.cg_draw_team_overlay.integer {
                1 => upper_y = height,
                2 => right_y -= height,
                3 => left_y -= height,
                _ => {}
            }
        }
        let score_y = right_y - BIGCHAR_HEIGHT - 8;
        let mut x = 640;
        if self.cgs.gametype >= GT_TEAM {
            for (score, team, status, icons, color) in [
                (
                    self.cgs.scores2,
                    TEAM_BLUE,
                    self.cgs.blueflag,
                    self.cgs.media.blue_flag_shader,
                    [0., 0., 1., 0.33],
                ),
                (
                    self.cgs.scores1,
                    TEAM_RED,
                    self.cgs.redflag,
                    self.cgs.media.red_flag_shader,
                    [1., 0., 0., 0.33],
                ),
            ] {
                let text = format!("{score:2}");
                let width = 8 + 16 * text.len() as i32;
                x -= width;
                self.fill_rect(imp, x as f32, (score_y - 4) as f32, width as f32, 24., &color);
                if team == ps.persistant[PERS_TEAM] {
                    self.draw_pic(
                        imp,
                        x as f32,
                        (score_y - 4) as f32,
                        width as f32,
                        24.,
                        self.cgs.media.select_shader,
                    );
                }
                self.draw_big_string(imp, x + 4, score_y, &text, 1.);
                if self.cgs.gametype == GT_CTF
                    && let Some(&h) = icons.get(status as usize)
                {
                    self.draw_pic(imp, x as f32, (score_y - 28) as f32, width as f32, 24., h);
                }
            }
        }
        if self.cgs.gametype < GT_TEAM {
            let personal = ps.persistant[PERS_SCORE];
            let first = self.cgs.scores1;
            let second = if personal != first { personal } else { self.cgs.scores2 };

            for (score, selected, highlight) in [
                (second, personal != first, [1., 0., 0., 0.33]),
                (first, personal == first, [0., 0., 1., 0.33]),
            ] {
                if score == SCORE_NOT_PRESENT {
                    continue;
                }
                let text = format!("{score:2}");
                let width = 8 + 16 * text.len() as i32;
                x -= width;
                let ours = selected && ps.persistant[PERS_TEAM] != TEAM_SPECTATOR;
                let color = if ours { highlight } else { [0.5, 0.5, 0.5, 0.33] };
                self.fill_rect(imp, x as f32, (score_y - 4) as f32, width as f32, 24., &color);
                if ours {
                    self.draw_pic(
                        imp,
                        x as f32,
                        (score_y - 4) as f32,
                        width as f32,
                        24.,
                        self.cgs.media.select_shader,
                    );
                }
                self.draw_big_string(imp, x + 4, score_y, &text, 1.);
            }
        }
        let limit = if self.cgs.gametype >= GT_CTF {
            self.cgs.capturelimit
        } else {
            self.cgs.fraglimit
        };
        if limit != 0 {
            let text = format!("{limit:2}");
            self.draw_big_string(imp, x - 4 - 16 * text.len() as i32, score_y, &text, 1.);
        }
        let flags_shown = self.cgs.gametype == GT_CTF && (self.cgs.redflag >= 0 || self.cgs.blueflag >= 0);
        self.draw_powerups(imp, score_y - 8 - if flags_shown { 24 } else { 0 })?;
        if ps.stats[STAT_HEALTH] > 0
            && self.cg.item_pickup > 0
            && let Some(color) = self.fade_color(self.cg.item_pickup_time, 3000)
            && let Some(item) = BG_ITEMLIST.get(self.cg.item_pickup as usize)
        {
            let i = self.cg.item_pickup as usize;
            self.register_item_visuals(imp, i)?;
            let y = left_y - ICON_SIZE;
            imp.r_set_color(Some(color));
            self.draw_pic(imp, 8., y as f32, 48., 48., self.cg_items[i].icon);
            self.draw_big_string(imp, 64, y + 16, item.pickup_name.unwrap_or(""), color[0]);
            imp.r_set_color(None);
        }
        let height = self.cv.cg_team_chat_height.integer.clamp(0, TEAMCHAT_HEIGHT as i32);
        let end = self.cgs.team_chat_pos;
        let first = &mut self.cgs.team_last_chat_pos;
        *first = (*first).max(end - height);
        if *first < end
            && self.cg.time - self.cgs.team_chat_msg_times[*first as usize % TEAMCHAT_HEIGHT]
                > self.cv.cg_team_chat_time.integer
        {
            *first += 1;
        }
        let first = *first;
        if first < end {
            let h = (end - first) * TINYCHAR_HEIGHT;
            let color = match ps.persistant[PERS_TEAM] {
                TEAM_RED => [1., 0., 0., 0.33],
                TEAM_BLUE => [0., 0., 1., 0.33],
                _ => [0., 1., 0., 0.33],
            };
            imp.r_set_color(Some(color));
            self.draw_pic(
                imp,
                0.,
                (420 - h) as f32,
                640.,
                h as f32,
                self.cgs.media.team_status_bar,
            );
            imp.r_set_color(None);
            for n in first..end {
                self.draw_string_ext(
                    imp,
                    8,
                    420 - (end - n) * TINYCHAR_HEIGHT,
                    &self.cgs.team_chat_msgs[n as usize % TEAMCHAT_HEIGHT],
                    &[1.; 4],
                    false,
                    false,
                    TINYCHAR_WIDTH,
                    TINYCHAR_HEIGHT,
                    0,
                );
            }
        }
        let team = ps.persistant[PERS_TEAM] - TEAM_RED;
        let mut votes = vec![(
            self.cgs.vote_time,
            &self.cgs.vote_string,
            self.cgs.vote_yes,
            self.cgs.vote_no,
        )];
        if (0..2).contains(&team) {
            let t = team as usize;
            votes.push((
                self.cgs.team_vote_time[t],
                &self.cgs.team_vote_string[t],
                self.cgs.team_vote_yes[t],
                self.cgs.team_vote_no[t],
            ));
        }
        for (i, (start, title, yes, no)) in votes.into_iter().enumerate().filter(|(_, v)| v.0 != 0) {
            self.draw_small_string(
                imp,
                8,
                52 + i as i32 * 16,
                &format!(
                    "Vote ({}): {}   yes: {}  no: {}",
                    (30 - (self.cg.time - start) / 1000).max(0),
                    title,
                    yes,
                    no
                ),
                1.,
            );
        }
        if self.cg.warmup != 0 {
            let text = if self.cg.warmup < 0 {
                "Waiting for players".to_owned()
            } else {
                let count = (self.cg.warmup - self.cg.time) / 1000;
                if self.cg.warmup_count != count {
                    self.cg.warmup_count = count;
                    let m = &self.cgs.media;
                    if let Some(sound) = [m.count1_sound, m.count2_sound, m.count3_sound].get(count as usize) {
                        imp.s_start_local_sound(*sound, CHAN_ANNOUNCER)?;
                    }
                }
                format!("Starts in {}", (count + 1).max(0))
            };
            self.ui_draw_proportional_string(imp, 320, 94, &text, UI_CENTER | UI_SMALLFONT, &[1.; 4]);
        }
        if self.cv.cg_draw_snapshot.integer != 0 {
            let text = format!(
                "time:{} snap:{} cmd:{}",
                self.snap().server_time,
                self.cg.latest_snapshot_num,
                self.cgs.server_command_sequence
            );
            self.draw_big_string(imp, 635 - 16 * crate::drawtools::draw_strlen(&text), upper_y, &text, 1.);
            upper_y += 20;
        }
        if self.cv.cg_draw_fps.integer != 0 {
            let now = imp.milliseconds();
            if let Some(last) = self.draw.previous_msec.replace(now) {
                self.draw.fps_times[self.draw.fps_frames % 4] = now.saturating_sub(last);
                self.draw.fps_frames += 1;
                if self.draw.fps_frames >= 4 {
                    let text = format!("{}fps", 4000 / self.draw.fps_times.iter().sum::<i32>().max(1));
                    self.draw_big_string(imp, 635 - 16 * crate::drawtools::draw_strlen(&text), upper_y, &text, 1.);
                    upper_y += 20;
                }
            }
        }
        if self.cv.cg_draw_timer.integer != 0 {
            let seconds = ((self.cg.time - self.cgs.level_start_time) / 1000).max(0);
            let text = format!("{}:{:02}", seconds / 60, seconds % 60);
            self.draw_big_string(imp, 635 - 16 * crate::drawtools::draw_strlen(&text), upper_y, &text, 1.);
            upper_y += 20;
        }
        let attacker = self.last_attacker_num();
        if self.cv.cg_draw_attacker.integer != 0
            && self.cg.attacker_time != 0
            && self.cg.time - self.cg.attacker_time < ATTACKER_HEAD_TIME
            && ps.stats[STAT_HEALTH] > 0
            && attacker != ps.client_num
            && let Some(ci) = self.cgs.clientinfo.get(attacker as usize).filter(|ci| ci.info_valid)
        {
            let name = ci.name.clone();
            self.draw_head(imp, 580., upper_y as f32, 60., 60., attacker, Vec3([0., 180., 0.]))?;
            self.draw_big_string(
                imp,
                640 - 16 * crate::drawtools::draw_strlen(&name),
                upper_y + 60,
                &name,
                0.5,
            );
        }
        if self.cv.cg_lagometer.integer != 0 && !self.cgs.local_server {
            self.draw_pic(imp, 592., 432., 48., 48., self.cgs.media.lagometer_shader);
            let pixels = (48. * self.cgs.screen_x_scale).round().max(1.) as usize;
            let pixel = 1. / self.cgs.screen_x_scale.max(0.01);
            for i in 0..pixels.min(self.draw.frame_count) {
                let v = self.draw.frame_samples[(self.draw.frame_count - 1 - i) % 128];
                let h = (v.unsigned_abs() as f32 * 16. / 300.).min(16.);
                let (y, col) = if v > 0 {
                    (448. - h, [1., 1., 0., 1.])
                } else {
                    (448., [0., 0., 1., 1.])
                };
                self.fill_rect(imp, 640. - i as f32 * pixel, y, pixel, h, &col);
            }
            for i in 0..pixels.min(self.draw.snapshot_count) {
                let (v, flags) = self.draw.snapshot_samples[(self.draw.snapshot_count - 1 - i) % 128];
                let (h, col) = if v < 0 {
                    (24., [1., 0., 0., 1.])
                } else {
                    (
                        (v as f32 * 24. / 900.).min(24.),
                        if flags & q3_common::protocol::SNAPFLAG_RATE_DELAYED != 0 {
                            [1., 1., 0., 1.]
                        } else {
                            [0., 1., 0., 1.]
                        },
                    )
                };
                self.fill_rect(imp, 640. - i as f32 * pixel, 480. - h, pixel, h, &col);
            }
        }
        Ok(())
    }
}

impl Cg {
    fn field(&self, imp: &mut dyn CgameImport, x: i32, y: i32, value: i32, color: [f32; 4]) {
        let text = value.clamp(-99, 999).to_string();
        let mut x = x + 2 + CHAR_WIDTH * (3 - text.len() as i32);
        imp.r_set_color(Some(color));
        for b in text.bytes() {
            let i = if b == b'-' { 10 } else { (b - b'0') as usize };
            self.draw_pic(
                imp,
                x as f32,
                y as f32,
                CHAR_WIDTH as f32,
                CHAR_HEIGHT as f32,
                self.cgs.media.number_shaders[i],
            );
            x += CHAR_WIDTH;
        }
        imp.r_set_color(None);
    }
    fn draw_status_head(&mut self, imp: &mut dyn CgameImport, client: i32) -> Q3Result<()> {
        let age = self.cg.time as f32 - self.cg.damage_time;
        let hurt = self.cg.damage_time != 0. && age < DAMAGE_TIME as f32;
        let base = ICON_SIZE as f32 * 1.25;
        let mut size = base;
        let mut x = (185 + CHAR_WIDTH * 3 + TEXT_ICON_SPACE) as f32;
        if hurt {
            size *= 1.5 - 0.5 * age / DAMAGE_TIME as f32;
            x -= (size - base) * 0.5 * (1. + self.cg.damage_x);
            self.cg.head_start_yaw = 180. + 45. * self.cg.damage_x;
            self.cg.head_end_yaw = 180. + 20. * (self.crandom() * std::f32::consts::PI).cos();
            self.cg.head_end_pitch = 5. * (self.crandom() * std::f32::consts::PI).cos();
            self.cg.head_start_time = self.cg.time;
            self.cg.head_end_time = self.cg.time + 100 + (self.random() * 2000.) as i32;
        } else if self.cg.time >= self.cg.head_end_time {
            self.cg.head_start_yaw = self.cg.head_end_yaw;
            self.cg.head_start_pitch = self.cg.head_end_pitch;
            self.cg.head_start_time = self.cg.head_end_time;
            self.cg.head_end_time = self.cg.time + 100 + (self.random() * 2000.) as i32;
            self.cg.head_end_yaw = 180. + 20. * (self.crandom() * std::f32::consts::PI).cos();
            self.cg.head_end_pitch = 5. * (self.crandom() * std::f32::consts::PI).cos();
        }
        let start = self.cg.head_start_time.min(self.cg.time);
        let t = (self.cg.time - start) as f32 / (self.cg.head_end_time - start).max(1) as f32;
        let f = t * t * (3. - 2. * t);
        let angles = Vec3([
            self.cg.head_start_pitch + (self.cg.head_end_pitch - self.cg.head_start_pitch) * f,
            self.cg.head_start_yaw + (self.cg.head_end_yaw - self.cg.head_start_yaw) * f,
            0.,
        ]);
        self.draw_head(imp, x, 480. - size, size, size, client, angles)
    }

    fn draw_status(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_bg::*;
        let ps = self.snap().ps;
        if self.cv.cg_draw_status.integer == 0 {
            return Ok(());
        }
        let health = ps.stats[STAT_HEALTH];
        let armor = ps.stats[STAT_ARMOR];
        let team = ps.persistant[PERS_TEAM];
        self.draw_team_background(imp, 0, 420, 640, 60, 0.33, team);
        self.register_weapon(imp, ps.weapon)?;
        let w = self.cg_weapons.get(ps.weapon as usize).copied().unwrap_or_default();
        let orange = [1., 0.69, 0., 1.];
        let red = [1., 0.2, 0.2, 1.];
        if ps.weapon > 0
            && let Some(&ammo) = ps.ammo.get(ps.weapon as usize).filter(|&&a| a >= 0)
        {
            self.field(
                imp,
                0,
                432,
                ammo,
                if ps.weaponstate == WEAPON_FIRING && ps.weapon_time > 100 {
                    [0.5, 0.5, 0.5, 1.]
                } else {
                    orange
                },
            );
            if self.cv.cg_draw_3d_icons.integer != 0 {
                self.draw_3d_model(
                    imp,
                    100.,
                    432.,
                    48.,
                    48.,
                    w.ammo_model,
                    0,
                    Vec3([70., 0., 0.]),
                    Vec3([0., 90. + 20. * (self.cg.time as f32 / 1000.).sin(), 0.]),
                )?;
            } else if self.cv.cg_draw_icons.integer != 0 {
                self.draw_pic(imp, 100., 432., 48., 48., w.ammo_icon);
            }
        }
        self.field(
            imp,
            185,
            432,
            health,
            if health > 100 {
                [1.; 4]
            } else if health <= 0 || health <= 25 && self.cg.time & 256 != 0 {
                red
            } else {
                orange
            },
        );
        self.draw_status_head(imp, ps.client_num)?;
        for (flag, team) in [
            (PW_REDFLAG, TEAM_RED),
            (PW_BLUEFLAG, TEAM_BLUE),
            (PW_NEUTRALFLAG, TEAM_FREE),
        ] {
            if ps.powerups[flag as usize] != 0 {
                self.draw_flag_model(imp, 345., 432., 48., 48., team, false)?;
                break;
            }
        }
        if armor > 0 {
            self.field(imp, 370, 432, armor, orange);
            if self.cv.cg_draw_3d_icons.integer != 0 {
                self.draw_3d_model(
                    imp,
                    470.,
                    432.,
                    48.,
                    48.,
                    self.cgs.media.armor_model,
                    0,
                    Vec3([90., 0., -10.]),
                    Vec3([0., (self.cg.time & 2047) as f32 * 360. / 2048., 0.]),
                )?;
            } else if self.cv.cg_draw_icons.integer != 0 {
                self.draw_pic(imp, 470., 432., 48., 48., self.cgs.media.armor_icon);
            }
        }
        if ps.stats[STAT_HOLDABLE_ITEM] > 0 {
            let i = ps.stats[STAT_HOLDABLE_ITEM] as usize;
            if i < BG_NUM_ITEMS {
                self.register_item_visuals(imp, i)?;
                self.draw_pic(imp, 592., 216., 48., 48., self.cg_items[i].icon);
            }
        }
        if self.cv.cg_draw_ammo_warning.integer != 0 && self.cg.low_ammo_warning != 0 {
            let msg = if self.cg.low_ammo_warning == 2 {
                "OUT OF AMMO"
            } else {
                "LOW AMMO WARNING"
            };
            self.draw_big_string(imp, 320 - 8 * msg.len() as i32, 64, msg, 1.);
        }
        Ok(())
    }
}
