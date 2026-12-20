//! Ferrovane's marks and small effects (GAME.md): what shots leave on
//! walls, the drones' blob shadows, the oil a hit drone sheds, smoke, the
//! carbine's tracer, the sparks of a hit and the balloon over a typing
//! drone, under the shader names the cgame registers for them. Made in
//! code.
//!
//! Darkening marks use `blendFunc GL_ZERO GL_ONE_MINUS_SRC_COLOR`: the
//! image's brightness is how much it darkens.

use q3_content::image::Rgba;
use q3_content::noise::fbm;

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

/// Sparks flying out of a hit: thin bright streaks from the centre.
pub fn sparks(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let (x, y) = (u - 0.5, v - 0.5);
        let r = (x * x + y * y).sqrt() * 2.0;
        let a = y.atan2(x);
        let streak = ((a * 7.0).sin().abs().powf(40.0) + (a * 11.0 + 1.3).sin().abs().powf(60.0)).min(1.0);
        let g = (streak * (1.0 - r).max(0.0) + (1.0 - r * 3.0).max(0.0)).min(1.0);
        [g, g * 0.75, g * 0.4, 1.0]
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
        ("gfx/fv/sparks.tga", sparks(64)),
        ("gfx/fv/droplet.tga", droplet(32)),
        ("gfx/fv/view_oil.tga", view_oil(128)),
        ("gfx/fv/bubble.tga", bubble(32)),
        ("gfx/fv/balloon.tga", balloon(64)),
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
    s.push_str(
        "bloodMark\n{\n\tpolygonOffset\n\t{\n\t\tclampmap gfx/fv/mark_oil.tga\n\t\tblendFunc GL_SRC_ALPHA GL_ONE_MINUS_SRC_ALPHA\n\t\trgbGen identityLighting\n\t\talphaGen vertex\n\t}\n}\n\n",
    );
    s
}
