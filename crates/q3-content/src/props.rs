//! The reference room's props, built in code as glTF (`.glb`): a crate, a
//! barrel, a hanging lamp and the material spheres. Map units, Quake axes
//! (+Z up, the model facing +X), origin at the bottom centre (the lamp:
//! at its top, where it hangs).

use std::f32::consts::{PI, TAU};

use q3_gltf::{Image, Material as GltfMaterial, Primitive};

use crate::materials::Material;

/// A `.glb` and its name (`models/refroom/<name>.glb`).
#[derive(Debug, Clone)]
pub struct Prop {
    pub name: String,
    pub glb: Vec<u8>,
}

/// A mesh being built: one primitive.
#[derive(Default)]
struct Mesh(Primitive);

impl Mesh {
    fn new(material: usize) -> Mesh {
        Mesh(Primitive { material: Some(material), ..Default::default() })
    }

    fn vertex(&mut self, p: [f32; 3], n: [f32; 3], uv: [f32; 2]) -> u32 {
        self.0.positions.push(p);
        self.0.normals.push(n);
        self.0.uvs.push(uv);
        self.0.positions.len() as u32 - 1
    }

    /// A quad `a b c d` counter-clockwise seen from the front (glTF's).
    fn quad(&mut self, q: [[f32; 3]; 4], n: [f32; 3], uv: [[f32; 2]; 4]) {
        let i: Vec<u32> = (0..4).map(|k| self.vertex(q[k], n, uv[k])).collect();
        self.0.indices.extend_from_slice(&[i[0], i[1], i[2], i[0], i[2], i[3]]);
    }

