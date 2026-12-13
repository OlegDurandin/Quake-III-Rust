// Present: the floating-point scene to display values.
//
// Retail's ramp is `clamp( 2^bits * pow( c, 1 / gamma ) )` in bytes; the
// same in floating point, with the exponential shoulder of `r_tonemap`
// above the knee in place of the clamp (`tonemap_table` in tr_image.rs).
// Then the colour grading, on the display-referred value.

struct Present {
	scale: f32,
	inv_gamma: f32,
	tonemap: f32,
	knee: f32,
	saturation: f32,
	contrast: f32,
	srgb_out: f32,
	// 1, or the display's headroom on an HDR output: the shoulder rolls
	// off to it instead of to 1
	peak: f32,
};

@group(0) @binding(0) var<uniform> u: Present;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

fn shoulder(y: vec3<f32>) -> vec3<f32> {
	let k = u.knee;
	let r = u.peak - k;
	let soft = k + r * (1.0 - exp(-(y - k) / r));
	return select(y, soft, y >= vec3<f32>(k));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	var c = max(textureSampleLevel(scene, samp, in.uv, 0.0).rgb, vec3<f32>(0.0));
	if (u.inv_gamma != 1.0) {
		c = pow(c, vec3<f32>(u.inv_gamma));
	}
	c = c * u.scale;
	if (u.tonemap > 0.5) {
		c = shoulder(c);
	} else {
		c = min(c, vec3<f32>(u.peak));
	}
	// grading: saturation about the luma, contrast about mid grey
	let l = luma(c);
	c = mix(vec3<f32>(l), c, u.saturation);
	c = (c - 0.5) * u.contrast + 0.5;
	return finish(c, u.srgb_out, u.peak);
}
