//! Shader scripts: parsing, lookup, sorting, remapping. Port of
//! `tr_shader.c`. Group A.
//!
//! The C statics `shader`, `stages` and `texMods` (the shader being
//! parsed) are the local [`Work`] value threaded through the parser.
//! `ScanAndLoadShaderFiles` follows ioq3: each file's brace structure is
//! checked and a broken file is skipped instead of corrupting the others.
//!
//! Without a GL context (tests, tools) shaders still parse: images are
//! recorded without being uploaded (see [`TrRenderer::r_create_image`])
//! and sky texture coordinates aren't computed.

use std::rc::Rc;

use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::parse::{Parser, compress};
use q3_shared::strings::{default_extension, eq_nocase, eq_nocase_n, strip_extension, truncate};
use q3_shared::surfaceflags::*;
use q3_shared::{MAX_QPATH, com_dprintf, com_printf};

use crate::qgl::{GL_ADD, GL_CLAMP, GL_DECAL, GL_MODULATE, GL_REPEAT};
use crate::*;

/// `FILE_HASH_SIZE` of tr_shader.c.
pub const SHADER_FILE_HASH_SIZE: usize = 1024;
/// `MAX_SHADERTEXT_HASH`.
pub const MAX_SHADERTEXT_HASH: usize = 2048;
/// `MAX_SHADER_FILES`.
const MAX_SHADER_FILES: usize = 4096;

/// `GLHW_PERMEDIA2` (`glHardwareType_t`): no src*dst blending.
const GLHW_PERMEDIA2: i32 = 4;
/// `GLDRV_VOODOO` (`glDriverType_t`).
const GLDRV_VOODOO: i32 = 2;

/// The statics of tr_shader.c (the shader being parsed, its stages and
/// texmods are locals of the parser in Rust).
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderModState {
    /// `hashTable`: shader indexes per name hash (C chains through
    /// `shader_t.next`, newest first: here newest last).
    pub hash_table: Vec<Vec<ShaderIndex>>,
    /// `s_shaderText`: all scripts/*.shader files concatenated (in reverse
    /// listing order) and compressed. Shared so the parser can read it
    /// while the renderer is borrowed mutably.
    pub shader_text: Rc<str>,
    /// `shaderTextHashTable`: byte offsets into `shader_text` of the
    /// shader names, per name hash ([`MAX_SHADERTEXT_HASH`] chains, in text
    /// order).
    pub text_hash: Vec<Vec<usize>>,
}

impl Default for ShaderModState {
    fn default() -> Self {
        ShaderModState {
            hash_table: vec![Vec::new(); SHADER_FILE_HASH_SIZE],
            shader_text: Rc::from(""),
            text_hash: vec![Vec::new(); MAX_SHADERTEXT_HASH],
        }
    }
}

/// The shader being built: the C statics `shader` and `stages[]`
/// (`stages[i].bundle[0].texMods` is the Vec in the bundle).
#[derive(Debug, Clone)]
struct Work {
    sh: Shader,
    stages: [ShaderStage; MAX_SHADER_STAGES],
}

impl Work {
    /// The `Com_Memset`s + name and lightmap index of `R_FindShader`
    /// (`InitShader` in ioq3), with the "need" flags set.
    fn new(name: &str, lightmap_index: i32) -> Work {
        Work {
            sh: Shader {
                name: name.to_owned(),
                lightmap_index,
                needs_normal: true,
                needs_st1: true,
                needs_st2: true,
                needs_color: true,
                ..Default::default()
            },
            stages: std::array::from_fn(|_| ShaderStage::default()),
        }
    }
}

/// `generateHashValue` of tr_shader.c: case-insensitive, stops at the
/// extension, `\` counts as `/`, folded to `size` (a power of two).
pub fn generate_hash_value(fname: &str, size: usize) -> usize {
    let mut hash: i64 = 0;
    for (i, b) in fname.bytes().enumerate() {
        let mut letter = b.to_ascii_lowercase();
        if letter == b'.' {
            break;
        }
        if letter == b'\\' {
            letter = b'/';
        }
        // C `char` is signed
        hash = hash.wrapping_add((letter as i8 as i64) * (i as i64 + 119));
    }
    hash = hash ^ (hash >> 10) ^ (hash >> 20);
    (hash & (size as i64 - 1)) as usize
}

/// C `atof` in double precision (for expressions C computes in double).
fn atof64(s: &str) -> f64 {
    let s = s.trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    let mut digits = false;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
        digits = true;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
            digits = true;
        }
    }
    if !digits {
        return 0.0;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        let start = e;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
        }
        if e > start {
            end = e;
        }
    }
    s[..end].parse().unwrap_or(0.0)
}

/// `atof` stored into a `float`.
fn atof(s: &str) -> f32 {
    atof64(s) as f32
}

/// `ioq3 SkipBracedSection(program, depth)`: skips to the brace closing
/// `depth` open ones; false if the text ends first.
fn skip_braced_section(p: &mut Parser<'_>, mut depth: i32) -> bool {
    loop {
        let token = p.parse_ext(true);
        if token == "{" {
            depth += 1;
        } else if token == "}" {
            depth -= 1;
        }
        if depth == 0 || p.at_end() {
            break;
        }
    }
    depth == 0
}

/// `ParseVector`: `( a b c )` into `v`.
fn parse_vector(p: &mut Parser<'_>, v: &mut [f32], shader: &str) -> bool {
    // FIXME (as in C): spaces are required after the parens
    if p.parse_ext(false) != "(" {
        com_printf!("WARNING: missing parenthesis in shader '{shader}'\n");
        return false;
    }
    for x in v.iter_mut() {
        let token = p.parse_ext(false);
        if token.is_empty() {
            com_printf!("WARNING: missing vector element in shader '{shader}'\n");
            return false;
        }
        *x = atof(token);
    }
    if p.parse_ext(false) != ")" {
        com_printf!("WARNING: missing parenthesis in shader '{shader}'\n");
        return false;
    }
    true
}

/// `NameToAFunc`.
fn name_to_afunc(funcname: &str, shader: &str) -> u32 {
    if eq_nocase(funcname, "GT0") {
        GLS_ATEST_GT_0
    } else if eq_nocase(funcname, "LT128") {
        GLS_ATEST_LT_80
    } else if eq_nocase(funcname, "GE128") {
        GLS_ATEST_GE_80
    } else {
        com_printf!("WARNING: invalid alphaFunc name '{funcname}' in shader '{shader}'\n");
        0
    }
}

/// `NameToSrcBlendMode`.
fn name_to_src_blend_mode(name: &str, shader: &str) -> u32 {
    const MODES: [(&str, u32); 9] = [
        ("GL_ONE", GLS_SRCBLEND_ONE),
        ("GL_ZERO", GLS_SRCBLEND_ZERO),
        ("GL_DST_COLOR", GLS_SRCBLEND_DST_COLOR),
        ("GL_ONE_MINUS_DST_COLOR", GLS_SRCBLEND_ONE_MINUS_DST_COLOR),
        ("GL_SRC_ALPHA", GLS_SRCBLEND_SRC_ALPHA),
        ("GL_ONE_MINUS_SRC_ALPHA", GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA),
        ("GL_DST_ALPHA", GLS_SRCBLEND_DST_ALPHA),
        ("GL_ONE_MINUS_DST_ALPHA", GLS_SRCBLEND_ONE_MINUS_DST_ALPHA),
        ("GL_SRC_ALPHA_SATURATE", GLS_SRCBLEND_ALPHA_SATURATE),
    ];
    if let Some(m) = MODES.iter().find(|m| eq_nocase(m.0, name)) {
        return m.1;
    }
    com_printf!("WARNING: unknown blend mode '{name}' in shader '{shader}', substituting GL_ONE\n");
    GLS_SRCBLEND_ONE
}

/// `NameToDstBlendMode`.
fn name_to_dst_blend_mode(name: &str, shader: &str) -> u32 {
    const MODES: [(&str, u32); 8] = [
        ("GL_ONE", GLS_DSTBLEND_ONE),
        ("GL_ZERO", GLS_DSTBLEND_ZERO),
        ("GL_SRC_ALPHA", GLS_DSTBLEND_SRC_ALPHA),
        ("GL_ONE_MINUS_SRC_ALPHA", GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA),
        ("GL_DST_ALPHA", GLS_DSTBLEND_DST_ALPHA),
        ("GL_ONE_MINUS_DST_ALPHA", GLS_DSTBLEND_ONE_MINUS_DST_ALPHA),
        ("GL_SRC_COLOR", GLS_DSTBLEND_SRC_COLOR),
        ("GL_ONE_MINUS_SRC_COLOR", GLS_DSTBLEND_ONE_MINUS_SRC_COLOR),
    ];
    if let Some(m) = MODES.iter().find(|m| eq_nocase(m.0, name)) {
        return m.1;
    }
    com_printf!("WARNING: unknown blend mode '{name}' in shader '{shader}', substituting GL_ONE\n");
    GLS_DSTBLEND_ONE
}

/// `NameToGenFunc`.
fn name_to_gen_func(funcname: &str, shader: &str) -> GenFunc {
    const FUNCS: [(&str, GenFunc); 6] = [
        ("sin", GenFunc::Sin),
        ("square", GenFunc::Square),
        ("triangle", GenFunc::Triangle),
        ("sawtooth", GenFunc::Sawtooth),
        ("inversesawtooth", GenFunc::InverseSawtooth),
        ("noise", GenFunc::Noise),
    ];
    if let Some(f) = FUNCS.iter().find(|f| eq_nocase(f.0, funcname)) {
        return f.1;
    }
    com_printf!("WARNING: invalid genfunc name '{funcname}' in shader '{shader}'\n");
    GenFunc::Sin
}

/// `ParseWaveForm`: `<func> <base> <amp> <phase> <freq>`; stops at the
/// first missing parameter.
fn parse_wave_form(p: &mut Parser<'_>, wave: &mut WaveForm, shader: &str) {
    let mut next = || {
        let t = p.parse_ext(false);
        if t.is_empty() {
            com_printf!("WARNING: missing waveform parm in shader '{shader}'\n");
            None
        } else {
            Some(t)
        }
    };
    let Some(t) = next() else { return };
    wave.func = name_to_gen_func(t, shader);
    let Some(t) = next() else { return };
    wave.base = atof(t);
    let Some(t) = next() else { return };
    wave.amplitude = atof(t);
    let Some(t) = next() else { return };
    wave.phase = atof(t);
    let Some(t) = next() else { return };
    wave.frequency = atof(t);
}

