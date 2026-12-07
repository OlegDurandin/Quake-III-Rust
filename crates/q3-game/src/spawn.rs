//! Spawning entities from the map's entity string (port of
//! `code/game/g_spawn.c`).

use q3_bg::{
    BG_ITEMLIST, CS_GAME_VERSION, CS_LEVEL_START_TIME, CS_MESSAGE, CS_MOTD, CS_MUSIC, CS_WARMUP, GAME_VERSION,
    ET_MOVER, GT_FFA, GT_MAX_GAME_TYPE, GT_SINGLE_PLAYER, GT_TEAM,
};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD};
use q3_shared::math::Vec3;
use q3_shared::strings::{atof, atoi};

use crate::game::Game;
use crate::local::{MAX_SPAWN_VARS, MAX_SPAWN_VARS_CHARS};
use crate::utils::{g_free_entity, g_spawn};
use crate::{GameImport, Q3Result};

/// g_spawn.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `void (*spawn)(gentity_t *ent)` of `spawn_t`.
pub type SpawnFn = fn(&mut Game, &mut dyn GameImport, usize) -> Q3Result<()>;

/// `G_SpawnString`: the value of `key` among the current spawn variables
/// (case-insensitive), or `default`; true if present.
pub fn g_spawn_string(g: &Game, key: &str, default: &str) -> (bool, String) {
    // C: if ( !level.spawning ) the default is used (the G_Error is
    // commented out); the variables are searched anyway
    for (k, v) in &g.level.spawn_vars {
        if k.eq_ignore_ascii_case(key) {
            return (true, v.clone());
        }
    }
    (false, default.to_owned())
}

/// `G_SpawnFloat`.
pub fn g_spawn_float(g: &Game, key: &str, default: &str) -> (bool, f32) {
    let (present, s) = g_spawn_string(g, key, default);
    (present, atof(&s))
}

/// `G_SpawnInt`.
pub fn g_spawn_int(g: &Game, key: &str, default: &str) -> (bool, i32) {
    let (present, s) = g_spawn_string(g, key, default);
    (present, atoi(&s))
}

/// `sscanf( s, "%f %f %f", ... )`: as many components as parse; the rest
/// stay as they were in `out`.
pub fn scan_vector(s: &str, out: &mut Vec3) {
    for (i, t) in s.split_whitespace().take(3).enumerate() {
        // %f stops at the first non-number; a token that doesn't start
        // with a number ends the scan
        let b = t.as_bytes();
        let starts_number = b.first().is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'));
        if !starts_number {
            return;
        }
        out[i] = atof(t);
    }
}

/// `G_SpawnVector`.
pub fn g_spawn_vector(g: &Game, key: &str, default: &str) -> (bool, Vec3) {
    let (present, s) = g_spawn_string(g, key, default);
    let mut v = Vec3::ZERO;
    scan_vector(&s, &mut v);
    (present, v)
}

