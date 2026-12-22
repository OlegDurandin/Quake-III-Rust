// One Quake III shader stage: the programmable stand-in for the GL 1.x
// fixed-function path of `RB_IterateStagesGeneric` / `DrawMultitextured`
// (code/renderer/tr_shade.c) under `GL_State` (tr_backend.c).
//
// Everything per-pipeline is an override constant (see pipelines.rs), so
// each pipeline compiles to a branch-free fragment function:
//   TEX_ENV     0 = single texture (unit 0 GL_MODULATE only),
//               1 = GL_MODULATE, 2 = GL_ADD, 3 = GL_DECAL, 4 = GL_REPLACE
//               (the `GL_TexEnv` of texture unit 1);
//   ATEST       0 = none, 1 = GLS_ATEST_GT_0, 2 = GLS_ATEST_LT_80,
//               3 = GLS_ATEST_GE_80;
//   CLIP_PLANE  the portal user clip plane (`glClipPlane(GL_CLIP_PLANE0)`).

override TEX_ENV: u32 = 0u;
override ATEST: u32 = 0u;
override CLIP_PLANE: bool = false;

// Group 0, bound with a dynamic offset: one slot per entity (or per
// view for world surfaces). `modelview` is the GL modelview matrix
// (`or.modelMatrix`, s_flipMatrix included), `projection` the GL
// projection remapped to wgpu's 0..1 clip depth, `clip_plane` the portal
// plane in the same (GL eye) space as `modelview * position`.
struct DrawUniforms {
    modelview: mat4x4<f32>,
    projection: mat4x4<f32>,
    clip_plane: vec4<f32>,
    // our extension: x a self-lit stage's colour scale minus 1 (brighter
    // than white in the HDR scene, so that lamps and lava bloom; 0 for
    // the rest)
    emissive: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: DrawUniforms;

@group(1) @binding(0) var tex0: texture_2d<f32>;
@group(1) @binding(1) var samp0: sampler;
@group(1) @binding(2) var tex1: texture_2d<f32>;
@group(1) @binding(3) var samp1: sampler;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) tc0: vec2<f32>,
    @location(2) tc1: vec2<f32>,
    @location(3) color: vec4<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) tc0: vec2<f32>,
    @location(1) tc1: vec2<f32>,
    @location(2) color: vec4<f32>,
    // Signed distance to the portal plane in eye space. It is an affine
    // function of the vertex position, so perspective-correct
    // interpolation reproduces it exactly per fragment.
    @location(3) clip_dist: f32,
}

@vertex
fn vs_main(v: VsIn) -> VsOut {
    let eye = u.modelview * vec4<f32>(v.position, 1.0);
    var o: VsOut;
    o.clip_pos = u.projection * eye;
    o.tc0 = v.tc0;
    o.tc1 = v.tc1;
    o.color = v.color;
    o.clip_dist = dot(u.clip_plane, eye);
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    // Unit 0 is always GL_MODULATE against the primary (vertex) colour.
    let t0 = textureSample(tex0, samp0, i.tc0);
    var c = t0 * i.color;

    // Unit 1 combines with the previous unit's output (GL 1.3 table 3.22,
    // RGBA texture):
    //   MODULATE  Cv = Cp*Cs          Av = Ap*As
    //   ADD       Cv = Cp+Cs          Av = Ap*As
    //   DECAL     Cv = Cp*(1-As)+Cs*As Av = Ap
    //   REPLACE   Cv = Cs             Av = As
    // Each fixed-function texture stage clamps its output to [0, 1].
    if (TEX_ENV != 0u) {
        let t1 = textureSample(tex1, samp1, i.tc1);
        if (TEX_ENV == 1u) {
            c = c * t1;
        } else if (TEX_ENV == 2u) {
            c = vec4<f32>(c.rgb + t1.rgb, c.a * t1.a);
        } else if (TEX_ENV == 3u) {
            c = vec4<f32>(mix(c.rgb, t1.rgb, t1.a), c.a);
        } else {
            c = t1;
        }
    }
    c = clamp(c, vec4<f32>(0.0), vec4<f32>(1.0));

    // `glAlphaFunc`: the fragment survives when the test passes.
    if (ATEST == 1u) {
        if (!(c.a > 0.0)) { discard; }
    } else if (ATEST == 2u) {
        if (!(c.a < 0.5)) { discard; }
    } else if (ATEST == 3u) {
        if (!(c.a >= 0.5)) { discard; }
    }

    // GL keeps points with dot(plane, eye) >= 0.
    if (CLIP_PLANE) {
        if (i.clip_dist < 0.0) { discard; }
    }
    return vec4<f32>(c.rgb * (1.0 + u.emissive.x), c.a);
}
