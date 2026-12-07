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
            "+scores" => {
                self.cg.show_scores = true;
                self.cg.scores_request_time = self.cg.time;
                imp.send_client_command("score")?;
            }
            "-scores" => {
                self.cg.show_scores = false;
                self.cg.score_fade_time = self.cg.time;
            }
            "+zoom" => self.zoom_down_f(),
            "-zoom" => self.zoom_up_f(),
            "weapon" => self.weapon_f(imp)?,
            "weapnext" => self.next_weapon_f(imp)?,
            "weapprev" => self.prev_weapon_f(imp)?,
            "loaddeferred" => self.load_deferred_players(imp)?,
            "sizeup" | "sizedown" => imp.cvar_set(
                "cg_viewsize",
                &(self.cv.cg_viewsize.integer + if command == "sizeup" { 10 } else { -10 }).to_string(),
            ),
            "viewpos" => {
                let p = self.cg.refdef.vieworg;
                imp.print(&format!(
                    "({} {} {}) : {}\n",
                    p[0] as i32, p[1] as i32, p[2] as i32, self.cg.refdef_view_angles[1] as i32
                ));
            }
            "tell_target" | "tell_attacker" | "vtell_target" | "vtell_attacker" | "tcmd" => {
                let target = if command.ends_with("attacker") {
                    self.last_attacker_num()
                } else {
                    self.crosshair_player_num()
                };
                if target >= 0 {
                    let args = imp.args();
                    let verb = if command == "tcmd" {
                        "gc"
                    } else if command.starts_with('v') {
                        "vtell"
                    } else {
                        "tell"
                    };
                    imp.send_client_command(&format!("{verb} {target} {args}"))?;
                }
            }
            "startorbit" => {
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
            "testmodel" | "testgun" => {
                let path = imp.argv(1);
                self.cg.test_model_name = path;
                let mut ent = q3_shared::tr_types::RefEntity::default();
                self.cg.test_gun = command == "testgun";
                if !self.cg.test_model_name.is_empty() {
                    ent.h_model = imp.r_register_model(&self.cg.test_model_name)?;
                    ent.origin = self.cg.refdef.vieworg + self.cg.refdef.viewaxis[0] * 100.;
                    ent.axis = q3_shared::math::angles_to_axis(q3_shared::math::Vec3([
                        0.,
                        180. + self.cg.refdef_view_angles[1],
                        0.,
                    ]));
                    if imp.argc() == 3 {
                        ent.backlerp = imp.argv(2).parse().unwrap_or(0.);
                        ent.frame = 1;
                    }
                    if self.cg.test_gun {
                        ent.renderfx = q3_shared::tr_types::RF_MINLIGHT
                            | q3_shared::tr_types::RF_DEPTHHACK
                            | q3_shared::tr_types::RF_FIRST_PERSON;
                    }
                }
                self.cg.test_model_entity = ent;
            }
            "nextframe" => self.cg.test_model_entity.frame += 1,
            "prevframe" => self.cg.test_model_entity.frame = (self.cg.test_model_entity.frame - 1).max(0),
            "nextskin" => self.cg.test_model_entity.skin_num += 1,
            "prevskin" => self.cg.test_model_entity.skin_num = (self.cg.test_model_entity.skin_num - 1).max(0),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `CG_InitConsoleCommands`: let the client system know about all of
    /// our commands so it can perform tab completion.
    pub fn init_console_commands(&mut self, imp: &mut dyn CgameImport) {
        for cmd in [
            "+scores",
            "-scores",
            "+zoom",
            "-zoom",
            "weapon",
            "weapnext",
            "weapprev",
            "loaddeferred",
            "viewpos",
            "sizeup",
            "sizedown",
            "tcmd",
            "tell_target",
            "vtell_target",
            "tell_attacker",
            "vtell_attacker",
            "startOrbit",
            "testmodel",
            "testgun",
            "nextframe",
            "prevframe",
            "nextskin",
            "prevskin",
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
