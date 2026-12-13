//! Our extension: the images a map's shaders name, read and decoded on
//! every core before `R_LoadSurfaces` asks for them one at a time.
//!
//! `RE_LoadWorldMap` reads the BSP's shader lump; for each shader the
//! scripts define, the `map`, `clampMap` and `animMap` images and the
//! `skyParms` box are collected, and for the others the image of the same
//! name (`R_FindShader`'s implicit shader). The files are read here, in
//! order, as [`TrRenderer::r_load_image`] would read them (a .tga falls
//! back to the .jpg), and decoded on worker threads into
//! `image_mod.prefetched`. `R_LoadImage` takes an image from there instead
//! of reading it again; an image that isn't there, or failed to decode, is
//! loaded as before, so what the map gets doesn't change. Whatever the map
//! didn't use is dropped once it is loaded. With a backend renderer the
//! threads also make the `Upload32` plan (resampling, picmip, mipmaps) a
//! mipmapped, picmipped image gets, which `R_CreateImage` then takes.
//!
//! With high-resolution textures nearly all of a map's load time is the
//! JPEG and TGA decoding, which this spreads over the cores.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use q3_common::common::Common;
use q3_shared::MAX_QPATH;
use q3_shared::parse::Parser;
use q3_shared::strings::{default_extension, eq_nocase, strip_extension, truncate};

use crate::TrRenderer;
use crate::tr_image::RawImage;

/// `LUMP_SHADERS` and the size of a `dshader_t`.
const LUMP_SHADERS: usize = 1;
const DSHADER_SIZE: usize = 72;

/// The shader names in the shader lump of `bsp` (none if it is malformed;
/// `R_LoadWorldMap` reports that).
fn bsp_shader_names(bsp: &[u8]) -> Vec<String> {
    let int = |o: usize| bsp.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(ofs), Some(len)) = (int(8 + LUMP_SHADERS * 8), int(12 + LUMP_SHADERS * 8)) else {
        return Vec::new();
    };
    let (ofs, len) = (ofs.max(0) as usize, len.max(0) as usize);
    let Some(lump) = bsp.get(ofs..ofs.saturating_add(len)) else {
        return Vec::new();
    };
    lump.chunks_exact(DSHADER_SIZE)
        .map(|d| {
            let name = &d[..64];
            let end = name.iter().position(|&b| b == 0).unwrap_or(64);
            String::from_utf8_lossy(&name[..end]).into_owned()
        })
        .collect()
}

impl TrRenderer {
    /// The image files shader `name` will ask `R_FindImageFile` for, as
    /// `ParseStage`, `ParseSkyParms` and `R_FindShader` name them.
    fn shader_image_names(&self, name: &str, out: &mut Vec<String>) {
        let stripped = truncate(strip_extension(name), MAX_QPATH - 1).to_owned();
        let Some(off) = self.find_shader_in_shader_text(&stripped) else {
            out.push(default_extension(truncate(name, MAX_QPATH - 1), ".tga"));
            return;
        };
        let text = &self.shader_mod.shader_text;
        let mut p = Parser::new("", &text[off..]);
        let mut depth = 0;
        loop {
            let token = p.parse_ext(true);
            if token.is_empty() {
                break;
            }
            if token.starts_with('{') {
                depth += 1;
            } else if token.starts_with('}') {
                depth -= 1;
                if depth <= 0 {
                    break;
                }
            } else if eq_nocase(token, "map") || eq_nocase(token, "clampmap") {
                let image = p.parse_ext(false);
                if !image.is_empty() && !image.starts_with('$') {
                    out.push(image.to_owned());
                }
            } else if eq_nocase(token, "animmap") {
                p.parse_ext(false);
                loop {
                    let image = p.parse_ext(false);
                    if image.is_empty() {
                        break;
                    }
                    out.push(image.to_owned());
                }
            } else if eq_nocase(token, "skyparms") {
                let box_name = p.parse_ext(false);
                if !box_name.is_empty() && box_name != "-" {
                    for suf in ["rt", "bk", "lf", "ft", "up", "dn"] {
                        out.push(truncate(&format!("{box_name}_{suf}.tga"), MAX_QPATH - 1).to_owned());
                    }
                }
            }
        }
    }

