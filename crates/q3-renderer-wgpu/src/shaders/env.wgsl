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

fn env_on() -> bool {
	return true;
}

// The probe of world point `pos`'s cell.
fn env_probe(pos: vec3<f32>) -> u32 {
	let hi = vec3<i32>(env.dims.xyz) - vec3<i32>(1);
	let c = clamp(vec3<i32>(floor((pos - env.grid.xyz) / env.grid.w)), vec3<i32>(0), hi);
	return textureLoad(env_cells, c, 0).r;
}

// Probe `i` in world direction `d` at mip level `lod` (the cube maps' x
// is mirrored: q3_renderer::probes::cube_dir).
fn env_sample(i: u32, d: vec3<f32>, lod: f32) -> vec3<f32> {
	return textureSampleLevel(env_cubes, env_samp, vec3<f32>(-d.x, d.y, d.z), i32(i), lod).rgb;
}

// The light around `n` at `pos`: five taps of the probe's blurriest
// level, around the normal and 45 degrees off it (a broad lobe, near a
// cosine's); alpha the mean luminance of its six axis directions.
fn env_irradiance(pos: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
	let i = env_probe(pos);
	let lod = env.dims.w - 1.0;
	let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
	let t = normalize(cross(up, n));
	let b = cross(n, t);
	let c = env_sample(i, n, lod) * 2.0 + env_sample(i, n + t, lod) + env_sample(i, n - t, lod) + env_sample(i, n + b, lod) + env_sample(i, n - b, lod);
	var mean = 0.0;
	mean += luminance(env_sample(i, vec3<f32>(1.0, 0.0, 0.0), lod)) + luminance(env_sample(i, vec3<f32>(-1.0, 0.0, 0.0), lod));
	mean += luminance(env_sample(i, vec3<f32>(0.0, 1.0, 0.0), lod)) + luminance(env_sample(i, vec3<f32>(0.0, -1.0, 0.0), lod));
	mean += luminance(env_sample(i, vec3<f32>(0.0, 0.0, 1.0), lod)) + luminance(env_sample(i, vec3<f32>(0.0, 0.0, -1.0), lod));
	return vec4<f32>(c / 6.0, max(mean / 6.0, 1e-4));
}

// What the probe of world point `pos`'s cell sees in the mirror direction
// of `v` (towards the eye) about `n`, blurred for roughness `rough` (its
// mip level), the ray corrected for the probe's box; alpha 1.
fn env_light(pos: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec4<f32> {
	let r = reflect(-v, n);
	let i = env_probe(pos);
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
	return vec4<f32>(env_sample(i, dir, lod), 1.0);
}
