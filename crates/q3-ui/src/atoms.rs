//! Port of `code/q3_ui/ui_atoms.c`: drawing primitives in the 640x480
//! virtual screen, the menu stack, key/mouse dispatch, `UI_Refresh`,
//! `UI_Init` and the console commands.

use q3_common::error::Q3Result;
use q3_shared::math::{G_COLOR_TABLE, Vec4};
use q3_shared::strings::{color_index, eq_nocase, is_color_string};
use q3_shared::ExecWhen;

use crate::local::*;
use crate::{qmenu, ui_menu, UiImport};

/// `Com_Error`. ioq3 fix: bound the formatted UI message to its 1024-byte buffer.
pub fn com_error(imp: &mut dyn UiImport, message: &str) -> q3_common::error::ComError {
    imp.error(&message.chars().take(1023).collect::<String>())
}

/// `Com_Printf`. ioq3 fix: bound the formatted UI message to its 1024-byte buffer.
pub fn com_printf(imp: &mut dyn UiImport, message: &str) {
    imp.print(&message.chars().take(1023).collect::<String>());
}

/// `UI_ClampCvar`.
pub fn ui_clamp_cvar(min: f32, max: f32, value: f32) -> f32 {
    if value < min {
        return min;
    }
    if value > max {
        return max;
    }
    value
}

/// `UI_StartDemoLoop`.
pub fn ui_start_demo_loop(imp: &mut dyn UiImport) {
    imp.cmd_execute_text(ExecWhen::Append, "d1\n");
}

/// `UI_PushMenu`.
pub fn ui_push_menu(ui: &mut Ui, imp: &mut dyn UiImport, menu: MenuId) -> Q3Result<()> {
    // avoid stacking menus invoked by hotkeys
    if let Some(i) = ui.uis.stack.iter().position(|&m| m == menu) {
        ui.uis.stack.truncate(i + 1);
    } else {
        if ui.uis.stack.len() >= MAX_MENUDEPTH {
            return Err(com_error(imp, "UI_PushMenu: menu stack overflow"));
        }
        ui.uis.stack.push(menu);
    }

    ui.uis.activemenu = Some(menu);

    // default cursor position
    let m = &mut ui.menus[menu];
    m.cursor = 0;
    m.cursor_prev = 0;

    ui.uis.m_entersound = true;

    imp.key_set_catcher(KEYCATCH_UI);

    // force first available item to have focus
    let first = ui.menus[menu]
        .items
        .iter()
        .position(|it| it.generic.flags & (QMF_GRAYED | QMF_MOUSEONLY | QMF_INACTIVE) == 0);
    if let Some(i) = first {
        ui.menus[menu].cursor_prev = -1;
        qmenu::menu_set_cursor(ui, imp, menu, i as i32)?;
    }

    ui.uis.firstdraw = true;
    Ok(())
}

/// `UI_PopMenu`.
pub fn ui_pop_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.s_start_local_sound(ui.uis.menu_out_sound, CHAN_LOCAL_SOUND)?;

    if ui.uis.stack.pop().is_none() {
        return Err(com_error(imp, "UI_PopMenu: menu stack underflow"));
    }

    if let Some(&top) = ui.uis.stack.last() {
        ui.uis.activemenu = Some(top);
        ui.uis.firstdraw = true;
    } else {
        ui_force_menu_off(ui, imp)?;
    }
    Ok(())
}

/// `UI_ForceMenuOff`.
pub fn ui_force_menu_off(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.uis.stack.clear();
    ui.uis.activemenu = None;

    let catcher = imp.key_get_catcher();
    imp.key_set_catcher(catcher & !KEYCATCH_UI);
    imp.key_clear_states(ui)?;
    imp.cvar_set("cl_paused", "0");
    Ok(())
}

/// `UI_LerpColor`: lerps and clamps each component.
pub fn ui_lerp_color(a: Vec4, b: Vec4, t: f32) -> Vec4 {
    std::array::from_fn(|i| (a[i] + t * (b[i] - a[i])).clamp(0.0, 1.0))
}