    /// Reads and decodes the images of the shaders of `bsp` into
    /// `image_mod.prefetched` (see the module).
    pub fn prefetch_world_images(&mut self, com: &mut Common, bsp: &[u8]) {
        let mut names = Vec::new();
        for shader in bsp_shader_names(bsp) {
            self.shader_image_names(&shader, &mut names);
        }
        // the files, read as R_LoadImage reads them
        let mut seen = std::collections::HashSet::new();
        let mut jobs: Vec<(String, String, Vec<u8>)> = Vec::new();
        for name in names {
            if !seen.insert(name.clone()) || self.r_find_loaded_image(&name).is_some() {
                continue;
            }
            let len = name.len();
            if len < 5 || !name.is_char_boundary(len - 4) {
                continue;
            }
            let ext = &name[len - 4..];
            let file = if eq_nocase(ext, ".tga") {
                com.fs.read_file(&name).map(|b| (name.clone(), b)).or_else(|| {
                    let alt = format!("{}jpg", &name[..len - 3]);
                    com.fs.read_file(&alt).map(|b| (alt, b))
                })
            } else if eq_nocase(ext, ".jpg") {
                com.fs.read_file(&name).map(|b| (name.clone(), b))
            } else {
                None
            };
            if let Some((file, buf)) = file {
                jobs.push((name, file, buf));
            }
        }
        // the biggest first, so the threads finish together
        jobs.sort_by_key(|j| std::cmp::Reverse(j.2.len()));
        let next = AtomicUsize::new(0);
        let done = Mutex::new(HashMap::with_capacity(jobs.len()));
        let plans = Mutex::new(HashMap::with_capacity(jobs.len()));
        // the plan R_CreateImage makes for a mipmapped, picmipped image
        // (most world textures); others are planned as before
        let plan_args = self.has_backend.then(|| (self.upload_params(), self.image_mod.gamma_table, self.image_mod.intensity_table));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(jobs.len()).max(1);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    loop {
                        let Some((name, file, buf)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                            break;
                        };
                        let image = if file.to_ascii_lowercase().ends_with(".jpg") {
                            crate::tr_image_jpg::load_jpg(file, buf)
                        } else {
                            crate::tr_image_tga::load_tga(file, buf)
                        };
                        // a failure is left to R_LoadImage, which reports it
                        if let Ok(image) = image {
                            if let Some((params, gamma, intensity)) = &plan_args
                                && let Ok(plan) = crate::tr_image::prepare_upload32(
                                    &image.data, image.width, image.height, true, true, false, params, gamma, intensity,
                                )
                            {
                                plans.lock().unwrap().insert(name.clone(), plan);
                            }
                            done.lock().unwrap().insert(name.clone(), image);
                        }
                    }
                });
            }
        });
        self.image_mod.prefetched = done.into_inner().unwrap();
        self.image_mod.prefetched_plans = plans.into_inner().unwrap();
    }

    /// The prefetched image `name`, taken out of the cache.
    pub(crate) fn take_prefetched_image(&mut self, name: &str) -> Option<RawImage> {
        if self.image_mod.prefetched.is_empty() {
            return None;
        }
        self.image_mod.prefetched.remove(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_names_from_the_lump() {
        let mut bsp = vec![0u8; 8 + 17 * 8];
        let ofs = bsp.len() as i32;
        let mut rec = vec![0u8; DSHADER_SIZE * 2];
        rec[..14].copy_from_slice(b"textures/a/one");
        rec[DSHADER_SIZE..DSHADER_SIZE + 3].copy_from_slice(b"sky");
        bsp[8 + 8..8 + 12].copy_from_slice(&ofs.to_le_bytes());
        bsp[8 + 12..8 + 16].copy_from_slice(&(rec.len() as i32).to_le_bytes());
        bsp.extend_from_slice(&rec);
        assert_eq!(bsp_shader_names(&bsp), vec!["textures/a/one".to_owned(), "sky".to_owned()]);
        assert!(bsp_shader_names(&bsp[..20]).is_empty());
    }
}
