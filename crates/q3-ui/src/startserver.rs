//! Port of `code/q3_ui/ui_startserver.c`: the three menus of starting a
//! server — GAME SERVER (game type and map, `s_startserver`), its server
//! options (`s_serveroptions`) and SELECT BOT (`botSelectInfo`).
//!
//! The C text items point at buffers of the menu struct (`mapnamebuffer`,
//! `playerNameBuffers`, `botnames`); here the buffers live in [`State`] and
//! the strings of the items are set where C writes the buffers (the player
//! names are drawn from the buffers by [`player_name_draw`]). Items that
//! the C menu keeps in its struct but doesn't add to the menu (the human's
//! player type, the teams of a non-team game, ...) still hold values the
//! code reads; they are [`ItemSlot::Detached`].

use q3_bg::{GT_CTF, GT_FFA, GT_SINGLE_PLAYER, GT_TEAM, GT_TOURNAMENT, MAX_BOTS};
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::parse::Parser;
use q3_shared::strings::{atoi, clean_str, cmp_nocase, eq_nocase};
use q3_shared::{ExecWhen, MAX_QPATH};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::gameinfo::{
    ui_get_arena_info_by_map, ui_get_arena_info_by_number, ui_get_bot_info_by_name, ui_get_bot_info_by_number,
    ui_get_num_arenas, ui_get_num_bots,
};
use crate::local::*;
use crate::{qmenu, UiImport};

const GAMESERVER_BACK0: &str = "menu/art/back_0";
const GAMESERVER_BACK1: &str = "menu/art/back_1";
const GAMESERVER_NEXT0: &str = "menu/art/next_0";
const GAMESERVER_NEXT1: &str = "menu/art/next_1";
const GAMESERVER_FRAMEL: &str = "menu/art/frame2_l";
const GAMESERVER_FRAMER: &str = "menu/art/frame1_r";
const GAMESERVER_SELECT: &str = "menu/art/maps_select";
const GAMESERVER_SELECTED: &str = "menu/art/maps_selected";
const GAMESERVER_FIGHT0: &str = "menu/art/fight_0";
const GAMESERVER_FIGHT1: &str = "menu/art/fight_1";
const GAMESERVER_UNKNOWNMAP: &str = "menu/art/unknownmap";
const GAMESERVER_ARROWS: &str = "menu/art/gs_arrows_0";
const GAMESERVER_ARROWSL: &str = "menu/art/gs_arrows_l";
const GAMESERVER_ARROWSR: &str = "menu/art/gs_arrows_r";

const MAX_MAPROWS: i32 = 2;
const MAX_MAPCOLS: i32 = 2;
const MAX_MAPSPERPAGE: i32 = 4;

const MAX_NAMELENGTH: usize = 16;

const ID_GAMETYPE: i32 = 10;
/// 12, 13, 14
const ID_PICTURES: i32 = 11;
const ID_PREVPAGE: i32 = 15;
const ID_NEXTPAGE: i32 = 16;
const ID_STARTSERVERBACK: i32 = 17;
const ID_STARTSERVERNEXT: i32 = 18;

/// `gametype_items`.
const GAMETYPE_ITEMS: [&str; 4] = ["Free For All", "Team Deathmatch", "Tournament", "Capture the Flag"];

/// `gametype_remap`.
const GAMETYPE_REMAP: [i32; 4] = [GT_FFA, GT_TEAM, GT_TOURNAMENT, GT_CTF];
/// `gametype_remap2`.
const GAMETYPE_REMAP2: [usize; 5] = [0, 2, 0, 1, 3];

/// An item of a C menu struct: added to the menu (its index), or kept out
/// of it but still holding values (`Menu_AddItem` not called for it).
#[derive(Debug, Clone)]
pub enum ItemSlot {
    Added(usize),
    Detached(Box<MenuItem>),
}

impl Default for ItemSlot {
    fn default() -> Self {
        ItemSlot::Detached(Box::default())
    }
}

impl ItemSlot {
    /// Adds `item` to `m` if `add`, otherwise keeps it detached.
    fn new(m: &mut Menu, imp: &mut dyn UiImport, item: MenuItem, add: bool) -> Q3Result<Self> {
        Ok(if add { ItemSlot::Added(m.add_item(imp, item)?) } else { ItemSlot::Detached(Box::new(item)) })
    }

    /// The item.
    pub fn get<'a>(&'a self, m: &'a Menu) -> &'a MenuItem {
        match self {
            ItemSlot::Added(i) => &m.items[*i],
            ItemSlot::Detached(it) => it,
        }
    }

    /// The item, mutable.
    pub fn get_mut<'a>(&'a mut self, m: &'a mut Menu) -> &'a mut MenuItem {
        match self {
            ItemSlot::Added(i) => &mut m.items[*i],
            ItemSlot::Detached(it) => it,
        }
    }
}

/// The non-menu fields of `s_startserver` (and the indices of its items).
#[derive(Debug, Clone, Default)]
pub struct StartServer {
    pub multiplayer: bool,
    pub currentmap: i32,
    pub nummaps: i32,
    pub page: i32,
    pub maxpages: i32,
    /// ioq3 fix: the arena numbers of the maps (retail keeps the names of
    /// at most 64 maps, overflowing with more arenas).
    pub maplist: Vec<i32>,
    /// `mapname.string` (`mapnamebuffer`).
    pub mapname_string: String,

    gametype: usize,
    mappics: [usize; MAX_MAPSPERPAGE as usize],
    mapbuttons: [usize; MAX_MAPSPERPAGE as usize],
    next: usize,
    mapname: usize,
}

const PLAYER_SLOTS: usize = 12;

/// The non-menu fields of `s_serveroptions` (and its items).
#[derive(Debug, Clone, Default)]
pub struct ServerOptions {
    pub multiplayer: bool,
    pub gametype: i32,
    pub mapnamebuffer: String,
    pub player_name_buffers: [String; PLAYER_SLOTS],

    pub new_bot: bool,
    pub new_bot_index: i32,
    pub new_bot_name: String,

    mappic: usize,
    dedicated: ItemSlot,
    timelimit: ItemSlot,
    fraglimit: ItemSlot,
    flaglimit: ItemSlot,
    friendlyfire: ItemSlot,
    hostname: ItemSlot,
    pure: ItemSlot,
    bot_skill: ItemSlot,
    player0: ItemSlot,
    player_type: [ItemSlot; PLAYER_SLOTS],
    player_name: [ItemSlot; PLAYER_SLOTS],
    player_team: [ItemSlot; PLAYER_SLOTS],
    punkbuster: ItemSlot,
}

const PLAYERGRID_COLS: i32 = 4;
const PLAYERGRID_ROWS: i32 = 4;
const MAX_MODELSPERPAGE: i32 = PLAYERGRID_ROWS * PLAYERGRID_COLS;

/// The non-menu fields of `botSelectInfo` (and the indices of its items).
#[derive(Debug, Clone, Default)]
pub struct BotSelect {
    pub num_bots: i32,
    pub modelpage: i32,
    pub numpages: i32,
    pub selectedmodel: i32,
    pub sorted_bot_nums: Vec<i32>,
    pub boticons: [String; MAX_MODELSPERPAGE as usize],
    pub botnames: [String; MAX_MODELSPERPAGE as usize],

    pics: [usize; MAX_MODELSPERPAGE as usize],
    picbuttons: [usize; MAX_MODELSPERPAGE as usize],
    picnames: [usize; MAX_MODELSPERPAGE as usize],
    left: usize,
    right: usize,
}

/// The globals of ui_startserver.c.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `s_startserver`.
    pub startserver: StartServer,
    /// `s_serveroptions`.
    pub serveroptions: ServerOptions,
    /// `botSelectInfo`.
    pub botselect: BotSelect,
}

/// `Com_Clamp`.
fn com_clamp(min: f32, max: f32, value: f32) -> f32 {
    if value < min {
        return min;
    }
    if value > max {
        return max;
    }
    value
}

/// `Q_strncpyz( dest, src, size )`: at most `size - 1` characters.
fn strncpyz(s: &str, size: usize) -> String {
    s.chars().take(size - 1).collect()
}

/// A bitmap item.
fn bitmap(common: MenuCommon, bm: MenuBitmap) -> MenuItem {
    MenuItem::new(common, ItemKind::Bitmap(bm))
}

