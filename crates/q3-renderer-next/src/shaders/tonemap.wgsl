// Tone mapping of the new renderer (stage 3, step 1): the floating-point
// scene to display values. Prepended by the shared post code (VsOut,
// vs_main, luma, finish).
//
// The scene holds what retail would put in its framebuffer before the
// gamma ramp, so the first step is retail's own: `2^bits * c^(1/gamma)`,
// the display value. The operators then work in linear light: the display
// value is decoded with the sRGB curve (extended past 1 for overbright
// light), exposed, mapped, and encoded again.
//
//   op 0  retail: the clip, or the `r_tonemap` shoulder, in display values
//   op 1  neutral: nothing changes while every channel is below `knee`
//         of the peak; above it the largest channel rolls off to the peak
//         and the colour keeps its hue and nearly all its saturation
//   op 2  ACES (Narkowicz's fit), with `norm` keeping mid grey in place

struct Tone {
	scale: f32,
	inv_gamma: f32,
	retail_shoulder: f32,
	retail_knee: f32,
	saturation: f32,
	contrast: f32,
	srgb_out: f32,
	peak: f32,
	op: u32,
	exposure: f32,
	knee: f32,
	norm: f32,
};

const NEUTRAL_DESATURATION: f32 = 0.15;

@group(0) @binding(0) var<uniform> u: Tone;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

fn decode(v: vec3<f32>) -> vec3<f32> {
	let lo = v / 12.92;
	let hi = pow((v + 0.055) / 1.055, vec3<f32>(2.4));
	return select(hi, lo, v <= vec3<f32>(0.04045));
}

fn encode(l: vec3<f32>) -> vec3<f32> {
	let lo = l * 12.92;
	let hi = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - 0.055;
	return select(hi, lo, l <= vec3<f32>(0.0031308));
}

fn lum(l: vec3<f32>) -> f32 {
	return dot(l, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The compression of Khronos' "PBR Neutral" (without its toe, so the
// darks stay retail's): the largest channel rolls off above `knee`, the
// colour is scaled with it (hue and saturation kept) and only slightly
// desaturated by how much was taken off, so overbright coloured light
// stays coloured instead of turning white.
fn neutral(l: vec3<f32>, peak: f32) -> vec3<f32> {
	let m = max(l.r, max(l.g, l.b));
	let k = u.knee * peak;
	if (m <= k) {
		return l;
	}
	let d = peak - k;
	let m2 = peak - d * d / (m + d - k);
	let c = l * (m2 / m);
	let g = 1.0 - 1.0 / (NEUTRAL_DESATURATION * (m - m2) + 1.0);
	return mix(c, vec3<f32>(m2), g);
}

fn aces(l: vec3<f32>, peak: f32) -> vec3<f32> {
	let x = l / peak;
	let y = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
	return clamp(y, vec3<f32>(0.0), vec3<f32>(1.0)) * peak;
}

fn retail(d: vec3<f32>) -> vec3<f32> {
	if (u.retail_shoulder > 0.5) {
		let k = u.retail_knee;
		let r = u.peak - k;
		let soft = k + r * (1.0 - exp(-(d - k) / r));
		return select(d, soft, d >= vec3<f32>(k));
	}
	return min(d, vec3<f32>(u.peak));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	var c = max(textureSampleLevel(scene, samp, in.uv, 0.0).rgb, vec3<f32>(0.0));
	if (u.inv_gamma != 1.0) {
		c = pow(c, vec3<f32>(u.inv_gamma));
	}
	c = c * u.scale;
	if (u.op == 0u) {
		c = retail(c * u.exposure);
	} else {
		let lpeak = decode(vec3<f32>(u.peak)).r;
		var l = decode(c) * u.exposure * u.norm;
		if (u.op == 1u) {
			l = neutral(l, lpeak);
		} else {
			l = aces(l, lpeak);
		}
		c = encode(max(l, vec3<f32>(0.0)));
	}
	let g = luma(c);
	c = mix(vec3<f32>(g), c, u.saturation);
	c = (c - 0.5) * u.contrast + 0.5;
	return finish(c, u.srgb_out, u.peak);
}
