// The specular of the new renderer (stage 3, step 2): Cook-Torrance with
// the GGX distribution, the height-correlated Smith visibility and
// Schlick's Fresnel, in place of the Blinn-Phong of lit.wgsl (pbr.rs has
// the CPU mirror and the reasons for the constants).
//
// Retail textures carry no material, so it is derived from the texel's
// luminance `lum` as the wgpu renderer does: the roughness gives the
// highlight of the same width as its Blinn-Phong exponent (8 + 40 lum),
// and the reflectance at normal incidence is its gloss
// (SPECULAR_SCALE * lum), so seen head-on a surface shines as before;
// towards grazing angles the Fresnel term makes every surface reflect
// more, as real ones do.
fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32 {
    let n_l = dot(n, l);
    if (n_l <= 0.0) {
        return 0.0;
    }
    let h = normalize(l + v + vec3<f32>(0.0, 0.0, 1e-6));
    let g = clamp(lum, 0.0, 1.0);
    let s = 8.0 + 40.0 * g;
    let a2 = 2.0 / (s + 2.0);
    let n_h = max(dot(n, h), 0.0);
    let n_v = max(dot(n, v), 1e-4);
    let v_h = clamp(dot(v, h), 0.0, 1.0);
    // GGX (Trowbridge-Reitz)
    let dd = n_h * n_h * (a2 - 1.0) + 1.0;
    let d = a2 / (3.14159265 * dd * dd);
    // height-correlated Smith, with the 1 / (4 N.L N.V) of the microfacet
    // model folded in
    let gv = n_l * sqrt(n_v * n_v * (1.0 - a2) + a2);
    let gl = n_v * sqrt(n_l * n_l * (1.0 - a2) + a2);
    let vis = 0.5 / (gv + gl);
    // Schlick
    let f0 = SPECULAR_SCALE * g;
    let f = f0 + (1.0 - f0) * pow(1.0 - v_h, 5.0);
    return f * d * vis * n_l;
}

