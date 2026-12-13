// The reflectance mask of the screen-space reflections (reflect.rs): the
// reflective surfaces drawn again from the batch's StageVertex data, each
// writing LEVEL where it is the visible surface. The depth test is done
// here against the view's depth (a texture, not an attachment).

override LEVEL: f32 = 0.0;

struct DrawUniforms {
    modelview: mat4x4<f32>,
    projection: mat4x4<f32>,
    clip_plane: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: DrawUniforms;
@group(1) @binding(0) var depth_tex: texture_depth_2d;

@vertex
fn vs_mask(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.projection * (u.modelview * vec4<f32>(position, 1.0));
}

@fragment
fn fs_mask(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let d = textureLoad(depth_tex, vec2<i32>(floor(pos.xy)), 0);
    // the same triangles as the scene's draw, through the same matrices:
    // equal but for the depth buffer's quantisation (24 bits)
    if (pos.z > d + 4e-6) {
        discard;
    }
    return vec4<f32>(LEVEL, 0.0, 0.0, 0.0);
}
