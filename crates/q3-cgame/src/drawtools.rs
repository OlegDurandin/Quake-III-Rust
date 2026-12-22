//! Helper functions called by cg_draw, cg_scoreboard, cg_info, etc (port
//! of `code/cgame/cg_drawtools.c`).
//!
//! Strings are Quake byte strings in Latin-1 `String`s; drawing works on
//! their bytes ([`q3_shared::latin1::encode`]).

use q3_bg::{ARMOR_PROTECTION, STAT_ARMOR, STAT_HEALTH, TEAM_BLUE, TEAM_RED, TEAM_SPECTATOR};
use q3_shared::latin1;
use q3_shared::math::{G_COLOR_TABLE, Vec4};

use crate::CgameImport;
use crate::local::*;

// q_shared.h
pub const PROP_GAP_WIDTH: i32 = 3;
pub const PROP_SPACE_WIDTH: i32 = 8;
pub const PROP_HEIGHT: i32 = 27;
pub const PROP_SMALL_SIZE_SCALE: f32 = 0.75;
pub const BLINK_DIVISOR: i32 = 200;
pub const PULSE_DIVISOR: i32 = 75;

pub const PROPB_GAP_WIDTH: i32 = 4;
pub const PROPB_SPACE_WIDTH: i32 = 12;
pub const PROPB_HEIGHT: i32 = 36;

/// `Q_IsColorString` on bytes.
pub fn is_color_bytes(s: &[u8]) -> bool {
    s.len() >= 2 && s[0] == b'^' && s[1] != 0 && s[1] != b'^'
}

/// `ColorIndex` on a byte.
pub fn color_index_byte(c: u8) -> usize {
    (c.wrapping_sub(b'0') & 7) as usize
}

/// `CG_DrawStrlen`: returns character count, skipping color escape codes.
pub fn draw_strlen(s: &str) -> i32 {
    let b = latin1::encode(s);
    let mut i = 0;
    let mut count = 0;
    while i < b.len() {
        if is_color_bytes(&b[i..]) {
            i += 2;
        } else {
            count += 1;
            i += 1;
        }
    }
    count
}

/// `CG_TeamColor`.
pub fn team_color(team: i32) -> Vec4 {
    match team {
        TEAM_RED => [1.0, 0.2, 0.2, 1.0],
        TEAM_BLUE => [0.2, 0.2, 1.0, 1.0],
        TEAM_SPECTATOR => [0.7, 0.7, 0.7, 1.0],
        _ => [1.0, 1.0, 1.0, 1.0],
    }
}

/// `CG_GetColorForHealth`.
pub fn get_color_for_health(mut health: i32, armor: i32) -> Vec4 {
    let mut hcolor = [0.0f32; 4];
    // calculate the total points of damage that can be sustained at the
    // current health / armor level
    if health <= 0 {
        hcolor[3] = 1.0; // black
        return hcolor;
    }
    let mut count = armor;
    let max = (health as f32 * ARMOR_PROTECTION / (1.0 - ARMOR_PROTECTION)) as i32;
    if max < count {
        count = max;
    }
    health += count;

    // set the color based on health
    hcolor[0] = 1.0;
    hcolor[3] = 1.0;
    hcolor[2] = if health >= 100 {
        1.0
    } else if health < 66 {
        0.0
    } else {
        (health - 66) as f32 / 33.0
    };

    hcolor[1] = if health > 60 {
        1.0
    } else if health < 30 {
        0.0
    } else {
        (health - 30) as f32 / 30.0
    };
    hcolor
}

