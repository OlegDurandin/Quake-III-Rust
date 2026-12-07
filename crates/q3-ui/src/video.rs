//! Port of `code/q3_ui/ui_video.c`: the DRIVER INFO menu and the graphics
//! page of SYSTEM SETUP (graphics settings templates, driver, mode, colour
//! depth, fullscreen, lighting, geometry, texture detail / quality /
//! filter, applied with `vid_restart`).
//!
//! Uses the ioq3 resolution and aspect-ratio selectors.

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;
use q3_shared::latin1::decode_cstr;
use q3_shared::strings::eq_nocase;

use crate::atoms::{ui_cvar_variable_string, ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::{UiImport, qmenu};

// ---------------------------------------------------------------------------
// DRIVER INFORMATION MENU

const DRIVERINFO_FRAMEL: &str = "menu/art/frame2_l";
const DRIVERINFO_FRAMER: &str = "menu/art/frame1_r";
const DRIVERINFO_BACK0: &str = "menu/art/back_0";
const DRIVERINFO_BACK1: &str = "menu/art/back_1";

/// `driverinfo_artlist`.
const DRIVERINFO_ARTLIST: [&str; 4] = [DRIVERINFO_FRAMEL, DRIVERINFO_FRAMER, DRIVERINFO_BACK0, DRIVERINFO_BACK1];

const ID_DRIVERINFOBACK: i32 = 100;

/// `glDriverType_t`.
const GLDRV_ICD: i32 = 0;
const GLDRV_VOODOO: i32 = 2;
/// `glHardwareType_t`.
const GLHW_3DFX_2D3D: i32 = 1;

/// The non-menu fields of `s_driverinfo`.
#[derive(Debug, Clone, Default)]
pub struct DriverInfoState {
    /// `strings[0..numstrings]`: the extension names (from `stringbuff`).
    pub strings: Vec<String>,
}

/// `DriverInfo_Event`.
fn driver_info_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    if r.id == ID_DRIVERINFOBACK {
        ui_pop_menu(ui, imp)?;
    }
    Ok(())
}

/// `DriverInfo_MenuDraw`.
fn driver_info_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    qmenu::menu_draw(ui, imp, MenuId::DriverInfo)?;

    let uis = &ui.uis;
    let gl = &uis.glconfig;
    uis.draw_string(imp, 320, 80, "VENDOR", UI_CENTER | UI_SMALLFONT, COLOR_RED);
    uis.draw_string(imp, 320, 152, "PIXELFORMAT", UI_CENTER | UI_SMALLFONT, COLOR_RED);
    uis.draw_string(imp, 320, 192, "EXTENSIONS", UI_CENTER | UI_SMALLFONT, COLOR_RED);

    let style = UI_CENTER | UI_SMALLFONT;
    uis.draw_string(
        imp,
        320,
        80 + 16,
        &decode_cstr(&gl.vendor_string),
        style,
        TEXT_COLOR_NORMAL,
    );
    uis.draw_string(
        imp,
        320,
        96 + 16,
        &decode_cstr(&gl.version_string),
        style,
        TEXT_COLOR_NORMAL,
    );
    uis.draw_string(
        imp,
        320,
        112 + 16,
        &decode_cstr(&gl.renderer_string),
        style,
        TEXT_COLOR_NORMAL,
    );
    let pixelformat = format!(
        "color({}-bits) Z({}-bits) stencil({}-bits)",
        gl.color_bits, gl.depth_bits, gl.stencil_bits
    );
    uis.draw_string(imp, 320, 152 + 16, &pixelformat, style, TEXT_COLOR_NORMAL);

    // double column
    let strings = &ui.video.driverinfo.strings;
    let numstrings = strings.len();
    let mut y = 192 + 16;
    for i in 0..numstrings / 2 {
        uis.draw_string(
            imp,
            320 - 4,
            y,
            &strings[i * 2],
            UI_RIGHT | UI_SMALLFONT,
            TEXT_COLOR_NORMAL,
        );
        uis.draw_string(
            imp,
            320 + 4,
            y,
            &strings[i * 2 + 1],
            UI_LEFT | UI_SMALLFONT,
            TEXT_COLOR_NORMAL,
        );
        y += SMALLCHAR_HEIGHT;
    }

    if numstrings & 1 != 0 {
        uis.draw_string(
            imp,
            320,
            y,
            &strings[numstrings - 1],
            UI_CENTER | UI_SMALLFONT,
            TEXT_COLOR_NORMAL,
        );
    }
    Ok(())
}

