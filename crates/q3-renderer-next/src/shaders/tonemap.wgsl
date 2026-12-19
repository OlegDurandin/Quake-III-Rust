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
//   op 1  neutral: luminance is left alone below `knee` and rolls off to
//         the peak above it; the colour keeps its hue, and a channel that
//         would pass the peak is pulled towards the grey of equal
//         luminance instead of being cut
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

fn neutral(l: vec3<f32>, peak: f32) -> vec3<f32> {
	let y = lum(l);
	if (y <= u.knee) {
		return min(l, vec3<f32>(peak));
	}
	let r = peak - u.knee;
	let y2 = u.knee + r * (1.0 - exp(-(y - u.knee) / r));
	var c = l * (y2 / y);
	let m = max(c.r, max(c.g, c.b));
	if (m > peak) {
		c = vec3<f32>(y2) + (c - vec3<f32>(y2)) * ((peak - y2) / (m - y2));
	}
	return c;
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
