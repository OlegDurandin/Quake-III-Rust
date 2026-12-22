// Motion vectors of moving models (motion.rs): each batch of a scene
// entity again, with this frame's and last frame's clip matrices of its
// entity (instance `instance_index`), writing last frame's NDC and this
// frame's window depth.

struct Pair {
    cur: mat4x4<f32>,
    prev: mat4x4<f32>,
}

@group(0) @binding(0) var<storage, read> pairs: array<Pair>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) prev: vec4<f32>,
}

@vertex
fn vs_main(@location(0) p: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {
    let m = pairs[i];
    var o: VsOut;
    o.pos = m.cur * vec4<f32>(p, 1.0);
    o.prev = m.prev * vec4<f32>(p, 1.0);
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    if (i.prev.w <= 0.0) {
        // behind last frame's eye: no vector
        return vec4<f32>(0.0);
    }
    return vec4<f32>(i.prev.xy / i.prev.w, i.pos.z, 1.0);
}