/// `DriverInfo_Cache`.
pub fn driver_info_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // touch all our pics
    for art in DRIVERINFO_ARTLIST {
        imp.r_register_shader_no_mip(art)?;
    }
    Ok(())
}

/// The extension names of `extensions` as `UI_DriverInfo_Menu` splits
/// them: at most 40, and a name longer than 32 characters gets its last
/// character replaced by '>'.
fn driver_info_strings(extensions: &str) -> Vec<String> {
    // TTimo: overflow with particularly long GL extensions (such as the gf3)
    // https://zerowing.idsoftware.com/bugzilla/show_bug.cgi?id=399
    // NOTE: could have pushed the size of stringbuff, but the list is already out of the screen
    // (no matter what your resolution)
    let stringbuff: String = extensions.chars().take(1023).collect();

    // build null terminated extension strings
    let mut strings: Vec<String> = stringbuff
        .split(' ')
        .filter(|s| !s.is_empty())
        .take(40)
        .map(Into::into)
        .collect();

    // safety length strings for display
    for s in &mut strings {
        let len = s.chars().count();
        if len > 32 {
            *s = s.chars().take(len - 1).chain(std::iter::once('>')).collect();
        }
    }
    strings
}

/// `UI_DriverInfo_Menu`.
fn ui_driver_info_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::DriverInfo] = Menu::default();
    ui.video.driverinfo = DriverInfoState::default();

    driver_info_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::DriverInfo];
    m.fullscreen = true;
    m.draw = Some(driver_info_menu_draw);

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_INACTIVE,
                x,
                y,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width,
                height,
                ..Default::default()
            }),
        )
    };

    let banner = MenuItem::new(
        MenuCommon {
            x: 320,
            y: 16,
            ..Default::default()
        },
        ItemKind::BText(MenuText {
            string: "DRIVER INFO".into(),
            color: COLOR_WHITE,
            style: UI_CENTER,
        }),
    );
    let framel = bitmap(DRIVERINFO_FRAMEL, 0, 78, 256, 329);
    let framer = bitmap(DRIVERINFO_FRAMER, 376, 76, 256, 334);
    let back = MenuItem::new(
        MenuCommon {
            name: Some(DRIVERINFO_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(driver_info_event),
            id: ID_DRIVERINFOBACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap {
            width: 128,
            height: 64,
            focuspic: Some(DRIVERINFO_BACK1.into()),
            ..Default::default()
        }),
    );

    ui.video.driverinfo.strings = driver_info_strings(&decode_cstr(&ui.uis.glconfig.extensions_string));

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    m.add_item(imp, back)?;

    ui_push_menu(ui, imp, MenuId::DriverInfo)
}

// ---------------------------------------------------------------------------
// GRAPHICS OPTIONS MENU

const GRAPHICSOPTIONS_FRAMEL: &str = "menu/art/frame2_l";
const GRAPHICSOPTIONS_FRAMER: &str = "menu/art/frame1_r";
const GRAPHICSOPTIONS_BACK0: &str = "menu/art/back_0";
const GRAPHICSOPTIONS_BACK1: &str = "menu/art/back_1";
const GRAPHICSOPTIONS_ACCEPT0: &str = "menu/art/accept_0";
const GRAPHICSOPTIONS_ACCEPT1: &str = "menu/art/accept_1";

const RESOLUTIONS: [&str; 12] = [
    "320x240",
    "400x300",
    "512x384",
    "640x480",
    "800x600",
    "960x720",
    "1024x768",
    "1152x864",
    "1280x1024",
    "1600x1200",
    "2048x1536",
    "856x480",
];

const ID_RATIO: i32 = 110;
const ID_BACK2: i32 = 101;
const ID_FULLSCREEN: i32 = 102;
const ID_LIST: i32 = 103;
const ID_MODE: i32 = 104;
const ID_DRIVERINFO: i32 = 105;
const ID_GRAPHICS: i32 = 106;
const ID_DISPLAY: i32 = 107;
const ID_SOUND: i32 = 108;
const ID_NETWORK: i32 = 109;

/// `InitialVideoOptions_s`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InitialVideoOptions {
    pub mode: i32,
    pub fullscreen: i32,
    pub tq: i32,
    pub lighting: i32,
    pub colordepth: i32,
    pub texturebits: i32,
    pub geometry: i32,
    pub filter: i32,
    pub driver: i32,
    pub extensions: i32,
}