/// `ParseTexMod`: one `tcMod` line (its tokens joined by spaces, as C
/// re-parses them). ERR_DROP after [`TR_MAX_TEXMODS`].
fn parse_tex_mod(text: &str, stage: &mut ShaderStage, shader: &str) -> Q3Result<()> {
    let bundle = &mut stage.bundle[0];
    if bundle.tex_mods.len() >= TR_MAX_TEXMODS {
        drop_error!("ERROR: too many tcMod stages in shader '{shader}'");
    }
    bundle.tex_mods.push(TexModInfo::default());
    let tmi = bundle.tex_mods.last_mut().expect("just pushed");
    let mut p = Parser::new(shader, text);
    let token = p.parse_ext(false);

    // the next parameter, or a warning and None
    macro_rules! parm {
        ($what:literal) => {{
            let t = p.parse_ext(false);
            if t.is_empty() {
                com_printf!(concat!("WARNING: missing ", $what, " parms in shader '{}'\n"), shader);
                return Ok(());
            }
            atof(t)
        }};
    }

    if eq_nocase(token, "turb") {
        tmi.wave.base = parm!("tcMod turb");
        tmi.wave.amplitude = parm!("tcMod turb");
        tmi.wave.phase = parm!("tcMod turb");
        tmi.wave.frequency = parm!("tcMod turb");
        tmi.kind = TexMod::Turbulent;
    } else if eq_nocase(token, "scale") {
        tmi.scale[0] = parm!("scale");
        tmi.scale[1] = parm!("scale");
        tmi.kind = TexMod::Scale;
    } else if eq_nocase(token, "scroll") {
        tmi.scroll[0] = parm!("scale scroll");
        tmi.scroll[1] = parm!("scale scroll");
        tmi.kind = TexMod::Scroll;
    } else if eq_nocase(token, "stretch") {
        let t = p.parse_ext(false);
        if t.is_empty() {
            com_printf!("WARNING: missing stretch parms in shader '{shader}'\n");
            return Ok(());
        }
        tmi.wave.func = name_to_gen_func(t, shader);
        tmi.wave.base = parm!("stretch");
        tmi.wave.amplitude = parm!("stretch");
        tmi.wave.phase = parm!("stretch");
        tmi.wave.frequency = parm!("stretch");
        tmi.kind = TexMod::Stretch;
    } else if eq_nocase(token, "transform") {
        tmi.matrix[0][0] = parm!("transform");
        tmi.matrix[0][1] = parm!("transform");
        tmi.matrix[1][0] = parm!("transform");
        tmi.matrix[1][1] = parm!("transform");
        tmi.translate[0] = parm!("transform");
        tmi.translate[1] = parm!("transform");
        tmi.kind = TexMod::Transform;
    } else if eq_nocase(token, "rotate") {
        tmi.rotate_speed = parm!("tcMod rotate");
        tmi.kind = TexMod::Rotate;
    } else if eq_nocase(token, "entityTranslate") {
        tmi.kind = TexMod::EntityTranslate;
    } else {
        com_printf!("WARNING: unknown tcMod '{token}' in shader '{shader}'\n");
    }
    Ok(())
}

/// `ParseDeform`:
///
/// ```text
/// deformVertexes wave <spread> <waveform> <base> <amplitude> <phase> <frequency>
/// deformVertexes normal <frequency> <amplitude>
/// deformVertexes move <vector> <waveform> <base> <amplitude> <phase> <frequency>
/// deformVertexes bulge <bulgeWidth> <bulgeHeight> <bulgeSpeed>
/// deformVertexes projectionShadow | autoSprite | autoSprite2 | text[0-7]
/// ```
fn parse_deform(p: &mut Parser<'_>, sh: &mut Shader) {
    let name = sh.name.clone();
    let token = p.parse_ext(false);
    if token.is_empty() {
        com_printf!("WARNING: missing deform parm in shader '{name}'\n");
        return;
    }
    if sh.deforms.len() >= MAX_SHADER_DEFORMS {
        com_printf!("WARNING: MAX_SHADER_DEFORMS in '{name}'\n");
        return;
    }
    sh.deforms.push(DeformStage::default());
    let ds = sh.deforms.last_mut().expect("just pushed");

    macro_rules! parm {
        ($what:literal) => {{
            let t = p.parse_ext(false);
            if t.is_empty() {
                com_printf!(concat!("WARNING: missing deformVertexes ", $what, "parm in shader '{}'\n"), name);
                return;
            }
            t
        }};
    }

    if eq_nocase(token, "projectionShadow") {
        ds.deformation = Deform::ProjectionShadow;
    } else if eq_nocase(token, "autosprite") {
        ds.deformation = Deform::Autosprite;
    } else if eq_nocase(token, "autosprite2") {
        ds.deformation = Deform::Autosprite2;
    } else if eq_nocase_n(token, "text", 4) {
        let n = token.as_bytes().get(4).map_or(-1, |&c| c as i32 - b'0' as i32);
        let n = if (0..=7).contains(&n) { n } else { 0 };
        ds.deformation = Deform::Text(n as u8);
    } else if eq_nocase(token, "bulge") {
        ds.bulge_width = atof(parm!("bulge "));
        ds.bulge_height = atof(parm!("bulge "));
        ds.bulge_speed = atof(parm!("bulge "));
        ds.deformation = Deform::Bulge;
    } else if eq_nocase(token, "wave") {
        let t = parm!("");
        let div = atof64(t);
        if div != 0.0 {
            // 1.0f / atof(): double division
            ds.deformation_spread = (1.0 / div) as f32;
        } else {
            ds.deformation_spread = 100.0;
            com_printf!("WARNING: illegal div value of 0 in deformVertexes command for shader '{name}'\n");
        }
        parse_wave_form(p, &mut ds.deformation_wave, &name);
        ds.deformation = Deform::Wave;
    } else if eq_nocase(token, "normal") {
        ds.deformation_wave.amplitude = atof(parm!(""));
        ds.deformation_wave.frequency = atof(parm!(""));
        ds.deformation = Deform::Normals;
    } else if eq_nocase(token, "move") {
        for i in 0..3 {
            ds.move_vector[i] = atof(parm!(""));
        }
        parse_wave_form(p, &mut ds.deformation_wave, &name);
        ds.deformation = Deform::Move;
    } else {
        com_printf!("WARNING: unknown deformVertexes subtype '{token}' found in shader '{name}'\n");
    }
}

/// `ParseSort`.
fn parse_sort(p: &mut Parser<'_>, sh: &mut Shader) {
    let token = p.parse_ext(false);
    if token.is_empty() {
        com_printf!("WARNING: missing sort parameter in shader '{}'\n", sh.name);
        return;
    }
    const SORTS: [(&str, f32); 9] = [
        ("portal", sort::SS_PORTAL),
        ("sky", sort::SS_ENVIRONMENT),
        ("opaque", sort::SS_OPAQUE),
        ("decal", sort::SS_DECAL),
        ("seeThrough", sort::SS_SEE_THROUGH),
        ("banner", sort::SS_BANNER),
        ("additive", sort::SS_BLEND1),
        ("nearest", sort::SS_NEAREST),
        ("underwater", sort::SS_UNDERWATER),
    ];
    sh.sort = SORTS.iter().find(|s| eq_nocase(s.0, token)).map_or_else(|| atof(token), |s| s.1);
}

/// `infoParms`: surfaceparm name, surface flags, content flags (the
/// `clearSolid` column is unused by the renderer). Also in q3map.
const INFO_PARMS: [(&str, i32, i32); 32] = [
    // server relevant contents
    ("water", 0, CONTENTS_WATER),
    ("slime", 0, CONTENTS_SLIME),
    ("lava", 0, CONTENTS_LAVA),
    ("playerclip", 0, CONTENTS_PLAYERCLIP),
    ("monsterclip", 0, CONTENTS_MONSTERCLIP),
    ("nodrop", 0, CONTENTS_NODROP),
    ("nonsolid", SURF_NONSOLID, 0),
    // utility relevant attributes
    ("origin", 0, CONTENTS_ORIGIN),
    ("trans", 0, CONTENTS_TRANSLUCENT),
    ("detail", 0, CONTENTS_DETAIL),
    ("structural", 0, CONTENTS_STRUCTURAL),
    ("areaportal", 0, CONTENTS_AREAPORTAL),
    ("clusterportal", 0, CONTENTS_CLUSTERPORTAL),
    ("donotenter", 0, CONTENTS_DONOTENTER),
    ("fog", 0, CONTENTS_FOG),
    ("sky", SURF_SKY, 0),
    ("lightfilter", SURF_LIGHTFILTER, 0),
    ("alphashadow", SURF_ALPHASHADOW, 0),
    ("hint", SURF_HINT, 0),
    // server attributes
    ("slick", SURF_SLICK, 0),
    ("noimpact", SURF_NOIMPACT, 0),
    ("nomarks", SURF_NOMARKS, 0),
    ("ladder", SURF_LADDER, 0),
    ("nodamage", SURF_NODAMAGE, 0),
    ("metalsteps", SURF_METALSTEPS, 0),
    ("flesh", SURF_FLESH, 0),
    ("nosteps", SURF_NOSTEPS, 0),
    // drawsurf attributes
    ("nodraw", SURF_NODRAW, 0),
    ("pointlight", SURF_POINTLIGHT, 0),
    ("nolightmap", SURF_NOLIGHTMAP, 0),
    ("nodlight", SURF_NODLIGHT, 0),
    ("dust", SURF_DUST, 0),
];

/// `ParseSurfaceParm`: `surfaceparm <name>`.
fn parse_surface_parm(p: &mut Parser<'_>, sh: &mut Shader) {
    let token = p.parse_ext(false);
    if let Some(parm) = INFO_PARMS.iter().find(|i| eq_nocase(i.0, token)) {
        sh.surface_flags |= parm.1;
        sh.content_flags |= parm.2;
    }
}

/// `collapse[]`: `(blendA, blendB, multitextureEnv, multitextureBlend)`.
const COLLAPSE: [(u32, u32, u32, u32); 8] = [
    (0, GLS_DSTBLEND_SRC_COLOR | GLS_SRCBLEND_ZERO, GL_MODULATE, 0),
    (0, GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR, GL_MODULATE, 0),
    (
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
        GL_MODULATE,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
    ),
    (
        GLS_DSTBLEND_SRC_COLOR | GLS_SRCBLEND_ZERO,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
        GL_MODULATE,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
    ),
    (
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
        GLS_DSTBLEND_SRC_COLOR | GLS_SRCBLEND_ZERO,
        GL_MODULATE,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
    ),
    (
        GLS_DSTBLEND_SRC_COLOR | GLS_SRCBLEND_ZERO,
        GLS_DSTBLEND_SRC_COLOR | GLS_SRCBLEND_ZERO,
        GL_MODULATE,
        GLS_DSTBLEND_ZERO | GLS_SRCBLEND_DST_COLOR,
    ),
    (0, GLS_DSTBLEND_ONE | GLS_SRCBLEND_ONE, GL_ADD, 0),
    (
        GLS_DSTBLEND_ONE | GLS_SRCBLEND_ONE,
        GLS_DSTBLEND_ONE | GLS_SRCBLEND_ONE,
        GL_ADD,
        GLS_DSTBLEND_ONE | GLS_SRCBLEND_ONE,
    ),
];

/// `VertexLightingCollapse`: with vertex lighting, render a single pass,
/// guessing which one best approximates the shader.
fn vertex_lighting_collapse(w: &mut Work) {
    let stages = &mut w.stages;
    if w.sh.sort == sort::SS_OPAQUE {
        // pick the best texture for the single pass
        let mut best = 0;
        let mut best_rank = -999_999;
        for (i, st) in stages.iter().enumerate() {
            if !st.active {
                break;
            }
            let mut rank = 0;
            if st.bundle[0].is_lightmap {
                rank -= 100;
            }
            if st.bundle[0].tc_gen != TexCoordGen::Texture {
                rank -= 5;
            }
            if !st.bundle[0].tex_mods.is_empty() {
                rank -= 5;
            }
            if st.rgb_gen != ColorGen::Identity && st.rgb_gen != ColorGen::IdentityLighting {
                rank -= 3;
            }
            if rank > best_rank {
                best_rank = rank;
                best = i;
            }
        }
        stages[0].bundle[0] = stages[best].bundle[0].clone();
        stages[0].state_bits &= !(GLS_DSTBLEND_BITS | GLS_SRCBLEND_BITS);
        stages[0].state_bits |= GLS_DEPTHMASK_TRUE;
        stages[0].rgb_gen = if w.sh.lightmap_index == LIGHTMAP_NONE {
            ColorGen::LightingDiffuse
        } else {
            ColorGen::ExactVertex
        };
        stages[0].alpha_gen = AlphaGen::Skip;
    } else {
        // don't use a lightmap (tesla coils)
        if stages[0].bundle[0].is_lightmap {
            stages[0] = stages[1].clone();
        }
        // if we were in a cross-fade cgen, hack it to normal
        if stages[0].rgb_gen == ColorGen::OneMinusEntity || stages[1].rgb_gen == ColorGen::OneMinusEntity {
            stages[0].rgb_gen = ColorGen::IdentityLighting;
        }
        let wave = |s: &ShaderStage, f: GenFunc| s.rgb_gen == ColorGen::Waveform && s.rgb_wave.func == f;
        if (wave(&stages[0], GenFunc::Sawtooth) && wave(&stages[1], GenFunc::InverseSawtooth))
            || (wave(&stages[0], GenFunc::InverseSawtooth) && wave(&stages[1], GenFunc::Sawtooth))
        {
            stages[0].rgb_gen = ColorGen::IdentityLighting;
        }
    }
    for st in stages.iter_mut().skip(1) {
        if !st.active {
            break;
        }
        *st = ShaderStage::default();
    }
}

