//! Reliably sequenced text commands sent by the server (port of
//! `code/cgame/cg_servercmds.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    fn add_team_chat(&mut self, text: &str) {
        let height = self.cv.cg_team_chat_height.integer.clamp(0, TEAMCHAT_HEIGHT as i32);
        if height == 0 || self.cv.cg_team_chat_time.integer <= 0 {
            self.cgs.team_chat_pos = 0;
            self.cgs.team_last_chat_pos = 0;
            return;
        }
        let chars: Vec<_> = text.chars().collect();
        let mut i = 0;
        let mut color = '7';
        let mut continued = false;
        loop {
            let mut line = String::new();
            if continued {
                line.push('^');
                line.push(color);
            }
            let mut width = 0;
            let mut space = None;
            while i < chars.len() && width < TEAMCHAT_WIDTH {
                if q3_shared::strings::is_color_string(&chars[i..]) {
                    color = chars[i + 1];
                    line.push('^');
                    line.push(color);
                    i += 2;
                } else {
                    if chars[i] == ' ' {
                        space = Some((i + 1, line.len()));
                    }
                    line.push(chars[i]);
                    i += 1;
                    width += 1;
                }
            }
            if i < chars.len()
                && let Some((resume, cut)) = space
            {
                i = resume;
                line.truncate(cut);
            }
            let slot = self.cgs.team_chat_pos as usize % TEAMCHAT_HEIGHT;
            self.cgs.team_chat_msgs[slot] = line;
            self.cgs.team_chat_msg_times[slot] = self.cg.time;
            self.cgs.team_chat_pos += 1;
            if i == chars.len() {
                break;
            }
            continued = true;
        }
        self.cgs.team_last_chat_pos = self.cgs.team_last_chat_pos.max(self.cgs.team_chat_pos - height);
    }

    /// `CG_ParseServerinfo`: this is called explicitly when the gamestate
    /// is first received, and whenever the server updates any serverinfo
    /// flagged cvars.
    pub fn parse_serverinfo(&mut self, imp: &mut dyn CgameImport) {
        use q3_shared::info::value_for_key;
        let info = self.config_string(q3_shared::CS_SERVERINFO).to_owned();
        self.cgs.mapname = format!("maps/{}.bsp", value_for_key(&info, "mapname"));
        self.cgs.gametype = q3_shared::strings::atoi(value_for_key(&info, "g_gametype"));
        imp.cvar_set("g_gametype", &self.cgs.gametype.to_string());
        self.cgs.capturelimit = q3_shared::strings::atoi(value_for_key(&info, "capturelimit"));
        self.cgs.teamflags = q3_shared::strings::atoi(value_for_key(&info, "teamflags"));
        self.cgs.red_team = value_for_key(&info, "g_redTeam").to_owned();
        self.cgs.blue_team = value_for_key(&info, "g_blueTeam").to_owned();
        imp.cvar_set("g_redTeam", &self.cgs.red_team);
        imp.cvar_set("g_blueTeam", &self.cgs.blue_team);
        self.cgs.maxclients = q3_shared::strings::atoi(value_for_key(&info, "sv_maxclients"));
        self.cgs.dmflags = q3_shared::strings::atoi(value_for_key(&info, "dmflags"));
        self.cgs.fraglimit = q3_shared::strings::atoi(value_for_key(&info, "fraglimit"));
        self.cgs.timelimit = q3_shared::strings::atoi(value_for_key(&info, "timelimit"));
    }

    /// `CG_SetConfigValues`: called on load to set the initial values from
    /// configure strings.
    pub fn set_config_values(&mut self, _imp: &mut dyn CgameImport) {
        use q3_bg::*;
        let n = |idx| q3_shared::strings::atoi(self.config_string(idx));
        let votes = (
            n(CS_VOTE_TIME),
            n(CS_VOTE_YES),
            n(CS_VOTE_NO),
            self.config_string(CS_VOTE_STRING).to_owned(),
        );
        let team_votes: [_; 2] = std::array::from_fn(|i| {
            (
                n(CS_TEAMVOTE_TIME + i),
                n(CS_TEAMVOTE_YES + i),
                n(CS_TEAMVOTE_NO + i),
                self.config_string(CS_TEAMVOTE_STRING + i).to_owned(),
            )
        });
        self.cg.warmup = n(CS_WARMUP);
        self.cg.intermission_started = q3_shared::strings::atoi(self.config_string(CS_INTERMISSION)) != 0;
        (
            self.cgs.vote_time,
            self.cgs.vote_yes,
            self.cgs.vote_no,
            self.cgs.vote_string,
        ) = votes;
        for (i, (time, yes, no, text)) in team_votes.into_iter().enumerate() {
            self.cgs.team_vote_time[i] = time;
            self.cgs.team_vote_yes[i] = yes;
            self.cgs.team_vote_no[i] = no;
            self.cgs.team_vote_string[i] = text;
        }
        if self.cgs.gametype == GT_CTF {
            let mut flags = self
                .config_string(CS_FLAGSTATUS)
                .chars()
                .map(|c| c.to_digit(10).map_or(-1, |v| v as i32));
            let pair = (flags.next().unwrap_or(-1), flags.next().unwrap_or(-1));
            (self.cgs.redflag, self.cgs.blueflag) = pair;
        }
        self.cgs.scores1 = q3_shared::strings::atoi(self.config_string(CS_SCORES1));
        self.cgs.scores2 = q3_shared::strings::atoi(self.config_string(CS_SCORES2));
        self.cgs.level_start_time = q3_shared::strings::atoi(self.config_string(CS_LEVEL_START_TIME));
    }

    /// `CG_ShaderStateChanged`.
    pub fn shader_state_changed(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        for entry in self.config_string(q3_bg::CS_SHADERSTATE).split('@') {
            if let Some((old, rest)) = entry.split_once('=')
                && let Some((new, time)) = rest.split_once(':')
            {
                imp.r_remap_shader(old, new, time)?;
            }
        }
        Ok(())
    }

    /// `CG_ExecuteNewServerCommands`: execute all of the server commands
    /// that were received along with this snapshot.
    pub fn execute_new_server_commands(&mut self, imp: &mut dyn CgameImport, latest_sequence: i32) -> Q3Result<()> {
        use q3_bg::*;
        while self.cgs.server_command_sequence < latest_sequence {
            self.cgs.server_command_sequence += 1;
            if !imp.get_server_command(self.cgs.server_command_sequence)? {
                continue;
            }
            match imp.argv(0).as_str() {
                "cs" => {
                    let idx = imp.argv(1).parse::<usize>().unwrap_or(usize::MAX);
                    self.cgs.game_state = imp.get_game_state();
                    self.set_config_values(imp);
                    if idx == q3_shared::CS_SERVERINFO {
                        self.parse_serverinfo(imp);
                    }
                    if (CS_PLAYERS..CS_PLAYERS + self.cgs.clientinfo.len()).contains(&idx) {
                        self.new_client_info(imp, idx - CS_PLAYERS)?;
                        self.build_spectator_string();
                    }
                    if (CS_MODELS..CS_SOUNDS).contains(&idx) {
                        let name = self.config_string(idx);
                        self.cgs.game_models[idx - CS_MODELS] = imp.r_register_model(name)?;
                    }
                    if (CS_SOUNDS..CS_PLAYERS).contains(&idx) {
                        let name = self.config_string(idx);
                        if !name.starts_with('*') {
                            self.cgs.game_sounds[idx - CS_SOUNDS] = imp.s_register_sound(name, false)?;
                        }
                    }
                    if idx == CS_MUSIC {
                        self.start_music(imp);
                    }
                    if idx == CS_SHADERSTATE {
                        self.shader_state_changed(imp)?;
                    }
                }

                "print" => {
                    let msg = imp.argv(1);
                    imp.print(&msg);
                }
                "chat" | "tchat" => {
                    let team = imp.argv(0) == "tchat";
                    if !team && self.cv.cg_team_chats_only.integer != 0 {
                        continue;
                    }
                    let text = imp.argv(1).replace(char::from(0x19), "");
                    imp.print(&format!("{text}\n"));
                    imp.s_start_local_sound(self.cgs.media.talk_sound, CHAN_LOCAL_SOUND)?;
                    if team {
                        self.add_team_chat(&text);
                    }
                }
                "cp" => self.center_print(&imp.argv(1), 144, 16),
                "remapShader" | "remapshader" if imp.argc() == 4 => {
                    let (a, b, t) = (imp.argv(1), imp.argv(2), imp.argv(3));
                    imp.r_remap_shader(&a, &b, &t)?;
                }
                "loaddefered" => self.load_deferred_players(imp)?,
                "clientLevelShot" => self.cg.level_shot = true,
                "tinfo" => {
                    let count = q3_shared::strings::atoi(&imp.argv(1))
                        .clamp(0, TEAM_MAXOVERLAY_LEN as i32)
                        .min((imp.argc() - 2).max(0) / 6);
                    self.draw.num_sorted_team_players = 0;
                    for row in 0..count {
                        let base = 2 + row * 6;
                        let [client, location, health, armor, weapon, powerups] =
                            std::array::from_fn(|k| q3_shared::strings::atoi(&imp.argv(base + k as i32)));
                        if let Some(ci) = self.cgs.clientinfo.get_mut(client as usize) {
                            self.draw.sorted_team_players[self.draw.num_sorted_team_players as usize] = client;
                            self.draw.num_sorted_team_players += 1;
                            ci.location = location;
                            ci.health = health;
                            ci.armor = armor;
                            ci.cur_weapon = weapon;
                            ci.powerups = powerups;
                        }
                    }
                }
                "map_restart" => {
                    self.cg.map_restart = true;
                    self.cg.valid_pps = false;
                    self.cg.intermission_started = false;
                    self.cg.level_shot = false;
                    self.cg.sound_buffer_out = self.cg.sound_buffer_in;
                    self.cg.timelimit_warnings = 0;
                    self.cg.fraglimit_warnings = 0;
                    self.cg.reward_time = 0;
                    self.cg.reward_stack = 0;
                    self.init_local_entities();
                    self.init_mark_polys();
                    self.clear_particles(imp)?;
                    self.start_music(imp);
                    imp.s_clear_looping_sounds(true);
                }
                "scores" => {
                    let number = |imp: &mut dyn CgameImport, i| q3_shared::strings::atoi(&imp.argv(i));
                    self.cg.num_scores = number(imp, 1)
                        .clamp(0, self.cg.scores.len() as i32)
                        .min((imp.argc() - 4).max(0) / 14);
                    self.cg.team_scores = [number(imp, 2), number(imp, 3)];
                    for i in 0..self.cg.num_scores {
                        let j = 4 + i * 14;
                        self.cg.scores[i as usize] = Score {
                            client: number(imp, j),
                            score: number(imp, j + 1),
                            ping: number(imp, j + 2),
                            time: number(imp, j + 3),
                            score_flags: number(imp, j + 4),
                            power_ups: number(imp, j + 5),
                            accuracy: number(imp, j + 6),
                            impressive_count: number(imp, j + 7),
                            excellent_count: number(imp, j + 8),
                            guantlet_count: number(imp, j + 9),
                            defend_count: number(imp, j + 10),
                            assist_count: number(imp, j + 11),
                            perfect: number(imp, j + 12) != 0,
                            captures: number(imp, j + 13),
                            team: 0,
                        };
                        let s = &mut self.cg.scores[i as usize];
                        if let Some(ci) = self.cgs.clientinfo.get_mut(s.client as usize) {
                            ci.score = s.score;
                            ci.powerups = s.power_ups;
                            s.team = ci.team;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