/// `IVO( mode, fullscreen, tq, lighting, colordepth, texturebits, geometry,
/// filter, driver, extensions )`.
#[allow(clippy::too_many_arguments)]
const fn ivo(
    mode: i32,
    fullscreen: i32,
    tq: i32,
    lighting: i32,
    colordepth: i32,
    texturebits: i32,
    geometry: i32,
    filter: i32,
    driver: i32,
    extensions: i32,
) -> InitialVideoOptions {
    InitialVideoOptions {
        mode,
        fullscreen,
        tq,
        lighting,
        colordepth,
        texturebits,
        geometry,
        filter,
        driver,
        extensions,
    }
}

/// `s_ivo_templates`.
const S_IVO_TEMPLATES: [InitialVideoOptions; 6] = [
    ivo(6, 1, 3, 0, 2, 2, 2, 1, 0, 1),
    ivo(4, 1, 2, 0, 2, 2, 1, 1, 0, 1), // JDC: this was tq 3
    ivo(3, 1, 2, 0, 0, 0, 1, 0, 0, 1),
    ivo(2, 1, 1, 0, 1, 0, 0, 0, 0, 1),
    ivo(2, 1, 1, 1, 1, 0, 0, 0, 0, 1),
    ivo(3, 1, 1, 0, 0, 0, 1, 0, 0, 1),
];

/// The indices of the items of `s_graphicsoptions`.
#[derive(Debug, Clone, Default)]
pub struct GraphicsOptionsItems {
    pub graphics: usize,
    pub list: usize,
    pub ratio: usize,
    pub mode: usize,
    pub driver: usize,
    pub tq: usize,
    pub fs: usize,
    pub lighting: usize,
    pub allow_extensions: usize,
    pub texturebits: usize,
    pub colordepth: usize,
    pub geometry: usize,
    pub filter: usize,
    pub driverinfo: usize,
    pub apply: usize,
    pub back: usize,
}

/// The globals of ui_video.c (besides its menus).
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `s_driverinfo`.
    pub driverinfo: DriverInfoState,
    /// `s_ivo`.
    pub ivo: InitialVideoOptions,
    /// `s_graphicsoptions`.
    pub items: GraphicsOptionsItems,
    resolutions: Vec<String>,
    detected: bool,
    ratios: Vec<String>,
    res_to_ratio: Vec<i32>,
    ratio_to_res: Vec<i32>,
}

/// The graphics options menu.
fn gmenu(ui: &mut Ui) -> &mut Menu {
    &mut ui.menus[MenuId::GraphicsOptions]
}

/// `curvalue` of the spin control at `i`.
fn cv(ui: &Ui, i: usize) -> i32 {
    ui.menus[MenuId::GraphicsOptions].items[i].list().curvalue
}

/// Sets `curvalue` of the spin control at `i`.
fn set_cv(ui: &mut Ui, i: usize, v: i32) {
    gmenu(ui).items[i].list_mut().curvalue = v;
}

/// `s_graphicsoptions.tq.curvalue`.
fn tq(ui: &Ui) -> f32 {
    ui.menus[MenuId::GraphicsOptions].items[ui.video.items.tq]
        .slider()
        .curvalue
}

/// `GraphicsOptions_GetResolutions`.
/// ioq3 fix: include detected modes and the current custom resolution.
fn graphics_options_get_resolutions(ui: &mut Ui, imp: &mut dyn UiImport) {
    let modes = imp.cvar_variable_string("r_availableModes");
    ui.video.detected = !modes.is_empty();
    ui.video.resolutions = if modes.is_empty() {
        RESOLUTIONS.iter().map(|s| s.to_string()).collect()
    } else {
        modes
            .chars()
            .take(1023)
            .collect::<String>()
            .split_ascii_whitespace()
            .take(31)
            .map(str::to_owned)
            .collect()
    };
    if ui.video.detected && ui.video.resolutions.len() < 31 {
        let current = format!("{}x{}", ui.uis.glconfig.vid_width, ui.uis.glconfig.vid_height);
        if !ui.video.resolutions.contains(&current) {
            ui.video.resolutions.push(current);
        }
    }
}

/// `GraphicsOptions_FindBuiltinResolution`.
/// ioq3 fix: translate the selected resolution to the renderer mode number.
fn graphics_options_find_builtin_resolution(ui: &Ui, mode: i32) -> i32 {
    if !ui.video.detected {
        return mode;
    }
    ui.video
        .resolutions
        .get(mode as usize)
        .and_then(|res| RESOLUTIONS.iter().position(|v| res.eq_ignore_ascii_case(v)))
        .map_or(-1, |i| i as i32)
}

