//! Port of `code/q3_ui/ui_playermodel.c`: the PLAYER MODEL menu (a grid
//! of model/skin icons and the animated model).

use q3_bg::{LEGS_IDLE, TORSO_STAND, WP_MACHINEGUN};
use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, PITCH, ROLL, YAW};
use q3_shared::strings::{clean_str, eq_nocase, eq_nocase_n, strip_extension};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::players::{self, PlayerInfo};
use crate::{qmenu, UiImport};

const MODEL_BACK0: &str = "menu/art/back_0";
const MODEL_BACK1: &str = "menu/art/back_1";
const MODEL_SELECT: &str = "menu/art/opponents_select";
const MODEL_SELECTED: &str = "menu/art/opponents_selected";
const MODEL_FRAMEL: &str = "menu/art/frame1_l";
const MODEL_FRAMER: &str = "menu/art/frame1_r";
const MODEL_PORTS: &str = "menu/art/player_models_ports";
const MODEL_ARROWS: &str = "menu/art/gs_arrows_0";
const MODEL_ARROWSL: &str = "menu/art/gs_arrows_l";
const MODEL_ARROWSR: &str = "menu/art/gs_arrows_r";

const LOW_MEMORY: i32 = 5 * 1024 * 1024;

/// `playermodel_artlist`.
const PLAYERMODEL_ARTLIST: [&str; 10] = [
    MODEL_BACK0,
    MODEL_BACK1,
    MODEL_SELECT,
    MODEL_SELECTED,
    MODEL_FRAMEL,
    MODEL_FRAMER,
    MODEL_PORTS,
    MODEL_ARROWS,
    MODEL_ARROWSL,
    MODEL_ARROWSR,
];

const PLAYERGRID_COLS: i32 = 4;
const PLAYERGRID_ROWS: i32 = 4;
const MAX_MODELSPERPAGE: i32 = PLAYERGRID_ROWS * PLAYERGRID_COLS;

const MAX_PLAYERMODELS: usize = 256;

const ID_PLAYERPIC0: i32 = 0;
const ID_PREVPAGE: i32 = 100;
const ID_NEXTPAGE: i32 = 101;
const ID_BACK: i32 = 102;

/// The non-menu fields of `s_playermodel` (and the indices of its items).
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The indices of `pics[MAX_MODELSPERPAGE]` in the menu.
    pub pics: [usize; MAX_MODELSPERPAGE as usize],
    /// The indices of `picbuttons[MAX_MODELSPERPAGE]`.
    pub picbuttons: [usize; MAX_MODELSPERPAGE as usize],
    pub left: usize,
    pub right: usize,
    pub modelname: usize,
    pub skinname: usize,
    pub playername: usize,
    pub playerinfo: PlayerInfo,
    /// `modelnames[0..nummodels]` (`nummodels` is the length).
    pub modelnames: Vec<String>,
    pub modelpage: i32,
    pub numpages: i32,
    pub modelskin: String,
    pub selectedmodel: i32,
}

impl State {
    /// `nummodels`.
    fn nummodels(&self) -> i32 {
        self.modelnames.len() as i32
    }
}

/// The menu (`s_playermodel.menu`).
fn menu(ui: &mut Ui) -> &mut Menu {
    &mut ui.menus[MenuId::PlayerModel]
}

