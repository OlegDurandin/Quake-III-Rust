//! Port of `code/q3_ui/ui_qmenu.c`: Quake's menu framework (the widgets,
//! `Menu_AddItem`, cursor movement, `Menu_Draw`, `Menu_DefaultKey`,
//! `Menu_Cache`).
//!
//! The widget functions that draw take the drawing state (`&UiStatic`),
//! the parent menu's cursor and the item; the ones that may call an item
//! callback take the whole [`Ui`] and the item's menu and index.

use q3_common::error::Q3Result;
use q3_shared::math::Vec4;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_proportional_size_scale, ui_proportional_string_width};
use crate::local::keys::*;
use crate::local::*;
use crate::mfield;
use crate::UiImport;

/// `Text_Init`.
fn text_init(t: &mut MenuItem) {
    t.generic.flags |= QMF_INACTIVE;
}

/// `Text_Draw`.
pub fn text_draw(uis: &UiStatic, imp: &mut dyn UiImport, t: &MenuItem) {
    let (x, y) = (t.generic.x, t.generic.y);
    let txt = t.text();

    // possible label, possible value
    let mut buff = t.generic.name.clone().unwrap_or_default();
    buff.push_str(&txt.string);

    let color = if t.generic.flags & QMF_GRAYED != 0 { TEXT_COLOR_DISABLED } else { txt.color };

    uis.draw_string(imp, x, y, &buff, txt.style, color);
}

/// `BText_Init`.
fn btext_init(t: &mut MenuItem) {
    t.generic.flags |= QMF_INACTIVE;
}

/// `BText_Draw`.
pub fn btext_draw(uis: &UiStatic, imp: &mut dyn UiImport, t: &MenuItem) {
    let (x, y) = (t.generic.x, t.generic.y);
    let txt = t.text();
    let color = if t.generic.flags & QMF_GRAYED != 0 { TEXT_COLOR_DISABLED } else { txt.color };
    uis.draw_banner_string(imp, x, y, &txt.string, txt.style, color);
}

/// `PText_Init`.
fn ptext_init(t: &mut MenuItem) {
    let (style, w) = {
        let txt = t.text();
        (txt.style, ui_proportional_string_width(&txt.string))
    };
    let size_scale = ui_proportional_size_scale(style);

    let mut x = t.generic.x;
    let y = t.generic.y;
    let w = (w as f32 * size_scale) as i32;
    let h = (PROP_HEIGHT as f32 * size_scale) as i32;

    if t.generic.flags & QMF_RIGHT_JUSTIFY != 0 {
        x -= w;
    } else if t.generic.flags & QMF_CENTER_JUSTIFY != 0 {
        x -= w / 2;
    }

    t.generic.left = (x as f32 - PROP_GAP_WIDTH as f32 * size_scale) as i32;
    t.generic.right = (x as f32 + w as f32 + PROP_GAP_WIDTH as f32 * size_scale) as i32;
    t.generic.top = y;
    t.generic.bottom = y + h;
}

/// `PText_Draw`.
pub fn ptext_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, t: &MenuItem) {
    let (x, y) = (t.generic.x, t.generic.y);
    let txt = t.text();

    let color = if t.generic.flags & QMF_GRAYED != 0 { TEXT_COLOR_DISABLED } else { txt.color };

    let mut style = txt.style;
    if t.generic.flags & QMF_PULSEIFFOCUS != 0 {
        if cursor == t.generic.menu_position {
            style |= UI_PULSE;
        } else {
            style |= UI_INVERSE;
        }
    }

    uis.draw_proportional_string(imp, x, y, &txt.string, style, color);
}

/// `Bitmap_Init`.
pub fn bitmap_init(b: &mut MenuItem) {
    let mut x = b.generic.x;
    let y = b.generic.y;
    let (w, h) = {
        let bm = b.bitmap();
        (bm.width.abs(), bm.height.abs())
    };

    if b.generic.flags & QMF_RIGHT_JUSTIFY != 0 {
        x -= w;
    } else if b.generic.flags & QMF_CENTER_JUSTIFY != 0 {
        x -= w / 2;
    }

    b.generic.left = x;
    b.generic.right = x + w;
    b.generic.top = y;
    b.generic.bottom = y + h;

    let bm = b.bitmap_mut();
    bm.shader = 0;
    bm.focusshader = 0;
}

