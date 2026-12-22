//! Ferrovane's marks and small effects (GAME.md): what shots leave on
//! walls, the drones' blob shadows, the oil a hit drone sheds, smoke, the
//! carbine's tracer, the sparks of a hit, the balloon over a typing drone,
//! and the weapons' beams and impacts (the Coil Lance's core, rings and
//! burst, the Arc Welder's arc, the Slag Lobber's burst), under the shader
//! and model names the cgame registers for them. Made in code.
//!
//! Darkening marks use `blendFunc GL_ZERO GL_ONE_MINUS_SRC_COLOR`: the
//! image's brightness is how much it darkens.

use q3_content::image::Rgba;
use q3_content::noise::fbm;

use crate::md3::{Mesh, Model, static_model};

/// The distance from the image's centre, 0 at the centre, 1 at an edge.
fn radius(u: f32, v: f32) -> f32 {
    ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt() * 2.0
}

/// A small pit with a dark ring: the carbine's and the scatter's hits.
pub fn pit(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v);
        let d = if r < 0.25 { 0.95 } else { (1.0 - (r - 0.25) / 0.6).clamp(0.0, 1.0).powf(2.0) * 0.6 };
        [d, d, d, 1.0]
    })
}

/// A ragged scorch: the slag's bursts.
pub fn scorch(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v) + (fbm(u, v, 6, 4, 101) - 0.5) * 0.5;
        let d = (1.0 - r).clamp(0.0, 1.0).powf(0.8) * 0.85;
        [d, d, d, 1.0]
    })
}

/// A deep hole with a burnt rim: the Coil Lance's.
pub fn hole(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v);
        let d = if r < 0.35 { 1.0 } else { (1.0 - (r - 0.35) / 0.55).clamp(0.0, 1.0) * 0.7 };
        [d, d, d, 1.0]
    })
}

/// A hot weld spot, drawn additively and coloured by the cgame: the Arc
/// Welder's.
pub fn weld(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let g = (1.0 - radius(u, v)).clamp(0.0, 1.0).powf(2.0);
        [g, g * 0.8, g * 0.6, 1.0]
    })
}

/// A soft round shadow under a drone.
pub fn shadow(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let d = (1.0 - radius(u, v)).clamp(0.0, 1.0).powf(1.5) * 0.8;
        [d, d, d, 1.0]
    })
}

/// A splash of dark oil with droplets: what a hit drone sheds.
pub fn oil(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v) + (fbm(u, v, 8, 3, 102) - 0.5) * 0.7;
        let a = if r < 0.6 { 0.9 } else { 0.0 };
        [0.04, 0.035, 0.03, a]
    })
}

/// A soft, lumpy puff of smoke (white; the cgame tints it).
pub fn smoke(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v) + (fbm(u, v, 4, 4, 103) - 0.5) * 0.6;
        let a = (1.0 - r).clamp(0.0, 1.0).powf(1.5);
        [1.0, 1.0, 1.0, a]
    })
}

/// The carbine's tracer: a bright core along u, fading to the sides.
pub fn tracer(size: usize) -> Rgba {
    Rgba::from_fn(size, size / 4, |_, v| {
        let g = (1.0 - ((v - 0.5).abs() * 2.0)).clamp(0.0, 1.0).powf(3.0);
        [g * 0.6, g * 0.9, g, 1.0]
    })
}

/// Sparks flying out of a hit: thin bright streaks from the centre
/// (white; tinted per use).
pub fn sparks(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let (x, y) = (u - 0.5, v - 0.5);
        let r = (x * x + y * y).sqrt() * 2.0;
        let a = y.atan2(x);
        let streak = ((a * 7.0).sin().abs().powf(40.0) + (a * 11.0 + 1.3).sin().abs().powf(60.0)).min(1.0);
        let g = (streak * (1.0 - r).max(0.0) + (1.0 - r * 3.0).max(0.0)).min(1.0);
        [g, g, g, 1.0]
    })
}

/// A dark oil droplet (the trail a badly hit drone leaves).
pub fn droplet(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let a = (1.0 - radius(u, v) * 1.2).clamp(0.0, 1.0).powf(0.5);
        [0.05, 0.045, 0.04, a]
    })
}

/// Oil splashed over the view when the pilot is hit: smears at the edges.
pub fn view_oil(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let edge = (radius(u, v) - 0.55).max(0.0) * 2.2 + (fbm(u, v, 5, 4, 104) - 0.5) * 0.6;
        let a = edge.clamp(0.0, 1.0);
        [0.06, 0.05, 0.04, a]
    })
}

/// A rising bubble: a thin bright ring.
pub fn bubble(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let a = (1.0 - ((radius(u, v) - 0.75).abs() * 8.0)).clamp(0.0, 1.0);
        [0.8, 0.9, 1.0, a]
    })
}

