//! Ferrovane's HUD art (GAME.md), at the paths the cgame loads: the
//! numbers (`gfx/2d/numbers/*_32b`), the crosshairs, the proportional
//! fonts of the loading screen (`menu/art/font1_prop`, laid out by the
//! cgame's `PROP_MAP`), the scoreboard's headings and skill marks, the
//! weapon selection frame, the medals and the small status icons. Text is
//! the game's dot-matrix glyphs (`font`); the rest simple shapes. Mostly
//! white with coverage in alpha: the cgame tints it.

use q3_content::image::Rgba;

use q3_cgame::drawtools::{PROP_HEIGHT, PROP_MAP, PROP_MAP_B, PROPB_HEIGHT};

use crate::font::{COLS, ROWS, glyph, lit};

/// The number images' names (`sb_nums`) and their characters.
pub const NUMBERS: [(&str, u8); 11] = [
    ("zero", b'0'),
    ("one", b'1'),
    ("two", b'2'),
    ("three", b'3'),
    ("four", b'4'),
    ("five", b'5'),
    ("six", b'6'),
    ("seven", b'7'),
    ("eight", b'8'),
    ("nine", b'9'),
    ("minus", b'-'),
];

/// Character `c` as lamp dots filling a `size`×`size` image (the cgame
/// stretches it to the field's cell).
pub fn number(c: u8, size: usize) -> Rgba {
    let g = glyph(c).unwrap_or("");
    let (pitch_x, pitch_y) = (1.0 / COLS as f32, 1.0 / ROWS as f32);
    let fill = 0.8;
    let coverage = |u: f32, v: f32| -> f32 {
        let (col, row) = ((u / pitch_x) as usize, (v / pitch_y) as usize);
        if col >= COLS || row >= ROWS || !lit(g, col, row) {
            return 0.0;
        }
        let (fx, fy) = (u / pitch_x - col as f32 - 0.5, v / pitch_y - row as f32 - 0.5);
        if fx.abs() * 2.0 <= fill && fy.abs() * 2.0 <= fill { 1.0 } else { 0.0 }
    };
    supersample(size, coverage)
}

/// A crosshair, `size`×`size`: one of ten shapes (`a`..`j`).
pub fn crosshair(which: u8, size: usize) -> Rgba {
    let shape = move |u: f32, v: f32| -> f32 {
        let (x, y) = (u - 0.5, v - 0.5);
        let r = (x * x + y * y).sqrt();
        let (ax, ay) = (x.abs(), y.abs());
        let on = match which {
            // a dot
            b'a' => r < 0.06,
            // a plus with a gap
            b'b' => (ax < 0.03 && ay > 0.1 && ay < 0.4) || (ay < 0.03 && ax > 0.1 && ax < 0.4),
            // a ring
            b'c' => (r - 0.3).abs() < 0.03,
            // a ring and a dot (the default, `cg_drawCrosshair 4`)
            b'd' => (r - 0.3).abs() < 0.03 || r < 0.05,
            // four corner brackets
            b'e' => {
                let corner = ax > 0.22 && ay > 0.22 && ax < 0.4 && ay < 0.4;
                corner && (ax < 0.25 || ay < 0.25)
            }
            // a plus, closed
            b'f' => (ax < 0.03 && ay < 0.35) || (ay < 0.03 && ax < 0.35),
            // an x with a gap
            b'g' => ((x - y).abs() < 0.04 || (x + y).abs() < 0.04) && r > 0.1 && r < 0.4,
            // a chevron
            b'h' => y > 0.0 && (y - ax).abs() < 0.035 && ax < 0.3,
            // a small square of four dots
            b'i' => [(-0.15, -0.15), (0.15, -0.15), (-0.15, 0.15), (0.15, 0.15)]
                .iter()
                .any(|&(cx, cy)| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < 0.05),
            // a ring with ticks
            _ => (r - 0.3).abs() < 0.025 || ((ax < 0.025 || ay < 0.025) && r > 0.32 && r < 0.45),
        };
        if on { 1.0 } else { 0.0 }
    };
    supersample(size, shape)
}

/// White, with `coverage(u, v)` averaged over 4×4 samples a texel in alpha.
fn supersample(size: usize, coverage: impl Fn(f32, f32) -> f32) -> Rgba {
    let n = 4;
    let texel = 1.0 / size as f32;
    Rgba::from_fn(size, size, |u, v| {
        let (x0, y0) = (u - 0.5 * texel, v - 0.5 * texel);
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                sum += coverage(x0 + (i as f32 + 0.5) / n as f32 * texel, y0 + (j as f32 + 0.5) / n as f32 * texel);
            }
        }
        [1.0, 1.0, 1.0, sum / (n * n) as f32]
    })
}

