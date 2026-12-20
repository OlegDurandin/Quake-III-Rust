// Volumetric light (volumetric.rs): `fs_trace` marches each view ray at
// half resolution through the world's sun map and writes its length in
// sunlight and the eye distance; `fs_blend` puts the light in the air over
// the view from a depth-weighted 4x4 of those: the sunlit air scatters
// the sun towards the eye and dims what lies behind it by the same
// transmittance (rgb added, alpha the factor the view is multiplied by).
//
// Coordinates as in ssao.wgsl: `@builtin(position).xy` are framebuffer
// pixels, origin at the top left; NDC +y is up; depth is GL's window
// depth, so the weapon is below 0.3 and the sky at 1.

struct Volumetric {
	// GL eye space to the sun map's clip space
	eye_to_light: mat4x4<f32>,
	// the view: x, y, w, h in pixels; and in the half-size target
	vp: vec4<f32>,
	half: vec4<f32>,
	// x and y scale of the projection, then eye z = -proj.w / ( d + proj.z )
	proj: vec4<f32>,
	// off-centre terms of the projection, steps, the map's bias
	off: vec4<f32>,
	// towards the sun in eye space, anisotropy
	sun: vec4<f32>,
	// the sun's colour, density
	color: vec4<f32>,
	// reach, reach through the sky, show, unused
	misc: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Volumetric;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var sun_map: texture_depth_2d;
@group(0) @binding(3) var sun_samp: sampler_comparison;
// `fs_blend`'s: the half-size result of `fs_trace`
@group(0) @binding(4) var vol_tex: texture_2d<f32>;

// The full-size texel under `fc`, kept inside the view.
fn texel(fc: vec2<f32>) -> vec2<i32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return clamp(vec2<i32>(floor(fc)), lo, hi);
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

// Interleaved gradient noise: the dither of the march's start.
fn dither(fc: vec2<f32>) -> f32 {
	return fract(52.9829189 * fract(dot(fc, vec2<f32>(0.06711056, 0.00583715))));
}

// Whether the sun reaches the point at sun map coordinates `c` (off the
// map it does), filtered.
fn sunlit(c: vec3<f32>) -> f32 {
	let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
	if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z < 0.0) {
		return 1.0;
	}
	return textureSampleCompareLevel(sun_map, sun_samp, uv, c.z - u.off.w);
}

@fragment
fn fs_trace(in: VsOut) -> @location(0) vec4<f32> {
	// the top left pixel of the 2x2 block
	let fc = u.vp.xy + floor(in.pos.xy - u.half.xy) * 2.0 + 0.5;
	let d = textureLoad(depth_tex, texel(fc), 0);
	if (d < 0.3) {
		return vec4<f32>(0.0);
	}
	let p = eye_pos(fc, d);
	let dist = length(p);
	let reach = select(u.misc.x, u.misc.y, d >= 0.99999);
	let len = min(dist, reach);
	let start = (u.eye_to_light * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
	let end = (u.eye_to_light * vec4<f32>(p * (len / dist), 1.0)).xyz;
	let steps = u.off.z;
	let j = dither(in.pos.xy);
	var lit = 0.0;
	for (var i = 0.0; i < steps; i += 1.0) {
		lit += sunlit(mix(start, end, (i + j) / steps));
	}
	return vec4<f32>(lit / steps * len, dist, 0.0, 0.0);
}

// The length in sunlight at `fc` (full size) from the half-size result:
// a 4x4 tent of the texels around it, weighted by closeness in eye
// distance to `dist`.
fn length_at(fc: vec2<f32>, dist: f32) -> f32 {
	let h = u.half.xy + (fc - u.vp.xy) * 0.5 - 0.5;
	let base = floor(h);
	let f = h - base;
	let lo = vec2<i32>(u.half.xy);
	let hi = lo + vec2<i32>(u.half.zw) - vec2<i32>(1);
	let tol = 0.05 * dist + 4.0;
	var sum = 0.0;
	var wsum = 0.0;
	for (var y = -1; y <= 2; y++) {
		for (var x = -1; x <= 2; x++) {
			let o = vec2<f32>(f32(x), f32(y));
			let t = textureLoad(vol_tex, clamp(vec2<i32>(base + o), lo, hi), 0).rg;
			let k = max(0.0, 1.5 - abs(o.x - f.x) * 0.75) * max(0.0, 1.5 - abs(o.y - f.y) * 0.75);
			let w = k * max(0.0, 1.0 - abs(t.g - dist) / tol);
			sum += t.r * w;
			wsum += w;
		}
	}
	return select(0.0, sum / wsum, wsum > 1e-4);
}

@fragment
fn fs_blend(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let d = textureLoad(depth_tex, texel(fc), 0);
	if (d < 0.3) {
		return vec4<f32>(0.0, 0.0, 0.0, 1.0);
	}
	let p = eye_pos(fc, d);
	let dist = length(p);
	let len = length_at(fc, dist);
	let c = dot(p / dist, u.sun.xyz);
	let g = u.sun.w;
	let phase = (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * c, 1.5);
	let t = exp(-u.color.a * len);
	let light = u.color.rgb * phase * (1.0 - t);
	return vec4<f32>(light, select(t, 1.0, u.misc.z > 0.5));
}