/// `Bitmap_Draw`.
pub fn bitmap_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, b: &mut MenuItem) -> Q3Result<()> {
    let flags = b.generic.flags;
    let focused = cursor == b.generic.menu_position;
    let name = b.generic.name.clone();
    let mut x = b.generic.x as f32;
    let y = b.generic.y as f32;
    let bm = b.bitmap_mut();
    let w = bm.width as f32;
    let h = bm.height as f32;

    if flags & QMF_RIGHT_JUSTIFY != 0 {
        x -= w;
    } else if flags & QMF_CENTER_JUSTIFY != 0 {
        x -= w / 2.0;
    }

    // used to refresh shader
    if let Some(name) = &name
        && bm.shader == 0
    {
        bm.shader = imp.r_register_shader_no_mip(name)?;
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

    if flags & QMF_GRAYED != 0 {
        if bm.shader != 0 {
            imp.r_set_color(Some(COLOR_MD_GREY));
            uis.draw_handle_pic(imp, x, y, w, h, bm.shader);
            imp.r_set_color(None);
        }
    } else {
        if bm.shader != 0 {
            uis.draw_handle_pic(imp, x, y, w, h, bm.shader);
        }

        if (flags & (QMF_PULSE | QMF_PULSEIFFOCUS)) != 0 && focused {
            let mut color: Vec4 = match bm.focuscolor {
                Some(fc) => [fc[0], fc[1], fc[2], 0.0],
                None => PULSE_COLOR,
            };
            color[3] = 0.5 + 0.5 * ((uis.realtime / PULSE_DIVISOR) as f32).sin();

            imp.r_set_color(Some(color));
            uis.draw_handle_pic(imp, x, y, w, h, bm.focusshader);
            imp.r_set_color(None);
        } else if flags & QMF_HIGHLIGHT != 0 || (flags & QMF_HIGHLIGHT_IF_FOCUS != 0 && focused) {
            if let Some(fc) = bm.focuscolor {
                imp.r_set_color(Some(fc));
                uis.draw_handle_pic(imp, x, y, w, h, bm.focusshader);
                imp.r_set_color(None);
            } else {
                uis.draw_handle_pic(imp, x, y, w, h, bm.focusshader);
            }
        }
    }
    Ok(())
}

/// `strlen( generic.name )`, 0 without a name.
fn name_len(g: &MenuCommon) -> i32 {
    g.name.as_deref().map_or(0, |n| n.chars().count() as i32)
}

/// `Action_Init`.
fn action_init(a: &mut MenuItem) {
    // calculate bounds
    let len = name_len(&a.generic);

    // left justify text
    a.generic.left = a.generic.x;
    a.generic.right = a.generic.x + len * BIGCHAR_WIDTH;
    a.generic.top = a.generic.y;
    a.generic.bottom = a.generic.y + BIGCHAR_HEIGHT;
}

/// `Action_Draw`.
pub fn action_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, a: &MenuItem) {
    let g = &a.generic;
    let focused = cursor == g.menu_position;
    let (mut style, mut color) = (0, MENU_TEXT_COLOR);
    if g.flags & QMF_GRAYED != 0 {
        color = TEXT_COLOR_DISABLED;
    } else if g.flags & QMF_PULSEIFFOCUS != 0 && focused {
        color = TEXT_COLOR_HIGHLIGHT;
        style = UI_PULSE;
    } else if g.flags & QMF_HIGHLIGHT_IF_FOCUS != 0 && focused {
        color = TEXT_COLOR_HIGHLIGHT;
    } else if g.flags & QMF_BLINK != 0 {
        style = UI_BLINK;
        color = TEXT_COLOR_HIGHLIGHT;
    }

    let (x, y) = (g.x, g.y);

    uis.draw_string(imp, x, y, g.name.as_deref().unwrap_or(""), UI_LEFT | style, color);

    if focused {
        // draw cursor
        uis.draw_char(imp, x - BIGCHAR_WIDTH, y, 13, UI_LEFT | UI_BLINK, color);
    }
}

/// `RadioButton_Init`.
fn radio_button_init(rb: &mut MenuItem) {
    // calculate bounds
    let len = name_len(&rb.generic);

    rb.generic.left = rb.generic.x - (len + 1) * SMALLCHAR_WIDTH;
    rb.generic.right = rb.generic.x + 6 * SMALLCHAR_WIDTH;
    rb.generic.top = rb.generic.y;
    rb.generic.bottom = rb.generic.y + SMALLCHAR_HEIGHT;
}

/// `RadioButton_Key`.
fn radio_button_key(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, key: i32) -> Q3Result<SfxHandle> {
    let rb = &mut ui.menus[r];
    match key {
        K_MOUSE1 if rb.generic.flags & QMF_HASMOUSEFOCUS == 0 => {}
        K_MOUSE1 | K_JOY1 | K_JOY2 | K_JOY3 | K_JOY4 | K_ENTER | K_KP_ENTER | K_KP_LEFTARROW | K_LEFTARROW
        | K_KP_RIGHTARROW | K_RIGHTARROW => {
            let v = rb.radio_mut();
            v.curvalue = (v.curvalue == 0) as i32;
            call_callback(ui, imp, r, QM_ACTIVATED)?;
            return Ok(ui.uis.menu_move_sound);
        }
        _ => {}
    }

    // key not handled
    Ok(0)
}

