// The lit passes of the modern lighting (our extension; nothing like them
// in the C renderer). See lighting.rs for the design and the CPU mirror of
// the math, pipelines.rs for the keys.
//
// Override constants:
//   PASS            1 = one dynamic light (r_dlightMode 1), added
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
// Every vector is in the entity's local space (tess.xyz's): the dlight
// vector, the light direction, the normal and the view origin come from
// the CPU that way, so no matrix but the projection is needed, and the
// tangent frame is built from the screen-space derivatives of the local
// position and the texture coordinates (no per-vertex tangents).

override PASS: u32 = 1u;
override NORMAL_MAP: bool = false;
override SPECULAR: bool = false;
override DELUXE: bool = false;
override SPECULAR_SCALE: f32 = 0.25;
override CLIP_PLANE: bool = false;

struct DrawUniforms {
    modelview: mat4x4<f32>,
    projection: mat4x4<f32>,
    clip_plane: vec4<f32>,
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

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

// lighting::dlight_falloff
fn dlight_falloff(d: f32, radius: f32) -> f32 {
    let x = clamp(d / max(radius, 1e-4), 0.0, 1.0);
    let f = 1.0 - x * x;
    return f * f;
}

// lighting::deluxe_ratio
fn deluxe_ratio(ambient: f32, nb_l: f32, ng_l: f32) -> f32 {
    let a = clamp(ambient, 0.0, 1.0);
    let bumped = a + (1.0 - a) * max(nb_l, 0.0) + 0.05;
    let flat = a + (1.0 - a) * max(ng_l, 0.0) + 0.05;
    // exactly 1 when flat (a fast-math quotient of equal values need not be)
    return select(clamp(bumped / flat, 0.5, 1.5), 1.0, bumped == flat);
}

// lighting::specular: normalised Blinn-Phong, gloss from the luminance.
fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32 {
    let n_l = dot(n, l);
    let h = normalize(l + v + vec3<f32>(0.0, 0.0, 1e-6));
    let g = clamp(lum, 0.0, 1.0);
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
    let inv = inverseSqrt(max(m, 1e-30));
    let n = normalize(t * (inv * ts.x) + b * (inv * ts.y) + ng * max(ts.z, 0.0));
    let flat = (ts.x == 0.0 && ts.y == 0.0) || m <= 0.0;
    return select(n, ng, flat);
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
        let atten = dlight_falloff(d, i.light_param);
        // the geometric term keeps bumps from lighting the far side
        let n_l = max(dot(nb, l), 0.0) * clamp(dot(ng, l) * 8.0, 0.0, 1.0);
        // additive dlights (alpha 1) add their colour as retail does
        let diffuse = select(albedo.rgb, vec3<f32>(1.0), i.color.a > 0.5) * n_l;
        var spec = 0.0;
        if (SPECULAR) {
            spec = specular(nb, l, v, lum);
        }
        out = vec4<f32>(i.color.rgb * atten * (diffuse + vec3<f32>(spec)), 0.0);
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
    } else {
        // the model specular from the entity's light
        let m = textureSample(tex0, samp0, i.tc0);
        var nb = ng;
        var lum = 0.0;
        if (NORMAL_MAP) {
            nb = bumped_normal(ng, i.pos, i.tc0, m.xyz);
            lum = m.a;
        } else {
            lum = luminance(m.rgb);
        }
        let l = normalize(i.light + vec3<f32>(0.0, 0.0, 1e-6));
        out = vec4<f32>(i.color.rgb * specular(nb, l, v, lum), 0.0);
    }
    // GL keeps points with dot(plane, eye) >= 0.
    if (CLIP_PLANE) {
        if (i.clip_dist < 0.0) { discard; }
    }
    return out;
}