/// `propMap`: the glyphs of `menu/art/font1_prop` (x, y, width; -1 for no
/// glyph).
static PROP_MAP: [[i32; 3]; 128] = {
    const N: [i32; 3] = [0, 0, -1];
    let mut m = [N; 128];
    m[32] = [0, 0, PROP_SPACE_WIDTH]; // SPACE
    m[33] = [11, 122, 7]; // !
    m[34] = [154, 181, 14]; // "
    m[35] = [55, 122, 17]; // #
    m[36] = [79, 122, 18]; // $
    m[37] = [101, 122, 23]; // %
    m[38] = [153, 122, 18]; // &
    m[39] = [9, 93, 7]; // '
    m[40] = [207, 122, 8]; // (
    m[41] = [230, 122, 9]; // )
    m[42] = [177, 122, 18]; // *
    m[43] = [30, 152, 18]; // +
    m[44] = [85, 181, 7]; // ,
    m[45] = [34, 93, 11]; // -
    m[46] = [110, 181, 6]; // .
    m[47] = [130, 152, 14]; // /
    m[48] = [22, 64, 17]; // 0
    m[49] = [41, 64, 12]; // 1
    m[50] = [58, 64, 17]; // 2
    m[51] = [78, 64, 18]; // 3
    m[52] = [98, 64, 19]; // 4
    m[53] = [120, 64, 18]; // 5
    m[54] = [141, 64, 18]; // 6
    m[55] = [204, 64, 16]; // 7
    m[56] = [162, 64, 17]; // 8
    m[57] = [182, 64, 18]; // 9
    m[58] = [59, 181, 7]; // :
    m[59] = [35, 181, 7]; // ;
    m[60] = [203, 152, 14]; // <
    m[61] = [56, 93, 14]; // =
    m[62] = [228, 152, 14]; // >
    m[63] = [177, 181, 18]; // ?
    m[64] = [28, 122, 22]; // @
    // A..Z, also used for a..z
    let letters: [[i32; 3]; 26] = [
        [5, 4, 18],
        [27, 4, 18],
        [48, 4, 18],
        [69, 4, 17],
        [90, 4, 13],
        [106, 4, 13],
        [121, 4, 18],
        [143, 4, 17],
        [164, 4, 8],
        [175, 4, 16],
        [195, 4, 18],
        [216, 4, 12],
        [230, 4, 23],
        [6, 34, 18],
        [27, 34, 18],
        [48, 34, 18],
        [68, 34, 18],
        [90, 34, 17],
        [110, 34, 18],
        [130, 34, 14],
        [146, 34, 18],
        [166, 34, 19],
        [185, 34, 29],
        [215, 34, 18],
        [234, 34, 18],
        [5, 64, 14],
    ];
    let mut i = 0;
    while i < 26 {
        m[65 + i] = letters[i];
        m[97 + i] = letters[i];
        i += 1;
    }
    m[91] = [60, 152, 7]; // [
    m[92] = [106, 151, 13]; // '\'
    m[93] = [83, 152, 7]; // ]
    m[94] = [128, 122, 17]; // ^
    m[95] = [4, 152, 21]; // _
    m[96] = [134, 181, 5]; // `
    m[123] = [153, 152, 13]; // {
    m[124] = [11, 181, 5]; // |
    m[125] = [180, 152, 13]; // }
    m[126] = [79, 93, 17]; // ~
    m
};

/// `propMapB`: the glyphs A..Z of `menu/art/font2_prop`.
static PROP_MAP_B: [[i32; 3]; 26] = [
    [11, 12, 33],
    [49, 12, 31],
    [85, 12, 31],
    [120, 12, 30],
    [156, 12, 21],
    [183, 12, 21],
    [207, 12, 32],
    [13, 55, 30],
    [49, 55, 13],
    [66, 55, 29],
    [101, 55, 31],
    [135, 55, 21],
    [158, 55, 40],
    [204, 55, 32],
    [12, 97, 31],
    [48, 97, 31],
    [82, 97, 30],
    [118, 97, 30],
    [153, 97, 30],
    [185, 97, 25],
    [213, 97, 30],
    [11, 139, 32],
    [42, 139, 51],
    [93, 139, 32],
    [126, 139, 31],
    [158, 139, 25],
];

const PROPB_GAP_WIDTH: i32 = 4;
const PROPB_SPACE_WIDTH: i32 = 12;
const PROPB_HEIGHT: i32 = 36;

/// The Latin-1 byte of a string character.
#[inline]
fn byte(c: char) -> u8 {
    q3_shared::latin1::char_to_byte(c)
}

/// `UI_ProportionalStringWidth`.
pub fn ui_proportional_string_width(s: &str) -> i32 {
    let mut width = 0;
    for c in s.chars() {
        let char_width = PROP_MAP[(byte(c) & 127) as usize][2];
        if char_width != -1 {
            width += char_width;
            width += PROP_GAP_WIDTH;
        }
    }
    width - PROP_GAP_WIDTH
}