/// `RadioButton_Draw`.
pub fn radio_button_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, rb: &MenuItem) {
    let g = &rb.generic;
    let (x, y) = (g.x, g.y);

    let focus = cursor == g.menu_position;

    let (color, style) = if g.flags & QMF_GRAYED != 0 {
        (TEXT_COLOR_DISABLED, UI_LEFT | UI_SMALLFONT)
    } else if focus {
        (TEXT_COLOR_HIGHLIGHT, UI_LEFT | UI_PULSE | UI_SMALLFONT)
    } else {
        (TEXT_COLOR_NORMAL, UI_LEFT | UI_SMALLFONT)
    };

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

    if let Some(name) = &g.name {
        uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, name, UI_RIGHT | UI_SMALLFONT, color);
    }

    if rb.radio().curvalue == 0 {
        uis.draw_handle_pic(imp, (x + SMALLCHAR_WIDTH) as f32, (y + 2) as f32, 16.0, 16.0, uis.rb_off);
        uis.draw_string(imp, x + SMALLCHAR_WIDTH + 16, y, "off", style, color);
    } else {
        uis.draw_handle_pic(imp, (x + SMALLCHAR_WIDTH) as f32, (y + 2) as f32, 16.0, 16.0, uis.rb_on);
        uis.draw_string(imp, x + SMALLCHAR_WIDTH + 16, y, "on", style, color);
    }
}

/// `Slider_Init`.
fn slider_init(s: &mut MenuItem) {
    // calculate bounds
    let len = name_len(&s.generic);

    s.generic.left = s.generic.x - (len + 1) * SMALLCHAR_WIDTH;
    s.generic.right = s.generic.x + (SLIDER_RANGE + 2 + 1) * SMALLCHAR_WIDTH;
    s.generic.top = s.generic.y;
    s.generic.bottom = s.generic.y + SMALLCHAR_HEIGHT;
}

/// `Slider_Key`.
fn slider_key(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, key: i32) -> Q3Result<SfxHandle> {
    let (move_sound, buzz_sound, cursorx) = (ui.uis.menu_move_sound, ui.uis.menu_buzz_sound, ui.uis.cursorx);
    let it = &mut ui.menus[r];
    let gx = it.generic.x;
    let s = it.slider_mut();

    let sound = match key {
        K_MOUSE1 => {
            let x = cursorx - gx - 2 * SMALLCHAR_WIDTH;
            let oldvalue = s.curvalue;
            s.curvalue = (x as f32 / (SLIDER_RANGE * SMALLCHAR_WIDTH) as f32) * (s.maxvalue - s.minvalue) + s.minvalue;

            if s.curvalue < s.minvalue {
                s.curvalue = s.minvalue;
            } else if s.curvalue > s.maxvalue {
                s.curvalue = s.maxvalue;
            }
            if s.curvalue != oldvalue { move_sound } else { 0 }
        }
        K_KP_LEFTARROW | K_LEFTARROW => {
            if s.curvalue > s.minvalue {
                s.curvalue -= 1.0;
                move_sound
            } else {
                buzz_sound
            }
        }
        K_KP_RIGHTARROW | K_RIGHTARROW => {
            if s.curvalue < s.maxvalue {
                s.curvalue += 1.0;
                move_sound
            } else {
                buzz_sound
            }
        }
        // key not handled
        _ => 0,
    };

    if sound != 0 {
        call_callback(ui, imp, r, QM_ACTIVATED)?;
    }

    Ok(sound)
}

/// `Slider_Draw`.
pub fn slider_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, it: &mut MenuItem) {
    let g = &it.generic;
    let (x, y) = (g.x, g.y);
    let focus = cursor == g.menu_position;

    let (color, style) = if g.flags & QMF_GRAYED != 0 {
        (TEXT_COLOR_DISABLED, UI_SMALLFONT)
    } else if focus {
        (TEXT_COLOR_HIGHLIGHT, UI_SMALLFONT | UI_PULSE)
    } else {
        (TEXT_COLOR_NORMAL, UI_SMALLFONT)
    };

    // draw label
    uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, g.name.as_deref().unwrap_or(""), UI_RIGHT | style, color);

    // draw slider
    imp.r_set_color(Some(color));
    uis.draw_handle_pic(imp, (x + SMALLCHAR_WIDTH) as f32, y as f32, 96.0, 16.0, uis.slider_bar);
    imp.r_set_color(None);

    // clamp thumb
    let s = it.slider_mut();
    if s.maxvalue > s.minvalue {
        s.range = ((s.curvalue - s.minvalue) / (s.maxvalue - s.minvalue)).clamp(0.0, 1.0);
    } else {
        s.range = 0.0;
    }

    // draw thumb
    let button = if style & UI_PULSE != 0 { uis.slider_button_1 } else { uis.slider_button_0 };

    let tx = (x as f32 + 2.0 * SMALLCHAR_WIDTH as f32 + (SLIDER_RANGE - 1) as f32 * SMALLCHAR_WIDTH as f32 * s.range) as i32;
    uis.draw_handle_pic(imp, (tx - 2) as f32, (y - 2) as f32, 12.0, 20.0, button);
}

/// `SpinControl_Init`.
fn spin_control_init(s: &mut MenuItem) {
    let len = name_len(&s.generic) * SMALLCHAR_WIDTH;
    s.generic.left = s.generic.x - SMALLCHAR_WIDTH - len;

    let l = s.list_mut();
    l.numitems = l.itemnames.len() as i32;
    let len = l.itemnames.iter().map(|n| n.chars().count() as i32).max().unwrap_or(0);

    s.generic.top = s.generic.y;
    s.generic.right = s.generic.x + (len + 1) * SMALLCHAR_WIDTH;
    s.generic.bottom = s.generic.y + SMALLCHAR_HEIGHT;
}

