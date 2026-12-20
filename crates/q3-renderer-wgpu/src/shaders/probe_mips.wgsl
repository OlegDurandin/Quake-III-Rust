// The blurred mip levels of the reflection probes' cube maps (probes.rs):
// each texel of level k is nine taps of level k - 1 around its direction,
// in cube space (so the faces' edges match).

struct MipUniforms {
	// the face (0..6), the cube (probe), the level's side, the taps'
	// spread (tangent units)
	face: f32,
	cube: f32,
	size: f32,
	spread: f32,
};

@group(0) @binding(0) var src: texture_cube_array<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> m: MipUniforms;

struct VsOut {
	@builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
	let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
	var o: VsOut;
	o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
	return o;
}

// The direction of texel (u, v) (-1..1, v down) of face `face`.
fn face_dir(face: i32, u: f32, v: f32) -> vec3<f32> {
	switch (face) {
		case 0: { return vec3<f32>(1.0, -v, -u); }
		case 1: { return vec3<f32>(-1.0, -v, u); }
		case 2: { return vec3<f32>(u, 1.0, v); }
		case 3: { return vec3<f32>(u, -1.0, -v); }
		case 4: { return vec3<f32>(u, -v, 1.0); }
		default: { return vec3<f32>(-u, -v, -1.0); }
	}
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	let uv = in.pos.xy / m.size * 2.0 - vec2<f32>(1.0);
	let d = normalize(face_dir(i32(m.face), uv.x, uv.y));
	let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(d.y) > 0.9);
	let t = normalize(cross(up, d));
	let b = cross(d, t);
	var sum = vec3<f32>(0.0);
	var w_sum = 0.0;
	for (var y = -1; y <= 1; y++) {
		for (var x = -1; x <= 1; x++) {
			let w = f32((2 - abs(x)) * (2 - abs(y)));
			let dir = d + (t * f32(x) + b * f32(y)) * m.spread;
			sum += textureSampleLevel(src, samp, dir, i32(m.cube), 0.0).rgb * w;
			w_sum += w;
		}
	}
	return vec4<f32>(sum / w_sum, 1.0);
}
