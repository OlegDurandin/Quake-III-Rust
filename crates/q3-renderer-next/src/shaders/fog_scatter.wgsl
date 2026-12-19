// Volumetric fog of the new renderer (stage 3, step 5): the light of the
// view's dynamic lights scattered by the air towards the eye, added to
// the scene. fog.rs has the CPU mirror and the reasons for the constants.
//
// Per pixel the view ray runs from the eye to the scene's depth (the sky:
// FAR). For each light the part of the ray inside its sphere is
// integrated in closed form: a point light seen through a uniform medium
// gives in-scattering proportional to R0^2 / (D^2 + s^2) along the ray (s
// the distance from the point nearest to the light, D that nearest
// distance softened by R0), whose integral is R0^2 / D * atan(s / D). The
// medium's density is the haze everywhere plus each fog volume's, for the
// share of that part of the ray inside its box.

const MAX_LIGHTS: u32 = 32u;
const MAX_FOGS: u32 = 16u;
const FAR: f32 = 8192.0;
const CORE: f32 = 0.1;

struct Scatter {
    inv_view_proj: mat4x4<f32>,
    // eye x, y, z, strength
    eye: vec4<f32>,
    // viewport x, y, w, h
    vp: vec4<f32>,
    // haze density, fog density scale, light count, fog count
    params: vec4<f32>,
    // per light: origin + radius, colour + 0
    lights: array<vec4<f32>, 64>,
    // per fog: mins + density, maxs + 0
    fogs: array<vec4<f32>, 32>,
};

@group(0) @binding(0) var<uniform> u: Scatter;
@group(0) @binding(1) var depth_tex: texture_depth_2d;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

// fog::segment_in_box: [t0, t1] of the ray inside the box (t1 < t0: none)
fn segment_in_box(o: vec3<f32>, d: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> vec2<f32> {
    let inv = 1.0 / select(d, vec3<f32>(1e-6), abs(d) < vec3<f32>(1e-6));
    let a = (lo - o) * inv;
    let b = (hi - o) * inv;
    let tmin = min(a, b);
    let tmax = max(a, b);
    return vec2<f32>(max(max(tmin.x, tmin.y), tmin.z), min(min(tmax.x, tmax.y), tmax.z));
}

// fog::in_scatter: the integral of R0^2 / (D^2 + s^2) over the ray from
// ta to tb, the light nearest at t0 and at distance d from the ray
fn in_scatter(ta: f32, tb: f32, t0: f32, d: f32, r0: f32) -> f32 {
    let dd = sqrt(d * d + r0 * r0);
    return r0 * r0 / dd * (atan((tb - t0) / dd) - atan((ta - t0) / dd));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy);
    let z = textureLoad(depth_tex, p, 0);
    let t = (in.pos.xy - u.vp.xy) / u.vp.zw;
    let ndc = vec2<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
    let w = u.inv_view_proj * vec4<f32>(ndc, min(z, 0.999999), 1.0);
    let pos = w.xyz / w.w;
    let eye = u.eye.xyz;
    var dir = pos - eye;
    var t_end = length(dir);
    dir = dir / max(t_end, 1e-4);
    if (z >= 0.999999) {
        t_end = FAR;
    }
    var sum = vec3<f32>(0.0);
    let nl = u32(u.params.z);
    let nf = u32(u.params.w);
    for (var i = 0u; i < min(nl, MAX_LIGHTS); i++) {
        let l = u.lights[2u * i];
        let r = l.w;
        let to = l.xyz - eye;
        let t0 = dot(to, dir);
        let d2 = max(dot(to, to) - t0 * t0, 0.0);
        if (d2 >= r * r) {
            continue;
        }
        let half = sqrt(r * r - d2);
        let ta = max(t0 - half, 0.0);
        let tb = min(t0 + half, t_end);
        if (tb <= ta) {
            continue;
        }
        // the medium along this part of the ray
        var sigma = u.params.x;
        for (var f = 0u; f < min(nf, MAX_FOGS); f++) {
            let lo = u.fogs[2u * f];
            let hi = u.fogs[2u * f + 1u];
            let s = segment_in_box(eye, dir, lo.xyz, hi.xyz);
            let overlap = max(min(s.y, tb) - max(s.x, ta), 0.0);
            sigma += lo.w * u.params.y * overlap / (tb - ta);
        }
        sum += u.lights[2u * i + 1u].rgb * (sigma * in_scatter(ta, tb, t0, sqrt(d2), CORE * r));
    }
    return vec4<f32>(sum * u.eye.w, 0.0);
}
