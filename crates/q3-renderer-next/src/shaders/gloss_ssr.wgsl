fn ssr_dir(v: vec3<f32>, n: vec3<f32>, fc: vec2<f32>, f0: f32) -> vec3<f32> {
	// Stochastic glossy reflections (gloss.rs): the ray mirrored about a
	// microfacet normal drawn from the GGX distribution, a new one every
	// frame (interleaved gradient noise moved along by the frame, misc.w),
	// left for the TAA to average into a rough reflection that widens with
	// distance. Roughness from the reflectance: chrome sharp, metal floors
	// rougher.
	let a = mix(GLOSS_ROUGH, GLOSS_SHARP, clamp((f0 - 0.1) / 0.15, 0.0, 1.0));
	let a2 = a * a;
	let o = fc + vec2<f32>(5.588238 * u.misc.w);
	let x1 = dither(o);
	let x2 = dither(o.yx + vec2<f32>(37.0, 17.0));
	let cos_t = sqrt((1.0 - x1) / (1.0 + (a2 - 1.0) * x1));
	let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
	let phi = 6.2831853 * x2;
	// a basis around n
	let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
	let t = normalize(cross(up, n));
	let b = cross(n, t);
	let h = normalize(t * (sin_t * cos(phi)) + b * (sin_t * sin(phi)) + n * cos_t);
	let r = reflect(v, h);
	// below the surface: the mirror direction
	return select(reflect(v, n), r, dot(r, n) > 0.05);
}
