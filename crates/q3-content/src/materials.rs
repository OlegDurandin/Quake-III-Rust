//! The PBR materials of the reference room, made from noise: each one an
//! albedo, a normal map (glTF's convention) and an occlusion-roughness-
//! metallic map, the renderer's `<name>`, `<name>_n` and `<name>_orm`.
//! Original: designed here, no source images.

use std::f32::consts::TAU;

use crate::image::{Rgba, normal_map};
use crate::noise::{fbm, value};

/// A material's three maps.
#[derive(Debug, Clone)]
pub struct Material {
    /// The texture's name below `textures/refroom/` (world) or the
    /// model's material name (props).
    pub name: &'static str,
    pub albedo: Rgba,
    pub normal: Rgba,
    pub orm: Rgba,
}

/// An ORM texel: occlusion 1, `roughness`, `metallic`.
fn orm(roughness: f32, metallic: f32) -> [f32; 4] {
    [1.0, roughness, metallic, 1.0]
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn rgb(c: [f32; 3]) -> [f32; 4] {
    [c[0], c[1], c[2], 1.0]
}

/// Grey concrete: blotches, fine grain and pits; rough.
pub fn concrete(size: usize) -> Material {
    let height = |u: f32, v: f32| {
        let pits = (value(u, v, 64, 11) - 0.82).max(0.0) * 3.0;
        fbm(u, v, 16, 4, 12) * 0.6 - pits
    };
    Material {
        name: "concrete",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let blotch = fbm(u, v, 4, 4, 13);
            let grain = value(u, v, 128, 14);
            let g = 0.34 + 0.16 * blotch + 0.06 * grain - 0.12 * (value(u, v, 64, 11) - 0.82).max(0.0) * 5.0;
            rgb([g * 1.02, g, g * 0.96])
        }),
        normal: normal_map(size, size, 3.0, height),
        orm: Rgba::from_fn(size, size, |u, v| orm(0.78 + 0.15 * fbm(u, v, 8, 3, 15), 0.0)),
    }
}

/// Warm plaster: faint clouds and a trowelled relief; matt.
pub fn plaster(size: usize) -> Material {
    Material {
        name: "plaster",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let c = fbm(u, v, 3, 5, 21);
            rgb(mix3([0.70, 0.66, 0.60], [0.80, 0.76, 0.69], c))
        }),
        normal: normal_map(size, size, 2.0, |u, v| fbm(u * 1.0, v, 6, 4, 22) * 0.5),
        orm: Rgba::from_fn(size, size, |_, _| orm(0.9, 0.0)),
    }
}

/// Glazed ceramic tiles, 4 x 4 a texture, with recessed grout: the tiles
/// glossy, the grout rough. Shows the highlights and the reflections.
pub fn tiles(size: usize) -> Material {
    const N: f32 = 4.0;
    const GROUT: f32 = 0.025;
    // distance from the nearest grout line, in tiles
    let edge = |u: f32, v: f32| {
        let (fu, fv) = ((u * N).fract(), (v * N).fract());
        fu.min(1.0 - fu).min(fv).min(1.0 - fv)
    };
    let tile = |u: f32, v: f32| ((u * N) as i32, (v * N) as i32);
    Material {
        name: "tiles",
        albedo: Rgba::from_fn(size, size, |u, v| {
            if edge(u, v) < GROUT {
                return rgb([0.22, 0.21, 0.2]);
            }
            let (i, j) = tile(u, v);
            let tint = crate::noise::lattice(i, j, 31) * 0.06;
            let base = if (i + j) % 2 == 0 { [0.62, 0.60, 0.55] } else { [0.16, 0.30, 0.34] };
            rgb(mix3(base, [0.9, 0.88, 0.82], tint + 0.03 * fbm(u, v, 16, 2, 32)))
        }),
        normal: normal_map(size, size, 6.0, |u, v| {
            let e = edge(u, v);
            // a rounded bevel into the grout
            ((e - GROUT) / 0.03).clamp(0.0, 1.0).powf(0.5) * 0.15
        }),
        orm: Rgba::from_fn(size, size, |u, v| if edge(u, v) < GROUT { orm(0.85, 0.0) } else { orm(0.16 + 0.06 * fbm(u, v, 8, 2, 33), 0.0) }),
    }
}