/// `UI_ProportionalSizeScale`.
pub fn ui_proportional_size_scale(style: i32) -> f32 {
    if style & UI_SMALLFONT != 0 {
        return PROP_SMALL_SIZE_SCALE;
    }
    1.00
}

impl UiStatic {
    /// `UI_AdjustFrom640`: adjusted for resolution and screen aspect ratio.
    pub fn adjust_from_640(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        (x * self.xscale + self.bias, y * self.yscale, w * self.xscale, h * self.yscale)
    }

    /// `UI_DrawBannerString2`.
    fn draw_banner_string2(&self, imp: &mut dyn UiImport, x: i32, y: i32, s: &str, color: Vec4) {
        // draw the colored text
        imp.r_set_color(Some(color));

        let mut ax = x as f32 * self.xscale + self.bias;
        let ay = y as f32 * self.yscale;

        for c in s.chars() {
            let ch = byte(c) & 127;
            if ch == b' ' {
                ax += (PROPB_SPACE_WIDTH as f32 + PROPB_GAP_WIDTH as f32) * self.xscale;
            } else if ch.is_ascii_uppercase() {
                let g = PROP_MAP_B[(ch - b'A') as usize];
                let fcol = g[0] as f32 / 256.0;
                let frow = g[1] as f32 / 256.0;
                let fwidth = g[2] as f32 / 256.0;
                let fheight = PROPB_HEIGHT as f32 / 256.0;
                let aw = g[2] as f32 * self.xscale;
                let ah = PROPB_HEIGHT as f32 * self.yscale;
                imp.r_draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + fwidth, frow + fheight, self.charset_prop_b);
                ax += aw + PROPB_GAP_WIDTH as f32 * self.xscale;
            }
        }