/// The lit columns of glyph `g`: first and last (5 and 0 when empty).
fn columns(g: &str) -> (usize, usize) {
    let used: Vec<usize> = (0..COLS).filter(|&c| (0..ROWS).any(|r| lit(g, c, r))).collect();
    (used.first().copied().unwrap_or(0), used.last().copied().unwrap_or(0))
}

/// The coverage of the text `text` set in the dot-matrix glyphs inside
/// the box `(x, y, w, h)` (texels) at texel `(px, py)`: the dots are as
/// tall as the box allows, narrowed to fit the box's width, and centred.
fn text_coverage(text: &[u8], (x, y, w, h): (f32, f32, f32, f32), px: f32, py: f32) -> f32 {
    let glyphs: Vec<&str> = text.iter().map(|&c| glyph(c).unwrap_or("")).collect();
    let spans: Vec<(usize, usize)> = glyphs.iter().map(|g| if g.is_empty() { (0, 2) } else { columns(g) }).collect();
    // in dots: each glyph's lit columns and one dot between glyphs
    let dots: usize = spans.iter().map(|(a, b)| b - a + 1).sum::<usize>() + text.len().saturating_sub(1);
    let pitch_y = h / (ROWS as f32 + 0.6);
    let pitch_x = pitch_y.min(w / dots.max(1) as f32);
    let x0 = x + (w - pitch_x * dots as f32) * 0.5;
    let y0 = y + (h - pitch_y * ROWS as f32) * 0.5;
    let (row, fy) = (((py - y0) / pitch_y).floor(), (py - y0) / pitch_y);
    if row < 0.0 || row >= ROWS as f32 || px < x0 {
        return 0.0;
    }
    let mut dx = ((px - x0) / pitch_x).floor() as usize;
    for (g, (a, b)) in glyphs.iter().zip(&spans) {
        let n = b - a + 1;
        if dx < n {
            let col = a + dx;
            if !lit(g, col, row as usize) {
                return 0.0;
            }
            let cx = (px - x0) / pitch_x;
            let (ox, oy) = (cx - cx.floor() - 0.5, fy - row - 0.5);
            return if ox.abs() * 2.0 <= 0.8 && oy.abs() * 2.0 <= 0.8 { 1.0 } else { 0.0 };
        }
        dx -= n;
        if dx == 0 {
            return 0.0;
        }
        dx -= 1;
    }
    0.0
}

/// A proportional font sheet (256×256): each character's glyph in its box
/// of `map` (x, y, width; `height` high), the box's text drawn with
/// `text_coverage`. With `glow`, a soft halo instead (the pulsing font).
fn prop_sheet(boxes: &[(u8, [i32; 3])], height: i32, glow: bool) -> Rgba {
    let size = 256;
    let cover = |px: f32, py: f32| -> f32 {
        for &(c, [x, y, w]) in boxes {
            let (x, y, w, h) = (x as f32, y as f32, w as f32, height as f32);
            if px >= x && px < x + w && py >= y && py < y + h {
                return text_coverage(&[c], (x, y, w, h), px, py);
            }
        }
        0.0
    };
    let sharp = supersample(size, |u, v| cover(u * size as f32, v * size as f32));
    if !glow {
        return sharp;
    }
    // a 5×5 box blur of the coverage, twice
    let mut a: Vec<f32> = sharp.data.as_chunks::<4>().0.iter().map(|p| p[3] as f32 / 255.0).collect();
    for _ in 0..2 {
        let src = a.clone();
        for y in 0..size {
            for x in 0..size {
                let mut sum = 0.0;
                for j in -2i32..=2 {
                    for i in -2i32..=2 {
                        let (xx, yy) = ((x as i32 + i).clamp(0, 255) as usize, (y as i32 + j).clamp(0, 255) as usize);
                        sum += src[yy * size + xx];
                    }
                }
                a[y * size + x] = sum / 25.0;
            }
        }
    }
    let mut out = sharp;
    for (p, v) in out.data.as_chunks_mut::<4>().0.iter_mut().zip(a) {
        p[3] = ((v * 1.6).min(1.0) * 255.0) as u8;
    }
    out
}