/// `GametypeBits`.
fn gametype_bits(string: &str) -> i32 {
    let mut bits = 0;
    let mut p = Parser::new("", string);
    loop {
        let token = p.parse_ext(false);
        if token.is_empty() {
            break;
        }

        if eq_nocase(token, "ffa") {
            bits |= 1 << GT_FFA;
            continue;
        }

        if eq_nocase(token, "tourney") {
            bits |= 1 << GT_TOURNAMENT;
            continue;
        }

        if eq_nocase(token, "single") {
            bits |= 1 << GT_SINGLE_PLAYER;
            continue;
        }

        if eq_nocase(token, "team") {
            bits |= 1 << GT_TEAM;
            continue;
        }

        if eq_nocase(token, "ctf") {
            bits |= 1 << GT_CTF;
            continue;
        }
    }

    bits
}

/// The upper case map name of arena `num` (at most `MAX_NAMELENGTH - 1`
/// characters), what ioq3 looks up where retail kept `maplist[n]`.
fn arena_map_name(ui: &Ui, imp: &mut dyn UiImport, num: i32) -> String {
    let info = ui_get_arena_info_by_number(ui, imp, num).unwrap_or_default();
    strncpyz(info::value_for_key(&info, "map"), MAX_NAMELENGTH).to_ascii_uppercase()
}

/// `StartServer_Update`.
fn start_server_update(ui: &mut Ui, imp: &mut dyn UiImport) {
    let ss = &ui.startserver.startserver;
    let top = ss.page * MAX_MAPSPERPAGE;

    let mut picnames = Vec::new();
    for i in 0..MAX_MAPSPERPAGE {
        if top + i >= ss.nummaps {
            break;
        }
        let mapname = arena_map_name(ui, imp, ss.maplist[(top + i) as usize]);
        picnames.push(format!("levelshots/{mapname}"));
    }
    let current_name =
        if ss.nummaps != 0 { arena_map_name(ui, imp, ss.maplist[ss.currentmap as usize]) } else { String::new() };

    let m = &mut ui.menus[MenuId::StartServer];
    let ss = &mut ui.startserver.startserver;
    let mut i = 0;
    while i < picnames.len() {
        let pic = &mut m.items[ss.mappics[i]];
        pic.generic.flags &= !QMF_HIGHLIGHT;
        pic.generic.name = Some(picnames[i].clone());
        pic.bitmap_mut().shader = 0;

        // reset
        let button = &mut m.items[ss.mapbuttons[i]];
        button.generic.flags |= QMF_PULSEIFFOCUS;
        button.generic.flags &= !QMF_INACTIVE;
        i += 1;
    }

    while i < MAX_MAPSPERPAGE as usize {
        let pic = &mut m.items[ss.mappics[i]];
        pic.generic.flags &= !QMF_HIGHLIGHT;
        pic.generic.name = None;
        pic.bitmap_mut().shader = 0;

        // disable
        let button = &mut m.items[ss.mapbuttons[i]];
        button.generic.flags &= !QMF_PULSEIFFOCUS;
        button.generic.flags |= QMF_INACTIVE;
        i += 1;
    }

    // no servers to start
    if ss.nummaps == 0 {
        m.items[ss.next].generic.flags |= QMF_INACTIVE;

        // set the map name
        ss.mapname_string = "NO MAPS FOUND".into();
    } else {
        // set the highlight
        m.items[ss.next].generic.flags &= !QMF_INACTIVE;
        let i = ss.currentmap - top;
        if (0..MAX_MAPSPERPAGE).contains(&i) {
            m.items[ss.mappics[i as usize]].generic.flags |= QMF_HIGHLIGHT;
            m.items[ss.mapbuttons[i as usize]].generic.flags &= !QMF_PULSEIFFOCUS;
        }

        // set the map name
        ss.mapname_string = current_name;
    }

    let ss = &mut ui.startserver.startserver;
    ss.mapname_string = ss.mapname_string.to_ascii_uppercase();
    let name = ss.mapname_string.clone();
    ui.menus[MenuId::StartServer].items[ss.mapname].text_mut().string = name;
}

/// `StartServer_MapEvent`.
fn start_server_map_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let ss = &mut ui.startserver.startserver;
    ss.currentmap = (ss.page * MAX_MAPSPERPAGE) + (r.id - ID_PICTURES);
    start_server_update(ui, imp);
    Ok(())
}

/// `StartServer_GametypeEvent`.
fn start_server_gametype_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let count = ui_get_num_arenas(ui);
    let gametype = ui.menus[MenuId::StartServer].items[ui.startserver.startserver.gametype].curvalue();
    let remap = GAMETYPE_REMAP[gametype as usize];
    let mut matchbits = 1 << remap;
    if remap == GT_FFA {
        matchbits |= 1 << GT_SINGLE_PLAYER;
    }
    let mut maplist = Vec::new();
    for i in 0..count {
        let info = ui_get_arena_info_by_number(ui, imp, i).unwrap_or_default();

        let gamebits = gametype_bits(info::value_for_key(&info, "type"));
        if gamebits & matchbits == 0 {
            continue;
        }

        maplist.push(i);
    }
    let ss = &mut ui.startserver.startserver;
    ss.nummaps = maplist.len() as i32;
    ss.maplist = maplist;
    ss.maxpages = (ss.nummaps + MAX_MAPSPERPAGE - 1) / MAX_MAPSPERPAGE;
    ss.page = 0;
    ss.currentmap = 0;

    start_server_update(ui, imp);
    Ok(())
}

/// `StartServer_MenuEvent`.
fn start_server_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let ss = &mut ui.startserver.startserver;
    match r.id {
        ID_PREVPAGE => {
            if ss.page > 0 {
                ss.page -= 1;
                start_server_update(ui, imp);
            }
        }

        ID_NEXTPAGE => {
            if ss.page < ss.maxpages - 1 {
                ss.page += 1;
                start_server_update(ui, imp);
            }
        }

        ID_STARTSERVERNEXT => {
            let gametype = ui.menus[MenuId::StartServer].items[ss.gametype].curvalue();
            imp.cvar_set_value("g_gameType", GAMETYPE_REMAP[gametype as usize] as f32);
            let multiplayer = ui.startserver.startserver.multiplayer;
            ui_server_options_menu(ui, imp, multiplayer)?;
        }

        ID_STARTSERVERBACK => ui_pop_menu(ui, imp)?,
        _ => {}
    }
    Ok(())
}

/// `StartServer_LevelshotDraw`.
fn start_server_levelshot_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let page = ui.startserver.startserver.page;
    let b = &mut ui.menus[r];

    let Some(name) = b.generic.name.clone() else { return Ok(()) };
    let (gx, gy, id, flags) = (b.generic.x, b.generic.y, b.generic.id, b.generic.flags);
    let bm = b.bitmap_mut();

    if bm.shader == 0 {
        bm.shader = imp.r_register_shader_no_mip(&name)?;
        if bm.shader == 0
            && let Some(errorpic) = &bm.errorpic
        {
            bm.shader = imp.r_register_shader_no_mip(errorpic)?;
        }
    }

    if let Some(focuspic) = &bm.focuspic
        && bm.focusshader == 0
    {
        bm.focusshader = imp.r_register_shader_no_mip(focuspic)?;
    }
    let (shader, focusshader, width, height) = (bm.shader, bm.focusshader, bm.width, bm.height);

    let uis = &ui.uis;
    let (x, y, w, h) = (gx, gy, width, height);
    if shader != 0 {
        uis.draw_handle_pic(imp, x as f32, y as f32, w as f32, h as f32, shader);
    }

    let mut x = gx;
    let mut y = gy + height;
    uis.fill_rect(imp, x as f32, y as f32, width as f32, 28.0, COLOR_BLACK);

    x += width / 2;
    y += 4;
    let n = page * MAX_MAPSPERPAGE + id - ID_PICTURES;
    let num = ui.startserver.startserver.maplist.get(n as usize).copied().unwrap_or(-1);
    let mapname = arena_map_name(ui, imp, num);
    ui.uis.draw_string(imp, x, y, &mapname, UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);

    let (x, y, w, h) = (gx, gy, width, height + 28);
    if flags & QMF_HIGHLIGHT != 0 {
        ui.uis.draw_handle_pic(imp, x as f32, y as f32, w as f32, h as f32, focusshader);
    }
    Ok(())
}

