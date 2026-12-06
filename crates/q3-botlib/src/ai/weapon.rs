//! Weapon AI: the weapon/projectile definitions of `botfiles/weapons.c`
//! and per-bot weapon preference weights.
//!
//! Port of `code/botlib/be_ai_weap.c`. The configuration is shared by all
//! bots; each weapon state holds a fuzzy weight configuration (a slot of
//! [`crate::ai::weight::WeightState`]) and the index of each weapon's
//! weight in it.

use q3_shared::math::Vec3;
use q3_shared::state::Pod;

use crate::ai::weight::{fuzzy_weight, find_fuzzy_weight};
use crate::precomp::Source;
use crate::structs::{FT_FLOAT, FT_INT, FT_STRING, FieldDef, MAX_STRINGFIELD, StructDef, StructValue, read_structure};
use crate::{
    BLERR_CANNOTLOADWEAPONCONFIG, BLERR_CANNOTLOADWEAPONWEIGHTS, BLERR_NOERROR, BotImport, Botlib, MAX_CLIENTS,
    PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING,
};

// projectile flags (`PFL_*`)
pub const PFL_WINDOWDAMAGE: i32 = 1;
pub const PFL_RETURN: i32 = 2;
// weapon flags (`WFL_*`)
pub const WFL_FIRERELEASED: i32 = 1;
// damage types (`DAMAGETYPE_*`)
pub const DAMAGETYPE_IMPACT: i32 = 1;
pub const DAMAGETYPE_RADIAL: i32 = 2;
pub const DAMAGETYPE_VISIBLE: i32 = 4;

/// A NUL-terminated `char[MAX_STRINGFIELD]`.
pub type StringField = [u8; MAX_STRINGFIELD];

/// The text of a C string field.
pub fn field_str(f: &StringField) -> &str {
    let end = f.iter().position(|&b| b == 0).unwrap_or(f.len());
    std::str::from_utf8(&f[..end]).unwrap_or("")
}

/// Stores `s` (cut to 79 bytes) into a string field.
fn set_field(f: &mut StringField, s: &str) {
    *f = [0; MAX_STRINGFIELD];
    let n = s.len().min(MAX_STRINGFIELD - 1);
    f[..n].copy_from_slice(&s.as_bytes()[..n]);
}

/// `projectileinfo_t` (game/be_ai_weap.h), C layout: 208 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileInfo {
    pub name: StringField,
    pub model: StringField,
    pub flags: i32,
    pub gravity: f32,
    pub damage: i32,
    pub radius: f32,
    pub visdamage: i32,
    pub damagetype: i32,
    pub healthinc: i32,
    pub push: f32,
    pub detonation: f32,
    pub bounce: f32,
    pub bouncefric: f32,
    pub bouncestop: f32,
}

impl Default for ProjectileInfo {
    fn default() -> Self {
        ProjectileInfo {
            name: [0; MAX_STRINGFIELD],
            model: [0; MAX_STRINGFIELD],
            flags: 0,
            gravity: 0.0,
            damage: 0,
            radius: 0.0,
            visdamage: 0,
            damagetype: 0,
            healthinc: 0,
            push: 0.0,
            detonation: 0.0,
            bounce: 0.0,
            bouncefric: 0.0,
            bouncestop: 0.0,
        }
    }
}

/// `weaponinfo_t` (game/be_ai_weap.h), C layout: 552 bytes. The game
/// reads it through the `BotGetWeaponInfo` syscall.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponInfo {
    pub valid: i32,
    pub number: i32,
    pub name: StringField,
    pub model: StringField,
    pub level: i32,
    pub weaponindex: i32,
    pub flags: i32,
    pub projectile: StringField,
    pub numprojectiles: i32,
    pub hspread: f32,
    pub vspread: f32,
    pub speed: f32,
    pub acceleration: f32,
    pub recoil: Vec3,
    pub offset: Vec3,
    pub angleoffset: Vec3,
    pub extrazvelocity: f32,
    pub ammoamount: i32,
    pub ammoindex: i32,
    pub activate: f32,
    pub reload: f32,
    pub spinup: f32,
    pub spindown: f32,
    pub proj: ProjectileInfo,
}

