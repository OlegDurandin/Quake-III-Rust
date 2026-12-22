// One bounce of the dynamic lights (gi.rs): `fs_trace` at half
// resolution, one cosine-weighted ray from the surface under one of the
// four pixels of its 2x2 block (another each frame, averaged by TAA);
// where it hits the world, the light the dynamic lights put there,
// reflected back along the ray. `fs_apply` adds it to the scene at full
// resolution, from the half-resolution texels at about the same depth. `trace` and `visible` come from gi_rt.wgsl (ray query
// against the world) or gi_ss.wgsl (a march through the depth buffer).

const MAX_LIGHTS: u32 = 32u;
// the reflectance of the surface the ray hits
const ALBEDO: f32 = 0.5;
// the reflectance of the surface the bounce lands on (the scene's colour
// has it multiplied in already; this is a typical wall's, the pass has no
// albedo of its own)
const RECEIVER: f32 = 0.3;

struct Gi {
	inv_view_proj: mat4x4<f32>,
	view_proj: mat4x4<f32>,
	// the eye, then the frame (0..63)
	eye: vec4<f32>,
	// the view: x, y, w, h in pixels
	vp: vec4<f32>,
	// lights, strength, reach, unused
	params: vec4<f32>,
	// origin and radius, then colour
	lights: array<vec4<f32>, 64>,
};

@group(0) @binding(0) var<uniform> u: Gi;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
// fs_apply: fs_trace's bounce (rgb) and depth (a; -1 none)
@group(0) @binding(5) var gi_tex: texture_2d<f32>;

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

struct Hit {
	found: bool,
	pos: vec3<f32>,
	n: vec3<f32>,
};

fn texel(fc: vec2<f32>) -> vec2<i32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return clamp(vec2<i32>(floor(fc)), lo, hi);
}

fn depth_at(fc: vec2<f32>) -> f32 {
	return textureLoad(depth_tex, texel(fc), 0);
}

// The world position of pixel `fc` at window depth `d`.
fn world_at(fc: vec2<f32>, d: f32) -> vec3<f32> {
	let t = (fc - u.vp.xy) / u.vp.zw;
	let h = u.inv_view_proj * vec4<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0, d, 1.0);
	return h.xyz / h.w;
}

// The weapon (RF_DEPTHHACK: depth range 0..0.3) and the sky.
fn skipped(d: f32) -> bool {
	return d < 0.3 || d >= 0.99999;
}

// The normal at pixel `fc` (world position `p`), facing the eye: on each
// axis from the neighbour nearer in depth, so an edge doesn't bend it.
fn normal_at(fc: vec2<f32>, p: vec3<f32>) -> vec3<f32> {
	let r = world_at(fc + vec2<f32>(1.0, 0.0), depth_at(fc + vec2<f32>(1.0, 0.0))) - p;
	let l = p - world_at(fc - vec2<f32>(1.0, 0.0), depth_at(fc - vec2<f32>(1.0, 0.0)));
	let d = world_at(fc + vec2<f32>(0.0, 1.0), depth_at(fc + vec2<f32>(0.0, 1.0))) - p;
	let t = p - world_at(fc - vec2<f32>(0.0, 1.0), depth_at(fc - vec2<f32>(0.0, 1.0)));
	let dx = select(l, r, dot(r, r) < dot(l, l));
	let dy = select(t, d, dot(d, d) < dot(t, t));
	var n = normalize(cross(dx, dy));
	if (dot(n, u.eye.xyz - p) < 0.0) {
		n = -n;
	}
	return n;
}

fn ign(fc: vec2<f32>) -> f32 {
	return fract(52.9829189 * fract(dot(fc, vec2<f32>(0.06711056, 0.00583715))));
}

