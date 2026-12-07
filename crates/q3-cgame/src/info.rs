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
        if let Some(item) = q3_bg::BG_ITEMLIST.get(item_num) {
            if self.draw.loading_item_icons.len() < 26
                && let Some(icon) = item.icon
            {
                self.draw.loading_item_icons.push(imp.r_register_shader_no_mip(icon)?);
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
        let (model, skin) = spec.split_once('/').unwrap_or((spec, "default"));
        if self.draw.loading_client_icons.len() < 16 {
            let mut icon = imp.r_register_shader_no_mip(&format!("models/players/{model}/icon_{skin}.tga"))?;
            if icon == 0 {
                icon = imp.r_register_shader_no_mip("models/players/sarge/icon_default.tga")?;
            }
            self.draw.loading_client_icons.push(icon);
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
        let style = UI_CENTER | UI_SMALLFONT | UI_DROPSHADOW;
        let message = if self.cg.info_screen_text.is_empty() {
            "Awaiting snapshot...".to_owned()
        } else {
            format!("Loading... {}", self.cg.info_screen_text)
        };
        self.ui_draw_proportional_string(imp, 320, 96, &message, style, &[1.; 4]);
        let mut y = 148;
        let mut line = |s: &str| {
            if !s.is_empty() {
                self.ui_draw_proportional_string(imp, 320, y, s, style, &[1.; 4]);
                y += 27;
            }
        };
        if !self.cgs.local_server {
            line(value_for_key(server, "sv_hostname"));
            line(self.config_string(q3_bg::CS_MOTD));
        }
        line(self.config_string(q3_bg::CS_MESSAGE));
        line(match self.cgs.gametype {
            q3_bg::GT_TEAM => "Team Deathmatch",
            q3_bg::GT_CTF => "Capture The Flag",
            q3_bg::GT_TOURNAMENT => "Tournament",
            q3_bg::GT_SINGLE_PLAYER => "Single Player",
            _ => "Free For All",
        });
        for (i, &h) in self.draw.loading_client_icons.iter().enumerate() {
            self.draw_pic(
                imp,
                16. + (i % 8) as f32 * 32.,
                284. + (i / 8) as f32 * 32.,
                32.,
                32.,
                h,
            );
        }
        for (i, &h) in self.draw.loading_item_icons.iter().enumerate() {
            self.draw_pic(
                imp,
                16. + (i % 13) as f32 * 32.,
                360. + (i / 13) as f32 * 32.,
                32.,
                32.,
                h,
            );
        }
        Ok(())
    }
}
