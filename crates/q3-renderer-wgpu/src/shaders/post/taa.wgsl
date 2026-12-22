// Temporal antialiasing (taa.rs): blends the view with its reprojected
// history and writes the result into the scene and the next history.
//
// Coordinates: `@builtin(position).xy` are framebuffer pixels (top left
// origin), the same in the scene, depth and history textures. NDC +y is up.
// Depth is wgpu's 0..1 window depth (GL's, see ssao.wgsl): the weapon is
// below 0.3, the sky at 1.

struct Taa {
	// the view: x, y, w, h in pixels
	vp: vec4<f32>,
	// 1 / scene size, the weight of the current frame, 1 if there is history
	params: vec4<f32>,
	// scene size, the variance clip's gamma, unused
	size: vec4<f32>,
	// (NDC x, y, depth, 1) now -> clip space last frame
	reproj: mat4x4<f32>,
	// the same by the rotation alone, for the sky
	reproj_sky: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> u: Taa;
@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var samp: sampler;
// motion vectors of moving models (crate::motion; a 1x1 zero texture
// when there are none): last frame's NDC x, y, this frame's window depth,
// 1 where written
@group(0) @binding(5) var motion: texture_2d<f32>;

// motion::DEPTH_TOLERANCE: a motion vector is the pixel's when its depth
// is the scene's within this fraction of the distance
const MOTION_DEPTH_TOLERANCE: f32 = 0.01;

struct Out {
	@location(0) scene: vec4<f32>,
	@location(1) history: vec4<f32>,
};

fn max3(c: vec3<f32>) -> f32 {
	return max(c.r, max(c.g, c.b));
}

// HDR highlights squeezed: the brightest channel m > 1 goes to 2 - 1 / m
// (the hue kept); 0..1 is untouched. `expand` undoes it.
fn compress(c: vec3<f32>) -> vec3<f32> {
	let m = max3(c);
	if (m <= 1.0) {
		return c;
	}
	return c * ((2.0 - 1.0 / m) / m);
}

fn expand(c: vec3<f32>) -> vec3<f32> {
	let m = min(max3(c), 1.999);
	if (m <= 1.0) {
		return c;
	}
	return c * ((1.0 / (2.0 - m)) / m);
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b, -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
	return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// The current frame at pixel `p`, kept inside the view, squeezed, YCoCg.
fn neighbour(p: vec2<i32>) -> vec3<f32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return to_ycocg(compress(max(textureLoad(current, clamp(p, lo, hi), 0).rgb, vec3<f32>(0.0))));
}

// The history at `uv` through a Catmull-Rom filter of 5 bilinear taps
// (the four corner taps of the 4x4 kernel have small weights and are left
// out; the rest renormalised).
fn history_catmull_rom(uv: vec2<f32>) -> vec3<f32> {
	let size = u.size.xy;
	let pos = uv * size;
	let p1 = floor(pos - 0.5) + 0.5;
	let f = pos - p1;
	let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
	let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
	let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
	let w3 = f * f * (-0.5 + 0.5 * f);
	let w12 = w1 + w2;
	let t0 = (p1 - 1.0) / size;
	let t3 = (p1 + 2.0) / size;
	let t12 = (p1 + w2 / w12) / size;
	var c = textureSampleLevel(history, samp, vec2<f32>(t12.x, t0.y), 0.0).rgb * (w12.x * w0.y);
	c += textureSampleLevel(history, samp, vec2<f32>(t0.x, t12.y), 0.0).rgb * (w0.x * w12.y);
	c += textureSampleLevel(history, samp, t12, 0.0).rgb * (w12.x * w12.y);
	c += textureSampleLevel(history, samp, vec2<f32>(t3.x, t12.y), 0.0).rgb * (w3.x * w12.y);
	c += textureSampleLevel(history, samp, vec2<f32>(t12.x, t3.y), 0.0).rgb * (w12.x * w3.y);
	let wsum = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
	return max(c / wsum, vec3<f32>(0.0));
}

// `q` pulled along the line to the box's centre until it is inside the
// box `lo`..`hi`.
fn clip_box(q: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> vec3<f32> {
	let c = 0.5 * (hi + lo);
	let e = 0.5 * (hi - lo) + vec3<f32>(1e-5);
	let v = q - c;
	let a = abs(v / e);
	let m = max(a.x, max(a.y, a.z));
	if (m > 1.0) {
		return c + v / m;
	}
	return q;
}

@fragment
fn fs_main(in: VsOut) -> Out {
	let p = vec2<i32>(in.pos.xy);
	let raw = textureLoad(current, p, 0);
	let d = textureLoad(depth_tex, p, 0);
	let cur = raw.rgb;
	var o: Out;
	o.scene = raw;
	// the weapon: as drawn, and marked so the next frame takes no history
	// from where it was
	if (d < 0.3) {
		o.history = vec4<f32>(cur, 0.0);
		return o;
	}
	o.history = vec4<f32>(cur, 1.0);
	if (u.params.w < 0.5) {
		return o;
	}

	// the 3x3 neighbourhood: box and moments
	var lo = vec3<f32>(1e9);
	var hi = vec3<f32>(-1e9);
	var m1 = vec3<f32>(0.0);
	var m2 = vec3<f32>(0.0);
	for (var y = -1; y <= 1; y++) {
		for (var x = -1; x <= 1; x++) {
			let c = neighbour(p + vec2<i32>(x, y));
			lo = min(lo, c);
			hi = max(hi, c);
			m1 += c;
			m2 += c * c;
		}
	}

	// where this point was last frame: a moving model's own motion, or
	// the camera's reprojection of a static point
	var pn = vec2<f32>(0.0);
	let mv = textureLoad(motion, min(p, vec2<i32>(textureDimensions(motion)) - 1), 0);
	if (mv.w > 0.5 && abs(mv.z - d) <= MOTION_DEPTH_TOLERANCE * max(1.0 - d, 1e-6)) {
		pn = mv.xy;
	} else {
		let t = (in.pos.xy - u.vp.xy) / u.vp.zw;
		let ndc = vec2<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
		var m = u.reproj;
		if (d >= 0.99999) {
			m = u.reproj_sky;
		}
		let clip = m * vec4<f32>(ndc, d, 1.0);
		if (clip.w <= 0.0) {
			return o;
		}
		pn = clip.xy / clip.w;
	}
	let pfc = u.vp.xy + vec2<f32>(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5) * u.vp.zw;
	if (any(pfc < u.vp.xy) || any(pfc > u.vp.xy + u.vp.zw)) {
		return o;
	}
	let uv = pfc * u.params.xy;
	// covered by the weapon last frame (or next to it)
	if (textureSampleLevel(history, samp, uv, 0.0).a < 0.999) {
		return o;
	}
	var h = to_ycocg(compress(history_catmull_rom(uv)));

	// the variance clip inside the min/max box
	let mean = m1 / 9.0;
	let sigma = sqrt(max(m2 / 9.0 - mean * mean, vec3<f32>(0.0)));
	let g = u.size.z;
	let vlo = max(lo, mean - g * sigma);
	let vhi = min(hi, mean + g * sigma);
	h = clip_box(h, vlo, vhi);

	let c = to_ycocg(compress(max(cur, vec3<f32>(0.0))));
	let res = max(expand(from_ycocg(mix(h, c, u.params.z))), vec3<f32>(0.0));
	o.scene = vec4<f32>(res, raw.a);
	o.history = vec4<f32>(res, 1.0);
	return o;
}