/// The balloon over a drone typing a chat line: an amber bubble with three
/// dots, in the game's dot-matrix look.
pub fn balloon(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let inside = (u - 0.5).abs() < 0.42 && (v - 0.42).abs() < 0.28;
        let tail = v > 0.7 && v < 0.88 && (u - 0.36).abs() < (0.88 - v) * 0.6;
        let dot = [0.3, 0.5, 0.7].iter().any(|&x| ((u - x).powi(2) + (v - 0.42).powi(2)).sqrt() < 0.06);
        if dot {
            [0.1, 0.06, 0.02, 1.0]
        } else if inside || tail {
            [1.0, 0.62, 0.18, 1.0]
        } else {
            [0.0, 0.0, 0.0, 0.0]
        }
    })
}

/// The Coil Lance's core: a bright line along u with a soft halo across v
/// and a faint spiral of the coil's field.
pub fn lance_core(size: usize) -> Rgba {
    Rgba::from_fn(size, size / 4, |u, v| {
        let d = (v - 0.5).abs() * 2.0;
        let core = (1.0 - d * 4.0).max(0.0);
        let halo = (1.0 - d).max(0.0).powf(2.0) * 0.5;
        let spiral = ((u * std::f32::consts::TAU * 4.0 + v * 9.0).sin() * 0.5 + 0.5) * (1.0 - d).max(0.0) * 0.3;
        let g = (core + halo + spiral).min(1.0);
        [g, g, g, 1.0]
    })
}

/// A soft ring: the Coil Lance's rings and its burst at the wall.
pub fn ring(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let g = (1.0 - ((radius(u, v) - 0.7).abs() * 5.0)).clamp(0.0, 1.0).powf(1.5);
        [g, g, g, 1.0]
    })
}

/// The Arc Welder's arc: a jagged bright line along u (tiling in u), with
/// a fainter second strand.
pub fn arc(width: usize, height: usize) -> Rgba {
    let path = |u: f32, seed: u32, amp: f32| 0.5 + (fbm(u, 0.37, 8, 4, seed) - 0.5) * amp;
    Rgba::from_fn(width, height, |u, v| {
        let a = (1.0 - ((v - path(u, 105, 0.9)).abs() * 18.0)).max(0.0);
        let b = (1.0 - ((v - path(u, 106, 1.1)).abs() * 30.0)).max(0.0) * 0.5;
        let g = (a + b).min(1.0);
        [g * 0.85, g * 0.8, g, 1.0]
    })
}

/// The Slag Lobber's burst: a ragged orange fireball, hot in the middle.
pub fn slag_burst(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let r = radius(u, v) + (fbm(u, v, 5, 4, 107) - 0.5) * 0.5;
        let g = (1.0 - r).clamp(0.0, 1.0);
        [g.powf(0.6), g.powf(1.3) * 0.7, g.powf(2.5) * 0.35, 1.0]
    })
}

/// `image` with its colour scaled by `c` (clamped).
fn tinted(image: &Rgba, c: [f32; 3]) -> Rgba {
    let mut out = Rgba { width: image.width, height: image.height, data: image.data.clone() };
    for p in out.data.as_chunks_mut::<4>().0 {
        for k in 0..3 {
            p[k] = (p[k] as f32 * c[k]).min(255.0) as u8;
        }
    }
    out
}

