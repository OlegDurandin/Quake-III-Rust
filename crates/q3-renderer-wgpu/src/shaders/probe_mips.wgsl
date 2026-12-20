// The blurred mip levels of the reflection probes' cube maps (probes.rs):
// each texel of level k is nine taps of level k - 1 around its direction,
// in cube space (so the faces' edges match). One dispatch per level, over
// every face of every probe (z: the array layer, probe * 6 + face).

struct MipUniforms {
	// the level's side, the taps' spread (tangent units)
	size: u32,
	spread: f32,
};

@group(0) @binding(0) var src: texture_cube_array<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var dst: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(3) var<uniform> m: MipUniforms;

// The direction of texel (u, v) (-1..1, v down) of face `face`.
fn face_dir(face: u32, u: f32, v: f32) -> vec3<f32> {
	switch (face) {
		case 0u: { return vec3<f32>(1.0, -v, -u); }
		case 1u: { return vec3<f32>(-1.0, -v, u); }
		case 2u: { return vec3<f32>(u, 1.0, v); }
		case 3u: { return vec3<f32>(u, -1.0, -v); }
		case 4u: { return vec3<f32>(u, -v, 1.0); }
		default: { return vec3<f32>(-u, -v, -1.0); }
	}
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
	if (id.x >= m.size || id.y >= m.size) {
		return;
	}
	let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / f32(m.size) * 2.0 - vec2<f32>(1.0);
	let d = normalize(face_dir(id.z % 6u, uv.x, uv.y));
	let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(d.y) > 0.9);
	let t = normalize(cross(up, d));
	let b = cross(d, t);
	let cube = i32(id.z / 6u);
	var sum = vec3<f32>(0.0);
	var w_sum = 0.0;
	for (var y = -1; y <= 1; y++) {
		for (var x = -1; x <= 1; x++) {
			let w = f32((2 - abs(x)) * (2 - abs(y)));
			let dir = d + (t * f32(x) + b * f32(y)) * m.spread;
			sum += textureSampleLevel(src, samp, dir, cube, 0.0).rgb * w;
			w_sum += w;
		}
	}
	textureStore(dst, vec2<i32>(id.xy), i32(id.z), vec4<f32>(sum / w_sum, 1.0));
}