/// `StartServer_MenuInit`.
fn start_server_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::StartServer] = Menu::default();
    ui.startserver.startserver = StartServer::default();

    start_server_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::StartServer];
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "GAME SERVER".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );

    let framel = bitmap(
        MenuCommon { name: Some(GAMESERVER_FRAMEL.into()), flags: QMF_INACTIVE, x: 0, y: 78, ..Default::default() },
        MenuBitmap { width: 256, height: 329, ..Default::default() },
    );

    let framer = bitmap(
        MenuCommon { name: Some(GAMESERVER_FRAMER.into()), flags: QMF_INACTIVE, x: 376, y: 76, ..Default::default() },
        MenuBitmap { width: 256, height: 334, ..Default::default() },
    );

    let gametype = MenuItem::new(
        MenuCommon {
            name: Some("Game Type:".into()),
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            callback: Some(start_server_gametype_event),
            id: ID_GAMETYPE,
            x: 320 - 24,
            y: 368,
            ..Default::default()
        },
        ItemKind::SpinControl(MenuList {
            itemnames: GAMETYPE_ITEMS.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }),
    );

    let mut mappics = Vec::new();
    let mut mapbuttons = Vec::new();
    for i in 0..MAX_MAPSPERPAGE {
        let x = (i % MAX_MAPCOLS) * (128 + 8) + 188;
        let y = (i / MAX_MAPROWS) * (128 + 8) + 96;

        mappics.push(bitmap(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
                x,
                y,
                id: ID_PICTURES + i,
                ownerdraw: Some(start_server_levelshot_draw),
                ..Default::default()
            },
            MenuBitmap {
                width: 128,
                height: 96,
                focuspic: Some(GAMESERVER_SELECTED.into()),
                errorpic: Some(GAMESERVER_UNKNOWNMAP.into()),
                ..Default::default()
            },
        ));

        mapbuttons.push(bitmap(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_NODEFAULTINIT,
                id: ID_PICTURES + i,
                callback: Some(start_server_map_event),
                x: x - 30,
                y: y - 32,
                left: x,
                top: y,
                right: x + 128,
                bottom: y + 128,
                ..Default::default()
            },
            MenuBitmap { width: 256, height: 248, focuspic: Some(GAMESERVER_SELECT.into()), ..Default::default() },
        ));
    }

    let arrows = bitmap(
        MenuCommon { name: Some(GAMESERVER_ARROWS.into()), flags: QMF_INACTIVE, x: 260, y: 400, ..Default::default() },
        MenuBitmap { width: 128, height: 32, ..Default::default() },
    );

    let prevpage = bitmap(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(start_server_menu_event),
            id: ID_PREVPAGE,
            x: 260,
            y: 400,
            ..Default::default()
        },
        MenuBitmap { width: 64, height: 32, focuspic: Some(GAMESERVER_ARROWSL.into()), ..Default::default() },
    );

    let nextpage = bitmap(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(start_server_menu_event),
            id: ID_NEXTPAGE,
            x: 321,
            y: 400,
            ..Default::default()
        },
        MenuBitmap { width: 64, height: 32, focuspic: Some(GAMESERVER_ARROWSR.into()), ..Default::default() },
    );

    let mapname = MenuItem::new(
        MenuCommon { flags: QMF_CENTER_JUSTIFY | QMF_INACTIVE, x: 320, y: 440, ..Default::default() },
        ItemKind::PText(MenuText { string: String::new(), style: UI_CENTER | UI_BIGFONT, color: TEXT_COLOR_NORMAL }),
    );

    let back = bitmap(
        MenuCommon {
            name: Some(GAMESERVER_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(start_server_menu_event),
            id: ID_STARTSERVERBACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(GAMESERVER_BACK1.into()), ..Default::default() },
    );

    let next = bitmap(
        MenuCommon {
            name: Some(GAMESERVER_NEXT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(start_server_menu_event),
            id: ID_STARTSERVERNEXT,
            x: 640,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(GAMESERVER_NEXT1.into()), ..Default::default() },
    );

    let item_null = bitmap(
        MenuCommon { flags: QMF_LEFT_JUSTIFY | QMF_MOUSEONLY | QMF_SILENT, x: 0, y: 0, ..Default::default() },
        MenuBitmap { width: 640, height: 480, ..Default::default() },
    );

    let ss = &mut ui.startserver.startserver;
    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;

    ss.gametype = m.add_item(imp, gametype)?;
    for (i, (pic, button)) in mappics.into_iter().zip(mapbuttons).enumerate() {
        ss.mappics[i] = m.add_item(imp, pic)?;
        ss.mapbuttons[i] = m.add_item(imp, button)?;
    }

    m.add_item(imp, arrows)?;
    m.add_item(imp, prevpage)?;
    m.add_item(imp, nextpage)?;
    m.add_item(imp, back)?;
    ss.next = m.add_item(imp, next)?;
    ss.mapname = m.add_item(imp, mapname)?;
    m.add_item(imp, item_null)?;

    let r = qmenu::item_ref(ui, MenuId::StartServer, ui.startserver.startserver.gametype);
    start_server_gametype_event(ui, imp, r, QM_ACTIVATED)
}

/// `StartServer_Cache`.
///
/// ioq3 fix: only precaches the levelshots; the map list is built by
/// `StartServer_GametypeEvent` (retail also filled a 64 map list here that
/// overflowed with more arenas).
pub fn start_server_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [
        GAMESERVER_BACK0,
        GAMESERVER_BACK1,
        GAMESERVER_NEXT0,
        GAMESERVER_NEXT1,
        GAMESERVER_FRAMEL,
        GAMESERVER_FRAMER,
        GAMESERVER_SELECT,
        GAMESERVER_SELECTED,
        GAMESERVER_UNKNOWNMAP,
        GAMESERVER_ARROWS,
        GAMESERVER_ARROWSL,
        GAMESERVER_ARROWSR,
    ] {
        imp.r_register_shader_no_mip(name)?;
    }

    let precache = imp.cvar_variable_value("com_buildscript") != 0.0;

    if precache {
        for i in 0..ui_get_num_arenas(ui) {
            let mapname = arena_map_name(ui, imp, i);

            let picname = strncpyz(&format!("levelshots/{mapname}"), 64);
            imp.r_register_shader_no_mip(&picname)?;
        }
    }
    Ok(())
}

/// `UI_StartServerMenu`.
pub fn ui_start_server_menu(ui: &mut Ui, imp: &mut dyn UiImport, multiplayer: bool) -> Q3Result<()> {
    start_server_menu_init(ui, imp)?;
    ui.startserver.startserver.multiplayer = multiplayer;
    ui_push_menu(ui, imp, MenuId::StartServer)
}

// ---------------------------------------------------------------------------
// SERVER OPTIONS MENU

const ID_PLAYER_TYPE: i32 = 20;
const ID_MAXCLIENTS: i32 = 21;
const ID_DEDICATED: i32 = 22;
const ID_GO: i32 = 23;
const ID_BACK: i32 = 24;

/// `dedicated_list`.
const DEDICATED_LIST: [&str; 3] = ["No", "LAN", "Internet"];

/// `playerType_list`.
const PLAYER_TYPE_LIST: [&str; 3] = ["Open", "Bot", "----"];

/// `playerTeam_list`.
const PLAYER_TEAM_LIST: [&str; 2] = ["Blue", "Red"];

/// `botSkill_list`.
const BOT_SKILL_LIST: [&str; 5] = ["I Can Win", "Bring It On", "Hurt Me Plenty", "Hardcore", "Nightmare!"];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// `curvalue` of a server options item.
fn so_value(ui: &Ui, slot: impl Fn(&ServerOptions) -> &ItemSlot) -> i32 {
    slot(&ui.startserver.serveroptions).get(&ui.menus[MenuId::ServerOptions]).curvalue()
}

/// `curvalue` of `playerType[n]`.
fn player_type(ui: &Ui, n: usize) -> i32 {
    so_value(ui, |so| &so.player_type[n])
}

/// `curvalue` of `playerTeam[n]`.
fn player_team(ui: &Ui, n: usize) -> i32 {
    so_value(ui, |so| &so.player_team[n])
}

/// Sets `curvalue` of `playerType[n]`.
fn set_player_type(ui: &mut Ui, n: usize, v: i32) {
    ui.startserver.serveroptions.player_type[n].get_mut(&mut ui.menus[MenuId::ServerOptions]).set_curvalue(v);
}

/// `generic.flags` of a server options item.
fn so_flags(ui: &mut Ui, slot: impl FnOnce(&mut ServerOptions) -> &mut ItemSlot) -> &mut u32 {
    &mut slot(&mut ui.startserver.serveroptions).get_mut(&mut ui.menus[MenuId::ServerOptions]).generic.flags
}

/// The text of the edit field of a server options item.
fn so_field_text(ui: &Ui, slot: impl Fn(&ServerOptions) -> &ItemSlot) -> String {
    slot(&ui.startserver.serveroptions).get(&ui.menus[MenuId::ServerOptions]).field().text()
}