/// Brushed steel panels with seams and rivets: metal.
pub fn metal_panel(size: usize) -> Material {
    const PANELS: f32 = 2.0;
    let seam = |u: f32, v: f32| {
        let (fu, fv) = ((u * PANELS).fract(), (v * PANELS).fract());
        fu.min(1.0 - fu).min(fv).min(1.0 - fv)
    };
    // rivets along each panel's edges
    let rivet = |u: f32, v: f32| {
        let (fu, fv) = ((u * PANELS).fract(), (v * PANELS).fract());
        let ru = (fu * 8.0).fract() - 0.5;
        let near = |f: f32| (f - 0.04).abs().min((f - 0.96).abs());
        let mut r: f32 = 0.0;
        for (a, b) in [(near(fv), ru), (near(fu), (fv * 8.0).fract() - 0.5)] {
            let d = (a * a * 64.0 + b * b / 16.0 * 64.0 / 4.0).sqrt();
            r = r.max((1.0 - d * 9.0).max(0.0));
        }
        r
    };
    let brushed = |u: f32, v: f32| value(u * 0.5, v, 512, 41) * 0.6 + value(u, v, 64, 42) * 0.4;
    Material {
        name: "metal_panel",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let s = seam(u, v);
            let g = if s < 0.006 { 0.25 } else { 0.56 + 0.08 * brushed(u, v) };
            rgb([g * 0.98, g, g * 1.03])
        }),
        normal: normal_map(size, size, 4.0, |u, v| {
            let s = seam(u, v);
            (s / 0.012).min(1.0) * 0.1 + rivet(u, v) * 0.12 + brushed(u, v) * 0.01
        }),
        orm: Rgba::from_fn(size, size, |u, v| {
            if seam(u, v) < 0.006 { orm(0.7, 0.0) } else { orm(0.3 + 0.12 * brushed(u, v), 1.0) }
        }),
    }
}

/// Wooden planks (the crates): grain, knots and dark gaps.
pub fn wood(size: usize) -> Material {
    const PLANKS: f32 = 4.0;
    let gap = |v: f32| {
        let f = (v * PLANKS).fract();
        f.min(1.0 - f)
    };
    let grain = |u: f32, v: f32| {
        let p = (v * PLANKS).floor();
        let w = v * 40.0 + fbm(u, v, 4, 3, 51 + p as u32) * 6.0;
        0.5 + 0.5 * (w * TAU).sin()
    };
    Material {
        name: "wood",
        albedo: Rgba::from_fn(size, size, |u, v| {
            if gap(v) < 0.012 {
                return rgb([0.08, 0.05, 0.03]);
            }
            let p = (v * PLANKS).floor() as i32;
            let tone = crate::noise::lattice(p, 0, 52) * 0.12;
            let g = grain(u, v);
            rgb(mix3([0.40 + tone, 0.25 + tone * 0.6, 0.13], [0.55 + tone, 0.37 + tone * 0.6, 0.2], g))
        }),
        normal: normal_map(size, size, 4.0, |u, v| (gap(v) / 0.02).min(1.0) * 0.12 + grain(u, v) * 0.008),
        orm: Rgba::from_fn(size, size, |u, v| orm(0.58 + 0.1 * grain(u, v), 0.0)),
    }
}

/// Painted metal (the barrels): red paint worn through to the steel in
/// scratches, with raised ribs.
pub fn painted_metal(size: usize) -> Material {
    let worn = |u: f32, v: f32| {
        let scratch = (value(u * 0.25, v, 256, 61) - 0.9).max(0.0) * 10.0;
        let chip = (fbm(u, v, 8, 4, 62) - 0.66).max(0.0) * 6.0;
        (scratch + chip).min(1.0)
    };
    let rib = |v: f32| {
        let d = ((v - 0.25).abs()).min((v - 0.75).abs());
        (1.0 - d / 0.03).max(0.0)
    };
    Material {
        name: "painted_metal",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let paint = mix3([0.45, 0.07, 0.05], [0.55, 0.1, 0.07], fbm(u, v, 4, 3, 63));
            rgb(mix3(paint, [0.55, 0.55, 0.56], worn(u, v)))
        }),
        normal: normal_map(size, size, 4.0, |u, v| rib(v) * 0.2 - worn(u, v) * 0.03),
        orm: Rgba::from_fn(size, size, |u, v| {
            let w = worn(u, v);
            orm(0.45 - 0.1 * w, if w > 0.5 { 1.0 } else { 0.0 })
        }),
    }
}

/// Dark enamelled metal (the lamp shades).
pub fn enamel(size: usize) -> Material {
    Material {
        name: "enamel",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let g = 0.08 + 0.03 * fbm(u, v, 8, 2, 71);
            rgb([g, g * 1.05, g * 1.1])
        }),
        normal: normal_map(size, size, 1.0, |u, v| fbm(u, v, 16, 2, 72) * 0.02),
        orm: Rgba::from_fn(size, size, |_, _| orm(0.28, 0.0)),
    }
}

/// The world's materials (`textures/refroom/<name>`).
pub fn world(size: usize) -> Vec<Material> {
    vec![concrete(size), plaster(size), tiles(size), metal_panel(size), wood(size), painted_metal(size)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every map is the full size, and the metallic channel is 0 or 1
    /// where the material says.
    #[test]
    fn maps_are_complete() {
        for m in world(32).into_iter().chain([enamel(32)]) {
            for img in [&m.albedo, &m.normal, &m.orm] {
                assert_eq!(img.data.len(), 32 * 32 * 4, "{}", m.name);
            }
            assert!(m.orm.data.as_chunks::<4>().0.iter().all(|p| p[2] == 0 || p[2] == 255), "{}", m.name);
        }
        assert!(metal_panel(32).orm.data.as_chunks::<4>().0.iter().any(|p| p[2] == 255));
        assert!(tiles(32).orm.data.as_chunks::<4>().0.iter().all(|p| p[2] == 0));
    }
}