/// The impact models (`models/weaphits/*`): flat cards facing +x, the way
/// the cgame turns them (x along the wall's normal); the cgame draws them
/// with its own shader.
pub fn impact_models() -> Vec<(&'static str, Model)> {
    let card = |name: &str, half: f32, shader: &str| {
        let mut m = Mesh::default();
        let (h, x) = (half, 1.0);
        m.quad([[x, -h, -h], [x, h, -h], [x, h, h], [x, -h, h]], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
        static_model(name, vec![m.surface("card", shader)], &[])
    };
    vec![
        ("models/weaphits/bullet.md3", card("bullet", 6.0, "fv/impact_spark")),
        ("models/weaphits/ring02.md3", card("ring02", 14.0, "fv/lance_burst")),
        ("models/weaphits/boom01.md3", card("boom01", 24.0, "fv/slag_burst")),
    ]
}

/// The images, as (path, image).
pub fn images() -> Vec<(&'static str, Rgba)> {
    vec![
        ("gfx/fv/mark_pit.tga", pit(64)),
        ("gfx/fv/mark_scorch.tga", scorch(128)),
        ("gfx/fv/mark_hole.tga", hole(64)),
        ("gfx/fv/mark_weld.tga", weld(64)),
        ("gfx/fv/mark_shadow.tga", shadow(64)),
        ("gfx/fv/mark_oil.tga", oil(64)),
        ("gfx/fv/smoke.tga", smoke(64)),
        ("gfx/fv/tracer.tga", tracer(64)),
        ("gfx/fv/sparks.tga", tinted(&sparks(64), [1.0, 0.75, 0.4])),
        ("gfx/fv/droplet.tga", droplet(32)),
        ("gfx/fv/view_oil.tga", view_oil(128)),
        ("gfx/fv/bubble.tga", bubble(32)),
        ("gfx/fv/balloon.tga", balloon(64)),
        ("gfx/fv/lance_core.tga", lance_core(128)),
        ("gfx/fv/ring.tga", ring(64)),
        ("gfx/fv/ring_amber.tga", tinted(&ring(64), [1.0, 0.75, 0.35])),
        ("gfx/fv/spark_cyan.tga", tinted(&sparks(64), [0.55, 0.9, 1.0])),
        ("gfx/fv/arc.tga", arc(256, 64)),
        ("gfx/fv/slag_burst.tga", slag_burst(128)),
    ]
}

/// `scripts/fv_marks.shader`.
pub fn shader_script() -> String {
    let darken = |name: &str, image: &str| {
        format!(
            "{name}\n{{\n\tpolygonOffset\n\t{{\n\t\tmap gfx/fv/{image}.tga\n\t\tblendFunc GL_ZERO GL_ONE_MINUS_SRC_COLOR\n\t\trgbGen exactVertex\n\t}}\n}}\n\n"
        )
    };
    let mut s = String::from("// Ferrovane: marks and shadows (generated by fv-content)\n\n");
    s.push_str(&darken("gfx/damage/bullet_mrk", "mark_pit"));
    s.push_str(&darken("gfx/damage/burn_med_mrk", "mark_scorch"));
    s.push_str(&darken("gfx/damage/hole_lg_mrk", "mark_hole"));
    s.push_str(&darken("markShadow", "mark_shadow"));
    s.push_str(&darken("wake", "mark_shadow"));
    s.push_str(
        "gfx/damage/plasma_mrk\n{\n\tpolygonOffset\n\t{\n\t\tmap gfx/fv/mark_weld.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen vertex\n\t}\n}\n\n",
    );
    // smoke: alpha-blended, tinted and faded by the cgame
    for (name, image) in [("smokePuff", "smoke"), ("shotgunSmokePuff", "smoke"), ("bloodTrail", "droplet")] {
        s.push_str(&format!(
            "{name}\n{{\n\tcull none\n\tentityMergable\n\t{{\n\t\tclampmap gfx/fv/{image}.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\talphaGen vertex\n\t\trgbGen vertex\n\t}}\n}}\n\n"
        ));
    }
    // glowing: additive
    for (name, image) in [("hasteSmokePuff", "smoke"), ("gfx/misc/tracer", "tracer"), ("bloodExplosion", "sparks")] {
        s.push_str(&format!(
            "{name}\n{{\n\tcull none\n\tsort additive\n\t{{\n\t\tclampmap gfx/fv/{image}.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen vertex\n\t}}\n}}\n\n"
        ));
    }
    s.push_str(
        "viewBloodBlend\n{\n\tsort nearest\n\t{\n\t\tclampmap gfx/fv/view_oil.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\trgbGen identityLighting\n\t\talphaGen vertex\n\t}\n}\n\n",
    );
    s.push_str(
        "waterBubble\n{\n\tsort underwater\n\tcull none\n\tentityMergable\n\t{\n\t\tclampmap gfx/fv/bubble.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\trgbGen vertex\n\t\talphaGen vertex\n\t}\n}\n\n",
    );
    s.push_str(
        "sprites/balloon3\n{\n\tnopicmip\n\t{\n\t\tclampmap gfx/fv/balloon.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t}\n}\n\n",
    );
    // the weapons' beams: coloured by the cgame (rgbGen vertex)
    s.push_str(
        "fv/lance_core\n{\n\tsort nearest\n\tcull none\n\t{\n\t\tmap gfx/fv/lance_core.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen vertex\n\t\ttcMod scroll -1 0\n\t}\n}\n\n",
    );
    s.push_str(
        "fv/lance_rings\n{\n\tsort nearest\n\tcull none\n\t{\n\t\tclampmap gfx/fv/ring.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen vertex\n\t}\n}\n\n",
    );
    s.push_str(
        "fv/arc_beam\n{\n\tsort nearest\n\tcull none\n\t{\n\t\tmap gfx/fv/arc.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen wave sin 1 0.4 0 9.3\n\t\ttcMod scale 2 1\n\t\ttcMod scroll -6 0\n\t}\n\t{\n\t\tmap gfx/fv/arc.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen wave sin 0.7 0.5 0.3 6.7\n\t\ttcMod scale -1.3 -1\n\t\ttcMod scroll 4 0\n\t}\n}\n\n",
    );
    // the impacts: they fade over the cgame's 600 ms (the entity's shader
    // time starts with the impact)
    for (name, image) in [("fv/impact_spark", "spark_cyan"), ("fv/lance_burst", "ring_amber"), ("fv/slag_burst", "slag_burst")] {
        s.push_str(&format!(
            "{name}\n{{\n\tcull none\n\tsort additive\n\t{{\n\t\tclampmap gfx/fv/{image}.tga\n\t\tblendFunc GL_ONE GL_ONE\n\t\trgbGen wave inversesawtooth 0 1 0 1.66\n\t}}\n}}\n\n"
        ));
    }
    s.push_str(
        "bloodMark\n{\n\tpolygonOffset\n\t{\n\t\tclampmap gfx/fv/mark_oil.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\trgbGen identityLighting\n\t\talphaGen vertex\n\t}\n}\n\n",
    );
    s
}