impl TrRenderer {
    /// True if `GL_ARB_multitexture` is in use (`qglActiveTextureARB`).
    /// A [`Backend`](crate::Backend) always has two texture units (our
    /// extension).
    fn has_multitexture(&self) -> bool {
        self.has_backend || self.gl.as_ref().is_some_and(|gl| gl.multitexture.is_some())
    }

    /// `R_FindImageFile` for a shader stage, with the shader's mip flags.
    fn shader_image(
        &mut self,
        com: &mut Common,
        w: &Work,
        name: &str,
        wrap: u32,
    ) -> Q3Result<Option<ImageIndex>> {
        self.r_find_image_file(com, name, !w.sh.no_mip_maps, !w.sh.no_pic_mip, wrap)
    }

    /// `ParseStage`: one `{ ... }` stage block. False (after a warning) on
    /// errors that make the shader a default shader.
    ///
    /// ioq3 fixes: `rgbGen const` clears the color first (it was
    /// uninitialized if the vector failed to parse); `tcMod` lines are
    /// limited to the 1024 byte buffer (`Q_strcat`); `animMap` warns about
    /// ignored images.
    fn parse_stage(
        &mut self,
        com: &mut Common,
        w: &mut Work,
        s: usize,
        p: &mut Parser<'_>,
    ) -> Q3Result<bool> {
        let mut depth_mask_bits = GLS_DEPTHMASK_TRUE;
        let (mut blend_src_bits, mut blend_dst_bits, mut atest_bits, mut depth_func_bits) = (0, 0, 0, 0);
        let mut depth_mask_explicit = false;
        let name = w.sh.name.clone();

        w.stages[s].active = true;

        loop {
            let token = p.parse_ext(true);
            if token.is_empty() {
                com_printf!("WARNING: no matching '}}' found\n");
                return Ok(false);
            }
            if token.starts_with('}') {
                break;
            } else if eq_nocase(token, "map") {
                // map <name>
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'map' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                if eq_nocase(token, "$whiteimage") {
                    w.stages[s].bundle[0].image[0] = Some(self.tr.white_image);
                    continue;
                } else if eq_nocase(token, "$lightmap") {
                    w.stages[s].bundle[0].is_lightmap = true;
                    let lm = w.sh.lightmap_index;
                    let image = if lm < 0 {
                        self.tr.white_image
                    } else {
                        // ioq3 fix: no lightmaps means the white image
                        self.tr.lightmaps.get(lm as usize).copied().unwrap_or(self.tr.white_image)
                    };
                    w.stages[s].bundle[0].image[0] = Some(image);
                    continue;
                } else {
                    let image = self.shader_image(com, w, token, GL_REPEAT)?;
                    w.stages[s].bundle[0].image[0] = image;
                    if image.is_none() {
                        com_printf!("WARNING: R_FindImageFile could not find '{token}' in shader '{name}'\n");
                        return Ok(false);
                    }
                }
            } else if eq_nocase(token, "clampmap") {
                // clampmap <name>
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'clampmap' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                let image = self.shader_image(com, w, token, GL_CLAMP)?;
                w.stages[s].bundle[0].image[0] = image;
                if image.is_none() {
                    com_printf!("WARNING: R_FindImageFile could not find '{token}' in shader '{name}'\n");
                    return Ok(false);
                }
            } else if eq_nocase(token, "animMap") {
                // animMap <frequency> <image1> .... <imageN>
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'animMap' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                w.stages[s].bundle[0].image_animation_speed = atof(token);
                let mut total_images = 0;
                loop {
                    let token = p.parse_ext(false);
                    if token.is_empty() {
                        break;
                    }
                    let num = w.stages[s].bundle[0].num_image_animations;
                    if num < MAX_IMAGE_ANIMATIONS {
                        let image = self.shader_image(com, w, token, GL_REPEAT)?;
                        w.stages[s].bundle[0].image[num] = image;
                        if image.is_none() {
                            com_printf!(
                                "WARNING: R_FindImageFile could not find '{token}' in shader '{name}'\n"
                            );
                            return Ok(false);
                        }
                        w.stages[s].bundle[0].num_image_animations += 1;
                    }
                    total_images += 1;
                }
                if total_images > MAX_IMAGE_ANIMATIONS {
                    com_printf!(
                        "WARNING: ignoring excess images for 'animMap' (found {total_images}, max is {MAX_IMAGE_ANIMATIONS}) in shader '{name}'\n"
                    );
                }
            } else if eq_nocase(token, "videoMap") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'videoMap' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                // ri.CIN_PlayCinematic isn't reachable from the renderer
                // (see the crate docs): the stage draws the default image
                com_dprintf!("videoMap '{token}' in shader '{name}' drawn with the default image\n");
                let b = &mut w.stages[s].bundle[0];
                b.video_map_handle = -1;
                b.image[0] = Some(self.tr.default_image);
            } else if eq_nocase(token, "alphaFunc") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'alphaFunc' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                atest_bits = name_to_afunc(token, &name);
            } else if eq_nocase(token, "depthfunc") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameter for 'depthfunc' keyword in shader '{name}'\n");
                    return Ok(false);
                }
                if eq_nocase(token, "lequal") {
                    depth_func_bits = 0;
                } else if eq_nocase(token, "equal") {
                    depth_func_bits = GLS_DEPTHFUNC_EQUAL;
                } else {
                    com_printf!("WARNING: unknown depthfunc '{token}' in shader '{name}'\n");
                    continue;
                }
            } else if eq_nocase(token, "detail") {
                w.stages[s].is_detail = true;
            } else if eq_nocase(token, "blendfunc") {
                // blendfunc <srcFactor> <dstFactor> | add | filter | blend
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parm for blendFunc in shader '{name}'\n");
                    continue;
                }
                if eq_nocase(token, "add") {
                    blend_src_bits = GLS_SRCBLEND_ONE;
                    blend_dst_bits = GLS_DSTBLEND_ONE;
                } else if eq_nocase(token, "filter") {
                    blend_src_bits = GLS_SRCBLEND_DST_COLOR;
                    blend_dst_bits = GLS_DSTBLEND_ZERO;
                } else if eq_nocase(token, "blend") {
                    blend_src_bits = GLS_SRCBLEND_SRC_ALPHA;
                    blend_dst_bits = GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA;
                } else {
                    blend_src_bits = name_to_src_blend_mode(token, &name);
                    let token = p.parse_ext(false);
                    if token.is_empty() {
                        com_printf!("WARNING: missing parm for blendFunc in shader '{name}'\n");
                        continue;
                    }
                    blend_dst_bits = name_to_dst_blend_mode(token, &name);
                }
                // clear the depth mask for blended surfaces
                if !depth_mask_explicit {
                    depth_mask_bits = 0;
                }
            } else if eq_nocase(token, "rgbGen") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameters for rgbGen in shader '{name}'\n");
                    continue;
                }
                let st = &mut w.stages[s];
                if eq_nocase(token, "wave") {
                    parse_wave_form(p, &mut st.rgb_wave, &name);
                    st.rgb_gen = ColorGen::Waveform;
                } else if eq_nocase(token, "const") {
                    let mut color = [0f32; 3];
                    parse_vector(p, &mut color, &name);
                    for i in 0..3 {
                        st.constant_color[i] = float_to_byte(255.0 * color[i]);
                    }
                    st.rgb_gen = ColorGen::Const;
                } else if eq_nocase(token, "identity") {
                    st.rgb_gen = ColorGen::Identity;
                } else if eq_nocase(token, "identityLighting") {
                    st.rgb_gen = ColorGen::IdentityLighting;
                } else if eq_nocase(token, "entity") {
                    st.rgb_gen = ColorGen::Entity;
                } else if eq_nocase(token, "oneMinusEntity") {
                    st.rgb_gen = ColorGen::OneMinusEntity;
                } else if eq_nocase(token, "vertex") {
                    st.rgb_gen = ColorGen::Vertex;
                    if st.alpha_gen == AlphaGen::Identity {
                        st.alpha_gen = AlphaGen::Vertex;
                    }
                } else if eq_nocase(token, "exactVertex") {
                    st.rgb_gen = ColorGen::ExactVertex;
                } else if eq_nocase(token, "lightingDiffuse") {
                    st.rgb_gen = ColorGen::LightingDiffuse;
                } else if eq_nocase(token, "oneMinusVertex") {
                    st.rgb_gen = ColorGen::OneMinusVertex;
                } else {
                    com_printf!("WARNING: unknown rgbGen parameter '{token}' in shader '{name}'\n");
                    continue;
                }
            } else if eq_nocase(token, "alphaGen") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parameters for alphaGen in shader '{name}'\n");
                    continue;
                }
                let st = &mut w.stages[s];
                if eq_nocase(token, "wave") {
                    parse_wave_form(p, &mut st.alpha_wave, &name);
                    st.alpha_gen = AlphaGen::Waveform;
                } else if eq_nocase(token, "const") {
                    let token = p.parse_ext(false);
                    st.constant_color[3] = float_to_byte((255.0 * atof64(token)) as f32);
                    st.alpha_gen = AlphaGen::Const;
                } else if eq_nocase(token, "identity") {
                    st.alpha_gen = AlphaGen::Identity;
                } else if eq_nocase(token, "entity") {
                    st.alpha_gen = AlphaGen::Entity;
                } else if eq_nocase(token, "oneMinusEntity") {
                    st.alpha_gen = AlphaGen::OneMinusEntity;
                } else if eq_nocase(token, "vertex") {
                    st.alpha_gen = AlphaGen::Vertex;
                } else if eq_nocase(token, "lightingSpecular") {
                    st.alpha_gen = AlphaGen::LightingSpecular;
                } else if eq_nocase(token, "oneMinusVertex") {
                    st.alpha_gen = AlphaGen::OneMinusVertex;
                } else if eq_nocase(token, "portal") {
                    st.alpha_gen = AlphaGen::Portal;
                    let token = p.parse_ext(false);
                    if token.is_empty() {
                        w.sh.portal_range = 256.0;
                        com_printf!(
                            "WARNING: missing range parameter for alphaGen portal in shader '{name}', defaulting to 256\n"
                        );
                    } else {
                        w.sh.portal_range = atof(token);
                    }
                } else {
                    com_printf!("WARNING: unknown alphaGen parameter '{token}' in shader '{name}'\n");
                    continue;
                }
            } else if eq_nocase(token, "texgen") || eq_nocase(token, "tcGen") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing texgen parm in shader '{name}'\n");
                    continue;
                }
                let b = &mut w.stages[s].bundle[0];
                if eq_nocase(token, "environment") {
                    b.tc_gen = TexCoordGen::EnvironmentMapped;
                } else if eq_nocase(token, "lightmap") {
                    b.tc_gen = TexCoordGen::Lightmap;
                } else if eq_nocase(token, "texture") || eq_nocase(token, "base") {
                    b.tc_gen = TexCoordGen::Texture;
                } else if eq_nocase(token, "vector") {
                    parse_vector(p, &mut b.tc_gen_vectors[0].0, &name);
                    parse_vector(p, &mut b.tc_gen_vectors[1].0, &name);
                    b.tc_gen = TexCoordGen::Vector;
                } else {
                    com_printf!("WARNING: unknown texgen parm in shader '{name}'\n");
                }
            } else if eq_nocase(token, "tcMod") {
                // tcMod <type> <...>: the rest of the line, re-parsed
                let mut buffer = String::new();
                loop {
                    let token = p.parse_ext(false);
                    if token.is_empty() {
                        break;
                    }
                    if buffer.len() + token.len() + 1 < 1024 {
                        buffer.push_str(token);
                        buffer.push(' ');
                    }
                }
                parse_tex_mod(&buffer, &mut w.stages[s], &name)?;
                continue;
            } else if eq_nocase(token, "depthwrite") {
                depth_mask_bits = GLS_DEPTHMASK_TRUE;
                depth_mask_explicit = true;
                continue;
            } else {
                com_printf!("WARNING: unknown parameter '{token}' in shader '{name}'\n");
                return Ok(false);
            }
        }

        let st = &mut w.stages[s];
        // if cgen isn't explicitly specified, use either identity or
        // identitylighting
        if st.rgb_gen == ColorGen::Bad {
            st.rgb_gen = if blend_src_bits == 0
                || blend_src_bits == GLS_SRCBLEND_ONE
                || blend_src_bits == GLS_SRCBLEND_SRC_ALPHA
            {
                ColorGen::IdentityLighting
            } else {
                ColorGen::Identity
            };
        }

        // implicitly assume that a GL_ONE GL_ZERO blend mask disables
        // blending
        if blend_src_bits == GLS_SRCBLEND_ONE && blend_dst_bits == GLS_DSTBLEND_ZERO {
            blend_src_bits = 0;
            blend_dst_bits = 0;
            depth_mask_bits = GLS_DEPTHMASK_TRUE;
        }

        // decide which agens we can skip. (sic) 1.32 compares alphaGen
        // with CGEN_IDENTITY, whose value is AGEN_ENTITY; kept for retail
        // compatibility (ioq3 compares with AGEN_IDENTITY).
        if st.alpha_gen == AlphaGen::Entity
            && (st.rgb_gen == ColorGen::Identity || st.rgb_gen == ColorGen::LightingDiffuse)
        {
            st.alpha_gen = AlphaGen::Skip;
        }

        // compute state bits
        st.state_bits = depth_mask_bits | blend_src_bits | blend_dst_bits | atest_bits | depth_func_bits;
        Ok(true)
    }

    /// `ParseSkyParms`: `skyParms <outerbox> <cloudheight> <innerbox>`.
    fn parse_sky_parms(&mut self, com: &mut Common, w: &mut Work, p: &mut Parser<'_>) -> Q3Result<()> {
        const SUF: [&str; 6] = ["rt", "bk", "lf", "ft", "up", "dn"];
        let name = w.sh.name.clone();

        // outerbox
        let token = p.parse_ext(false);
        if token.is_empty() {
            com_printf!("WARNING: 'skyParms' missing parameter in shader '{name}'\n");
            return Ok(());
        }
        if token != "-" {
            for (i, suf) in SUF.iter().enumerate() {
                let path = truncate(&format!("{token}_{suf}.tga"), MAX_QPATH - 1).to_owned();
                let image = self.r_find_image_file(com, &path, true, true, GL_CLAMP)?;
                w.sh.sky.outerbox[i] = Some(image.unwrap_or(self.tr.default_image));
            }
        }

        // cloudheight
        let token = p.parse_ext(false);
        if token.is_empty() {
            com_printf!("WARNING: 'skyParms' missing parameter in shader '{name}'\n");
            return Ok(());
        }
        w.sh.sky.cloud_height = atof(token);
        if w.sh.sky.cloud_height == 0.0 {
            w.sh.sky.cloud_height = 512.0;
        }
        if self.gl.is_some() || self.has_backend {
            self.r_init_sky_tex_coords(w.sh.sky.cloud_height);
        }

        // innerbox
        let token = p.parse_ext(false);
        if token.is_empty() {
            com_printf!("WARNING: 'skyParms' missing parameter in shader '{name}'\n");
            return Ok(());
        }
        if token != "-" {
            for (i, suf) in SUF.iter().enumerate() {
                let path = truncate(&format!("{token}_{suf}.tga"), MAX_QPATH - 1).to_owned();
                let image = self.r_find_image_file(com, &path, true, true, GL_REPEAT)?;
                w.sh.sky.innerbox[i] = Some(image.unwrap_or(self.tr.default_image));
            }
        }

        w.sh.is_sky = true;
        Ok(())
    }

    /// `ParseShader`: the text after the shader's name, into `w`. False if
    /// the shader has errors (it then becomes a default shader).
    ///
    /// ioq3 fixes: more than [`MAX_SHADER_STAGES`] stages is an error (1.32
    /// overflowed `stages[]`); the rest of a `q3map_sun` line is skipped.
    fn parse_shader(&mut self, com: &mut Common, w: &mut Work, p: &mut Parser<'_>) -> Q3Result<bool> {
        let mut s = 0;
        let token = p.parse_ext(true);
        if !token.starts_with('{') {
            com_printf!("WARNING: expecting '{{', found '{token}' instead in shader '{}'\n", w.sh.name);
            return Ok(false);
        }

        loop {
            let token = p.parse_ext(true);
            if token.is_empty() {
                com_printf!("WARNING: no concluding '}}' in shader {}\n", w.sh.name);
                return Ok(false);
            }
            if token.starts_with('}') {
                // end of shader definition
                break;
            } else if token.starts_with('{') {
                // stage definition
                if s >= MAX_SHADER_STAGES {
                    com_printf!(
                        "WARNING: too many stages in shader {} (max is {MAX_SHADER_STAGES})\n",
                        w.sh.name
                    );
                    return Ok(false);
                }
                if !self.parse_stage(com, w, s, p)? {
                    return Ok(false);
                }
                w.stages[s].active = true;
                s += 1;
            } else if eq_nocase_n(token, "qer", 3) {
                // skip stuff that only the QuakeEdRadient needs
                p.skip_rest_of_line();
            } else if eq_nocase(token, "q3map_sun") {
                // sun parms
                let mut light = [0f32; 3];
                for v in &mut light {
                    *v = atof(p.parse_ext(false));
                }
                let mut sun = Vec3(light);
                vector_normalize(&mut sun);
                let a = atof(p.parse_ext(false));
                for i in 0..3 {
                    sun[i] *= a;
                }
                self.tr.sun_light = sun;
                // a / 180 * M_PI: float division, double multiply
                let a = ((atof(p.parse_ext(false)) / 180.0) as f64 * std::f64::consts::PI) as f32;
                let b = ((atof(p.parse_ext(false)) / 180.0) as f64 * std::f64::consts::PI) as f32;
                let (a, b) = (a as f64, b as f64);
                self.tr.sun_direction =
                    Vec3([(a.cos() * b.cos()) as f32, (a.sin() * b.cos()) as f32, b.sin() as f32]);
                // our addition: kept on the shader too (the wgpu renderer's
                // sun shadows); tr.sunLight / tr.sunDirection are unchanged
                w.sh.sun = Some(Sun { light: self.tr.sun_light, direction: self.tr.sun_direction });
                p.skip_rest_of_line();
            } else if eq_nocase(token, "deformVertexes") {
                parse_deform(p, &mut w.sh);
            } else if eq_nocase(token, "tesssize") {
                p.skip_rest_of_line();
            } else if eq_nocase(token, "clampTime") {
                let token = p.parse_ext(false);
                if !token.is_empty() {
                    w.sh.clamp_time = atof(token);
                }
            } else if eq_nocase(token, "q3map_surfacelight") {
                // our addition: kept for the emissive stages (the rest of
                // q3map's keywords are skipped)
                w.sh.surface_light = atof(p.parse_ext(false));
                p.skip_rest_of_line();
            } else if eq_nocase_n(token, "q3map", 5) {
                // skip stuff that only q3map needs
                p.skip_rest_of_line();
            } else if eq_nocase(token, "surfaceParm") {
                parse_surface_parm(p, &mut w.sh);
            } else if eq_nocase(token, "nomipmaps") {
                w.sh.no_mip_maps = true;
                w.sh.no_pic_mip = true;
            } else if eq_nocase(token, "nopicmip") {
                w.sh.no_pic_mip = true;
            } else if eq_nocase(token, "polygonOffset") {
                w.sh.polygon_offset = true;
            } else if eq_nocase(token, "entityMergable") {
                // sprite surfaces from multiple entities may merge into one
                // batch (smoke puffs, blood)
                w.sh.entity_mergable = true;
            } else if eq_nocase(token, "fogParms") {
                let mut color = [0f32; 3];
                let ok = parse_vector(p, &mut color, &w.sh.name);
                w.sh.fog_parms.color = Vec3(color);
                if !ok {
                    return Ok(false);
                }
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing parm for 'fogParms' keyword in shader '{}'\n", w.sh.name);
                    continue;
                }
                w.sh.fog_parms.depth_for_opaque = atof(token);
                // skip any old gradient directions
                p.skip_rest_of_line();
            } else if eq_nocase(token, "portal") {
                w.sh.sort = sort::SS_PORTAL;
            } else if eq_nocase(token, "skyparms") {
                self.parse_sky_parms(com, w, p)?;
            } else if eq_nocase(token, "light") {
                // flaring in q3map, not needed here
                p.parse_ext(false);
            } else if eq_nocase(token, "cull") {
                let token = p.parse_ext(false);
                if token.is_empty() {
                    com_printf!("WARNING: missing cull parms in shader '{}'\n", w.sh.name);
                    continue;
                }
                if eq_nocase(token, "none") || eq_nocase(token, "twosided") || eq_nocase(token, "disable") {
                    w.sh.cull_type = CullType::TwoSided;
                } else if eq_nocase(token, "back")
                    || eq_nocase(token, "backside")
                    || eq_nocase(token, "backsided")
                {
                    w.sh.cull_type = CullType::BackSided;
                } else {
                    com_printf!("WARNING: invalid cull parm '{token}' in shader '{}'\n", w.sh.name);
                }
            } else if eq_nocase(token, "sort") {
                parse_sort(p, &mut w.sh);
            } else {
                com_printf!("WARNING: unknown general shader parameter '{token}' in '{}'\n", w.sh.name);
                return Ok(false);
            }
        }

        // ignore shaders that don't have any stages, unless it is a sky or
        // fog
        if s == 0 && !w.sh.is_sky && w.sh.content_flags & CONTENTS_FOG == 0 {
            return Ok(false);
        }
        w.sh.explicitly_defined = true;
        Ok(true)
    }

    /// `ComputeStageIteratorFunc`: one of the fast paths if possible.
    fn compute_stage_iterator_func(&self, w: &mut Work) {
        let sh = &mut w.sh;
        let st = &w.stages[0];
        sh.optimal_stage_iterator = StageIterator::Generic;
        if sh.is_sky {
            sh.optimal_stage_iterator = StageIterator::Sky;
            return;
        }
        if self.cvars.r_ignore_fast_path.integer() != 0 {
            return;
        }
        // the vertex lit fast path
        if sh.num_unfogged_passes == 1
            && st.rgb_gen == ColorGen::LightingDiffuse
            && st.alpha_gen == AlphaGen::Identity
            && st.bundle[0].tc_gen == TexCoordGen::Texture
            && !sh.polygon_offset
            && sh.multitexture_env == 0
            && sh.deforms.is_empty()
        {
            sh.optimal_stage_iterator = StageIterator::VertexLitTexture;
            return;
        }
        // the optimized lightmapped multitexture path
        if sh.num_unfogged_passes == 1
            && st.rgb_gen == ColorGen::Identity
            && st.alpha_gen == AlphaGen::Identity
            && st.bundle[0].tc_gen == TexCoordGen::Texture
            && st.bundle[1].tc_gen == TexCoordGen::Lightmap
            && !sh.polygon_offset
            && sh.deforms.is_empty()
            && sh.multitexture_env != 0
        {
            sh.optimal_stage_iterator = StageIterator::LightmappedMultitexture;
        }
    }

    /// `CollapseMultitexture`: combines the first two stages into one
    /// multitexture stage if possible.
    ///
    /// ioq3 fix: the alpha waveforms are compared when `alphaGen` is
    /// `AGEN_WAVEFORM` (1.32 compared with `CGEN_WAVEFORM`, i.e.
    /// `AGEN_PORTAL`, and could merge stages with different alpha waves).
    fn collapse_multitexture(&self, w: &mut Work) -> bool {
        if !self.has_multitexture() {
            return false;
        }
        let stages = &mut w.stages;
        // make sure both stages are active
        if !stages[0].active || !stages[1].active {
            return false;
        }
        // on voodoo2, don't combine different tmus
        if self.gl_config.driver_type == GLDRV_VOODOO {
            let tmu = |s: &ShaderStage| s.bundle[0].image[0].map(|i| self.tr.images[i].tmu);
            if tmu(&stages[0]) == tmu(&stages[1]) {
                return false;
            }
        }

        let blend = GLS_DSTBLEND_BITS | GLS_SRCBLEND_BITS;
        let (mut abits, mut bbits) = (stages[0].state_bits, stages[1].state_bits);
        // identical state other than blend modes
        if (abits & !(blend | GLS_DEPTHMASK_TRUE)) != (bbits & !(blend | GLS_DEPTHMASK_TRUE)) {
            return false;
        }
        abits &= blend;
        bbits &= blend;

        // search for a valid multitexture blend function
        let Some(&(_, _, env, mt_blend)) = COLLAPSE.iter().find(|c| abits == c.0 && bbits == c.1) else {
            return false;
        };
        // GL_ADD is a separate extension
        if env == GL_ADD && self.gl_config.texture_env_add_available == 0 {
            return false;
        }
        // make sure waveforms have identical parameters
        if stages[0].rgb_gen != stages[1].rgb_gen || stages[0].alpha_gen != stages[1].alpha_gen {
            return false;
        }
        // an add collapse can only have identity colors
        if env == GL_ADD && stages[0].rgb_gen != ColorGen::Identity {
            return false;
        }
        if stages[0].rgb_gen == ColorGen::Waveform && stages[0].rgb_wave != stages[1].rgb_wave {
            return false;
        }
        if stages[0].alpha_gen == AlphaGen::Waveform && stages[0].alpha_wave != stages[1].alpha_wave {
            return false;
        }

        // make sure that lightmaps are in bundle 1 for 3dfx
        if stages[0].bundle[0].is_lightmap {
            let tmp = stages[0].bundle[0].clone();
            stages[0].bundle[0] = stages[1].bundle[0].clone();
            stages[0].bundle[1] = tmp;
        } else {
            stages[0].bundle[1] = stages[1].bundle[0].clone();
        }

        // set the new blend state bits
        w.sh.multitexture_env = env;
        stages[0].state_bits &= !blend;
        stages[0].state_bits |= mt_blend;

        // move down subsequent stages
        stages[1..].rotate_left(1);
        stages[MAX_SHADER_STAGES - 1] = ShaderStage::default();
        true
    }

    /// `FixRenderCommandList`: a shader registered after draw surfaces
    /// were generated but before the frame is rendered shifts the sorted
    /// indexes at and above `new_shader`; fix the queued draw surfaces.
    ///
    /// Deviation: only the shader bits of the sort key change (1.32
    /// rebuilt the key from `R_DecomposeSort` with the entity number
    /// unshifted, corrupting it for that frame).
    fn fix_render_command_list(&mut self, new_shader: usize) {
        let bed = &mut self.back_end_data;
        let mask = (MAX_SHADERS - 1) as u32;
        for cmd in &bed.commands.cmds {
            let RenderCommand::DrawSurfs { first_draw_surf, num_draw_surfs, .. } = cmd else {
                continue;
            };
            for i in 0..*num_draw_surfs {
                let Some(ds) = bed.draw_surfs.get_mut((first_draw_surf + i) & DRAWSURF_MASK) else {
                    break;
                };
                let sorted = (ds.sort >> QSORT_SHADERNUM_SHIFT) & mask;
                if sorted as usize >= new_shader {
                    let sorted = (sorted + 1) & mask;
                    ds.sort = (ds.sort & !(mask << QSORT_SHADERNUM_SHIFT)) | (sorted << QSORT_SHADERNUM_SHIFT);
                }
            }
        }
    }

    /// `SortNewShader`: positions the newest shader in `tr.sorted_shaders`
    /// by its sort key; sets its `sorted_index`.
    fn sort_new_shader(&mut self) {
        let new_shader = self.tr.shaders.len() - 1;
        let sort = self.tr.shaders[new_shader].sort;
        let mut i = new_shader as isize - 1;
        while i >= 0 {
            let si = self.tr.sorted_shaders[i as usize];
            if self.tr.shaders[si].sort <= sort {
                break;
            }
            self.tr.sorted_shaders[i as usize + 1] = si;
            self.tr.shaders[si].sorted_index += 1;
            i -= 1;
        }
        let pos = (i + 1) as usize;
        self.fix_render_command_list(pos);
        self.tr.shaders[new_shader].sorted_index = pos;
        self.tr.sorted_shaders[pos] = new_shader;
    }

    /// `GeneratePermanentShader`: copies the work shader into
    /// `tr.shaders`, sorts it and hashes it.
    fn generate_permanent_shader(&mut self, w: &Work) -> ShaderIndex {
        if self.tr.shaders.len() >= MAX_SHADERS {
            com_printf!("WARNING: GeneratePermanentShader - MAX_SHADERS hit\n");
            return self.tr.default_shader;
        }
        let mut sh = w.sh.clone();
        if sh.sort <= sort::SS_OPAQUE {
            sh.fog_pass = FogPass::Equal;
        } else if sh.content_flags & CONTENTS_FOG != 0 {
            sh.fog_pass = FogPass::Le;
        }
        let index = self.tr.shaders.len();
        sh.index = index;
        sh.sorted_index = index;
        sh.stages = w.stages[..sh.num_unfogged_passes.min(MAX_SHADER_STAGES)]
            .iter()
            .take_while(|st| st.active)
            .cloned()
            .collect();
        // a fast path on a shader whose first stage was dropped (no image)
        // would index a missing stage
        if sh.stages.is_empty()
            && matches!(
                sh.optimal_stage_iterator,
                StageIterator::VertexLitTexture | StageIterator::LightmappedMultitexture
            )
        {
            sh.optimal_stage_iterator = StageIterator::Generic;
        }
        let hash = generate_hash_value(&sh.name, SHADER_FILE_HASH_SIZE);
        self.tr.shaders.push(sh);
        self.tr.sorted_shaders.push(index);
        self.sort_new_shader();
        self.shader_mod.hash_table[hash].push(index);
        index
    }

    /// `FinishShader`: fills in the derived information of the work
    /// shader and makes it permanent.
    ///
    /// ioq3 fix: removing a disabled `detail` stage (`r_detailtextures 0`)
    /// shifts the remaining stages down and processes the one moved into
    /// place (1.32 skipped it and dropped the stage after it).
    fn finish_shader(&mut self, w: &mut Work) -> ShaderIndex {
        let mut has_lightmap_stage = false;

        if w.sh.is_sky {
            w.sh.sort = sort::SS_ENVIRONMENT;
        }
        if w.sh.polygon_offset && w.sh.sort == 0.0 {
            w.sh.sort = sort::SS_DECAL;
        }

        // set appropriate stage information
        let detail_textures = self.cvars.r_detail_textures.integer() != 0;
        let mut stage = 0;
        while stage < MAX_SHADER_STAGES {
            if !w.stages[stage].active {
                break;
            }
            // check for a missing texture
            if w.stages[stage].bundle[0].image[0].is_none() {
                com_printf!("Shader {} has a stage with no image\n", w.sh.name);
                w.stages[stage].active = false;
                stage += 1;
                continue;
            }
            // ditch this stage if it's detail and detail textures are off
            if w.stages[stage].is_detail && !detail_textures {
                w.stages[stage..].rotate_left(1);
                w.stages[MAX_SHADER_STAGES - 1] = ShaderStage::default();
                continue;
            }

            let stage0_blend = w.stages[0].state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS);
            let st = &mut w.stages[stage];
            // default texture coordinate generation
            if st.bundle[0].is_lightmap {
                if st.bundle[0].tc_gen == TexCoordGen::Bad {
                    st.bundle[0].tc_gen = TexCoordGen::Lightmap;
                }
                has_lightmap_stage = true;
            } else if st.bundle[0].tc_gen == TexCoordGen::Bad {
                st.bundle[0].tc_gen = TexCoordGen::Texture;
            }

            // determine sort order and fog color adjustment
            if st.state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) != 0 && stage0_blend != 0 {
                let src = st.state_bits & GLS_SRCBLEND_BITS;
                let dst = st.state_bits & GLS_DSTBLEND_BITS;
                // fog color adjustment only works for blend modes whose
                // contribution approaches 0 as the modulate values do
                if (src == GLS_SRCBLEND_ONE && dst == GLS_DSTBLEND_ONE)
                    || (src == GLS_SRCBLEND_ZERO && dst == GLS_DSTBLEND_ONE_MINUS_SRC_COLOR)
                {
                    // modulate, additive
                    st.adjust_colors_for_fog = Acff::ModulateRgb;
                } else if src == GLS_SRCBLEND_SRC_ALPHA && dst == GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA {
                    // strict blend
                    st.adjust_colors_for_fog = Acff::ModulateAlpha;
                } else if src == GLS_SRCBLEND_ONE && dst == GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA {
                    // premultiplied alpha
                    st.adjust_colors_for_fog = Acff::ModulateRgba;
                }
                // don't screw with sort order if this is a portal or
                // environment
                if w.sh.sort == 0.0 {
                    // see through item, like a grill or grate
                    w.sh.sort = if st.state_bits & GLS_DEPTHMASK_TRUE != 0 {
                        sort::SS_SEE_THROUGH
                    } else {
                        sort::SS_BLEND0
                    };
                }
            }
            stage += 1;
        }

        // opaque alpha tested shaders that have later blend passes may need
        // a manual sort
        if w.sh.sort == 0.0 {
            w.sh.sort = sort::SS_OPAQUE;
        }

        // in r_vertexLight mode, never use a lightmap texture
        if stage > 1
            && ((self.cvars.r_vertex_light.integer() != 0 && self.cvars.r_ui_full_screen.integer() == 0)
                || self.gl_config.hardware_type == GLHW_PERMEDIA2)
        {
            vertex_lighting_collapse(w);
            stage = 1;
            has_lightmap_stage = false;
        }

        // look for multitexture potential
        if stage > 1 && self.collapse_multitexture(w) {
            stage -= 1;
        }

        if w.sh.lightmap_index >= 0 && !has_lightmap_stage {
            com_dprintf!("WARNING: shader '{}' has lightmap but no lightmap stage!\n", w.sh.name);
            w.sh.lightmap_index = LIGHTMAP_NONE;
        }

        // compute number of passes
        w.sh.num_unfogged_passes = stage;
        // fogonly shaders don't have any normal passes (1.32 also gives
        // stage-less skies this sort; ioq3 doesn't)
        if stage == 0 {
            w.sh.sort = sort::SS_FOG;
        }

        self.compute_stage_iterator_func(w);
        self.generate_permanent_shader(w)
    }

    /// `FindShaderInShaderText`: the byte offset in `shader_text` just
    /// after the name of the shader definition `shadername`.
    ///
    /// The hash table indexes every top-level name of the text (ioq3
    /// builds it over the whole text), so the linear scan C falls back to
    /// could never find anything more and is left out.
    pub(crate) fn find_shader_in_shader_text(&self, shadername: &str) -> Option<usize> {
        let text = &self.shader_mod.shader_text;
        let hash = generate_hash_value(shadername, MAX_SHADERTEXT_HASH);
        for &off in &self.shader_mod.text_hash[hash] {
            let mut p = Parser::new("", &text[off..]);
            let token = p.parse_ext(true);
            if eq_nocase(token, shadername) {
                return Some(p.position().map_or(text.len(), |q| off + q));
            }
        }
        None
    }

    /// The loaded shader named `stripped` (case-insensitive) for which
    /// `accept` holds, newest first.
    fn find_loaded_shader(&self, stripped: &str, accept: impl Fn(&Shader) -> bool) -> Option<ShaderIndex> {
        let hash = generate_hash_value(stripped, SHADER_FILE_HASH_SIZE);
        self.shader_mod.hash_table[hash]
            .iter()
            .rev()
            .copied()
            .find(|&i| accept(&self.tr.shaders[i]) && eq_nocase(&self.tr.shaders[i].name, stripped))
    }

    /// The implicit stages of an image-only shader (the
    /// `shader.lightmapIndex` cases of `R_FindShader` and
    /// `RE_RegisterShaderFromImage`).
    fn default_stages(&self, w: &mut Work, image: ImageIndex) {
        let lm = w.sh.lightmap_index;
        let st = &mut w.stages;
        match lm {
            LIGHTMAP_NONE => {
                // dynamic colors at vertexes
                st[0].bundle[0].image[0] = Some(image);
                st[0].active = true;
                st[0].rgb_gen = ColorGen::LightingDiffuse;
                st[0].state_bits = GLS_DEFAULT;
            }
            LIGHTMAP_BY_VERTEX => {
                // explicit colors at vertexes
                st[0].bundle[0].image[0] = Some(image);
                st[0].active = true;
                st[0].rgb_gen = ColorGen::ExactVertex;
                st[0].alpha_gen = AlphaGen::Skip;
                st[0].state_bits = GLS_DEFAULT;
            }
            LIGHTMAP_2D => {
                // GUI elements
                st[0].bundle[0].image[0] = Some(image);
                st[0].active = true;
                st[0].rgb_gen = ColorGen::Vertex;
                st[0].alpha_gen = AlphaGen::Vertex;
                st[0].state_bits =
                    GLS_DEPTHTEST_DISABLE | GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA;
            }
            LIGHTMAP_WHITEIMAGE => {
                // fullbright level
                st[0].bundle[0].image[0] = Some(self.tr.white_image);
                st[0].active = true;
                st[0].rgb_gen = ColorGen::IdentityLighting;
                st[0].state_bits = GLS_DEFAULT;

                st[1].bundle[0].image[0] = Some(image);
                st[1].active = true;
                st[1].rgb_gen = ColorGen::Identity;
                st[1].state_bits |= GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO;
            }
            _ => {
                // two pass lightmap (lightmaps are scaled on creation for
                // identitylight)
                st[0].bundle[0].image[0] =
                    Some(self.tr.lightmaps.get(lm as usize).copied().unwrap_or(self.tr.white_image));
                st[0].bundle[0].is_lightmap = true;
                st[0].active = true;
                st[0].rgb_gen = ColorGen::Identity;
                st[0].state_bits = GLS_DEFAULT;

                st[1].bundle[0].image[0] = Some(image);
                st[1].active = true;
                st[1].rgb_gen = ColorGen::Identity;
                st[1].state_bits |= GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO;
            }
        }
    }

    /// `RE_RegisterShaderLightMap`: a shader handle (0 = default shader if
    /// it failed).
    pub fn re_register_shader_light_map(
        &mut self,
        com: &mut Common,
        name: &str,
        lightmap_index: i32,
    ) -> Q3Result<i32> {
        self.register_shader(com, name, lightmap_index, true)
    }

    /// `RE_RegisterShader`: a shader for 2D or entity use
    /// (`LIGHTMAP_2D`, raw images mipmapped).
    pub fn re_register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.register_shader(com, name, LIGHTMAP_2D, true)
    }

    /// `RE_RegisterShaderNoMip`: for 2D graphics (no mipmaps, no picmip).
    pub fn re_register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.register_shader(com, name, LIGHTMAP_2D, false)
    }

    /// The common body of the `RE_RegisterShader*` functions: 0 if the
    /// shader failed to load (R_FindShader still keeps the name, so it
    /// isn't looked for again).
    fn register_shader(
        &mut self,
        com: &mut Common,
        name: &str,
        lightmap_index: i32,
        mip_raw_image: bool,
    ) -> Q3Result<i32> {
        if name.len() >= MAX_QPATH {
            com_printf!("Shader name exceeds MAX_QPATH\n");
            return Ok(0);
        }
        let sh = self.r_find_shader(com, name, lightmap_index, mip_raw_image)?;
        if self.tr.shaders[sh].default_shader {
            return Ok(0);
        }
        Ok(sh as i32)
    }

    /// `RE_RegisterShaderFromImage`: a shader for an already created image
    /// (fonts).
    ///
    /// ioq3 fix: a lightmap index without a lightmap becomes
    /// `LIGHTMAP_WHITEIMAGE`.
    pub fn re_register_shader_from_image(
        &mut self,
        name: &str,
        lightmap_index: i32,
        image: ImageIndex,
        mip_raw_image: bool,
    ) -> Q3Result<i32> {
        let _ = mip_raw_image;
        let mut lightmap_index = lightmap_index;
        if lightmap_index >= self.tr.lightmaps.len() as i32 {
            lightmap_index = LIGHTMAP_WHITEIMAGE;
        }
        // (C hashes and compares the name as given, extension included)
        let hash = generate_hash_value(name, SHADER_FILE_HASH_SIZE);
        if let Some(&sh) = self.shader_mod.hash_table[hash].iter().rev().find(|&&i| {
            let s = &self.tr.shaders[i];
            (s.lightmap_index == lightmap_index || s.default_shader) && eq_nocase(&s.name, name)
        }) {
            return Ok(sh as i32);
        }
        let mut w = Work::new(truncate(name, MAX_QPATH - 1), lightmap_index);
        self.default_stages(&mut w, image);
        Ok(self.finish_shader(&mut w) as i32)
    }

    /// `R_FindShader`: finds or creates (from the scripts, or from an image
    /// file of that name) the shader for `name` and `lightmap_index`.
    ///
    /// Always returns a valid shader, possibly a default shader (which
    /// keeps the name so it isn't looked for again). Image-only shaders
    /// get implicit stages: diffuse lighting (`LIGHTMAP_NONE`), vertex
    /// colors (`LIGHTMAP_BY_VERTEX`), 2D blending (`LIGHTMAP_2D`), or a
    /// lightmap pass.
    ///
    /// ioq3 fixes: lightmap indexes below `LIGHTMAP_2D` are vertex lit
    /// with a warning (1.32 indexed `tr.lightmaps` with them); names are
    /// limited to `MAX_QPATH` (`COM_StripExtension` overflowed).
    pub fn r_find_shader(
        &mut self,
        com: &mut Common,
        name: &str,
        lightmap_index: i32,
        mip_raw_image: bool,
    ) -> Q3Result<ShaderIndex> {
        if name.is_empty() {
            return Ok(self.tr.default_shader);
        }

        // use (fullbright) vertex lighting if the bsp file doesn't have
        // lightmaps
        let mut lightmap_index = lightmap_index;
        if lightmap_index >= 0 && lightmap_index >= self.tr.lightmaps.len() as i32 {
            lightmap_index = LIGHTMAP_BY_VERTEX;
        } else if lightmap_index < LIGHTMAP_2D {
            com_printf!("WARNING: shader '{name}' has invalid lightmap index of {lightmap_index}\n");
            lightmap_index = LIGHTMAP_BY_VERTEX;
        }

        let stripped = truncate(strip_extension(name), MAX_QPATH - 1).to_owned();

        // see if the shader is already loaded (a default shader matches any
        // lightmap index, so a missing name isn't looked for again)
        if let Some(sh) =
            self.find_loaded_shader(&stripped, |s| s.lightmap_index == lightmap_index || s.default_shader)
        {
            return Ok(sh);
        }

        let mut w = Work::new(&stripped, lightmap_index);

        // attempt to define the shader from an explicit script
        if let Some(off) = self.find_shader_in_shader_text(&stripped) {
            if self.cvars.r_print_shaders.integer() != 0 {
                com_printf!("*SHADER* {name}\n");
            }
            let text = Rc::clone(&self.shader_mod.shader_text);
            let mut p = Parser::new(&stripped, &text[off..]);
            if !self.parse_shader(com, &mut w, &mut p)? {
                // had errors, so use the default shader
                w.sh.default_shader = true;
            }
            return Ok(self.finish_shader(&mut w));
        }

        // not in the scripts: look for a single image file
        let file_name = default_extension(truncate(name, MAX_QPATH - 1), ".tga");
        let wrap = if mip_raw_image { GL_REPEAT } else { GL_CLAMP };
        let Some(image) = self.r_find_image_file(com, &file_name, mip_raw_image, mip_raw_image, wrap)? else {
            com_dprintf!("Couldn't find image for shader {name}\n");
            w.sh.default_shader = true;
            return Ok(self.finish_shader(&mut w));
        };

        // create the default shading commands
        self.default_stages(&mut w, image);
        Ok(self.finish_shader(&mut w))
    }

    /// `R_GetShaderByHandle`: bad handles warn and give the default shader.
    pub fn r_get_shader_by_handle(&self, h_shader: i32) -> ShaderIndex {
        if h_shader < 0 || h_shader as usize >= self.tr.shaders.len() {
            com_printf!("R_GetShaderByHandle: out of range hShader '{h_shader}'\n");
            return self.tr.default_shader;
        }
        h_shader as usize
    }

    /// `R_FindShaderByName`: an already loaded shader, or the default
    /// shader.
    pub fn r_find_shader_by_name(&self, name: &str) -> ShaderIndex {
        if name.is_empty() {
            return self.tr.default_shader;
        }
        let stripped = truncate(strip_extension(name), MAX_QPATH - 1);
        self.find_loaded_shader(stripped, |_| true).unwrap_or(self.tr.default_shader)
    }

    /// `R_InitShaders`: clears the shaders, creates the internal ones and
    /// scans scripts/*.shader (`ScanAndLoadShaderFiles`).
    pub fn r_init_shaders(&mut self, com: &mut Common) -> Q3Result<()> {
        com_printf!("Initializing Shaders\n");
        for chain in &mut self.shader_mod.hash_table {
            chain.clear();
        }
        self.create_internal_shaders();
        self.scan_and_load_shader_files(com)?;
        self.create_external_shaders(com)
    }

    /// `CreateInternalShaders`: the default shader and the stencil shadow
    /// marker (which, as in C, is built from the default shader's state).
    fn create_internal_shaders(&mut self) {
        self.tr.shaders.clear();
        self.tr.sorted_shaders.clear();

        let mut w = Work::new("<default>", LIGHTMAP_NONE);
        // C clears the "needs" flags here (no R_FindShader setup)
        w.sh.needs_normal = false;
        w.sh.needs_st1 = false;
        w.sh.needs_st2 = false;
        w.sh.needs_color = false;
        w.stages[0].bundle[0].image[0] = Some(self.tr.default_image);
        w.stages[0].active = true;
        w.stages[0].state_bits = GLS_DEFAULT;
        self.tr.default_shader = self.finish_shader(&mut w);

        // the shadow shader is just a marker
        w.sh.name = "<stencil shadow>".to_owned();
        w.sh.sort = sort::SS_STENCIL_SHADOW;
        self.tr.shadow_shader = self.finish_shader(&mut w);
    }

    /// `CreateExternalShaders`.
    fn create_external_shaders(&mut self, com: &mut Common) -> Q3Result<()> {
        self.tr.projection_shadow_shader = self.r_find_shader(com, "projectionShadow", LIGHTMAP_NONE, true)?;
        self.tr.flare_shader = self.r_find_shader(com, "flareShader", LIGHTMAP_NONE, true)?;
        self.tr.sun_shader = self.r_find_shader(com, "sun", LIGHTMAP_NONE, true)?;
        Ok(())
    }

    /// `ScanAndLoadShaderFiles`: loads all scripts/*.shader files into one
    /// text block (in reverse listing order, so later paks' files come
    /// first) and hashes the shader names in it.
    ///
    /// ioq3 fix: a file whose shaders lack an opening or closing brace is
    /// ignored with a warning (1.32 let it swallow the following files).
    pub fn scan_and_load_shader_files(&mut self, com: &mut Common) -> Q3Result<()> {
        let mut files = com.fs.list_files("scripts", ".shader");
        if files.is_empty() {
            com_printf!("WARNING: no shader files found\n");
            return Ok(());
        }
        files.truncate(MAX_SHADER_FILES);

        let mut buffers: Vec<Option<String>> = Vec::with_capacity(files.len());
        for f in &files {
            let filename = format!("scripts/{f}");
            com_dprintf!("...loading '{filename}'\n");
            let Some(text) = com.fs.read_text(&filename) else {
                drop_error!("Couldn't load {filename}");
            };
            buffers.push(check_shader_file(&filename, &text).then_some(text));
        }

        let mut all = String::with_capacity(buffers.iter().flatten().map(|b| b.len() + 1).sum());
        for b in buffers.iter().rev().flatten() {
            all.push_str(b);
            all.push('\n');
        }
        let text: Rc<str> = Rc::from(compress(&all));

        let mut text_hash = vec![Vec::new(); MAX_SHADERTEXT_HASH];
        let mut p = Parser::new("shaders", &text);
        while let Some(oldp) = p.position() {
            let token = p.parse_ext(true);
            if token.is_empty() {
                break;
            }
            text_hash[generate_hash_value(token, MAX_SHADERTEXT_HASH)].push(oldp);
            skip_braced_section(&mut p, 0);
        }

        self.shader_mod.shader_text = text;
        self.shader_mod.text_hash = text_hash;
        Ok(())
    }

    /// `R_ShaderList_f` (`shaderlist`), in creation order.
    pub fn r_shader_list_f(&self) {
        self.r_shader_list(false);
    }

    /// `R_ShaderList_f`; `sorted` (C: any argument) lists in sort order.
    pub fn r_shader_list(&self, sorted: bool) {
        com_printf!("-----------------------\n");
        for i in 0..self.tr.shaders.len() {
            let sh = &self.tr.shaders[if sorted { self.tr.sorted_shaders[i] } else { i }];
            let mut line = format!("{} ", sh.num_unfogged_passes);
            line.push_str(if sh.lightmap_index >= 0 { "L " } else { "  " });
            line.push_str(match sh.multitexture_env {
                GL_ADD => "MT(a) ",
                GL_MODULATE => "MT(m) ",
                GL_DECAL => "MT(d) ",
                _ => "      ",
            });
            line.push_str(if sh.explicitly_defined { "E " } else { "  " });
            line.push_str(match sh.optimal_stage_iterator {
                StageIterator::Generic => "gen ",
                StageIterator::Sky => "sky ",
                StageIterator::LightmappedMultitexture => "lmmt",
                StageIterator::VertexLitTexture => "vlt ",
            });
            if sh.default_shader {
                com_printf!("{line}: {} (DEFAULTED)\n", sh.name);
            } else {
                com_printf!("{line}: {}\n", sh.name);
            }
        }
        com_printf!("{} total shaders\n", self.tr.shaders.len());
        com_printf!("------------------\n");
    }

    /// `R_RemapShader`: makes every shader named `old_shader` draw as
    /// `new_shader` from `time_offset`.
    pub fn r_remap_shader(
        &mut self,
        com: &mut Common,
        old_shader: &str,
        new_shader: &str,
        time_offset: &str,
    ) -> Q3Result<()> {
        let mut sh = self.r_find_shader_by_name(old_shader);
        if sh == self.tr.default_shader {
            let h = self.re_register_shader_light_map(com, old_shader, 0)?;
            sh = self.r_get_shader_by_handle(h);
        }
        if sh == self.tr.default_shader {
            com_printf!("WARNING: R_RemapShader: shader {old_shader} not found\n");
            return Ok(());
        }

        let mut sh2 = self.r_find_shader_by_name(new_shader);
        if sh2 == self.tr.default_shader {
            let h = self.re_register_shader_light_map(com, new_shader, 0)?;
            sh2 = self.r_get_shader_by_handle(h);
        }
        if sh2 == self.tr.default_shader {
            com_printf!("WARNING: R_RemapShader: new shader {new_shader} not found\n");
            return Ok(());
        }

        // remap all the shaders with the given name, even though they
        // might have different lightmaps
        let stripped = truncate(strip_extension(old_shader), MAX_QPATH - 1);
        let hash = generate_hash_value(stripped, SHADER_FILE_HASH_SIZE);
        for &i in &self.shader_mod.hash_table[hash] {
            let s = &mut self.tr.shaders[i];
            if eq_nocase(&s.name, stripped) {
                s.remapped_shader = if i != sh2 { Some(sh2) } else { None };
            }
        }
        self.tr.shaders[sh2].time_offset = atof(time_offset);
        Ok(())
    }
}

