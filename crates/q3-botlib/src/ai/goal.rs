//! Goal AI: level items, long and nearby goal selection, the goal stack
//! and avoid goals.
//!
//! Port of `code/botlib/be_ai_goal.c`. The C globals (`botgoalstates`,
//! `itemconfig`, the level item heap and list, map locations, camp spots,
//! `g_gametype`) live in [`GoalState`], the `goal` field of
//! [`crate::Botlib`].
//!
//! Notes on the port:
//! - The level item list (a doubly linked list over a fixed heap in C) is a
//!   `Vec` in list order: index 0 is the head, new items are inserted at the
//!   front as C prepends them. The heap size (`max_levelitems`) is still a
//!   hard limit, with C's "out of level items" message.
//! - Map locations and camp spots are prepended as in C, so their order
//!   (which `BotGetNextCampSpotGoal` exposes) matches.
//! - A goal state keeps the *index* of its item weight configuration in the
//!   weight module's cache, as C keeps the (shared, cached) pointer returned
//!   by `ReadWeightConfig`. Interbreeding/mutation therefore act on that
//!   shared config, as in C.
//! - `be_interface.h` defines `RANDOMIZE`, so retail uses
//!   `FuzzyWeightUndecided` for item weights; so do we (the randomness lives
//!   in the weight module).
//! - The botlib log (`Log_Write`) is not reachable from here (no log in
//!   [`crate::Botlib`]); its diagnostics are dropped, and the two dump
//!   functions return their text instead.
//! - ioq3 fixes adopted: see the individual functions (goal out-params fully
//!   initialised, NULL checks in interbreeding, message fixes).

use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{CONTENTS_PLAYERCLIP, CONTENTS_SOLID, CONTENTS_WATER};

use crate::aas::bspq3::MAX_EPAIRKEY;
use crate::aasfile::PRESENCE_NORMAL;
use crate::precomp::Source;
use crate::script::{strip_double_quotes, TT_STRING};
use crate::structs::{read_structure, FieldDef, StructDef, StructValue, FT_ARRAY, FT_FLOAT, FT_INT, FT_STRING};
use crate::{
    BotImport, Botlib, BLERR_CANNOTLOADITEMCONFIG, BLERR_CANNOTLOADITEMWEIGHTS, BLERR_NOERROR,
    MAX_CLIENTS, PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING,
};

/// `MAX_AVOIDGOALS`.
pub const MAX_AVOIDGOALS: usize = 256;
/// `MAX_GOALSTACK`.
pub const MAX_GOALSTACK: usize = 8;

// goal flags (`GFL_*`, be_ai_goal.h)
pub const GFL_NONE: i32 = 0;
pub const GFL_ITEM: i32 = 1;
pub const GFL_ROAM: i32 = 2;
pub const GFL_DROPPED: i32 = 4;

/// Shortest time an item goal is avoided after being chosen.
const AVOID_MINIMUM_TIME: f32 = 10.0;
/// Avoid time for items without a respawn time.
const AVOID_DEFAULT_TIME: f32 = 30.0;
/// Avoid time for dropped items.
const AVOID_DROPPED_TIME: f32 = 10.0;
/// `TRAVELTIME_SCALE` (a C double literal).
const TRAVELTIME_SCALE: f64 = 0.01;

// level item flags (`IFL_*`)
/// Not present in free-for-all games.
pub const IFL_NOTFREE: i32 = 1;
/// Not present in team games.
pub const IFL_NOTTEAM: i32 = 2;
/// Not present in single player.
pub const IFL_NOTSINGLE: i32 = 4;
/// Bots never go for it.
pub const IFL_NOTBOT: i32 = 8;
/// An `item_botroam` roam goal.
pub const IFL_ROAM: i32 = 16;

// game types the item flags depend on (`gametype_t`; game specific in C too)
const GT_SINGLE_PLAYER: i32 = 2;
const GT_TEAM: i32 = 3;

/// `ET_ITEM` (`entityType_t`, bg_public.h).
const ET_ITEM: i32 = 2;

/// `bot_goal_t`: a goal as the game sees it. Same layout as the C struct
/// (the game passes it by pointer).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotGoal {
    pub origin: Vec3,
    pub areanum: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub entitynum: i32,
    pub number: i32,
    pub flags: i32,
    pub iteminfo: i32,
}

// SAFETY: repr(C), only f32/i32 fields, no padding, any bit pattern valid.
unsafe impl q3_shared::state::Pod for BotGoal {}

/// `maplocation_t`: a `target_location` entity.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapLocation {
    pub origin: Vec3,
    pub areanum: i32,
    pub name: String,
}

/// `campspot_t`: an `info_camp` entity.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CampSpot {
    pub origin: Vec3,
    pub areanum: i32,
    pub name: String,
    pub range: f32,
    pub weight: f32,
    pub wait: f32,
    pub random: f32,
}

/// `levelitem_t`: an item in the level (from the map, or dropped).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LevelItem {
    /// Number of the level item (goal number).
    pub number: i32,
    /// Index into the item config.
    pub iteminfo: i32,
    /// `IFL_*`.
    pub flags: i32,
    /// Roam weight scale (`item_botroam`).
    pub weight: f32,
    pub origin: Vec3,
    /// Area bots go to for the item.
    pub goalareanum: i32,
    /// Origin to go to within that area.
    pub goalorigin: Vec3,
    /// Entity of the item, 0 if not linked yet.
    pub entitynum: i32,
    /// Time a dropped item disappears, 0 for map items.
    pub timeout: f32,
}

/// `iteminfo_t`: one entry of the item config (`botfiles/items.c`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemInfo {
    /// Entity classname (at most 31 characters, as in C).
    pub classname: String,
    pub name: String,
    pub model: String,
    pub modelindex: i32,
    pub kind: i32,
    /// Index in the inventory.
    pub index: i32,
    pub respawntime: f32,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Index of this entry in the config.
    pub number: i32,
}

/// `iteminfo_fields`.
static ITEMINFO_FIELDS: [FieldDef; 8] = [
    FieldDef::new("name", FT_STRING),
    FieldDef::new("model", FT_STRING),
    FieldDef::new("modelindex", FT_INT),
    FieldDef::new("type", FT_INT),
    FieldDef::new("index", FT_INT),
    FieldDef::new("respawntime", FT_FLOAT),
    FieldDef::array("mins", FT_FLOAT | FT_ARRAY, 3),
    FieldDef::array("maxs", FT_FLOAT | FT_ARRAY, 3),
];

/// `iteminfo_struct`.
static ITEMINFO_STRUCT: StructDef = StructDef { fields: &ITEMINFO_FIELDS };

impl ItemInfo {
    fn from_struct(classname: String, v: &StructValue, number: i32) -> ItemInfo {
        let mut mins = [0.0f32; 3];
        let mut maxs = [0.0f32; 3];
        v.floats_into("mins", &mut mins);
        v.floats_into("maxs", &mut maxs);
        ItemInfo {
            classname,
            name: v.string_or("name", ""),
            model: v.string_or("model", ""),
            modelindex: v.int_or("modelindex", 0),
            kind: v.int_or("type", 0),
            index: v.int_or("index", 0),
            respawntime: v.float_or("respawntime", 0.0),
            mins: Vec3(mins),
            maxs: Vec3(maxs),
            number,
        }
    }
}

/// `itemconfig_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemConfig {
    pub iteminfo: Vec<ItemInfo>,
}