/// `PlayerModel_UpdateGrid`.
fn player_model_update_grid(ui: &mut Ui) {
    let s = &ui.playermodel;
    let m = &mut ui.menus[MenuId::PlayerModel];

    let first = s.modelpage * MAX_MODELSPERPAGE;
    for i in 0..(PLAYERGRID_ROWS * PLAYERGRID_COLS) as usize {
        let j = first + i as i32;
        let (pic, button) = (s.pics[i], s.picbuttons[i]);
        if j < s.nummodels() {
            // model/skin portrait
            m.items[pic].generic.name = Some(s.modelnames[j as usize].clone());
            m.items[button].generic.flags &= !QMF_INACTIVE;
        } else {
            // dead slot
            m.items[pic].generic.name = None;
            m.items[button].generic.flags |= QMF_INACTIVE;
        }

        m.items[pic].generic.flags &= !QMF_HIGHLIGHT;
        m.items[pic].bitmap_mut().shader = 0;
        m.items[button].generic.flags |= QMF_PULSEIFFOCUS;
    }

    if s.selectedmodel / MAX_MODELSPERPAGE == s.modelpage {
        // set selected model
        let i = (s.selectedmodel % MAX_MODELSPERPAGE) as usize;

        m.items[s.pics[i]].generic.flags |= QMF_HIGHLIGHT;
        m.items[s.picbuttons[i]].generic.flags &= !QMF_PULSEIFFOCUS;
    }

    if s.numpages > 1 {
        if s.modelpage > 0 {
            m.items[s.left].generic.flags &= !QMF_INACTIVE;
        } else {
            m.items[s.left].generic.flags |= QMF_INACTIVE;
        }

        if s.modelpage < s.numpages - 1 {
            m.items[s.right].generic.flags &= !QMF_INACTIVE;
        } else {
            m.items[s.right].generic.flags |= QMF_INACTIVE;
        }
    } else {
        // hide left/right markers
        m.items[s.left].generic.flags |= QMF_INACTIVE;
        m.items[s.right].generic.flags |= QMF_INACTIVE;
    }
}

/// `PlayerModel_UpdateModel`.
fn player_model_update_model(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.playermodel.playerinfo = PlayerInfo::default();

    let mut viewangles = Vec3::ZERO;
    viewangles[YAW] = 180.0 - 30.0;
    viewangles[PITCH] = 0.0;
    viewangles[ROLL] = 0.0;
    let moveangles = Vec3::ZERO;

    let s = &mut ui.playermodel;
    players::ui_player_info_set_model(imp, &mut s.playerinfo, &s.modelskin)?;
    players::ui_player_info_set_info(
        &mut ui.players,
        imp,
        &mut s.playerinfo,
        LEGS_IDLE,
        TORSO_STAND,
        viewangles,
        moveangles,
        WP_MACHINEGUN,
        false,
    )
}

/// `PlayerModel_SaveChanges`.
fn player_model_save_changes(ui: &mut Ui, imp: &mut dyn UiImport) {
    let modelskin = &ui.playermodel.modelskin;
    imp.cvar_set("model", modelskin);
    imp.cvar_set("headmodel", modelskin);
    imp.cvar_set("team_model", modelskin);
    imp.cvar_set("team_headmodel", modelskin);
}

/// `PlayerModel_MenuEvent`.
fn player_model_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_PREVPAGE => {
            if ui.playermodel.modelpage > 0 {
                ui.playermodel.modelpage -= 1;
                player_model_update_grid(ui);
            }
        }
        ID_NEXTPAGE => {
            if ui.playermodel.modelpage < ui.playermodel.numpages - 1 {
                ui.playermodel.modelpage += 1;
                player_model_update_grid(ui);
            }
        }
        ID_BACK => {
            player_model_save_changes(ui, imp);
            ui_pop_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `PlayerModel_MenuKey`.
fn player_model_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    let id = MenuId::PlayerModel;
    match key {
        K_KP_LEFTARROW | K_LEFTARROW => {
            let m = menu(ui);
            let picnum = m.item_at_cursor().map_or(-1, |c| m.items[c].generic.id - ID_PLAYERPIC0);
            if (0..=15).contains(&picnum) {
                if picnum > 0 {
                    let cursor = menu(ui).cursor - 1;
                    qmenu::menu_set_cursor(ui, imp, id, cursor)?;
                    return Ok(ui.uis.menu_move_sound);
                } else if ui.playermodel.modelpage > 0 {
                    ui.playermodel.modelpage -= 1;
                    let cursor = menu(ui).cursor + 15;
                    qmenu::menu_set_cursor(ui, imp, id, cursor)?;
                    player_model_update_grid(ui);
                    return Ok(ui.uis.menu_move_sound);
                } else {
                    return Ok(ui.uis.menu_buzz_sound);
                }
            }
        }

        K_KP_RIGHTARROW | K_RIGHTARROW => {
            let m = menu(ui);
            let picnum = m.item_at_cursor().map_or(-1, |c| m.items[c].generic.id - ID_PLAYERPIC0);
            if (0..=15).contains(&picnum) {
                let s = &ui.playermodel;
                if picnum < 15 && s.modelpage * MAX_MODELSPERPAGE + picnum + 1 < s.nummodels() {
                    let cursor = menu(ui).cursor + 1;
                    qmenu::menu_set_cursor(ui, imp, id, cursor)?;
                    return Ok(ui.uis.menu_move_sound);
                } else if picnum == 15 && s.modelpage < s.numpages - 1 {
                    ui.playermodel.modelpage += 1;
                    let cursor = menu(ui).cursor - 15;
                    qmenu::menu_set_cursor(ui, imp, id, cursor)?;
                    player_model_update_grid(ui);
                    return Ok(ui.uis.menu_move_sound);
                } else {
                    return Ok(ui.uis.menu_buzz_sound);
                }
            }
        }

        K_MOUSE2 | K_ESCAPE => {
            player_model_save_changes(ui, imp);
        }
        _ => {}
    }

    qmenu::menu_default_key(ui, imp, id, key)
}