impl Default for WeaponInfo {
    fn default() -> Self {
        WeaponInfo {
            valid: 0,
            number: 0,
            name: [0; MAX_STRINGFIELD],
            model: [0; MAX_STRINGFIELD],
            level: 0,
            weaponindex: 0,
            flags: 0,
            projectile: [0; MAX_STRINGFIELD],
            numprojectiles: 0,
            hspread: 0.0,
            vspread: 0.0,
            speed: 0.0,
            acceleration: 0.0,
            recoil: Vec3::default(),
            offset: Vec3::default(),
            angleoffset: Vec3::default(),
            extrazvelocity: 0.0,
            ammoamount: 0,
            ammoindex: 0,
            activate: 0.0,
            reload: 0.0,
            spinup: 0.0,
            spindown: 0.0,
            proj: ProjectileInfo::default(),
        }
    }
}

// SAFETY: repr(C) aggregates of i32/f32/u8 arrays with no padding (all
// members are 4-byte multiples or byte arrays of 80), valid for any bits.
unsafe impl Pod for ProjectileInfo {}
unsafe impl Pod for WeaponInfo {}

const _: () = assert!(size_of::<ProjectileInfo>() == 208);
const _: () = assert!(size_of::<WeaponInfo>() == 552);

/// `weaponinfo_fields`.
static WEAPONINFO_STRUCT: StructDef = StructDef {
    fields: &[
        FieldDef::new("number", FT_INT),
        FieldDef::new("name", FT_STRING),
        FieldDef::new("level", FT_INT),
        FieldDef::new("model", FT_STRING),
        FieldDef::new("weaponindex", FT_INT),
        FieldDef::new("flags", FT_INT),
        FieldDef::new("projectile", FT_STRING),
        FieldDef::new("numprojectiles", FT_INT),
        FieldDef::new("hspread", FT_FLOAT),
        FieldDef::new("vspread", FT_FLOAT),
        FieldDef::new("speed", FT_FLOAT),
        FieldDef::new("acceleration", FT_FLOAT),
        FieldDef::array("recoil", FT_FLOAT, 3),
        FieldDef::array("offset", FT_FLOAT, 3),
        FieldDef::array("angleoffset", FT_FLOAT, 3),
        FieldDef::new("extrazvelocity", FT_FLOAT),
        FieldDef::new("ammoamount", FT_INT),
        FieldDef::new("ammoindex", FT_INT),
        FieldDef::new("activate", FT_FLOAT),
        FieldDef::new("reload", FT_FLOAT),
        FieldDef::new("spinup", FT_FLOAT),
        FieldDef::new("spindown", FT_FLOAT),
    ],
};

/// `projectileinfo_fields`.
static PROJECTILEINFO_STRUCT: StructDef = StructDef {
    fields: &[
        FieldDef::new("name", FT_STRING),
        FieldDef::new("model", FT_STRING),
        FieldDef::new("flags", FT_INT),
        FieldDef::new("gravity", FT_FLOAT),
        FieldDef::new("damage", FT_INT),
        FieldDef::new("radius", FT_FLOAT),
        FieldDef::new("visdamage", FT_INT),
        FieldDef::new("damagetype", FT_INT),
        FieldDef::new("healthinc", FT_INT),
        FieldDef::new("push", FT_FLOAT),
        FieldDef::new("detonation", FT_FLOAT),
        FieldDef::new("bounce", FT_FLOAT),
        FieldDef::new("bouncefric", FT_FLOAT),
        FieldDef::new("bouncestop", FT_FLOAT),
    ],
};