/// `menu/art/font1_prop`: the characters of `PROP_MAP` (the lower case
/// shares the capitals' boxes).
pub fn font1_prop(glow: bool) -> Rgba {
    let boxes: Vec<(u8, [i32; 3])> =
        (33u8..127).filter(|c| !c.is_ascii_lowercase()).map(|c| (c, PROP_MAP[c as usize])).filter(|(_, b)| b[2] > 0).collect();
    prop_sheet(&boxes, PROP_HEIGHT, glow)
}

/// `menu/art/font2_prop`: the banner font, capitals only.
pub fn font2_prop() -> Rgba {
    let boxes: Vec<(u8, [i32; 3])> = (0..26).map(|i| (b'A' + i as u8, PROP_MAP_B[i])).collect();
    prop_sheet(&boxes, PROPB_HEIGHT, false)
}

/// `text` across a `w`×`h` image.
pub fn label(text: &str, w: usize, h: usize) -> Rgba {
    let t = text.as_bytes();
    let (fw, fh) = (w as f32, h as f32);
    let n = 4;
    Rgba::from_fn(w, h, |u, v| {
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                let px = u * fw + (i as f32 + 0.5) / n as f32 - 0.5;
                let py = v * fh + (j as f32 + 0.5) / n as f32 - 0.5;
                sum += text_coverage(t, (0.0, 0.0, fw, fh), px, py);
            }
        }
        [1.0, 1.0, 1.0, sum / (n * n) as f32]
    })
}

/// A bot's skill on the scoreboard: `n` of five lamps lit, in a row.
pub fn skill(n: usize, size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let k = (u * 5.0) as usize;
        let (fx, fy) = (u * 5.0 - k as f32 - 0.5, (v - 0.5) * 2.5);
        if fx.abs() < 0.35 && fy.abs() < 0.35 {
            if k < n { [1.0, 0.62, 0.18, 1.0] } else { [0.25, 0.2, 0.15, 1.0] }
        } else {
            [0.0; 4]
        }
    })
}

/// The weapon selection frame: amber corner brackets.
pub fn select_frame(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let (ax, ay) = ((u - 0.5).abs(), (v - 0.5).abs());
        let edge = ax > 0.44 || ay > 0.44;
        let corner = ax > 0.3 && ay > 0.3;
        if edge && corner { [1.0, 0.62, 0.18, 1.0] } else { [0.0; 4] }
    })
}

/// A red cross in a ring: no ammunition, a lost connection.
pub fn cross(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let (x, y) = (u - 0.5, v - 0.5);
        let r = (x * x + y * y).sqrt();
        let on = (r - 0.4).abs() < 0.05 || (((x - y).abs() < 0.06 || (x + y).abs() < 0.06) && r < 0.4);
        if on { [0.9, 0.15, 0.1, 1.0] } else { [0.0; 4] }
    })
}

/// A medal: an amber hexagonal badge with a letter.
pub fn medal(letter: u8, size: usize) -> Rgba {
    let fs = size as f32;
    Rgba::from_fn(size, size, |u, v| {
        let (x, y) = ((u - 0.5).abs(), (v - 0.5).abs());
        let hex = x < 0.43 && x * 0.5 + y * 0.866 < 0.43;
        if !hex {
            return [0.0; 4];
        }
        let inner = x < 0.37 && x * 0.5 + y * 0.866 < 0.37;
        let t = text_coverage(&[letter], (fs * 0.28, fs * 0.22, fs * 0.44, fs * 0.56), u * fs, v * fs);
        if t > 0.5 {
            [0.12, 0.07, 0.02, 1.0]
        } else if inner {
            [1.0, 0.62, 0.18, 1.0]
        } else {
            [0.55, 0.32, 0.1, 1.0]
        }
    })
}

/// A dark steel tile (the border round a smaller view).
pub fn backtile(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let g = 0.1 + 0.04 * q3_content::noise::fbm(u, v, 8, 3, 111);
        let seam = if u < 0.02 || v < 0.02 { 0.6 } else { 1.0 };
        [g * seam, g * seam, g * seam * 1.1, 1.0]
    })
}

