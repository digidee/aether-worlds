// Aether Worlds — opaque surveyed-world fog backing sphere.
// This is a separate draw from clouds: hidden terrain is discarded by the
// voxel/entity/shadow passes, leaving this shell visible instead of a hole.

struct HaloUniforms {
    view_proj: mat4x4<f32>,
    center: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
    cam_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g : HaloUniforms;

struct VSOut {
    @builtin(position) pos : vec4<f32>,
    @location(0) wpos : vec3<f32>,
    @location(1) nrm : vec3<f32>,
};

@vertex
fn vs_main(@location(0) pos : vec3<f32>, @location(1) _uv : vec2<f32>) -> VSOut {
    let world = g.center.xyz + pos * g.center.w;
    var out: VSOut;
    out.pos = g.view_proj * vec4<f32>(world, 1.0);
    out.wpos = world;
    out.nrm = normalize(pos);
    return out;
}

@fragment
fn fs_main(i: VSOut) -> @location(0) vec4<f32> {
    let night = g.params.y;
    let twilight = clamp(dot(normalize(i.nrm), normalize(g.sun_dir.xyz)) * 0.5 + 0.5, 0.0, 1.0);
    let slow = g.params.z * 0.018;
    let n = fract(sin(dot(i.nrm.xz + vec2<f32>(slow, -slow), vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let mist = mix(vec3<f32>(0.16, 0.23, 0.29), vec3<f32>(0.025, 0.04, 0.075), night);
    let col = mist * (0.72 + 0.18 * n + 0.10 * twilight);
    return vec4<f32>(col, 1.0);
}