        imp.r_set_color(None);
    }

    /// `UI_DrawBannerString`.
    pub fn draw_banner_string(&self, imp: &mut dyn UiImport, mut x: i32, y: i32, s: &str, style: i32, color: Vec4) {
        // find the width of the drawn text
        let mut width = 0;
        for c in s.chars() {
            let ch = byte(c);
            if ch == b' ' {
                width += PROPB_SPACE_WIDTH;
            } else if ch.is_ascii_uppercase() {
                width += PROP_MAP_B[(ch - b'A') as usize][2] + PROPB_GAP_WIDTH;
            }
        }
        width -= PROPB_GAP_WIDTH;

        match style & UI_FORMATMASK {
            UI_CENTER => x -= width / 2,
            UI_RIGHT => x -= width,
            _ => {}
        }

        if style & UI_DROPSHADOW != 0 {
            let drawcolor = [0.0, 0.0, 0.0, color[3]];
            self.draw_banner_string2(imp, x + 2, y + 2, s, drawcolor);
        }

        self.draw_banner_string2(imp, x, y, s, color);
    }

    /// `UI_DrawProportionalString2`.
    #[allow(clippy::too_many_arguments)]
    fn draw_proportional_string2(
        &self,
        imp: &mut dyn UiImport,
        x: i32,
        y: i32,
        s: &str,
        color: Vec4,
        size_scale: f32,
        charset: QHandle,
    ) {
        // draw the colored text
        imp.r_set_color(Some(color));

        let mut ax = x as f32 * self.xscale + self.bias;
        let ay = y as f32 * self.yscale;
        let mut aw = 0.0;

        for c in s.chars() {
            let ch = (byte(c) & 127) as usize;
            if ch == b' ' as usize {
                aw = PROP_SPACE_WIDTH as f32 * self.xscale * size_scale;
            } else if PROP_MAP[ch][2] != -1 {
                let g = PROP_MAP[ch];
                let fcol = g[0] as f32 / 256.0;
                let frow = g[1] as f32 / 256.0;
                let fwidth = g[2] as f32 / 256.0;
                let fheight = PROP_HEIGHT as f32 / 256.0;
                aw = g[2] as f32 * self.xscale * size_scale;
                let ah = PROP_HEIGHT as f32 * self.yscale * size_scale;
                imp.r_draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + fwidth, frow + fheight, charset);
            }

            ax += aw + PROP_GAP_WIDTH as f32 * self.xscale * size_scale;
        }

        imp.r_set_color(None);
    }

    /// `UI_DrawProportionalString`.
    pub fn draw_proportional_string(&self, imp: &mut dyn UiImport, mut x: i32, y: i32, s: &str, style: i32, color: Vec4) {
        let size_scale = ui_proportional_size_scale(style);

        match style & UI_FORMATMASK {
            UI_CENTER => {
                let width = (ui_proportional_string_width(s) as f32 * size_scale) as i32;
                x -= width / 2;
            }
            UI_RIGHT => {
                let width = (ui_proportional_string_width(s) as f32 * size_scale) as i32;
                x -= width;
            }
            _ => {}
        }

        if style & UI_DROPSHADOW != 0 {
            let drawcolor = [0.0, 0.0, 0.0, color[3]];
            self.draw_proportional_string2(imp, x + 2, y + 2, s, drawcolor, size_scale, self.charset_prop);
        }

        if style & UI_INVERSE != 0 {
            let drawcolor = [color[0] * 0.7, color[1] * 0.7, color[2] * 0.7, color[3]];
            self.draw_proportional_string2(imp, x, y, s, drawcolor, size_scale, self.charset_prop);
            return;
        }

        if style & UI_PULSE != 0 {
            self.draw_proportional_string2(imp, x, y, s, color, size_scale, self.charset_prop);

            let alpha = 0.5 + 0.5 * ((self.realtime / PULSE_DIVISOR) as f32).sin();
            let drawcolor = [color[0], color[1], color[2], alpha];
            self.draw_proportional_string2(imp, x, y, s, drawcolor, size_scale, self.charset_prop_glow);
            return;
        }

        self.draw_proportional_string2(imp, x, y, s, color, size_scale, self.charset_prop);
    }

    /// `UI_DrawProportionalString_AutoWrapped`: breaks `s` at spaces so
    /// each line is at most `xmax` wide (a single word that is wider
    /// overflows).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_proportional_string_auto_wrapped(
        &self,
        imp: &mut dyn UiImport,
        x: i32,
        mut y: i32,
        xmax: i32,
        ystep: i32,
        s: &str,
        style: i32,
        color: Vec4,
    ) {
        if s.is_empty() {
            return;
        }

        let size_scale = ui_proportional_size_scale(style);

        // the C code works on a 1024 byte copy
        let buf: Vec<char> = s.chars().take(1023).collect();
        let len = buf.len();
        let text = |a: usize, b: usize| -> String { buf[a..b].iter().collect() };
        // s1: line start, s2: last accepted break, s3: scan position
        let (mut s1, mut s2, mut s3) = (0usize, 0usize, 0usize);

        loop {
            loop {
                s3 += 1;
                if s3 >= len || buf[s3] == ' ' {
                    break;
                }
            }
            let at_end = s3 >= len;
            let width = (ui_proportional_string_width(&text(s1, s3.min(len))) as f32 * size_scale) as i32;
            if width > xmax {
                if s1 == s2 {
                    // no clean cut, we'll overflow
                    s2 = s3.min(len);
                }
                self.draw_proportional_string(imp, x, y, &text(s1, s2), style, color);
                y += ystep;
                if at_end {
                    // that was the last word; print it now if needed (if
                    // we printed an overflowing line s2 == s3)
                    let s2n = s2 + 1;
                    if s2n < len {
                        self.draw_proportional_string(imp, x, y, &text(s2n, len), style, color);
                    }
                    break;
                }
                s2 += 1;
                s1 = s2;
                s3 = s2;
            } else {
                s2 = s3.min(len);
                if at_end {
                    // we reached the end
                    self.draw_proportional_string(imp, x, y, &text(s1, len), style, color);
                    break;
                }
            }
        }
    }

    /// `UI_DrawString2`.
    #[allow(clippy::too_many_arguments)]
    fn draw_string2(&self, imp: &mut dyn UiImport, x: i32, y: i32, s: &str, color: Vec4, charw: i32, charh: i32) {
        if y < -charh {
            // offscreen
            return;
        }

        // draw the colored text
        imp.r_set_color(Some(color));

        let mut ax = x as f32 * self.xscale + self.bias;
        let ay = y as f32 * self.yscale;
        let aw = charw as f32 * self.xscale;
        let ah = charh as f32 * self.yscale;

        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if is_color_string(&chars[i..]) {
                let mut tempcolor = G_COLOR_TABLE[color_index(chars[i + 1])];
                tempcolor[3] = color[3];
                imp.r_set_color(Some(tempcolor));
                i += 2;
                continue;
            }

            let (ch, shader) = match q3_shared::charset::cyrillic_slot(chars[i]) {
                Some(slot) => (slot, self.charset_cyrillic),
                None => (byte(chars[i]), self.charset),
            };
            if chars[i] != ' ' {
                let frow = (ch >> 4) as f32 * 0.0625;
                let fcol = (ch & 15) as f32 * 0.0625;
                imp.r_draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + 0.0625, frow + 0.0625, shader);
            }

            ax += aw;
            i += 1;
        }

        imp.r_set_color(None);
    }

    /// `UI_DrawString`.
    pub fn draw_string(&self, imp: &mut dyn UiImport, mut x: i32, y: i32, s: &str, style: i32, color: Vec4) {
        if style & UI_BLINK != 0 && (self.realtime / BLINK_DIVISOR) & 1 != 0 {
            return;
        }

        let (charw, charh) = if style & UI_SMALLFONT != 0 {
            (SMALLCHAR_WIDTH, SMALLCHAR_HEIGHT)
        } else if style & UI_GIANTFONT != 0 {
            (GIANTCHAR_WIDTH, GIANTCHAR_HEIGHT)
        } else {
            (BIGCHAR_WIDTH, BIGCHAR_HEIGHT)
        };

        let drawcolor = if style & UI_PULSE != 0 {
            let lowlight = [0.8 * color[0], 0.8 * color[1], 0.8 * color[2], 0.8 * color[3]];
            ui_lerp_color(color, lowlight, 0.5 + 0.5 * ((self.realtime / PULSE_DIVISOR) as f32).sin())
        } else {
            color
        };

        let len = s.chars().count() as i32;
        match style & UI_FORMATMASK {
            // center justify at x
            UI_CENTER => x -= len * charw / 2,
            // right justify at x
            UI_RIGHT => x -= len * charw,
            // left justify at x
            _ => {}
        }

        if style & UI_DROPSHADOW != 0 {
            let dropcolor = [0.0, 0.0, 0.0, drawcolor[3]];
            self.draw_string2(imp, x + 2, y + 2, s, dropcolor, charw, charh);
        }

        self.draw_string2(imp, x, y, s, drawcolor, charw, charh);
    }

    /// `UI_DrawChar`.
    pub fn draw_char(&self, imp: &mut dyn UiImport, x: i32, y: i32, ch: i32, style: i32, color: Vec4) {
        let c = char::from_u32(ch as u32).unwrap_or('?');
        self.draw_string(imp, x, y, c.encode_utf8(&mut [0; 4]), style, color);
    }

    /// `UI_DrawNamedPic`.
    pub fn draw_named_pic(&self, imp: &mut dyn UiImport, x: f32, y: f32, w: f32, h: f32, picname: &str) -> Q3Result<()> {
        let shader = imp.r_register_shader_no_mip(picname)?;
        let (x, y, w, h) = self.adjust_from_640(x, y, w, h);
        imp.r_draw_stretch_pic(x, y, w, h, 0.0, 0.0, 1.0, 1.0, shader);
        Ok(())
    }

    /// `UI_DrawHandlePic`: a negative width / height flips the picture.
    pub fn draw_handle_pic(&self, imp: &mut dyn UiImport, x: f32, y: f32, mut w: f32, mut h: f32, shader: QHandle) {
        let (s0, s1) = if w < 0.0 {
            // flip about vertical
            w = -w;
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let (t0, t1) = if h < 0.0 {
            // flip about horizontal
            h = -h;
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };

        let (x, y, w, h) = self.adjust_from_640(x, y, w, h);
        imp.r_draw_stretch_pic(x, y, w, h, s0, t0, s1, t1, shader);
    }

    /// `UI_FillRect`: coordinates are 640*480 virtual values.
    pub fn fill_rect(&self, imp: &mut dyn UiImport, x: f32, y: f32, w: f32, h: f32, color: Vec4) {
        imp.r_set_color(Some(color));
        let (x, y, w, h) = self.adjust_from_640(x, y, w, h);
        imp.r_draw_stretch_pic(x, y, w, h, 0.0, 0.0, 0.0, 0.0, self.white_shader);
        imp.r_set_color(None);
    }

    /// `UI_DrawRect`: coordinates are 640*480 virtual values.
    pub fn draw_rect(&self, imp: &mut dyn UiImport, x: f32, y: f32, w: f32, h: f32, color: Vec4) {
        imp.r_set_color(Some(color));
        let (x, y, w, h) = self.adjust_from_640(x, y, w, h);
        let ws = self.white_shader;
        imp.r_draw_stretch_pic(x, y, w, 1.0, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_draw_stretch_pic(x, y, 1.0, h, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_draw_stretch_pic(x, y + h - 1.0, w, 1.0, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_draw_stretch_pic(x + w - 1.0, y, 1.0, h, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_set_color(None);
    }

    /// `UI_DrawTextBox`.
    pub fn draw_text_box(&self, imp: &mut dyn UiImport, x: i32, y: i32, width: i32, lines: i32) {
        let (bx, by) = ((x + BIGCHAR_WIDTH / 2) as f32, (y + BIGCHAR_HEIGHT / 2) as f32);
        let (bw, bh) = (((width + 1) * BIGCHAR_WIDTH) as f32, ((lines + 1) * BIGCHAR_HEIGHT) as f32);
        self.fill_rect(imp, bx, by, bw, bh, COLOR_BLACK);
        self.draw_rect(imp, bx, by, bw, bh, COLOR_WHITE);
    }

    /// `UI_CursorInRect`.
    pub fn cursor_in_rect(&self, x: i32, y: i32, width: i32, height: i32) -> bool {
        !(self.cursorx < x || self.cursory < y || self.cursorx > x + width || self.cursory > y + height)
    }
}

/// `UI_SetColor`.
pub fn ui_set_color(imp: &mut dyn UiImport, rgba: Option<Vec4>) {
    imp.r_set_color(rgba);
}

/// `UI_UpdateScreen`.
pub fn ui_update_screen(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.update_screen(ui)
}

/// `UI_IsFullscreen`.
pub fn ui_is_fullscreen(ui: &Ui, imp: &mut dyn UiImport) -> bool {
    if let Some(m) = ui.uis.activemenu
        && imp.key_get_catcher() & KEYCATCH_UI != 0
    {
        return ui.menus[m].fullscreen;
    }
    false
}

/// `NeedCDAction`.
fn need_cd_action(_ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        imp.cmd_execute_text(ExecWhen::Append, "quit\n");
    }
    Ok(())
}

/// `NeedCDKeyAction`.
fn need_cd_key_action(_ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        imp.cmd_execute_text(ExecWhen::Append, "quit\n");
    }
    Ok(())
}

/// `UI_SetActiveMenu`: this should be the only way the menu system is
/// brought up.
pub fn ui_set_active_menu(ui: &mut Ui, imp: &mut dyn UiImport, menu: i32) -> Q3Result<()> {
    // ensure minimum menu data is cached
    qmenu::menu_cache(ui, imp)?;

    match menu {
        ui_menu::UIMENU_NONE => ui_force_menu_off(ui, imp),
        ui_menu::UIMENU_MAIN => crate::menu::ui_main_menu(ui, imp),
        ui_menu::UIMENU_NEED_CD => crate::confirm::ui_confirm_menu(ui, imp, "Insert the CD", None, Some(need_cd_action)),
        ui_menu::UIMENU_BAD_CD_KEY => {
            crate::confirm::ui_confirm_menu(ui, imp, "Bad CD Key", None, Some(need_cd_key_action))
        }
        ui_menu::UIMENU_INGAME => {
            imp.cvar_set("cl_paused", "1");
            crate::ingame::ui_in_game_menu(ui, imp)
        }
        // UIMENU_TEAM, UIMENU_POSTGAME and anything else
        _ => {
            if cfg!(debug_assertions) {
                com_printf(imp, &format!("UI_SetActiveMenu: bad enum {menu}\n"));
            }
            Ok(())
        }
    }
}

/// `UI_KeyEvent`.
pub fn ui_key_event(ui: &mut Ui, imp: &mut dyn UiImport, key: i32, down: bool) -> Q3Result<()> {
    let Some(active) = ui.uis.activemenu else { return Ok(()) };

    if !down {
        return Ok(());
    }

    let s = match ui.menus[active].key {
        Some(f) => f(ui, imp, key)?,
        None => qmenu::menu_default_key(ui, imp, active, key)?,
    };

    if s > 0 && s != ui.uis.menu_null_sound {
        imp.s_start_local_sound(s, CHAN_LOCAL_SOUND)?;
    }
    Ok(())
}

/// `UI_MouseEvent`.
/// ioq3 fix: include the widescreen margins in cursor motion.
pub fn ui_mouse_event(ui: &mut Ui, imp: &mut dyn UiImport, dx: i32, dy: i32) -> Q3Result<()> {
    let Some(active) = ui.uis.activemenu else { return Ok(()) };

    // update mouse screen position
    let bias = (ui.uis.bias / ui.uis.xscale) as i32;
    ui.uis.cursorx = (ui.uis.cursorx + dx).clamp(-bias, SCREEN_WIDTH + bias);
    ui.uis.cursory = (ui.uis.cursory + dy).clamp(0, SCREEN_HEIGHT);
    let (cx, cy) = (ui.uis.cursorx, ui.uis.cursory);

    // region test the active menu items
    for i in 0..ui.menus[active].items.len() {
        let g = &ui.menus[active].items[i].generic;

        if g.flags & (QMF_GRAYED | QMF_INACTIVE) != 0 {
            continue;
        }

        if cx < g.left || cx > g.right || cy < g.top || cy > g.bottom {
            // cursor out of item bounds
            continue;
        }

        // set focus to item at cursor
        if ui.menus[active].cursor != i as i32 {
            qmenu::menu_set_cursor(ui, imp, active, i as i32)?;
            let m = &mut ui.menus[active];
            if let Some(prev) = usize::try_from(m.cursor_prev).ok().and_then(|p| m.items.get_mut(p)) {
                prev.generic.flags &= !QMF_HASMOUSEFOCUS;
            }

            let silent = m.item_at_cursor().is_some_and(|c| m.items[c].generic.flags & QMF_SILENT != 0);
            if !silent {
                imp.s_start_local_sound(ui.uis.menu_move_sound, CHAN_LOCAL_SOUND)?;
            }
        }

        let m = &mut ui.menus[active];
        if let Some(c) = m.item_at_cursor() {
            m.items[c].generic.flags |= QMF_HASMOUSEFOCUS;
        }
        return Ok(());
    }

    // out of any region
    let m = &mut ui.menus[active];
    if let Some(c) = m.item_at_cursor() {
        m.items[c].generic.flags &= !QMF_HASMOUSEFOCUS;
    }
    Ok(())
}

/// `UI_Argv`.
pub fn ui_argv(imp: &mut dyn UiImport, arg: i32) -> String {
    imp.argv(arg)
}

/// `UI_Cvar_VariableString`.
pub fn ui_cvar_variable_string(imp: &mut dyn UiImport, name: &str) -> String {
    imp.cvar_variable_string(name)
}

/// `UI_Cache_f`.
pub fn ui_cache_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    crate::menu::main_menu_cache(ui, imp)?;
    crate::ingame::in_game_cache(ui, imp)?;
    crate::confirm::confirm_menu_cache(ui, imp)?;
    crate::playermodel::player_model_cache(ui, imp)?;
    crate::playersettings::player_settings_cache(ui, imp)?;
    crate::controls2::controls_cache(ui, imp)?;
    crate::demo2::demos_cache(ui, imp)?;
    crate::cinematics::ui_cinematics_menu_cache(ui, imp)?;
    crate::preferences::preferences_cache(ui, imp)?;
    crate::serverinfo::server_info_cache(ui, imp)?;
    crate::specifyserver::specify_server_cache(ui, imp)?;
    crate::servers2::arena_servers_cache(ui, imp)?;
    crate::startserver::start_server_cache(ui, imp)?;
    crate::startserver::server_options_cache(ui, imp)?;
    crate::video::driver_info_cache(ui, imp)?;
    crate::video::graphics_options_cache(ui, imp)?;
    crate::display::ui_display_options_menu_cache(ui, imp)?;
    crate::sound::ui_sound_options_menu_cache(ui, imp)?;
    crate::network::ui_network_options_menu_cache(ui, imp)?;
    crate::splevel::ui_sp_level_menu_cache(ui, imp)?;
    crate::spskill::ui_sp_skill_menu_cache(ui, imp)?;
    crate::sppostgame::ui_sp_postgame_menu_cache(ui, imp)?;
    crate::team::team_main_cache(ui, imp)?;
    crate::addbots::ui_add_bots_cache(ui, imp)?;
    crate::removebots::ui_remove_bots_cache(ui, imp)?;
    crate::setup::ui_setup_menu_cache(ui, imp)?;
    crate::startserver::ui_bot_select_menu_cache(ui, imp)?;
    crate::cdkey::ui_cd_key_menu_cache(ui, imp)?;
    crate::mods::ui_mods_menu_cache(ui, imp)?;
    Ok(())
}

/// `UI_ConsoleCommand`.
/// ioq3 fix: synchronize menu time before running commands.
pub fn ui_console_command(ui: &mut Ui, imp: &mut dyn UiImport, real_time: i32) -> Q3Result<bool> {
    ui.uis.frametime = real_time - ui.uis.realtime;
    ui.uis.realtime = real_time;
    let cmd = ui_argv(imp, 0);

    // ensure minimum menu data is available
    qmenu::menu_cache(ui, imp)?;

    if eq_nocase(&cmd, "levelselect") {
        crate::splevel::ui_sp_level_menu_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "postgame") {
        crate::sppostgame::ui_sp_postgame_menu_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "ui_cache") {
        ui_cache_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "ui_cinematics") {
        crate::cinematics::ui_cinematics_menu_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "ui_teamOrders") {
        crate::teamorders::ui_team_orders_menu_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "iamacheater") {
        crate::gameinfo::ui_sp_unlock_f(ui, imp)?;
        return Ok(true);
    }

    if eq_nocase(&cmd, "iamamonkey") {
        crate::gameinfo::ui_sp_unlock_medals_f(ui, imp);
        return Ok(true);
    }

    if eq_nocase(&cmd, "ui_cdkey") {
        crate::cdkey::ui_cd_key_menu_f(ui, imp)?;
        return Ok(true);
    }

    Ok(false)
}

/// `UI_Shutdown`.
pub fn ui_shutdown(_ui: &mut Ui, _imp: &mut dyn UiImport) -> Q3Result<()> {
    Ok(())
}

/// `UI_Init`.
/// ioq3 fix: use independent horizontal and vertical scales on narrow screens.
pub fn ui_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    crate::ui_main::ui_register_cvars(ui, imp)?;

    crate::gameinfo::ui_init_gameinfo(ui, imp)?;

    // cache redundant calulations
    ui.uis.glconfig = imp.get_glconfig();
    let (w, h) = (ui.uis.glconfig.vid_width, ui.uis.glconfig.vid_height);

    // for 640x480 virtualized screen
    ui.uis.xscale = (w as f64 / 640.0) as f32;
    ui.uis.yscale = (h as f64 * (1.0 / 480.0)) as f32;
    if w * 480 > h * 640 {
        // wide screen
        ui.uis.xscale = ui.uis.yscale;
        ui.uis.bias = (0.5 * (w as f64 - (h as f64 * (640.0 / 480.0)))) as f32;
    } else {
        // no wide screen
        ui.uis.bias = 0.0;
    }

    // initialize the menu system
    qmenu::menu_cache(ui, imp)?;

    ui.uis.activemenu = None;
    ui.uis.stack.clear();
    Ok(())
}

