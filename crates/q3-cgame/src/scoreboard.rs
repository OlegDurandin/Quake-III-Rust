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
        if self.cv.cg_paused.integer != 0
            || self.cgs.gametype == GT_SINGLE_PLAYER && ps.pm_type == PM_INTERMISSION
            || self.cg.warmup != 0 && !self.cg.show_scores
        {
            return Ok(false);
        }
        let fade = if self.cg.show_scores || matches!(ps.pm_type, PM_INTERMISSION | PM_DEAD) {
            1.
        } else if let Some(color) = self.fade_color(self.cg.score_fade_time, FADE_TIME) {
            color[3]
        } else {
            self.cg.deferred_player_loading = 0;
            self.cg.killer_name.clear();
            return Ok(false);
        };
        if self.cg.time - self.cg.scores_request_time > 2000 {
            imp.send_client_command("score")?;
            self.cg.scores_request_time = self.cg.time;
        }
        if !self.cg.killer_name.is_empty() {
            let msg = format!("Fragged by {}", self.cg.killer_name);
            self.draw_big_string(imp, 320 - 8 * crate::drawtools::draw_strlen(&msg), 40, &msg, fade);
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
        self.draw_big_string(imp, 320 - 8 * crate::drawtools::draw_strlen(&title), 60, &title, fade);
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
            let mut n = 0;
            for i in 0..self.cg.num_scores as usize {
                let s = self.cg.scores[i];
                if n >= remaining || s.team != group {
                    continue;
                }
                self.draw_score_row(imp, y + n * line, s, large, fade)?;
                drew_local |= s.client == ps.client_num;
                n += 1;
            }
            if matches!(group, TEAM_RED | TEAM_BLUE) {
                self.draw_team_background(imp, 0, y - if large { 16 } else { 8 }, 640, n * line + 16, 0.33, group);
            }
            y += n * line + 16;
            remaining -= n;
        }
        if !drew_local && let Some(s) = local {
            self.draw_score_row(imp, y, s, large, fade)?;
        }
        self.cg.deferred_player_loading += 1;
        if self.cg.deferred_player_loading > 10 {
            self.load_deferred_players(imp)?;
        }
        Ok(true)
    }

    /// `CG_DrawOldTourneyScoreboard`: draw the oversize scoreboard for
    /// tournaments.
    pub fn draw_old_tourney_scoreboard(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.fill_rect(imp, 0., 0., 640., 480., &[0., 0., 0., 1.]);
        let title = self.config_string(q3_bg::CS_MOTD);
        self.ui_draw_proportional_string(
            imp,
            320,
            8,
            if title.is_empty() { "Scoreboard" } else { title },
            UI_CENTER,
            &[1.; 4],
        );
        if self.cg.time - self.cg.scores_request_time > 2000 {
            imp.send_client_command("score")?;
            self.cg.scores_request_time = self.cg.time;
        }
        let mut y = 136;
        if self.cgs.gametype >= q3_bg::GT_TEAM {
            for (name, score) in ["Red Team", "Blue Team"].into_iter().zip(self.cg.team_scores) {
                self.draw_big_string(imp, 16, y, name, 1.);
                self.draw_big_string(imp, 560, y, &score.to_string(), 1.);
                y += 64;
            }
        } else {
            for ci in self
                .cgs
                .clientinfo
                .iter()
                .filter(|ci| ci.info_valid && ci.team == q3_bg::TEAM_FREE)
            {
                self.draw_big_string(imp, 16, y, &ci.name, 1.);
                self.draw_big_string(imp, 560, y, &ci.score.to_string(), 1.);
                y += 64;
            }
        }
        Ok(())
    }
}

impl Cg {
    fn draw_score_row(&mut self, imp: &mut dyn CgameImport, y: i32, s: Score, large: bool, fade: f32) -> Q3Result<()> {
        use q3_bg::*;
        let Some(ci) = self.cgs.clientinfo.get(s.client as usize) else {
            return Ok(());
        };
        let name = &ci.name;
        let text = if s.ping == -1 {
            format!(" connecting    {name}")
        } else if s.team == TEAM_SPECTATOR {
            format!(" SPECT {:3} {:4} {name}", s.ping, s.time)
        } else {
            format!("{:5} {:4} {:4} {name}", s.score, s.ping, s.time)
        };
        let flag = [
            (PW_REDFLAG, TEAM_RED),
            (PW_BLUEFLAG, TEAM_BLUE),
            (PW_NEUTRALFLAG, TEAM_FREE),
        ]
        .into_iter()
        .find(|(pw, _)| ci.powerups & (1 << pw) != 0);
        if self.cgs.gametype == GT_TOURNAMENT {
            self.draw_small_string(imp, 80, y + 8, &format!("{}/{}", ci.wins, ci.losses), fade);
        }
        if let Some((_, team)) = flag {
            let size = if large { 32. } else { 16. };
            self.draw_flag_model(imp, 80., y as f32 - (size - 16.) * 0.5, size, size, team, false)?;
        } else if (1..=5).contains(&ci.bot_skill) && self.cv.cg_draw_icons.integer != 0 {
            let size = if large { 32. } else { 16. };
            self.draw_pic(
                imp,
                80.,
                y as f32 - (size - 16.) * 0.5,
                size,
                size,
                self.cgs.media.bot_skill_shaders[(ci.bot_skill - 1) as usize],
            );
        } else if ci.handicap < 100 {
            self.draw_small_string(imp, 80, y, &ci.handicap.to_string(), fade);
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
            let rank = if self.cgs.gametype >= GT_TEAM || s.team == TEAM_SPECTATOR {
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
            self.fill_rect(imp, 176., y as f32, 512., 17., &[rgb[0], rgb[1], rgb[2], fade * 0.7]);
        }
        self.draw_big_string(imp, 160, y, &text, fade);
        if (0..32).contains(&s.client) && ps.stats[STAT_CLIENTS_READY] & (1 << s.client) != 0 {
            self.draw_big_string(imp, 80, y, "READY", fade);
        }
        Ok(())
    }
}