/// `spawns[]`: classname → spawn function.
static SPAWNS: &[(&str, SpawnFn)] = &[
    // info entities don't do anything at all, but provide positional
    // information for things controlled by other processes
    ("info_player_start", crate::client::sp_info_player_start),
    ("info_player_deathmatch", crate::client::sp_info_player_deathmatch),
    ("info_player_intermission", crate::client::sp_info_player_intermission),
    ("info_null", crate::misc::sp_info_null),
    ("info_notnull", crate::misc::sp_info_notnull), // use target_position instead
    ("info_camp", crate::misc::sp_info_camp),
    ("func_plat", crate::mover::sp_func_plat),
    ("func_button", crate::mover::sp_func_button),
    ("func_door", crate::mover::sp_func_door),
    ("func_static", crate::mover::sp_func_static),
    ("func_rotating", crate::mover::sp_func_rotating),
    ("func_bobbing", crate::mover::sp_func_bobbing),
    ("func_pendulum", crate::mover::sp_func_pendulum),
    ("func_train", crate::mover::sp_func_train),
    ("func_group", crate::misc::sp_info_null),
    ("func_timer", crate::trigger::sp_func_timer), // rename trigger_timer?
    // Triggers are brush objects that cause an effect when contacted by a
    // living player, usually involving firing targets. While almost
    // everything could be done with a single trigger class and different
    // targets, triggered effects could not be client side predicted (push
    // and teleport).
    ("trigger_always", crate::trigger::sp_trigger_always),
    ("trigger_multiple", crate::trigger::sp_trigger_multiple),
    ("trigger_push", crate::trigger::sp_trigger_push),
    ("trigger_teleport", crate::trigger::sp_trigger_teleport),
    ("trigger_hurt", crate::trigger::sp_trigger_hurt),
    // targets perform no action by themselves, but must be triggered by
    // another entity
    ("target_give", crate::target::sp_target_give),
    ("target_remove_powerups", crate::target::sp_target_remove_powerups),
    ("target_delay", crate::target::sp_target_delay),
    ("target_speaker", crate::target::sp_target_speaker),
    ("target_print", crate::target::sp_target_print),
    ("target_laser", crate::target::sp_target_laser),
    ("target_score", crate::target::sp_target_score),
    ("target_teleporter", crate::target::sp_target_teleporter),
    ("target_relay", crate::target::sp_target_relay),
    ("target_kill", crate::target::sp_target_kill),
    ("target_position", crate::target::sp_target_position),
    ("target_location", crate::target::sp_target_location),
    ("target_push", crate::trigger::sp_target_push),
    ("light", crate::misc::sp_light),
    ("path_corner", crate::mover::sp_path_corner),
    ("misc_teleporter_dest", crate::misc::sp_misc_teleporter_dest),
    ("misc_model", crate::misc::sp_misc_model),
    ("misc_portal_surface", crate::misc::sp_misc_portal_surface),
    ("misc_portal_camera", crate::misc::sp_misc_portal_camera),
    ("shooter_rocket", crate::misc::sp_shooter_rocket),
    ("shooter_grenade", crate::misc::sp_shooter_grenade),
    ("shooter_plasma", crate::misc::sp_shooter_plasma),
    ("team_CTF_redplayer", crate::team::sp_team_ctf_redplayer),
    ("team_CTF_blueplayer", crate::team::sp_team_ctf_blueplayer),
    ("team_CTF_redspawn", crate::team::sp_team_ctf_redspawn),
    ("team_CTF_bluespawn", crate::team::sp_team_ctf_bluespawn),
    ("item_botroam", sp_item_botroam),
];