/// `SpinControl_Key`.
/// ioq3 fix: wrap keyboard selection at both ends of a spin control.
fn spin_control_key(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, key: i32) -> Q3Result<SfxHandle> {
    let move_sound = ui.uis.menu_move_sound;
    let s = ui.menus[r].list_mut();

    let sound = match key {
        K_KP_RIGHTARROW | K_RIGHTARROW | K_MOUSE1 => {
            s.curvalue += 1;
            if s.curvalue >= s.numitems {
                s.curvalue = 0;
            }
            move_sound
        }
        K_KP_LEFTARROW | K_LEFTARROW => {
            s.curvalue -= 1;
            if s.curvalue < 0 {
                s.curvalue = s.numitems - 1;
            }
            move_sound
        }
        _ => 0,
    };

    if sound != 0 {
        call_callback(ui, imp, r, QM_ACTIVATED)?;
    }

    Ok(sound)
}

/// `SpinControl_Draw`.
pub fn spin_control_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, s: &MenuItem) {
    let g = &s.generic;
    let (x, y) = (g.x, g.y);

    let mut style = UI_SMALLFONT;
    let focus = cursor == g.menu_position;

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

    let l = s.list();
    uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, g.name.as_deref().unwrap_or(""), style | UI_RIGHT, color);
    uis.draw_string(imp, x + SMALLCHAR_WIDTH, y, l.name(l.curvalue), style | UI_LEFT, color);
}

/// `ScrollList_Init`.
fn scroll_list_init(it: &mut MenuItem) {
    let flags = it.generic.flags;
    let l = it.list_mut();
    l.oldvalue = 0;
    l.curvalue = 0;
    l.top = 0;

    if l.columns == 0 {
        l.columns = 1;
        l.separation = 0;
    } else if l.separation == 0 {
        l.separation = 3;
    }

    let w = ((l.width + l.separation) * l.columns - l.separation) * SMALLCHAR_WIDTH;
    let h = l.height * SMALLCHAR_HEIGHT;

    let g = &mut it.generic;
    g.left = g.x;
    g.top = g.y;
    g.right = g.x + w;
    g.bottom = g.y + h;

    if flags & QMF_CENTER_JUSTIFY != 0 {
        g.left -= w / 2;
        g.right -= w / 2;
    }
}