/// `GraphicsOptions_FindDetectedResolution`.
/// ioq3 fix: locate a built-in renderer mode in the detected mode list.
fn graphics_options_find_detected_resolution(ui: &Ui, mode: i32) -> i32 {
    if !ui.video.detected {
        return mode;
    }
    RESOLUTIONS
        .get(mode as usize)
        .and_then(|res| ui.video.resolutions.iter().position(|v| v.eq_ignore_ascii_case(res)))
        .map_or(-1, |i| i as i32)
}

/// `GraphicsOptions_GetAspectRatios`.
/// ioq3 fix: group resolutions by their rounded display aspect ratio.
fn graphics_options_get_aspect_ratios(video: &mut State) {
    video.ratios.clear();
    video.ratio_to_res.clear();
    video.res_to_ratio.clear();
    for (r, res) in video.resolutions.iter().enumerate() {
        let (w, h) = res.split_once('x').unwrap_or(("0", "0"));
        let ratio = format!(
            "{:.2}:1",
            q3_shared::strings::atoi(w) as f32 / q3_shared::strings::atoi(h) as f32
        );
        let name = match ratio.as_str() {
            "1.25:1" => "5:4",
            "1.33:1" => "4:3",
            "1.50:1" => "3:2",
            "1.56:1" => "14:9",
            "1.60:1" => "16:10",
            "1.67:1" => "5:3",
            "1.78:1" => "16:9",
            other => other,
        };
        let idx = video.ratios.iter().position(|v| v == name).unwrap_or_else(|| {
            video.ratios.push(name.chars().take(7).collect());
            video.ratio_to_res.push(r as i32);
            video.ratios.len() - 1
        });
        video.res_to_ratio.push(idx as i32);
    }
}

/// `GraphicsOptions_GetInitialVideo`.
fn graphics_options_get_initial_video(ui: &mut Ui) {
    let it = &ui.video.items;
    ui.video.ivo = InitialVideoOptions {
        colordepth: cv(ui, it.colordepth),
        driver: cv(ui, it.driver),
        mode: cv(ui, it.mode),
        fullscreen: cv(ui, it.fs),
        extensions: cv(ui, it.allow_extensions),
        tq: tq(ui) as i32,
        lighting: cv(ui, it.lighting),
        geometry: cv(ui, it.geometry),
        filter: cv(ui, it.filter),
        texturebits: cv(ui, it.texturebits),
    };
}

/// `GraphicsOptions_CheckConfig`.
fn graphics_options_check_config(ui: &mut Ui) {
    let it = ui.video.items.clone();

    for (i, t) in S_IVO_TEMPLATES[..S_IVO_TEMPLATES.len() - 1].iter().enumerate() {
        if t.colordepth != cv(ui, it.colordepth) {
            continue;
        }
        if t.driver != cv(ui, it.driver) {
            continue;
        }
        if graphics_options_find_detected_resolution(ui, t.mode) != cv(ui, it.mode) {
            continue;
        }
        if t.fullscreen != cv(ui, it.fs) {
            continue;
        }
        if t.tq as f32 != tq(ui) {
            continue;
        }
        if t.lighting != cv(ui, it.lighting) {
            continue;
        }
        if t.geometry != cv(ui, it.geometry) {
            continue;
        }
        if t.filter != cv(ui, it.filter) {
            continue;
        }
        //		if ( s_ivo_templates[i].texturebits != s_graphicsoptions.texturebits.curvalue )
        //			continue;
        set_cv(ui, it.list, i as i32);
        return;
    }
    set_cv(ui, it.list, (S_IVO_TEMPLATES.len() - 1) as i32);
}

