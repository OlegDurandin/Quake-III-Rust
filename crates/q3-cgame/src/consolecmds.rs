//! Text commands typed in at the local console, or executed by a key
//! binding (port of `code/cgame/cg_consolecmds.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_ConsoleCommand`: the string has been tokenized and can be
    /// retrieved with `Cmd_Argc()` / `Cmd_Argv()`.
    pub fn cg_console_command(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
        let command = imp.argv(0).to_ascii_lowercase();
        match command.as_str() {
            "+scores" => self.scores_down_f(imp)?,
            "-scores" => self.scores_up_f(),
            "+zoom" => self.zoom_down_f(),
            "-zoom" => self.zoom_up_f(),
            "weapon" => self.weapon_f(imp)?,
            "weapnext" => self.next_weapon_f(imp)?,
            "weapprev" => self.prev_weapon_f(imp)?,
            "loaddeferred" => self.load_deferred_players(imp)?,
            "sizeup" => self.size_up_f(imp),
            "sizedown" => self.size_down_f(imp),
            "viewpos" => self.viewpos_f(imp),
            "tcmd" => self.target_command_f(imp)?,
            "tell_target" => self.tell_target_f(imp)?,
            "tell_attacker" => self.tell_attacker_f(imp)?,
            "vtell_target" => self.voice_tell_target_f(imp)?,
            "vtell_attacker" => self.voice_tell_attacker_f(imp)?,
            "startorbit" => self.start_orbit_f(imp),
            "testmodel" => self.test_model_f(imp)?,
            "testgun" => self.test_gun_f(imp)?,
            "nextframe" => self.test_model_next_frame_f(imp),
            "prevframe" => self.test_model_prev_frame_f(imp),
            "nextskin" => self.test_model_next_skin_f(imp),
            "prevskin" => self.test_model_prev_skin_f(imp),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `CG_ScoresDown_f`.
    fn scores_down_f(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cg.scores_request_time + 2000 < self.cg.time {
            self.cg.scores_request_time = self.cg.time;
            imp.send_client_command("score")?;
            if !self.cg.show_scores {
                self.cg.num_scores = 0;
            }
        }
        self.cg.show_scores = true;
        Ok(())
    }

    /// `CG_ScoresUp_f`.
    fn scores_up_f(&mut self) {
        if self.cg.show_scores {
            self.cg.show_scores = false;
            self.cg.score_fade_time = self.cg.time;
        }
    }

    /// `CG_SizeUp_f`.
    fn size_up_f(&self, imp: &mut dyn CgameImport) {
        imp.cvar_set("cg_viewsize", &(self.cv.cg_viewsize.integer + 10).to_string());
    }
    /// `CG_SizeDown_f`.
    fn size_down_f(&self, imp: &mut dyn CgameImport) {
        imp.cvar_set("cg_viewsize", &(self.cv.cg_viewsize.integer - 10).to_string());
    }
    /// `CG_Viewpos_f`.
    fn viewpos_f(&self, imp: &mut dyn CgameImport) {
        let p = self.cg.refdef.vieworg;
        imp.print(&format!(
            "({} {} {}) : {}\n",
            p[0] as i32, p[1] as i32, p[2] as i32, self.cg.refdef_view_angles[1] as i32
        ));
    }
    /// `CG_TargetCommand_f`.
    /// ioq3 fix: accept client zero and send gc directly to the server.
    fn target_command_f(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let target = self.crosshair_player_num();
        if target != -1 {
            let value = imp.argv(1);
            let number = q3_shared::strings::atoi(&value[..value.floor_char_boundary(value.len().min(3))]);
            imp.send_client_command(&format!("gc {target} {number}"))?;
        }
        Ok(())
    }
    /// `CG_TellTarget_f`.
    fn tell_target_f(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let target = self.crosshair_player_num();
        if target != -1 {
            let command = format!("tell {target} {}", imp.args());
            imp.send_client_command(&command[..command.floor_char_boundary(command.len().min(127))])?;
        }
        Ok(())
    }
    /// `CG_TellAttacker_f`.
    fn tell_attacker_f(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let target = self.last_attacker_num();
        if target != -1 {
            let command = format!("tell {target} {}", imp.args());
            imp.send_client_command(&command[..command.floor_char_boundary(command.len().min(127))])?;
        }
        Ok(())
    }
    /// `CG_VoiceTellTarget_f`.
    fn voice_tell_target_f(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let target = self.crosshair_player_num();
        if target != -1 {
            let command = format!("vtell {target} {}", imp.args());
            imp.send_client_command(&command[..command.floor_char_boundary(command.len().min(127))])?;
        }
        Ok(())
    }
    /// `CG_VoiceTellAttacker_f`.
    fn voice_tell_attacker_f(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let target = self.last_attacker_num();
        if target != -1 {
            let command = format!("vtell {target} {}", imp.args());
            imp.send_client_command(&command[..command.floor_char_boundary(command.len().min(127))])?;
        }
        Ok(())
    }
    /// `CG_StartOrbit_f`.
    fn start_orbit_f(&self, imp: &mut dyn CgameImport) {
        if q3_shared::strings::atoi(&imp.cvar_variable_string("developer")) != 0 {
            if self.cv.cg_camera_orbit.value != 0. {
                imp.cvar_set("cg_cameraOrbit", "0");
                imp.cvar_set("cg_thirdPerson", "0");
            } else {
                imp.cvar_set("cg_cameraOrbit", "5");
                imp.cvar_set("cg_thirdPerson", "1");
                imp.cvar_set("cg_thirdPersonAngle", "0");
                imp.cvar_set("cg_thirdPersonRange", "100");
            }
        }
    }

    /// `CG_InitConsoleCommands`: let the client system know about all of
    /// our commands so it can perform tab completion.
    pub fn init_console_commands(&mut self, imp: &mut dyn CgameImport) {
        for cmd in [
            "testgun",
            "testmodel",
            "nextframe",
            "prevframe",
            "nextskin",
            "prevskin",
            "viewpos",
            "+scores",
            "-scores",
            "+zoom",
            "-zoom",
            "sizeup",
            "sizedown",
            "weapnext",
            "weapprev",
            "weapon",
            "tell_target",
            "tell_attacker",
            "vtell_target",
            "vtell_attacker",
            "tcmd",
            "startOrbit",
            "loaddeferred",
            "kill",
            "say",
            "say_team",
            "tell",
            "vsay",
            "vsay_team",
            "vtell",
            "vtaunt",
            "vosay",
            "vosay_team",
            "votell",
            "give",
            "god",
            "notarget",
            "noclip",
            "team",
            "follow",
            "levelshot",
            "addbot",
            "setviewpos",
            "callvote",
            "vote",
            "callteamvote",
            "teamvote",
            "stats",
            "teamtask",
            "loaddefered",
        ] {
            imp.add_command(cmd);
        }
    }
}
