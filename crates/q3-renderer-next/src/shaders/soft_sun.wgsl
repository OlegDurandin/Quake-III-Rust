// Soft sun shadows of the new renderer (stage 3, step 3): PCSS in place of
// shadow.wgsl's 3x3 tent (`pcf`) and filter reach (`margin`). shadows.rs
// has the CPU mirror and the reasons for the constants.
//
// A blocker search over the widest penumbra the receiver can have finds
// the mean depth of what shades it; the penumbra grows with the distance
// from that blocker to the receiver (a sun of angular radius
// atan(SUN_TAN)), and the filter is that wide: shadows are sharp where a
// model touches the floor and soften away from it. Never narrower than
// the tent it replaces, never wider than SOFT_MAX texels (the margin).

const SOFT_MIN: f32 = 1.5;
const SOFT_MAX: f32 = 8.0;
const SUN_TAN: f32 = 0.02;
const SOFT_TAPS: u32 = 16u;

fn margin() -> f32 {
    return (SOFT_MAX + 1.5) / f32(textureDimensions(shadow_map).x);
}

// shadows::vogel: tap i of n on the unit disk, evenly spread
fn vogel(i: u32, n: u32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(n));
    let t = f32(i) * 2.39996323;
    return vec2<f32>(cos(t), sin(t)) * r;
}

fn pcf(c: vec3<f32>, layer: u32) -> f32 {
    if (c.z >= 1.0 || (cas.drawn & (1u << layer)) == 0u) {
        return 1.0; // beyond the depth range, or no caster in the cascade
    }
    let size = f32(textureDimensions(shadow_map).x);
    let last = i32(size) - 1;
    // world units per unit of depth, and per texel of this cascade
    let range = 1.0 / cas.inv_depth;
    let tw = cas.c[layer].w;
    // shadows::sun_penumbra with the blocker at the near plane
    let search = clamp(c.z * range * SUN_TAN / tw, SOFT_MIN, SOFT_MAX);
    var n = 0.0;
    var zsum = 0.0;
    for (var i = 0u; i < SOFT_TAPS; i++) {
        let p = vec2<i32>(floor(c.xy * size + vogel(i, SOFT_TAPS) * search));
        let z = textureLoad(shadow_map, clamp(p, vec2<i32>(0), vec2<i32>(last)), i32(layer), 0);
        if (z < c.z) {
            n += 1.0;
            zsum += z;
        }
    }
    if (n == 0.0) {
        return 1.0;
    }
    let radius = clamp((c.z - zsum / n) * range * SUN_TAN / tw, SOFT_MIN, SOFT_MAX);
    var lit = 0.0;
    for (var i = 0u; i < SOFT_TAPS; i++) {
        lit += textureSampleCompareLevel(shadow_map, shadow_samp, c.xy + vogel(i, SOFT_TAPS) * (radius / size), i32(layer), c.z);
    }
    return lit / f32(SOFT_TAPS);
}
