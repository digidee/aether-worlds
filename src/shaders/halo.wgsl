// Aether Worlds — M4 atmospheric Fresnel rim halo: additive shell around the
// focused voxel planet sphere (glowing atmosphere limb, day-blue / night-dim).

struct HaloUniforms {
    view_proj: mat4x4<f32>,
    center: vec4<f32>,    // xyz = planet center (galaxy frame), w = radius
    sun_dir: vec4<f32>,   // xyz = direction TOWARD sun
    params: vec4<f32>,    // x = alpha, y = night (0..1)
    cam_pos: vec4<f32>,   // xyz = camera eye
};

@group(0) @binding(0) var<uniform> g : HaloUniforms;

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) nrm : vec3<f32>,
    @location(1) wpos : vec3<f32>,
};

@vertex
fn vs_main(@location(0) pos : vec3<f32>) -> VSOut {
    var o : VSOut;
    let w = g.center.xyz + pos * g.center.w;
    o.clip = g.view_proj * vec4<f32>(w, 1.0);
    o.nrm = normalize(pos);
    o.wpos = w;
    return o;
}

@fragment
fn fs_main(i : VSOut) -> @location(0) vec4<f32> {
    let view_dir = normalize(g.cam_pos.xyz - i.wpos);
    let n = normalize(i.nrm);
    let sun = normalize(g.sun_dir.xyz);
    let sd = dot(n, sun);
    // M23: a narrow amber-coral twilight band tracks the moving terminator.
    let twilight = exp(-pow(sd * 5.5, 2.0));
    let term = exp(-sd * sd / 0.10);
    let day_limb = vec3<f32>(0.38, 0.58, 0.95);
    let night_limb = vec3<f32>(0.16, 0.24, 0.44);
    let gold = vec3<f32>(1.0, 0.48, 0.16);
    let local_night = smoothstep(0.18, -0.18, sd);
    var col : vec3<f32> = mix(day_limb, night_limb, local_night);
    col = col + gold * twilight * (0.42 + term * 0.30);
    let fres = pow(1.0 - abs(dot(n, view_dir)), 2.4);
    return vec4<f32>(col * fres * g.params.x, 1.0);
}