//! Ferrovane's data (GAME.md), made in code: everything in the game's
//! `ferrovane/` directory. Nothing is taken from another game; every file
//! is listed in ASSETS.md.

pub mod arena;
pub mod bots;
pub mod drone;
pub mod effects;
pub mod font;
pub mod guns;
pub mod hud;
pub mod kit;
pub mod md3;
pub mod sdf;
pub mod sound;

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
bind 5 \"weapon 6\"
bind 6 \"weapon 7\"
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

// the menus' background: the casting hall in silhouette
fv/menuback
{
\tnopicmip
\tnomipmaps
\t{
\t\tmap gfx/fv/menuback.tga
\t\trgbgen identity
\t}
\t{
\t\tmap gfx/fv/glow.tga
\t\tblendfunc GL_ONE GL_ONE
\t\ttcmod scroll 0.004 -0.02
\t\trgbgen wave sin 0.35 0.1 0 0.07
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

/// The menus' background: a casting hall in silhouette. Girders and a
/// gantry crane stand dark against the glow of the pour at the bottom and
/// cold daylight from roof vents at the top.
pub fn menuback_image() -> Rgba {
    Rgba::from_fn(1024, 512, |u, v| {
        // the air: cold at the top, molten orange at the floor
        let heat = ((v - 0.45) / 0.55).clamp(0.0, 1.0).powf(1.8);
        let haze = noise::fbm(u * 2.0, v, 6, 4, 31) * 0.05;
        let mut c = [0.05 + 0.02 * (1.0 - v) + haze, 0.06 + 0.02 * (1.0 - v) + haze, 0.08 + 0.03 * (1.0 - v) + haze];
        c[0] += heat * 0.75;
        c[1] += heat * 0.28;
        c[2] += heat * 0.05;
        // roof vents: pale shafts slanting down from the top
        for (x0, w) in [(0.18f32, 0.035f32), (0.47, 0.03), (0.78, 0.04)] {
            let x = u - x0 - (0.12 * v);
            let shaft = (1.0 - (x / w).abs()).clamp(0.0, 1.0) * (1.0 - v * 1.4).clamp(0.0, 1.0) * 0.12;
            c[0] += shaft * 0.8;
            c[1] += shaft * 0.9;
            c[2] += shaft;
        }
        // silhouettes: columns, a crane girder and its hook
        let column = [0.06f32, 0.3, 0.62, 0.92].iter().any(|&x| (u - x).abs() < 0.018 + 0.006 * v);
        let girder = (0.16..0.2).contains(&v) || ((0.2..0.235).contains(&v) && ((u * 40.0).fract() < 0.18));
        let hook = (u - 0.4).abs() < 0.003 && (0.2..0.52).contains(&v) || ((u - 0.4).abs() < 0.02 && (0.52..0.56).contains(&v));
        let floor = v > 0.93 - 0.02 * (u * 9.0).sin().abs();
        if column || girder || hook || floor {
            c = [0.015, 0.014, 0.016];
        }
        [c[0], c[1], c[2], 1.0]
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

/// The drone's files under `models/players/drone`.
fn build_drone(game: &Path) -> std::io::Result<()> {
    let dir = format!("models/players/{}", drone::MODEL);
    write(game, &format!("{dir}/lower.md3"), &drone::lower().to_md3())?;
    write(game, &format!("{dir}/upper.md3"), &drone::upper().to_md3())?;
    write(game, &format!("{dir}/head.md3"), &drone::head().to_md3())?;
    write(game, &format!("{dir}/animation.cfg"), drone::animation_cfg().as_bytes())?;
    for (skin, paint) in drone::SKINS {
        for part in ["lower", "upper", "head"] {
            write(game, &format!("{dir}/{part}_{skin}.skin"), drone::skin_file(part, skin).as_bytes())?;
        }
        write(game, &format!("{dir}/body_{skin}.tga"), &drone::body_texture(paint).tga())?;
        write(game, &format!("{dir}/icon_{skin}.tga"), &drone::icon(skin).tga())?;
    }
    write(game, "scripts/fv_drone.shader", drone::lens_shaders().as_bytes())?;
    Ok(())
}

/// The weapons, pickups, scrap, their textures, shaders and icons.
fn build_kit(game: &Path) -> std::io::Result<()> {
    for w in guns::weapons() {
        write(game, &format!("models/fv/weapons/{}.md3", w.name), &w.model.to_md3())?;
        if let Some(barrel) = &w.barrel {
            write(game, &format!("models/fv/weapons/{}_barrel.md3", w.name), &barrel.to_md3())?;
        }
        write(game, &format!("models/fv/weapons/{}_hand.md3", w.name), &w.hand.to_md3())?;
        write(game, &format!("models/fv/weapons/{}_flash.md3", w.name), &kit::flash(w.name, w.flash).to_md3())?;
        write(game, &format!("icons/fv/{}.tga", w.name), &kit::icon(w.name).tga())?;
    }
    for m in guns::materials(512) {
        let base = guns::shader(m.name);
        write(game, &format!("{base}.tga"), &m.albedo.tga())?;
        write(game, &format!("{base}_n.png"), &m.normal.png())?;
        write(game, &format!("{base}_orm.png"), &m.orm.png())?;
    }
    write(game, &format!("{}.tga", guns::CHARGE), &guns::charge_image().tga())?;
    write(game, "scripts/fv_guns.shader", guns::shader_script().as_bytes())?;
    write(game, "models/fv/weapons/hand.md3", &kit::hand().to_md3())?;
    write(game, "models/fv/weapons/slag_glob.md3", &kit::slag_glob().to_md3())?;
    write(game, "models/fv/weapons/arc_spark.md3", &kit::arc_spark().to_md3())?;
    for (name, m) in kit::items() {
        write(game, &format!("models/fv/items/{name}.md3"), &m.to_md3())?;
        write(game, &format!("icons/fv/{name}.tga"), &kit::icon(name).tga())?;
    }
    for (name, m) in kit::scrap() {
        write(game, &format!("models/gibs/{name}.md3"), &m.to_md3())?;
    }
    for (i, (name, c)) in kit::METALS.iter().enumerate() {
        write(game, &format!("models/fv/{name}.tga"), &kit::metal_texture(*c, 50 + i as u32).tga())?;
    }
    for (colour, c) in kit::GLOWS {
        write(game, &format!("models/fv/flash_{colour}.tga"), &kit::flash_texture(c).tga())?;
    }
    write(game, "scripts/fv_kit.shader", kit::shader_script().as_bytes())?;
    Ok(())
}

/// Writes the game's data into `game` (the `ferrovane/` directory under a
/// base path).
pub fn build(game: &Path) -> std::io::Result<()> {
    write(game, "default.cfg", DEFAULT_CFG.as_bytes())?;
    write(game, "scripts/fv_engine.shader", SHADERS.as_bytes())?;
    write(game, "scripts/shaderlist.txt", b"fv_engine\nfv_drone\nfv_kit\nfv_guns\nfv_effects\nfv_hud\n")?;
    write(game, "gfx/2d/bigchars.tga", &font::sheet(512).tga())?;
    write(game, "gfx/fv/console.tga", &console_image().tga())?;
    write(game, "gfx/fv/glow.tga", &glow_image().tga())?;
    write(game, "gfx/fv/menuback.tga", &menuback_image().tga())?;
    build_drone(game)?;
    build_kit(game)?;
    for (path, image) in hud::images() {
        write(game, &path, &image.tga())?;
    }
    write(game, "scripts/fv_hud.shader", hud::shader_script().as_bytes())?;
    for (path, image) in effects::images() {
        write(game, path, &image.tga())?;
    }
    write(game, "scripts/fv_effects.shader", effects::shader_script().as_bytes())?;
    for (path, model) in effects::impact_models() {
        write(game, path, &model.to_md3())?;
    }
    for (rel, text) in bots::files() {
        write(game, &rel, text.as_bytes())?;
    }
    for (path, x) in sound::sounds() {
        write(game, &path, &sound::wav(&x))?;
    }
    for (path, x) in sound::music() {
        write(game, path, &sound::wav_stereo(&x))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cfg_binds_the_six_weapons_to_keys_1_to_6() {
        // the weapon numbers of q3_bg::fv_items::FV_WEAPONS
        for (key, wp) in [(1, 1), (2, 2), (3, 3), (4, 4), (5, 6), (6, 7)] {
            assert!(DEFAULT_CFG.contains(&format!("bind {key} \"weapon {wp}\"")), "key {key}");
        }
        assert!(!DEFAULT_CFG.contains("weapon 5") && !DEFAULT_CFG.contains("weapon 8"));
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