/// `propMap` of `UI_DrawProportionalString2`: x, y, width in the
/// proportional font image (-1 = no glyph).
#[rustfmt::skip]
pub static PROP_MAP: [[i32; 3]; 128] = [
    [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1],
    [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1],
    [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1],
    [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1], [0, 0, -1],
    [0, 0, PROP_SPACE_WIDTH], // SPACE
    [11, 122, 7], [154, 181, 14], [55, 122, 17], [79, 122, 18], [101, 122, 23], [153, 122, 18], [9, 93, 7],
    [207, 122, 8], [230, 122, 9], [177, 122, 18], [30, 152, 18], [85, 181, 7], [34, 93, 11], [110, 181, 6],
    [130, 152, 14],
    // 0 - 9
    [22, 64, 17], [41, 64, 12], [58, 64, 17], [78, 64, 18], [98, 64, 19], [120, 64, 18], [141, 64, 18],
    [204, 64, 16], [162, 64, 17], [182, 64, 18],
    [59, 181, 7], [35, 181, 7], [203, 152, 14], [56, 93, 14], [228, 152, 14], [177, 181, 18],
    [28, 122, 22], // @
    // A - O
    [5, 4, 18], [27, 4, 18], [48, 4, 18], [69, 4, 17], [90, 4, 13], [106, 4, 13], [121, 4, 18], [143, 4, 17],
    [164, 4, 8], [175, 4, 16], [195, 4, 18], [216, 4, 12], [230, 4, 23], [6, 34, 18], [27, 34, 18],
    // P - Z
    [48, 34, 18], [68, 34, 18], [90, 34, 17], [110, 34, 18], [130, 34, 14], [146, 34, 18], [166, 34, 19],
    [185, 34, 29], [215, 34, 18], [234, 34, 18], [5, 64, 14],
    [60, 152, 7], [106, 151, 13], [83, 152, 7], [128, 122, 17], [4, 152, 21],
    [134, 181, 5], // `
    // a - o
    [5, 4, 18], [27, 4, 18], [48, 4, 18], [69, 4, 17], [90, 4, 13], [106, 4, 13], [121, 4, 18], [143, 4, 17],
    [164, 4, 8], [175, 4, 16], [195, 4, 18], [216, 4, 12], [230, 4, 23], [6, 34, 18], [27, 34, 18],
    // p - z
    [48, 34, 18], [68, 34, 18], [90, 34, 17], [110, 34, 18], [130, 34, 14], [146, 34, 18], [166, 34, 19],
    [185, 34, 29], [215, 34, 18], [234, 34, 18], [5, 64, 14],
    [153, 152, 13], [11, 181, 5], [180, 152, 13], [79, 93, 17],
    [0, 0, -1], // DEL
];

/// `propMapB`: the banner font, A - Z.
#[rustfmt::skip]
pub static PROP_MAP_B: [[i32; 3]; 26] = [
    [11, 12, 33], [49, 12, 31], [85, 12, 31], [120, 12, 30], [156, 12, 21], [183, 12, 21], [207, 12, 32],
    [13, 55, 30], [49, 55, 13], [66, 55, 29], [101, 55, 31], [135, 55, 21], [158, 55, 40], [204, 55, 32],
    [12, 97, 31], [48, 97, 31], [82, 97, 30], [118, 97, 30], [153, 97, 30], [185, 97, 25], [213, 97, 30],
    [11, 139, 32], [42, 139, 51], [93, 139, 32], [126, 139, 31], [158, 139, 25],
];

/// `UI_ProportionalStringWidth`.
pub fn ui_proportional_string_width(s: &str) -> i32 {
    let mut width = 0;
    for b in latin1::encode(s) {
        let char_width = PROP_MAP[(b & 127) as usize][2];
        if char_width != -1 {
            width += char_width;
            width += PROP_GAP_WIDTH;
        }
    }
    width - PROP_GAP_WIDTH
}

/// `UI_ProportionalSizeScale`.
pub fn ui_proportional_size_scale(style: i32) -> f32 {
    if style & UI_SMALLFONT != 0 { PROP_SMALL_SIZE_SCALE } else { 1.0 }
}

