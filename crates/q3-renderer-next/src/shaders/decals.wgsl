// Projected decals of the new renderer (stage 4): each decal is a box;
// its back faces are drawn so the pass covers the box on screen even with
// the eye inside it, and each pixel takes the scene's world position from
// the depth buffer, moves it into the box's frame and, inside, multiplies
// the lit scene by the decal's pattern. decals.rs has the CPU side.
//
// The patterns are computed here (no textures): 0 grime, a dark noisy
// stain; 1 scorch, a burnt ring; 2 stripes, worn diagonal paint stripes.
// A multiply can darken any surface but brighten only relative to what is
// there, so paint is given as its colour over a mid-grey floor
// (PAINT_BASE): right on concrete, too bright on white, too dark on black.

const MAX_DECALS: u32 = 32u;
const PAINT_BASE: f32 = 0.38;

struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // viewport x, y, w, h (scene pixels)
    vp: vec4<f32>,
    // per decal: world from box (3 rows), box from world (3 rows),
    // kind + seed + 0 + 0, colour + strength
    decals: array<vec4<f32>, 256>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) decal: u32,
};

fn row(d: u32, r: u32) -> vec4<f32> {
    return u.decals[8u * d + r];
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    // a unit cube's 12 triangles
    let idx = array<u32, 36>(0u, 2u, 1u, 1u, 2u, 3u, 4u, 5u, 6u, 5u, 7u, 6u, 0u, 1u, 4u, 1u, 5u, 4u, 2u, 6u, 3u, 3u, 6u, 7u, 0u, 4u, 2u, 2u, 4u, 6u, 1u, 3u, 5u, 3u, 7u, 5u);
    let c = idx[vi];
    let l = vec4<f32>(select(-1.0, 1.0, (c & 1u) != 0u), select(-1.0, 1.0, (c & 2u) != 0u), select(-1.0, 1.0, (c & 4u) != 0u), 1.0);
    let w = vec3<f32>(dot(row(ii, 0u), l), dot(row(ii, 1u), l), dot(row(ii, 2u), l));
    var o: VsOut;
    o.pos = u.view_proj * vec4<f32>(w, 1.0);
    o.decal = ii;
    return o;
}

fn hash2(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<f32>(1.0, 0.0));
    let c = hash2(i + vec2<f32>(0.0, 1.0));
    let d = hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < 4; i++) {
        v += a * vnoise(q);
        q *= 2.03;
        a *= 0.5;
    }
    return v / 0.9375;
}

// The pattern at box coordinates `p` (-1..1): x the multiplier's colour,
// w its coverage.
fn pattern(kind: f32, seed: f32, p: vec2<f32>, color: vec3<f32>) -> vec4<f32> {
    let n = fbm(p * 3.0 + seed * 17.0);
    let r = length(p);
    if (kind < 0.5) {
        // grime: a stain thinning towards its edge
        let a = smoothstep(1.0, 0.35, r + (n - 0.5) * 0.7);
        return vec4<f32>(color * (0.75 + 0.25 * n), a);
    } else if (kind < 1.5) {
        // scorch: black in the middle, a brown ring, ragged edge
        let rr = r + (n - 0.5) * 0.35;
        let core = mix(0.12, 0.55, smoothstep(0.15, 0.75, rr));
        let a = smoothstep(1.0, 0.7, rr);
        return vec4<f32>(vec3<f32>(core, core * 0.92, core * 0.85), a);
    }
    // stripes: diagonal bands of paint and black, worn by the noise
    let band = fract((p.x + p.y) * 2.5 + seed);
    let paint = select(vec3<f32>(0.06), color / PAINT_BASE, band < 0.5);
    let edge = smoothstep(1.0, 0.94, max(abs(p.x), abs(p.y)));
    let worn = smoothstep(0.3, 0.45, fbm(p * 9.0 + seed * 5.0));
    return vec4<f32>(paint, edge * worn);
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    let d = textureLoad(depth_tex, px, 0);
    let uv = (i.pos.xy - u.vp.xy) / u.vp.zw;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let h = u.inv_view_proj * ndc;
    let world = vec4<f32>(h.xyz / h.w, 1.0);
    let b = vec3<f32>(dot(row(i.decal, 3u), world), dot(row(i.decal, 4u), world), dot(row(i.decal, 5u), world));
    if (any(abs(b) > vec3<f32>(1.0))) {
        discard;
    }
    // only surfaces facing along the projection: fade on steep ones
    let n = normalize(cross(dpdx(world.xyz), dpdy(world.xyz)));
    let axis = normalize(vec3<f32>(row(i.decal, 0u).z, row(i.decal, 1u).z, row(i.decal, 2u).z));
    let facing = smoothstep(0.35, 0.7, abs(dot(n, axis)));
    let depth_fade = smoothstep(1.0, 0.6, abs(b.z));
    let k = row(i.decal, 6u);
    let c = row(i.decal, 7u);
    let pat = pattern(k.x, k.y, b.xy, c.rgb);
    let a = clamp(pat.w * facing * depth_fade * c.w, 0.0, 1.0);
    return vec4<f32>(mix(vec3<f32>(1.0), pat.rgb, a), 1.0);
}
