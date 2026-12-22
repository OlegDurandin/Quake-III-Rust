// Screen-space reflections (ssr.rs): `fs_trace` marches the mirrored view
// ray of each reflective pixel against the depth buffer and writes the
// scene colour it hits with its weight; `fs_blend` blends that over the
// view.
//
// Coordinates as in ssao.wgsl: `@builtin(position).xy` are framebuffer
// pixels, origin at the top left; NDC +y is up; depth is wgpu's 0..1
// window depth, equal to GL's, so the weapon (below 0.3) and the sky (1)
// are found by the same thresholds.

struct Ssr {
	// the view: x, y, w, h in pixels
	vp: vec4<f32>,
	// x and y scale of the projection, then eye z = -proj.w / ( d + proj.z )
	proj: vec4<f32>,
	// off-centre terms of the projection, first step, step growth
	off: vec4<f32>,
	// reach, steps, show (1: the reflections alone), the frame (0..63,
	// for noise in a patched `ssr_dir`)
	misc: vec4<f32>,
	// eye space to the world
	eye_to_world: mat4x4<f32>,
	// the probes' cells: origin and cell size; cells along each axis, and
	// 1 if there are probes (probes.rs)
	grid: vec4<f32>,
	dims: vec4<f32>,
};

struct Probe {
	origin: vec4<f32>,
	mins: vec4<f32>,
	maxs: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Ssr;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
// the scene; for `fs_blend`, the reflections
@group(0) @binding(2) var scene_tex: texture_2d<f32>;
@group(0) @binding(3) var scene_samp: sampler;
@group(0) @binding(4) var mask_tex: texture_2d<f32>;
// the reflection probes: their cube maps, boxes, and each cell's probe
@group(0) @binding(5) var probe_cubes: texture_cube_array<f32>;
@group(0) @binding(6) var<storage, read> probes: array<Probe>;
@group(0) @binding(7) var probe_cells: texture_3d<u32>;

// What the probe of world point `pw`'s cell sees along world direction
// `rw`, the ray corrected for the probe's box (where the point is in it);
// alpha 0 without probes.
fn probe_env(pw: vec3<f32>, rw: vec3<f32>) -> vec4<f32> {
	if (u.dims.w < 0.5) {
		return vec4<f32>(0.0);
	}
	let hi = vec3<i32>(u.dims.xyz) - vec3<i32>(1);
	let c = clamp(vec3<i32>(floor((pw - u.grid.xyz) / u.grid.w)), vec3<i32>(0), hi);
	let i = textureLoad(probe_cells, c, 0).r;
	let p = probes[i];
	var dir = rw;
	if (all(pw > p.mins.xyz - vec3<f32>(1.0)) && all(pw < p.maxs.xyz + vec3<f32>(1.0))) {
		// where the ray leaves the box, seen from the probe
		let inv = 1.0 / select(rw, vec3<f32>(1e-6), abs(rw) < vec3<f32>(1e-6));
		let far = max((p.maxs.xyz - pw) * inv, (p.mins.xyz - pw) * inv);
		let t = min(min(far.x, far.y), far.z);
		if (t > 0.0) {
			dir = pw + rw * t - p.origin.xyz;
		}
	}
	// the cube maps' x is mirrored (q3_renderer::probes::cube_dir)
	let cd = vec3<f32>(-dir.x, dir.y, dir.z);
	return vec4<f32>(textureSampleLevel(probe_cubes, scene_samp, cd, i32(i), 0.0).rgb, 1.0);
}

// The texel under `fc`, kept inside the view.
fn texel(fc: vec2<f32>) -> vec2<i32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return clamp(vec2<i32>(floor(fc)), lo, hi);
}

fn depth_at(fc: vec2<f32>) -> f32 {
	return textureLoad(depth_tex, texel(fc), 0);
}

fn eye_z(d: f32) -> f32 {
	return -u.proj.w / (d + u.proj.z);
}

