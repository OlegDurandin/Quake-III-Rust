fn fs_ao(in: VsOut) -> @location(0) vec4<f32> {
	// GTAO (Jimenez et al. 2016) in place of the hemisphere kernel: per
	// slice through the view vector, the highest horizon on each side
	// along the screen, then the cosine-weighted visible arc between them
	// in closed form (ao.rs has the CPU mirror). 2 slices x 2 sides x 4
	// steps: the 16 depth reads of the kernel it replaces.
	let fc = in.pos.xy;
	let d = depth_at(fc);
	let p = eye_pos(fc, d);
	// derivatives before any branch: they need uniform control flow
	var n = normalize(cross(dpdx(p), dpdy(p)));
	if (dot(n, p) > 0.0) {
		n = -n;
	}
	if (skipped(d)) {
		return vec4<f32>(1.0);
	}
	let radius = u.off.z;
	let v = normalize(-p);
	// the radius in pixels at this depth
	let rpx = radius * u.proj.x * 0.5 * u.vp.z / max(-p.z, 1e-3);
	if (rpx < 2.0) {
		return vec4<f32>(1.0);
	}
	let q = floor(fc) % vec2<f32>(4.0);
	let noise = (q.x * 4.0 + q.y + 0.5) / 16.0;
	let jitter = fract(noise * 7.0);
	// the falloff of XeGTAO: full weight to 0.385 of the radius, none at it
	let falloff_from = radius * (1.0 - 0.615);
	let falloff_mul = -1.0 / (radius * 0.615);
	let falloff_add = falloff_from / (radius * 0.615) + 1.0;
	var vis = 0.0;
	for (var slice = 0; slice < 2; slice++) {
		let phi = (f32(slice) + noise) * 1.5707963;
		let omega = vec2<f32>(cos(phi), sin(phi));
		// screen y grows down, eye y up
		let dir = vec3<f32>(omega.x, -omega.y, 0.0);
		let ortho = dir - v * dot(dir, v);
		let axis = normalize(cross(ortho, v));
		let pn = n - axis * dot(n, axis);
		let pn_len = length(pn);
		let cos_n = clamp(dot(pn, v) / max(pn_len, 1e-4), 0.0, 1.0);
		let na = sign(dot(ortho, pn)) * acos(cos_n);
		var h0 = cos(na + 1.5707963);
		var h1 = cos(na - 1.5707963);
		for (var s = 0; s < 4; s++) {
			let t = (f32(s) + jitter) / 4.0;
			let off = omega * max(t * t * rpx, f32(s) + 1.0);
			let s0 = eye_pos(fc + off, depth_at(fc + off)) - p;
			let s1 = eye_pos(fc - off, depth_at(fc - off)) - p;
			let l0 = length(s0);
			let l1 = length(s1);
			let w0 = clamp(l0 * falloff_mul + falloff_add, 0.0, 1.0);
			let w1 = clamp(l1 * falloff_mul + falloff_add, 0.0, 1.0);
			h0 = max(h0, mix(cos(na + 1.5707963), dot(s0 / max(l0, 1e-4), v), w0));
			h1 = max(h1, mix(cos(na - 1.5707963), dot(s1 / max(l1, 1e-4), v), w1));
		}
		// angles from the view vector, positive towards `dir`
		let a1 = acos(clamp(h0, -1.0, 1.0));
		let a0 = -acos(clamp(h1, -1.0, 1.0));
		let arc0 = (cos_n + 2.0 * a0 * sin(na) - cos(2.0 * a0 - na)) * 0.25;
		let arc1 = (cos_n + 2.0 * a1 * sin(na) - cos(2.0 * a1 - na)) * 0.25;
		vis += pn_len * (arc0 + arc1);
	}
	vis = clamp(vis * 0.5, 0.0, 1.0);
	let ao = clamp(1.0 - u.off.w * (1.0 - vis), 0.0, 1.0);
	return vec4<f32>(ao, ao, ao, 1.0);
}