    /// An axis-aligned box `lo..hi`, each face the whole texture times
    /// `tile`.
    fn cuboid(&mut self, lo: [f32; 3], hi: [f32; 3], tile: f32) {
        let [x0, y0, z0] = lo;
        let [x1, y1, z1] = hi;
        let t = tile;
        let uv = [[0.0, t], [t, t], [t, 0.0], [0.0, 0.0]];
        // corners counter-clockwise seen from outside, bottom-left first
        self.quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [1.0, 0.0, 0.0], uv);
        self.quad([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], [-1.0, 0.0, 0.0], uv);
        self.quad([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], [0.0, 1.0, 0.0], uv);
        self.quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0], uv);
        self.quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0], uv);
        self.quad([[x0, y1, z0], [x1, y1, z0], [x1, y0, z0], [x0, y0, z0]], [0.0, 0.0, -1.0], uv);
    }

    /// A surface of revolution about +Z through `profile` (radius,
    /// height) points from bottom to top, `seg` segments; `v` runs along
    /// the profile, `u` around (times `u_tile`). Normals from the profile.
    fn lathe(&mut self, profile: &[(f32, f32)], seg: usize, u_tile: f32) {
        let base = self.0.positions.len() as u32;
        let len: f32 = profile.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum();
        let mut along = 0.0;
        for (k, &(r, z)) in profile.iter().enumerate() {
            if k > 0 {
                let (pr, pz) = profile[k - 1];
                along += ((r - pr).powi(2) + (z - pz).powi(2)).sqrt();
            }
            // the profile's normal: its tangent turned outwards
            let (a, b) = (profile[k.saturating_sub(1)], profile[(k + 1).min(profile.len() - 1)]);
            let (tr, tz) = (b.0 - a.0, b.1 - a.1);
            let l = (tr * tr + tz * tz).sqrt().max(1e-6);
            let (nr, nz) = (tz / l, -tr / l);
            for s in 0..=seg {
                let a = s as f32 / seg as f32 * TAU;
                let (c, si) = (a.cos(), a.sin());
                self.vertex([r * c, r * si, z], [nr * c, nr * si, nz], [s as f32 / seg as f32 * u_tile, 1.0 - along / len]);
            }
        }
        let row = seg as u32 + 1;
        for k in 0..profile.len() as u32 - 1 {
            for s in 0..seg as u32 {
                let a = base + k * row + s;
                let (b, c, d) = (a + 1, a + row + 1, a + row);
                self.0.indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
    }

    /// A flat disc at height `z` facing up (`up`) or down, radius `r`.
    fn disc(&mut self, r: f32, z: f32, up: bool, seg: usize) {
        let n = [0.0, 0.0, if up { 1.0 } else { -1.0 }];
        let c = self.vertex([0.0, 0.0, z], n, [0.5, 0.5]);
        let first = self.0.positions.len() as u32;
        for s in 0..=seg {
            let a = s as f32 / seg as f32 * TAU;
            self.vertex([r * a.cos(), r * a.sin(), z], n, [0.5 + 0.5 * a.cos(), 0.5 - 0.5 * a.sin()]);
        }
        for s in 0..seg as u32 {
            let (a, b) = (first + s, first + s + 1);
            if up {
                self.0.indices.extend_from_slice(&[c, a, b]);
            } else {
                self.0.indices.extend_from_slice(&[c, b, a]);
            }
        }
    }
}

/// A textured glTF material from one of ours: its three maps as images
/// `3 i`, `3 i + 1`, `3 i + 2`.
fn textured(m: &Material, i: usize) -> (GltfMaterial, [Image; 3]) {
    let mat = GltfMaterial {
        name: m.name.into(),
        base_color_texture: Some(3 * i),
        normal_texture: Some(3 * i + 1),
        metallic_roughness_texture: Some(3 * i + 2),
        occlusion_texture: Some(3 * i + 2),
        metallic: 1.0,
        roughness: 1.0,
        ..Default::default()
    };
    let img = |name: &str, r: &crate::image::Rgba| Image { name: format!("{}_{name}", m.name), bytes: r.png(), mime_type: None };
    (mat, [img("albedo", &m.albedo), img("normal", &m.normal), img("orm", &m.orm)])
}

fn glb(name: &str, meshes: Vec<Mesh>, materials: &[&Material], plain: Vec<GltfMaterial>) -> Prop {
    let mut mats = Vec::new();
    let mut images = Vec::new();
    for (i, m) in materials.iter().enumerate() {
        let (g, imgs) = textured(m, i);
        mats.push(g);
        images.extend(imgs);
    }
    mats.extend(plain);
    let prims: Vec<Primitive> = meshes.into_iter().map(|m| m.0).collect();
    Prop { name: name.into(), glb: q3_gltf::write::glb(name, &prims, &mats, &images) }
}

/// A wooden crate, 48 units a side.
pub fn crate_box(wood: &Material) -> Prop {
    let mut m = Mesh::new(0);
    m.cuboid([-24.0, -24.0, 0.0], [24.0, 24.0, 48.0], 1.0);
    glb("crate", vec![m], &[wood], vec![])
}

/// A painted barrel, 44 units tall, with rolled rims.
pub fn barrel(paint: &Material) -> Prop {
    let mut m = Mesh::new(0);
    let r = 14.0;
    m.lathe(&[(r - 1.0, 0.0), (r, 1.5), (r + 0.6, 4.0), (r, 6.0), (r + 0.4, 22.0), (r, 38.0), (r + 0.6, 40.0), (r, 42.5), (r - 1.0, 44.0)], 32, 2.0);
    let mut lid = Mesh::new(0);
    lid.disc(r - 1.0, 43.0, true, 32);
    lid.disc(r - 1.0, 0.5, false, 32);
    glb("barrel", vec![m, lid], &[paint], vec![])
}

/// A hanging lamp: an enamelled shade over a glowing bulb (material
/// `glass`, drawn by its shader script), hung by its top at the origin.
pub fn lamp(enamel: &Material) -> Prop {
    let mut shade = Mesh::new(0);
    // the shade, outside (profile from the bottom up) and inside
    let outer = [(1.5, 0.0), (2.5, -4.0), (6.0, -10.0), (14.0, -18.0), (20.0, -24.0)];
    shade.lathe(&outer.iter().rev().copied().collect::<Vec<_>>(), 32, 1.0);
    // the profile from the top down: the faces and normals turn inwards
    let mut inner = Mesh::new(0);
    inner.lathe(&outer, 32, 1.0);
    let mut cord = Mesh::new(0);
    cord.lathe(&[(0.6, 0.0), (0.6, 64.0)], 8, 1.0);
    let mut bulb = Mesh::new(1);
    let prof: Vec<(f32, f32)> = (0..=8).map(|k| {
        let a = k as f32 / 8.0 * PI;
        (5.0 * a.sin(), -12.0 - 5.0 * a.cos())
    }).collect();
    bulb.lathe(&prof, 16, 1.0);
    let glass = GltfMaterial { name: "glass".into(), base_color: [1.0, 0.9, 0.7, 1.0], metallic: 0.0, roughness: 0.2, ..Default::default() };
    glb("lamp", vec![shade, inner, cord, bulb], &[enamel], vec![glass])
}

/// A material sphere, radius 16, sitting on its origin: `metallic` and
/// `roughness` as factors of a plain base colour (glTF's factors, no
/// textures).
pub fn sphere(name: &str, color: [f32; 3], metallic: f32, roughness: f32) -> Prop {
    let mut m = Mesh::new(0);
    let prof: Vec<(f32, f32)> = (0..=24).map(|k| {
        let a = k as f32 / 24.0 * PI;
        (16.0 * a.sin(), 16.0 - 16.0 * a.cos())
    }).collect();
    m.lathe(&prof, 48, 1.0);
    let mat = GltfMaterial { name: "surface".into(), base_color: [color[0], color[1], color[2], 1.0], metallic, roughness, ..Default::default() };
    glb(name, vec![m], &[], vec![mat])
}

/// The roughness of the five spheres of each row.
pub const SPHERE_ROUGHNESS: [f32; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];

/// Every prop: the crate, the barrel, the lamp, and the spheres
/// `sphere_d<i>` (red dielectric) and `sphere_m<i>` (gold metal).
pub fn all(wood: &Material, paint: &Material, enamel: &Material) -> Vec<Prop> {
    let mut v = vec![crate_box(wood), barrel(paint), lamp(enamel)];
    for (i, r) in SPHERE_ROUGHNESS.iter().enumerate() {
        v.push(sphere(&format!("sphere_d{i}"), [0.6, 0.06, 0.04], 0.0, *r));
        v.push(sphere(&format!("sphere_m{i}"), [1.0, 0.76, 0.33], 1.0, *r));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The props load back, sit on (or hang from) their origin, and their
    /// normals face out: away from the axis for the barrel.
    #[test]
    fn props_load_back() {
        let w = crate::materials::wood(16);
        let p = crate::materials::painted_metal(16);
        let e = crate::materials::enamel(16);
        for prop in all(&w, &p, &e) {
            let m = q3_gltf::load(&prop.glb, &mut |_| None, 1.0).unwrap();
            assert!(!m.primitives.is_empty(), "{}", prop.name);
            let zmin = m.primitives.iter().flat_map(|p| p.positions.iter().map(|v| v[2])).fold(f32::MAX, f32::min);
            if prop.name == "lamp" {
                assert!(zmin < -20.0);
            } else {
                assert!(zmin.abs() < 0.01, "{} {zmin}", prop.name);
            }
        }
        let b = q3_gltf::load(&barrel(&p).glb, &mut |_| None, 1.0).unwrap();
        let side = &b.primitives[0];
        for (v, n) in side.positions.iter().zip(&side.normals).step_by(7) {
            assert!(v[0] * n[0] + v[1] * n[1] > 0.0);
        }
        // a crate's triangles face out: the face normal agrees with the
        // vertex normal (counter-clockwise fronts)
        let c = q3_gltf::load(&crate_box(&w).glb, &mut |_| None, 1.0).unwrap();
        let c = &c.primitives[0];
        for t in c.indices.as_chunks::<3>().0 {
            let [a, b, d] = t.map(|i| c.positions[i as usize]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
            let f = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let n = c.normals[t[0] as usize];
            assert!(f[0] * n[0] + f[1] * n[1] + f[2] * n[2] > 0.0);
        }
    }
}