/// `GraphicsOptions_UpdateMenuItems`.
fn graphics_options_update_menu_items(ui: &mut Ui) {
    let it = ui.video.items.clone();

    if cv(ui, it.driver) == 1 {
        set_cv(ui, it.fs, 1);
        gmenu(ui).items[it.fs].generic.flags |= QMF_GRAYED;
        set_cv(ui, it.colordepth, 1);
    } else {
        gmenu(ui).items[it.fs].generic.flags &= !QMF_GRAYED;
    }

    if cv(ui, it.fs) == 0 || cv(ui, it.driver) == 1 {
        set_cv(ui, it.colordepth, 0);
        gmenu(ui).items[it.colordepth].generic.flags |= QMF_GRAYED;
    } else {
        gmenu(ui).items[it.colordepth].generic.flags &= !QMF_GRAYED;
    }

    if cv(ui, it.allow_extensions) == 0 && cv(ui, it.texturebits) == 0 {
        set_cv(ui, it.texturebits, 1);
    }

    gmenu(ui).items[it.apply].generic.flags |= QMF_HIDDEN | QMF_INACTIVE;

    let ivo = ui.video.ivo;
    let changed = ivo.mode != cv(ui, it.mode)
        || ivo.fullscreen != cv(ui, it.fs)
        || ivo.extensions != cv(ui, it.allow_extensions)
        || ivo.tq as f32 != tq(ui)
        || ivo.lighting != cv(ui, it.lighting)
        || ivo.colordepth != cv(ui, it.colordepth)
        || ivo.driver != cv(ui, it.driver)
        || ivo.texturebits != cv(ui, it.texturebits)
        || ivo.geometry != cv(ui, it.geometry)
        || ivo.filter != cv(ui, it.filter);
    if changed {
        gmenu(ui).items[it.apply].generic.flags &= !(QMF_HIDDEN | QMF_INACTIVE);
    }

    graphics_options_check_config(ui);
}

/// `GraphicsOptions_ApplyChanges`.
/// ioq3 fix: apply custom dimensions and use the stencil depth appropriate for the selected color depth.
fn graphics_options_apply_changes(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    _unused: ItemRef,
    notification: i32,
) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }
    let it = ui.video.items.clone();

    match cv(ui, it.texturebits) {
        0 => imp.cvar_set_value("r_texturebits", 0.0),
        1 => imp.cvar_set_value("r_texturebits", 16.0),
        2 => imp.cvar_set_value("r_texturebits", 32.0),
        _ => {}
    }
    imp.cvar_set_value("r_picmip", 3.0 - tq(ui));
    imp.cvar_set_value("r_allowExtensions", cv(ui, it.allow_extensions) as f32);
    let selected = cv(ui, it.mode).max(0);
    let mode = graphics_options_find_builtin_resolution(ui, selected);
    if mode == -1
        && let Some((w, h)) = ui
            .video
            .resolutions
            .get(selected as usize)
            .and_then(|s| s.split_once('x'))
    {
        imp.cvar_set("r_customwidth", w);
        imp.cvar_set("r_customheight", h);
    }
    imp.cvar_set_value("r_mode", mode as f32);
    imp.cvar_set_value("r_fullscreen", cv(ui, it.fs) as f32);
    match cv(ui, it.colordepth) {
        0 => {
            imp.cvar_set_value("r_colorbits", 0.0);
            imp.cvar_set_value("r_depthbits", 0.0);
            imp.cvar_reset("r_stencilbits");
        }
        1 => {
            imp.cvar_set_value("r_colorbits", 16.0);
            imp.cvar_set_value("r_depthbits", 16.0);
            imp.cvar_set_value("r_stencilbits", 0.0);
        }
        2 => {
            imp.cvar_set_value("r_colorbits", 32.0);
            imp.cvar_set_value("r_depthbits", 24.0);
            imp.cvar_set_value("r_stencilbits", 8.0);
        }
        _ => {}
    }
    imp.cvar_set_value("r_vertexLight", cv(ui, it.lighting) as f32);

    if cv(ui, it.geometry) == 2 {
        imp.cvar_set_value("r_lodBias", 0.0);
        imp.cvar_set_value("r_subdivisions", 4.0);
    } else if cv(ui, it.geometry) == 1 {
        imp.cvar_set_value("r_lodBias", 1.0);
        imp.cvar_set_value("r_subdivisions", 12.0);
    } else {
        imp.cvar_set_value("r_lodBias", 1.0);
        imp.cvar_set_value("r_subdivisions", 20.0);
    }

    if cv(ui, it.filter) != 0 {
        imp.cvar_set("r_textureMode", "GL_LINEAR_MIPMAP_LINEAR");
    } else {
        imp.cvar_set("r_textureMode", "GL_LINEAR_MIPMAP_NEAREST");
    }

    imp.cmd_execute_text(ExecWhen::Append, "vid_restart\n");
    Ok(())
}