/// `bot_goalstate_t`: the goal state of one bot.
#[derive(Debug, Clone)]
pub struct BotGoalState {
    /// Index of the item weight config in the weight module's cache.
    pub itemweightconfig: Option<usize>,
    /// Fuzzy weight number for each item info (-1: none).
    pub itemweightindex: Vec<i32>,
    /// Client using this goal state.
    pub client: i32,
    /// Last area with reachabilities the bot was in.
    pub lastreachabilityarea: i32,
    /// Goal stack; entry 0 is unused, `goalstacktop` is the top.
    pub goalstack: [BotGoal; MAX_GOALSTACK],
    pub goalstacktop: i32,
    /// Goals (level item numbers) to avoid, and until when.
    pub avoidgoals: [i32; MAX_AVOIDGOALS],
    pub avoidgoaltimes: [f32; MAX_AVOIDGOALS],
}

impl BotGoalState {
    fn new(client: i32) -> Self {
        BotGoalState {
            itemweightconfig: None,
            itemweightindex: Vec::new(),
            client,
            lastreachabilityarea: 0,
            goalstack: [BotGoal::default(); MAX_GOALSTACK],
            goalstacktop: 0,
            avoidgoals: [0; MAX_AVOIDGOALS],
            avoidgoaltimes: [0.0; MAX_AVOIDGOALS],
        }
    }

    /// `BotAddToAvoidGoals`: avoids goal `number` for `avoidtime` seconds
    /// from `now`, refreshing its slot if it has one, else taking the
    /// first expired slot (and doing nothing if every slot is in use).
    pub fn add_to_avoid_goals(&mut self, number: i32, avoidtime: f32, now: f32) {
        if let Some(i) = self.avoidgoals.iter().position(|&g| g == number) {
            self.avoidgoaltimes[i] = now + avoidtime;
            return;
        }
        if let Some(i) = self.avoidgoaltimes.iter().position(|&t| t < now) {
            self.avoidgoals[i] = number;
            self.avoidgoaltimes[i] = now + avoidtime;
        }
    }

    /// The body of `BotAvoidGoalTime`.
    fn avoid_goal_time(&self, number: i32, now: f32) -> f32 {
        for i in 0..MAX_AVOIDGOALS {
            if self.avoidgoals[i] == number && self.avoidgoaltimes[i] >= now {
                return self.avoidgoaltimes[i] - now;
            }
        }
        0.0
    }

    /// The body of `BotPushGoal`; false on overflow.
    fn push_goal(&mut self, goal: &BotGoal) -> bool {
        if self.goalstacktop >= MAX_GOALSTACK as i32 - 1 {
            return false;
        }
        self.goalstacktop += 1;
        self.goalstack[self.goalstacktop as usize] = *goal;
        true
    }
}

/// The goal AI state: the C globals of be_ai_goal.c.
#[derive(Debug, Clone, Default)]
pub struct GoalState {
    /// `botgoalstates[MAX_CLIENTS + 1]`, indexed by handle (0 unused).
    /// Empty until the first allocation.
    pub states: Vec<Option<Box<BotGoalState>>>,
    /// `itemconfig`.
    pub itemconfig: Option<ItemConfig>,
    /// `levelitems`, head first.
    pub levelitems: Vec<LevelItem>,
    /// Size of the C level item heap (`max_levelitems`); 0 until
    /// `BotInitLevelItems`.
    pub max_levelitems: usize,
    /// `numlevelitems`: items found in the map (dropped item numbers start
    /// above it).
    pub numlevelitems: i32,
    /// `maplocations`, head first.
    pub maplocations: Vec<MapLocation>,
    /// `campspots`, head first.
    pub campspots: Vec<CampSpot>,
    /// `g_gametype`.
    pub gametype: i32,
}

/// Truncates `s` to at most `max` bytes (on a character boundary), like a
/// C copy into a buffer of `max + 1` bytes.
fn truncated(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut n = max;
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        s.truncate(n);
    }
    s
}

/// Whether a level item with these flags exists in game type `gametype`.
fn item_in_gametype(gametype: i32, flags: i32) -> bool {
    if gametype == GT_SINGLE_PLAYER {
        flags & IFL_NOTSINGLE == 0
    } else if gametype >= GT_TEAM {
        flags & IFL_NOTTEAM == 0
    } else {
        flags & IFL_NOTFREE == 0
    }
}

impl GoalState {
    /// `BotGoalStateFromHandle`.
    pub fn state_from_handle(&mut self, handle: i32) -> Option<&mut BotGoalState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            bot_print!(PRT_FATAL, "goal state handle {} out of range\n", handle);
            return None;
        }
        match self.states.get_mut(handle as usize).and_then(|s| s.as_deref_mut()) {
            Some(gs) => Some(gs),
            None => {
                bot_print!(PRT_FATAL, "invalid goal state {}\n", handle);
                None
            }
        }
    }

    /// `AllocLevelItem`: room for one more level item? Prints C's message
    /// when the heap is exhausted.
    fn can_alloc_level_item(&self) -> bool {
        if self.levelitems.len() >= self.max_levelitems {
            bot_print!(PRT_FATAL, "out of level items\n");
            return false;
        }
        true
    }

    /// `AddLevelItemToList`: inserts at the head.
    fn add_level_item_to_list(&mut self, li: LevelItem) {
        self.levelitems.insert(0, li);
    }

    /// `BotFreeInfoEntities`.
    fn free_info_entities(&mut self) {
        self.maplocations.clear();
        self.campspots.clear();
    }

    /// `ItemWeightIndex`: the fuzzy weight of each item info in `wc`.
    fn item_weight_index(wc: &crate::ai::weight::WeightConfig, ic: &ItemConfig) -> Vec<i32> {
        ic.iteminfo.iter().map(|ii| crate::ai::weight::find_fuzzy_weight(wc, &ii.classname)).collect()
    }

    /// Fills a goal from a level item.
    fn level_item_goal(ic: &ItemConfig, li: &LevelItem) -> BotGoal {
        let ii = &ic.iteminfo[li.iteminfo as usize];
        let mut flags = GFL_ITEM;
        if li.timeout != 0.0 {
            flags |= GFL_DROPPED;
        }
        BotGoal {
            origin: li.goalorigin,
            areanum: li.goalareanum,
            mins: ii.mins,
            maxs: ii.maxs,
            entitynum: li.entitynum,
            number: li.number,
            flags,
            iteminfo: li.iteminfo,
        }
    }
}

impl Botlib {
    /// `BotInterbreedGoalFuzzyLogic`: breeds the item weights of goal
    /// states `parent1` and `parent2` into `child`. ioq3 fix: returns when
    /// a handle is invalid (C dereferenced NULL); also when a state has no
    /// weights loaded.
    pub fn bot_interbreed_goal_fuzzy_logic(&mut self, parent1: i32, parent2: i32, child: i32) {
        let p1 = self.goal.state_from_handle(parent1).map(|g| g.itemweightconfig);
        let p2 = self.goal.state_from_handle(parent2).map(|g| g.itemweightconfig);
        let c = self.goal.state_from_handle(child).map(|g| g.itemweightconfig);
        let (Some(Some(p1)), Some(Some(p2)), Some(Some(c))) = (p1, p2, c) else { return };
        // the parents are copied first: C allowed the child to be a parent
        let a = self.weight_config(p1).clone();
        let b = self.weight_config(p2).clone();
        crate::ai::weight::interbreed_weight_configs(&a, &b, self.weight_config_mut(c));
    }

    /// `BotSaveGoalFuzzyLogic`: does nothing (the write is disabled in
    /// retail). ioq3 also drops the unused handle lookup; we keep it for
    /// the error message on a bad handle.
    pub fn bot_save_goal_fuzzy_logic(&mut self, goalstate: i32, _filename: &str) {
        let _ = self.goal.state_from_handle(goalstate);
    }

