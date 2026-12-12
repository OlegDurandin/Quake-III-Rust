// Bloom composite (bloom.rs COMBINE_SRC): the sum of the levels, scaled by
// the intensity, added onto the view by the blend state.

struct Combine {
	intensity: f32,
	pad0: f32,
	pad1: f32,
	pad2: f32,
};

@group(0) @binding(0) var<uniform> u: Combine;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var l0: texture_2d<f32>;
@group(0) @binding(3) var l1: texture_2d<f32>;
@group(0) @binding(4) var l2: texture_2d<f32>;
@group(0) @binding(5) var l3: texture_2d<f32>;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	let uv = in.uv;
	let c = textureSampleLevel(l0, samp, uv, 0.0).rgb + textureSampleLevel(l1, samp, uv, 0.0).rgb
		+ textureSampleLevel(l2, samp, uv, 0.0).rgb + textureSampleLevel(l3, samp, uv, 0.0).rgb;
	return vec4<f32>(c * u.intensity, 1.0);
}
