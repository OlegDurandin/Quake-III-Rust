// Contrast-adaptive sharpening in the manner of AMD's CAS (written from the
// algorithm): a cross-shaped unsharp kernel whose negative lobe is scaled
// per channel by how much headroom the 3x3 neighbourhood leaves before it
// would clip, so flat and already-contrasty areas are sharpened little and
// nothing rings past black or white.
//
// strength 0 is the identity (lobe 0); 1 gives CAS's strongest lobe, -1/5
// at full headroom. In between the lobe is `strength * -1 / mix( 8, 5,
// strength )`.

struct Sharpen {
	strength: f32,
	srgb_out: f32,
	peak: f32,
	pad: f32,
};

@group(0) @binding(0) var<uniform> u: Sharpen;
@group(0) @binding(1) var src: texture_2d<f32>;

fn fetch(p: vec2<i32>) -> vec3<f32> {
	let hi = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
	return textureLoad(src, clamp(p, vec2<i32>(0), hi), 0).rgb;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	let c = vec2<i32>(floor(in.pos.xy));
	// a b c
	// d e f
	// g h i
	let a = fetch(c + vec2<i32>(-1, -1));
	let b = fetch(c + vec2<i32>(0, -1));
	let cc = fetch(c + vec2<i32>(1, -1));
	let d = fetch(c + vec2<i32>(-1, 0));
	let e = fetch(c);
	let f = fetch(c + vec2<i32>(1, 0));
	let g = fetch(c + vec2<i32>(-1, 1));
	let h = fetch(c + vec2<i32>(0, 1));
	let i = fetch(c + vec2<i32>(1, 1));
	// soft minimum and maximum: the cross plus the whole 3x3, range 0..2
	let cross_min = min(min(min(d, e), min(f, b)), h);
	let cross_max = max(max(max(d, e), max(f, b)), h);
	let lo = cross_min + min(cross_min, min(min(a, cc), min(g, i)));
	let hi = cross_max + max(cross_max, max(max(a, cc), max(g, i)));
	// headroom before clipping, relative to the maximum
	let amp = sqrt(clamp(min(lo, vec3<f32>(2.0) - hi) / max(hi, vec3<f32>(1e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
	let k = u.strength;
	let w = amp * (k * -1.0 / mix(8.0, 5.0, k));
	let out = ((b + d + f + h) * w + e) / (1.0 + 4.0 * w);
	return finish(out, u.srgb_out, u.peak);
}