/// `ScrollList_Key`.
/// ioq3 fix: the mouse wheel scrolls single-column lists without moving the selection.
pub fn scroll_list_key(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, key: i32) -> Q3Result<SfxHandle> {
    let (move_sound, buzz_sound, null_sound) = (ui.uis.menu_move_sound, ui.uis.menu_buzz_sound, ui.uis.menu_null_sound);
    let (cursorx, cursory) = (ui.uis.cursorx, ui.uis.cursory);
    {
        let it = &ui.menus[r];
        if key == K_MOUSE1 && it.generic.flags & QMF_HASMOUSEFOCUS != 0 {
            let l = it.list();
            let mut x = it.generic.x;
            let y = it.generic.y;
            let w = ((l.width + l.separation) * l.columns - l.separation) * SMALLCHAR_WIDTH;
            if it.generic.flags & QMF_CENTER_JUSTIFY != 0 {
                x -= w / 2;
            }
            // check scroll region
            if ui.uis.cursor_in_rect(x, y, w, l.height * SMALLCHAR_HEIGHT) {
                let cx = (cursorx - x) / SMALLCHAR_WIDTH;
                let column = cx / (l.width + l.separation);
                let cy = (cursory - y) / SMALLCHAR_HEIGHT;
                let index = column * l.height + cy;
                let l = ui.menus[r].list_mut();
                if l.top + index < l.numitems {
                    l.oldvalue = l.curvalue;
                    l.curvalue = l.top + index;

                    if l.oldvalue != l.curvalue && ui.menus[r].generic.callback.is_some() {
                        call_callback(ui, imp, r, QM_GOTFOCUS)?;
                        return Ok(move_sound);
                    }
                }
            }
            // absorbed, silent sound effect
            return Ok(null_sound);
        }
    }

    let has_callback = ui.menus[r].generic.callback.is_some();
    let l = ui.menus[r].list_mut();

    // the result of a key that moved the selection: the callback is told
    let moved = |ui: &mut Ui, imp: &mut dyn UiImport| -> Q3Result<SfxHandle> {
        call_callback(ui, imp, r, QM_GOTFOCUS)?;
        Ok(move_sound)
    };

    match key {
        K_MOUSE1 => {}

        K_MWHEELUP | K_MWHEELDOWN => {
            if l.columns > 1 {
                return Ok(null_sound);
            }
            let step = if l.height < 6 { 1 } else { 3 };
            let bottom = (l.numitems - l.height).max(0);
            let top = if key == K_MWHEELUP { (l.top - step).max(0) } else { (l.top + step).min(bottom) };
            if top == l.top {
                return Ok(buzz_sound);
            }
            l.top = top;
            call_callback(ui, imp, r, QM_GOTFOCUS)?;
            return Ok(null_sound);
        }

        K_KP_HOME | K_HOME => {
            l.oldvalue = l.curvalue;
            l.curvalue = 0;
            l.top = 0;

            if l.oldvalue != l.curvalue && has_callback {
                return moved(ui, imp);
            }
            return Ok(buzz_sound);
        }

        K_KP_END | K_END => {
            l.oldvalue = l.curvalue;
            l.curvalue = l.numitems - 1;
            if l.columns > 1 {
                let c = (l.curvalue / l.height + 1) * l.height;
                l.top = c - (l.columns * l.height);
            } else {
                l.top = l.curvalue - (l.height - 1);
            }
            if l.top < 0 {
                l.top = 0;
            }

            if l.oldvalue != l.curvalue && has_callback {
                return moved(ui, imp);
            }
            return Ok(buzz_sound);
        }

        K_PGUP | K_KP_PGUP => {
            if l.columns > 1 {
                return Ok(null_sound);
            }

            if l.curvalue > 0 {
                l.oldvalue = l.curvalue;
                l.curvalue -= l.height - 1;
                if l.curvalue < 0 {
                    l.curvalue = 0;
                }
                l.top = l.curvalue;
                if l.top < 0 {
                    l.top = 0;
                }

                return moved(ui, imp);
            }
            return Ok(buzz_sound);
        }

        K_PGDN | K_KP_PGDN => {
            if l.columns > 1 {
                return Ok(null_sound);
            }

            if l.curvalue < l.numitems - 1 {
                l.oldvalue = l.curvalue;
                l.curvalue += l.height - 1;
                if l.curvalue > l.numitems - 1 {
                    l.curvalue = l.numitems - 1;
                }
                l.top = l.curvalue - (l.height - 1);
                if l.top < 0 {
                    l.top = 0;
                }

                return moved(ui, imp);
            }
            return Ok(buzz_sound);
        }

        K_KP_UPARROW | K_UPARROW => {
            if l.curvalue == 0 {
                return Ok(buzz_sound);
            }

            l.oldvalue = l.curvalue;
            l.curvalue -= 1;

            if l.curvalue < l.top {
                if l.columns == 1 {
                    l.top -= 1;
                } else {
                    l.top -= l.height;
                }
            }

            return moved(ui, imp);
        }

        K_KP_DOWNARROW | K_DOWNARROW => {
            if l.curvalue == l.numitems - 1 {
                return Ok(buzz_sound);
            }

            l.oldvalue = l.curvalue;
            l.curvalue += 1;

            if l.curvalue >= l.top + l.columns * l.height {
                if l.columns == 1 {
                    l.top += 1;
                } else {
                    l.top += l.height;
                }
            }

            return moved(ui, imp);
        }

        K_KP_LEFTARROW | K_LEFTARROW => {
            if l.columns == 1 {
                return Ok(null_sound);
            }

            if l.curvalue < l.height {
                return Ok(buzz_sound);
            }

            l.oldvalue = l.curvalue;
            l.curvalue -= l.height;

            if l.curvalue < l.top {
                l.top -= l.height;
            }

            return moved(ui, imp);
        }

        K_KP_RIGHTARROW | K_RIGHTARROW => {
            if l.columns == 1 {
                return Ok(null_sound);
            }

            let c = l.curvalue + l.height;

            if c >= l.numitems {
                return Ok(buzz_sound);
            }

            l.oldvalue = l.curvalue;
            l.curvalue = c;

            if l.curvalue > l.top + l.columns * l.height - 1 {
                l.top += l.height;
            }

            return moved(ui, imp);
        }

        _ => {}
    }

    // cycle look for ascii key inside list items
    if !(0x20..=0x7e).contains(&key) {
        return Ok(0);
    }

    // force to lower for case insensitive compare
    let key = (key as u8).to_ascii_lowercase() as i32;

    // iterate list items
    for i in 1..=l.numitems {
        let j = (l.curvalue + i) % l.numitems;
        let c = l.name(j).chars().next().map_or(0, |c| q3_shared::latin1::char_to_byte(c).to_ascii_lowercase() as i32);

        if c == key {
            // set current item, mimic windows listbox scroll behavior
            if j < l.top {
                // behind top most item, set this as new top
                l.top = j;
            } else if j > l.top + l.height - 1 {
                // past end of list box, do page down
                l.top = (j + 1) - l.height;
            }

            if l.curvalue != j {
                l.oldvalue = l.curvalue;
                l.curvalue = j;
                return moved(ui, imp);
            }

            return Ok(buzz_sound);
        }
    }

    Ok(buzz_sound)
}

