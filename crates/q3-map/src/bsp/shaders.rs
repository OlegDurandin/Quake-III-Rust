//! Port of q3map/shaders.c: the shader scripts listed in
//! `scripts/shaderlist.txt` are parsed into the shaderInfo table
//! ([`Bsp::shaders`]); `ShaderInfoForShader` finds (or creates) an entry
//! and looks up its image for the size and average colour.
//!
//! Images come from the game directory only, as the C tool does off
//! Windows (no pak search). One deviation: the macOS C build cannot decode
//! JPEG (`LoadJPGBuff` is `_WIN32`-only), so a shader whose only image is a
//! `.jpg` gets width 0 there (and NaN colours, and is looked up again on
//! every reference); this port decodes the JPEG. Test game directories
//! carry TGA copies, so both agree on them. The pixels themselves are not
//! kept (the BSP stage only needs the size and the colours).

use super::fp::vector_normalize;
use super::{Bsp, ShaderInfo};
use crate::cmdlib::{Result, atof, atoi, default_extension, strip_extension};
use crate::imagelib::{DirSource, load_shader_image};
use crate::mathlib::{Q_PI, Vec3, color_normalize};
use crate::scriplib::Script;
use crate::bspfile::surfaceflags::*;
use crate::{bail, printf, qprintf};

/// 5% backsplash by default (`DEFAULT_BACKSPLASH_FRACTION`).
const DEFAULT_BACKSPLASH_FRACTION: f64 = 0.05;
/// `DEFAULT_BACKSPLASH_DISTANCE`.
const DEFAULT_BACKSPLASH_DISTANCE: i32 = 24;
/// `MAX_SURFACE_INFO`.
pub const MAX_SURFACE_INFO: usize = 4096;

/// Module state of shaders.c beyond the table itself.
#[derive(Debug, Clone, Default)]
pub struct ShaderState {}

/// `infoParm_t`: `(name, clearSolid, surfaceFlags, contents)`.
const INFO_PARMS: &[(&str, bool, i32, i32)] = &[
    // server relevant contents
    ("water", true, 0, CONTENTS_WATER),
    ("slime", true, 0, CONTENTS_SLIME), // mildly damaging
    ("lava", true, 0, CONTENTS_LAVA),   // very damaging
    ("playerclip", true, 0, CONTENTS_PLAYERCLIP),
    ("monsterclip", true, 0, CONTENTS_MONSTERCLIP),
    ("nodrop", true, 0, CONTENTS_NODROP), // don't drop items or leave bodies (death fog, lava, etc)
    ("nonsolid", true, SURF_NONSOLID, 0), // clears the solid flag
    // utility relevant attributes
    ("origin", true, 0, CONTENTS_ORIGIN),           // center of rotating brushes
    ("trans", false, 0, CONTENTS_TRANSLUCENT),      // don't eat contained surfaces
    ("detail", false, 0, CONTENTS_DETAIL),          // don't include in structural bsp
    ("structural", false, 0, CONTENTS_STRUCTURAL),  // force into structural bsp even if trnas
    ("areaportal", true, 0, CONTENTS_AREAPORTAL),   // divides areas
    ("clusterportal", true, 0, CONTENTS_CLUSTERPORTAL), // for bots
    ("donotenter", true, 0, CONTENTS_DONOTENTER),   // for bots
    ("botclip", true, 0, CONTENTS_BOTCLIP),         // for bots
    ("nobotclip", false, 0, CONTENTS_NOBOTCLIP),    // don't use for bot clipping
    ("fog", true, 0, CONTENTS_FOG),                 // carves surfaces entering
    ("sky", false, SURF_SKY, 0),                    // emit light from an environment map
    ("lightfilter", false, SURF_LIGHTFILTER, 0),    // filter light going through it
    ("alphashadow", false, SURF_ALPHASHADOW, 0),    // test light on a per-pixel basis
    ("hint", false, SURF_HINT, 0),                  // use as a primary splitter
    // server attributes
    ("slick", false, SURF_SLICK, 0),
    ("noimpact", false, SURF_NOIMPACT, 0), // don't make impact explosions or marks
    ("nomarks", false, SURF_NOMARKS, 0),   // don't make impact marks, but still explode
    ("ladder", false, SURF_LADDER, 0),
    ("nodamage", false, SURF_NODAMAGE, 0),
    ("metalsteps", false, SURF_METALSTEPS, 0),
    ("flesh", false, SURF_FLESH, 0),
    ("nosteps", false, SURF_NOSTEPS, 0),
    // drawsurf attributes
    ("nodraw", false, SURF_NODRAW, 0),         // don't generate a drawsurface (or a lightmap)
    ("pointlight", false, SURF_POINTLIGHT, 0), // sample lighting at vertexes
    ("nolightmap", false, SURF_NOLIGHTMAP, 0), // don't generate a lightmap
    ("nodlight", false, SURF_NODLIGHT, 0),     // don't ever add dynamic lights
    ("dust", false, SURF_DUST, 0),             // leave dust trail when walking on this surface
];

