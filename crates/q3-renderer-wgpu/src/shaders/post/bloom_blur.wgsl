// Bloom blur (bloom.rs BLUR_SRC): a 9-tap Gaussian along `dir` in 5
// bilinear fetches. The weights and offsets come from `gaussian_taps`.

struct Blur {
	// one texel along the blur direction
	dir: vec2<f32>,
	pad: vec2<f32>,
	// centre weight, then the weight and offset of the two outer pairs
	weights: vec4<f32>,
	offsets: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Blur;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	let uv = in.uv;
	let o1 = u.dir * u.offsets.y;
	let o2 = u.dir * u.offsets.z;
	var c = textureSampleLevel(src, samp, uv, 0.0).rgb * u.weights.x;
	c += (textureSampleLevel(src, samp, uv + o1, 0.0).rgb + textureSampleLevel(src, samp, uv - o1, 0.0).rgb) * u.weights.y;
	c += (textureSampleLevel(src, samp, uv + o2, 0.0).rgb + textureSampleLevel(src, samp, uv - o2, 0.0).rgb) * u.weights.z;
	return vec4<f32>(c, 1.0);
}