/// `ScrollList_Draw`.
pub fn scroll_list_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, it: &MenuItem) {
    let g = &it.generic;
    let l = it.list();
    let hasfocus = cursor == g.menu_position;

    let mut x = g.x;
    for column in 0..l.columns {
        let mut y = g.y;
        let base = l.top + column * l.height;
        for i in base..base + l.height {
            if i >= l.numitems {
                break;
            }

            let (color, mut style);
            if i == l.curvalue {
                let mut u = x - 2;
                if g.flags & QMF_CENTER_JUSTIFY != 0 {
                    u -= (l.width * SMALLCHAR_WIDTH) / 2 + 1;
                }

                uis.fill_rect(
                    imp,
                    u as f32,
                    y as f32,
                    (l.width * SMALLCHAR_WIDTH) as f32,
                    (SMALLCHAR_HEIGHT + 2) as f32,
                    LISTBAR_COLOR,
                );
                color = TEXT_COLOR_HIGHLIGHT;

                style = if hasfocus { UI_PULSE | UI_LEFT | UI_SMALLFONT } else { UI_LEFT | UI_SMALLFONT };
            } else {
                color = TEXT_COLOR_NORMAL;
                style = UI_LEFT | UI_SMALLFONT;
            }
            if g.flags & QMF_CENTER_JUSTIFY != 0 {
                style |= UI_CENTER;
            }

            uis.draw_string(imp, x, y, l.name(i), style, color);

            y += SMALLCHAR_HEIGHT;
        }
        x += (l.width + l.separation) * SMALLCHAR_WIDTH;
    }
}

impl Menu {
    /// `Menu_AddItem`: adds `item` (running the widget's init unless
    /// `QMF_NODEFAULTINIT`) and returns its index.
    pub fn add_item(&mut self, imp: &mut dyn UiImport, mut item: MenuItem) -> Q3Result<usize> {
        if self.items.len() >= MAX_MENUITEMS {
            return Err(imp.error("Menu_AddItem: excessive items"));
        }

        let index = self.items.len();
        item.generic.menu_position = index as i32;
        item.generic.flags &= !QMF_HASMOUSEFOCUS;

        // perform any item specific initializations
        if item.generic.flags & QMF_NODEFAULTINIT == 0 {
            match item.kind {
                ItemKind::Action => action_init(&mut item),
                ItemKind::Field(_) => mfield::menu_field_init(&mut item),
                ItemKind::SpinControl(_) => spin_control_init(&mut item),
                ItemKind::RadioButton(_) => radio_button_init(&mut item),
                ItemKind::Slider(_) => slider_init(&mut item),
                ItemKind::Bitmap(_) => bitmap_init(&mut item),
                ItemKind::Text(_) => text_init(&mut item),
                ItemKind::ScrollList(_) => scroll_list_init(&mut item),
                ItemKind::PText(_) => ptext_init(&mut item),
                ItemKind::BText(_) => btext_init(&mut item),
                ItemKind::Null => {
                    return Err(imp.error(&format!("Menu_Init: unknown type {}", MTYPE_NULL)));
                }
            }
        }

        self.items.push(item);
        Ok(index)
    }

    /// `Menu_AdjustCursor`: moves the cursor in direction `dir` to the
    /// next available item.
    pub fn adjust_cursor(&mut self, dir: i32) {
        let mut wrapped = false;

        loop {
            while self.cursor >= 0 && self.cursor < self.nitems() {
                let item = &self.items[self.cursor as usize];
                if item.generic.flags & (QMF_GRAYED | QMF_MOUSEONLY | QMF_INACTIVE) != 0 {
                    self.cursor += dir;
                } else {
                    break;
                }
            }

            if dir == 1 {
                if self.cursor >= self.nitems() {
                    if self.wrap_around {
                        if wrapped {
                            self.cursor = self.cursor_prev;
                            return;
                        }
                        self.cursor = 0;
                        wrapped = true;
                        continue;
                    }
                    self.cursor = self.cursor_prev;
                }
            } else if self.cursor < 0 {
                if self.wrap_around {
                    if wrapped {
                        self.cursor = self.cursor_prev;
                        return;
                    }
                    self.cursor = self.nitems() - 1;
                    wrapped = true;
                    continue;
                }
                self.cursor = self.cursor_prev;
            }
            return;
        }
    }
}

/// Calls the callback of item `r` (if it has one) with `event`.
pub fn call_callback(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    let it = &ui.menus[r];
    if let Some(cb) = it.generic.callback {
        let r = ItemRef { id: it.generic.id, ..r };
        cb(ui, imp, r, event)?;
    }
    Ok(())
}

/// The [`ItemRef`] of item `index` of `menu`.
pub fn item_ref(ui: &Ui, menu: MenuId, index: usize) -> ItemRef {
    ItemRef { menu, index, id: ui.menus[menu].items[index].generic.id }
}

/// `Menu_CursorMoved`.
pub fn menu_cursor_moved(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId) -> Q3Result<()> {
    let m = &ui.menus[menu];
    if m.cursor_prev == m.cursor {
        return Ok(());
    }
    let (prev, cur, n) = (m.cursor_prev, m.cursor, m.nitems());

    if prev >= 0 && prev < n {
        let r = item_ref(ui, menu, prev as usize);
        call_callback(ui, imp, r, QM_LOSTFOCUS)?;
    }

    if cur >= 0 && cur < n {
        let r = item_ref(ui, menu, cur as usize);
        call_callback(ui, imp, r, QM_GOTFOCUS)?;
    }
    Ok(())
}

/// `Menu_SetCursor`.
pub fn menu_set_cursor(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId, cursor: i32) -> Q3Result<()> {
    let m = &mut ui.menus[menu];
    let Some(item) = usize::try_from(cursor).ok().and_then(|c| m.items.get(c)) else { return Ok(()) };
    if item.generic.flags & (QMF_GRAYED | QMF_INACTIVE) != 0 {
        // cursor can't go there
        return Ok(());
    }

    m.cursor_prev = m.cursor;
    m.cursor = cursor;

    menu_cursor_moved(ui, imp, menu)
}