/// `BotAlreadySelected`.
fn bot_already_selected(ui: &Ui, check_name: &str) -> bool {
    let so = &ui.startserver.serveroptions;
    for n in 1..PLAYER_SLOTS {
        if player_type(ui, n) != 1 {
            continue;
        }
        if so.gametype >= GT_TEAM && player_team(ui, n) != player_team(ui, so.new_bot_index as usize) {
            continue;
        }
        if eq_nocase(check_name, &so.player_name_buffers[n]) {
            return true;
        }
    }

    false
}

/// `ServerOptions_Start`.
///
/// ioq3 fix: the team and ctf friendly fire cvars are `ui_team_friendly`
/// and `ui_ctf_friendly` (retail misspelt them `..._friendlt`), and the ctf
/// capture limit goes to `ui_ctf_capturelimit` (retail stored the frag
/// limit field in `ui_ctf_fraglimit`); `g_localTeamPref` is set for game
/// modules that read it.
fn server_options_start(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let timelimit = atoi(&so_field_text(ui, |so| &so.timelimit));
    let fraglimit = atoi(&so_field_text(ui, |so| &so.fraglimit));
    let flaglimit = atoi(&so_field_text(ui, |so| &so.flaglimit));
    let dedicated = so_value(ui, |so| &so.dedicated);
    let friendlyfire = so_value(ui, |so| &so.friendlyfire);
    let pure = so_value(ui, |so| &so.pure);
    let skill = so_value(ui, |so| &so.bot_skill) + 1;

    let so = &ui.startserver.serveroptions;

    // set maxclients
    let mut maxclients = 0;
    for (n, name) in so.player_name_buffers.iter().enumerate() {
        if player_type(ui, n) == 2 {
            continue;
        }
        if player_type(ui, n) == 1 && name.is_empty() {
            continue;
        }
        maxclients += 1;
    }

    match so.gametype {
        GT_TOURNAMENT => {
            imp.cvar_set_value("ui_tourney_fraglimit", fraglimit as f32);
            imp.cvar_set_value("ui_tourney_timelimit", timelimit as f32);
        }

        GT_TEAM => {
            imp.cvar_set_value("ui_team_fraglimit", fraglimit as f32);
            imp.cvar_set_value("ui_team_timelimit", timelimit as f32);
            imp.cvar_set_value("ui_team_friendly", friendlyfire as f32);
        }

        GT_CTF => {
            imp.cvar_set_value("ui_ctf_capturelimit", flaglimit as f32);
            imp.cvar_set_value("ui_ctf_timelimit", timelimit as f32);
            imp.cvar_set_value("ui_ctf_friendly", friendlyfire as f32);
        }

        // GT_FFA and default
        _ => {
            imp.cvar_set_value("ui_ffa_fraglimit", fraglimit as f32);
            imp.cvar_set_value("ui_ffa_timelimit", timelimit as f32);
        }
    }

    let (timelimit, fraglimit, flaglimit) = (timelimit as f32, fraglimit as f32, flaglimit as f32);
    imp.cvar_set_value("sv_maxclients", com_clamp(0.0, 12.0, maxclients as f32));
    imp.cvar_set_value("dedicated", com_clamp(0.0, 2.0, dedicated as f32));
    imp.cvar_set_value("timelimit", com_clamp(0.0, timelimit, timelimit));
    imp.cvar_set_value("fraglimit", com_clamp(0.0, fraglimit, fraglimit));
    imp.cvar_set_value("capturelimit", com_clamp(0.0, flaglimit, flaglimit));
    imp.cvar_set_value("g_friendlyfire", friendlyfire as f32);
    imp.cvar_set_value("sv_pure", pure as f32);
    let hostname = so_field_text(ui, |so| &so.hostname);
    imp.cvar_set("sv_hostname", &hostname);

    let punkbuster = so_value(ui, |so| &so.punkbuster);
    imp.cvar_set_value("sv_punkbuster", punkbuster as f32);

    // the wait commands will allow the dedicated to take effect
    let ss = &ui.startserver.startserver;
    let info = ui_get_arena_info_by_number(ui, imp, ss.maplist[ss.currentmap as usize]).unwrap_or_default();
    imp.cmd_execute_text(ExecWhen::Append, &format!("wait ; wait ; map {}\n", info::value_for_key(&info, "map")));

    // add bots
    imp.cmd_execute_text(ExecWhen::Append, "wait 3\n");
    let so = &ui.startserver.serveroptions;
    for n in 1..PLAYER_SLOTS {
        if player_type(ui, n) != 1 {
            continue;
        }
        let name = &so.player_name_buffers[n];
        if name.is_empty() {
            continue;
        }
        if name.starts_with('-') {
            continue;
        }
        let buf = if so.gametype >= GT_TEAM {
            format!("addbot {name} {skill} {}\n", PLAYER_TEAM_LIST[player_team(ui, n) as usize])
        } else {
            format!("addbot {name} {skill}\n")
        };
        // Com_sprintf( buf, sizeof(buf), ... )
        imp.cmd_execute_text(ExecWhen::Append, &strncpyz(&buf, 64));
    }

    // set player's team
    if dedicated == 0 && so.gametype >= GT_TEAM {
        let team = PLAYER_TEAM_LIST[player_team(ui, 0) as usize];
        // send team command for vanilla q3 game qvm
        imp.cmd_execute_text(ExecWhen::Append, &format!("wait 5; team {team}\n"));

        // set g_localTeamPref for ioq3 game qvm
        imp.cvar_set("g_localTeamPref", team);
    }
    Ok(())
}

/// `ServerOptions_InitPlayerItems`.
fn server_options_init_player_items(ui: &mut Ui, imp: &mut dyn UiImport) {
    let multiplayer = ui.startserver.serveroptions.multiplayer;
    let gametype = ui.startserver.serveroptions.gametype;

    // init types
    let v = if multiplayer {
        0 // open
    } else {
        1 // bot
    };

    for n in 0..PLAYER_SLOTS {
        set_player_type(ui, n, v);
    }

    if multiplayer && gametype < GT_TEAM {
        for n in 8..PLAYER_SLOTS {
            set_player_type(ui, n, 2);
        }
    }

    // if not a dedicated server, first slot is reserved for the human on the server
    if so_value(ui, |so| &so.dedicated) == 0 {
        // human
        *so_flags(ui, |so| &mut so.player_type[0]) |= QMF_INACTIVE;
        set_player_type(ui, 0, 0);
        let name = strncpyz(&imp.cvar_variable_string("name"), 16);
        ui.startserver.serveroptions.player_name_buffers[0] = clean_str(&name);
    }

    // init teams
    let so = &mut ui.startserver.serveroptions;
    let m = &mut ui.menus[MenuId::ServerOptions];
    if gametype >= GT_TEAM {
        for team in &mut so.player_team[..PLAYER_SLOTS / 2] {
            team.get_mut(m).set_curvalue(0);
        }
        for team in &mut so.player_team[PLAYER_SLOTS / 2..] {
            team.get_mut(m).set_curvalue(1);
        }
    } else {
        for team in &mut so.player_team {
            team.get_mut(m).generic.flags |= QMF_INACTIVE | QMF_HIDDEN;
        }
    }
}

/// `ServerOptions_SetPlayerItems`.
fn server_options_set_player_items(ui: &mut Ui) {
    // names
    let start = if so_value(ui, |so| &so.dedicated) == 0 {
        set_player0_string(ui, "Human");
        *so_flags(ui, |so| &mut so.player_name[0]) &= !QMF_HIDDEN;

        1
    } else {
        set_player0_string(ui, "Open");
        0
    };
    for n in start..PLAYER_SLOTS {
        if player_type(ui, n) == 1 {
            *so_flags(ui, |so| &mut so.player_name[n]) &= !(QMF_INACTIVE | QMF_HIDDEN);
        } else {
            *so_flags(ui, |so| &mut so.player_name[n]) |= QMF_INACTIVE | QMF_HIDDEN;
        }
    }

    // teams
    if ui.startserver.serveroptions.gametype < GT_TEAM {
        return;
    }
    for n in start..PLAYER_SLOTS {
        if player_type(ui, n) == 2 {
            *so_flags(ui, |so| &mut so.player_team[n]) |= QMF_INACTIVE | QMF_HIDDEN;
        } else {
            *so_flags(ui, |so| &mut so.player_team[n]) &= !(QMF_INACTIVE | QMF_HIDDEN);
        }
    }
}

/// `player0.string = ...`.
fn set_player0_string(ui: &mut Ui, s: &str) {
    ui.startserver.serveroptions.player0.get_mut(&mut ui.menus[MenuId::ServerOptions]).text_mut().string = s.into();
}

