//! Display information while data is being loaded (port of
//! `code/cgame/cg_info.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_LoadingString`.
    pub fn loading_string(&mut self, imp: &mut dyn CgameImport, s: &str) -> Q3Result<()> {
        self.cg.info_screen_text = s.to_owned();
        imp.update_screen(self)
    }

    /// `CG_LoadingItem`.
    pub fn loading_item(&mut self, imp: &mut dyn CgameImport, item_num: usize) -> Q3Result<()> {
        if let Some(item) = q3_bg::item_list().get(item_num) {
            if self.draw.loading_item_icons.len() < 26
                && let Some(icon) = item.icon
            {
                self.draw
                    .loading_item_icons
                    .push(imp.r_register_shader_no_mip(icon)?);
            }
            if let Some(name) = item.pickup_name {
                self.loading_string(imp, name)?;
            }
        }
        Ok(())
    }

    /// `CG_LoadingClient`.
    pub fn loading_client(&mut self, imp: &mut dyn CgameImport, client_num: usize) -> Q3Result<()> {
        let cfg = self.config_string(q3_bg::CS_PLAYERS + client_num);
        let name = q3_shared::info::value_for_key(cfg, "n").to_owned();
        let spec = q3_shared::info::value_for_key(cfg, "model");
        let (model, skin) = spec.rsplit_once('/').unwrap_or((spec, "default"));
        if self.draw.loading_client_icons.len() < 16 {
            let mut icon =
                imp.r_register_shader_no_mip(&format!("models/players/{model}/icon_{skin}.tga"))?;
            if icon == 0 {
                icon = imp.r_register_shader_no_mip(&format!(
                    "models/players/characters/{model}/icon_{skin}.tga"
                ))?;
            }
            if icon == 0 {
                icon = imp.r_register_shader_no_mip(&format!("models/players/{}/icon_default.tga", default_model()))?;
            }
            if icon != 0 {
                self.draw.loading_client_icons.push(icon);
            }
        }
        let name = q3_shared::strings::clean_str(&name);
        if self.cgs.gametype == q3_bg::GT_SINGLE_PLAYER {
            imp.s_register_sound(&format!("sound/player/announce/{name}.wav"), true)?;
        }
        self.loading_string(imp, &name)
    }

    /// `CG_DrawInformation`: draw all the status / pacifier stuff during
    /// level loading.
    pub fn draw_information(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_shared::info::value_for_key;
        let server = self.config_string(q3_shared::CS_SERVERINFO);
        let map = value_for_key(server, "mapname");
        let mut shot = imp.r_register_shader_no_mip(&format!("levelshots/{map}.tga"))?;
        if shot == 0 {
            shot = imp.r_register_shader_no_mip("menu/art/unknownmap")?;
        }
        imp.r_set_color(None);
        self.draw_pic(imp, 0., 0., 640., 480., shot);
        let detail = imp.r_register_shader("levelShotDetail")?;
        imp.r_draw_stretch_pic(
            0.,
            0.,
            self.cgs.glconfig.vid_width as f32,
            self.cgs.glconfig.vid_height as f32,
            0.,
            0.,
            2.5,
            2.,
            detail,
        );
        self.draw_loading_icons(imp);
        let style = UI_CENTER | UI_SMALLFONT | UI_DROPSHADOW;
        let message = if self.cg.info_screen_text.is_empty() {
            "Awaiting snapshot...".to_owned()
        } else {
            format!("Loading... {}", self.cg.info_screen_text)
        };
        self.ui_draw_proportional_string(imp, 320, 96, &message, style, &[1.; 4]);
        let mut y = 148;
        let sys = self.config_string(q3_shared::CS_SYSTEMINFO);
        let remote = q3_shared::strings::atoi(&imp.cvar_variable_string("sv_running")) == 0;
        if remote {
            let host = q3_shared::strings::clean_str(value_for_key(server, "sv_hostname"));
            self.ui_draw_proportional_string(imp, 320, y, &host, style, &[1.; 4]);
            y += 27;
            if value_for_key(sys, "sv_pure").starts_with('1') {
                self.ui_draw_proportional_string(imp, 320, y, "Pure Server", style, &[1.; 4]);
                y += 27;
            }
            let motd = self.config_string(q3_bg::CS_MOTD);
            if !motd.is_empty() {
                self.ui_draw_proportional_string(imp, 320, y, motd, style, &[1.; 4]);
                y += 27;
            }
            y += 10;
        }
        let mut line = |s: &str| {
            self.ui_draw_proportional_string(imp, 320, y, s, style, &[1.; 4]);
            y += 27;
        };
        let map_name = self.config_string(q3_bg::CS_MESSAGE);
        if !map_name.is_empty() {
            line(map_name);
        }
        if value_for_key(sys, "sv_cheats").starts_with('1') {
            line("CHEATS ARE ENABLED");
        }
        line(match self.cgs.gametype {
            q3_bg::GT_TEAM => "Team Deathmatch",
            q3_bg::GT_CTF => "Capture The Flag",
            q3_bg::GT_TOURNAMENT => "Tournament",
            q3_bg::GT_SINGLE_PLAYER => "Single Player",
            q3_bg::GT_FFA => "Free For All",
            _ => "Unknown Gametype",
        });
        let limit = if self.cgs.gametype < q3_bg::GT_CTF {
            "fraglimit"
        } else {
            "capturelimit"
        };
        for key in ["timelimit", limit] {
            let value = q3_shared::strings::atoi(value_for_key(server, key));
            if value != 0 {
                line(&format!("{key} {value}"));
            }
        }
        Ok(())
    }

    /// `CG_DrawLoadingIcons`.
    fn draw_loading_icons(&self, imp: &mut dyn CgameImport) {
        for (i, &h) in self.draw.loading_client_icons.iter().enumerate() {
            self.draw_pic(imp, 16. + i as f32 * 78., 284., 64., 64., h);
        }
        for (i, &h) in self.draw.loading_item_icons.iter().enumerate() {
            self.draw_pic(
                imp,
                16. + (i % 13) as f32 * 48.,
                if i >= 13 { 400. } else { 360. },
                32.,
                32.,
                h,
            );
        }
    }
}