/// `Menu_SetCursorToItem`: items are addressed by index, so this is
/// [`menu_set_cursor`].
pub fn menu_set_cursor_to_item(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId, index: usize) -> Q3Result<()> {
    if index < ui.menus[menu].items.len() {
        menu_set_cursor(ui, imp, menu, index as i32)?;
    }
    Ok(())
}

/// The widget drawing of `Menu_Draw` for one item (what an owner draw
/// function calls to get the default look).
pub fn item_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let uis = &ui.uis;
    let m = &mut ui.menus[r.menu];
    let cursor = m.cursor;
    let it = &mut m.items[r.index];
    match it.mtype() {
        MTYPE_RADIOBUTTON => radio_button_draw(uis, imp, cursor, it),
        MTYPE_FIELD => mfield::menu_field_draw(uis, imp, cursor, it)?,
        MTYPE_SLIDER => slider_draw(uis, imp, cursor, it),
        MTYPE_SPINCONTROL => spin_control_draw(uis, imp, cursor, it),
        MTYPE_ACTION => action_draw(uis, imp, cursor, it),
        MTYPE_BITMAP => bitmap_draw(uis, imp, cursor, it)?,
        MTYPE_TEXT => text_draw(uis, imp, it),
        MTYPE_SCROLLLIST => scroll_list_draw(uis, imp, cursor, it),
        MTYPE_PTEXT => ptext_draw(uis, imp, cursor, it),
        MTYPE_BTEXT => btext_draw(uis, imp, it),
        t => return Err(imp.error(&format!("Menu_Draw: unknown type {t}"))),
    }
    Ok(())
}

/// `Menu_Draw`.
pub fn menu_draw(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId) -> Q3Result<()> {
    // draw menu
    let mut i = 0;
    while i < ui.menus[menu].items.len() {
        let r = item_ref(ui, menu, i);
        let g = &ui.menus[menu].items[i].generic;

        if g.flags & QMF_HIDDEN != 0 {
            i += 1;
            continue;
        }

        if let Some(ownerdraw) = g.ownerdraw {
            // total subclassing, owner draws everything
            ownerdraw(ui, imp, r)?;
        } else {
            item_draw(ui, imp, r)?;
        }

        if cfg!(debug_assertions) && ui.uis.debug {
            let g = &ui.menus[menu].items[i].generic;
            if g.flags & QMF_INACTIVE == 0 {
                let (x, y) = (g.left as f32, g.top as f32);
                let (w, h) = ((g.right - g.left + 1) as f32, (g.bottom - g.top + 1) as f32);
                let color = if g.flags & QMF_HASMOUSEFOCUS != 0 { COLOR_YELLOW } else { COLOR_WHITE };
                ui.uis.draw_rect(imp, x, y, w, h, color);
            }
        }
        i += 1;
    }

    if let Some(c) = ui.menus[menu].item_at_cursor()
        && let Some(statusbar) = ui.menus[menu].items[c].generic.statusbar
    {
        let r = item_ref(ui, menu, c);
        statusbar(ui, imp, r)?;
    }
    Ok(())
}

/// `Menu_ItemAtCursor`.
pub fn menu_item_at_cursor(m: &Menu) -> Option<usize> {
    m.item_at_cursor()
}

/// `Menu_ActivateItem`.
pub fn menu_activate_item(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId, index: usize) -> Q3Result<SfxHandle> {
    let r = item_ref(ui, menu, index);
    let it = &ui.menus[r];
    if it.generic.callback.is_some() {
        call_callback(ui, imp, r, QM_ACTIVATED)?;
        // the callback may have rebuilt the menu
        let silent = ui.menus[menu].items.get(index).is_some_and(|it| it.generic.flags & QMF_SILENT != 0);
        if !silent {
            return Ok(ui.uis.menu_move_sound);
        }
    }
    Ok(0)
}