/// `GraphicsOptions_Event`.
fn graphics_options_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    let it = ui.video.items.clone();

    match r.id {
        ID_RATIO | ID_MODE => {
            if r.id == ID_RATIO {
                set_cv(ui, it.mode, ui.video.ratio_to_res[cv(ui, it.ratio) as usize]);
            }
            // clamp 3dfx video modes
            if cv(ui, it.driver) == 1 {
                if cv(ui, it.mode) < 2 {
                    set_cv(ui, it.mode, 2);
                } else if cv(ui, it.mode) > 6 {
                    set_cv(ui, it.mode, 6);
                }
            }
            set_cv(
                ui,
                it.ratio,
                ui.video
                    .res_to_ratio
                    .get(cv(ui, it.mode) as usize)
                    .copied()
                    .unwrap_or(0),
            );
        }

        ID_LIST => {
            let ivo = S_IVO_TEMPLATES[cv(ui, it.list) as usize];

            let mode = graphics_options_find_detected_resolution(ui, ivo.mode);
            set_cv(ui, it.mode, mode);
            set_cv(
                ui,
                it.ratio,
                ui.video.res_to_ratio.get(mode as usize).copied().unwrap_or(0),
            );
            gmenu(ui).items[it.tq].slider_mut().curvalue = ivo.tq as f32;
            set_cv(ui, it.lighting, ivo.lighting);
            set_cv(ui, it.colordepth, ivo.colordepth);
            set_cv(ui, it.texturebits, ivo.texturebits);
            set_cv(ui, it.geometry, ivo.geometry);
            set_cv(ui, it.filter, ivo.filter);
            set_cv(ui, it.fs, ivo.fullscreen);
        }

        ID_DRIVERINFO => ui_driver_info_menu(ui, imp)?,

        ID_BACK2 => ui_pop_menu(ui, imp)?,

        ID_GRAPHICS => {}

        ID_DISPLAY => {
            ui_pop_menu(ui, imp)?;
            crate::display::ui_display_options_menu(ui, imp)?;
        }

        ID_SOUND => {
            ui_pop_menu(ui, imp)?;
            crate::sound::ui_sound_options_menu(ui, imp)?;
        }

        ID_NETWORK => {
            ui_pop_menu(ui, imp)?;
            crate::network::ui_network_options_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `GraphicsOptions_TQEvent`.
fn graphics_options_tq_event(ui: &mut Ui, _imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    let i = ui.video.items.tq;
    let s = gmenu(ui).items[i].slider_mut();
    s.curvalue = (s.curvalue + 0.5) as i32 as f32;
    Ok(())
}

/// `GraphicsOptions_MenuDraw`.
pub fn graphics_options_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    //APSFIX - rework this
    graphics_options_update_menu_items(ui);

    qmenu::menu_draw(ui, imp, MenuId::GraphicsOptions)
}

/// `GraphicsOptions_SetMenuItems`.
fn graphics_options_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) {
    let it = ui.video.items.clone();

    let mut mode = graphics_options_find_detected_resolution(ui, imp.cvar_variable_value("r_mode") as i32);
    if mode < 0 || mode as usize >= ui.video.resolutions.len() {
        mode = if ui.video.detected {
            let custom = format!(
                "{}x{}",
                imp.cvar_variable_string("r_customwidth"),
                imp.cvar_variable_string("r_customheight")
            );
            ui.video
                .resolutions
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&custom))
                .unwrap_or(0) as i32
        } else {
            3
        };
    }
    set_cv(ui, it.mode, mode);
    set_cv(ui, it.ratio, ui.video.res_to_ratio[mode as usize]);
    set_cv(ui, it.fs, imp.cvar_variable_value("r_fullscreen") as i32);
    set_cv(
        ui,
        it.allow_extensions,
        imp.cvar_variable_value("r_allowExtensions") as i32,
    );
    let tq = ((3.0 - imp.cvar_variable_value("r_picmip")) as i32).clamp(0, 3) as f32;
    gmenu(ui).items[it.tq].slider_mut().curvalue = tq;

    set_cv(
        ui,
        it.lighting,
        (imp.cvar_variable_value("r_vertexLight") != 0.0) as i32,
    );
    let texturebits = match imp.cvar_variable_value("r_texturebits") as i32 {
        16 => 1,
        32 => 2,
        _ => 0,
    };
    set_cv(ui, it.texturebits, texturebits);

    if eq_nocase(
        &ui_cvar_variable_string(imp, "r_textureMode"),
        "GL_LINEAR_MIPMAP_NEAREST",
    ) {
        set_cv(ui, it.filter, 0);
    } else {
        set_cv(ui, it.filter, 1);
    }

    if imp.cvar_variable_value("r_lodBias") > 0.0 {
        if imp.cvar_variable_value("r_subdivisions") >= 20.0 {
            set_cv(ui, it.geometry, 0);
        } else {
            set_cv(ui, it.geometry, 1);
        }
    } else {
        set_cv(ui, it.geometry, 2);
    }

    let colordepth = match imp.cvar_variable_value("r_colorbits") as i32 {
        16 => 1,
        32 => 2,
        _ => 0,
    };
    set_cv(ui, it.colordepth, colordepth);

    if cv(ui, it.fs) == 0 {
        set_cv(ui, it.colordepth, 0);
    }
    if cv(ui, it.driver) == 1 {
        set_cv(ui, it.colordepth, 1);
    }
}

