// FXAA, in the manner of the 3.11 "quality" variant (written from the
// algorithm, not from NVIDIA's source):
//
// 1. Luma of the pixel and its four neighbours; low local contrast (under
//    an absolute and a relative threshold) is left alone.
// 2. A sub-pixel term from how far the pixel stands out of its 3x3
//    low-pass: thin features and single-pixel noise get a blend even where
//    no long edge is found.
// 3. Edge orientation from the second differences of the 3x3 luma; the
//    edge lies between the pixel and its neighbour with the larger step.
// 4. From the midpoint of that pair, walk along the edge both ways in
//    growing steps until the luma leaves the edge's average; the nearer
//    end and which side of the edge this pixel is on give how far along
//    the edge's slope the pixel lies, i.e. how much to blend.
// 5. One bilinear fetch, shifted across the edge by the larger of the two
//    blends, gives the result.
//
// The input is the tonemapped, gamma-space image, as the thresholds expect.

struct Fxaa {
	// 1 / size of the source in pixels
	rcp_frame: vec2<f32>,
	srgb_out: f32,
	peak: f32,
};

@group(0) @binding(0) var<uniform> u: Fxaa;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

// Relative contrast an edge needs (0.166 is the 3.11 default; lower finds
// more edges).
const EDGE_THRESHOLD: f32 = 0.125;
// Absolute contrast below which dark regions are skipped.
const EDGE_THRESHOLD_MIN: f32 = 0.0625;
// Amount of sub-pixel aliasing removal (0 off, 1 softest).
const SUBPIX: f32 = 0.75;
// Search steps along the edge (pixels per step), quality preset 12 style.
const STEPS: i32 = 5;

fn luma_at(uv: vec2<f32>) -> f32 {
	return luma(textureSampleLevel(src, samp, uv, 0.0).rgb);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
	var step_len = array<f32, 5>(1.0, 1.5, 2.0, 4.0, 12.0);
	let uv = in.uv;
	let r = u.rcp_frame;
	let centre = textureSampleLevel(src, samp, uv, 0.0).rgb;

	// 1. local contrast
	let m = luma(centre);
	let n = luma_at(uv + vec2<f32>(0.0, -r.y));
	let s = luma_at(uv + vec2<f32>(0.0, r.y));
	let w = luma_at(uv + vec2<f32>(-r.x, 0.0));
	let e = luma_at(uv + vec2<f32>(r.x, 0.0));
	let hi = max(m, max(max(n, s), max(w, e)));
	let lo = min(m, min(min(n, s), min(w, e)));
	let range = hi - lo;
	if (range < max(EDGE_THRESHOLD_MIN, hi * EDGE_THRESHOLD)) {
		return finish(centre, u.srgb_out, u.peak);
	}
	let nw = luma_at(uv + vec2<f32>(-r.x, -r.y));
	let ne = luma_at(uv + vec2<f32>(r.x, -r.y));
	let sw = luma_at(uv + vec2<f32>(-r.x, r.y));
	let se = luma_at(uv + vec2<f32>(r.x, r.y));

	// 2. sub-pixel blend
	let lowpass = (2.0 * (n + s + w + e) + (nw + ne + sw + se)) / 12.0;
	let stand_out = clamp(abs(lowpass - m) / range, 0.0, 1.0);
	let sub = smoothstep(0.0, 1.0, stand_out);
	let sub_blend = sub * sub * SUBPIX;

	// 3. orientation: a horizontal edge changes luma along y
	let across_y = abs(nw - 2.0 * w + sw) + 2.0 * abs(n - 2.0 * m + s) + abs(ne - 2.0 * e + se);
	let across_x = abs(nw - 2.0 * n + ne) + 2.0 * abs(w - 2.0 * m + e) + abs(sw - 2.0 * s + se);
	let horizontal = across_y >= across_x;
	// the neighbours on either side of the edge, negative side first
	let before = select(w, n, horizontal);
	let after = select(e, s, horizontal);
	var across = select(r.x, r.y, horizontal);
	let g_before = abs(before - m);
	let g_after = abs(after - m);
	let gradient = 0.25 * max(g_before, g_after);
	var edge_luma = 0.5 * (after + m);
	if (g_before >= g_after) {
		across = -across;
		edge_luma = 0.5 * (before + m);
	}

	// 4. walk along the edge, from halfway to the neighbour
	var start = uv;
	var along = vec2<f32>(0.0, r.y);
	if (horizontal) {
		start.y += 0.5 * across;
		along = vec2<f32>(r.x, 0.0);
	} else {
		start.x += 0.5 * across;
	}
	var p1 = start - along;
	var p2 = start + along;
	var end1 = luma_at(p1) - edge_luma;
	var end2 = luma_at(p2) - edge_luma;
	var done1 = abs(end1) >= gradient;
	var done2 = abs(end2) >= gradient;
	for (var i = 0; i < STEPS; i++) {
		if (done1 && done2) {
			break;
		}
		if (!done1) {
			p1 -= along * step_len[i];
			end1 = luma_at(p1) - edge_luma;
			done1 = abs(end1) >= gradient;
		}
		if (!done2) {
			p2 += along * step_len[i];
			end2 = luma_at(p2) - edge_luma;
			done2 = abs(end2) >= gradient;
		}
	}
	var d1 = uv.y - p1.y;
	var d2 = p2.y - uv.y;
	if (horizontal) {
		d1 = uv.x - p1.x;
		d2 = p2.x - uv.x;
	}
	let nearer_is_1 = d1 < d2;
	let nearest = min(d1, d2);
	let span = d1 + d2;
	// the pixel blends only if it is on the side of the edge the nearer end
	// bends towards
	let end_luma = select(end2, end1, nearer_is_1);
	let darker = m < edge_luma;
	var edge_blend = 0.0;
	if ((end_luma < 0.0) != darker) {
		edge_blend = 0.5 - nearest / span;
	}

	// 5. one fetch across the edge
	let amount = max(edge_blend, sub_blend);
	var at = uv;
	if (horizontal) {
		at.y += amount * across;
	} else {
		at.x += amount * across;
	}
	return finish(textureSampleLevel(src, samp, at, 0.0).rgb, u.srgb_out, u.peak);
}
