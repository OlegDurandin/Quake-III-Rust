//! RGBA images: the files the content is written as, and normal maps from
//! height fields.

/// An RGBA8 image, rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// A colour channel 0..1 as a byte.
pub fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Rgba {
    /// An image of `f(u, v)` for every texel centre (`u`, `v` in 0..1),
    /// colours 0..1.
    pub fn from_fn(width: usize, height: usize, f: impl Fn(f32, f32) -> [f32; 4]) -> Rgba {
        let mut data = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let c = f((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
                data.extend(c.map(byte));
            }
        }
        Rgba { width, height, data }
    }

    /// An uncompressed 32-bit TGA, rows bottom to top (retail's loader,
    /// as the renderer's, ignores the top-down flag).
    pub fn tga(&self) -> Vec<u8> {
        let mut out = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        out.extend_from_slice(&(self.width as u16).to_le_bytes());
        out.extend_from_slice(&(self.height as u16).to_le_bytes());
        out.extend_from_slice(&[32, 8]);
        for row in self.data.chunks_exact(self.width * 4).rev() {
            for p in row.as_chunks::<4>().0 {
                out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
        }
        out
    }

    /// A PNG.
    pub fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.set_compression(png::Compression::High);
            let mut w = e.write_header().expect("png header");
            w.write_image_data(&self.data).expect("png data");
        }
        out
    }
}

/// A tangent-space normal map in glTF's convention (x right in red, y up
/// the image in green, z out in blue) of height field `h(u, v)` (0..1 a
/// period, the field repeating), `depth` texels of height per unit.
pub fn normal_map(width: usize, height: usize, depth: f32, h: impl Fn(f32, f32) -> f32) -> Rgba {
    let (w, hh) = (width as f32, height as f32);
    let mut field = vec![0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            field[y * width + x] = h((x as f32 + 0.5) / w, (y as f32 + 0.5) / hh);
        }
    }
    let at = |x: isize, y: isize| field[y.rem_euclid(height as isize) as usize * width + x.rem_euclid(width as isize) as usize];
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height as isize {
        for x in 0..width as isize {
            // the slope per texel along +s (right) and +t (down)
            let ds = (at(x + 1, y) - at(x - 1, y)) * 0.5 * depth;
            let dt = (at(x, y + 1) - at(x, y - 1)) * 0.5 * depth;
            // the normal leans against the slope: (-ds, -dt, 1) in (s, t, n);
            // glTF's green is up the image, against +t
            let n = [-ds, dt, 1.0];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            data.extend([n[0] / l, n[1] / l, n[2] / l].map(|c| byte(c * 0.5 + 0.5)));
            data.push(255);
        }
    }
    Rgba { width, height, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_lean_against_the_slope() {
        // rising to the right: the normal leans left (red below the middle)
        let m = normal_map(8, 8, 8.0, |u, _| (u * std::f32::consts::TAU).sin() * 0.1);
        let i = (4 * 8 + 0) * 4;
        assert!(m.data[i] < 128 && (m.data[i + 1] as i32 - 128).abs() <= 1);
        // rising down the image: the normal leans up it (green above)
        let m = normal_map(8, 8, 8.0, |_, v| (v * std::f32::consts::TAU).sin() * 0.1);
        let i = 0;
        assert!(m.data[i + 1] > 128 && (m.data[i] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn tga_header() {
        let t = Rgba::from_fn(2, 1, |u, _| [u, 0.0, 0.0, 1.0]).tga();
        assert_eq!(&t[12..18], &[2, 0, 1, 0, 32, 8]);
        assert_eq!(t.len(), 18 + 8);
        // two rows: the bottom one first
        let t = Rgba::from_fn(1, 2, |_, v| [v, 0.0, 0.0, 1.0]).tga();
        assert!(t[18 + 2] > t[22 + 2]);
    }
}
