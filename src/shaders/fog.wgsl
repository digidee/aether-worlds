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
    let time = g.params.z;
    let theme = g.params.w;
    let nrm = normalize(i.nrm);
    let twilight = clamp(dot(nrm, normalize(g.sun_dir.xyz)) * 0.5 + 0.5, 0.0, 1.0);
    let slow = time * 0.018;
    let n = fract(sin(dot(nrm.xz + vec2<f32>(slow, -slow), vec2<f32>(12.9898, 78.233))) * 43758.5453);

    var day_mist = vec3<f32>(0.16, 0.23, 0.29);
    var night_mist = vec3<f32>(0.025, 0.04, 0.075);
    if theme >= 0.5 && theme < 1.5 {
        day_mist = vec3<f32>(0.10, 0.26, 0.34);
        night_mist = vec3<f32>(0.015, 0.042, 0.082);
    } else if theme >= 1.5 && theme < 2.5 {
        day_mist = vec3<f32>(0.14, 0.25, 0.36);
        night_mist = vec3<f32>(0.016, 0.036, 0.082);
    } else if theme >= 2.5 && theme < 3.5 {
        day_mist = vec3<f32>(0.28, 0.11, 0.065);
        night_mist = vec3<f32>(0.075, 0.022, 0.014);
    } else if theme >= 3.5 {
        day_mist = vec3<f32>(0.32, 0.21, 0.11);
        night_mist = vec3<f32>(0.045, 0.032, 0.055);
    }

    let mist = mix(day_mist, night_mist, night);
    var col = mist * (0.72 + 0.18 * n + 0.10 * twilight);

    // FrozenAlpine: shimmering Aurora Borealis curtains reflected across polar mist at night.
    if abs(theme - 2.0) < 0.5 && night > 0.15 {
        let az = atan2(nrm.z, nrm.x);
        let wave = sin(az * 4.0 + time * 0.45) + 0.5 * sin(az * 9.0 - time * 0.7);
        let band = exp(-pow((nrm.y - (0.78 + 0.08 * wave)) / 0.14, 2.0));
        let curtain = pow(0.5 + 0.5 * sin(az * 16.0 + wave * 2.5 + nrm.y * 22.0 - time * 1.1), 2.0);
        let aurora_col = mix(
            vec3<f32>(0.08, 0.85, 0.52),
            vec3<f32>(0.22, 0.55, 1.05),
            0.5 + 0.5 * sin(az * 5.0 + time * 0.3),
        );
        col = col + aurora_col * band * curtain * smoothstep(0.15, 0.75, night) * 0.65;
    }

    // VolcanicIron: subtle warm magma glow in low clouds.
    if abs(theme - 3.0) < 0.5 {
        let glow = pow(0.5 + 0.5 * sin(nrm.x * 11.0 + nrm.z * 9.0 + time * 0.35), 3.0);
        col = col + vec3<f32>(0.26, 0.065, 0.015) * glow * (0.45 + 0.35 * night);
    }

    return vec4<f32>(col, 1.0);
}
