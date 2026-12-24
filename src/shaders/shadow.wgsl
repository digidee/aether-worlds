// Aether Worlds — depth-only shadow pass for voxel chunks.
// Light eye = focus + sun_dir * dist (sun_dir TOWARD sun => eye in the sky).
// M8: vertices get the SAME galaxy-frame model offset + exact tangent-sphere
// wrap as the scene pass, so shadows stay glued to the wrapping continent.

struct Global {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    focus: vec4<f32>,
    params: vec4<f32>,
    curve: vec4<f32>,      // x = wrap strength t, yzw = giant-planet centre
    model_offset: vec4<f32>, // xyz = galaxy-frame offset of the voxel world
};

@group(0) @binding(0) var<uniform> g : Global;

// M11: NO wrap — shadow casters are already on the true 360° sphere.

@vertex
fn vs_main(@location(0) pos : vec3<f32>) -> @builtin(position) vec4<f32> {
    return g.light_view_proj * vec4<f32>(pos + g.model_offset.xyz, 1.0);
}

@fragment
fn fs_main() {
    // Depth-only: no color output.
}