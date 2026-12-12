// Screen-space ambient occlusion (ssao.rs): `fs_ao` writes the occlusion
// of the view, `fs_blur` blurs it depth-aware and multiplies the view.
//
// Coordinates: `@builtin(position).xy` are framebuffer pixels, origin at
// the top left, the same in the scene, depth and occlusion textures. NDC +y
// is up, so a pixel row grows as NDC y falls. Depth is wgpu's 0..1 window
// depth; with the GL projection remapped by `z' = 0.5 z + 0.5 w` it equals
// GL's window depth, so the weapon (depth range 0..0.3) and the sky (1)
// are found by the same thresholds as in the GL renderer.

struct Ssao {
	// the view: x, y, w, h in pixels
	vp: vec4<f32>,
	// x and y scale of the projection, then eye z = -proj.w / ( d + proj.z )
	proj: vec4<f32>,
	// off-centre terms of the projection, radius, intensity
	off: vec4<f32>,
	kernel: array<vec4<f32>, 16>,
};

@group(0) @binding(0) var<uniform> u: Ssao;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var ao_tex: texture_2d<f32>;

// The texel under `fc`, kept inside the view.
fn texel(fc: vec2<f32>) -> vec2<i32> {
	let lo = vec2<i32>(u.vp.xy);
	let hi = lo + vec2<i32>(u.vp.zw) - vec2<i32>(1);
	return clamp(vec2<i32>(floor(fc)), lo, hi);
}

fn depth_at(fc: vec2<f32>) -> f32 {
	return textureLoad(depth_tex, texel(fc), 0);
}

fn eye_z(d: f32) -> f32 {
	return -u.proj.w / (d + u.proj.z);
}

fn eye_pos(fc: vec2<f32>, d: f32) -> vec3<f32> {
	let z = eye_z(d);
	let t = (fc - u.vp.xy) / u.vp.zw;
	let ndc = vec2<f32>(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
	return vec3<f32>(-z * (ndc.x + u.off.x) / u.proj.x, -z * (ndc.y + u.off.y) / u.proj.y, z);
}

// The weapon (RF_DEPTHHACK: depth range 0..0.3) and the sky.
fn skipped(d: f32) -> bool {
	return d < 0.3 || d >= 0.99999;
}

@fragment
fn fs_ao(in: VsOut) -> @location(0) vec4<f32> {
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
	let q = floor(fc) % vec2<f32>(4.0);
	let a = (q.x * 4.0 + q.y + 0.5) * (6.2831853 / 16.0);
	let r = vec3<f32>(cos(a), sin(a), 0.0);
	var t = r - n * dot(r, n);
	if (dot(t, t) > 1e-4) {
		t = normalize(t);
	} else {
		t = normalize(cross(n, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1e-3, 0.0, 0.0));
	}
	let b = cross(n, t);
	var occ = 0.0;
	for (var i = 0; i < 16; i++) {
		let k = u.kernel[i].xyz;
		let s = p + (t * k.x + b * k.y + n * k.z) * radius;
		let ndc = vec2<f32>(u.proj.x * s.x + u.off.x * s.z, u.proj.y * s.y + u.off.y * s.z) / -s.z;
		let sfc = u.vp.xy + vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * u.vp.zw;
		let sd = depth_at(sfc);
		if (sd < 0.3) {
			continue;
		}
		let sz = eye_z(sd);
		let range = smoothstep(0.0, 1.0, radius / abs(p.z - sz));
		occ += select(0.0, 1.0, sz >= s.z + 0.02 * radius) * range;
	}
	let ao = clamp(1.0 - u.off.w * occ / 16.0, 0.0, 1.0);
	return vec4<f32>(ao, ao, ao, 1.0);
}

// The 4x4 blur, weighted by the closeness in eye depth (so occlusion does
// not leak across silhouettes), scaled by `off.w`: 1 to multiply the view,
// 0.5 to show the occlusion alone.
@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let z0 = eye_z(depth_at(fc));
	let tol = 0.05 * abs(z0) + 2.0;
	var sum = 0.0;
	var wsum = 0.0;
	for (var y = -2; y < 2; y++) {
		for (var x = -2; x < 2; x++) {
			let o = fc + vec2<f32>(f32(x), f32(y));
			let w = max(0.0, 1.0 - abs(eye_z(depth_at(o)) - z0) / tol);
			sum += textureLoad(ao_tex, texel(o), 0).r * w;
			wsum += w;
		}
	}
	var a = textureLoad(ao_tex, texel(fc), 0).r;
	if (wsum > 0.0) {
		a = sum / wsum;
	}
	a *= u.off.w;
	return vec4<f32>(a, a, a, 1.0);
}
