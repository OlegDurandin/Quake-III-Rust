//! Draw the scoreboard on top of the game screen (port of
//! `code/cgame/cg_scoreboard.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_DrawOldScoreboard`: draw the normal in-game scoreboard; false
    /// if nothing was drawn.
    pub fn draw_old_scoreboard(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
        use q3_bg::*;
        let ps = self.snap().ps;
        let mode = self.cg.predicted_player_state.pm_type;
        if self.cv.cg_paused.integer != 0
            || self.cgs.gametype == GT_SINGLE_PLAYER && mode == PM_INTERMISSION
        {
            self.cg.deferred_player_loading = 0;
            return Ok(false);
        }
        if self.cg.warmup != 0 && !self.cg.show_scores {
            return Ok(false);
        }
        let fade = if self.cg.show_scores || matches!(mode, PM_INTERMISSION | PM_DEAD) {
            1.
        } else if let Some(color) = self.fade_color(self.cg.score_fade_time, FADE_TIME) {
            color[0]
        } else {
            self.cg.deferred_player_loading = 0;
            self.cg.killer_name.clear();
            return Ok(false);
        };
        if !self.cg.killer_name.is_empty() {
            let msg = format!("Fragged by {}", self.cg.killer_name);
            self.draw_big_string(
                imp,
                320 - 8 * crate::drawtools::draw_strlen(&msg),
                40,
                &msg,
                fade,
            );
        }
        let [red, blue] = self.cg.team_scores;
        let team = self.cgs.gametype >= GT_TEAM;
        let title = if team {
            match red.cmp(&blue) {
                std::cmp::Ordering::Equal => format!("Teams are tied at {red}"),
                std::cmp::Ordering::Greater => format!("Red leads {red} to {blue}"),
                std::cmp::Ordering::Less => format!("Blue leads {blue} to {red}"),
            }
        } else if ps.persistant[PERS_TEAM] != TEAM_SPECTATOR {
            format!(
                "{} place with {}",
                crate::event::place_string(ps.persistant[PERS_RANK] + 1),
                ps.persistant[PERS_SCORE]
            )
        } else {
            String::new()
        };
        self.draw_big_string(
            imp,
            320 - 8 * crate::drawtools::draw_strlen(&title),
            60,
            &title,
            fade,
        );
        let m = &self.cgs.media;
        for (x, h) in [
            (176., m.scoreboard_score),
            (264., m.scoreboard_ping),
            (344., m.scoreboard_time),
            (416., m.scoreboard_name),
        ] {
            self.draw_pic(imp, x, 86., 64., 32., h);
        }
        let large = self.cg.num_scores <= 7;
        let line = if large { 40 } else { 16 };
        let mut remaining = if large { 7 } else { 17 };
        let mut y = 118 + if team { line / 2 } else { 0 };
        let groups = if !team {
            vec![TEAM_FREE, TEAM_SPECTATOR]
        } else if red >= blue {
            vec![TEAM_RED, TEAM_BLUE, TEAM_SPECTATOR]
        } else {
            vec![TEAM_BLUE, TEAM_RED, TEAM_SPECTATOR]
        };
        let scores = &self.cg.scores[..self.cg.num_scores as usize];
        let local = scores.iter().find(|s| s.client == ps.client_num).copied();
        let mut drew_local = false;
        for group in groups {
            let (n, local) = self.team_scoreboard(imp, y, group, fade, remaining, line)?;
            drew_local |= local;
            if matches!(group, TEAM_RED | TEAM_BLUE) {
                self.draw_team_background(
                    imp,
                    0,
                    y - if large { 16 } else { 8 },
                    640,
                    n * line + 16,
                    0.33,
                    group,
                );
            }
            y += n * line + 16;
            remaining -= n;
        }
        if !drew_local && let Some(s) = local {
            self.draw_client_score(imp, y, s, large, fade)?;
        }
        self.cg.deferred_player_loading += 1;
        if self.cg.deferred_player_loading > 10 {
            self.load_deferred_players(imp)?;
        }
        Ok(true)
    }

    /// `CG_TeamScoreboard`.
    fn team_scoreboard(
        &mut self,
        imp: &mut dyn CgameImport,
        y: i32,
        team: i32,
        fade: f32,
        limit: i32,
        height: i32,
    ) -> Q3Result<(i32, bool)> {
        let mut count = 0;
        let mut local = false;
        for i in 0..self.cg.num_scores as usize {
            if count >= limit {
                break;
            }
            let score = self.cg.scores[i];
            if self
                .cgs
                .clientinfo
                .get(score.client as usize)
                .is_some_and(|ci| ci.team == team)
            {
                self.draw_client_score(imp, y + height * count, score, height == 40, fade)?;
                local |= score.client == self.snap().ps.client_num;
                count += 1;
            }
        }
        Ok((count, local))
    }

    /// `CG_CenterGiantLine`.
    fn center_giant_line(&self, imp: &mut dyn CgameImport, y: i32, text: &str) {
        let x = (640 - GIANT_WIDTH * crate::drawtools::draw_strlen(text)) / 2;
        self.draw_string_ext(
            imp,
            x,
            y,
            text,
            &[1.; 4],
            true,
            true,
            GIANT_WIDTH,
            GIANT_HEIGHT,
            0,
        );
    }

    /// `CG_DrawOldTourneyScoreboard`.
    /// ioq3 fix: restore white after filling the background so the scores are visible.
    pub fn draw_old_tourney_scoreboard(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cg.time - self.cg.scores_request_time > 2000 {
            self.cg.scores_request_time = self.cg.time;
            imp.send_client_command("score")?;
        }
        self.fill_rect(imp, 0., 0., 640., 480., &[0., 0., 0., 1.]);
        let title = self.config_string(q3_bg::CS_MOTD);
        self.center_giant_line(
            imp,
            8,
            if title.is_empty() {
                "Scoreboard"
            } else {
                title
            },
        );
        let seconds = self.cg.time / 1000;
        self.center_giant_line(imp, 64, &format!("{}:{:02}", seconds / 60, seconds % 60));
        let mut y = 160;
        if self.cgs.gametype >= q3_bg::GT_TEAM {
            for (name, score) in ["Red Team", "Blue Team"]
                .into_iter()
                .zip(self.cg.team_scores)
            {
                self.draw_string_ext(
                    imp,
                    8,
                    y,
                    name,
                    &[1.; 4],
                    true,
                    true,
                    GIANT_WIDTH,
                    GIANT_HEIGHT,
                    0,
                );
                let text = score.to_string();
                self.draw_string_ext(
                    imp,
                    632 - GIANT_WIDTH * text.len() as i32,
                    y,
                    &text,
                    &[1.; 4],
                    true,
                    true,
                    GIANT_WIDTH,
                    GIANT_HEIGHT,
                    0,
                );
                y += 64;
            }
        } else {
            for ci in self
                .cgs
                .clientinfo
                .iter()
                .filter(|ci| ci.info_valid && ci.team == q3_bg::TEAM_FREE)
            {
                self.draw_string_ext(
                    imp,
                    8,
                    y,
                    &ci.name,
                    &[1.; 4],
                    true,
                    true,
                    GIANT_WIDTH,
                    GIANT_HEIGHT,
                    0,
                );
                let text = ci.score.to_string();
                self.draw_string_ext(
                    imp,
                    632 - GIANT_WIDTH * text.len() as i32,
                    y,
                    &text,
                    &[1.; 4],
                    true,
                    true,
                    GIANT_WIDTH,
                    GIANT_HEIGHT,
                    0,
                );
                y += 64;
            }
        }
        Ok(())
    }
}

