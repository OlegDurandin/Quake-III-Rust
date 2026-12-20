// The environment's reflection for lit.wgsl's static pass (our extension,
// probes.rs): replaces the `env_light` stub, with the probes in group 3.

struct EnvUniforms {
	// the cell grid: origin and cell size
	grid: vec4<f32>,
	// cells along each axis, then the cube maps' mip levels
	dims: vec4<f32>,
};

struct EnvProbe {
	origin: vec4<f32>,
	mins: vec4<f32>,
	maxs: vec4<f32>,
};

@group(3) @binding(0) var env_cubes: texture_cube_array<f32>;
@group(3) @binding(1) var env_samp: sampler;
@group(3) @binding(2) var<storage, read> env_probes: array<EnvProbe>;
@group(3) @binding(3) var env_cells: texture_3d<u32>;
@group(3) @binding(4) var<uniform> env: EnvUniforms;

// What the probe of world point `pos`'s cell sees in the mirror direction
// of `v` (towards the eye) about `n`, blurred for roughness `rough` (its
// mip level), the ray corrected for the probe's box; alpha 1.
fn env_light(pos: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec4<f32> {
	let r = reflect(-v, n);
	let hi = vec3<i32>(env.dims.xyz) - vec3<i32>(1);
	let c = clamp(vec3<i32>(floor((pos - env.grid.xyz) / env.grid.w)), vec3<i32>(0), hi);
	let i = textureLoad(env_cells, c, 0).r;
	let p = env_probes[i];
	var dir = r;
	if (all(pos > p.mins.xyz - vec3<f32>(1.0)) && all(pos < p.maxs.xyz + vec3<f32>(1.0))) {
		let inv = 1.0 / select(r, vec3<f32>(1e-6), abs(r) < vec3<f32>(1e-6));
		let far = max((p.maxs.xyz - pos) * inv, (p.mins.xyz - pos) * inv);
		let t = min(min(far.x, far.y), far.z);
		if (t > 0.0) {
			// rough reflections keep more of the plain direction (the
			// box is only a guess of the room)
			dir = mix(pos + r * t - p.origin.xyz, r * length(pos + r * t - p.origin.xyz), rough * rough);
		}
	}
	let lod = clamp(rough, 0.0, 1.0) * (env.dims.w - 1.0);
	// the cube maps' x is mirrored (q3_renderer::probes::cube_dir)
	return vec4<f32>(textureSampleLevel(env_cubes, env_samp, vec3<f32>(-dir.x, dir.y, dir.z), i32(i), lod).rgb, 1.0);
}
