// The lit passes of the modern lighting (our extension; nothing like them
// in the C renderer). See lighting.rs for the design and the CPU mirror of
// the math, pipelines.rs for the keys.
//
// Override constants:
//   PASS            1 = one dynamic light (r_dlightMode 1), blended as
//                       retail's (dst * (1 + src), additive lights + src)
//                   2 = static: after a lightmap-times-diffuse stage,
//                       rgb = dst * ratio + specular (blend One, SrcAlpha)
//                   3 = model specular, added
//   NORMAL_MAP      the normal map is bound (unit 1 for PASS 1, unit 0
//                   otherwise; luminance in its alpha)
//   SPECULAR        Blinn-Phong highlights
//   DELUXE          the static bump ratio (PASS 2)
//   SPECULAR_SCALE  r_specularScale
//   CLIP_PLANE      the portal clip plane, as in stage.wgsl
//
// The shadowed dlight pass (r_dlightShadows) is this file with
// dlight_shadow in place of its stub, and group 2 bound; tc1.x is then the
// light's slot. The static pass with reflection probes (LitKey::env) is
// this file with env.wgsl in place of env_light's stub, and group 3 bound.
//
// Every vector is in the entity's local space (tess.xyz's): the dlight
// vector, the light direction, the normal and the view origin come from
// the CPU that way, so no matrix but the projection is needed (the static
// pass's reflection probes excepted: world_point), and the
// tangent frame is built from the screen-space derivatives of the local
// position and the texture coordinates (no per-vertex tangents).

override PASS: u32 = 1u;
override NORMAL_MAP: bool = false;
override SPECULAR: bool = false;
override DELUXE: bool = false;
override SPECULAR_SCALE: f32 = 0.25;
override CLIP_PLANE: bool = false;
// the scales of a metal's and a dielectric's reflection of the reflection
// probes (env_light)
const ENV_METAL: f32 = 0.5;
const ENV_DIELECTRIC: f32 = 1.0;
// how much of a model's ambient light the probes move around it, and the
// scale of a model metal's reflection
const ENV_MODEL_AMBIENT: f32 = 0.5;
const ENV_MODEL_METAL: f32 = 0.25;

struct DrawUniforms {
    modelview: mat4x4<f32>,
    projection: mat4x4<f32>,
    clip_plane: vec4<f32>,
    emissive: vec4<f32>,
    // the entity's local space in the world's: column i is axis[i] with
    // origin[i] in w (pipelines::DrawUniforms::to_world)
    to_world_x: vec4<f32>,
    to_world_y: vec4<f32>,
    to_world_z: vec4<f32>,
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
    @location(3) normal: vec4<f32>,
    @location(4) light: vec3<f32>,
    @location(5) light_param: f32,
    @location(6) color: vec4<f32>,
    @location(7) view: vec3<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) tc0: vec2<f32>,
    @location(1) tc1: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) light: vec3<f32>,
    @location(4) light_param: f32,
    @location(5) color: vec4<f32>,
    @location(6) to_view: vec3<f32>,
    @location(7) pos: vec3<f32>,
    @location(8) clip_dist: f32,
}

@vertex
fn vs_main(v: VsIn) -> VsOut {
    let eye = u.modelview * vec4<f32>(v.position, 1.0);
    var o: VsOut;
    o.clip_pos = u.projection * eye;
    o.tc0 = v.tc0;
    o.tc1 = v.tc1;
    o.normal = v.normal.xyz;
    o.light = v.light;
    o.light_param = v.light_param;
    o.color = v.color;
    o.to_view = v.view - v.position;
    o.pos = v.position;
    o.clip_dist = dot(u.clip_plane, eye);
    return o;
}

// A local direction in the world (the static pass's reflection probes,
// which are world-space: a brush model's surface is local).
fn world_dir(d: vec3<f32>) -> vec3<f32> {
    return u.to_world_x.xyz * d.x + u.to_world_y.xyz * d.y + u.to_world_z.xyz * d.z;
}