/// `ServerOptions_Event`.
fn server_options_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    match r.id {
        ID_PLAYER_TYPE => {
            if event != QM_ACTIVATED {
                return Ok(());
            }
            server_options_set_player_items(ui);
        }

        ID_MAXCLIENTS | ID_DEDICATED => server_options_set_player_items(ui),

        ID_GO => {
            if event != QM_ACTIVATED {
                return Ok(());
            }
            server_options_start(ui, imp)?;
        }

        ID_STARTSERVERNEXT => {}

        ID_BACK => {
            if event != QM_ACTIVATED {
                return Ok(());
            }
            ui_pop_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `ServerOptions_PlayerNameEvent`.
fn server_options_player_name_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    let n = r.id;
    ui.startserver.serveroptions.new_bot_index = n;
    let bot = ui.startserver.serveroptions.player_name_buffers[n as usize].clone();
    ui_bot_select_menu(ui, imp, &bot)
}

/// `ServerOptions_StatusBar`.
fn server_options_status_bar(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef) -> Q3Result<()> {
    ui.uis.draw_string(imp, 320, 440, "0 = NO LIMIT", UI_CENTER | UI_SMALLFONT, COLOR_WHITE);
    Ok(())
}

/// `ServerOptions_LevelshotDraw`.
fn server_options_levelshot_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    // strange place for this, but it works
    let so = &mut ui.startserver.serveroptions;
    if so.new_bot {
        so.player_name_buffers[so.new_bot_index as usize] = strncpyz(&so.new_bot_name, 16);
        so.new_bot = false;
    }

    let uis = &ui.uis;
    let m = &mut ui.menus[r.menu];
    let cursor = m.cursor;
    let b = &mut m.items[r.index];
    qmenu::bitmap_draw(uis, imp, cursor, b)?;

    let (width, height) = (b.bitmap().width, b.bitmap().height);
    let mut x = b.generic.x;
    let mut y = b.generic.y + height;
    uis.fill_rect(imp, x as f32, y as f32, width as f32, 40.0, COLOR_BLACK);

    x += width / 2;
    y += 4;
    let so = &ui.startserver.serveroptions;
    uis.draw_string(imp, x, y, &so.mapnamebuffer, UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);

    y += SMALLCHAR_HEIGHT;
    let gametype = GAMETYPE_ITEMS[GAMETYPE_REMAP2[so.gametype as usize]];
    uis.draw_string(imp, x, y, gametype, UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);
    Ok(())
}

/// `ServerOptions_InitBotNames`.
///
/// ioq3 fix: the end of the bot list is found by testing `*p` (retail
/// tested the pointer, adding an empty bot after trailing spaces), and an
/// unknown bot name falls back to the bot of that number.
fn server_options_init_bot_names(ui: &mut Ui, imp: &mut dyn UiImport) {
    let gametype = ui.startserver.serveroptions.gametype;
    if gametype >= GT_TEAM {
        let names = &mut ui.startserver.serveroptions.player_name_buffers;
        names[1] = "grunt".into();
        names[2] = "major".into();
        if gametype == GT_TEAM {
            names[3] = "visor".into();
        } else {
            set_player_type(ui, 3, 2);
        }
        set_player_type(ui, 4, 2);
        set_player_type(ui, 5, 2);

        let names = &mut ui.startserver.serveroptions.player_name_buffers;
        names[6] = "sarge".into();
        names[7] = "grunt".into();
        names[8] = "major".into();
        if gametype == GT_TEAM {
            names[9] = "visor".into();
        } else {
            set_player_type(ui, 9, 2);
        }
        set_player_type(ui, 10, 2);
        set_player_type(ui, 11, 2);

        return;
    }

    let mut count = 1; // skip the first slot, reserved for a human

    // get info for this map
    let arena_info = ui_get_arena_info_by_map(ui, &ui.startserver.serveroptions.mapnamebuffer).unwrap_or_default();

    // get the bot info - we'll seed with them if any are listed
    let bots = strncpyz(info::value_for_key(&arena_info, "bots"), q3_shared::MAX_INFO_STRING);
    let mut p = bots.as_str();
    while !p.is_empty() && count < PLAYER_SLOTS {
        // skip spaces
        p = p.trim_start_matches(' ');
        if p.is_empty() {
            break;
        }

        // mark start of bot name, skip until space or null
        let end = p.find(' ').unwrap_or(p.len());
        let bot = &p[..end];
        p = if end < p.len() { &p[end + 1..] } else { "" };

        let bot_info = ui_get_bot_info_by_name(ui, bot)
            .or_else(|| ui_get_bot_info_by_number(ui, imp, count as i32))
            .unwrap_or_default();
        let bot = info::value_for_key(&bot_info, "name");

        ui.startserver.serveroptions.player_name_buffers[count] = strncpyz(bot, 16);
        count += 1;
    }

    // set the rest of the bot slots to "---"
    for name in &mut ui.startserver.serveroptions.player_name_buffers[count..] {
        *name = "--------".into();
    }

    // pad up to #8 as open slots
    while count < 8 {
        set_player_type(ui, count, 0);
        count += 1;
    }

    // close off the rest by default
    while count < PLAYER_SLOTS {
        if player_type(ui, count) == 1 {
            set_player_type(ui, count, 2);
        }
        count += 1;
    }
}

/// `ServerOptions_SetMenuItems`.
fn server_options_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) {
    let limit = |imp: &mut dyn UiImport, max: f32, cvar: &str| {
        // Com_sprintf( buffer, 4, "%i", ... )
        strncpyz(&(com_clamp(0.0, max, imp.cvar_variable_value(cvar)) as i32).to_string(), 4)
    };
    let set_field = |ui: &mut Ui, slot: fn(&mut ServerOptions) -> &mut ItemSlot, text: &str| {
        slot(&mut ui.startserver.serveroptions).get_mut(&mut ui.menus[MenuId::ServerOptions]).field_mut().set_text(text);
    };
    let set_friendly = |ui: &mut Ui, imp: &mut dyn UiImport, cvar: &str| {
        let v = com_clamp(0.0, 1.0, imp.cvar_variable_value(cvar)) as i32;
        ui.startserver.serveroptions.friendlyfire.get_mut(&mut ui.menus[MenuId::ServerOptions]).set_curvalue(v);
    };

    match ui.startserver.serveroptions.gametype {
        GT_TOURNAMENT => {
            set_field(ui, |so| &mut so.fraglimit, &limit(imp, 999.0, "ui_tourney_fraglimit"));
            set_field(ui, |so| &mut so.timelimit, &limit(imp, 999.0, "ui_tourney_timelimit"));
        }

        GT_TEAM => {
            set_field(ui, |so| &mut so.fraglimit, &limit(imp, 999.0, "ui_team_fraglimit"));
            set_field(ui, |so| &mut so.timelimit, &limit(imp, 999.0, "ui_team_timelimit"));
            set_friendly(ui, imp, "ui_team_friendly");
        }

        GT_CTF => {
            set_field(ui, |so| &mut so.flaglimit, &limit(imp, 100.0, "ui_ctf_capturelimit"));
            set_field(ui, |so| &mut so.timelimit, &limit(imp, 999.0, "ui_ctf_timelimit"));
            set_friendly(ui, imp, "ui_ctf_friendly");
        }

        // GT_FFA and default
        _ => {
            set_field(ui, |so| &mut so.fraglimit, &limit(imp, 999.0, "ui_ffa_fraglimit"));
            set_field(ui, |so| &mut so.timelimit, &limit(imp, 999.0, "ui_ffa_timelimit"));
        }
    }

    let hostname = strncpyz(&crate::atoms::ui_cvar_variable_string(imp, "sv_hostname"), MAX_EDIT_LINE);
    set_field(ui, |so| &mut so.hostname, &hostname);
    let pure = com_clamp(0.0, 1.0, imp.cvar_variable_value("sv_pure")) as i32;
    ui.startserver.serveroptions.pure.get_mut(&mut ui.menus[MenuId::ServerOptions]).set_curvalue(pure);

    // set the map pic
    let ss = &ui.startserver.startserver;
    let mapname = arena_map_name(ui, imp, ss.maplist[ss.currentmap as usize]);
    let picname = strncpyz(&format!("levelshots/{mapname}"), 64);
    let mappic = ui.startserver.serveroptions.mappic;
    ui.menus[MenuId::ServerOptions].items[mappic].generic.name = Some(picname);

    // set the map name
    ui.startserver.serveroptions.mapnamebuffer = ui.startserver.startserver.mapname_string.to_ascii_uppercase();

    // get the player selections initialized
    server_options_init_player_items(ui, imp);
    server_options_set_player_items(ui);

    // seed bot names
    server_options_init_bot_names(ui, imp);
    server_options_set_player_items(ui);
}