/// `SP_item_botroam`: only for the bots (the botlib reads it from the BSP).
pub fn sp_item_botroam(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `G_CallSpawn`: finds the spawn function for the entity and calls it;
/// false if not found.
pub fn g_call_spawn(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<bool> {
    if g.ents[ent].classname.is_empty() {
        imp.print("G_CallSpawn: NULL classname\n");
        return Ok(false);
    }

    // check item spawn functions
    for item in BG_ITEMLIST[1..].iter().take_while(|it| it.classname.is_some()) {
        if item.classname == Some(g.ents[ent].classname.as_str()) {
            crate::items::g_spawn_item(g, imp, ent, item)?;
            return Ok(true);
        }
    }

    // check normal spawn functions
    if let Some(&(_, spawn)) = SPAWNS.iter().find(|(name, _)| *name == g.ents[ent].classname) {
        spawn(g, imp, ent)?;
        return Ok(true);
    }
    imp.print(&format!("{} doesn't have a spawn function\n", g.ents[ent].classname));
    Ok(false)
}

/// `G_NewString`: a copy of the string with `\n` turned into real
/// linefeeds, so message texts can be multi-line.
pub fn g_new_string(string: &str) -> String {
    let mut out = String::with_capacity(string.len());
    let mut chars = string.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(_) => out.push('\\'),
                // a trailing backslash: C copies it (and the terminator)
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `fieldtype_t` (the kinds the retail table uses; `F_GSTRING`,
/// `F_ENTITY`, `F_ITEM` and `F_CLIENT` are never used by it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    /// `F_INT`.
    Int,
    /// `F_FLOAT`.
    Float,
    /// `F_LSTRING`: string on disk, allocated copy in memory.
    LString,
    /// `F_VECTOR`.
    Vector,
    /// `F_ANGLEHACK`: a single yaw value.
    AngleHack,
    /// `F_IGNORE`.
    Ignore,
}

/// The `gentity_t` member a field writes (C: `FOFS()` offset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldOfs {
    Classname,
    Origin,
    Model,
    Model2,
    Spawnflags,
    Speed,
    Target,
    Targetname,
    Message,
    Team,
    Wait,
    Random,
    Count,
    Health,
    /// `0` (an ignored field).
    None,
    Damage,
    Angles,
    TargetShaderName,
    TargetShaderNewName,
}

/// `field_t`.
#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub ofs: FieldOfs,
    pub ty: FieldType,
}

/// `fields[]`: the keys parsed into entity members.
pub static FIELDS: &[Field] = &[
    Field { name: "classname", ofs: FieldOfs::Classname, ty: FieldType::LString },
    Field { name: "origin", ofs: FieldOfs::Origin, ty: FieldType::Vector },
    Field { name: "model", ofs: FieldOfs::Model, ty: FieldType::LString },
    Field { name: "model2", ofs: FieldOfs::Model2, ty: FieldType::LString },
    Field { name: "spawnflags", ofs: FieldOfs::Spawnflags, ty: FieldType::Int },
    Field { name: "speed", ofs: FieldOfs::Speed, ty: FieldType::Float },
    Field { name: "target", ofs: FieldOfs::Target, ty: FieldType::LString },
    Field { name: "targetname", ofs: FieldOfs::Targetname, ty: FieldType::LString },
    Field { name: "message", ofs: FieldOfs::Message, ty: FieldType::LString },
    Field { name: "team", ofs: FieldOfs::Team, ty: FieldType::LString },
    Field { name: "wait", ofs: FieldOfs::Wait, ty: FieldType::Float },
    Field { name: "random", ofs: FieldOfs::Random, ty: FieldType::Float },
    Field { name: "count", ofs: FieldOfs::Count, ty: FieldType::Int },
    Field { name: "health", ofs: FieldOfs::Health, ty: FieldType::Int },
    Field { name: "light", ofs: FieldOfs::None, ty: FieldType::Ignore },
    Field { name: "dmg", ofs: FieldOfs::Damage, ty: FieldType::Int },
    Field { name: "angles", ofs: FieldOfs::Angles, ty: FieldType::Vector },
    Field { name: "angle", ofs: FieldOfs::Angles, ty: FieldType::AngleHack },
    Field { name: "targetShaderName", ofs: FieldOfs::TargetShaderName, ty: FieldType::LString },
    Field { name: "targetShaderNewName", ofs: FieldOfs::TargetShaderNewName, ty: FieldType::LString },
];

/// The string member of entity `ent` a `F_LSTRING` field writes.
fn string_field(g: &mut Game, ent: usize, ofs: FieldOfs) -> Option<&mut Option<String>> {
    let e = &mut g.ents[ent];
    Some(match ofs {
        FieldOfs::Model => &mut e.model,
        FieldOfs::Model2 => &mut e.model2,
        FieldOfs::Target => &mut e.target,
        FieldOfs::Targetname => &mut e.targetname,
        FieldOfs::Message => &mut e.message,
        FieldOfs::Team => &mut e.team,
        FieldOfs::TargetShaderName => &mut e.target_shader_name,
        FieldOfs::TargetShaderNewName => &mut e.target_shader_new_name,
        _ => return None,
    })
}

/// The vector member of entity `ent` a `F_VECTOR` / `F_ANGLEHACK` field
/// writes.
fn vector_field(imp: &mut dyn GameImport, ent: usize, ofs: FieldOfs) -> Option<&mut Vec3> {
    let e = imp.gentity_mut(ent);
    match ofs {
        FieldOfs::Origin => Some(&mut e.s.origin),
        FieldOfs::Angles => Some(&mut e.s.angles),
        _ => None,
    }
}

/// `G_ParseField`: takes a key/value pair and sets the binary values in a
/// gentity.
pub fn g_parse_field(g: &mut Game, imp: &mut dyn GameImport, key: &str, value: &str, ent: usize) {
    let Some(f) = FIELDS.iter().find(|f| f.name.eq_ignore_ascii_case(key)) else {
        return;
    };
    match f.ty {
        FieldType::LString => {
            if f.ofs == FieldOfs::Classname {
                g.ents[ent].classname = g_new_string(value);
            } else if let Some(s) = string_field(g, ent, f.ofs) {
                *s = Some(g_new_string(value));
            }
        }
        FieldType::Vector => {
            // sscanf( value, "%f %f %f", ... ): unparsed components keep
            // their value (C leaves them uninitialized)
            if let Some(v) = vector_field(imp, ent, f.ofs) {
                let mut vec = *v;
                scan_vector(value, &mut vec);
                *v = vec;
            }
        }
        FieldType::Int => {
            let n = atoi(value);
            let e = &mut g.ents[ent];
            match f.ofs {
                FieldOfs::Spawnflags => e.spawnflags = n,
                FieldOfs::Count => e.count = n,
                FieldOfs::Health => e.health = n,
                FieldOfs::Damage => e.damage = n,
                _ => {}
            }
        }
        FieldType::Float => {
            let v = atof(value);
            let e = &mut g.ents[ent];
            match f.ofs {
                FieldOfs::Speed => e.speed = v,
                FieldOfs::Wait => e.wait = v,
                FieldOfs::Random => e.random = v,
                _ => {}
            }
        }
        FieldType::AngleHack => {
            let v = atof(value);
            if let Some(a) = vector_field(imp, ent, f.ofs) {
                *a = Vec3::new(0.0, v, 0.0);
            }
        }
        FieldType::Ignore => {}
    }
}

/// `gametypeNames` of `G_SpawnGEntityFromSpawnVars`.
const GAMETYPE_NAMES: [&str; 9] =
    ["ffa", "tournament", "single", "team", "ctf", "oneflag", "obelisk", "harvester", "teamtournament"];

/// ioq3's `ADJUST_AREAPORTAL()`: a mover removed at spawn opens its area
/// portal, so it doesn't leave the areas behind it closed off.
fn adjust_areaportal(imp: &mut dyn GameImport, ent: usize) {
    if imp.gentity(ent).s.e_type == ET_MOVER {
        imp.link_entity(ent);
        imp.adjust_area_portal_state(ent, true);
    }
}

/// `G_SpawnGEntityFromSpawnVars`: spawn an entity and fill in all of the
/// level fields from `level.spawn_vars`, then call the class specific
/// spawn function.
///
/// ioq3 fix: entities removed here open their area portal first
/// (`ADJUST_AREAPORTAL`).
pub fn g_spawn_gentity_from_spawn_vars(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // get the next free entity
    let ent = g_spawn(g, imp)?;

    let vars = g.level.spawn_vars.clone();
    for (k, v) in &vars {
        g_parse_field(g, imp, k, v, ent);
    }

    // check for "notsingle" flag
    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER && g_spawn_int(g, "notsingle", "0").1 != 0 {
        adjust_areaportal(imp, ent);
        g_free_entity(g, imp, ent);
        return Ok(());
    }
    // check for "notteam" flag (GT_FFA, GT_TOURNAMENT, GT_SINGLE_PLAYER)
    if g.cv.g_gametype.integer >= GT_TEAM {
        if g_spawn_int(g, "notteam", "0").1 != 0 {
            adjust_areaportal(imp, ent);
            g_free_entity(g, imp, ent);
            return Ok(());
        }
    } else if g_spawn_int(g, "notfree", "0").1 != 0 {
        adjust_areaportal(imp, ent);
        g_free_entity(g, imp, ent);
        return Ok(());
    }

    if g_spawn_int(g, "notq3a", "0").1 != 0 {
        adjust_areaportal(imp, ent);
        g_free_entity(g, imp, ent);
        return Ok(());
    }

    let (present, value) = g_spawn_string(g, "gametype", "");
    if present {
        let gt = g.cv.g_gametype.integer;
        if (GT_FFA..GT_MAX_GAME_TYPE).contains(&gt) && !value.contains(GAMETYPE_NAMES[gt as usize]) {
            adjust_areaportal(imp, ent);
            g_free_entity(g, imp, ent);
            return Ok(());
        }
    }

    // move editor origin to pos
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = e.s.origin;
    e.r.current_origin = e.s.origin;

    // if we didn't get a classname, don't bother spawning anything
    if !g_call_spawn(g, imp, ent)? {
        adjust_areaportal(imp, ent);
        g_free_entity(g, imp, ent);
    }
    Ok(())
}

/// `G_AddSpawnVarToken`: accounts for the `MAX_SPAWN_VARS_CHARS` limit
/// (ioq3: the error names that constant).
fn g_add_spawn_var_token(g: &mut Game, imp: &mut dyn GameImport, string: &str) -> Q3Result<String> {
    let l = q3_shared::latin1::encode(string).len();
    if g.level.num_spawn_var_chars + l + 1 > MAX_SPAWN_VARS_CHARS {
        return Err(imp.error("G_AddSpawnVarToken: MAX_SPAWN_VARS_CHARS"));
    }
    g.level.num_spawn_var_chars += l + 1;
    Ok(string.to_owned())
}

/// `G_ParseSpawnVars`: parses a brace bounded set of key / value pairs out
/// of the level's entity string into `level.spawn_vars`. False at the end
/// of the string.
pub fn g_parse_spawn_vars(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<bool> {
    g.level.spawn_vars.clear();
    g.level.num_spawn_var_chars = 0;

    // parse the opening brace
    let Some(token) = imp.get_entity_token() else {
        // end of spawn string
        return Ok(false);
    };
    if !token.starts_with('{') {
        return Err(imp.error(&format!("G_ParseSpawnVars: found {token} when expecting {{")));
    }

    // go through all the key / value pairs
    loop {
        // parse key
        let Some(keyname) = imp.get_entity_token() else {
            return Err(imp.error("G_ParseSpawnVars: EOF without closing brace"));
        };
        if keyname.starts_with('}') {
            break;
        }

        // parse value
        let Some(token) = imp.get_entity_token() else {
            return Err(imp.error("G_ParseSpawnVars: EOF without closing brace"));
        };
        if token.starts_with('}') {
            return Err(imp.error("G_ParseSpawnVars: closing brace without data"));
        }
        if g.level.spawn_vars.len() == MAX_SPAWN_VARS {
            return Err(imp.error("G_ParseSpawnVars: MAX_SPAWN_VARS"));
        }
        let k = g_add_spawn_var_token(g, imp, &keyname)?;
        let v = g_add_spawn_var_token(g, imp, &token)?;
        g.level.spawn_vars.push((k, v));
    }
    Ok(true)
}

/// `SP_worldspawn`: every map should have exactly one worldspawn
/// ("music", "gravity", "message").
///
/// ioq3 fix: the world entity gets no owner, and the `ENTITYNUM_NONE`
/// slot is set up as "nothing".
pub fn sp_worldspawn(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    let (_, s) = g_spawn_string(g, "classname", "");
    if !s.eq_ignore_ascii_case("worldspawn") {
        return Err(imp.error("SP_worldspawn: The first entity isn't 'worldspawn'"));
    }

    // make some data visible to connecting client
    imp.set_configstring(CS_GAME_VERSION, GAME_VERSION);

    imp.set_configstring(CS_LEVEL_START_TIME, &g.level.start_time.to_string());

    let (_, s) = g_spawn_string(g, "music", "");
    imp.set_configstring(CS_MUSIC, &s);

    let (_, s) = g_spawn_string(g, "message", "");
    imp.set_configstring(CS_MESSAGE, &s); // map specific message

    imp.set_configstring(CS_MOTD, &g.cv.g_motd.string); // message of the day

    let (_, s) = g_spawn_string(g, "gravity", "800");
    imp.cvar_set("g_gravity", &s);

    let (_, s) = g_spawn_string(g, "enableDust", "0");
    imp.cvar_set("g_enableDust", &s);

    let (_, s) = g_spawn_string(g, "enableBreath", "0");
    imp.cvar_set("g_enableBreath", &s);

    let world = ENTITYNUM_WORLD as usize;
    imp.gentity_mut(world).s.number = ENTITYNUM_WORLD;
    imp.gentity_mut(world).r.owner_num = ENTITYNUM_NONE;
    g.ents[world].classname = "worldspawn".to_owned();

    let none = ENTITYNUM_NONE as usize;
    imp.gentity_mut(none).s.number = ENTITYNUM_NONE;
    imp.gentity_mut(none).r.owner_num = ENTITYNUM_NONE;
    g.ents[none].classname = "nothing".to_owned();

    // see if we want a warmup time
    imp.set_configstring(CS_WARMUP, "");
    if g.cv.g_restarted.integer != 0 {
        imp.cvar_set("g_restarted", "0");
        g.level.warmup_time = 0;
    } else if g.cv.g_do_warmup.integer != 0 {
        // Turn it on
        g.level.warmup_time = -1;
        imp.set_configstring(CS_WARMUP, &g.level.warmup_time.to_string());
        crate::main::g_log_printf(g, imp, "Warmup:\n");
    }
    Ok(())
}

/// `G_SpawnEntitiesFromString`: parses textual entity definitions out of
/// the entity string and spawns gentities.
pub fn g_spawn_entities_from_string(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // allow calls to G_Spawn*()
    g.level.spawning = true;
    g.level.spawn_vars.clear();

    // the worldspawn is not an actual entity, but it still has a "spawn"
    // function to perform any global setup needed by a level (setting
    // configstrings or cvars, etc)
    if !g_parse_spawn_vars(g, imp)? {
        return Err(imp.error("SpawnEntities: no entities"));
    }
    sp_worldspawn(g, imp)?;

    // parse ents
    while g_parse_spawn_vars(g, imp)? {
        g_spawn_gentity_from_spawn_vars(g, imp)?;
    }

    g.level.spawning = false; // any future calls to G_Spawn*() will be errors
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_string() {
        assert_eq!(g_new_string("a\\nb"), "a\nb");
        assert_eq!(g_new_string("a\\xb"), "a\\b");
        assert_eq!(g_new_string("plain"), "plain");
    }

    #[test]
    fn spawn_vars() {
        let mut g = Game::new();
        g.level.spawn_vars = vec![("Origin".into(), "1 2 3".into()), ("count".into(), "7".into())];
        assert_eq!(g_spawn_vector(&g, "origin", "0 0 0"), (true, Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(g_spawn_int(&g, "COUNT", "0"), (true, 7));
        assert_eq!(g_spawn_float(&g, "wait", "2.5"), (false, 2.5));
        let mut v = Vec3::new(9.0, 9.0, 9.0);
        scan_vector("4 x 6", &mut v);
        assert_eq!(v, Vec3::new(4.0, 9.0, 9.0));
    }
}
