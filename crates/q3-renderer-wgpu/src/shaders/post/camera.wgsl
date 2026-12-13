// The camera's effects on the main view (camera.rs): `fs_dof` (depth of
// field), `fs_motion` (motion blur), `fs_lens` (chromatic aberration,
// vignette, film grain). Each reads `src`, a copy of the view, and writes
// the scene.
//
// Coordinates: `@builtin(position).xy` are framebuffer pixels (top left
// origin), the same in the scene, its copy and the depth. NDC +y is up.
// Depth is wgpu's 0..1 window depth (as GL's, see ssao.wgsl): the weapon is
// below 0.3, the sky at 1.

struct Camera {
	// (NDC x, y, depth, 1) now -> clip space last frame
	reproj: mat4x4<f32>,
	// the same by the rotation alone, for the sky
	reproj_sky: mat4x4<f32>,
	// the view: x, y, w, h in pixels
	vp: vec4<f32>,
	// x and y scale of the projection, then eye z = -proj.w / ( d + proj.z )
	proj: vec4<f32>,
	// off-centre terms of the projection, scene size
	off: vec4<f32>,
	// blur radius scale, cap (pixels)
	dof: vec4<f32>,
	// motion scale, cap (pixels)
	motion: vec4<f32>,
	// vignette, grain, chromatic aberration (pixels), seed
	lens: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Camera;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var src: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;

const DOF_TAPS: i32 = 24;
const MOTION_TAPS: i32 = 8;
const GOLDEN_ANGLE: f32 = 2.39996323;

// The texel under `fc`, kept inside the view.
fn texel(fc: vec2<f32>) -> vec2<i32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return clamp(vec2<i32>(floor(fc)), lo, hi);
}

fn depth_at(fc: vec2<f32>) -> f32 {
	return textureLoad(depth_tex, texel(fc), 0);
}

// The copy, bilinear at `fc`, kept inside the view.
fn colour(fc: vec2<f32>) -> vec3<f32> {
	let p = clamp(fc, u.vp.xy + 0.5, u.vp.xy + u.vp.zw - 0.5);
	return textureSampleLevel(src, samp, p / u.off.zw, 0.0).rgb;
}

// Distance in front of the eye at window depth `d`.
fn eye_dist(d: f32) -> f32 {
	return u.proj.w / (d + u.proj.z);
}

// The weapon (RF_DEPTHHACK: depth range 0..0.3).
fn weapon(d: f32) -> bool {
	return d < 0.3;
}

// --- depth of field

// The blur radius in pixels at distance `z` (camera.rs:
// circle_of_confusion).
fn coc(z: f32, focus: f32) -> f32 {
	return min(u.dof.x * abs(1.0 - focus / z), u.dof.y);
}

// What is under the crosshair: the mean distance of five pixels about the
// view's centre (the weapon left out; all of it weapon: far).
fn focus() -> f32 {
	let c = u.vp.xy + 0.5 * u.vp.zw;
	let s = 0.03 * u.vp.w;
	var sum = 0.0;
	var n = 0.0;
	for (var i = 0; i < 5; i++) {
		var o = vec2<f32>(0.0);
		if (i > 0) {
			let a = f32(i) * 1.5707963;
			o = s * vec2<f32>(cos(a), sin(a));
		}
		let d = depth_at(c + o);
		if (!weapon(d)) {
			sum += eye_dist(d);
			n += 1.0;
		}
	}
	if (n == 0.0) {
		return eye_dist(1.0);
	}
	return sum / n;
}

