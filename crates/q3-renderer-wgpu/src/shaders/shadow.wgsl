// The sun shadows of r_sunShadows (our extension; nothing like them in the
// C renderer). See shadowmap.rs for the design and the CPU mirror of the
// math, pipelines.rs for the pipelines.
//
// vs_caster / fs_caster: an entity model's batch into the depth-only sun
//   shadow map. The uniforms' modelview is the light's view-projection
//   times the entity's matrix (projection is the identity). fs_caster is
//   only used for alpha-tested stages (ATEST as in stage.wgsl).
// vs_receive / fs_receive: the modulating pass after a lightmapped stage
//   (MODE 1, world) or a model's diffuse stage (MODE 2): the colour on
//   screen is multiplied by 1 - (1 - lit) * amount, where lit is the
//   filtered shadow test and amount the sun's share of the light there.
//   The vertex carries the shadow map coordinates (light, computed on the
//   CPU: the projection is orthographic, so they interpolate exactly), and
//   for MODE 1 the sun's expected lightmap contribution and the light
//   grid's evidence of sun (tc1), for MODE 2 the amount (light_param).
//
// Override constants:
//   ATEST       0 = none, 1 = GLS_ATEST_GT_0, 2 = GLS_ATEST_LT_80,
//               3 = GLS_ATEST_GE_80 (casters)
//   MODE        1 = world receiver, 2 = model receiver
//   CLIP_PLANE  the portal clip plane, as in stage.wgsl (receivers)

override ATEST: u32 = 0u;
override MODE: u32 = 1u;
override CLIP_PLANE: bool = false;

// shadowmap::MAX_SHADOW, LIT_LOW, LIT_HIGH, DEPTH_BIAS, EDGE_FADE
const MAX_SHADOW: f32 = 0.85;
const LIT_LOW: f32 = 0.5;
const LIT_HIGH: f32 = 0.85;
const EDGE_FADE: f32 = 0.05;

struct DrawUniforms {
    modelview: mat4x4<f32>,
    projection: mat4x4<f32>,
    clip_plane: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: DrawUniforms;

@group(1) @binding(0) var tex0: texture_2d<f32>;
@group(1) @binding(1) var samp0: sampler;

@group(2) @binding(0) var shadow_map: texture_depth_2d;
@group(2) @binding(1) var shadow_samp: sampler_comparison;

// ---------------------------------------------------------------------------
// casters (StageVertex)
// ---------------------------------------------------------------------------

struct CasterIn {
    @location(0) position: vec3<f32>,
    @location(1) tc0: vec2<f32>,
    @location(3) color: vec4<f32>,
}

struct CasterOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) tc0: vec2<f32>,
    @location(1) alpha: f32,
}

@vertex
fn vs_caster(v: CasterIn) -> CasterOut {
    var o: CasterOut;
    o.clip_pos = u.projection * (u.modelview * vec4<f32>(v.position, 1.0));
    o.tc0 = v.tc0;
    o.alpha = v.color.a;
    return o;
}

@fragment
fn fs_caster(i: CasterOut) {
    let a = textureSample(tex0, samp0, i.tc0).a * i.alpha;
    if (ATEST == 1u) {
        if (!(a > 0.0)) { discard; }
    } else if (ATEST == 2u) {
        if (!(a < 0.5)) { discard; }
    } else if (ATEST == 3u) {
        if (!(a >= 0.5)) { discard; }
    }
}

// ---------------------------------------------------------------------------
// receivers (LitVertex)
// ---------------------------------------------------------------------------

struct ReceiveIn {
    @location(0) position: vec3<f32>,
    @location(1) tc0: vec2<f32>,
    @location(2) tc1: vec2<f32>,
    @location(4) light: vec3<f32>,
    @location(5) light_param: f32,
}

struct ReceiveOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) tc0: vec2<f32>,
    @location(1) tc1: vec2<f32>,
    @location(2) coord: vec3<f32>,
    @location(3) amount: f32,
    @location(4) clip_dist: f32,
}

@vertex
fn vs_receive(v: ReceiveIn) -> ReceiveOut {
    let eye = u.modelview * vec4<f32>(v.position, 1.0);
    var o: ReceiveOut;
    o.clip_pos = u.projection * eye;
    o.tc0 = v.tc0;
    o.tc1 = v.tc1;
    o.coord = v.light;
    o.amount = v.light_param;
    o.clip_dist = dot(u.clip_plane, eye);
    return o;
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

// shadowmap::world_sun_amount: `lm` the lightmap's luminance, `s` the sun's
// expected contribution to it, `g` the light grid's evidence of sun.
fn world_sun_amount(lm: f32, s: f32, g: f32) -> f32 {
    if (s <= 0.0) {
        return 0.0;
    }
    let lit_in_bake = smoothstep(LIT_LOW, LIT_HIGH, lm / s);
    let share = min(s / max(lm, 1e-4), 1.0);
    return clamp(g, 0.0, 1.0) * lit_in_bake * share;
}

// shadowmap::PCF_WEIGHTS: a 3x3 tent of bilinear comparisons, one texel
// apart (each tap is itself a 2x2 filtered comparison).
fn pcf(c: vec3<f32>) -> f32 {
    let texel = 1.0 / f32(textureDimensions(shadow_map).x);
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            sum += w * textureSampleCompareLevel(shadow_map, shadow_samp, c.xy + vec2<f32>(f32(x), f32(y)) * texel, c.z);
        }
    }
    return sum / 16.0;
}

@fragment
fn fs_receive(i: ReceiveOut) -> @location(0) vec4<f32> {
    let lm = textureSample(tex0, samp0, i.tc0).rgb;
    var amount = i.amount;
    if (MODE == 1u) {
        amount = world_sun_amount(luminance(lm), i.tc1.x, i.tc1.y);
    }
    // fade out at the edge of the map (outside it: no shadow)
    let c = i.coord;
    let edge = min(min(c.x, 1.0 - c.x), min(c.y, 1.0 - c.y));
    amount = min(amount, MAX_SHADOW) * smoothstep(0.0, EDGE_FADE, edge);
    var lit = 1.0;
    if (c.z >= 2.0) {
        // r_sunShadows 2: the amount itself
        lit = 0.0;
    } else if (amount > 0.0 && c.z < 1.0) {
        lit = pcf(c);
    }
    let f = 1.0 - (1.0 - lit) * amount;
    // GL keeps points with dot(plane, eye) >= 0.
    if (CLIP_PLANE) {
        if (i.clip_dist < 0.0) { discard; }
    }
    return vec4<f32>(f, f, f, 1.0);
}