impl Cg {
    /// `CG_AdjustFrom640`: adjusted for resolution and screen aspect ratio.
    pub fn adjust_from_640(&self, x: &mut f32, y: &mut f32, w: &mut f32, h: &mut f32) {
        // scale for screen sizes
        *x *= self.cgs.screen_x_scale;
        *y *= self.cgs.screen_y_scale;
        *w *= self.cgs.screen_x_scale;
        *h *= self.cgs.screen_y_scale;
    }

    /// `CG_FillRect`: coordinates are 640*480 virtual values.
    pub fn fill_rect(&self, imp: &mut dyn CgameImport, mut x: f32, mut y: f32, mut w: f32, mut h: f32, color: &Vec4) {
        imp.r_set_color(Some(*color));
        self.adjust_from_640(&mut x, &mut y, &mut w, &mut h);
        imp.r_draw_stretch_pic(x, y, w, h, 0.0, 0.0, 0.0, 0.0, self.cgs.media.white_shader);
        imp.r_set_color(None);
    }

    /// `CG_DrawSides`: coords are virtual 640x480.
    pub fn draw_sides(&self, imp: &mut dyn CgameImport, mut x: f32, mut y: f32, mut w: f32, mut h: f32, mut size: f32) {
        self.adjust_from_640(&mut x, &mut y, &mut w, &mut h);
        size *= self.cgs.screen_x_scale;
        let ws = self.cgs.media.white_shader;
        imp.r_draw_stretch_pic(x, y, size, h, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_draw_stretch_pic(x + w - size, y, size, h, 0.0, 0.0, 0.0, 0.0, ws);
    }

    /// `CG_DrawTopBottom`.
    pub fn draw_top_bottom(&self, imp: &mut dyn CgameImport, mut x: f32, mut y: f32, mut w: f32, mut h: f32, mut size: f32) {
        self.adjust_from_640(&mut x, &mut y, &mut w, &mut h);
        size *= self.cgs.screen_y_scale;
        let ws = self.cgs.media.white_shader;
        imp.r_draw_stretch_pic(x, y, w, size, 0.0, 0.0, 0.0, 0.0, ws);
        imp.r_draw_stretch_pic(x, y + h - size, w, size, 0.0, 0.0, 0.0, 0.0, ws);
    }

    /// `CG_DrawRect`: coordinates are 640*480 virtual values.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rect(&self, imp: &mut dyn CgameImport, x: f32, y: f32, w: f32, h: f32, size: f32, color: &Vec4) {
        imp.r_set_color(Some(*color));
        self.draw_top_bottom(imp, x, y, w, h, size);
        self.draw_sides(imp, x, y, w, h, size);
        imp.r_set_color(None);
    }

    /// `CG_DrawPic`: coordinates are 640*480 virtual values.
    pub fn draw_pic(&self, imp: &mut dyn CgameImport, mut x: f32, mut y: f32, mut w: f32, mut h: f32, shader: i32) {
        self.adjust_from_640(&mut x, &mut y, &mut w, &mut h);
        imp.r_draw_stretch_pic(x, y, w, h, 0.0, 0.0, 1.0, 1.0, shader);
    }

