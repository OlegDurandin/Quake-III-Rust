// Shared by every post pass (prepended to each pass's source).
//
// One triangle covers the viewport. `uv` runs 0..1 across the viewport with
// the origin at the top left, like wgpu's framebuffer and texture
// coordinates, so `uv` addresses a texture the size of the viewport
// directly.

struct VsOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
	// (0, 0), (2, 0), (0, 2)
	let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
	var o: VsOut;
	o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
	o.uv = vec2<f32>(p.x, 1.0 - p.y);
	return o;
}

// Rec. 601 luma of a gamma-space colour, as FXAA and the grading expect.
fn luma(c: vec3<f32>) -> f32 {
	return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

// The colour a pass writes, `c` being the byte-space value retail would put
// in the framebuffer. An sRGB target encodes what it is given, so it gets
// the decoded value and stores `c` again. `peak` is 1, or above it on an
// HDR (extended range) output: the brightest value the display shows now.
fn finish(c: vec3<f32>, srgb_out: f32, peak: f32) -> vec4<f32> {
	let v = clamp(c, vec3<f32>(0.0), vec3<f32>(peak));
	if (srgb_out > 0.5) {
		let lo = v / 12.92;
		let hi = pow((v + 0.055) / 1.055, vec3<f32>(2.4));
		return vec4<f32>(select(hi, lo, v <= vec3<f32>(0.04045)), 1.0);
	}
	return vec4<f32>(v, 1.0);
}