/// `Menu_DefaultKey`.
pub fn menu_default_key(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId, mut key: i32) -> Q3Result<SfxHandle> {
    let mut sound = 0;

    // menu system keys
    if key == K_MOUSE2 || key == K_ESCAPE {
        ui_pop_menu(ui, imp)?;
        return Ok(ui.uis.menu_out_sound);
    }

    if ui.menus[menu].items.is_empty() {
        return Ok(0);
    }

    // route key stimulus to widget
    let item = ui.menus[menu].item_at_cursor();
    if let Some(idx) = item {
        let r = item_ref(ui, menu, idx);
        let it = &ui.menus[r];
        if it.generic.flags & (QMF_GRAYED | QMF_INACTIVE) == 0 {
            sound = match it.mtype() {
                MTYPE_SPINCONTROL => spin_control_key(ui, imp, r, key)?,
                MTYPE_RADIOBUTTON => radio_button_key(ui, imp, r, key)?,
                MTYPE_SLIDER => slider_key(ui, imp, r, key)?,
                MTYPE_SCROLLLIST => scroll_list_key(ui, imp, r, key)?,
                MTYPE_FIELD => {
                    let buzz = ui.uis.menu_buzz_sound;
                    mfield::menu_field_key(imp, buzz, &mut ui.menus[r], &mut key)
                }
                _ => 0,
            };

            if sound != 0 {
                // key was handled
                return Ok(sound);
            }
        }
    }

    // default handling
    let item_flags = |ui: &Ui| item.and_then(|i| ui.menus[menu].items.get(i)).map(|it| it.generic.flags);
    match key {
        K_F11 if cfg!(debug_assertions) => {
            ui.uis.debug = !ui.uis.debug;
        }
        K_F12 if cfg!(debug_assertions) => {
            imp.cmd_execute_text(ExecWhen::Append, "screenshot\n");
        }

        K_KP_UPARROW | K_UPARROW => {
            let m = &mut ui.menus[menu];
            let cursor_prev = m.cursor;
            m.cursor_prev = m.cursor;
            m.cursor -= 1;
            m.adjust_cursor(-1);
            if cursor_prev != m.cursor {
                menu_cursor_moved(ui, imp, menu)?;
                sound = ui.uis.menu_move_sound;
            }
        }

        K_TAB | K_KP_DOWNARROW | K_DOWNARROW => {
            let m = &mut ui.menus[menu];
            let cursor_prev = m.cursor;
            m.cursor_prev = m.cursor;
            m.cursor += 1;
            m.adjust_cursor(1);
            if cursor_prev != m.cursor {
                menu_cursor_moved(ui, imp, menu)?;
                sound = ui.uis.menu_move_sound;
            }
        }

        K_MOUSE1 | K_MOUSE3 => {
            if let (Some(idx), Some(flags)) = (item, item_flags(ui))
                && flags & QMF_HASMOUSEFOCUS != 0
                && flags & (QMF_GRAYED | QMF_INACTIVE) == 0
            {
                return menu_activate_item(ui, imp, menu, idx);
            }
        }

        K_JOY1 | K_JOY2 | K_JOY3 | K_JOY4 | K_KP_ENTER | K_ENTER => {
            if let (Some(idx), Some(flags)) = (item, item_flags(ui))
                && flags & (QMF_MOUSEONLY | QMF_GRAYED | QMF_INACTIVE) == 0
            {
                return menu_activate_item(ui, imp, menu, idx);
            }
        }
        k if (K_AUX1..=K_AUX16).contains(&k) => {
            if let (Some(idx), Some(flags)) = (item, item_flags(ui))
                && flags & (QMF_MOUSEONLY | QMF_GRAYED | QMF_INACTIVE) == 0
            {
                return menu_activate_item(ui, imp, menu, idx);
            }
        }
        _ => {}
    }

    Ok(sound)
}

/// `Menu_Cache`.
pub fn menu_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let uis = &mut ui.uis;
    uis.charset_cyrillic = imp.r_register_shader_no_mip(q3_shared::charset::CYRILLIC_SHADER)?;
    uis.charset = imp.r_register_shader_no_mip("gfx/2d/bigchars")?;
    uis.charset_prop = imp.r_register_shader_no_mip("menu/art/font1_prop.tga")?;
    uis.charset_prop_glow = imp.r_register_shader_no_mip("menu/art/font1_prop_glo.tga")?;
    uis.charset_prop_b = imp.r_register_shader_no_mip("menu/art/font2_prop.tga")?;
    uis.cursor = imp.r_register_shader_no_mip("menu/art/3_cursor2")?;
    uis.rb_on = imp.r_register_shader_no_mip("menu/art/switch_on")?;
    uis.rb_off = imp.r_register_shader_no_mip("menu/art/switch_off")?;

    uis.white_shader = imp.r_register_shader_no_mip("white")?;
    if uis.glconfig.hardware_type == GLHW_RAGEPRO {
        // the blend effect turns to shit with the normal
        uis.menu_back_shader = imp.r_register_shader_no_mip("menubackRagePro")?;
    } else {
        uis.menu_back_shader = imp.r_register_shader_no_mip("menuback")?;
    }
    uis.menu_back_no_logo_shader = imp.r_register_shader_no_mip("menubacknologo")?;

    uis.menu_in_sound = imp.s_register_sound("sound/misc/menu1.wav", false)?;
    uis.menu_move_sound = imp.s_register_sound("sound/misc/menu2.wav", false)?;
    uis.menu_out_sound = imp.s_register_sound("sound/misc/menu3.wav", false)?;
    uis.menu_buzz_sound = imp.s_register_sound("sound/misc/menu4.wav", false)?;
    uis.weapon_change_sound = imp.s_register_sound("sound/weapons/change.wav", false)?;

    // need a nonzero sound, make an empty sound for this
    uis.menu_null_sound = -1;

    uis.slider_bar = imp.r_register_shader_no_mip("menu/art/slider2")?;
    uis.slider_button_0 = imp.r_register_shader_no_mip("menu/art/sliderbutt_0")?;
    uis.slider_button_1 = imp.r_register_shader_no_mip("menu/art/sliderbutt_1")?;
    Ok(())
}