fn weapon_from_struct(v: &StructValue) -> WeaponInfo {
    let mut w = WeaponInfo { number: v.int_or("number", 0), ..Default::default() };
    set_field(&mut w.name, &v.string_or("name", ""));
    w.level = v.int_or("level", 0);
    set_field(&mut w.model, &v.string_or("model", ""));
    w.weaponindex = v.int_or("weaponindex", 0);
    w.flags = v.int_or("flags", 0);
    set_field(&mut w.projectile, &v.string_or("projectile", ""));
    w.numprojectiles = v.int_or("numprojectiles", 0);
    w.hspread = v.float_or("hspread", 0.0);
    w.vspread = v.float_or("vspread", 0.0);
    w.speed = v.float_or("speed", 0.0);
    w.acceleration = v.float_or("acceleration", 0.0);
    v.floats_into("recoil", &mut w.recoil.0);
    v.floats_into("offset", &mut w.offset.0);
    v.floats_into("angleoffset", &mut w.angleoffset.0);
    w.extrazvelocity = v.float_or("extrazvelocity", 0.0);
    w.ammoamount = v.int_or("ammoamount", 0);
    w.ammoindex = v.int_or("ammoindex", 0);
    w.activate = v.float_or("activate", 0.0);
    w.reload = v.float_or("reload", 0.0);
    w.spinup = v.float_or("spinup", 0.0);
    w.spindown = v.float_or("spindown", 0.0);
    w
}

/// ioq3 fix: the projectile `model` is stored in the projectile's own
/// field (retail used the weapon struct's offset for it).
fn projectile_from_struct(v: &StructValue) -> ProjectileInfo {
    let mut p = ProjectileInfo::default();
    set_field(&mut p.name, &v.string_or("name", ""));
    set_field(&mut p.model, &v.string_or("model", ""));
    p.flags = v.int_or("flags", 0);
    p.gravity = v.float_or("gravity", 0.0);
    p.damage = v.int_or("damage", 0);
    p.radius = v.float_or("radius", 0.0);
    p.visdamage = v.int_or("visdamage", 0);
    p.damagetype = v.int_or("damagetype", 0);
    p.healthinc = v.int_or("healthinc", 0);
    p.push = v.float_or("push", 0.0);
    p.detonation = v.float_or("detonation", 0.0);
    p.bounce = v.float_or("bounce", 0.0);
    p.bouncefric = v.float_or("bouncefric", 0.0);
    p.bouncestop = v.float_or("bouncestop", 0.0);
    p
}

/// `weaponconfig_t`.
#[derive(Debug, Clone, Default)]
pub struct WeaponConfig {
    /// `max_weaponinfo` entries, indexed by weapon number (C `numweapons`
    /// is the table size); `valid` marks the defined ones.
    pub weaponinfo: Vec<WeaponInfo>,
    pub projectileinfo: Vec<ProjectileInfo>,
}

/// `bot_weaponstate_t`.
#[derive(Debug, Clone, Default)]
pub struct BotWeaponState {
    /// Slot of the weapon weights in `Botlib::weights`.
    pub weaponweightconfig: Option<usize>,
    /// Weight index per weapon number (-1 if the weapon has none).
    pub weaponweightindex: Vec<i32>,
}

/// The weapon configuration and states (`weaponconfig`,
/// `botweaponstates`; index 0 unused).
pub struct WeaponState {
    pub config: Option<WeaponConfig>,
    states: Vec<Option<BotWeaponState>>,
}

impl Default for WeaponState {
    fn default() -> Self {
        WeaponState { config: None, states: vec![None; MAX_CLIENTS + 1] }
    }
}

impl WeaponState {
    /// `BotWeaponStateFromHandle`. ioq3 fix: the messages say "weapon
    /// state" (retail said "move state").
    fn by_handle(&self, handle: i32) -> Option<&BotWeaponState> {
        if handle <= 0 || handle as usize > MAX_CLIENTS {
            bot_print!(PRT_FATAL, "weapon state handle {} out of range\n", handle);
            return None;
        }
        let ws = self.states[handle as usize].as_ref();
        if ws.is_none() {
            bot_print!(PRT_FATAL, "invalid weapon state {}\n", handle);
        }
        ws
    }

    /// `BotValidWeaponNumber`. Also false (C crashed) without a config.
    fn valid_weapon_number(&self, weaponnum: i32) -> bool {
        let num = self.config.as_ref().map_or(0, |c| c.weaponinfo.len());
        if weaponnum <= 0 || weaponnum as usize > num {
            bot_print!(PRT_ERROR, "weapon number out of range\n");
            return false;
        }
        true
    }
}