/// `GraphicsOptions_MenuInit`.
pub fn graphics_options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    const S_DRIVER_NAMES: [&str; 2] = ["Default", "Voodoo"];
    const TQ_NAMES: [&str; 3] = ["Default", "16 bit", "32 bit"];
    const S_GRAPHICS_OPTIONS_NAMES: [&str; 6] = [
        "Very High Quality",
        "High Quality",
        "Normal",
        "Fast",
        "Fastest",
        "Custom",
    ];
    const LIGHTING_NAMES: [&str; 2] = ["Lightmap", "Vertex"];
    const COLORDEPTH_NAMES: [&str; 3] = ["Default", "16 bit", "32 bit"];
    const FILTER_NAMES: [&str; 2] = ["Bilinear", "Trilinear"];
    const QUALITY_NAMES: [&str; 3] = ["Low", "Medium", "High"];
    const ENABLED_NAMES: [&str; 2] = ["Off", "On"];

    // zero set all our globals
    ui.menus[MenuId::GraphicsOptions] = Menu::default();
    ui.video.items = GraphicsOptionsItems::default();

    graphics_options_cache(ui, imp)?;

    graphics_options_get_resolutions(ui, imp);
    graphics_options_get_aspect_ratios(&mut ui.video);
    let glconfig_driver_type = ui.uis.glconfig.driver_type;
    let glconfig_hardware_type = ui.uis.glconfig.hardware_type;

    let m = &mut ui.menus[MenuId::GraphicsOptions];
    m.wrap_around = true;
    m.fullscreen = true;
    m.draw = Some(graphics_options_menu_draw);

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_INACTIVE,
                x,
                y,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width,
                height,
                ..Default::default()
            }),
        )
    };
    let tab = |id, flags, y, string: &str| {
        MenuItem::new(
            MenuCommon {
                flags,
                id,
                callback: Some(graphics_options_event),
                x: 216,
                y,
                ..Default::default()
            },
            ItemKind::PText(MenuText {
                string: string.into(),
                style: UI_RIGHT,
                color: COLOR_RED,
            }),
        )
    };
    let spin = |name: &str, y, names: &[&str]| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                x: 400,
                y,
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: names.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }),
        )
    };

    let banner = MenuItem::new(
        MenuCommon {
            x: 320,
            y: 16,
            ..Default::default()
        },
        ItemKind::BText(MenuText {
            string: "SYSTEM SETUP".into(),
            color: COLOR_WHITE,
            style: UI_CENTER,
        }),
    );
    let framel = bitmap(GRAPHICSOPTIONS_FRAMEL, 0, 78, 256, 329);
    let framer = bitmap(GRAPHICSOPTIONS_FRAMER, 376, 76, 256, 334);

    let graphics = tab(ID_GRAPHICS, QMF_RIGHT_JUSTIFY, 240 - 2 * PROP_HEIGHT, "GRAPHICS");
    let display = tab(
        ID_DISPLAY,
        QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
        240 - PROP_HEIGHT,
        "DISPLAY",
    );
    let sound = tab(ID_SOUND, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240, "SOUND");
    let network = tab(
        ID_NETWORK,
        QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
        240 + PROP_HEIGHT,
        "NETWORK",
    );

    let mut y = 240 - 7 * (BIGCHAR_HEIGHT + 2);
    let mut list = spin("Graphics Settings:", y, &S_GRAPHICS_OPTIONS_NAMES);
    list.generic.callback = Some(graphics_options_event);
    list.generic.id = ID_LIST;
    y += 2 * (BIGCHAR_HEIGHT + 2);

    let mut driver = spin("GL Driver:", y, &S_DRIVER_NAMES);
    driver.list_mut().curvalue = (glconfig_driver_type == GLDRV_VOODOO) as i32;
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_allowExtensions"
    let allow_extensions = spin("GL Extensions:", y, &ENABLED_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_mode"
    let mut ratio = spin("Aspect Ratio:", y, &[]);
    ratio.list_mut().itemnames.clone_from(&ui.video.ratios);
    ratio.generic.id = ID_RATIO;
    ratio.generic.callback = Some(graphics_options_event);
    y += BIGCHAR_HEIGHT + 2;
    let mut mode = spin("Video Mode:", y, &[]);
    mode.list_mut().itemnames.clone_from(&ui.video.resolutions);
    mode.generic.callback = Some(graphics_options_event);
    mode.generic.id = ID_MODE;
    y += BIGCHAR_HEIGHT + 2;

    // references "r_colorbits"
    let colordepth = spin("Color Depth:", y, &COLORDEPTH_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_fullscreen"
    let fs = spin("Fullscreen:", y, &ENABLED_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_vertexLight"
    let lighting = spin("Lighting:", y, &LIGHTING_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_lodBias" & "subdivisions"
    let geometry = spin("Geometric Detail:", y, &QUALITY_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_picmip"
    let tq = MenuItem::new(
        MenuCommon {
            name: Some("Texture Detail:".into()),
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            x: 400,
            y,
            callback: Some(graphics_options_tq_event),
            ..Default::default()
        },
        ItemKind::Slider(MenuSlider {
            minvalue: 0.0,
            maxvalue: 3.0,
            ..Default::default()
        }),
    );
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_textureBits"
    let texturebits = spin("Texture Quality:", y, &TQ_NAMES);
    y += BIGCHAR_HEIGHT + 2;

    // references/modifies "r_textureMode"
    let filter = spin("Texture Filter:", y, &FILTER_NAMES);
    y += 2 * BIGCHAR_HEIGHT;

    let driverinfo = MenuItem::new(
        MenuCommon {
            flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(graphics_options_event),
            id: ID_DRIVERINFO,
            x: 320,
            y,
            ..Default::default()
        },
        ItemKind::PText(MenuText {
            string: "Driver Info".into(),
            style: UI_CENTER | UI_SMALLFONT,
            color: COLOR_RED,
        }),
    );

    let back = MenuItem::new(
        MenuCommon {
            name: Some(GRAPHICSOPTIONS_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(graphics_options_event),
            id: ID_BACK2,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap {
            width: 128,
            height: 64,
            focuspic: Some(GRAPHICSOPTIONS_BACK1.into()),
            ..Default::default()
        }),
    );

    let apply = MenuItem::new(
        MenuCommon {
            name: Some(GRAPHICSOPTIONS_ACCEPT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_HIDDEN | QMF_INACTIVE,
            callback: Some(graphics_options_apply_changes),
            x: 640,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap {
            width: 128,
            height: 64,
            focuspic: Some(GRAPHICSOPTIONS_ACCEPT1.into()),
            ..Default::default()
        }),
    );

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;

    let it = GraphicsOptionsItems {
        graphics: m.add_item(imp, graphics)?,
        list: {
            m.add_item(imp, display)?;
            m.add_item(imp, sound)?;
            m.add_item(imp, network)?;
            m.add_item(imp, list)?
        },
        driver: m.add_item(imp, driver)?,
        allow_extensions: m.add_item(imp, allow_extensions)?,
        ratio: m.add_item(imp, ratio)?,
        mode: m.add_item(imp, mode)?,
        colordepth: m.add_item(imp, colordepth)?,
        fs: m.add_item(imp, fs)?,
        lighting: m.add_item(imp, lighting)?,
        geometry: m.add_item(imp, geometry)?,
        tq: m.add_item(imp, tq)?,
        texturebits: m.add_item(imp, texturebits)?,
        filter: m.add_item(imp, filter)?,
        driverinfo: m.add_item(imp, driverinfo)?,
        back: m.add_item(imp, back)?,
        apply: m.add_item(imp, apply)?,
    };
    let driver_index = it.driver;
    ui.video.items = it;
    let _ = ID_FULLSCREEN;

    graphics_options_set_menu_items(ui, imp);
    graphics_options_get_initial_video(ui);

    if glconfig_driver_type == GLDRV_ICD && glconfig_hardware_type == GLHW_3DFX_2D3D {
        gmenu(ui).items[driver_index].generic.flags |= QMF_HIDDEN | QMF_INACTIVE;
    }
    Ok(())
}

/// `GraphicsOptions_Cache`.
pub fn graphics_options_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_FRAMEL)?;
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_FRAMER)?;
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_BACK0)?;
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_BACK1)?;
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_ACCEPT0)?;
    imp.r_register_shader_no_mip(GRAPHICSOPTIONS_ACCEPT1)?;
    Ok(())
}

/// `UI_GraphicsOptionsMenu`.
pub fn ui_graphics_options_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    graphics_options_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::GraphicsOptions)?;
    let graphics = ui.video.items.graphics;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::GraphicsOptions, graphics)
}
