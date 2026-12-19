// GPU particles of the new renderer (stage 4): simulated by a compute
// pass, drawn as camera-facing quads added to the HDR scene. particles.rs
// has the CPU side, the emitter kinds and the reasons for the constants.
//
// Each emitter owns a fixed slice of the particle buffer. Kind 0, dust:
// motes drift for LIFE_DUST seconds in a sphere around the emitter and are
// born again where they died. Kind 1, sparks: every `period` seconds the
// whole slice is thrown from the emitter, falls under gravity and bounces
// off whatever the scene's depth buffer shows (the surface's normal is
// rebuilt from the depth around the hit).

const MAX_EMITTERS: u32 = 16u;
const LIFE_DUST: f32 = 8.0;
const GRAVITY: f32 = 800.0;
const BOUNCE: f32 = 0.35;
const THICKNESS: f32 = 24.0;

struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    // eye x, y, z, time in seconds
    eye: vec4<f32>,
    // viewport x, y, w, h (scene pixels)
    vp: vec4<f32>,
    // dt, projection[10], projection[14], emitter count
    params: vec4<f32>,
    // per emitter: origin + radius; kind, first, count, period;
    // colour + intensity
    emitters: array<vec4<f32>, 48>,
};

struct Particle {
    // position, seconds left
    pos: vec4<f32>,
    // velocity, the burst it belongs to (sparks)
    vel: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var<storage, read_write> particles: array<Particle>;

// PCG hash
fn hash(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn rand(seed: ptr<function, u32>) -> f32 {
    *seed = hash(*seed);
    return f32(*seed >> 8u) / 16777216.0;
}

// a uniformly random unit vector
fn sphere_dir(seed: ptr<function, u32>) -> vec3<f32> {
    let z = rand(seed) * 2.0 - 1.0;
    let a = rand(seed) * 6.2831853;
    let r = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(r * cos(a), r * sin(a), z);
}

// The scene's world position at scene pixel `px`, from the depth buffer.
fn scene_point(px: vec2<i32>) -> vec3<f32> {
    let d = textureLoad(depth_tex, px, 0);
    let uv = (vec2<f32>(px) + 0.5 - u.vp.xy) / u.vp.zw;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let w = u.inv_view_proj * ndc;
    return w.xyz / w.w;
}

// The scene pixel world point `p` falls on; x < 0 if off screen or
// behind the eye.
fn to_pixel(p: vec3<f32>) -> vec2<i32> {
    let c = u.view_proj * vec4<f32>(p, 1.0);
    if (c.w <= 1.0) {
        return vec2<i32>(-1);
    }
    let ndc = c.xy / c.w;
    if (any(abs(ndc) > vec2<f32>(0.999))) {
        return vec2<i32>(-1);
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    return vec2<i32>(u.vp.xy + uv * u.vp.zw);
}

fn emitter_of(i: u32) -> i32 {
    let n = u32(u.params.w);
    for (var e = 0u; e < n; e++) {
        let k = u.emitters[3u * e + 1u];
        if (f32(i) >= k.y && f32(i) < k.y + k.z) {
            return i32(e);
        }
    }
    return -1;
}

@compute @workgroup_size(64)
fn cs_simulate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= arrayLength(&particles)) {
        return;
    }
    let e = emitter_of(i);
    if (e < 0) {
        return;
    }
    let eu = u32(e);
    let o = u.emitters[3u * eu];
    let k = u.emitters[3u * eu + 1u];
    var p = particles[i];
    let dt = u.params.x;
    let t = u.eye.w;
    var seed = hash(i * 9781u + u32(t * 60.0) * 6271u);
    if (k.x < 0.5) {
        // dust: born again where it died, at a random age
        if (p.pos.w <= 0.0) {
            let r = o.w * pow(rand(&seed), 0.333);
            p.pos = vec4<f32>(o.xyz + sphere_dir(&seed) * r, LIFE_DUST * (0.3 + 0.7 * rand(&seed)));
            p.vel = vec4<f32>(sphere_dir(&seed) * 3.0, 0.0);
        }
        // a slow wander and a faint updraft
        let wander = sphere_dir(&seed) * 6.0;
        p.vel = vec4<f32>(p.vel.xyz * (1.0 - 0.5 * dt) + (wander + vec3<f32>(0.0, 0.0, 0.8)) * dt, 0.0);
        p.pos = vec4<f32>(p.pos.xyz + p.vel.xyz * dt, p.pos.w - dt);
    } else {
        // sparks: the burst of this period
        let burst = floor(t / max(k.w, 0.1));
        if (p.vel.w != burst) {
            let d = sphere_dir(&seed);
            let v = vec3<f32>(d.xy * 1.0, -abs(d.z) * 0.6 + 0.3) * (120.0 + 220.0 * rand(&seed));
            p.pos = vec4<f32>(o.xyz, 0.6 + 1.0 * rand(&seed));
            p.vel = vec4<f32>(v, burst);
        }
        if (p.pos.w > 0.0) {
            let old = p.pos.xyz;
            var v = p.vel.xyz + vec3<f32>(0.0, 0.0, -GRAVITY) * dt;
            var np = old + v * dt;
            // collision with what the depth buffer shows
            let px = to_pixel(np);
            if (px.x >= 0) {
                let s = scene_point(px);
                let dp = length(np - u.eye.xyz);
                let ds = length(s - u.eye.xyz);
                if (dp > ds && dp < ds + THICKNESS) {
                    let sx = scene_point(px + vec2<i32>(1, 0));
                    let sy = scene_point(px + vec2<i32>(0, 1));
                    var n = normalize(cross(sx - s, sy - s));
                    if (dot(n, u.eye.xyz - s) < 0.0) {
                        n = -n;
                    }
                    if (dot(v, n) < 0.0) {
                        v = (v - (1.0 + BOUNCE) * dot(v, n) * n) * 0.8;
                    }
                    np = old;
                }
            }
            p.pos = vec4<f32>(np, p.pos.w - dt);
            p.vel = vec4<f32>(v, p.vel.w);
        }
    }
    particles[i] = p;
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) corner: vec2<f32>,
    @location(1) color: vec3<f32>,
    // the particle's distance from the eye
    @location(2) dist: f32,
};