/// Splits a model icon path `models/players/<model>/icon_<skin>` into
/// `(model/, skin)` (`buffptr` up to `pdest`, and `pdest + 5`).
fn split_icon_name(modelname: &str) -> Option<(&str, &str)> {
    let buffptr = modelname.get("models/players/".len()..)?;
    let pdest = buffptr.find("icon_")?;
    Some((&buffptr[..pdest], &buffptr[pdest + 5..]))
}

/// `Q_strncpyz( dst, src, maxlen )` (at most `maxlen - 1` characters) +
/// `Q_strupr`.
fn strncpyz_upper(src: &str, maxlen: usize) -> String {
    src.chars().take(maxlen.saturating_sub(1)).collect::<String>().to_ascii_uppercase()
}

/// Sets the model and skin labels from a split icon name (the "seperate
/// the model / skin name" blocks).
fn set_model_skin_names(ui: &mut Ui, model: &str, skin: &str) {
    // seperate the model name
    let maxlen = model.chars().count().min(16);
    let modelname = strncpyz_upper(model, maxlen);

    // seperate the skin name
    let maxlen = (skin.chars().count() + 1).min(16);
    let skinname = strncpyz_upper(skin, maxlen);

    let (mi, si) = (ui.playermodel.modelname, ui.playermodel.skinname);
    let m = menu(ui);
    m.items[mi].text_mut().string = modelname;
    m.items[si].text_mut().string = skinname;
}

/// `PlayerModel_PicEvent`.
fn player_model_pic_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let s = &ui.playermodel;
    let m = &mut ui.menus[MenuId::PlayerModel];
    for i in 0..(PLAYERGRID_ROWS * PLAYERGRID_COLS) as usize {
        // reset
        m.items[s.pics[i]].generic.flags &= !QMF_HIGHLIGHT;
        m.items[s.picbuttons[i]].generic.flags |= QMF_PULSEIFFOCUS;
    }

    // set selected
    let i = r.id - ID_PLAYERPIC0;
    m.items[s.pics[i as usize]].generic.flags |= QMF_HIGHLIGHT;
    m.items[s.picbuttons[i as usize]].generic.flags &= !QMF_PULSEIFFOCUS;

    // get model and strip icon_
    let modelnum = s.modelpage * MAX_MODELSPERPAGE + i;
    let Some(name) = s.modelnames.get(modelnum as usize).cloned() else { return Ok(()) };
    if let Some((model, skin)) = split_icon_name(&name) {
        // track the whole model/skin name
        let modelskin: String = format!("{model}{skin}").chars().take(63).collect();
        ui.playermodel.modelskin = modelskin;

        set_model_skin_names(ui, model, skin);

        ui.playermodel.selectedmodel = modelnum;

        if imp.memory_remaining() > LOW_MEMORY {
            player_model_update_model(ui, imp)?;
        }
    }
    Ok(())
}