/// `LoadWeaponConfig`: parses `botfiles/<filename>`; `None` (with an
/// error printed) on failure.
fn load_weapon_config(
    imp: &mut dyn BotImport,
    filename: &str,
    max_weaponinfo: usize,
    max_projectileinfo: usize,
) -> Option<WeaponConfig> {
    // ioq3 fix: the path is cut to MAX_QPATH with a terminator
    let path: String = filename.chars().take(63).collect();
    crate::precomp::set_base_folder(crate::ai::weight::BOTFILESBASEFOLDER);
    let Some(mut source) = Source::load_file(imp, &path) else {
        bot_print!(PRT_ERROR, "couldn't load {}\n", path);
        return None;
    };
    let mut wc = WeaponConfig { weaponinfo: vec![WeaponInfo::default(); max_weaponinfo], projectileinfo: Vec::new() };
    while let Some(token) = source.read_token(imp) {
        match token.string.as_str() {
            "weaponinfo" => {
                let v = read_structure(&mut source, imp, &WEAPONINFO_STRUCT)?;
                let w = weapon_from_struct(&v);
                if w.number < 0 || w.number as usize >= max_weaponinfo {
                    bot_print!(PRT_ERROR, "weapon info number {} out of range in {}\n", w.number, path);
                    return None;
                }
                wc.weaponinfo[w.number as usize] = WeaponInfo { valid: 1, ..w };
            }
            "projectileinfo" => {
                if wc.projectileinfo.len() >= max_projectileinfo {
                    bot_print!(PRT_ERROR, "more than {} projectiles defined in {}\n", max_projectileinfo, path);
                    return None;
                }
                let v = read_structure(&mut source, imp, &PROJECTILEINFO_STRUCT)?;
                wc.projectileinfo.push(projectile_from_struct(&v));
            }
            other => {
                bot_print!(PRT_ERROR, "unknown definition {} in {}\n", other, path);
                return None;
            }
        }
    }
    // attach each weapon's projectile
    for (i, w) in wc.weaponinfo.iter_mut().enumerate() {
        if w.valid == 0 {
            continue;
        }
        if w.name[0] == 0 {
            bot_print!(PRT_ERROR, "weapon {} has no name in {}\n", i, path);
            return None;
        }
        if w.projectile[0] == 0 {
            bot_print!(PRT_ERROR, "weapon {} has no projectile in {}\n", field_str(&w.name), path);
            return None;
        }
        match wc.projectileinfo.iter().find(|p| field_str(&p.name) == field_str(&w.projectile)) {
            Some(p) => w.proj = *p,
            None => {
                bot_print!(PRT_ERROR, "weapon {} uses undefined projectile in {}\n", field_str(&w.name), path);
                return None;
            }
        }
    }
    if wc.weaponinfo.is_empty() {
        bot_print!(PRT_WARNING, "no weapon info loaded\n");
    }
    bot_print!(PRT_MESSAGE, "loaded {}\n", path);
    Some(wc)
}

impl Botlib {
    /// `BotFreeWeaponWeights`.
    fn bot_free_weapon_weights(&mut self, weaponstate: i32) {
        if self.weapon.by_handle(weaponstate).is_none() {
            return;
        }
        let ws = self.weapon.states[weaponstate as usize].as_mut().expect("checked");
        let cfg = ws.weaponweightconfig.take();
        ws.weaponweightindex.clear();
        if let Some(idx) = cfg {
            self.free_weight_config(idx);
        }
    }

