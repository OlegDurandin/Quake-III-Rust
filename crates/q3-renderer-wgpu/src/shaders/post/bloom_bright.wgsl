// Bloom bright pass and downsample (bloom.rs BRIGHT_SRC).
//
// Four bilinear taps one source texel off the centre average a 4x4 block.
// The colour is kept in proportion to how far its brightest channel is
// above the threshold, so hues survive (0 passes everything: a plain
// downsample).

struct Bright {
	// the source rectangle, in 0..1 texture coordinates: x, y, w, h
	region: vec4<f32>,
	// one source texel, threshold, unused
	texel: vec2<f32>,
	threshold: f32,
	pad: f32,
};

@group(0) @binding(0) var<uniform> u: Bright;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	let uv = u.region.xy + in.uv * u.region.zw;
	let t = u.texel;
	let c = 0.25 * (textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb
		+ textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb
		+ textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb
		+ textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb);
	let l = max(c.r, max(c.g, c.b));
	return vec4<f32>(c * (max(l - u.threshold, 0.0) / max(l, 0.0001)), 1.0);
}