// What the dynamic lights put on a surface at `pos` facing `n`, each
// falling off linearly to its radius, as the dlights of the world.
fn light_at(pos: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
	var e = vec3<f32>(0.0);
	let count = min(u32(u.params.x), MAX_LIGHTS);
	for (var i = 0u; i < count; i++) {
		let l = u.lights[2u * i];
		let to = l.xyz - pos;
		let dist = length(to);
		if (dist >= l.w || dist < 1e-3) {
			continue;
		}
		let ndl = dot(n, to / dist);
		if (ndl <= 0.0) {
			continue;
		}
		let k = (1.0 - dist / l.w) * ndl;
		e += u.lights[2u * i + 1u].rgb * k * visible(pos + n * 1.0, l.xyz);
	}
	return e;
}

// Whether any light reaches as far as `reach` from `p`.
fn near_a_light(p: vec3<f32>, reach: f32) -> bool {
	let count = min(u32(u.params.x), MAX_LIGHTS);
	for (var i = 0u; i < count; i++) {
		let l = u.lights[2u * i];
		if (distance(l.xyz, p) < l.w + reach) {
			return true;
		}
	}
	return false;
}

// The pixel of the 2x2 block under half-resolution texel `hc` traced
// this frame.
fn block_pixel(hc: vec2<f32>) -> vec2<f32> {
	let k = u32(u.eye.w) % 4u;
	return u.vp.xy + floor(hc) * 2.0 + vec2<f32>(f32(k & 1u), f32(k >> 1u)) + vec2<f32>(0.5);
}

@fragment
fn fs_trace(in: VsOut) -> @location(0) vec4<f32> {
	let fc = block_pixel(in.pos.xy);
	let none = vec4<f32>(0.0, 0.0, 0.0, -1.0);
	if (any(fc >= u.vp.xy + u.vp.zw)) {
		return none;
	}
	let d = depth_at(fc);
	if (skipped(d)) {
		return none;
	}
	let p = world_at(fc, d);
	let reach = u.params.z;
	if (!near_a_light(p, reach)) {
		return vec4<f32>(0.0, 0.0, 0.0, d);
	}
	let n = normal_at(fc, p);
	// a cosine-weighted direction about n
	let o = fc + vec2<f32>(5.588238 * u.eye.w);
	let x1 = ign(o);
	let x2 = ign(o.yx + vec2<f32>(23.0, 71.0));
	let r = sqrt(x1);
	let phi = 6.2831853 * x2;
	let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
	let t = normalize(cross(up, n));
	let b = cross(n, t);
	let dir = normalize(t * (r * cos(phi)) + b * (r * sin(phi)) + n * sqrt(max(1.0 - x1, 0.0)));
	let hit = trace(p + n * 1.0, dir, reach);
	if (!hit.found) {
		return vec4<f32>(0.0, 0.0, 0.0, d);
	}
	let e = light_at(hit.pos, hit.n);
	return vec4<f32>(e * (ALBEDO * RECEIVER * u.params.y), d);
}

// The bounce at full resolution: the four half-resolution texels around
// the pixel, bilinear, each by how near its depth is to the pixel's (eye
// distance goes as 1 / (1 - depth)).
@fragment
fn fs_apply(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let d0 = depth_at(fc);
	if (skipped(d0)) {
		return vec4<f32>(0.0);
	}
	let hp = (fc - u.vp.xy) * 0.5 - vec2<f32>(0.5);
	let base = floor(hp);
	let f = hp - base;
	let hi = vec2<i32>(textureDimensions(gi_tex)) - vec2<i32>(1);
	var sum = vec3<f32>(0.0);
	var w_sum = 0.0;
	for (var j = 0; j < 4; j++) {
		let o = vec2<f32>(f32(j & 1), f32(j >> 1));
		let t = textureLoad(gi_tex, clamp(vec2<i32>(base + o), vec2<i32>(0), hi), 0);
		if (t.a < 0.0) {
			continue;
		}
		let bil = mix(1.0 - f.x, f.x, o.x) * mix(1.0 - f.y, f.y, o.y);
		let r = (1.0 - t.a) / max(1.0 - d0, 1e-7);
		let w = bil * max(1.0 - abs(r - 1.0) * 10.0, 0.0) + 1e-4 * bil;
		sum += t.rgb * w;
		w_sum += w;
	}
	if (w_sum <= 0.0) {
		return vec4<f32>(0.0);
	}
	return vec4<f32>(sum / w_sum, 0.0);
}
