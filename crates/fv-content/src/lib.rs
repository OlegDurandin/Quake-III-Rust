//! Ferrovane's data (GAME.md), made in code: everything in the game's
//! `ferrovane/` directory. Nothing is taken from another game; every file
//! is listed in ASSETS.md.

pub mod font;

use std::path::Path;

use q3_content::image::Rgba;
use q3_content::noise;

/// The data directory's name (`ferrovane::BASE_GAME`).
pub const DIR: &str = "ferrovane";

/// The engine's defaults for Ferrovane: key bindings and settings. Written
/// for this game; the player's changes go to `ferrovane.cfg`.
pub const DEFAULT_CFG: &str = "\
// Ferrovane defaults. Changes are saved to ferrovane.cfg.
unbindall
bind TAB \"+scores\"
bind ESCAPE \"togglemenu\"
bind ` \"toggleconsole\"
bind ~ \"toggleconsole\"
bind w \"+forward\"
bind s \"+back\"
bind a \"+moveleft\"
bind d \"+moveright\"
bind SPACE \"+moveup\"
bind c \"+movedown\"
bind CTRL \"+movedown\"
bind SHIFT \"+speed\"
bind UPARROW \"+forward\"
bind DOWNARROW \"+back\"
bind LEFTARROW \"+left\"
bind RIGHTARROW \"+right\"
bind MOUSE1 \"+attack\"
bind MOUSE2 \"+moveup\"
bind MWHEELUP \"weapprev\"
bind MWHEELDOWN \"weapnext\"
bind q \"weapprev\"
bind e \"weapnext\"
bind 1 \"weapon 1\"
bind 2 \"weapon 2\"
bind 3 \"weapon 3\"
bind 4 \"weapon 4\"
bind 5 \"weapon 5\"
bind 6 \"weapon 6\"
bind t \"messagemode\"
bind F12 \"screenshot\"
seta cl_run 1
seta sensitivity 5
seta cg_fov 100
seta cg_drawFPS 0
seta com_maxfps 0
seta r_swapInterval 1
seta cl_renderer next
seta r_quality 2
seta name \"Pilot\"
";

/// The shader script of the engine's own surfaces: the console, the
/// character sheet and the plain white the 2D code draws with.
pub const SHADERS: &str = "\
// Ferrovane: the engine's 2D surfaces.

white
{
\t{
\t\tmap *white
\t\tblendfunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA
\t\trgbgen vertex
\t}
}

gfx/2d/bigchars
{
\tnopicmip
\tnomipmaps
\t{
\t\tmap gfx/2d/bigchars.tga
\t\tblendfunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA
\t\trgbgen vertex
\t}
}

// the console: dark steel with a slow drift of furnace glow
console
{
\tnopicmip
\tnomipmaps
\t{
\t\tmap gfx/fv/console.tga
\t\trgbgen identity
\t}
\t{
\t\tmap gfx/fv/glow.tga
\t\tblendfunc GL_ONE GL_ONE
\t\ttcmod scroll 0.01 -0.03
\t\trgbgen wave sin 0.55 0.15 0 0.1
\t}
}
";

/// The console's background: brushed dark steel panels with rivets.
pub fn console_image() -> Rgba {
    Rgba::from_fn(512, 256, |u, v| {
        let grain = noise::fbm(u * 0.25, v * 4.0, 8, 4, 11) * 0.06;
        let mottling = noise::fbm(u, v, 4, 3, 12) * 0.05;
        // panel seams every quarter across, one along the middle
        let (px, py) = ((u * 4.0).fract(), (v * 2.0).fract());
        let seam = (px.min(1.0 - px) * 512.0 / 4.0).min(py.min(1.0 - py) * 256.0 / 2.0);
        let seam = if seam < 1.5 { 0.55 } else { 1.0 };
        // rivets near the panel corners
        let (rx, ry) = (px.min(1.0 - px) * 128.0, py.min(1.0 - py) * 128.0);
        let rivet = ((rx - 9.0).powi(2) + (ry - 9.0).powi(2)).sqrt();
        let rivet = if rivet < 3.0 { 0.06 * (1.0 - rivet / 3.0) } else { 0.0 };
        let base = 0.075 + grain + mottling + rivet;
        let l = base * seam;
        [l * 0.95, l, l * 1.08, 1.0]
    })
}

/// The glow that drifts over the console: soft orange blots, black
/// elsewhere (it is added).
pub fn glow_image() -> Rgba {
    Rgba::from_fn(256, 256, |u, v| {
        let n = noise::fbm(u, v, 3, 3, 21);
        let g = ((n - 0.55) * 3.0).clamp(0.0, 1.0).powi(2) * 0.35;
        [g, g * 0.45, g * 0.12, 1.0]
    })
}

/// Writes a file, making its directory.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

/// Writes the game's data into `game` (the `ferrovane/` directory under a
/// base path).
pub fn build(game: &Path) -> std::io::Result<()> {
    write(game, "default.cfg", DEFAULT_CFG.as_bytes())?;
    write(game, "scripts/fv_engine.shader", SHADERS.as_bytes())?;
    write(game, "scripts/shaderlist.txt", b"fv_engine\n")?;
    write(game, "gfx/2d/bigchars.tga", &font::sheet(512).tga())?;
    write(game, "gfx/fv/console.tga", &console_image().tga())?;
    write(game, "gfx/fv/glow.tga", &glow_image().tga())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cfg_binds_the_six_weapons_and_no_more() {
        for n in 1..=6 {
            assert!(DEFAULT_CFG.contains(&format!("bind {n} \"weapon {n}\"")));
        }
        assert!(!DEFAULT_CFG.contains("weapon 7"));
    }

    #[test]
    fn build_writes_the_files_the_engine_needs_to_start() {
        let dir = std::env::temp_dir().join(format!("fv-content-{}", std::process::id()));
        build(&dir).unwrap();
        for f in ["default.cfg", "gfx/2d/bigchars.tga", "scripts/fv_engine.shader", "gfx/fv/console.tga"] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