    /// `CG_DrawChar`: coordinates and size in 640*480 virtual screen size.
    pub fn draw_char(&self, imp: &mut dyn CgameImport, x: i32, y: i32, width: i32, height: i32, ch: i32) {
        let ch = ch & 255;
        if ch == b' ' as i32 {
            return;
        }
        let (mut ax, mut ay, mut aw, mut ah) = (x as f32, y as f32, width as f32, height as f32);
        self.adjust_from_640(&mut ax, &mut ay, &mut aw, &mut ah);

        let row = ch >> 4;
        let col = ch & 15;
        let frow = row as f32 * 0.0625;
        let fcol = col as f32 * 0.0625;
        let size = 0.0625;

        imp.r_draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + size, frow + size, self.cgs.media.charset_shader);
    }

    /// `CG_DrawStringExt`: draws a multi-colored string with a drop
    /// shadow, optionally forcing to a fixed color. Coordinates are at 640
    /// by 480 virtual resolution.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_string_ext(
        &self,
        imp: &mut dyn CgameImport,
        x: i32,
        y: i32,
        string: &str,
        set_color: &Vec4,
        force_color: bool,
        shadow: bool,
        char_width: i32,
        char_height: i32,
        max_chars: i32,
    ) {
        let max_chars = if max_chars <= 0 { 32767 } else { max_chars }; // do them all!
        let s = latin1::encode(string);

        // draw the drop shadow
        if shadow {
            let color = [0.0, 0.0, 0.0, set_color[3]];
            imp.r_set_color(Some(color));
            let (mut i, mut xx, mut cnt) = (0, x, 0);
            while i < s.len() && cnt < max_chars {
                if is_color_bytes(&s[i..]) {
                    i += 2;
                    continue;
                }
                self.draw_char(imp, xx + 2, y + 2, char_width, char_height, s[i] as i32);
                cnt += 1;
                xx += char_width;
                i += 1;
            }
        }

        // draw the colored text
        let (mut i, mut xx, mut cnt) = (0, x, 0);
        imp.r_set_color(Some(*set_color));
        while i < s.len() && cnt < max_chars {
            if is_color_bytes(&s[i..]) {
                if !force_color {
                    let mut color = G_COLOR_TABLE[color_index_byte(s[i + 1])];
                    color[3] = set_color[3];
                    imp.r_set_color(Some(color));
                }
                i += 2;
                continue;
            }
            self.draw_char(imp, xx, y, char_width, char_height, s[i] as i32);
            xx += char_width;
            cnt += 1;
            i += 1;
        }
        imp.r_set_color(None);
    }

    /// `CG_DrawBigString`.
    pub fn draw_big_string(&self, imp: &mut dyn CgameImport, x: i32, y: i32, s: &str, alpha: f32) {
        let color = [1.0, 1.0, 1.0, alpha];
        self.draw_string_ext(imp, x, y, s, &color, false, true, BIGCHAR_WIDTH, BIGCHAR_HEIGHT, 0);
    }

    /// `CG_DrawBigStringColor`.
    pub fn draw_big_string_color(&self, imp: &mut dyn CgameImport, x: i32, y: i32, s: &str, color: &Vec4) {
        self.draw_string_ext(imp, x, y, s, color, true, true, BIGCHAR_WIDTH, BIGCHAR_HEIGHT, 0);
    }

    /// `CG_DrawSmallString`.
    pub fn draw_small_string(&self, imp: &mut dyn CgameImport, x: i32, y: i32, s: &str, alpha: f32) {
        let color = [1.0, 1.0, 1.0, alpha];
        self.draw_string_ext(imp, x, y, s, &color, false, false, SMALLCHAR_WIDTH, SMALLCHAR_HEIGHT, 0);
    }

    /// `CG_DrawSmallStringColor`.
    pub fn draw_small_string_color(&self, imp: &mut dyn CgameImport, x: i32, y: i32, s: &str, color: &Vec4) {
        self.draw_string_ext(imp, x, y, s, color, true, false, SMALLCHAR_WIDTH, SMALLCHAR_HEIGHT, 0);
    }

    /// `CG_TileClearBox`: repeats a 64*64 tile graphic to fill the screen
    /// around a sized down refresh window.
    fn tile_clear_box(&self, imp: &mut dyn CgameImport, x: i32, y: i32, w: i32, h: i32, shader: i32) {
        let s1 = x as f32 / 64.0;
        let t1 = y as f32 / 64.0;
        let s2 = (x + w) as f32 / 64.0;
        let t2 = (y + h) as f32 / 64.0;
        imp.r_draw_stretch_pic(x as f32, y as f32, w as f32, h as f32, s1, t1, s2, t2, shader);
    }

    /// `CG_TileClear`: clear around a sized down screen.
    pub fn tile_clear(&self, imp: &mut dyn CgameImport) {
        let w = self.cgs.glconfig.vid_width;
        let h = self.cgs.glconfig.vid_height;
        let rd = &self.cg.refdef;

        if rd.x == 0 && rd.y == 0 && rd.width == w && rd.height == h {
            return; // full screen rendering
        }

        let top = rd.y;
        let bottom = top + rd.height - 1;
        let left = rd.x;
        let right = left + rd.width - 1;
        let shader = self.cgs.media.back_tile_shader;

        // clear above view screen
        self.tile_clear_box(imp, 0, 0, w, top, shader);
        // clear below view screen
        self.tile_clear_box(imp, 0, bottom, w, h - bottom, shader);
        // clear left of view screen
        self.tile_clear_box(imp, 0, top, left, bottom - top + 1, shader);
        // clear right of view screen
        self.tile_clear_box(imp, right, top, w - right, bottom - top + 1, shader);
    }

    /// `CG_FadeColor`: `None` where C returns NULL.
    pub fn fade_color(&self, start_msec: i32, total_msec: i32) -> Option<Vec4> {
        if start_msec == 0 {
            return None;
        }
        let t = self.cg.time - start_msec;
        if t >= total_msec {
            return None;
        }
        // fade out
        let a = if total_msec - t < FADE_TIME { (total_msec - t) as f32 * 1.0 / FADE_TIME as f32 } else { 1.0 };
        Some([1.0, 1.0, 1.0, a])
    }

    /// `CG_ColorForHealth`.
    pub fn color_for_health(&self) -> Vec4 {
        let ps = &self.snap().ps;
        get_color_for_health(ps.stats[STAT_HEALTH], ps.stats[STAT_ARMOR])
    }

    /// `UI_DrawBannerString2`.
    fn ui_draw_banner_string2(&self, imp: &mut dyn CgameImport, x: i32, y: i32, s: &[u8], color: &Vec4) {
        // draw the colored text
        imp.r_set_color(Some(*color));

        let sx = self.cgs.screen_x_scale;
        let mut ax = x as f32 * sx + self.cgs.screen_x_bias;
        let ay = y as f32 * sx;

        for &b in s {
            let ch = b & 127;
            if ch == b' ' {
                ax += (PROPB_SPACE_WIDTH as f32 + PROPB_GAP_WIDTH as f32) * sx;
            } else if ch.is_ascii_uppercase() {
                let p = PROP_MAP_B[(ch - b'A') as usize];
                let fcol = p[0] as f32 / 256.0;
                let frow = p[1] as f32 / 256.0;
                let fwidth = p[2] as f32 / 256.0;
                let fheight = PROPB_HEIGHT as f32 / 256.0;
                let aw = p[2] as f32 * sx;
                let ah = PROPB_HEIGHT as f32 * sx;
                imp.r_draw_stretch_pic(
                    ax,
                    ay,
                    aw,
                    ah,
                    fcol,
                    frow,
                    fcol + fwidth,
                    frow + fheight,
                    self.cgs.media.charset_prop_b,
                );
                ax += aw + PROPB_GAP_WIDTH as f32 * sx;
            }
        }

        imp.r_set_color(None);
    }

    /// `UI_DrawBannerString`.
    pub fn ui_draw_banner_string(&self, imp: &mut dyn CgameImport, mut x: i32, y: i32, s: &str, style: i32, color: &Vec4) {
        let b = latin1::encode(s);
        // find the width of the drawn text
        let mut width = 0;
        for &ch in &b {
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
            self.ui_draw_banner_string2(imp, x + 2, y + 2, &b, &drawcolor);
        }

        self.ui_draw_banner_string2(imp, x, y, &b, color);
    }

    /// `UI_DrawProportionalString2`.
    #[allow(clippy::too_many_arguments)] // The original UI_DrawProportionalString2 drawing parameters.
    fn ui_draw_proportional_string2(
        &self,
        imp: &mut dyn CgameImport,
        x: i32,
        y: i32,
        s: &[u8],
        color: &Vec4,
        size_scale: f32,
        charset: i32,
    ) {
        // draw the colored text
        imp.r_set_color(Some(*color));

        let sx = self.cgs.screen_x_scale;
        let mut ax = x as f32 * sx + self.cgs.screen_x_bias;
        let ay = y as f32 * sx;

        for &b in s {
            let ch = (b & 127) as usize;
            let aw = if ch == b' ' as usize {
                PROP_SPACE_WIDTH as f32 * sx * size_scale
            } else if PROP_MAP[ch][2] != -1 {
                let p = PROP_MAP[ch];
                let fcol = p[0] as f32 / 256.0;
                let frow = p[1] as f32 / 256.0;
                let fwidth = p[2] as f32 / 256.0;
                let fheight = PROP_HEIGHT as f32 / 256.0;
                let aw = p[2] as f32 * sx * size_scale;
                let ah = PROP_HEIGHT as f32 * sx * size_scale;
                imp.r_draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + fwidth, frow + fheight, charset);
                aw
            } else {
                0.0
            };

            ax += aw + PROP_GAP_WIDTH as f32 * sx * size_scale;
        }

        imp.r_set_color(None);
    }

    /// `UI_DrawProportionalString`.
    pub fn ui_draw_proportional_string(&self, imp: &mut dyn CgameImport, mut x: i32, y: i32, s: &str, style: i32, color: &Vec4) {
        let b = latin1::encode(s);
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

        let prop = self.cgs.media.charset_prop;
        if style & UI_DROPSHADOW != 0 {
            let drawcolor = [0.0, 0.0, 0.0, color[3]];
            self.ui_draw_proportional_string2(imp, x + 2, y + 2, &b, &drawcolor, size_scale, prop);
        }

        if style & UI_INVERSE != 0 {
            let drawcolor = [color[0] * 0.8, color[1] * 0.8, color[2] * 0.8, color[3]];
            self.ui_draw_proportional_string2(imp, x, y, &b, &drawcolor, size_scale, prop);
            return;
        }

        if style & UI_PULSE != 0 {
            self.ui_draw_proportional_string2(imp, x, y, &b, color, size_scale, prop);

            let a = 0.5 + 0.5 * (self.cg.time as f32 / PULSE_DIVISOR as f32).sin();
            let drawcolor = [color[0], color[1], color[2], a];
            self.ui_draw_proportional_string2(imp, x, y, &b, &drawcolor, size_scale, self.cgs.media.charset_prop_glow);
            return;
        }

        self.ui_draw_proportional_string2(imp, x, y, &b, color, size_scale, prop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strlen_and_colors() {
        assert_eq!(draw_strlen("^1red^7 white"), 9);
        assert_eq!(draw_strlen("a^^b"), 2);
        assert_eq!(team_color(TEAM_RED), [1.0, 0.2, 0.2, 1.0]);
        assert_eq!(get_color_for_health(0, 100), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(get_color_for_health(100, 0), [1.0, 1.0, 1.0, 1.0]);
        // 40 health, 0 armor: no blue, green (40-30)/30
        let c = get_color_for_health(40, 0);
        assert_eq!(c[2], 0.0);
        assert!((c[1] - 10.0 / 30.0).abs() < 1e-6);
        assert_eq!(ui_proportional_string_width("A"), 18);
    }

    #[test]
    fn fade_color() {
        let mut cg = Cg::new();
        cg.cg.time = 1000;
        assert_eq!(cg.fade_color(0, 100), None);
        assert_eq!(cg.fade_color(500, 400), None);
        assert_eq!(cg.fade_color(900, 1000), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(cg.fade_color(900, 200), Some([1.0, 1.0, 1.0, 0.5]));
    }
}