/// `PlayerModel_DrawPlayer`.
fn player_model_draw_player(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let b = &ui.menus[r];
    let (x, y) = (b.generic.x, b.generic.y);
    let (w, h) = (b.bitmap().width, b.bitmap().height);

    if imp.memory_remaining() <= LOW_MEMORY {
        ui.uis.draw_proportional_string(imp, x, y + h / 2, "LOW MEMORY", UI_LEFT, COLOR_RED);
        return Ok(());
    }

    let Ui { uis, players, playermodel, .. } = ui;
    players::ui_draw_player(
        uis,
        players,
        imp,
        x as f32,
        y as f32,
        w as f32,
        h as f32,
        &mut playermodel.playerinfo,
        uis.realtime / 2,
    )
}

/// `PlayerModel_BuildList`.
fn player_model_build_list(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let precache = imp.cvar_variable_value("com_buildscript") != 0.0;

    let s = &mut ui.playermodel;
    s.modelpage = 0;
    s.modelnames.clear();

    // iterate directory of all player models
    let dirlist = imp.fs_get_file_list("models/players", "/");
    for dir in dirlist {
        if s.modelnames.len() >= MAX_PLAYERMODELS {
            break;
        }
        let dirptr = dir.strip_suffix('/').unwrap_or(&dir);

        if dirptr == "." || dirptr == ".." {
            continue;
        }

        // iterate all skin files in directory
        let filelist = imp.fs_get_file_list(&format!("models/players/{dirptr}"), "tga");
        for fileptr in filelist {
            if s.modelnames.len() >= MAX_PLAYERMODELS {
                break;
            }
            let skinname: String = strip_extension(&fileptr).chars().take(63).collect();

            // look for icon_????
            if eq_nocase_n(&skinname, "icon_", 5) {
                let name: String = format!("models/players/{dirptr}/{skinname}").chars().take(127).collect();
                s.modelnames.push(name);
                //if (s_playermodel.nummodels >= MAX_PLAYERMODELS)
                //	return;
            }

            if precache {
                imp.s_register_sound(&format!("sound/player/announce/{skinname}_wins.wav"), false)?;
            }
        }
    }

    //APSFIXME - Degenerate no models case

    s.numpages = s.nummodels() / MAX_MODELSPERPAGE;
    if s.nummodels() % MAX_MODELSPERPAGE != 0 {
        s.numpages += 1;
    }
    Ok(())
}

/// `PlayerModel_SetMenuItems`.
///
/// ioq3 fix: a model without a skin gets `/default`, so it is found in
/// the list.
fn player_model_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) {
    // name
    let name: String = imp.cvar_variable_string("name").chars().take(15).collect();
    let pn = ui.playermodel.playername;
    menu(ui).items[pn].text_mut().string = clean_str(&name);

    // model
    let mut modelskin: String = imp.cvar_variable_string("model").chars().take(63).collect();

    // use default skin if none is set
    if !modelskin.contains('/') {
        modelskin.push_str("/default");
        modelskin = modelskin.chars().take(63).collect();
    }
    ui.playermodel.modelskin = modelskin;

    // find model in our list
    for i in 0..ui.playermodel.modelnames.len() {
        // strip icon_
        let name = ui.playermodel.modelnames[i].clone();
        let Some((model, skin)) = split_icon_name(&name) else { continue };
        let modelskin = format!("{model}{skin}");

        if eq_nocase(&ui.playermodel.modelskin, &modelskin) {
            // found pic, set selection here
            ui.playermodel.selectedmodel = i as i32;
            ui.playermodel.modelpage = i as i32 / MAX_MODELSPERPAGE;

            set_model_skin_names(ui, model, skin);
            break;
        }
    }
}

