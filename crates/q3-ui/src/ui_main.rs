//! Port of `code/q3_ui/ui_main.c`: `vmMain` (the [`UiExport`] impl of
//! [`Ui`]) and the cvar table.

use q3_common::error::Q3Result;
use q3_shared::modules::VmCvar;

use crate::atoms;
use crate::local::*;
use crate::{UiExport, UiImport};

macro_rules! cvar_table {
    ($($field:ident, $name:literal, $default:literal, $flags:expr;)*) => {
        /// The `vmCvar_t` globals of ui_main.c (`cvarTable`).
        #[derive(Debug, Clone, Default)]
        pub struct UiCvars {
            $(#[doc = concat!("`", $name, "`")] pub $field: VmCvar,)*
        }

        impl UiCvars {
            /// `cvarTable`: (cvar, name, default, flags).
            fn table(&mut self) -> Vec<(&mut VmCvar, &'static str, &'static str, i32)> {
                vec![$((&mut self.$field, $name, $default, $flags),)*]
            }
        }
    };
}

cvar_table! {
    ui_ffa_fraglimit, "ui_ffa_fraglimit", "20", CVAR_ARCHIVE;
    ui_ffa_timelimit, "ui_ffa_timelimit", "0", CVAR_ARCHIVE;
    ui_tourney_fraglimit, "ui_tourney_fraglimit", "0", CVAR_ARCHIVE;
    ui_tourney_timelimit, "ui_tourney_timelimit", "15", CVAR_ARCHIVE;
    ui_team_fraglimit, "ui_team_fraglimit", "0", CVAR_ARCHIVE;
    ui_team_timelimit, "ui_team_timelimit", "20", CVAR_ARCHIVE;
    ui_team_friendly, "ui_team_friendly", "1", CVAR_ARCHIVE;
    ui_ctf_capturelimit, "ui_ctf_capturelimit", "8", CVAR_ARCHIVE;
    ui_ctf_timelimit, "ui_ctf_timelimit", "30", CVAR_ARCHIVE;
    ui_ctf_friendly, "ui_ctf_friendly", "0", CVAR_ARCHIVE;
    ui_arenas_file, "g_arenasFile", "", CVAR_INIT | CVAR_ROM;
    ui_bots_file, "g_botsFile", "", CVAR_INIT | CVAR_ROM;
    ui_sp_scores1, "g_spScores1", "", CVAR_ARCHIVE;
    ui_sp_scores2, "g_spScores2", "", CVAR_ARCHIVE;
    ui_sp_scores3, "g_spScores3", "", CVAR_ARCHIVE;
    ui_sp_scores4, "g_spScores4", "", CVAR_ARCHIVE;
    ui_sp_scores5, "g_spScores5", "", CVAR_ARCHIVE;
    ui_sp_awards, "g_spAwards", "", CVAR_ARCHIVE;
    ui_sp_videos, "g_spVideos", "", CVAR_ARCHIVE;
    ui_sp_skill, "g_spSkill", "2", CVAR_ARCHIVE | CVAR_LATCH;
    ui_sp_selection, "ui_spSelection", "", CVAR_ROM;
    ui_browser_master, "ui_browserMaster", "1", CVAR_ARCHIVE;
    ui_browser_game_type, "ui_browserGameType", "0", CVAR_ARCHIVE;
    ui_browser_sort_key, "ui_browserSortKey", "4", CVAR_ARCHIVE;
    ui_browser_show_full, "ui_browserShowFull", "1", CVAR_ARCHIVE;
    ui_browser_show_empty, "ui_browserShowEmpty", "1", CVAR_ARCHIVE;
    ui_brass_time, "cg_brassTime", "2500", CVAR_ARCHIVE;
    ui_draw_crosshair, "cg_drawCrosshair", "4", CVAR_ARCHIVE;
    ui_draw_crosshair_names, "cg_drawCrosshairNames", "1", CVAR_ARCHIVE;
    ui_marks, "cg_marks", "1", CVAR_ARCHIVE;
    ui_server1, "server1", "", CVAR_ARCHIVE;
    ui_server2, "server2", "", CVAR_ARCHIVE;
    ui_server3, "server3", "", CVAR_ARCHIVE;
    ui_server4, "server4", "", CVAR_ARCHIVE;
    ui_server5, "server5", "", CVAR_ARCHIVE;
    ui_server6, "server6", "", CVAR_ARCHIVE;
    ui_server7, "server7", "", CVAR_ARCHIVE;
    ui_server8, "server8", "", CVAR_ARCHIVE;
    ui_server9, "server9", "", CVAR_ARCHIVE;
    ui_server10, "server10", "", CVAR_ARCHIVE;
    ui_server11, "server11", "", CVAR_ARCHIVE;
    ui_server12, "server12", "", CVAR_ARCHIVE;
    ui_server13, "server13", "", CVAR_ARCHIVE;
    ui_server14, "server14", "", CVAR_ARCHIVE;
    ui_server15, "server15", "", CVAR_ARCHIVE;
    ui_server16, "server16", "", CVAR_ARCHIVE;
    ui_cdkeychecked, "ui_cdkeychecked", "0", CVAR_ROM;
    ui_ioq3, "ui_ioq3", "1", CVAR_ROM;
}

impl UiCvars {
    /// `ui_server1` .. `ui_server16` (`n` from 0).
    pub fn server(&self, n: usize) -> Option<&VmCvar> {
        [
            &self.ui_server1,
            &self.ui_server2,
            &self.ui_server3,
            &self.ui_server4,
            &self.ui_server5,
            &self.ui_server6,
            &self.ui_server7,
            &self.ui_server8,
            &self.ui_server9,
            &self.ui_server10,
            &self.ui_server11,
            &self.ui_server12,
            &self.ui_server13,
            &self.ui_server14,
            &self.ui_server15,
            &self.ui_server16,
        ]
        .get(n)
        .copied()
    }
}

/// `UI_RegisterCvars`.
/// ioq3 fix: writable progression, Internet browser default and local team preference.
pub fn ui_register_cvars(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for (cv, name, default, flags) in ui.cvars.table() {
        imp.cvar_register(Some(cv), name, default, flags)?;
    }
    imp.cvar_register(None, "g_localTeamPref", "", 0)?;
    Ok(())
}

/// `UI_UpdateCvars`.
pub fn ui_update_cvars(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for (cv, ..) in ui.cvars.table() {
        imp.cvar_update(cv)?;
    }
    Ok(())
}

/// `vmMain`: the only way control passes into the module.
impl UiExport for Ui {
    fn init(&mut self, imp: &mut dyn UiImport, _in_game_load: bool) -> Q3Result<()> {
        atoms::ui_init(self, imp)
    }

    fn shutdown(&mut self, imp: &mut dyn UiImport) -> Q3Result<()> {
        atoms::ui_shutdown(self, imp)
    }

    fn key_event(&mut self, imp: &mut dyn UiImport, key: i32, down: bool) -> Q3Result<()> {
        atoms::ui_key_event(self, imp, key, down)
    }

    fn mouse_event(&mut self, imp: &mut dyn UiImport, dx: i32, dy: i32) -> Q3Result<()> {
        atoms::ui_mouse_event(self, imp, dx, dy)
    }

    fn refresh(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<()> {
        atoms::ui_refresh(self, imp, realtime)
    }

    fn is_fullscreen(&mut self, imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(atoms::ui_is_fullscreen(self, imp))
    }

    fn set_active_menu(&mut self, imp: &mut dyn UiImport, menu: i32) -> Q3Result<()> {
        atoms::ui_set_active_menu(self, imp, menu)
    }

    fn console_command(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<bool> {
        atoms::ui_console_command(self, imp, realtime)
    }

    fn draw_connect_screen(&mut self, imp: &mut dyn UiImport, overlay: bool) -> Q3Result<()> {
        crate::connect::ui_draw_connect_screen(self, imp, overlay)
    }

    /// Mod authors need to observe this: false for mods.
    fn has_unique_cdkey(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(true)
    }
}
