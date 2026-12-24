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
@group(0) @binding(1) var fog_atlas: texture_2d<f32>;
@group(0) @binding(2) var fog_sampler: sampler;

struct VSOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) wpos: vec3<f32>,
};

fn sample_fog_vis(wpos: vec3<f32>) -> f32 {
    let d = normalize(wpos);
    let ax = abs(d);
    var face = 0.0;
    var u_axis = vec3<f32>(1.0, 0.0, 0.0);
    var v_axis = vec3<f32>(0.0, 1.0, 0.0);
    if (ax.x >= ax.y && ax.x >= ax.z) {
        if (d.x < 0.0) { face = 1.0; u_axis = vec3<f32>(0.0, 0.0, 1.0); v_axis = vec3<f32>(0.0, 1.0, 0.0); }
        else { face = 0.0; u_axis = vec3<f32>(0.0, 0.0, -1.0); v_axis = vec3<f32>(0.0, 1.0, 0.0); }
    } else if (ax.y >= ax.z) {
        if (d.y < 0.0) { face = 3.0; u_axis = vec3<f32>(1.0, 0.0, 0.0); v_axis = vec3<f32>(0.0, 0.0, 1.0); }
        else { face = 2.0; u_axis = vec3<f32>(1.0, 0.0, 0.0); v_axis = vec3<f32>(0.0, 0.0, -1.0); }
    } else {
        if (d.z < 0.0) { face = 5.0; u_axis = vec3<f32>(-1.0, 0.0, 0.0); v_axis = vec3<f32>(0.0, 1.0, 0.0); }
        else { face = 4.0; u_axis = vec3<f32>(1.0, 0.0, 0.0); v_axis = vec3<f32>(0.0, 1.0, 0.0); }
    }
    let inv = 1.0 / max(abs(d.x), max(abs(d.y), abs(d.z)));
    let pi = 3.14159265358979323846;
    let au = (atan(dot(d, u_axis) * inv) / (pi * 0.25) + 1.0) * 32.0;
    let av = (atan(dot(d, v_axis) * inv) / (pi * 0.25) + 1.0) * 32.0;
    let face_i = i32(face);
    let tile_u = clamp(i32(floor(au)), 0, 63);
    let tile_v = clamp(i32(floor(av)), 0, 63);
    return textureLoad(fog_atlas, vec2<i32>(face_i * 64 + tile_u, tile_v), 0).r;
}

@vertex
fn vs_main(@location(0) pos : vec3<f32>) -> VSOut {
    let world = pos + g.model_offset.xyz;
    var out: VSOut;
    out.pos = g.light_view_proj * vec4<f32>(world, 1.0);
    // The atlas is keyed in unwrapped planet coordinates.  The mesh vertex
    // already contains the wrapped position; model_offset is zero for the
    // single-colony renderer, but keeping the sample in that same frame is
    // important if the offset becomes non-zero.
    out.wpos = world;
    return out;
}

@fragment
fn fs_main(i: VSOut) {
    // Do not let a hidden mountain cast a shadow that reveals its shape.
    if (sample_fog_vis(i.wpos) < 128.0 / 255.0) {
        discard;
    }
}