/// `PlayerModel_MenuInit`.
fn player_model_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::PlayerModel] = Menu::default();
    ui.playermodel = State::default();

    player_model_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::PlayerModel];
    m.key = Some(player_model_menu_key);
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: Option<&str>, flags, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: name.map(Into::into), flags, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };
    let ptext = |x, y| {
        MenuItem::new(
            MenuCommon { flags: QMF_CENTER_JUSTIFY | QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::PText(MenuText { string: String::new(), style: UI_CENTER, color: TEXT_COLOR_NORMAL }),
        )
    };

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "PLAYER MODEL".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let framel = bitmap(Some(MODEL_FRAMEL), QMF_LEFT_JUSTIFY | QMF_INACTIVE, 0, 78, 256, 329);
    let framer = bitmap(Some(MODEL_FRAMER), QMF_LEFT_JUSTIFY | QMF_INACTIVE, 376, 76, 256, 334);
    let ports = bitmap(Some(MODEL_PORTS), QMF_LEFT_JUSTIFY | QMF_INACTIVE, 50, 59, 274, 274);

    let mut pics = Vec::new();
    let mut picbuttons = Vec::new();
    let mut y = 59;
    let mut k = 0;
    for _ in 0..PLAYERGRID_ROWS {
        let mut x = 50;
        for _ in 0..PLAYERGRID_COLS {
            let mut pic = bitmap(None, QMF_LEFT_JUSTIFY | QMF_INACTIVE, x, y, 64, 64);
            let b = pic.bitmap_mut();
            b.focuspic = Some(MODEL_SELECTED.into());
            b.focuscolor = Some(COLOR_RED);
            pics.push(pic);

            picbuttons.push(MenuItem::new(
                MenuCommon {
                    flags: QMF_LEFT_JUSTIFY | QMF_NODEFAULTINIT | QMF_PULSEIFFOCUS,
                    id: ID_PLAYERPIC0 + k,
                    callback: Some(player_model_pic_event),
                    x: x - 16,
                    y: y - 16,
                    left: x,
                    top: y,
                    right: x + 64,
                    bottom: y + 64,
                    ..Default::default()
                },
                ItemKind::Bitmap(MenuBitmap {
                    width: 128,
                    height: 128,
                    focuspic: Some(MODEL_SELECT.into()),
                    focuscolor: Some(COLOR_RED),
                    ..Default::default()
                }),
            ));

            x += 64 + 6;
            k += 1;
        }
        y += 64 + 6;
    }

    let playername = ptext(320, 440);
    let modelname = ptext(497, 54);
    let skinname = ptext(497, 394);

    let mut player = bitmap(None, QMF_INACTIVE, 400, -40, 32 * 10, 56 * 10);
    player.generic.ownerdraw = Some(player_model_draw_player);

    let arrows = bitmap(Some(MODEL_ARROWS), QMF_INACTIVE, 125, 340, 128, 32);

    let arrow = |id, x, focuspic: &str| {
        MenuItem::new(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(player_model_menu_event),
                id,
                x,
                y: 340,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 64, height: 32, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let left = arrow(ID_PREVPAGE, 125, MODEL_ARROWSL);
    let right = arrow(ID_NEXTPAGE, 125 + 61, MODEL_ARROWSR);

    let back = MenuItem::new(
        MenuCommon {
            name: Some(MODEL_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(player_model_menu_event),
            id: ID_BACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(MODEL_BACK1.into()), ..Default::default() }),
    );

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    m.add_item(imp, ports)?;
    let playername = m.add_item(imp, playername)?;
    let modelname = m.add_item(imp, modelname)?;
    let skinname = m.add_item(imp, skinname)?;

    let s = &mut ui.playermodel;
    for (i, (pic, button)) in pics.into_iter().zip(picbuttons).enumerate() {
        s.pics[i] = m.add_item(imp, pic)?;
        s.picbuttons[i] = m.add_item(imp, button)?;
    }

    m.add_item(imp, player)?;
    m.add_item(imp, arrows)?;
    s.left = m.add_item(imp, left)?;
    s.right = m.add_item(imp, right)?;
    m.add_item(imp, back)?;
    (s.playername, s.modelname, s.skinname) = (playername, modelname, skinname);

    // find all available models
    //	PlayerModel_BuildList();

    // set initial states
    player_model_set_menu_items(ui, imp);

    // update user interface
    player_model_update_grid(ui);
    player_model_update_model(ui, imp)
}

/// `PlayerModel_Cache`.
pub fn player_model_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for art in PLAYERMODEL_ARTLIST {
        imp.r_register_shader_no_mip(art)?;
    }

    player_model_build_list(ui, imp)?;
    for name in &ui.playermodel.modelnames {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_PlayerModelMenu`.
pub fn ui_player_model_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    player_model_menu_init(ui, imp)?;

    ui_push_menu(ui, imp, MenuId::PlayerModel)?;

    let pic = ui.playermodel.pics[(ui.playermodel.selectedmodel % MAX_MODELSPERPAGE) as usize];
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::PlayerModel, pic)
}