    /// `BotMutateGoalFuzzyLogic`: mutates the goal state's item weights
    /// (`range` is unused, as in C). ioq3 fix: checks the handle.
    pub fn bot_mutate_goal_fuzzy_logic(&mut self, goalstate: i32, _range: f32) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        let Some(wc) = gs.itemweightconfig else { return };
        self.evolve_weight_config(wc);
    }

    /// `LoadItemConfig`: parses an item config file (`botfiles/<filename>`)
    /// of `iteminfo "classname" { ... }` blocks.
    ///
    /// ioq3 fixes: "couldn't" spelled right; no doubled newline after the
    /// source errors; the classname copy is always terminated.
    pub fn load_item_config(&mut self, imp: &mut dyn BotImport, filename: &str) -> Option<ItemConfig> {
        let mut max_iteminfo = self.libvars.value("max_iteminfo", "256") as i32;
        if max_iteminfo < 0 {
            bot_print!(PRT_ERROR, "max_iteminfo = {}\n", max_iteminfo);
            max_iteminfo = 256;
            self.libvars.set("max_iteminfo", "256");
        }
        crate::precomp::set_base_folder("botfiles");
        let Some(mut source) = Source::load_file(imp, filename) else {
            bot_print!(PRT_ERROR, "couldn't load {}\n", filename);
            return None;
        };
        let mut ic = ItemConfig::default();
        while let Some(token) = source.read_token(imp) {
            if token.string != "iteminfo" {
                source.source_error(&format!("unknown definition {}", token.string));
                return None;
            }
            if ic.iteminfo.len() >= max_iteminfo as usize {
                source.source_error(&format!("more than {} item info defined", max_iteminfo));
                return None;
            }
            let mut token = source.expect_token_type(imp, TT_STRING, 0)?;
            strip_double_quotes(&mut token.string);
            // the C classname buffer holds 31 characters
            let classname = truncated(token.string, 31);
            let v = read_structure(&mut source, imp, &ITEMINFO_STRUCT)?;
            let number = ic.iteminfo.len() as i32;
            ic.iteminfo.push(ItemInfo::from_struct(classname, &v, number));
        }
        if ic.iteminfo.is_empty() {
            bot_print!(PRT_WARNING, "no item info loaded\n");
        }
        bot_print!(PRT_MESSAGE, "loaded {}\n", filename);
        Some(ic)
    }

    /// `InitLevelItemHeap`: empties the level item list and sizes the heap
    /// from `max_levelitems` (default 256).
    fn init_level_item_heap(&mut self) {
        let max = self.libvars.value("max_levelitems", "256") as i32;
        self.goal.max_levelitems = max.max(0) as usize;
        self.goal.levelitems.clear();
    }

    /// `BotInitInfoEntities`: collects the map locations
    /// (`target_location`) and camp spots (`info_camp`) of the map.
    pub fn bot_init_info_entities(&mut self) {
        self.goal.free_info_entities();
        let mut numlocations = 0;
        let mut numcampspots = 0;
        let aas = &self.aas;
        let mut ent = aas.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = aas.next_bsp_entity(ent);
            let Some(classname) = aas.value_for_bsp_epair_key(this, "classname") else { continue };
            let classname = truncated(classname, MAX_EPAIRKEY - 1);
            let message = || truncated(aas.value_for_bsp_epair_key(this, "message").unwrap_or_default(), MAX_EPAIRKEY - 1);
            if classname == "target_location" {
                let origin = aas.vector_for_bsp_epair_key(this, "origin").unwrap_or_default();
                let ml = MapLocation { origin, areanum: aas.point_area_num(origin), name: message() };
                self.goal.maplocations.insert(0, ml);
                numlocations += 1;
            } else if classname == "info_camp" {
                let origin = aas.vector_for_bsp_epair_key(this, "origin").unwrap_or_default();
                let float = |key| aas.float_for_bsp_epair_key(this, key).unwrap_or(0.0);
                let cs = CampSpot {
                    origin,
                    areanum: aas.point_area_num(origin),
                    name: message(),
                    range: float("range"),
                    weight: float("weight"),
                    wait: float("wait"),
                    random: float("random"),
                };
                if cs.areanum == 0 {
                    bot_print!(PRT_MESSAGE, "camp spot at {:.1} {:.1} {:.1} in solid\n", origin[0], origin[1], origin[2]);
                    continue;
                }
                self.goal.campspots.insert(0, cs);
                numcampspots += 1;
            }
        }
        if self.libvars.get_value("bot_developer") != 0.0 {
            bot_print!(PRT_MESSAGE, "{} map locations\n", numlocations);
            bot_print!(PRT_MESSAGE, "{} camp spots\n", numcampspots);
        }
    }

    /// `BotInitLevelItems`: builds the level item list from the map's
    /// entities and the item config, with the AAS area bots use to reach
    /// each item.
    pub fn bot_init_level_items(&mut self, imp: &mut dyn BotImport) {
        self.bot_init_info_entities();
        self.init_level_item_heap();
        self.goal.numlevelitems = 0;
        let Some(ic) = self.goal.itemconfig.take() else { return };
        self.init_level_items_from(imp, &ic);
        self.goal.itemconfig = Some(ic);
    }

    /// The entity loop of `BotInitLevelItems` (the item config is taken out
    /// of `self` meanwhile).
    fn init_level_items_from(&mut self, imp: &mut dyn BotImport, ic: &ItemConfig) {
        if !self.aas.loaded() {
            return;
        }
        // (C only logs item infos without a model index here)
        let mut ent = self.aas.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.aas.next_bsp_entity(ent);
            let Some(classname) = self.aas.value_for_bsp_epair_key(this, "classname") else { continue };
            let classname = truncated(classname, MAX_EPAIRKEY - 1);
            let int = |aas: &crate::aas::AasWorld, key| aas.int_for_bsp_epair_key(this, key).unwrap_or(0);
            let spawnflags = int(&self.aas, "spawnflags");
            let Some(i) = ic.iteminfo.iter().position(|ii| ii.classname == classname) else { continue };
            let ii = &ic.iteminfo[i];
            let Some(mut origin) = self.aas.vector_for_bsp_epair_key(this, "origin") else {
                bot_print!(PRT_ERROR, "item {} without origin\n", classname);
                continue;
            };
            let mut goalareanum = 0;
            // a suspended item away from the floor and not in water must be
            // reachable through a jump pad
            if spawnflags & 1 != 0 && self.aas.point_contents(imp, origin) & CONTENTS_WATER == 0 {
                let mut end = origin;
                end[2] -= 32.0;
                let trace = self.aas.trace(imp, origin, ii.mins, ii.maxs, end, -1, CONTENTS_SOLID | CONTENTS_PLAYERCLIP);
                if trace.fraction >= 1.0 {
                    goalareanum =
                        self.aas.best_reachable_from_jump_pad_area(imp, &mut self.libvars, origin, ii.mins, ii.maxs);
                    if goalareanum == 0 {
                        continue;
                    }
                }
            }
            if !self.goal.can_alloc_level_item() {
                return;
            }
            self.goal.numlevelitems += 1;
            let mut li = LevelItem { number: self.goal.numlevelitems, ..Default::default() };
            if int(&self.aas, "notfree") != 0 {
                li.flags |= IFL_NOTFREE;
            }
            if int(&self.aas, "notteam") != 0 {
                li.flags |= IFL_NOTTEAM;
            }
            if int(&self.aas, "notsingle") != 0 {
                li.flags |= IFL_NOTSINGLE;
            }
            if int(&self.aas, "notbot") != 0 {
                li.flags |= IFL_NOTBOT;
            }
            if classname == "item_botroam" {
                li.flags |= IFL_ROAM;
                li.weight = self.aas.float_for_bsp_epair_key(this, "weight").unwrap_or(0.0);
            }
            if spawnflags & 1 == 0 {
                match self.aas.drop_to_floor(imp, origin, ii.mins, ii.maxs) {
                    Some(o) => origin = o,
                    None => bot_print!(
                        PRT_MESSAGE,
                        "{} in solid at ({:.1} {:.1} {:.1})\n",
                        classname,
                        origin[0],
                        origin[1],
                        origin[2]
                    ),
                }
            }
            li.iteminfo = i as i32;
            li.origin = origin;
            if goalareanum != 0 {
                li.goalareanum = goalareanum;
                li.goalorigin = origin;
            } else {
                let (area, goalorigin) = self.aas.best_reachable_area(imp, origin, ii.mins, ii.maxs);
                li.goalareanum = area;
                li.goalorigin = goalorigin;
                if area == 0 {
                    bot_print!(
                        PRT_MESSAGE,
                        "{} not reachable for bots at ({:.1} {:.1} {:.1})\n",
                        classname,
                        origin[0],
                        origin[1],
                        origin[2]
                    );
                }
            }
            self.goal.add_level_item_to_list(li);
        }
        bot_print!(PRT_MESSAGE, "found {} level items\n", self.goal.numlevelitems);
    }

    /// `BotGoalName`: the item name of level item `number`, at most
    /// `size - 1` bytes; empty if there is no such item. ioq3 fix: copied
    /// with `Q_strncpyz` (same result).
    pub fn bot_goal_name(&self, number: i32, size: usize) -> String {
        let Some(ic) = &self.goal.itemconfig else { return String::new() };
        match self.goal.levelitems.iter().find(|li| li.number == number) {
            Some(li) => truncated(ic.iteminfo[li.iteminfo as usize].name.clone(), size.saturating_sub(1)),
            None => String::new(),
        }
    }

    /// `BotResetAvoidGoals`.
    pub fn bot_reset_avoid_goals(&mut self, goalstate: i32) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        gs.avoidgoals = [0; MAX_AVOIDGOALS];
        gs.avoidgoaltimes = [0.0; MAX_AVOIDGOALS];
    }

    /// `BotDumpAvoidGoals`: the goals being avoided, one line each.
    /// Deviation: C wrote these lines to the bot log; they are returned.
    pub fn bot_dump_avoid_goals(&mut self, goalstate: i32) -> String {
        let now = self.aas.time();
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return String::new() };
        let entries: Vec<(i32, f32)> = (0..MAX_AVOIDGOALS)
            .filter(|&i| gs.avoidgoaltimes[i] >= now)
            .map(|i| (gs.avoidgoals[i], gs.avoidgoaltimes[i]))
            .collect();
        let mut out = String::new();
        for (number, time) in entries {
            let name = self.bot_goal_name(number, 32);
            out.push_str(&format!("avoid goal {}, number {} for {:.6} seconds\n", name, number, time - now));
        }
        out
    }

    /// `BotAddToAvoidGoals` by handle (C takes the state pointer; see
    /// [`BotGoalState::add_to_avoid_goals`]).
    pub fn bot_add_to_avoid_goals(&mut self, goalstate: i32, number: i32, avoidtime: f32) {
        let now = self.aas.time();
        if let Some(gs) = self.goal.state_from_handle(goalstate) {
            gs.add_to_avoid_goals(number, avoidtime, now);
        }
    }

    /// `BotRemoveFromAvoidGoals`: stops avoiding goal `number`.
    pub fn bot_remove_from_avoid_goals(&mut self, goalstate: i32, number: i32) {
        let now = self.aas.time();
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        for i in 0..MAX_AVOIDGOALS {
            if gs.avoidgoals[i] == number && gs.avoidgoaltimes[i] >= now {
                gs.avoidgoaltimes[i] = 0.0;
                return;
            }
        }
    }

    /// `BotAvoidGoalTime`: seconds goal `number` is still avoided, 0 if not.
    pub fn bot_avoid_goal_time(&mut self, goalstate: i32, number: i32) -> f32 {
        let now = self.aas.time();
        self.goal.state_from_handle(goalstate).map_or(0.0, |gs| gs.avoid_goal_time(number, now))
    }

    /// `BotSetAvoidGoalTime`: avoids goal `number` for `avoidtime` seconds;
    /// a negative time means the level item's respawn time (clamped as when
    /// a goal is chosen), and does nothing for unknown items.
    pub fn bot_set_avoid_goal_time(&mut self, goalstate: i32, number: i32, mut avoidtime: f32) {
        let now = self.aas.time();
        if self.goal.state_from_handle(goalstate).is_none() {
            return;
        }
        if avoidtime < 0.0 {
            let Some(ic) = &self.goal.itemconfig else { return };
            let Some(li) = self.goal.levelitems.iter().find(|li| li.number == number) else { return };
            avoidtime = ic.iteminfo[li.iteminfo as usize].respawntime;
            if avoidtime == 0.0 {
                avoidtime = AVOID_DEFAULT_TIME;
            }
            if avoidtime < AVOID_MINIMUM_TIME {
                avoidtime = AVOID_MINIMUM_TIME;
            }
        }
        if let Some(gs) = self.goal.state_from_handle(goalstate) {
            gs.add_to_avoid_goals(number, avoidtime, now);
        }
    }

    /// `BotGetLevelItemGoal`: the next level item after item number `index`
    /// (from the start if `index < 0`, or if no item has that number) whose
    /// name matches `name` (case-insensitive) and that exists in this game
    /// type. The C return value is the goal's `number`; `None` is C's -1.
    /// ioq3 fix: the goal's `iteminfo` is set too.
    pub fn bot_get_level_item_goal(&self, index: i32, name: &str) -> Option<BotGoal> {
        let ic = self.goal.itemconfig.as_ref()?;
        let items = &self.goal.levelitems;
        let mut start = 0;
        if index >= 0 {
            // C walks off the end when no item matches, finding nothing
            start = match items.iter().position(|li| li.number == index) {
                Some(p) => p + 1,
                None => items.len(),
            };
        }
        items[start..]
            .iter()
            .filter(|li| item_in_gametype(self.goal.gametype, li.flags) && li.flags & IFL_NOTBOT == 0)
            .find(|li| ic.iteminfo[li.iteminfo as usize].name.eq_ignore_ascii_case(name))
            .map(|li| GoalState::level_item_goal(ic, li))
    }

    /// `BotGetMapLocationGoal`: the goal at the map location (a
    /// `target_location` message) named `name`, case-insensitive. ioq3
    /// fix: `number`, `flags` and `iteminfo` are cleared.
    pub fn bot_get_map_location_goal(&self, name: &str) -> Option<BotGoal> {
        self.goal.maplocations.iter().find(|ml| ml.name.eq_ignore_ascii_case(name)).map(|ml| BotGoal {
            origin: ml.origin,
            areanum: ml.areanum,
            mins: Vec3([-8.0, -8.0, -8.0]),
            maxs: Vec3([8.0, 8.0, 8.0]),
            ..Default::default()
        })
    }

    /// `BotGetNextCampSpotGoal`: camp spot number `num` (0-based; negative
    /// is 0) as a goal, with the number to ask for next (C's return value;
    /// `None` is C's 0). ioq3 fix: `number`, `flags` and `iteminfo` are
    /// cleared.
    pub fn bot_get_next_camp_spot_goal(&self, num: i32) -> Option<(i32, BotGoal)> {
        let num = num.max(0);
        let cs = self.goal.campspots.get(num as usize)?;
        let goal = BotGoal {
            origin: cs.origin,
            areanum: cs.areanum,
            mins: Vec3([-8.0, -8.0, -8.0]),
            maxs: Vec3([8.0, 8.0, 8.0]),
            ..Default::default()
        };
        Some((num + 1, goal))
    }

    /// `BotFindEntityForLevelItem`: links level item `li` (index in the
    /// list) to a resting entity with the item's model within 30 units.
    /// Unused in retail (its caller is commented out).
    pub fn bot_find_entity_for_level_item(&mut self, li: usize) {
        let Some(ic) = &self.goal.itemconfig else { return };
        let Some(item) = self.goal.levelitems.get(li).copied() else { return };
        let item_model = ic.iteminfo[item.iteminfo as usize].modelindex;
        let mut ent = self.aas.next_entity(0);
        while ent != 0 {
            let modelindex = self.aas.entity_modelindex(ent);
            if modelindex != 0 {
                let entinfo = self.aas.entity_info(ent);
                if entinfo.origin == entinfo.lastvisorigin
                    && item_model == modelindex
                    && (item.origin - entinfo.origin).length() < 30.0
                {
                    self.goal.levelitems[li].entitynum = ent;
                }
            }
            ent = self.aas.next_entity(ent);
        }
    }

    /// `BotUpdateEntityItems`: drops timed-out dropped items, links item
    /// entities to level items (following ones that moved), and adds new
    /// level items for dropped items (avoided for 30 seconds, never in
    /// jump pad areas).
    pub fn bot_update_entity_items(&mut self, imp: &mut dyn BotImport) {
        let now = self.aas.time();
        self.goal.levelitems.retain(|li| li.timeout == 0.0 || li.timeout >= now);
        let Some(ic) = self.goal.itemconfig.take() else { return };
        self.update_entity_items_from(imp, &ic);
        self.goal.itemconfig = Some(ic);
    }

    /// The entity loop of `BotUpdateEntityItems`.
    fn update_entity_items_from(&mut self, imp: &mut dyn BotImport, ic: &ItemConfig) {
        let mut ent = self.aas.next_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.aas.next_entity(ent);
            if self.aas.entity_type(this) != ET_ITEM {
                continue;
            }
            let modelindex = self.aas.entity_modelindex(this);
            if modelindex == 0 {
                continue;
            }
            let entinfo = self.aas.entity_info(this);
            // still moving
            if entinfo.origin != entinfo.lastvisorigin {
                continue;
            }
            // already a level item?
            if let Some(p) = self.goal.levelitems.iter().position(|li| li.entitynum != 0 && li.entitynum == this) {
                let li = self.goal.levelitems[p];
                let ii = &ic.iteminfo[li.iteminfo as usize];
                if ii.modelindex != modelindex {
                    // the entity was reused for another item: forget this
                    // level item, and (as in C) treat the entity as new
                    self.goal.levelitems.remove(p);
                } else {
                    if entinfo.origin != li.origin {
                        let (area, goalorigin) = self.aas.best_reachable_area(imp, entinfo.origin, ii.mins, ii.maxs);
                        let li = &mut self.goal.levelitems[p];
                        li.origin = entinfo.origin;
                        li.goalareanum = area;
                        li.goalorigin = goalorigin;
                    }
                    continue;
                }
            }
            // link to an unlinked level item of the same model close by
            let gametype = self.goal.gametype;
            let linked = self.goal.levelitems.iter().position(|li| {
                li.entitynum == 0
                    && item_in_gametype(gametype, li.flags)
                    && ic.iteminfo[li.iteminfo as usize].modelindex == modelindex
                    && (li.origin - entinfo.origin).length() < 30.0
            });
            if let Some(p) = linked {
                let li = self.goal.levelitems[p];
                self.goal.levelitems[p].entitynum = this;
                if entinfo.origin != li.origin {
                    let ii = &ic.iteminfo[li.iteminfo as usize];
                    let (area, goalorigin) = self.aas.best_reachable_area(imp, entinfo.origin, ii.mins, ii.maxs);
                    let li = &mut self.goal.levelitems[p];
                    li.origin = entinfo.origin;
                    li.goalareanum = area;
                    li.goalorigin = goalorigin;
                }
                continue;
            }
            // a dropped item of a known model
            let Some(i) = ic.iteminfo.iter().position(|ii| ii.modelindex == modelindex) else { continue };
            if !self.goal.can_alloc_level_item() {
                continue;
            }
            let ii = &ic.iteminfo[i];
            let (goalareanum, goalorigin) = self.aas.best_reachable_area(imp, entinfo.origin, ii.mins, ii.maxs);
            if self.aas.area_jump_pad(goalareanum) {
                continue;
            }
            let li = LevelItem {
                entitynum: this,
                number: self.goal.numlevelitems + this,
                iteminfo: i as i32,
                origin: entinfo.origin,
                goalareanum,
                goalorigin,
                timeout: self.aas.time() + 30.0,
                ..Default::default()
            };
            self.goal.add_level_item_to_list(li);
        }
    }

    /// `BotDumpGoalStack`: the goal stack, bottom first, one line each.
    /// Deviation: C wrote these lines to the bot log; they are returned.
    pub fn bot_dump_goal_stack(&mut self, goalstate: i32) -> String {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return String::new() };
        let numbers: Vec<i32> = (1..=gs.goalstacktop as usize).map(|i| gs.goalstack[i].number).collect();
        let mut out = String::new();
        for (i, number) in numbers.into_iter().enumerate() {
            out.push_str(&format!("{}: {}\n", i + 1, self.bot_goal_name(number, 32)));
        }
        out
    }

    /// `BotPushGoal`.
    pub fn bot_push_goal(&mut self, goalstate: i32, goal: &BotGoal) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        if !gs.push_goal(goal) {
            bot_print!(PRT_ERROR, "goal heap overflow\n");
            // (C dumps the stack to the bot log here)
        }
    }

    /// `BotPopGoal`.
    pub fn bot_pop_goal(&mut self, goalstate: i32) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        if gs.goalstacktop > 0 {
            gs.goalstacktop -= 1;
        }
    }

    /// `BotEmptyGoalStack`.
    pub fn bot_empty_goal_stack(&mut self, goalstate: i32) {
        if let Some(gs) = self.goal.state_from_handle(goalstate) {
            gs.goalstacktop = 0;
        }
    }

    /// `BotGetTopGoal`: the goal on top of the stack (`None`: C's false).
    pub fn bot_get_top_goal(&mut self, goalstate: i32) -> Option<BotGoal> {
        let gs = self.goal.state_from_handle(goalstate)?;
        (gs.goalstacktop > 0).then(|| gs.goalstack[gs.goalstacktop as usize])
    }

    /// `BotGetSecondGoal`: the goal below the top (`None`: C's false).
    pub fn bot_get_second_goal(&mut self, goalstate: i32) -> Option<BotGoal> {
        let gs = self.goal.state_from_handle(goalstate)?;
        (gs.goalstacktop > 1).then(|| gs.goalstack[gs.goalstacktop as usize - 1])
    }

    /// The common start of `BotChooseLTGItem` / `BotChooseNBGItem`: the
    /// goal state's weight config and the area the bot is in (falling back
    /// to the last area with reachabilities).
    fn choose_item_start(&mut self, imp: &mut dyn BotImport, goalstate: i32, origin: Vec3) -> Option<(usize, i32)> {
        let gs = self.goal.state_from_handle(goalstate)?;
        let wc = gs.itemweightconfig?;
        let (client, last) = (gs.client, gs.lastreachabilityarea);
        let mut areanum = self.bot_reachability_area(imp, origin, client);
        if areanum == 0 || self.aas.area_reachability(areanum) == 0 {
            areanum = last;
        }
        self.goal.state_from_handle(goalstate)?.lastreachabilityarea = areanum;
        (areanum != 0).then_some((wc, areanum))
    }

    /// The item loop shared by `BotChooseLTGItem` and `BotChooseNBGItem`:
    /// the level item with the best weight per travel time. For a nearby
    /// goal, `nbg` holds the maximum travel time and the travel time to the
    /// long term goal (with its area), which the detour must not exceed.
    #[allow(clippy::too_many_arguments)]
    fn choose_best_item(
        &mut self,
        goalstate: i32,
        wc: usize,
        areanum: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        nbg: Option<(f32, i32, Option<i32>)>,
    ) -> Option<usize> {
        let now = self.aas.time();
        let droppedweight = self.libvars.get_value("droppedweight");
        let mut bestweight = 0.0f32;
        let mut bestitem = None;
        for idx in 0..self.goal.levelitems.len() {
            let li = self.goal.levelitems[idx];
            if !item_in_gametype(self.goal.gametype, li.flags) || li.flags & IFL_NOTBOT != 0 {
                continue;
            }
            if li.goalareanum == 0 {
                continue;
            }
            // items that never spawned (e.g. flags of other game types)
            if li.entitynum == 0 && li.flags & IFL_ROAM == 0 {
                continue;
            }
            let number = self.goal.itemconfig.as_ref()?.iteminfo[li.iteminfo as usize].number;
            let gs = self.goal.state_from_handle(goalstate)?;
            let weightnum = gs.itemweightindex.get(number as usize).copied().unwrap_or(-1);
            if weightnum < 0 {
                continue;
            }
            let mut weight = self.fuzzy_weight_undecided(inventory, wc, weightnum);
            // dropped items are made more attractive
            if li.timeout != 0.0 {
                weight += droppedweight;
            }
            if li.flags & IFL_ROAM != 0 {
                weight *= li.weight;
            }
            if weight <= 0.0 {
                continue;
            }
            let t = self.aas.area_travel_time_to_goal_area(areanum, Some(origin), li.goalareanum, travelflags);
            let reachable = match nbg {
                None => t > 0,
                Some((maxtime, _, _)) => t > 0 && (t as f32) < maxtime,
            };
            if !reachable {
                continue;
            }
            // skip items that won't have respawned by the time we get there
            let avoidtime = self.goal.state_from_handle(goalstate).map_or(0.0, |gs| gs.avoid_goal_time(li.number, now));
            if avoidtime as f64 - t as f64 * 0.009 > 0.0 {
                continue;
            }
            let weight = (weight as f64 / (t as f32 as f64 * TRAVELTIME_SCALE)) as f32;
            if weight > bestweight {
                match nbg {
                    None => {
                        bestweight = weight;
                        bestitem = Some(idx);
                    }
                    Some((_, ltg_time, ltg_area)) => {
                        let mut back = 0;
                        if let (Some(ltg_area), true) = (ltg_area, li.timeout == 0.0) {
                            back = self.aas.area_travel_time_to_goal_area(
                                li.goalareanum,
                                Some(li.goalorigin),
                                ltg_area,
                                travelflags,
                            );
                        }
                        if back <= ltg_time {
                            bestweight = weight;
                            bestitem = Some(idx);
                        }
                    }
                }
            }
        }
        bestitem
    }

    /// The common end of the two choosers: pushes the chosen item as a
    /// goal and avoids it for its respawn time (dropped items: 10 s).
    fn push_chosen_item(&mut self, goalstate: i32, best: usize) -> bool {
        let now = self.aas.time();
        let Some(ic) = &self.goal.itemconfig else { return false };
        let li = self.goal.levelitems[best];
        let mut goal = GoalState::level_item_goal(ic, &li);
        if li.flags & IFL_ROAM != 0 {
            goal.flags |= GFL_ROAM;
        }
        let avoidtime = if li.timeout != 0.0 {
            AVOID_DROPPED_TIME
        } else {
            let mut t = ic.iteminfo[li.iteminfo as usize].respawntime;
            if t == 0.0 {
                t = AVOID_DEFAULT_TIME;
            }
            t.max(AVOID_MINIMUM_TIME)
        };
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return false };
        gs.add_to_avoid_goals(li.number, avoidtime, now);
        self.bot_push_goal(goalstate, &goal);
        true
    }

    /// `BotChooseLTGItem`: picks the best item to go for (weight from the
    /// bot's item weights and `inventory`, divided by travel time) and
    /// pushes it as the long term goal. False if there is none.
    pub fn bot_choose_ltg_item(
        &mut self,
        imp: &mut dyn BotImport,
        goalstate: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
    ) -> bool {
        let Some((wc, areanum)) = self.choose_item_start(imp, goalstate, origin) else { return false };
        if self.goal.itemconfig.is_none() {
            return false;
        }
        // (C has a disabled random roam goal fallback here)
        match self.choose_best_item(goalstate, wc, areanum, origin, inventory, travelflags, None) {
            Some(best) => self.push_chosen_item(goalstate, best),
            None => false,
        }
    }

    /// `BotChooseNBGItem`: like [`Botlib::bot_choose_ltg_item`] for a
    /// nearby goal: only items within `maxtime`, and (for map items) only
    /// if the way on to the long term goal `ltg` is no longer than going
    /// there directly.
    #[allow(clippy::too_many_arguments)]
    pub fn bot_choose_nbg_item(
        &mut self,
        imp: &mut dyn BotImport,
        goalstate: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        ltg: Option<&BotGoal>,
        maxtime: f32,
    ) -> bool {
        let Some((wc, areanum)) = self.choose_item_start(imp, goalstate, origin) else { return false };
        let ltg_time = match ltg {
            Some(g) => self.aas.area_travel_time_to_goal_area(areanum, Some(origin), g.areanum, travelflags),
            None => 99999,
        };
        if self.goal.itemconfig.is_none() {
            return false;
        }
        let nbg = Some((maxtime, ltg_time, ltg.map(|g| g.areanum)));
        match self.choose_best_item(goalstate, wc, areanum, origin, inventory, travelflags, nbg) {
            Some(best) => self.push_chosen_item(goalstate, best),
            None => false,
        }
    }

    /// `BotTouchingGoal`: whether a standing player box at `origin`
    /// touches the goal's box.
    pub fn bot_touching_goal(&self, origin: Vec3, goal: &BotGoal) -> bool {
        let (boxmins, boxmaxs) = self.aas.presence_type_bounding_box(PRESENCE_NORMAL);
        // (C shrinks the box by a zero safety margin)
        let absmins = goal.mins - boxmaxs + goal.origin;
        let absmaxs = goal.maxs - boxmins + goal.origin;
        (0..3).all(|i| origin[i] >= absmins[i] && origin[i] <= absmaxs[i])
    }

    /// `BotItemGoalInVisButNotVisible`: true if the item goal's spot is in
    /// sight from `eye` but its entity hasn't been updated for half a
    /// second (the item has been picked up). Keeps the retail quirk of
    /// taking the "middle" as `origin + mins` (C adds mins to mins; ioq3
    /// keeps it too).
    pub fn bot_item_goal_in_vis_but_not_visible(
        &self,
        imp: &mut dyn BotImport,
        viewer: i32,
        eye: Vec3,
        _viewangles: Vec3,
        goal: &BotGoal,
    ) -> bool {
        if goal.flags & GFL_ITEM == 0 {
            return false;
        }
        let middle = (goal.mins + goal.mins) * 0.5 + goal.origin;
        let trace = self.aas.trace(imp, eye, Vec3::ZERO, Vec3::ZERO, middle, viewer, CONTENTS_SOLID);
        if trace.fraction >= 1.0 {
            // the entity number may be unknown; then assume all is well
            if goal.entitynum <= 0 {
                return false;
            }
            let entinfo = self.aas.entity_info(goal.entitynum);
            if (entinfo.ltime as f64) < self.aas.time() as f64 - 0.5 {
                return true;
            }
        }
        false
    }

    /// `BotResetGoalState`: clears the goal stack and avoid goals, keeping
    /// the item weights.
    pub fn bot_reset_goal_state(&mut self, goalstate: i32) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        gs.goalstack = [BotGoal::default(); MAX_GOALSTACK];
        gs.goalstacktop = 0;
        self.bot_reset_avoid_goals(goalstate);
    }

    /// `BotLoadItemWeights`: loads the bot's item weight file and maps each
    /// item info to its weight.
    pub fn bot_load_item_weights(&mut self, imp: &mut dyn BotImport, goalstate: i32, filename: &str) -> i32 {
        if self.goal.state_from_handle(goalstate).is_none() {
            return BLERR_CANNOTLOADITEMWEIGHTS;
        }
        let wc = self.read_weight_config(imp, filename);
        if let Some(gs) = self.goal.state_from_handle(goalstate) {
            gs.itemweightconfig = wc;
        }
        let Some(wc) = wc else {
            bot_print!(PRT_FATAL, "couldn't load weights\n");
            return BLERR_CANNOTLOADITEMWEIGHTS;
        };
        let Some(ic) = &self.goal.itemconfig else { return BLERR_CANNOTLOADITEMWEIGHTS };
        let index = GoalState::item_weight_index(self.weight_config(wc), ic);
        if let Some(gs) = self.goal.state_from_handle(goalstate) {
            gs.itemweightindex = index;
        }
        BLERR_NOERROR
    }

    /// `BotFreeItemWeights`. The pointers are also cleared (C left them
    /// dangling).
    pub fn bot_free_item_weights(&mut self, goalstate: i32) {
        let Some(gs) = self.goal.state_from_handle(goalstate) else { return };
        let wc = gs.itemweightconfig.take();
        gs.itemweightindex.clear();
        if let Some(wc) = wc {
            self.free_weight_config(wc);
        }
    }

    /// `BotAllocGoalState`: a new goal state for `client`; its handle, or
    /// 0 if all are in use.
    pub fn bot_alloc_goal_state(&mut self, client: i32) -> i32 {
        if self.goal.states.len() < MAX_CLIENTS + 1 {
            self.goal.states.resize_with(MAX_CLIENTS + 1, || None);
        }
        match (1..=MAX_CLIENTS).find(|&i| self.goal.states[i].is_none()) {
            Some(i) => {
                self.goal.states[i] = Some(Box::new(BotGoalState::new(client)));
                i as i32
            }
            None => 0,
        }
    }

    /// `BotFreeGoalState`.
    pub fn bot_free_goal_state(&mut self, handle: i32) {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            bot_print!(PRT_FATAL, "goal state handle {} out of range\n", handle);
            return;
        }
        if self.goal.states.get(handle as usize).is_none_or(|s| s.is_none()) {
            bot_print!(PRT_FATAL, "invalid goal state handle {}\n", handle);
            return;
        }
        self.bot_free_item_weights(handle);
        self.goal.states[handle as usize] = None;
    }

    /// `BotSetupGoalAI`: reads the game type and loads the item config
    /// (libvar `itemconfig`, default `items.c`).
    pub fn bot_setup_goal_ai(&mut self, imp: &mut dyn BotImport) -> i32 {
        self.goal.gametype = self.libvars.value("g_gametype", "0") as i32;
        let filename = self.libvars.string("itemconfig", "items.c");
        self.goal.itemconfig = self.load_item_config(imp, &filename);
        if self.goal.itemconfig.is_none() {
            bot_print!(PRT_FATAL, "couldn't load item config\n");
            return BLERR_CANNOTLOADITEMCONFIG;
        }
        self.libvars.value("droppedweight", "1000");
        BLERR_NOERROR
    }

    /// `BotShutdownGoalAI`: frees the item config, level items, info
    /// entities and every goal state.
    pub fn bot_shutdown_goal_ai(&mut self) {
        self.goal.itemconfig = None;
        self.goal.levelitems.clear();
        self.goal.max_levelitems = 0;
        self.goal.numlevelitems = 0;
        self.goal.free_info_entities();
        for i in 1..=MAX_CLIENTS as i32 {
            if self.goal.states.get(i as usize).is_some_and(|s| s.is_some()) {
                self.bot_free_goal_state(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BspTrace;
    use q3_common::fs::pk3::ZipArchive;

    /// Files from pak0.pk3; traces hit at once (so dropping items to the
    /// floor keeps them where the map put them) and the map's entity string
    /// comes from the BSP's entity lump.
    struct MapImport {
        pak: ZipArchive,
        entities: String,
    }

    impl BotImport for MapImport {
        fn trace(&mut self, start: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace { fraction: 0.0, endpos: start, ..Default::default() }
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace { fraction: 1.0, endpos: end, ..Default::default() }
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> String {
            self.entities.clone()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            Default::default()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
            let e = self.pak.find(qpath)?.clone();
            self.pak.read(&e).ok()
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    fn map_import(map: &str) -> Option<MapImport> {
        let pak = crate::aas::file::tests::pak_import()?.pak;
        let mut imp = MapImport { pak, entities: String::new() };
        let bsp = imp.read_file(&format!("maps/{map}.bsp"))?;
        // header: "IBSP", version, then (offset, length) per lump; lump 0
        // holds the entities
        let rd = |o: usize| u32::from_le_bytes(bsp[o..o + 4].try_into().unwrap()) as usize;
        let (ofs, len) = (rd(8), rd(12));
        imp.entities = String::from_utf8_lossy(&bsp[ofs..ofs + len]).trim_end_matches('\0').to_string();
        Some(imp)
    }

    fn goal(number: i32) -> BotGoal {
        BotGoal { number, areanum: number * 10, ..Default::default() }
    }

    #[test]
    fn bot_goal_layout() {
        assert_eq!(std::mem::size_of::<BotGoal>(), 56);
        assert_eq!(std::mem::offset_of!(BotGoal, entitynum), 40);
        assert_eq!(std::mem::offset_of!(BotGoal, iteminfo), 52);
    }

    #[test]
    fn goal_stack() {
        let mut bl = Botlib::default();
        let h = bl.bot_alloc_goal_state(3);
        assert_eq!(h, 1);
        assert_eq!(bl.bot_alloc_goal_state(4), 2);
        assert_eq!(bl.bot_get_top_goal(h), None);
        // MAX_GOALSTACK - 1 goals fit; the next one overflows
        for n in 1..=MAX_GOALSTACK as i32 {
            bl.bot_push_goal(h, &goal(n));
        }
        assert_eq!(bl.goal.states[1].as_ref().unwrap().goalstacktop, MAX_GOALSTACK as i32 - 1);
        assert_eq!(bl.bot_get_top_goal(h), Some(goal(7)));
        assert_eq!(bl.bot_get_second_goal(h), Some(goal(6)));
        bl.bot_pop_goal(h);
        assert_eq!(bl.bot_get_top_goal(h), Some(goal(6)));
        bl.bot_empty_goal_stack(h);
        assert_eq!(bl.bot_get_top_goal(h), None);
        bl.bot_pop_goal(h);
        bl.bot_push_goal(h, &goal(1));
        assert_eq!(bl.bot_get_second_goal(h), None);
        bl.bot_reset_goal_state(h);
        assert_eq!(bl.bot_get_top_goal(h), None);
        // bad handles
        assert_eq!(bl.bot_get_top_goal(0), None);
        assert_eq!(bl.bot_get_top_goal(5), None);
        bl.bot_free_goal_state(h);
        assert_eq!(bl.bot_get_top_goal(h), None);
        assert_eq!(bl.bot_alloc_goal_state(9), 1);
        bl.bot_shutdown_goal_ai();
        assert!(bl.goal.states.iter().all(Option::is_none));
    }

    #[test]
    fn avoid_goals() {
        let mut bl = Botlib::default();
        // at time 0 no slot counts as expired (C compares `< time`)
        let h = bl.bot_alloc_goal_state(0);
        bl.bot_set_avoid_goal_time(h, 5, 12.0);
        assert_eq!(bl.bot_avoid_goal_time(h, 5), 0.0);
        bl.aas.time = 1.0;
        bl.bot_set_avoid_goal_time(h, 5, 12.0);
        assert_eq!(bl.bot_avoid_goal_time(h, 5), 12.0);
        // re-adding refreshes the same slot
        bl.bot_set_avoid_goal_time(h, 5, 3.0);
        assert_eq!(bl.bot_avoid_goal_time(h, 5), 3.0);
        assert_eq!(bl.goal.states[1].as_ref().unwrap().avoidgoals.iter().filter(|&&g| g == 5).count(), 1);
        bl.bot_remove_from_avoid_goals(h, 5);
        assert_eq!(bl.bot_avoid_goal_time(h, 5), 0.0);
        assert_eq!(bl.bot_avoid_goal_time(h, 6), 0.0);

        // a negative time takes the item's respawn time, clamped
        bl.goal.itemconfig = Some(ItemConfig {
            iteminfo: vec![
                ItemInfo { name: "Shard".into(), respawntime: 5.0, ..Default::default() },
                ItemInfo { name: "Mega".into(), respawntime: 0.0, number: 1, ..Default::default() },
            ],
        });
        bl.goal.max_levelitems = 4;
        bl.goal.add_level_item_to_list(LevelItem { number: 1, iteminfo: 0, ..Default::default() });
        bl.goal.add_level_item_to_list(LevelItem { number: 2, iteminfo: 1, ..Default::default() });
        bl.bot_set_avoid_goal_time(h, 1, -1.0);
        bl.bot_set_avoid_goal_time(h, 2, -1.0);
        bl.bot_set_avoid_goal_time(h, 3, -1.0);
        assert_eq!(bl.bot_avoid_goal_time(h, 1), AVOID_MINIMUM_TIME);
        assert_eq!(bl.bot_avoid_goal_time(h, 2), AVOID_DEFAULT_TIME);
        assert_eq!(bl.bot_avoid_goal_time(h, 3), 0.0);
        assert!(bl.bot_dump_avoid_goals(h).contains("avoid goal Mega, number 2"));
        bl.bot_reset_avoid_goals(h);
        assert_eq!(bl.bot_avoid_goal_time(h, 1), 0.0);

        assert_eq!(bl.bot_goal_name(2, 32), "Mega");
        assert_eq!(bl.bot_goal_name(2, 3), "Me");
        assert_eq!(bl.bot_goal_name(7, 32), "");
        // the list is head first: item 2 then item 1
        assert_eq!(bl.bot_get_level_item_goal(-1, "shard").map(|g| g.number), Some(1));
        assert_eq!(bl.bot_get_level_item_goal(1, "shard"), None);
        assert_eq!(bl.bot_get_level_item_goal(2, "SHARD").map(|g| g.number), Some(1));
        bl.bot_push_goal(h, &goal(2));
        assert_eq!(bl.bot_dump_goal_stack(h), "1: Mega\n");

        // all slots in use: nothing is added
        let gs = bl.goal.states[1].as_mut().unwrap();
        for i in 0..MAX_AVOIDGOALS {
            gs.add_to_avoid_goals(100 + i as i32, 50.0, 1.0);
        }
        gs.add_to_avoid_goals(1000, 50.0, 1.0);
        assert_eq!(gs.avoid_goal_time(1000, 1.0), 0.0);
        assert_eq!(gs.avoid_goal_time(355, 1.0), 50.0);
    }

    #[test]
    fn touching_goal() {
        let bl = Botlib::default();
        let g = BotGoal { origin: Vec3([100.0, 0.0, 0.0]), mins: Vec3([-15.0; 3]), maxs: Vec3([15.0; 3]), ..Default::default() };
        assert!(bl.bot_touching_goal(Vec3([100.0, 0.0, 0.0]), &g));
        assert!(bl.bot_touching_goal(Vec3([130.0, 30.0, 39.0]), &g));
        assert!(!bl.bot_touching_goal(Vec3([130.1, 0.0, 0.0]), &g));
        assert!(!bl.bot_touching_goal(Vec3([100.0, 0.0, -47.5]), &g));
    }

    #[test]
    fn retail_item_config() {
        let Some(mut imp) = crate::aas::file::tests::pak_import() else { return };
        let mut bl = Botlib::default();
        assert_eq!(bl.bot_setup_goal_ai(&mut imp), BLERR_NOERROR);
        crate::precomp::set_base_folder("");
        let ic = bl.goal.itemconfig.as_ref().unwrap();
        assert!(ic.iteminfo.len() > 30);
        let mega = ic.iteminfo.iter().find(|ii| ii.classname == "item_health_mega").unwrap();
        assert_eq!(mega.name, "Mega Health");
        assert!(mega.respawntime > 0.0 && mega.modelindex > 0);
        assert!(mega.mins[0] < 0.0 && mega.maxs[0] > 0.0);
        assert!(ic.iteminfo.iter().enumerate().all(|(i, ii)| ii.number == i as i32));
        assert!(ic.iteminfo.iter().any(|ii| ii.classname == "weapon_railgun"));
        assert_eq!(bl.libvars.get_value("droppedweight"), 1000.0);
    }

    #[test]
    fn q3dm17_level_items() {
        let Some(mut imp) = map_import("q3dm17") else { return };
        let mut bl = Botlib::default();
        assert_eq!(bl.bot_setup_goal_ai(&mut imp), BLERR_NOERROR);
        crate::precomp::set_base_folder("");
        assert_eq!(bl.aas.load_aas_file(&mut imp, "maps/q3dm17.aas", None), BLERR_NOERROR);
        bl.aas.load_bsp_file(&mut imp);
        bl.aas.init_settings(&mut bl.libvars);
        bl.bot_init_level_items(&mut imp);
        let n = bl.goal.levelitems.len();
        assert!(n > 20, "{n} level items");
        assert_eq!(bl.goal.numlevelitems as usize, n);
        let numareas = bl.aas.areas.len() as i32;
        let in_area = bl.goal.levelitems.iter().filter(|li| li.goalareanum > 0 && li.goalareanum < numareas).count();
        assert!(in_area * 10 >= n * 9, "{in_area} of {n} items in areas");
        // numbered 1..n, head is the last found
        assert_eq!(bl.goal.levelitems[0].number as usize, n);
        // the map has a rail gun; map items aren't linked to entities yet
        let rail = bl.bot_get_level_item_goal(-1, "Railgun").expect("railgun");
        assert_eq!(rail.flags, GFL_ITEM);
        assert!(rail.areanum > 0);
        assert_eq!(bl.bot_goal_name(rail.number, 32), "Railgun");
        assert!(bl.aas.point_area_num(rail.origin) > 0 || rail.areanum > 0);
    }
}