// A local point in the world.
fn world_point(p: vec3<f32>) -> vec3<f32> {
    return world_dir(p) + vec3<f32>(u.to_world_x.w, u.to_world_y.w, u.to_world_z.w);
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

// lighting::dlight_falloff: `along` the distance in the local x-y plane,
// `height` along local z (ProjectDlightTexture's frame).
fn dlight_falloff(along: f32, height: f32, radius: f32) -> f32 {
    let r = max(radius, 1e-4);
    let across = 1.0 - smoothstep(0.17 * r, 0.55 * r, along);
    let h = abs(height) / r;
    return across * clamp(2.0 * (1.0 - h), 0.0, 1.0);
}

// lighting::deluxe_ratio
fn deluxe_ratio(ambient: f32, nb_l: f32, ng_l: f32) -> f32 {
    let a = clamp(ambient, 0.0, 1.0);
    let bumped = a + (1.0 - a) * max(nb_l, 0.0) + 0.05;
    let flat = a + (1.0 - a) * max(ng_l, 0.0) + 0.05;
    // exactly 1 when flat (a fast-math quotient of equal values need not be)
    return select(clamp(bumped / flat, 0.5, 1.5), 1.0, bumped == flat);
}

// normalmap::decode_material: a normal map's alpha below 0 is an authored
// material (stage 4's material maps): x the roughness, y the metallic (0
// or 1), z 1. At or above 0 it is a luminance: all 0.
fn material(a: f32) -> vec3<f32> {
    if (a >= 0.0) {
        return vec3<f32>(0.0);
    }
    let metal = -a > 0.5;
    let r = clamp((-a - select(0.02, 0.51, metal)) / 0.47, 0.0, 1.0);
    return vec3<f32>(r, select(0.0, 1.0, metal), 1.0);
}

// lighting::specular: normalised Blinn-Phong, gloss from the luminance
// (or one minus an authored roughness).
fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32 {
    let n_l = dot(n, l);
    let h = normalize(l + v + vec3<f32>(0.0, 0.0, 1e-6));
    let mat = material(lum);
    let g = select(clamp(lum, 0.0, 1.0), 1.0 - mat.x, mat.z > 0.0);
    let s = 8.0 + 40.0 * g;
    let gloss = SPECULAR_SCALE * g;
    return select(0.0, gloss * (s + 8.0) / 25.132741 * pow(max(dot(n, h), 0.0), s) * n_l, n_l > 0.0);
}

// The geometric normal facing the viewer (two-sided surfaces show their
// back too).
fn geometric_normal(i: VsOut) -> vec3<f32> {
    let n = normalize(i.normal);
    return select(n, -n, dot(n, i.to_view) < 0.0);
}

// The normal `ts` of the normal map (x along s, y along t, z out) in the
// cotangent frame of the surface at this fragment (Schüler, "Normal
// Mapping Without Precomputed Tangents"): from the derivatives of the
// local position and of `uv`. A flat texel (0, 0, 1) gives `ng` exactly.
//
// The frame solved exactly is the one below divided by the determinant
// dot(ng, cross(dp1, dp2)). Schüler drops it, as the normalisation takes
// the scale, but its sign matters: it depends on the handedness of the
// window (GLSL's y goes up, WGSL's dpdy follows the framebuffer's y down)
// and flips in a mirror's view, which would turn the bumps inside out.
fn bumped_normal(ng: vec3<f32>, pos: vec3<f32>, uv: vec2<f32>, ts: vec3<f32>) -> vec3<f32> {
    let dp1 = dpdx(pos);
    let dp2 = dpdy(pos);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, ng);
    let dp1perp = cross(ng, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let m = max(dot(t, t), dot(b, b));
    let det = dot(ng, cross(dp1, dp2));
    let inv = select(1.0, -1.0, det < 0.0) * inverseSqrt(max(m, 1e-30));
    let n = normalize(t * (inv * ts.x) + b * (inv * ts.y) + ng * max(ts.z, 0.0));
    let flat = (ts.x == 0.0 && ts.y == 0.0) || m <= 0.0;
    return select(n, ng, flat);
}

// r_dlightShadows: how much of dynamic light `l` (the vector to it, world
// space) reaches a point with normal `n` (0..1), from the light's cube
// shadow map in slot `slot` (-1: none). This stub (fully lit) is replaced
// by dlight_shadow.wgsl in the shadowed dlight pass's module
// (pipelines::lit_shadow_wgsl); keep its text as pipelines.rs's
// DLIGHT_SHADOW_STUB.
fn dlight_shadow(l: vec3<f32>, n: vec3<f32>, slot: f32) -> f32 {
    return 1.0;
}

// The environment's reflection at `pos` (local space) for the normal `n`,
// the direction to the eye `v` and roughness `rough` (0..1), alpha 1; or
// none (alpha 0). This stub is replaced by env.wgsl in the module of the
// static pass with reflection probes (pipelines::lit_env_source); keep its
// text, and env_irradiance's, as pipelines.rs's ENV_STUB.
fn env_light(pos: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec4<f32> {
    return vec4<f32>(0.0);
}
// The light around the normal `n` at `pos` (world space), with the mean
// luminance of the probe's light in every direction in alpha; or none
// (all 0).
fn env_irradiance(pos: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(0.0);
}
// Whether the probes are bound (this module is the env one).
fn env_on() -> bool {
    return false;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let ng = geometric_normal(i);
    let v = normalize(i.to_view);
    var out = vec4<f32>(0.0);

    if (PASS == 1u) {
        // one dynamic light
        let albedo = textureSample(tex0, samp0, i.tc0);
        let nm = textureSample(tex1, samp1, i.tc0);
        var nb = ng;
        var lum = luminance(albedo.rgb);
        if (NORMAL_MAP) {
            nb = bumped_normal(ng, i.pos, i.tc0, nm.xyz);
            lum = nm.a;
        }
        let d = length(i.light);
        let l = i.light / max(d, 1e-4);
        // retail's footprint: its texture over the local x and y, its
        // modulate over z
        let atten = dlight_falloff(length(i.light.xy), i.light.z, i.light_param);
        // nothing behind the surface (ioq3's r_dlightBacks 0)
        let front = clamp(1.0 + dot(ng, i.light) * 0.25, 0.0, 1.0);
        // the bumps relative to the flat surface: 1 without a normal map
        var shade = 1.0;
        if (NORMAL_MAP) {
            shade = deluxe_ratio(0.0, dot(nb, l), dot(ng, l));
        }
        var spec = 0.0;
        if (SPECULAR) {
            spec = specular(nb, l, v, lum);
        }
        let lit = dlight_shadow(i.light, ng, i.tc1.x);
        out = vec4<f32>(i.color.rgb * (atten * front * lit) * (shade + spec), 0.0);
    } else if (PASS == 2u) {
        // the static bump and specular over the lightmapped stage
        let m = textureSample(tex0, samp0, i.tc0);
        let lm = textureSample(tex1, samp1, i.tc1).rgb;
        var nb = ng;
        var lum = 0.0;
        if (NORMAL_MAP) {
            nb = bumped_normal(ng, i.pos, i.tc0, m.xyz);
            lum = m.a;
        } else {
            lum = luminance(m.rgb);
        }
        let ll = length(i.light);
        let l = select(ng, i.light / ll, ll > 1e-4);
        let a = clamp(i.light_param, 0.0, 1.0);
        var ratio = 1.0;
        if (DELUXE) {
            ratio = deluxe_ratio(a, dot(nb, l), dot(ng, l));
        }
        var spec = vec3<f32>(0.0);
        if (SPECULAR) {
            spec = lm * ((1.0 - a) * specular(nb, l, v, lum));
        }
        out = vec4<f32>(spec, ratio);
        // an authored metal: the highlight is the colour of the metal, so
        // it goes through the blend's multiply by what is on screen (the
        // lightmap times the albedo) instead of being added
        if (SPECULAR && material(lum).y > 0.5) {
            out = vec4<f32>(0.0, 0.0, 0.0, ratio + (1.0 - a) * specular(nb, l, v, lum));
        }
        // the environment's reflection (reflection probes): an authored
        // material's roughness, else rough by the luminance; none where
        // the lightmap is dark (the probe sees the lit room, not the
        // corner)
        let mat = material(lum);
        let rough = select(0.8 - 0.4 * clamp(lum, 0.0, 1.0), mat.x, mat.z > 0.0);
        // in the world: the probes' cells and boxes are, a door's or a
        // lift's surface is not
        let e = env_light(world_point(i.pos), world_dir(nb), world_dir(v), rough);
        if (e.a > 0.0) {
            let nv = clamp(dot(nb, v), 0.0, 1.0);
            let occ = clamp(luminance(lm) * 2.0, 0.0, 1.0);
            if (mat.y > 0.5) {
                // a metal reflects in its own colour: the blend multiplies
                // what is on screen (albedo times lightmap), so the
                // reflection over the lightmap; added to the map's own
                // light, which stays (the look of the game)
                let refl = luminance(e.rgb) / max(luminance(lm), 0.05);
                out.a = out.a + min(refl, 4.0) * (ENV_METAL * occ);
            } else {
                // Schlick with a dielectric's 0.04, the grazing rise
                // damped by roughness
                let f = 0.04 + (max(1.0 - rough, 0.04) - 0.04) * pow(1.0 - nv, 5.0);
                out = vec4<f32>(out.rgb + e.rgb * (f * occ * ENV_DIELECTRIC), out.a);
            }
        }
    } else {
        // the model specular from the entity's light; with the probes in
        // world space, the world position in tc1 and light_param
        // (stage.rs's model_specular)
        let pos = select(i.pos, vec3<f32>(i.tc1, i.light_param), env_on());
        let m = textureSample(tex0, samp0, i.tc0);
        var nb = ng;
        var lum = 0.0;
        if (NORMAL_MAP) {
            nb = bumped_normal(ng, pos, i.tc0, m.xyz);
            lum = m.a;
        } else {
            lum = luminance(m.rgb);
        }
        let l = normalize(i.light + vec3<f32>(0.0, 0.0, 1e-6));
        // an authored metal's highlight takes the albedo (unit 1)
        let albedo = textureSample(tex1, samp1, i.tc0).rgb;
        let mat = material(lum);
        let tint = mix(vec3<f32>(1.0), albedo, mat.y);
        out = vec4<f32>(i.color.rgb * tint * specular(nb, l, v, lum), 0.0);
        // lit by the reflection probes (in world space then): the light
        // grid's ambient, which the diffuse stage gave every side alike,
        // spread by where the probe's light comes from (its mean kept:
        // what is added on one side is taken on the other), and the
        // environment's reflection
        let irr = env_irradiance(pos, nb);
        if (irr.a > 0.0) {
            let ambient = i.color.a;
            let spread = irr.rgb / irr.a - vec3<f32>(1.0);
            out = vec4<f32>(out.rgb + albedo * ambient * spread * ENV_MODEL_AMBIENT, 0.0);
            // the probe of the cell may have seen brighter places than
            // where the model is: its reflection fades with the model's
            // own light from the grid (ambient and directed)
            let occ = clamp((ambient + luminance(i.color.rgb)) * 1.5, 0.0, 1.0);
            let rough = select(0.8 - 0.4 * clamp(lum, 0.0, 1.0), mat.x, mat.z > 0.0);
            let e = env_light(pos, nb, v, rough);
            if (mat.y > 0.5) {
                out = vec4<f32>(out.rgb + albedo * e.rgb * (ENV_MODEL_METAL * occ), 0.0);
            } else {
                let nv = clamp(dot(nb, v), 0.0, 1.0);
                let f = 0.04 + (max(1.0 - rough, 0.04) - 0.04) * pow(1.0 - nv, 5.0);
                out = vec4<f32>(out.rgb + e.rgb * (f * occ * ENV_DIELECTRIC), 0.0);
            }
        }
    }
    // GL keeps points with dot(plane, eye) >= 0.
    if (CLIP_PLANE) {
        if (i.clip_dist < 0.0) { discard; }
    }
    return out;
}