/// `Q_strncasecmp( a, b, n ) == 0` (the NUL ends the shorter string).
fn strncasecmp_eq(a: &str, b: &str, n: usize) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    for i in 0..n {
        let ca = a.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        let cb = b.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
    }
    true
}

/// `Q_stricmp( a, b ) == 0`.
fn stricmp_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Bsp {
    /// `LoadShaderImage`: size, `color` (normalized) and `averageColor` of
    /// the shader's image.
    fn load_shader_image(&mut self, si: usize) -> Result<()> {
        let gamedir = self.dirs.gamedir.clone();
        let (light, editor, name) = {
            let s = &self.shaders[si];
            (s.lightimage.clone(), s.editorimage.clone(), s.shader.clone())
        };
        let mut src = DirSource(std::path::Path::new(&gamedir));
        let found = load_shader_image(&mut src, &light, &editor, &name)?;
        let s = &mut self.shaders[si];
        let Some((_, img)) = found else {
            // couldn't load anything
            printf!("WARNING: Couldn't find image for shader {}\n", s.shader);
            s.color = Vec3([1.0, 1.0, 1.0]);
            s.width = 64;
            s.height = 64;
            return Ok(());
        };
        s.width = img.width as i32;
        s.height = img.height as i32;
        let count = img.width * img.height;
        let mut color = [0.0f32; 4];
        for px in img.pixels.as_chunks::<4>().0.iter().take(count) {
            for k in 0..4 {
                color[k] += f32::from(px[k]);
            }
        }
        let c3 = Vec3([color[0], color[1], color[2]]);
        s.color = color_normalize(c3).0;
        // VectorScale( color, 1.0/count, si->averageColor ): double scale
        let scale = 1.0f64 / count as f64;
        s.average_color = Vec3(std::array::from_fn(|i| (scale * f64::from(c3[i])) as f32));
        Ok(())
    }

    /// `AllocShaderInfo`: a new entry with the C defaults.
    fn alloc_shader_info(&mut self) -> Result<usize> {
        if self.shaders.len() == MAX_SURFACE_INFO {
            bail!("MAX_SURFACE_INFO");
        }
        self.shaders.push(ShaderInfo {
            contents: CONTENTS_SOLID,
            backsplash_fraction: DEFAULT_BACKSPLASH_FRACTION as f32,
            backsplash_distance: DEFAULT_BACKSPLASH_DISTANCE as f32,
            lightmap_sample_size: 0,
            vertex_scale: 1.0,
            ..Default::default()
        });
        Ok(self.shaders.len() - 1)
    }

    /// `ShaderInfoForShader`: index into `self.shaders`.
    pub fn shader_info_for_shader(&mut self, name: &str) -> Result<usize> {
        // strip off extension
        let shader = strip_extension(name).to_owned();
        // search for it
        if let Some(i) = self.shaders.iter().position(|s| stricmp_eq(&shader, &s.shader)) {
            if self.shaders[i].width == 0 {
                self.load_shader_image(i)?;
            }
            return Ok(i);
        }
        let si = self.alloc_shader_info()?;
        self.shaders[si].shader = shader;
        self.load_shader_image(si)?;
        Ok(si)
    }

    /// `ParseShaderFile`.
    fn parse_shader_file(&mut self, filename: &str) -> Result<()> {
        let mut script = Script::load_file(filename, None)?;
        self.parse_shader_script(&mut script)
    }

    /// The body of `ParseShaderFile` on an opened script.
    pub(crate) fn parse_shader_script(&mut self, script: &mut Script) -> Result<()> {
        loop {
            if !script.get_token(true)? {
                break;
            }
            let si = self.alloc_shader_info()?;
            self.shaders[si].shader = script.token().to_owned();
            script.match_token("{")?;
            loop {
                if !script.get_token(true)? {
                    break;
                }
                let token = script.token().to_owned();
                if token == "}" {
                    break;
                }
                let s = &mut self.shaders[si];

                // skip internal braced sections
                if token == "{" {
                    s.has_passes = true;
                    loop {
                        if !script.get_token(true)? {
                            break;
                        }
                        if script.token() == "}" {
                            break;
                        }
                    }
                    continue;
                }

                if stricmp_eq(&token, "surfaceparm") {
                    script.get_token(false)?;
                    let t = script.token();
                    match INFO_PARMS.iter().find(|p| stricmp_eq(t, p.0)) {
                        Some(&(_, clear_solid, flags, contents)) => {
                            s.surface_flags |= flags;
                            s.contents |= contents;
                            if clear_solid {
                                s.contents &= !CONTENTS_SOLID;
                            }
                        }
                        None => {
                            // we will silently ignore all tokens beginning with qer,
                            // which are QuakeEdRadient parameters
                            if !strncasecmp_eq(t, "qer", 3) {
                                printf!("Unknown surfaceparm: \"{}\"\n", t);
                            }
                        }
                    }
                    continue;
                }

                // qer_editorimage <image>
                if stricmp_eq(&token, "qer_editorimage") {
                    script.get_token(false)?;
                    s.editorimage = default_extension(script.token(), ".tga");
                    continue;
                }
                // q3map_lightimage <image>
                if stricmp_eq(&token, "q3map_lightimage") {
                    script.get_token(false)?;
                    s.lightimage = default_extension(script.token(), ".tga");
                    continue;
                }
                // q3map_surfacelight <value>
                if stricmp_eq(&token, "q3map_surfacelight") {
                    script.get_token(false)?;
                    s.value = atoi(script.token());
                    continue;
                }
                // q3map_lightsubdivide <value>
                if stricmp_eq(&token, "q3map_lightsubdivide") {
                    script.get_token(false)?;
                    s.light_subdivide = atoi(script.token()) as f32;
                    continue;
                }
                // q3map_lightmapsamplesize <value>
                if stricmp_eq(&token, "q3map_lightmapsamplesize") {
                    script.get_token(false)?;
                    s.lightmap_sample_size = atoi(script.token());
                    continue;
                }
                if stricmp_eq(&token, "q3map_tracelight") {
                    s.force_trace_light = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_vlight") {
                    s.force_vlight = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_patchshadows") {
                    s.patch_shadows = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_vertexshadows") {
                    s.vertex_shadows = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_novertexshadows") {
                    s.no_vertex_shadows = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_forcesunlight") {
                    s.force_sun_light = true;
                    continue;
                }
                // q3map_vertexscale
                if stricmp_eq(&token, "q3map_vertexscale") {
                    script.get_token(false)?;
                    s.vertex_scale = atof(script.token()) as f32;
                    continue;
                }
                if stricmp_eq(&token, "q3map_notjunc") {
                    s.notjunc = true;
                    continue;
                }
                if stricmp_eq(&token, "q3map_globaltexture") {
                    s.global_texture = true;
                    continue;
                }
                // q3map_backsplash <percent> <distance>
                if stricmp_eq(&token, "q3map_backsplash") {
                    script.get_token(false)?;
                    s.backsplash_fraction = (atof(script.token()) * 0.01) as f32;
                    script.get_token(false)?;
                    s.backsplash_distance = atof(script.token()) as f32;
                    continue;
                }
                // q3map_backshader <shader>
                if stricmp_eq(&token, "q3map_backshader") {
                    script.get_token(false)?;
                    s.back_shader = script.token().to_owned();
                    continue;
                }
                // q3map_flare <shader>
                if stricmp_eq(&token, "q3map_flare") {
                    script.get_token(false)?;
                    s.flare_shader = script.token().to_owned();
                    continue;
                }
                // light <value>
                // old style flare specification
                if stricmp_eq(&token, "light") {
                    script.get_token(false)?;
                    s.flare_shader = "flareshader".into();
                    continue;
                }
                // q3map_sun <red> <green> <blue> <intensity> <degrees> <elivation>
                // color will be normalized, so it doesn't matter what range you use
                // intensity falls off with angle but not distance 100 is a fairly bright sun
                // degree of 0 = from the east, 90 = north, etc.  altitude of 0 = sunrise/set, 90 = noon
                if stricmp_eq(&token, "q3map_sun") {
                    let mut sun = Vec3::ZERO;
                    for i in 0..3 {
                        script.get_token(false)?;
                        sun[i] = atof(script.token()) as f32;
                    }
                    let (sun, _) = vector_normalize(sun);
                    script.get_token(false)?;
                    let a = atof(script.token()) as f32;
                    let sun = Vec3([a * sun[0], a * sun[1], a * sun[2]]);
                    script.get_token(false)?;
                    let a = atof(script.token()) as f32;
                    let a = (f64::from(a / 180.0) * Q_PI) as f32;
                    script.get_token(false)?;
                    let b = atof(script.token()) as f32;
                    let b = (f64::from(b / 180.0) * Q_PI) as f32;
                    let (a, b) = (f64::from(a), f64::from(b));
                    let s = &mut self.shaders[si];
                    s.sun_light = sun;
                    s.sun_direction = Vec3([
                        (a.cos() * b.cos()) as f32,
                        (a.sin() * b.cos()) as f32,
                        b.sin() as f32,
                    ]);
                    s.surface_flags |= SURF_SKY;
                    continue;
                }
                // tesssize is used to force liquid surfaces to subdivide
                if stricmp_eq(&token, "tesssize") {
                    script.get_token(false)?;
                    s.subdivisions = atof(script.token()) as f32;
                    continue;
                }
                // cull none will set twoSided
                if stricmp_eq(&token, "cull") {
                    script.get_token(false)?;
                    if stricmp_eq(script.token(), "none") {
                        s.two_sided = true;
                    }
                    continue;
                }
                // deformVertexes autosprite[2]
                // we catch this so autosprited surfaces become point
                // lights instead of area lights
                if stricmp_eq(&token, "deformVertexes") {
                    script.get_token(false)?;
                    if strncasecmp_eq(script.token(), "autosprite", 10) {
                        s.autosprite = true;
                        s.contents = CONTENTS_DETAIL;
                    }
                    continue;
                }
                // ignore all other tokens on the line
                while script.token_available()? {
                    script.get_token(false)?;
                }
            }
        }
        Ok(())
    }

    /// `LoadShaderInfo`.
    pub fn load_shader_info(&mut self) -> Result<()> {
        let gamedir = self.dirs.gamedir.clone();
        let mut list = Script::load_file(&format!("{gamedir}scripts/shaderlist.txt"), None)?;
        let mut files = Vec::new();
        while list.get_token(true)? {
            files.push(list.token().to_owned());
        }
        for f in &files {
            self.parse_shader_file(&format!("{gamedir}scripts/{f}.shader"))?;
        }
        qprintf!("{:5} shaderInfo\n", self.shaders.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdlib::GameDirs;

    #[test]
    fn parse_script() {
        let mut bsp = Bsp::new(Default::default(), GameDirs::from_gamedir("/nonexistent"));
        let text = b"textures/test/water\n{\n\tqer_editorimage textures/x/y\n\tsurfaceparm water\n\tsurfaceparm trans\n\
            \tsurfaceparm qer_foo\n\ttesssize 128\n\tcull none\n\tq3map_backsplash 10 32\n\t{\n\t\tmap $lightmap\n\t}\n}\n\
            textures/test/sprite\n{\n\tdeformVertexes autosprite2\n\tq3map_flare flareShader\n\tlight 1\n\tunknownkey a b c\n}\n";
        let mut script = Script::from_memory(text.to_vec());
        bsp.parse_shader_script(&mut script).unwrap();
        assert_eq!(bsp.shaders.len(), 2);
        let w = &bsp.shaders[0];
        assert_eq!(w.shader, "textures/test/water");
        assert_eq!(w.contents, CONTENTS_WATER | CONTENTS_TRANSLUCENT);
        assert_eq!(w.subdivisions, 128.0);
        assert!(w.two_sided && w.has_passes);
        assert_eq!(w.editorimage, "textures/x/y.tga");
        assert_eq!(w.backsplash_fraction, (10.0f64 * 0.01) as f32);
        assert_eq!(w.backsplash_distance, 32.0);
        let s = &bsp.shaders[1];
        assert!(s.autosprite);
        assert_eq!(s.contents, CONTENTS_DETAIL);
        assert_eq!(s.flare_shader, "flareshader");
        assert_eq!(s.backsplash_distance, 24.0);
        // lookups are case-insensitive and strip the extension
        bsp.shaders[1].width = 8;
        assert_eq!(bsp.shader_info_for_shader("TEXTURES/test/Sprite.tga").unwrap(), 1);
    }
}
