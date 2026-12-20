//! Ferrovane's HUD numbers and crosshairs (GAME.md), at the paths the
//! cgame loads (`gfx/2d/numbers/*_32b`, `gfx/2d/crosshaira..j`). The
//! numbers are the game's dot-matrix glyphs (`font`), large; the
//! crosshairs are simple shapes. White with coverage in alpha: the cgame
//! tints both.

use q3_content::image::Rgba;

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

/// The images, as (path, image).
pub fn images() -> Vec<(String, Rgba)> {
    let mut v: Vec<(String, Rgba)> =
        NUMBERS.iter().map(|&(name, c)| (format!("gfx/2d/numbers/{name}_32b.tga"), number(c, 64))).collect();
    for c in b'a'..=b'j' {
        v.push((format!("gfx/2d/crosshair{}.tga", c as char), crosshair(c, 64)));
    }
    v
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