    /// `BotLoadWeaponWeights`: loads the weapon weights `filename` for a
    /// weapon state. Returns a `BLERR_*` code.
    pub fn bot_load_weapon_weights(&mut self, imp: &mut dyn BotImport, weaponstate: i32, filename: &str) -> i32 {
        if self.weapon.by_handle(weaponstate).is_none() {
            return BLERR_CANNOTLOADWEAPONWEIGHTS;
        }
        self.bot_free_weapon_weights(weaponstate);
        let Some(idx) = self.read_weight_config(imp, filename) else {
            bot_print!(PRT_FATAL, "couldn't load weapon config {}\n", filename);
            return BLERR_CANNOTLOADWEAPONWEIGHTS;
        };
        self.weapon.states[weaponstate as usize].as_mut().expect("checked").weaponweightconfig = Some(idx);
        let Some(wc) = &self.weapon.config else { return BLERR_CANNOTLOADWEAPONCONFIG };
        // `WeaponWeightIndex`
        let wwc = self.weight_config(idx);
        let index = wc.weaponinfo.iter().map(|w| find_fuzzy_weight(wwc, field_str(&w.name))).collect();
        self.weapon.states[weaponstate as usize].as_mut().expect("checked").weaponweightindex = index;
        BLERR_NOERROR
    }

    /// `BotGetWeaponInfo`: the definition of weapon number `weapon`.
    pub fn bot_get_weapon_info(&self, weaponstate: i32, weapon: i32) -> Option<WeaponInfo> {
        if !self.weapon.valid_weapon_number(weapon) {
            return None;
        }
        self.weapon.by_handle(weaponstate)?;
        self.weapon.config.as_ref().and_then(|c| c.weaponinfo.get(weapon as usize)).copied()
    }

    /// `BotChooseBestFightWeapon`: the weapon number with the highest
    /// weight for `inventory` (0 if none weighs above 0).
    pub fn bot_choose_best_fight_weapon(&self, weaponstate: i32, inventory: &[i32]) -> i32 {
        let Some(ws) = self.weapon.by_handle(weaponstate) else { return 0 };
        let Some(wc) = &self.weapon.config else { return 0 };
        let Some(idx) = ws.weaponweightconfig else { return 0 };
        let wwc = self.weight_config(idx);
        let mut bestweight = 0.0;
        let mut bestweapon = 0;
        for (i, w) in wc.weaponinfo.iter().enumerate() {
            if w.valid == 0 {
                continue;
            }
            let index = ws.weaponweightindex.get(i).copied().unwrap_or(-1);
            if index < 0 {
                continue;
            }
            let weight = fuzzy_weight(inventory, wwc, index);
            if weight > bestweight {
                bestweight = weight;
                bestweapon = i as i32;
            }
        }
        bestweapon
    }

    /// `BotResetWeaponState`: nothing to reset (the weights are kept);
    /// ioq3 made it empty too.
    pub fn bot_reset_weapon_state(&mut self, weaponstate: i32) {
        let _ = self.weapon.by_handle(weaponstate);
    }

    /// `BotAllocWeaponState`: a new weapon state handle, 0 if all are used.
    pub fn bot_alloc_weapon_state(&mut self) -> i32 {
        match self.weapon.states.iter().skip(1).position(Option::is_none) {
            Some(i) => {
                self.weapon.states[i + 1] = Some(BotWeaponState::default());
                (i + 1) as i32
            }
            None => 0,
        }
    }

    /// `BotFreeWeaponState`.
    pub fn bot_free_weapon_state(&mut self, handle: i32) {
        if self.weapon.by_handle(handle).is_none() {
            return;
        }
        self.bot_free_weapon_weights(handle);
        self.weapon.states[handle as usize] = None;
    }

    /// `BotSetupWeaponAI`: loads the `weaponconfig` libvar's file
    /// (default `weapons.c`). Returns a `BLERR_*` code.
    pub fn bot_setup_weapon_ai(&mut self, imp: &mut dyn BotImport) -> i32 {
        let mut max_weaponinfo = self.libvars.value("max_weaponinfo", "32") as i32;
        if max_weaponinfo < 0 {
            bot_print!(PRT_ERROR, "max_weaponinfo = {}\n", max_weaponinfo);
            max_weaponinfo = 32;
            self.libvars.set("max_weaponinfo", "32");
        }
        let mut max_projectileinfo = self.libvars.value("max_projectileinfo", "32") as i32;
        if max_projectileinfo < 0 {
            bot_print!(PRT_ERROR, "max_projectileinfo = {}\n", max_projectileinfo);
            max_projectileinfo = 32;
            self.libvars.set("max_projectileinfo", "32");
        }
        let file = self.libvars.string("weaponconfig", "weapons.c");
        self.weapon.config = load_weapon_config(imp, &file, max_weaponinfo as usize, max_projectileinfo as usize);
        if self.weapon.config.is_none() {
            bot_print!(PRT_FATAL, "couldn't load the weapon config\n");
            return BLERR_CANNOTLOADWEAPONCONFIG;
        }
        BLERR_NOERROR
    }

