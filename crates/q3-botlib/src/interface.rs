//! The botlib entry points.
//!
//! Port of `code/botlib/be_interface.c`: library setup and shutdown, library
//! variables, frames, map loading and entity updates. The rest of
//! `botlib_export_t` is the `Botlib` / `AasWorld` methods themselves; the
//! server's syscall dispatch calls them directly.

use crate::aas::entity::BotEntityState;
use crate::{BLERR_INVALIDENTITYNUMBER, BLERR_LIBRARYNOTSETUP, BLERR_NOERROR, BotImport, Botlib, PRT_ERROR, PRT_MESSAGE, bot_print};

impl Botlib {
    /// `BotLibSetup`: whether the library is set up, printing an error for
    /// `caller` if it isn't.
    pub fn check_setup(&self, caller: &str) -> bool {
        if !self.setup {
            bot_print!(PRT_ERROR, "{caller}: bot library used before being setup\n");
            return false;
        }
        true
    }

    /// `ValidClientNumber`. The C bound is inclusive (`num > maxclients`),
    /// kept as is.
    pub fn valid_client_number(&self, num: i32, caller: &str) -> bool {
        if num < 0 || num > self.maxclients {
            bot_print!(PRT_ERROR, "{caller}: invalid client number {num}, [0, {}]\n", self.maxclients);
            return false;
        }
        true
    }

    /// `ValidEntityNumber`. The C bound is inclusive, kept as is.
    pub fn valid_entity_number(&self, num: i32, caller: &str) -> bool {
        if num < 0 || num > self.maxentities {
            bot_print!(PRT_ERROR, "{caller}: invalid entity number {num}, [0, {}]\n", self.maxentities);
            return false;
        }
        true
    }

    /// `Export_BotLibSetup`: sets the library up; the engine sets the
    /// libvars (`maxclients`, `maxentities`, the `bot_*` cvars) before.
    pub fn lib_setup(&mut self, imp: &mut dyn BotImport) -> i32 {
        // `bot_developer` is only read for debug output in C
        self.libvars.get_value("bot_developer");
        self.log.open(&mut self.libvars, "botlib.log");
        bot_print!(PRT_MESSAGE, "------- BotLib Initialization -------\n");
        self.maxclients = self.libvars.value("maxclients", "128") as i32;
        self.maxentities = self.libvars.value("maxentities", "1024") as i32;

        let errnum = self.aas.setup(&mut self.libvars);
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        let errnum = self.ea_setup();
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        let errnum = self.bot_setup_weapon_ai(imp);
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        let errnum = self.bot_setup_goal_ai(imp);
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        let errnum = self.bot_setup_chat_ai(imp);
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        let errnum = self.bot_setup_move_ai();
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        self.setup = true;
        BLERR_NOERROR
    }

    /// `Export_BotLibShutdown`.
    pub fn lib_shutdown(&mut self, imp: &mut dyn BotImport) -> i32 {
        if !self.check_setup("BotLibShutdown") {
            return BLERR_LIBRARYNOTSETUP;
        }
        self.bot_shutdown_chat_ai();
        self.bot_shutdown_move_ai();
        self.bot_shutdown_goal_ai();
        self.bot_shutdown_weapon_ai();
        self.bot_shutdown_weights();
        self.bot_shutdown_characters();
        self.aas.shutdown();
        self.ea_shutdown();
        self.libvars.clear();
        crate::precomp::remove_all_global_defines();
        self.log.shutdown(imp);
        self.setup = false;
        BLERR_NOERROR
    }

    /// `Export_BotLibVarSet`.
    pub fn lib_var_set(&mut self, name: &str, value: &str) -> i32 {
        self.libvars.set(name, value);
        BLERR_NOERROR
    }

    /// `Export_BotLibVarGet`: the value cut to `size - 1` bytes.
    pub fn lib_var_get(&self, name: &str, size: usize) -> String {
        let mut s = self.libvars.get_string(name);
        let max = size.saturating_sub(1);
        if s.len() > max {
            let mut end = max;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
        }
        s
    }

    /// `Export_BotLibStartFrame`.
    pub fn lib_start_frame(&mut self, imp: &mut dyn BotImport, time: f32) -> i32 {
        if !self.check_setup("BotStartFrame") {
            return BLERR_LIBRARYNOTSETUP;
        }
        self.aas.start_frame(imp, &mut self.libvars, time)
    }

    /// `Export_BotLibLoadMap`: loads the AAS file of the map and sets up
    /// the level items and mover types.
    pub fn lib_load_map(&mut self, imp: &mut dyn BotImport, mapname: Option<&str>) -> i32 {
        if !self.check_setup("BotLoadMap") {
            return BLERR_LIBRARYNOTSETUP;
        }
        bot_print!(PRT_MESSAGE, "------------ Map Loading ------------\n");
        let errnum = self.aas.load_map(imp, &mut self.libvars, mapname);
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        self.bot_init_level_items(imp);
        self.bot_set_brush_model_types();
        bot_print!(PRT_MESSAGE, "-------------------------------------\n");
        BLERR_NOERROR
    }

    /// `Export_BotLibUpdateEntity`.
    pub fn lib_update_entity(&mut self, imp: &mut dyn BotImport, ent: i32, state: Option<&BotEntityState>) -> i32 {
        if !self.check_setup("BotUpdateEntity") {
            return BLERR_LIBRARYNOTSETUP;
        }
        if !self.valid_entity_number(ent, "BotUpdateEntity") {
            return BLERR_INVALIDENTITYNUMBER;
        }
        self.aas.update_entity(imp, ent, state)
    }
}

#[cfg(test)]
mod tests {
    use crate::Botlib;

    /// Full setup, map load, a few frames and shutdown on retail data.
    #[test]
    fn setup_load_map_shutdown() {
        // pak0 has the full 1.0 AAS file, pak4 the stripped 1.32 one
        for pak in ["pak0.pk3", "pak4.pk3"] {
            setup_load_map_shutdown_with(pak);
        }
    }

    fn setup_load_map_shutdown_with(pak: &str) {
        let Some(mut imp) = crate::aas::file::tests::pak_import_named(pak) else { return };
        let mut lib = Botlib::default();
        lib.lib_var_set("maxclients", "64");
        lib.lib_var_set("maxentities", "1024");
        assert_eq!(lib.lib_var_get("maxclients", 3), "64");
        assert_eq!(lib.lib_var_get("maxclients", 2), "6");
        // the game sets sv_mapChecksum (BotAILoadMap); take it from the file
        let mut data = crate::BotImport::read_file(&mut imp, "maps/q3dm17.aas").unwrap();
        if data[4] == 5 {
            crate::aas::file::aas_ddata(&mut data[8..]);
        }
        let sum = i32::from_le_bytes(data[8..12].try_into().unwrap());
        lib.lib_var_set("sv_mapChecksum", &sum.to_string());
        assert_eq!(lib.lib_setup(&mut imp), 0);
        assert_eq!(lib.lib_load_map(&mut imp, Some("q3dm17")), 0);
        for i in 0..5 {
            assert_eq!(lib.lib_start_frame(&mut imp, i as f32 * 0.1), 0);
        }
        assert!(lib.aas.loaded);
        assert_eq!(lib.lib_shutdown(&mut imp), 0);
        assert!(!lib.setup);
        assert_eq!(lib.lib_start_frame(&mut imp, 1.0), crate::BLERR_LIBRARYNOTSETUP);
    }
}
