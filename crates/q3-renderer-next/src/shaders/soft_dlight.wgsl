// Soft dynamic light shadows of the new renderer (stage 3, step 3): PCSS in
// place of dlight_shadow.wgsl's 3x3 tent (`dlight_pcf`). shadows.rs has
// the CPU mirror.
//
// The light is a sphere of radius DL_LIGHT_SIZE: the penumbra at the
// receiver is DL_LIGHT_SIZE * (receiver - blocker) / blocker world units,
// in texels of the cube face at the receiver's distance (2 * distance /
// size units each). Never narrower than the tent it replaces.

const DL_SOFT_MIN: f32 = 1.5;
const DL_SOFT_MAX: f32 = 6.0;
const DL_LIGHT_SIZE: f32 = 4.0;
const DL_TAPS: u32 = 12u;

fn dl_vogel(i: u32, n: u32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(n));
    let t = f32(i) * 2.39996323;
    return vec2<f32>(cos(t), sin(t)) * r;
}

// shadows::dlight_distance: the distance along the face's axis of depth z
fn dl_distance(z: f32, k: f32) -> f32 {
    return DL_NEAR / max(1.0 - z / k, 1e-6);
}

fn dlight_pcf(uv: vec2<f32>, layer: i32, depth: f32, k: f32) -> f32 {
    let size = 1.0 / dls.misc.y;
    let last = i32(size) - 1;
    var n = 0.0;
    var zsum = 0.0;
    for (var i = 0u; i < DL_TAPS; i++) {
        let p = vec2<i32>(floor(uv * size + dl_vogel(i, DL_TAPS) * DL_SOFT_MAX));
        let z = textureLoad(dl_map, clamp(p, vec2<i32>(0), vec2<i32>(last)), layer, 0);
        if (z < depth) {
            n += 1.0;
            zsum += z;
        }
    }
    if (n == 0.0) {
        return 1.0;
    }
    let dr = dl_distance(depth, k);
    let db = dl_distance(zsum / n, k);
    // shadows::dlight_penumbra
    let radius = clamp(DL_LIGHT_SIZE * (dr - db) / max(db, 1e-3) * size / (2.0 * dr), DL_SOFT_MIN, DL_SOFT_MAX);
    var lit = 0.0;
    for (var i = 0u; i < DL_TAPS; i++) {
        lit += textureSampleCompareLevel(dl_map, dl_samp, uv + dl_vogel(i, DL_TAPS) * (radius / size), layer, depth);
    }
    return lit / f32(DL_TAPS);
}