/// `PlayerName_Draw` (the string is the slot's `playerNameBuffers` entry).
fn player_name_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let m = &ui.menus[r.menu];
    let s = &m.items[r.index];
    let g = &s.generic;

    let (x, y) = (g.x, g.y);

    let mut style = UI_SMALLFONT;
    let focus = m.cursor == g.menu_position;

    let color = if g.flags & QMF_GRAYED != 0 {
        TEXT_COLOR_DISABLED
    } else if focus {
        style |= UI_PULSE;
        TEXT_COLOR_HIGHLIGHT
    } else if g.flags & QMF_BLINK != 0 {
        style |= UI_BLINK;
        TEXT_COLOR_HIGHLIGHT
    } else {
        TEXT_COLOR_NORMAL
    };

    let uis = &ui.uis;
    if focus {
        // draw cursor
        uis.fill_rect(
            imp,
            g.left as f32,
            g.top as f32,
            (g.right - g.left + 1) as f32,
            (g.bottom - g.top + 1) as f32,
            LISTBAR_COLOR,
        );
        uis.draw_char(imp, x, y, 13, UI_CENTER | UI_BLINK | UI_SMALLFONT, color);
    }

    let string = &ui.startserver.serveroptions.player_name_buffers[g.id as usize];
    uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, g.name.as_deref().unwrap_or(""), style | UI_RIGHT, color);
    uis.draw_string(imp, x + SMALLCHAR_WIDTH, y, string, style | UI_LEFT, color);
    Ok(())
}

const OPTIONS_X: i32 = 456;

