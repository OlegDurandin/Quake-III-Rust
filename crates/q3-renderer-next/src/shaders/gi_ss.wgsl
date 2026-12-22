// gi_common.wgsl's tracing without ray tracing hardware: the ray marched
// through the depth buffer; a hit's normal from the depth around it, no
// shadows from the lights (`visible` is 1).

const SS_STEPS: i32 = 24;

fn pixel_of(q: vec3<f32>) -> vec3<f32> {
	let c = u.view_proj * vec4<f32>(q, 1.0);
	let ndc = c.xyz / c.w;
	return vec3<f32>(u.vp.xy + vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * u.vp.zw, ndc.z);
}

fn trace(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> Hit {
	let none = Hit(false, vec3<f32>(0.0), vec3<f32>(0.0));
	// steps growing by 1.15 up to tmax
	var step = tmax * 0.15 / (pow(1.15, f32(SS_STEPS)) - 1.0);
	var t = step;
	for (var i = 0; i < SS_STEPS; i++) {
		let q = o + d * t;
		let s = pixel_of(q);
		if (any(s.xy < u.vp.xy) || any(s.xy >= u.vp.xy + u.vp.zw) || s.z <= 0.0 || s.z >= 1.0) {
			return none;
		}
		let sd = depth_at(s.xy);
		if (!skipped(sd) && s.z > sd) {
			let w = world_at(s.xy, sd);
			// behind the surface by less than a thickness
			if (distance(u.eye.xyz, q) - distance(u.eye.xyz, w) < step + 16.0) {
				return Hit(true, w, normal_at(s.xy, w));
			}
			return none;
		}
		step *= 1.15;
		t += step;
	}
	return none;
}

fn visible(a: vec3<f32>, b: vec3<f32>) -> f32 {
	return 1.0;
}