/// `UI_Refresh`.
pub fn ui_refresh(ui: &mut Ui, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<()> {
    ui.uis.frametime = realtime - ui.uis.realtime;
    ui.uis.realtime = realtime;

    if imp.key_get_catcher() & KEYCATCH_UI == 0 {
        return Ok(());
    }

    crate::ui_main::ui_update_cvars(ui, imp)?;

    if let Some(active) = ui.uis.activemenu {
        let m = &ui.menus[active];
        if m.fullscreen {
            // draw the background
            let shader = if m.showlogo { ui.uis.menu_back_shader } else { ui.uis.menu_back_no_logo_shader };
            ui.uis.draw_handle_pic(imp, 0.0, 0.0, SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32, shader);
        }

        match ui.menus[active].draw {
            Some(f) => f(ui, imp)?,
            None => qmenu::menu_draw(ui, imp, active)?,
        }

        if ui.uis.firstdraw {
            ui_mouse_event(ui, imp, 0, 0)?;
            ui.uis.firstdraw = false;
        }
    }

    // draw cursor
    ui_set_color(imp, None);
    let (cx, cy) = (ui.uis.cursorx, ui.uis.cursory);
    ui.uis.draw_handle_pic(imp, (cx - 16) as f32, (cy - 16) as f32, 32.0, 32.0, ui.uis.cursor);

    if cfg!(debug_assertions) && ui.uis.debug {
        // cursor coordinates
        let s = format!("({cx},{cy})");
        ui.uis.draw_string(imp, 0, 0, &s, UI_LEFT | UI_SMALLFONT, COLOR_RED);
    }

    // delay playing the enter sound until after the menu has been drawn,
    // to avoid delay while caching images
    if ui.uis.m_entersound {
        imp.s_start_local_sound(ui.uis.menu_in_sound, CHAN_LOCAL_SOUND)?;
        ui.uis.m_entersound = false;
    }
    Ok(())
}
