//! Reliably sequenced text commands sent by the server (port of
//! `code/cgame/cg_servercmds.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_AddToTeamChat`.
    fn add_to_team_chat(&mut self, text: &str) {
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
            let slot = self.cgs.team_chat_pos as usize % height as usize;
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
        self.cg.warmup = q3_shared::strings::atoi(self.config_string(CS_WARMUP));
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
        for entry in self.config_string(q3_bg::CS_SHADERSTATE).split_inclusive('@') {
            if let Some(entry) = entry.strip_suffix('@')
                && let Some((old, rest)) = entry.split_once('=')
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
        while self.cgs.server_command_sequence < latest_sequence {
            self.cgs.server_command_sequence += 1;
            if imp.get_server_command(self.cgs.server_command_sequence)? {
                self.server_command(imp)?;
            }
        }
        Ok(())
    }

    /// `CG_ParseScores`.
    fn parse_scores(&mut self, imp: &mut dyn CgameImport) {
        let number = |imp: &mut dyn CgameImport, i| q3_shared::strings::atoi(&imp.argv(i));
        self.cg.num_scores = number(imp, 1).clamp(0, self.cg.scores.len() as i32);
        self.cg.scores.fill(Score::default());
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
            if !(0..self.cgs.clientinfo.len() as i32).contains(&s.client) {
                s.client = 0;
            }
            if let Some(ci) = self.cgs.clientinfo.get_mut(s.client as usize) {
                ci.score = s.score;
                ci.powerups = s.power_ups;
                s.team = ci.team;
            }
        }
    }
    /// `CG_ParseTeamInfo`. ioq3 fix: validate overlay counts and client indices.
    fn parse_team_info(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_shared::strings::atoi;
        let n = atoi(&imp.argv(1));
        if !(0..=TEAM_MAXOVERLAY_LEN as i32).contains(&n) {
            return Err(imp.error(&format!("CG_ParseTeamInfo: numSortedTeamPlayers out of range ({n})")));
        }
        for i in 0..n {
            let [client, location, health, armor, weapon, powerups] =
                std::array::from_fn(|j| atoi(&imp.argv(2 + 6 * i + j as i32)));
            let ci = self
                .cgs
                .clientinfo
                .get_mut(client as usize)
                .ok_or_else(|| imp.error(&format!("CG_ParseTeamInfo: bad client number: {client}")))?;
            self.draw.sorted_team_players[i as usize] = client;
            ci.location = location;
            ci.health = health;
            ci.armor = armor;
            ci.cur_weapon = weapon;
            ci.powerups = powerups;
        }
        self.draw.num_sorted_team_players = n;
        Ok(())
    }
    /// `CG_ParseWarmup`.
    fn parse_warmup(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let warmup = q3_shared::strings::atoi(self.config_string(q3_bg::CS_WARMUP));
        self.cg.warmup_count = -1;
        if warmup > 0 && self.cg.warmup <= 0 {
            imp.s_start_local_sound(self.cgs.media.count_prepare_sound, CHAN_ANNOUNCER)?;
        }
        self.cg.warmup = warmup;
        Ok(())
    }
    /// `CG_ConfigStringModified`.
    fn config_string_modified(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_bg::*;
        let idx = q3_shared::strings::atoi(&imp.argv(1)) as usize;
        self.cgs.game_state = imp.get_game_state();
        if idx >= q3_shared::MAX_CONFIGSTRINGS {
            return Err(imp.error(&format!("CG_ConfigString: bad index: {idx}")));
        }
        let text = self.config_string(idx).to_owned();
        let value = q3_shared::strings::atoi(&text);
        match idx {
            CS_MUSIC => self.start_music(imp),
            q3_shared::CS_SERVERINFO => self.parse_serverinfo(imp),
            CS_WARMUP => self.parse_warmup(imp)?,
            CS_SCORES1 => self.cgs.scores1 = value,
            CS_SCORES2 => self.cgs.scores2 = value,
            CS_LEVEL_START_TIME => self.cgs.level_start_time = value,
            CS_VOTE_TIME => {
                self.cgs.vote_time = value;
                self.cgs.vote_modified = true;
            }
            CS_VOTE_YES => {
                self.cgs.vote_yes = value;
                self.cgs.vote_modified = true;
            }
            CS_VOTE_NO => {
                self.cgs.vote_no = value;
                self.cgs.vote_modified = true;
            }
            CS_VOTE_STRING => self.cgs.vote_string = text,
            CS_INTERMISSION => self.cg.intermission_started = value != 0,
            CS_FLAGSTATUS if self.cgs.gametype == GT_CTF => {
                self.cgs.redflag = text.as_bytes().first().copied().unwrap_or(0) as i32 - 48;
                self.cgs.blueflag = text.as_bytes().get(1).copied().unwrap_or(0) as i32 - 48;
            }
            CS_SHADERSTATE => self.shader_state_changed(imp)?,
            n if (CS_MODELS..CS_SOUNDS).contains(&n) => {
                self.cgs.game_models[n - CS_MODELS] = imp.r_register_model(&text)?
            }
            n if (CS_SOUNDS..CS_PLAYERS).contains(&n) && !text.starts_with('*') => {
                self.cgs.game_sounds[n - CS_SOUNDS] = imp.s_register_sound(&text, false)?
            }
            n if (CS_PLAYERS..CS_PLAYERS + q3_shared::MAX_CLIENTS).contains(&n) => {
                self.new_client_info(imp, n - CS_PLAYERS)?;
                self.build_spectator_string();
            }
            _ => {
                for i in 0..2 {
                    if idx == CS_TEAMVOTE_STRING + i {
                        self.cgs.team_vote_string[i] = text.clone();
                    } else if idx == CS_TEAMVOTE_TIME + i {
                        self.cgs.team_vote_time[i] = value;
                        self.cgs.team_vote_modified[i] = true;
                    } else if idx == CS_TEAMVOTE_YES + i {
                        self.cgs.team_vote_yes[i] = value;
                        self.cgs.team_vote_modified[i] = true;
                    } else if idx == CS_TEAMVOTE_NO + i {
                        self.cgs.team_vote_no[i] = value;
                        self.cgs.team_vote_modified[i] = true;
                    }
                }
            }
        }
        Ok(())
    }
    /// `CG_MapRestart`. ioq3 fix: clear rewards and the levelshot flag on restart.
    fn map_restart(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cv.cg_showmiss.integer != 0 {
            imp.print("CG_MapRestart\n");
        }
        self.init_local_entities();
        self.init_mark_polys();
        self.clear_particles(imp)?;
        self.cg.fraglimit_warnings = 0;
        self.cg.timelimit_warnings = 0;
        self.cg.reward_time = 0;
        self.cg.reward_stack = 0;
        self.cg.intermission_started = false;
        self.cg.level_shot = false;
        self.cgs.vote_time = 0;
        self.cg.map_restart = true;
        self.start_music(imp);
        imp.s_clear_looping_sounds(true);
        if self.cg.warmup == 0 {
            imp.s_start_local_sound(self.cgs.media.count_fight_sound, CHAN_ANNOUNCER)?;
            self.center_print("FIGHT!", 120, GIANT_WIDTH * 2);
        }
        imp.cvar_set("cg_thirdPerson", "0");
        Ok(())
    }
    /// `CG_ServerCommand`. ioq3 fix: return after handling remapShader.
    fn server_command(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let cmd = imp.argv(0);
        match cmd.as_str() {
            "" => {}
            "cp" => self.center_print(&imp.argv(1), 144, 16),
            "cs" => self.config_string_modified(imp)?,
            "print" => {
                let text = imp.argv(1);
                imp.print(&text);
            }
            "chat" | "tchat" => {
                if cmd == "tchat" || self.cv.cg_team_chats_only.integer == 0 {
                    imp.s_start_local_sound(self.cgs.media.talk_sound, CHAN_LOCAL_SOUND)?;
                    let msg = imp.argv(1);
                    let mut text = msg[..msg.floor_char_boundary(msg.len().min(149))].to_owned();
                    remove_chat_escape_char(&mut text);
                    if cmd == "tchat" {
                        self.add_to_team_chat(&text);
                    }
                    imp.print(&format!("{text}\n"));
                }
            }
            "vchat" | "vtchat" | "vtell" => {} // CG_VoiceChat has an empty body in retail baseq3.
            "scores" => self.parse_scores(imp),
            "tinfo" => self.parse_team_info(imp)?,
            "map_restart" => self.map_restart(imp)?,
            "loaddefered" => self.load_deferred_players(imp)?,
            "clientLevelShot" => self.cg.level_shot = true,
            s if s.eq_ignore_ascii_case("remapShader") => {
                if imp.argc() == 4 {
                    let [original, new, time] = std::array::from_fn(|i| imp.argv(1 + i as i32));
                    imp.r_remap_shader(&original, &new, &time)?;
                }
            }
            _ => imp.print(&format!("Unknown client game command: {cmd}\n")),
        }
        Ok(())
    }
}

/// `CG_RemoveChatEscapeChar`.
fn remove_chat_escape_char(text: &mut String) {
    text.retain(|c| c != '\x19');
}