impl Cg {
    /// `CG_DrawClientScore`.
    fn draw_client_score(
        &mut self,
        imp: &mut dyn CgameImport,
        y: i32,
        s: Score,
        large: bool,
        fade: f32,
    ) -> Q3Result<()> {
        use q3_bg::*;
        if !(0..self.cgs.maxclients).contains(&s.client) {
            imp.print(&format!("Bad score->client: {}\n", s.client));
            return Ok(());
        }
        let Some(ci) = self.cgs.clientinfo.get(s.client as usize) else {
            return Ok(());
        };
        let name = &ci.name;
        let text = if s.ping == -1 {
            format!(" connecting    {name}")
        } else if ci.team == TEAM_SPECTATOR {
            format!(" SPECT {:3} {:4} {name}", s.ping, s.time)
        } else {
            format!("{:5} {:4} {:4} {name}", s.score, s.ping, s.time)
        };
        let flag = [
            (PW_NEUTRALFLAG, TEAM_FREE),
            (PW_REDFLAG, TEAM_RED),
            (PW_BLUEFLAG, TEAM_BLUE),
        ]
        .into_iter()
        .find(|(pw, _)| ci.powerups & (1 << pw) != 0);
        let color = [1., 1., 1., fade];
        let tourney = self.cgs.gametype == GT_TOURNAMENT;
        if let Some((_, team)) = flag {
            let size = if large { 32. } else { 16. };
            self.draw_flag_model(
                imp,
                80.,
                y as f32 - (size - 16.) * 0.5,
                size,
                size,
                team,
                false,
            )?;
        } else {
            if (1..=5).contains(&ci.bot_skill) {
                if self.cv.cg_draw_icons.integer != 0 {
                    let size = if large { 32. } else { 16. };
                    self.draw_pic(
                        imp,
                        80.,
                        y as f32 - (size - 16.) * 0.5,
                        size,
                        size,
                        self.cgs.media.bot_skill_shaders[(ci.bot_skill - 1) as usize],
                    );
                }
            } else if ci.handicap < 100 {
                self.draw_small_string_color(
                    imp,
                    80,
                    if tourney { y - 8 } else { y },
                    &ci.handicap.to_string(),
                    &color,
                );
            }
            if tourney {
                self.draw_small_string_color(
                    imp,
                    80,
                    if ci.handicap < 100 && ci.bot_skill == 0 {
                        y + 8
                    } else {
                        y
                    },
                    &format!("{}/{}", ci.wins, ci.losses),
                    &color,
                );
            }
        }
        let size = if large { 48. } else { 16. };
        self.draw_head(
            imp,
            112.,
            y as f32 - (size - 16.) * 0.5,
            size,
            size,
            s.client,
            q3_shared::math::Vec3([0., 180., 0.]),
        )?;
        let ps = &self.snap().ps;
        if s.client == ps.client_num {
            let rank = if self.cgs.gametype >= GT_TEAM || ps.persistant[PERS_TEAM] == TEAM_SPECTATOR
            {
                -1
            } else {
                ps.persistant[PERS_RANK] & !RANK_TIED_FLAG
            };
            let rgb = match rank {
                0 => [0., 0., 0.7],
                1 => [0.7, 0., 0.],
                2 => [0.7, 0.7, 0.],
                _ => [0.7; 3],
            };
            self.fill_rect(
                imp,
                176.,
                y as f32,
                512.,
                17.,
                &[rgb[0], rgb[1], rgb[2], fade * 0.7],
            );
        }
        self.draw_big_string(imp, 160, y, &text, fade);
        if (0..32).contains(&s.client) && ps.stats[STAT_CLIENTS_READY] & (1 << s.client) != 0 {
            self.draw_big_string_color(imp, 80, y, "READY", &color);
        }
        Ok(())
    }
}