/// `ServerOptions_MenuInit`.
///
/// ioq3 fix: `g_gametype` is clamped to the game types the menu knows
/// (retail allowed 5, past the end of `gametype_remap2`); the bot skill
/// label has no trailing spaces.
fn server_options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport, multiplayer: bool) -> Q3Result<()> {
    ui.menus[MenuId::ServerOptions] = Menu::default();
    ui.startserver.serveroptions = ServerOptions::default();
    let gametype =
        com_clamp(0.0, (GAMETYPE_REMAP2.len() - 1) as f32, imp.cvar_variable_value("g_gametype")) as i32;
    let punkbuster = com_clamp(0.0, 1.0, imp.cvar_variable_value("sv_punkbuster")) as i32;
    {
        let so = &mut ui.startserver.serveroptions;
        so.multiplayer = multiplayer;
        so.gametype = gametype;
    }

    server_options_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::ServerOptions];
    let so = &mut ui.startserver.serveroptions;
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "GAME SERVER".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );

    let mappic = bitmap(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
            x: 352,
            y: 80,
            ownerdraw: Some(server_options_levelshot_draw),
            ..Default::default()
        },
        MenuBitmap { width: 160, height: 120, errorpic: Some(GAMESERVER_UNKNOWNMAP.into()), ..Default::default() },
    );

    let picframe = bitmap(
        MenuCommon { flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE | QMF_HIGHLIGHT, x: 352 - 38, y: 80 - 40, ..Default::default() },
        MenuBitmap { width: 320, height: 320, focuspic: Some(GAMESERVER_SELECT.into()), ..Default::default() },
    );

    let field = |name: &str, flags, y, width_in_chars, maxchars, statusbar| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags, x: OPTIONS_X, y, statusbar, ..Default::default() },
            ItemKind::Field(MField { width_in_chars, maxchars, ..Default::default() }),
        )
    };
    let unused_field = || MenuItem::new(MenuCommon::default(), ItemKind::Field(MField::default()));
    let limit_flags = QMF_NUMBERSONLY | QMF_PULSEIFFOCUS | QMF_SMALLFONT;
    let statusbar: Option<ItemDrawFn> = Some(server_options_status_bar);

    let mut y = 272;
    let (fraglimit, flaglimit) = if gametype != GT_CTF {
        (field("Frag Limit:", limit_flags, y, 3, 3, statusbar), unused_field())
    } else {
        (unused_field(), field("Capture Limit:", limit_flags, y, 3, 3, statusbar))
    };

    y += BIGCHAR_HEIGHT + 2;
    let timelimit = field("Time Limit:", limit_flags, y, 3, 3, statusbar);

    let mut friendlyfire = MenuItem::new(MenuCommon::default(), ItemKind::RadioButton(MenuRadioButton::default()));
    if gametype >= GT_TEAM {
        y += BIGCHAR_HEIGHT + 2;
        friendlyfire.generic = MenuCommon {
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            x: OPTIONS_X,
            y,
            name: Some("Friendly Fire:".into()),
            ..Default::default()
        };
    }

    y += BIGCHAR_HEIGHT + 2;
    let pure = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            x: OPTIONS_X,
            y,
            name: Some("Pure Server:".into()),
            ..Default::default()
        },
        ItemKind::RadioButton(MenuRadioButton::default()),
    );

    let mut dedicated = MenuItem::new(MenuCommon::default(), ItemKind::SpinControl(MenuList::default()));
    if multiplayer {
        y += BIGCHAR_HEIGHT + 2;
        dedicated = MenuItem::new(
            MenuCommon {
                id: ID_DEDICATED,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                callback: Some(server_options_event),
                x: OPTIONS_X,
                y,
                name: Some("Dedicated:".into()),
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList { itemnames: names(&DEDICATED_LIST), ..Default::default() }),
        );
    }

    let mut hostname = unused_field();
    if multiplayer {
        y += BIGCHAR_HEIGHT + 2;
        hostname = field("Hostname:", QMF_SMALLFONT, y, 18, 64, None);
    }

    y += BIGCHAR_HEIGHT + 2;
    let punkbuster_item = MenuItem::new(
        MenuCommon {
            name: Some("Punkbuster:".into()),
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            id: 0,
            x: OPTIONS_X,
            y,
            ..Default::default()
        },
        ItemKind::SpinControl(MenuList {
            curvalue: punkbuster,
            itemnames: names(&crate::servers2::PUNKBUSTER_ITEMS),
            ..Default::default()
        }),
    );

    let mut y = 80;
    let bot_skill_name = "Bot Skill:";
    let bot_skill = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            name: Some(bot_skill_name.into()),
            x: 32 + (bot_skill_name.len() as i32 + 2) * SMALLCHAR_WIDTH,
            y,
            ..Default::default()
        },
        ItemKind::SpinControl(MenuList { itemnames: names(&BOT_SKILL_LIST), curvalue: 1, ..Default::default() }),
    );

    y += 2 * SMALLCHAR_HEIGHT;
    let player0 = MenuItem::new(
        MenuCommon { flags: QMF_SMALLFONT, x: 32 + SMALLCHAR_WIDTH, y, ..Default::default() },
        ItemKind::Text(MenuText { string: String::new(), color: COLOR_ORANGE, style: UI_LEFT | UI_SMALLFONT }),
    );

    let mut player_types = Vec::new();
    let mut player_names = Vec::new();
    let mut player_teams = Vec::new();
    for n in 0..PLAYER_SLOTS {
        player_types.push(MenuItem::new(
            MenuCommon {
                flags: QMF_SMALLFONT,
                id: ID_PLAYER_TYPE,
                callback: Some(server_options_event),
                x: 32,
                y,
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList { itemnames: names(&PLAYER_TYPE_LIST), ..Default::default() }),
        ));

        let x = 96;
        player_names.push(MenuItem::new(
            MenuCommon {
                flags: QMF_SMALLFONT,
                x,
                y,
                callback: Some(server_options_player_name_event),
                id: n as i32,
                ownerdraw: Some(player_name_draw),
                top: y,
                bottom: y + SMALLCHAR_HEIGHT,
                left: x - SMALLCHAR_HEIGHT / 2,
                right: x + 16 * SMALLCHAR_WIDTH,
                ..Default::default()
            },
            ItemKind::Text(MenuText { string: String::new(), color: COLOR_ORANGE, style: UI_SMALLFONT }),
        ));

        player_teams.push(MenuItem::new(
            MenuCommon { flags: QMF_SMALLFONT, x: 240, y, ..Default::default() },
            ItemKind::SpinControl(MenuList { itemnames: names(&PLAYER_TEAM_LIST), ..Default::default() }),
        ));

        y += SMALLCHAR_HEIGHT + 4;
    }

    let back = bitmap(
        MenuCommon {
            name: Some(GAMESERVER_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(server_options_event),
            id: ID_BACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(GAMESERVER_BACK1.into()), ..Default::default() },
    );

    let next = bitmap(
        MenuCommon {
            name: Some(GAMESERVER_NEXT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_INACTIVE | QMF_GRAYED | QMF_HIDDEN,
            callback: Some(server_options_event),
            id: ID_STARTSERVERNEXT,
            x: 640,
            y: 480 - 64 - 72,
            statusbar,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(GAMESERVER_NEXT1.into()), ..Default::default() },
    );

    let go = bitmap(
        MenuCommon {
            name: Some(GAMESERVER_FIGHT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(server_options_event),
            id: ID_GO,
            x: 640,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(GAMESERVER_FIGHT1.into()), ..Default::default() },
    );

    m.add_item(imp, banner)?;

    so.mappic = m.add_item(imp, mappic)?;
    m.add_item(imp, picframe)?;

    so.bot_skill = ItemSlot::new(m, imp, bot_skill, true)?;
    so.player0 = ItemSlot::new(m, imp, player0, true)?;
    let teams = gametype >= GT_TEAM;
    for (n, ((ty, name), team)) in player_types.into_iter().zip(player_names).zip(player_teams).enumerate() {
        so.player_type[n] = ItemSlot::new(m, imp, ty, n != 0)?;
        so.player_name[n] = ItemSlot::new(m, imp, name, true)?;
        so.player_team[n] = ItemSlot::new(m, imp, team, teams)?;
    }

    so.fraglimit = ItemSlot::new(m, imp, fraglimit, gametype != GT_CTF)?;
    so.flaglimit = ItemSlot::new(m, imp, flaglimit, gametype == GT_CTF)?;
    so.timelimit = ItemSlot::new(m, imp, timelimit, true)?;
    so.friendlyfire = ItemSlot::new(m, imp, friendlyfire, teams)?;
    so.pure = ItemSlot::new(m, imp, pure, true)?;
    so.dedicated = ItemSlot::new(m, imp, dedicated, multiplayer)?;
    so.hostname = ItemSlot::new(m, imp, hostname, multiplayer)?;

    m.add_item(imp, back)?;
    m.add_item(imp, next)?;
    m.add_item(imp, go)?;

    so.punkbuster = ItemSlot::new(m, imp, punkbuster_item, true)?;

    server_options_set_menu_items(ui, imp);
    Ok(())
}

/// `ServerOptions_Cache`.
pub fn server_options_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [
        GAMESERVER_BACK0,
        GAMESERVER_BACK1,
        GAMESERVER_FIGHT0,
        GAMESERVER_FIGHT1,
        GAMESERVER_SELECT,
        GAMESERVER_UNKNOWNMAP,
    ] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_ServerOptionsMenu`.
fn ui_server_options_menu(ui: &mut Ui, imp: &mut dyn UiImport, multiplayer: bool) -> Q3Result<()> {
    server_options_menu_init(ui, imp, multiplayer)?;
    ui_push_menu(ui, imp, MenuId::ServerOptions)
}

// ---------------------------------------------------------------------------
// BOT SELECT MENU

const BOTSELECT_BACK0: &str = "menu/art/back_0";
const BOTSELECT_BACK1: &str = "menu/art/back_1";
const BOTSELECT_ACCEPT0: &str = "menu/art/accept_0";
const BOTSELECT_ACCEPT1: &str = "menu/art/accept_1";
const BOTSELECT_SELECT: &str = "menu/art/opponents_select";
const BOTSELECT_SELECTED: &str = "menu/art/opponents_selected";
const BOTSELECT_ARROWS: &str = "menu/art/gs_arrows_0";
const BOTSELECT_ARROWSL: &str = "menu/art/gs_arrows_l";
const BOTSELECT_ARROWSR: &str = "menu/art/gs_arrows_r";

/// `UI_BotSelectMenu_SortCompare`.
fn ui_bot_select_menu_sort_compare(ui: &Ui, imp: &mut dyn UiImport, num1: i32, num2: i32) -> std::cmp::Ordering {
    let info1 = ui_get_bot_info_by_number(ui, imp, num1).unwrap_or_default();
    let info2 = ui_get_bot_info_by_number(ui, imp, num2).unwrap_or_default();

    let name1 = info::value_for_key(&info1, "name");
    let name2 = info::value_for_key(&info2, "name");

    cmp_nocase(name1, name2)
}

/// `UI_BotSelectMenu_BuildList` (`qsort` is a stable sort here).
fn ui_bot_select_menu_build_list(ui: &mut Ui, imp: &mut dyn UiImport) {
    let num_bots = ui_get_num_bots(ui).min(MAX_BOTS as i32);
    let bs = &mut ui.startserver.botselect;
    bs.modelpage = 0;
    bs.num_bots = num_bots;
    bs.numpages = num_bots / MAX_MODELSPERPAGE;
    if num_bots % MAX_MODELSPERPAGE != 0 {
        bs.numpages += 1;
    }

    // initialize the array
    let mut sorted: Vec<i32> = (0..num_bots).collect();

    // now sort it
    sorted.sort_by(|&a, &b| ui_bot_select_menu_sort_compare(ui, imp, a, b));
    ui.startserver.botselect.sorted_bot_nums = sorted;
}

/// `ServerPlayerIcon`: the icon of a `model/skin` (or `model`).
fn server_player_icon(imp: &mut dyn UiImport, model_and_skin: &str) -> Q3Result<String> {
    let model = strncpyz(model_and_skin, MAX_QPATH);
    let (model, skin) = match model.rfind('/') {
        Some(i) => (&model[..i], &model[i + 1..]),
        None => (model.as_str(), "default"),
    };

    let icon_name = strncpyz(&format!("models/players/{model}/icon_{skin}.tga"), MAX_QPATH);

    if imp.r_register_shader_no_mip(&icon_name)? == 0 && !eq_nocase(skin, "default") {
        return Ok(strncpyz(&format!("models/players/{model}/icon_default.tga"), MAX_QPATH));
    }
    Ok(icon_name)
}

/// `UI_BotSelectMenu_UpdateGrid`.
fn ui_bot_select_menu_update_grid(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let first = ui.startserver.botselect.modelpage * MAX_MODELSPERPAGE;
    for i in 0..(PLAYERGRID_ROWS * PLAYERGRID_COLS) as usize {
        let j = first + i as i32;
        let bs = &ui.startserver.botselect;
        let (pic, button, name_item) = (bs.pics[i], bs.picbuttons[i], bs.picnames[i]);
        if j < bs.num_bots {
            let info = ui_get_bot_info_by_number(ui, imp, bs.sorted_bot_nums[j as usize]).unwrap_or_default();
            let icon = server_player_icon(imp, info::value_for_key(&info, "model"))?;
            let name = clean_str(&strncpyz(info::value_for_key(&info, "name"), 16));
            let color = if bot_already_selected(ui, &name) { COLOR_RED } else { COLOR_ORANGE };
            let m = &mut ui.menus[MenuId::BotSelect];
            m.items[pic].generic.name = Some(icon.clone());
            let t = m.items[name_item].text_mut();
            t.color = color;
            t.string = name.clone();
            m.items[button].generic.flags &= !QMF_INACTIVE;
            let bs = &mut ui.startserver.botselect;
            bs.boticons[i] = icon;
            bs.botnames[i] = name;
        } else {
            // dead slot
            let m = &mut ui.menus[MenuId::BotSelect];
            m.items[pic].generic.name = None;
            m.items[button].generic.flags |= QMF_INACTIVE;
            m.items[name_item].text_mut().string.clear();
            ui.startserver.botselect.botnames[i].clear();
        }

        let m = &mut ui.menus[MenuId::BotSelect];
        m.items[pic].generic.flags &= !QMF_HIGHLIGHT;
        m.items[pic].bitmap_mut().shader = 0;
        m.items[button].generic.flags |= QMF_PULSEIFFOCUS;
    }

    // set selected model
    let bs = &ui.startserver.botselect;
    let m = &mut ui.menus[MenuId::BotSelect];
    let i = (bs.selectedmodel % MAX_MODELSPERPAGE) as usize;
    m.items[bs.pics[i]].generic.flags |= QMF_HIGHLIGHT;
    m.items[bs.picbuttons[i]].generic.flags &= !QMF_PULSEIFFOCUS;

    if bs.numpages > 1 {
        if bs.modelpage > 0 {
            m.items[bs.left].generic.flags &= !QMF_INACTIVE;
        } else {
            m.items[bs.left].generic.flags |= QMF_INACTIVE;
        }

        if bs.modelpage < bs.numpages - 1 {
            m.items[bs.right].generic.flags &= !QMF_INACTIVE;
        } else {
            m.items[bs.right].generic.flags |= QMF_INACTIVE;
        }
    } else {
        // hide left/right markers
        m.items[bs.left].generic.flags |= QMF_INACTIVE;
        m.items[bs.right].generic.flags |= QMF_INACTIVE;
    }
    Ok(())
}

/// `UI_BotSelectMenu_Default`.
fn ui_bot_select_menu_default(ui: &mut Ui, imp: &mut dyn UiImport, bot: &str) {
    let num_bots = ui.startserver.botselect.num_bots;
    let mut n = 0;
    while n < num_bots {
        let bot_info = ui_get_bot_info_by_number(ui, imp, n).unwrap_or_default();
        let test = info::value_for_key(&bot_info, "name");
        if eq_nocase(bot, test) {
            break;
        }
        n += 1;
    }
    let bs = &mut ui.startserver.botselect;
    if n == num_bots {
        bs.selectedmodel = 0;
        return;
    }

    match bs.sorted_bot_nums.iter().position(|&b| b == n) {
        None => bs.selectedmodel = 0,
        Some(i) => bs.selectedmodel = i as i32,
    }
}

/// `UI_BotSelectMenu_LeftEvent`.
fn ui_bot_select_menu_left_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    let bs = &mut ui.startserver.botselect;
    if bs.modelpage > 0 {
        bs.modelpage -= 1;
        bs.selectedmodel = bs.modelpage * MAX_MODELSPERPAGE;
        ui_bot_select_menu_update_grid(ui, imp)?;
    }
    Ok(())
}

/// `UI_BotSelectMenu_RightEvent`.
fn ui_bot_select_menu_right_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    let bs = &mut ui.startserver.botselect;
    if bs.modelpage < bs.numpages - 1 {
        bs.modelpage += 1;
        bs.selectedmodel = bs.modelpage * MAX_MODELSPERPAGE;
        ui_bot_select_menu_update_grid(ui, imp)?;
    }
    Ok(())
}

/// `UI_BotSelectMenu_BotEvent`.
fn ui_bot_select_menu_bot_event(ui: &mut Ui, _imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let bs = &mut ui.startserver.botselect;
    let m = &mut ui.menus[MenuId::BotSelect];
    for i in 0..(PLAYERGRID_ROWS * PLAYERGRID_COLS) as usize {
        m.items[bs.pics[i]].generic.flags &= !QMF_HIGHLIGHT;
        m.items[bs.picbuttons[i]].generic.flags |= QMF_PULSEIFFOCUS;
    }

    // set selected
    let i = r.id as usize;
    m.items[bs.pics[i]].generic.flags |= QMF_HIGHLIGHT;
    m.items[bs.picbuttons[i]].generic.flags &= !QMF_PULSEIFFOCUS;
    bs.selectedmodel = bs.modelpage * MAX_MODELSPERPAGE + i as i32;
    Ok(())
}

/// `UI_BotSelectMenu_BackEvent`.
fn ui_bot_select_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_BotSelectMenu_SelectEvent`.
fn ui_bot_select_menu_select_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;

    let bs = &ui.startserver.botselect;
    let name = strncpyz(&bs.botnames[(bs.selectedmodel % MAX_MODELSPERPAGE) as usize], 16);
    let so = &mut ui.startserver.serveroptions;
    so.new_bot = true;
    so.new_bot_name = name;
    Ok(())
}

/// `UI_BotSelectMenu_Cache`.
pub fn ui_bot_select_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [
        BOTSELECT_BACK0,
        BOTSELECT_BACK1,
        BOTSELECT_ACCEPT0,
        BOTSELECT_ACCEPT1,
        BOTSELECT_SELECT,
        BOTSELECT_SELECTED,
        BOTSELECT_ARROWS,
        BOTSELECT_ARROWSL,
        BOTSELECT_ARROWSR,
    ] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_BotSelectMenu_Init`.
fn ui_bot_select_menu_init(ui: &mut Ui, imp: &mut dyn UiImport, bot: &str) -> Q3Result<()> {
    ui.menus[MenuId::BotSelect] = Menu::default();
    ui.startserver.botselect = BotSelect::default();
    let m = &mut ui.menus[MenuId::BotSelect];
    m.wrap_around = true;
    m.fullscreen = true;

    ui_bot_select_menu_cache(ui, imp)?;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "SELECT BOT".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );

    let mut grid = Vec::new();
    let mut y = 80;
    for _i in 0..PLAYERGRID_ROWS {
        let mut x = 180;
        for _j in 0..PLAYERGRID_COLS {
            let k = grid.len() as i32;
            let pic = bitmap(
                MenuCommon { flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE, x, y, name: Some(String::new()), ..Default::default() },
                MenuBitmap {
                    width: 64,
                    height: 64,
                    focuspic: Some(BOTSELECT_SELECTED.into()),
                    focuscolor: Some(COLOR_RED),
                    ..Default::default()
                },
            );

            let button = bitmap(
                MenuCommon {
                    flags: QMF_LEFT_JUSTIFY | QMF_NODEFAULTINIT | QMF_PULSEIFFOCUS,
                    callback: Some(ui_bot_select_menu_bot_event),
                    id: k,
                    x: x - 16,
                    y: y - 16,
                    left: x,
                    top: y,
                    right: x + 64,
                    bottom: y + 64,
                    ..Default::default()
                },
                MenuBitmap {
                    width: 128,
                    height: 128,
                    focuspic: Some(BOTSELECT_SELECT.into()),
                    focuscolor: Some(COLOR_RED),
                    ..Default::default()
                },
            );

            let name = MenuItem::new(
                MenuCommon { flags: QMF_SMALLFONT, x: x + 32, y: y + 64, ..Default::default() },
                ItemKind::Text(MenuText { string: String::new(), color: COLOR_ORANGE, style: UI_CENTER | UI_SMALLFONT }),
            );

            grid.push((pic, button, name));
            x += 64 + 6;
        }
        y += 64 + SMALLCHAR_HEIGHT + 6;
    }

    let arrows = bitmap(
        MenuCommon { name: Some(BOTSELECT_ARROWS.into()), flags: QMF_INACTIVE, x: 260, y: 440, ..Default::default() },
        MenuBitmap { width: 128, height: 32, ..Default::default() },
    );

    let left = bitmap(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(ui_bot_select_menu_left_event),
            x: 260,
            y: 440,
            ..Default::default()
        },
        MenuBitmap { width: 64, height: 32, focuspic: Some(BOTSELECT_ARROWSL.into()), ..Default::default() },
    );

    let right = bitmap(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(ui_bot_select_menu_right_event),
            x: 321,
            y: 440,
            ..Default::default()
        },
        MenuBitmap { width: 64, height: 32, focuspic: Some(BOTSELECT_ARROWSR.into()), ..Default::default() },
    );

    let back = bitmap(
        MenuCommon {
            name: Some(BOTSELECT_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(ui_bot_select_menu_back_event),
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(BOTSELECT_BACK1.into()), ..Default::default() },
    );

    let go = bitmap(
        MenuCommon {
            name: Some(BOTSELECT_ACCEPT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(ui_bot_select_menu_select_event),
            x: 640,
            y: 480 - 64,
            ..Default::default()
        },
        MenuBitmap { width: 128, height: 64, focuspic: Some(BOTSELECT_ACCEPT1.into()), ..Default::default() },
    );

    let m = &mut ui.menus[MenuId::BotSelect];
    let bs = &mut ui.startserver.botselect;
    m.add_item(imp, banner)?;
    for (i, (pic, button, name)) in grid.into_iter().enumerate() {
        bs.pics[i] = m.add_item(imp, pic)?;
        bs.picbuttons[i] = m.add_item(imp, button)?;
        bs.picnames[i] = m.add_item(imp, name)?;
    }
    m.add_item(imp, arrows)?;
    bs.left = m.add_item(imp, left)?;
    bs.right = m.add_item(imp, right)?;
    m.add_item(imp, back)?;
    m.add_item(imp, go)?;

    ui_bot_select_menu_build_list(ui, imp);
    ui_bot_select_menu_default(ui, imp, bot);
    let bs = &mut ui.startserver.botselect;
    bs.modelpage = bs.selectedmodel / MAX_MODELSPERPAGE;
    ui_bot_select_menu_update_grid(ui, imp)
}

/// `UI_BotSelectMenu`.
pub fn ui_bot_select_menu(ui: &mut Ui, imp: &mut dyn UiImport, bot: &str) -> Q3Result<()> {
    ui_bot_select_menu_init(ui, imp, bot)?;
    ui_push_menu(ui, imp, MenuId::BotSelect)
}