@group(0) @binding(3) var<storage, read> drawn: array<Particle>;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    o.corner = vec2<f32>(0.0);
    o.color = vec3<f32>(0.0);
    o.dist = 0.0;
    let p = drawn[ii];
    let e = emitter_of(ii);
    if (e < 0 || p.pos.w <= 0.0) {
        return o;
    }
    let eu = u32(e);
    let k = u.emitters[3u * eu + 1u];
    let c = u.emitters[3u * eu + 2u];
    let corners = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let q = corners[vi % 6u];
    let eye_p = u.view * vec4<f32>(p.pos.xyz, 1.0);
    var off = vec3<f32>(0.0);
    var size = 0.0;
    var fade = 1.0;
    if (k.x < 0.5) {
        // dust: round motes fading in and out
        size = 0.6;
        let age = LIFE_DUST - p.pos.w;
        fade = smoothstep(0.0, 1.5, age) * smoothstep(0.0, 1.5, p.pos.w);
        off = vec3<f32>(q * size, 0.0);
    } else {
        // sparks: streaks along the screen-space velocity, cooling
        size = 0.5;
        fade = smoothstep(0.0, 0.4, p.pos.w);
        let ev = (u.view * vec4<f32>(p.vel.xyz, 0.0)).xyz * 0.012;
        let along = select(vec2<f32>(1.0, 0.0), normalize(ev.xy), length(ev.xy) > 1e-3);
        let across = vec2<f32>(-along.y, along.x);
        off = vec3<f32>(across * q.x * size + along * q.y * (size + length(ev.xy) * 0.5), 0.0);
    }
    o.pos = u.proj * vec4<f32>(eye_p.xyz + off, 1.0);
    o.corner = q;
    o.color = c.rgb * c.w * fade;
    o.dist = -eye_p.z;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let r2 = dot(i.corner, i.corner);
    if (r2 > 1.0) {
        discard;
    }
    // soft against the scene: fade over the last 8 units before a surface
    let px = vec2<i32>(i.pos.xy);
    let d = textureLoad(depth_tex, px, 0);
    let scene = u.params.z / (d + u.params.y);
    let soft = clamp((scene - i.dist) / 8.0, 0.0, 1.0);
    let a = (1.0 - r2) * (1.0 - r2) * soft;
    return vec4<f32>(i.color * a, 0.0);
}
