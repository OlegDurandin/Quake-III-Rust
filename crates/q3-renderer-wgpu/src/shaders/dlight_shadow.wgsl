// The dlight shadow lookup of r_dlightShadows (our extension; nothing like
// it in the C renderer). It replaces the stub of dlight_shadow in lit.wgsl
// for the shadowed dlight pass. See dlightshadow.rs for the design and the
// CPU mirror (cube_coord, face_matrix).

// dlightshadow::DlightShadowUniforms
struct DlightShadows {
    // per slot: far plane, far / (far - NEAR), faces drawn (bit mask), 0
    lights: array<vec4<f32>, 4>,
    // 1 under r_dlightShadows 2, 1 / DLIGHT_SHADOW_SIZE, 0, 0
    misc: vec4<f32>,
    pad: vec4<f32>,
}

@group(2) @binding(0) var dl_map: texture_depth_2d_array;
@group(2) @binding(1) var dl_samp: sampler_comparison;
@group(2) @binding(2) var<uniform> dls: DlightShadows;

// dlightshadow::NEAR, NORMAL_OFFSET
const DL_NEAR: f32 = 2.0;
const DL_NORMAL_OFFSET: f32 = 1.5;

// dlightshadow::cube_coord: the face of `d` (from the light), its map
// coordinates (v down) and depth: (face, u, v, depth).
fn dlight_cube(d: vec3<f32>, k: f32) -> vec4<f32> {
    let a = abs(d);
    var face = 0.0;
    var uv = vec2<f32>(0.0);
    var ma = 0.0;
    if (a.x >= a.y && a.x >= a.z) {
        face = select(1.0, 0.0, d.x >= 0.0);
        uv = d.yz;
        ma = a.x;
    } else if (a.y >= a.z) {
        face = select(3.0, 2.0, d.y >= 0.0);
        uv = d.xz;
        ma = a.y;
    } else {
        face = select(5.0, 4.0, d.z >= 0.0);
        uv = d.xy;
        ma = a.z;
    }
    ma = max(ma, 1e-6);
    return vec4<f32>(face, 0.5 + 0.5 * uv.x / ma, 0.5 - 0.5 * uv.y / ma, k * (1.0 - DL_NEAR / ma));
}

// The filter of a dlight shadow: `uv` and `depth` the receiver's in
// layer `layer`, `k` its light's far / (far - NEAR) (the depth of a point
// at distance `ma` along the face's axis is k * (1 - NEAR / ma)).
fn dlight_pcf(uv: vec2<f32>, layer: i32, depth: f32, k: f32) -> f32 {
    // 3x3 tent of bilinear comparisons, as the sun's pcf
    let texel = dls.misc.y;
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            sum += w * textureSampleCompareLevel(dl_map, dl_samp, uv + vec2<f32>(f32(x), f32(y)) * texel, layer, depth);
        }
    }
    return sum / 16.0;
}

fn dlight_shadow(l: vec3<f32>, n: vec3<f32>, slot: f32) -> f32 {
    let s = i32(round(slot));
    if (s < 0 || s > 3) {
        return 1.0;
    }
    if (dls.misc.x > 0.5) {
        return 0.0; // r_dlightShadows 2: the shadowed lights add nothing
    }
    let info = dls.lights[s];
    // from the light to the point, pushed off the surface on the light's
    // side by NORMAL_OFFSET texels of its face at its distance (a texel
    // spans 2 * distance / size there)
    var d = -l;
    let dist = max(abs(d.x), max(abs(d.y), abs(d.z)));
    let side = select(-n, n, dot(n, l) >= 0.0);
    d += side * (DL_NORMAL_OFFSET * 2.0 * dist * dls.misc.y);
    let c = dlight_cube(d, info.y);
    let face = u32(c.x);
    if (c.w >= 1.0 || (u32(info.z) & (1u << face)) == 0u) {
        return 1.0; // beyond the far plane, or no caster in the face
    }
    return dlight_pcf(c.yz, s * 6 + i32(face), c.w, info.y);
}