/// The loading screen's picture when a map has no level shot: the hall's
/// glow behind a dark grid.
pub fn unknown_map(w: usize, h: usize) -> Rgba {
    Rgba::from_fn(w, h, |u, v| {
        let glow = (1.0 - ((u - 0.5).powi(2) * 2.0 + (v - 0.8).powi(2) * 4.0)).max(0.0);
        let grid = if (u * 16.0).fract() < 0.04 || (v * 12.0).fract() < 0.05 { 0.5 } else { 1.0 };
        [(0.06 + 0.5 * glow) * grid, (0.05 + 0.22 * glow) * grid, (0.06 + 0.06 * glow) * grid, 1.0]
    })
}

/// The level shot's detail overlay: a faint grain around mid-grey, drawn
/// with `GL_DST_COLOR GL_SRC_COLOR` (mid-grey leaves the picture as it is).
pub fn detail(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let g = 0.5 + (q3_content::noise::value(u, v, 64, 112) - 0.5) * 0.12 - if (v * 128.0).fract() < 0.3 { 0.03 } else { 0.0 };
        [g, g, g, 1.0]
    })
}

/// The medals: shader name, image, letter.
const MEDALS: [(&str, u8); 6] = [
    ("medal_impressive", b'I'),
    ("medal_excellent", b'E'),
    ("medal_gauntlet", b'R'),
    ("medal_defend", b'D'),
    ("medal_assist", b'A'),
    ("medal_capture", b'C'),
];

/// The images, as (path, image).
pub fn images() -> Vec<(String, Rgba)> {
    let mut v: Vec<(String, Rgba)> =
        NUMBERS.iter().map(|&(name, c)| (format!("gfx/2d/numbers/{name}_32b.tga"), number(c, 64))).collect();
    for c in b'a'..=b'j' {
        v.push((format!("gfx/2d/crosshair{}.tga", c as char), crosshair(c, 64)));
    }
    v.push(("menu/art/font1_prop.tga".into(), font1_prop(false)));
    v.push(("menu/art/font1_prop_glo.tga".into(), font1_prop(true)));
    v.push(("menu/art/font2_prop.tga".into(), font2_prop()));
    for tab in ["score", "ping", "time", "name"] {
        v.push((format!("menu/tab/{tab}.tga"), label(&tab.to_uppercase(), 128, 32)));
    }
    for n in 1..=5 {
        v.push((format!("menu/art/skill{n}.tga"), skill(n, 32)));
    }
    v.push(("gfx/2d/select.tga".into(), select_frame(64)));
    v.push(("icons/noammo.tga".into(), cross(64)));
    v.push(("gfx/2d/net.tga".into(), cross(64)));
    v.push(("gfx/2d/defer.tga".into(), label("...", 64, 64)));
    v.push(("gfx/2d/backtile.tga".into(), backtile(64)));
    v.push(("gfx/2d/colorbar.tga".into(), Rgba::from_fn(8, 8, |_, _| [1.0; 4])));
    v.push(("menu/art/unknownmap.tga".into(), unknown_map(256, 192)));
    v.push(("gfx/fv/detail.tga".into(), detail(128)));
    v.push(("gfx/fv/disconnected.tga".into(), cross(64)));
    v.push(("gfx/fv/lagometer.tga".into(), Rgba::from_fn(8, 8, |_, _| [0.05, 0.05, 0.06, 0.6])));
    for (name, c) in MEDALS {
        v.push((format!("gfx/fv/{name}.tga"), medal(c, 64)));
    }
    v
}

/// `scripts/fv_hud.shader`: the HUD art that is drawn by shader name.
pub fn shader_script() -> String {
    let mut s = String::from("// Ferrovane: HUD art drawn by shader name (generated by fv-content)\n\n");
    let pic = |name: &str, image: &str| {
        format!("{name}\n{{\n\tnopicmip\n\t{{\n\t\tclampmap gfx/fv/{image}.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\trgbGen vertex\n\t}}\n}}\n\n")
    };
    s.push_str(&pic("disconnected", "disconnected"));
    s.push_str(&pic("lagometer", "lagometer"));
    for (name, _) in MEDALS {
        s.push_str(&pic(name, name));
    }
    s.push_str("levelShotDetail\n{\n\tnopicmip\n\t{\n\t\tmap gfx/fv/detail.tga\n\t\tblendFunc GL_DST_COLOR GL_SRC_COLOR\n\t\trgbGen identity\n\t}\n}\n\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every number has lit dots, and every crosshair shows something.
    #[test]
    fn numbers_and_crosshairs_are_drawn() {
        for (path, img) in images() {
            let lit = img.data.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count();
            assert!(lit > 20, "{path}: {lit} texels");
        }
    }
}