@fragment
fn fs_dof(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let p = vec2<i32>(fc);
	let raw = textureLoad(src, p, 0);
	let d = textureLoad(depth_tex, p, 0);
	if (weapon(d)) {
		return raw;
	}
	let f = focus();
	let z = eye_dist(d);
	let c0 = coc(z, f);
	var sum = raw.rgb;
	var wsum = 1.0;
	// taps spread over the largest radius; each counts if its own blur
	// reaches this pixel, and one behind this pixel blurs at most as much
	// as it (a sharp edge doesn't take in the blurred background)
	let spin = fract(sin(dot(fc, vec2<f32>(12.9898, 78.233))) * 43758.547) * 6.2831853;
	for (var i = 0; i < DOF_TAPS; i++) {
		let r = u.dof.y * sqrt((f32(i) + 0.5) / f32(DOF_TAPS));
		let a = f32(i) * GOLDEN_ANGLE + spin;
		let q = fc + r * vec2<f32>(cos(a), sin(a));
		let dt = depth_at(q);
		if (weapon(dt)) {
			continue;
		}
		let zt = eye_dist(dt);
		var ct = coc(zt, f);
		if (zt > z) {
			ct = min(ct, c0);
		}
		let w = clamp(ct - r + 0.5, 0.0, 1.0);
		sum += colour(q) * w;
		wsum += w;
	}
	return vec4<f32>(sum / wsum, raw.a);
}

// --- motion blur

@fragment
fn fs_motion(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let p = vec2<i32>(fc);
	let raw = textureLoad(src, p, 0);
	let d = textureLoad(depth_tex, p, 0);
	if (weapon(d)) {
		return raw;
	}
	// where this point was in the previous frame
	let t = (fc - u.vp.xy) / u.vp.zw;
	let ndc = vec2<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
	var m = u.reproj;
	if (d >= 0.99999) {
		m = u.reproj_sky;
	}
	let clip = m * vec4<f32>(ndc, d, 1.0);
	if (clip.w <= 0.0) {
		return raw;
	}
	let pn = clip.xy / clip.w;
	let prev = u.vp.xy + vec2<f32>(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5) * u.vp.zw;
	var v = (fc - prev) * u.motion.x;
	let len = length(v);
	if (len < 0.5) {
		return raw;
	}
	if (len > u.motion.y) {
		v *= u.motion.y / len;
	}
	// along the motion, centred on the pixel; the weapon not smeared in
	var sum = vec3<f32>(0.0);
	var n = 0.0;
	let jitter = fract(sin(dot(fc, vec2<f32>(12.9898, 78.233))) * 43758.547) - 0.5;
	for (var i = 0; i < MOTION_TAPS; i++) {
		let q = fc + v * ((f32(i) + 0.5 + jitter) / f32(MOTION_TAPS) - 0.5);
		if (weapon(depth_at(q))) {
			continue;
		}
		sum += colour(q);
		n += 1.0;
	}
	if (n == 0.0) {
		return raw;
	}
	return vec4<f32>(sum / n, raw.a);
}

// --- lens

fn hash(p: vec2<f32>) -> f32 {
	let q = fract(p * vec2<f32>(0.1031, 0.1030));
	let r = q + dot(q, q.yx + 33.33);
	return fract((r.x + r.y) * r.x);
}

@fragment
fn fs_lens(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let raw = textureLoad(src, vec2<i32>(fc), 0);
	// -1..1 across the view's height, the centre at 0
	let half = 0.5 * u.vp.zw;
	let q = (fc - u.vp.xy - half) / half.y;
	var c = raw.rgb;
	if (u.lens.z > 0.0) {
		let o = q * u.lens.z;
		c = vec3<f32>(colour(fc + o).r, c.g, colour(fc - o).b);
	}
	// 1 at the corners
	let aspect = half.x / half.y;
	let r2 = dot(q, q) / (aspect * aspect + 1.0);
	c *= 1.0 - u.lens.x * r2 * r2;
	if (u.lens.y > 0.0) {
		let n = hash(fc + vec2<f32>(u.lens.w * 17.0, u.lens.w * 31.0)) * 2.0 - 1.0;
		c *= 1.0 + u.lens.y * n;
	}
	return vec4<f32>(max(c, vec3<f32>(0.0)), raw.a);
}