/// `(unsigned char)` of a float, as the x86 C conversion (through int).
fn float_to_byte(f: f32) -> u8 {
    f as i32 as u8
}

/// `VectorNormalize` (float math, `sqrt` in double).
fn vector_normalize(v: &mut Vec3) {
    let length = ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) as f64).sqrt() as f32;
    if length != 0.0 {
        let ilength = 1.0 / length;
        for i in 0..3 {
            v[i] *= ilength;
        }
    }
}

/// ioq3's per-file check in `ScanAndLoadShaderFiles`: every shader name
/// must be followed by a `{` and its closing brace. Warns and returns false
/// for a broken file.
fn check_shader_file(filename: &str, text: &str) -> bool {
    let mut p = Parser::new(filename, text);
    loop {
        let token = p.parse_ext(true);
        if token.is_empty() {
            return true;
        }
        let shader_name = truncate(token, MAX_QPATH - 1).to_owned();
        let shader_line = p.lines + 1;
        let token = p.parse_ext(true);
        if token != "{" {
            let mut msg = format!(
                "WARNING: Ignoring shader file {filename}. Shader \"{shader_name}\" on line {shader_line} missing opening brace"
            );
            if !token.is_empty() {
                msg.push_str(&format!(" (found \"{token}\" on line {})", p.lines + 1));
            }
            com_printf!("{msg}.\n");
            return false;
        }
        if !skip_braced_section(&mut p, 1) {
            com_printf!(
                "WARNING: Ignoring shader file {filename}. Shader \"{shader_name}\" on line {shader_line} missing closing brace.\n"
            );
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::path::Path;

    use q3_common::cvar::Cvars;
    use q3_common::fs::{FileSystem, FsConfig};

    use super::*;
    use crate::glimp::{ContextInfo, GlWindow, VideoMode};

    /// A window that never creates a context (CPU-side tests only).
    struct NoWindow;

    impl GlWindow for NoWindow {
        fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (640, 480)
        }
        fn get_proc_address(&self, _name: &str) -> *const c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    /// A file system over `base` (holding `baseq3/`).
    fn common_at(base: &Path) -> Option<Common> {
        let mut cvars = Cvars::new();
        let path = base.to_string_lossy().into_owned();
        let cfg = FsConfig { base_path: path.clone(), home_path: path };
        let fs = FileSystem::new(&mut cvars, &cfg).ok()?;
        Some(Common::new(cvars, fs))
    }

    /// The retail file system, `None` without the test data.
    fn retail_common() -> Option<Common> {
        let build = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
        if !build.join("baseq3/pak0.pk3").is_file() {
            return None;
        }
        common_at(&build)
    }

    /// A headless renderer with its cvars registered in `com`, the
    /// built-in images and the shaders initialized.
    fn renderer(com: &mut Common) -> TrRenderer {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.cvars = RendererCvars::register(&mut com.cvars);
        r.r_init_fog_table();
        r.r_init_images(com).unwrap();
        r.r_init_shaders(com).unwrap();
        r
    }

    /// A temporary game directory holding `files` below `baseq3/`.
    fn temp_base(name: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("q3-renderer-shader-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, data) in files {
            let p = dir.join("baseq3").join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }
        std::fs::write(dir.join("baseq3/default.cfg"), "").unwrap();
        dir
    }

    /// A 2x2 24 bit TGA.
    fn tga() -> Vec<u8> {
        let mut v = vec![0u8; 18];
        v[2] = 2;
        v[12] = 2;
        v[14] = 2;
        v[16] = 24;
        v.extend_from_slice(&[0; 12]);
        v
    }

    #[test]
    fn hash_values() {
        assert_eq!(generate_hash_value("Textures/A.tga", 1024), generate_hash_value("textures/a", 1024));
        assert!(generate_hash_value("models/mapobjects/x", MAX_SHADERTEXT_HASH) < MAX_SHADERTEXT_HASH);
        assert_eq!(atof64("1e2x"), 100.0);
        assert_eq!(atof("-.5"), -0.5);
    }

    #[test]
    fn synthetic_scripts() {
        let script = b"
textures/test/multi
{
    qer_editorimage textures/test/a.tga
    surfaceparm nolightmap
    surfaceparm water
    cull none
    deformVertexes wave 64 sin 0 2 0 0.5
    deformVertexes text3
    {
        map $lightmap
        rgbGen identity
    }
    {
        map textures/test/a.tga
        blendFunc GL_DST_COLOR GL_ZERO
        rgbGen identity
        tcMod scroll 0.5 -1
        tcMod turb 0 .1 0 1
    }
}
textures/test/blend
{
    sort additive
    {
        animMap 4 textures/test/a.tga textures/test/a.tga
        blendfunc add
        alphaGen const 0.5
        rgbGen const ( 1 0.5 0 )
        tcGen vector ( 1 0 0 ) ( 0 1 0 )
    }
}
textures/test/bad
{
    {
        map textures/test/missing.tga
    }
}
textures/test/fog
{
    surfaceparm fog
    fogparms ( 0.5 0.25 0 ) 512
}
textures/test/sunsky
{
    qer_editorimage textures/test/a.tga
    surfaceparm noimpact
    surfaceparm nolightmap
    q3map_globaltexture
    q3map_lightsubdivide 256
    q3map_surfacelight 400
    surfaceparm sky
    q3map_sun	1 1 0.5 85 220 40
    skyparms - 512 -
    {
        map textures/test/a.tga
        tcMod scroll 0.05 0.06
    }
}
";
        // a broken file is ignored without hurting the others
        let broken = b"textures/broken/x\n{\n  {\n map foo.tga\n }\n";
        let base = temp_base(
            "synth",
            &[
                ("scripts/test.shader", script),
                ("scripts/zz_broken.shader", broken),
                ("textures/test/a.tga", &tga()),
                ("gfx/plain.tga", &tga()),
            ],
        );
        let Some(mut com) = common_at(&base) else { return };
        let mut r = renderer(&mut com);
        assert_eq!(r.tr.shaders[r.tr.default_shader].name, "<default>");
        assert_eq!(r.tr.shaders[r.tr.shadow_shader].sort, sort::SS_STENCIL_SHADOW);
        assert!(r.find_shader_in_shader_text("textures/broken/x").is_none());

        let h = r.r_find_shader(&mut com, "textures/test/multi", 3, true).unwrap();
        let sh = r.tr.shaders[h].clone();
        assert!(sh.explicitly_defined && !sh.default_shader);
        // no lightmaps loaded: vertex lighting, and the lightmap stage is
        // the white image
        assert_eq!(sh.lightmap_index, LIGHTMAP_BY_VERTEX);
        assert_eq!(sh.stages.len(), 2);
        assert_eq!(sh.stages[0].bundle[0].image[0], Some(r.tr.white_image));
        assert_eq!(sh.stages[0].bundle[0].tc_gen, TexCoordGen::Lightmap);
        assert_eq!(sh.stages[1].state_bits, GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO);
        assert_eq!(sh.stages[1].bundle[0].tex_mods.len(), 2);
        assert_eq!(sh.stages[1].bundle[0].tex_mods[0].kind, TexMod::Scroll);
        assert_eq!(sh.stages[1].bundle[0].tex_mods[0].scroll, [0.5, -1.0]);
        assert_eq!(sh.stages[1].bundle[0].tex_mods[1].kind, TexMod::Turbulent);
        assert_eq!(sh.cull_type, CullType::TwoSided);
        assert_eq!(sh.surface_flags, SURF_NOLIGHTMAP);
        assert_eq!(sh.content_flags, CONTENTS_WATER);
        assert_eq!(sh.deforms.len(), 2);
        assert_eq!(sh.deforms[0].deformation, Deform::Wave);
        assert_eq!(sh.deforms[0].deformation_spread, (1.0f64 / 64.0) as f32);
        assert_eq!(sh.deforms[0].deformation_wave.frequency, 0.5);
        assert_eq!(sh.deforms[1].deformation, Deform::Text(3));
        assert_eq!(sh.sort, sort::SS_OPAQUE);
        assert_eq!(sh.fog_pass, FogPass::Equal);
        // found again, with any case and extension
        assert_eq!(r.r_find_shader(&mut com, "Textures/Test/Multi.tga", 3, true).unwrap(), h);

        let h = r.r_find_shader(&mut com, "textures/test/blend", LIGHTMAP_NONE, true).unwrap();
        let sh = &r.tr.shaders[h];
        let st = &sh.stages[0];
        assert_eq!(sh.sort, sort::SS_BLEND1);
        assert_eq!(st.bundle[0].num_image_animations, 2);
        assert_eq!(st.bundle[0].image_animation_speed, 4.0);
        assert_eq!(st.state_bits, GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE);
        assert_eq!(st.alpha_gen, AlphaGen::Const);
        assert_eq!(st.constant_color, [255, 127, 0, 127]);
        assert_eq!(st.bundle[0].tc_gen, TexCoordGen::Vector);
        assert_eq!(st.bundle[0].tc_gen_vectors[1], Vec3([0.0, 1.0, 0.0]));
        assert_eq!(st.adjust_colors_for_fog, Acff::ModulateRgb);

        // a missing image makes a default shader that keeps its name
        assert_eq!(r.re_register_shader(&mut com, "textures/test/bad").unwrap(), 0);
        let bad = r.r_find_shader_by_name("textures/test/bad");
        assert!(r.tr.shaders[bad].default_shader);
        let n = r.tr.shaders.len();
        assert_eq!(r.re_register_shader(&mut com, "textures/test/bad").unwrap(), 0);
        assert_eq!(r.tr.shaders.len(), n);

        // q3map_sun, as in retail's toxicskytim_dm8 (q3dm7): the normalized
        // colour times the intensity, and the direction towards the sun
        assert_eq!(r.tr.shaders[r.r_find_shader_by_name("textures/test/blend")].sun, None);
        let h = r.r_find_shader(&mut com, "textures/test/sunsky", LIGHTMAP_NONE, true).unwrap();
        let sky = &r.tr.shaders[h];
        assert!(sky.is_sky);
        let sun = sky.sun.expect("q3map_sun");
        let n = 85.0 / 1.5f32;
        assert!((sun.light - Vec3::new(n, n, 0.5 * n)).length() < 1e-3, "{:?}", sun.light);
        let (a, b) = (220f32.to_radians(), 40f32.to_radians());
        assert!((sun.direction - Vec3::new(a.cos() * b.cos(), a.sin() * b.cos(), b.sin())).length() < 1e-5, "{:?}", sun.direction);
        assert!((sun.direction.length() - 1.0).abs() < 1e-5);
        // the global of the C renderer is still set
        assert_eq!(r.tr.sun_direction, sun.direction);
        // the rest of the shader parsed as before
        assert_eq!(sky.sky.cloud_height, 512.0);
        assert_eq!(sky.stages.len(), 1);

        let h = r.r_find_shader(&mut com, "textures/test/fog", LIGHTMAP_NONE, true).unwrap();
        let sh = &r.tr.shaders[h];
        assert!(sh.stages.is_empty());
        assert_eq!(sh.sort, sort::SS_FOG);
        assert_eq!(sh.fog_pass, FogPass::Le);
        assert_eq!(sh.fog_parms.color, Vec3([0.5, 0.25, 0.0]));
        assert_eq!(sh.fog_parms.depth_for_opaque, 512.0);

        // image-only shaders
        let h = r.re_register_shader_no_mip(&mut com, "gfx/plain").unwrap() as usize;
        let sh = &r.tr.shaders[h];
        assert_eq!(sh.stages[0].rgb_gen, ColorGen::Vertex);
        assert_eq!(sh.sort, sort::SS_BLEND0);
        let img = sh.stages[0].bundle[0].image[0].unwrap();
        assert_eq!(r.tr.images[img].name, "gfx/plain.tga");
        assert!(!r.tr.images[img].mipmap);
        assert_eq!(r.tr.images[img].wrap_clamp_mode, GL_CLAMP);
        let h2 = r.r_find_shader(&mut com, "gfx/plain", LIGHTMAP_NONE, true).unwrap();
        assert_ne!(h2, h);
        assert_eq!(r.tr.shaders[h2].stages[0].rgb_gen, ColorGen::LightingDiffuse);
        assert_eq!(r.tr.shaders[h2].optimal_stage_iterator, StageIterator::Generic);

        // sorted order is by sort key
        for w in r.tr.sorted_shaders.windows(2) {
            assert!(r.tr.shaders[w[0]].sort <= r.tr.shaders[w[1]].sort);
        }
        for (i, &s) in r.tr.sorted_shaders.iter().enumerate() {
            assert_eq!(r.tr.shaders[s].sorted_index, i);
        }

        // remapping
        r.r_remap_shader(&mut com, "textures/test/multi", "textures/test/blend", "1.5").unwrap();
        let multi = r.r_find_shader_by_name("textures/test/multi");
        let blend = r.r_find_shader_by_name("textures/test/blend");
        assert_eq!(r.tr.shaders[multi].remapped_shader, Some(blend));
        assert_eq!(r.tr.shaders[blend].time_offset, 1.5);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sort_fixes_queued_draw_surfaces() {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.back_end_data = BackEndData::new(1, 1);
        for (i, s) in [3.0, 9.0].into_iter().enumerate() {
            let mut w = Work::new(&format!("s{i}"), LIGHTMAP_NONE);
            w.sh.sort = s;
            r.generate_permanent_shader(&w);
        }
        let key = |sorted: u32, ent: u32| (sorted << QSORT_SHADERNUM_SHIFT) | (ent << QSORT_ENTITYNUM_SHIFT) | 5;
        r.back_end_data.draw_surfs[0].sort = key(0, 7);
        r.back_end_data.draw_surfs[1].sort = key(1, 7);
        r.back_end_data.commands.cmds.push(RenderCommand::DrawSurfs {
            refdef: Box::default(),
            view_parms: Box::default(),
            first_draw_surf: 0,
            num_draw_surfs: 2,
        });
        // a shader sorting between the two shifts the second one
        let mut w = Work::new("mid", LIGHTMAP_NONE);
        w.sh.sort = 5.0;
        let mid = r.generate_permanent_shader(&w);
        assert_eq!(r.tr.shaders[mid].sorted_index, 1);
        assert_eq!(r.tr.sorted_shaders, vec![0, 2, 1]);
        assert_eq!(r.tr.shaders[1].sorted_index, 2);
        assert_eq!(r.back_end_data.draw_surfs[0].sort, key(0, 7));
        assert_eq!(r.back_end_data.draw_surfs[1].sort, key(2, 7));
    }

    #[test]
    fn retail_shaders_parse() {
        let Some(mut com) = retail_common() else { return };
        let mut r = renderer(&mut com);
        assert!(r.shader_mod.shader_text.len() > 100_000);
        assert!(!r.tr.shaders[r.tr.flare_shader].default_shader);
        assert!(!r.tr.shaders[r.tr.projection_shadow_shader].default_shader);

        // every shader name in the scripts, the way the game asks for them
        let text = Rc::clone(&r.shader_mod.shader_text);
        let mut names = Vec::new();
        for chain in &r.shader_mod.text_hash {
            for &off in chain {
                let mut p = Parser::new("", &text[off..]);
                names.push(p.parse_ext(true).to_owned());
            }
        }
        assert!(names.len() > 1000, "{} shaders", names.len());

        let mut defaulted = Vec::new();
        for name in &names {
            let h = r.r_find_shader(&mut com, name, LIGHTMAP_NONE, true).unwrap();
            let sh = &r.tr.shaders[h];
            if sh.default_shader {
                defaulted.push(name.clone());
            } else {
                assert!(sh.explicitly_defined, "{name}");
                assert!(sh.sort > 0.0, "{name}");
                assert!(sh.stages.len() <= MAX_SHADER_STAGES);
            }
        }
        // many retail scripts are leftovers naming images that aren't in
        // the paks, or use keywords 1.32 rejects (`sky`, `fogonly`, ...):
        // those default, as with the C renderer
        assert!(defaulted.len() * 2 < names.len(), "{} defaulted: {defaulted:?}", defaulted.len());
        for name in ["textures/skies/toxicsky", "textures/sfx/flame1", "flareShader", "sun"] {
            let h = r.r_find_shader_by_name(name);
            assert!(!r.tr.shaders[h].default_shader, "{name}");
        }

        // the sky of q3dm17
        let h = r.r_find_shader(&mut com, "textures/skies/toxicsky", LIGHTMAP_NONE, true).unwrap();
        let sky = &r.tr.shaders[h];
        assert!(sky.is_sky);
        assert_eq!(sky.optimal_stage_iterator, StageIterator::Sky);
        assert_eq!(sky.sort, sort::SS_ENVIRONMENT);
        // its q3map_sun ("1 1 0.5 100 30 60")
        let sun = sky.sun.expect("toxicsky has a q3map_sun");
        assert!((sun.light.length() - 100.0).abs() < 1e-3);
        assert!((sun.direction[2] - 60f32.to_radians().sin()).abs() < 1e-5);
        // the sky of q3dm7, and a shader without a sun
        let h = r.r_find_shader(&mut com, "textures/skies/toxicskytim_dm8", LIGHTMAP_NONE, true).unwrap();
        assert!((r.tr.shaders[h].sun.expect("toxicskytim_dm8").direction[2] - 40f32.to_radians().sin()).abs() < 1e-5);
        let h = r.r_find_shader(&mut com, "textures/sfx/flame1", LIGHTMAP_NONE, true).unwrap();
        assert_eq!(r.tr.shaders[h].sun, None);

        // decoded textures: a .tga and a .jpg
        let img = r.r_load_image(&mut com, "gfx/2d/bigchars.tga").unwrap().unwrap();
        assert_eq!((img.width, img.height), (256, 256));
        assert_eq!(img.data.len(), 256 * 256 * 4);
        let img = r.r_load_image(&mut com, "env/space1_bk.jpg").unwrap().unwrap();
        assert!(img.width > 0 && img.height > 0);
        assert!(img.data.chunks(4).all(|p| p[3] == 255));
        // .tga falls back to .jpg
        let img2 = r.r_load_image(&mut com, "env/space1_bk.tga").unwrap().unwrap();
        assert_eq!(img2, img);
        assert!(r.r_load_image(&mut com, "gfx/2d/nonexistent.tga").unwrap().is_none());
    }
}