fn eye_pos(fc: vec2<f32>, d: f32) -> vec3<f32> {
	let z = eye_z(d);
	let t = (fc - u.vp.xy) / u.vp.zw;
	let ndc = vec2<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
	return vec3<f32>(-z * (ndc.x + u.off.x) / u.proj.x, -z * (ndc.y + u.off.y) / u.proj.y, z);
}

// The framebuffer position of the eye-space point `q`.
fn frag_of(q: vec3<f32>) -> vec2<f32> {
	let ndc = vec2<f32>(u.proj.x * q.x + u.off.x * q.z, u.proj.y * q.y + u.off.y * q.z) / -q.z;
	return u.vp.xy + vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * u.vp.zw;
}

fn outside(fc: vec2<f32>) -> bool {
	return any(fc < u.vp.xy) || any(fc >= u.vp.xy + u.vp.zw);
}

// The weapon (RF_DEPTHHACK: depth range 0..0.3) and the sky.
fn skipped(d: f32) -> bool {
	return d < 0.3 || d >= 0.99999;
}

// The neighbour of `fc` at `o` pixels, as an offset from `p`.
fn delta(fc: vec2<f32>, o: vec2<f32>, p: vec3<f32>) -> vec3<f32> {
	return eye_pos(fc + o, depth_at(fc + o)) - p;
}

// The surface normal at `p` (pixel `fc`) facing the eye: on each axis
// from the neighbour nearer in depth, so an edge doesn't bend it.
fn normal_at(fc: vec2<f32>, p: vec3<f32>) -> vec3<f32> {
	let r = delta(fc, vec2<f32>(1.0, 0.0), p);
	let l = delta(fc, vec2<f32>(-1.0, 0.0), p);
	let d = delta(fc, vec2<f32>(0.0, 1.0), p);
	let t = delta(fc, vec2<f32>(0.0, -1.0), p);
	let dx = select(-l, r, abs(r.z) < abs(l.z));
	let dy = select(-t, d, abs(d.z) < abs(t.z));
	var n = normalize(cross(dx, dy));
	if (dot(n, p) > 0.0) {
		n = -n;
	}
	return n;
}

// Interleaved gradient noise: the dither of the march's start.
fn dither(fc: vec2<f32>) -> f32 {
	return fract(52.9829189 * fract(dot(fc, vec2<f32>(0.06711056, 0.00583715))));
}

// The direction of the reflection ray from the view direction `v` off
// the normal `n` at pixel `fc` of reflectance `f0`: the mirror direction
// (replaceable, ssr.rs's SSR_DIR_STUB).
fn ssr_dir(v: vec3<f32>, n: vec3<f32>, fc: vec2<f32>, f0: f32) -> vec3<f32> {
	return reflect(v, n);
}

fn show() -> bool {
	return u.misc.z > 0.5;
}