    /// `BotShutdownWeaponAI`.
    pub fn bot_shutdown_weapon_ai(&mut self) {
        self.weapon.config = None;
        for i in 1..=MAX_CLIENTS {
            if self.weapon.states[i].is_some() {
                self.bot_free_weapon_state(i as i32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::file::tests::pak_import;

    // inventory indices (botfiles/inv.h)
    const INVENTORY_GAUNTLET: usize = 4;
    const INVENTORY_SHOTGUN: usize = 5;
    const INVENTORY_MACHINEGUN: usize = 6;
    const INVENTORY_ROCKETLAUNCHER: usize = 8;
    const INVENTORY_RAILGUN: usize = 10;
    const INVENTORY_SHELLS: usize = 15;
    const INVENTORY_BULLETS: usize = 16;
    const INVENTORY_ROCKETS: usize = 21;
    const INVENTORY_SLUGS: usize = 22;

    #[test]
    fn layout() {
        assert_eq!(std::mem::offset_of!(WeaponInfo, projectile), 180);
        assert_eq!(std::mem::offset_of!(WeaponInfo, recoil), 280);
        assert_eq!(std::mem::offset_of!(WeaponInfo, proj), 344);
        let mut w = WeaponInfo { number: 5, ..Default::default() };
        set_field(&mut w.name, "Rocket Launcher");
        let mut buf = vec![0u8; 552];
        assert!(w.write_to(&mut buf));
        assert_eq!(WeaponInfo::read_from(&buf), Some(w));
    }

    #[test]
    fn retail_weapons() {
        let Some(mut imp) = pak_import() else { return };
        let mut bl = Botlib::default();
        assert_eq!(bl.bot_setup_weapon_ai(&mut imp), BLERR_NOERROR);
        let ws = bl.bot_alloc_weapon_state();
        assert_eq!(ws, 1);
        assert_eq!(bl.bot_load_weapon_weights(&mut imp, ws, "bots/sarge_w.c"), BLERR_NOERROR);
        let rl = bl.bot_get_weapon_info(ws, 5).unwrap();
        assert_eq!(field_str(&rl.name), "Rocket Launcher");
        assert_eq!(field_str(&rl.proj.name), "rocket");
        assert_eq!(rl.speed, 900.0);
        assert!(rl.proj.damagetype & DAMAGETYPE_RADIAL != 0);
        assert!(bl.bot_get_weapon_info(ws, 0).is_none());

        let mut inv = [0i32; 256];
        inv[INVENTORY_GAUNTLET] = 1;
        assert_eq!(field_str(&bl.bot_get_weapon_info(ws, 1).unwrap().name), "Gauntlet");
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 1);
        inv[INVENTORY_MACHINEGUN] = 1;
        inv[INVENTORY_BULLETS] = 100;
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 2);
        // a rocket launcher with rockets beats the machinegun
        inv[INVENTORY_ROCKETLAUNCHER] = 1;
        inv[INVENTORY_ROCKETS] = 10;
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 5);
        // without ammo it is ignored
        inv[INVENTORY_ROCKETS] = 0;
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 2);
        // sarge loves his shotgun
        inv[INVENTORY_SHOTGUN] = 1;
        inv[INVENTORY_SHELLS] = 10;
        inv[INVENTORY_RAILGUN] = 1;
        inv[INVENTORY_SLUGS] = 10;
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 3);

        bl.bot_free_weapon_state(ws);
        assert_eq!(bl.bot_choose_best_fight_weapon(ws, &inv), 0);
        bl.bot_shutdown_weapon_ai();
        crate::precomp::set_base_folder("");
    }
}