@fragment
fn fs_trace(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	// alpha -1: not a reflector (`fs_blend` leaves it and doesn't blur it in)
	let none = select(vec4<f32>(0.0, 0.0, 0.0, -1.0), vec4<f32>(0.0, 0.0, 0.0, 1.0), show());
	let f0 = textureLoad(mask_tex, texel(fc), 0).r;
	let d = depth_at(fc);
	if (f0 <= 0.0 || skipped(d)) {
		return none;
	}
	let p = eye_pos(fc, d);
	let n = normal_at(fc, p);
	let v = normalize(p);
	let r = ssr_dir(v, n, fc, f0);
	let cos_t = clamp(-dot(v, n), 0.0, 1.0);
	// Schlick's curve, rising only to twice the reflectance at grazing
	// angles: the surfaces are rough, not mirrors
	let fresnel = f0 + (min(2.0 * f0, 1.0) - f0) * pow(1.0 - cos_t, 5.0);
	// towards the eye: the ray leaves the screen
	var w = fresnel * (1.0 - smoothstep(0.3, 0.8, r.z));
	// a miss takes the probe's reflection, if there are probes
	let env = probe_env((u.eye_to_world * vec4<f32>(p, 1.0)).xyz, (u.eye_to_world * vec4<f32>(r, 0.0)).xyz);
	var missed = select(vec4<f32>(0.0), vec4<f32>(0.15, 0.0, 0.0, 1.0), show());
	if (env.a > 0.0) {
		missed = select(vec4<f32>(env.rgb, fresnel), vec4<f32>(env.rgb * fresnel, 1.0), show());
	}
	if (w <= 0.0) {
		return missed;
	}

	// off the surface, so the march doesn't find it again
	let start = p + n * 0.5;
	var step = u.off.z;
	var t = step * (0.5 + dither(fc));
	var prev = 0.0;
	var hit = false;
	let steps = i32(u.misc.y);
	for (var i = 0; i < steps; i++) {
		let q = start + r * t;
		if (q.z > -1.0) {
			break;
		}
		let sfc = frag_of(q);
		if (outside(sfc)) {
			break;
		}
		let sd = depth_at(sfc);
		if (sd >= 0.3) {
			// behind the depth buffer, by less than the step and a
			// thickness (else it passes behind something)
			let behind = eye_z(sd) - q.z;
			if (behind > 0.0 && behind < abs(r.z) * step + 2.0 + 0.01 * -q.z) {
				hit = true;
				break;
			}
		}
		prev = t;
		step *= u.off.w;
		t += step;
	}
	if (!hit) {
		return missed;
	}
	var lo = prev;
	var hi = t;
	for (var j = 0; j < 6; j++) {
		let m = 0.5 * (lo + hi);
		let q = start + r * m;
		if (eye_z(depth_at(frag_of(q))) - q.z > 0.0) {
			hi = m;
		} else {
			lo = m;
		}
	}
	let sfc = frag_of(start + r * hi);
	let c = textureSampleLevel(scene_tex, scene_samp, sfc / vec2<f32>(textureDimensions(scene_tex)), 0.0).rgb;
	let e = min(sfc - u.vp.xy, u.vp.xy + u.vp.zw - sfc) / u.vp.zw;
	w *= smoothstep(0.0, 0.08, min(e.x, e.y)) * (1.0 - smoothstep(0.7 * u.misc.x, u.misc.x, hi));
	var out = c;
	if (env.a > 0.0) {
		// the probe where the hit fades
		out = mix(env.rgb, c, w / max(fresnel, 1e-5));
		w = fresnel;
	}
	if (show()) {
		return vec4<f32>(out * w, 1.0);
	}
	return vec4<f32>(out, w);
}

// The reflections over the view, blurred (the surfaces are rough, and it
// smooths the dither): a 3x3 tent two pixels apart, of the reflective
// neighbours at about the same depth, weighted by their weights.
@fragment
fn fs_blend(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let c0 = textureLoad(scene_tex, texel(fc), 0);
	if (show()) {
		return c0;
	}
	if (c0.a < 0.0) {
		return vec4<f32>(0.0);
	}
	let z0 = eye_z(depth_at(fc));
	let tol = 0.02 * abs(z0) + 2.0;
	var rgb = vec3<f32>(0.0);
	var a = 0.0;
	var k_sum = 0.0;
	for (var y = -1; y <= 1; y++) {
		for (var x = -1; x <= 1; x++) {
			let o = fc + vec2<f32>(f32(x), f32(y)) * 2.0;
			let c = textureLoad(scene_tex, texel(o), 0);
			if (c.a < 0.0 || abs(eye_z(depth_at(o)) - z0) > tol) {
				continue;
			}
			let k = f32((2 - abs(x)) * (2 - abs(y)));
			rgb += c.rgb * c.a * k;
			a += c.a * k;
			k_sum += k;
		}
	}
	return vec4<f32>(rgb / max(a, 1e-5), a / k_sum);
}
