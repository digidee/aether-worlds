// Aether Worlds — M5 drifting translucent cloud layer around the focused
// planet (r ≈ 74.5). Procedural 3-octave sin-noise clouds on the sphere
// direction, slow time drift, sunset-kissed terminator, hidden in cutaway
// modes (alpha = 0 from the app). Same uniform layout as the halo.

struct CloudUniforms {
    view_proj: mat4x4<f32>,
    center: vec4<f32>,    // xyz = planet center (galaxy frame), w = radius
    sun_dir: vec4<f32>,   // xyz = direction TOWARD sun
    params: vec4<f32>,    // x = alpha, y = night (0..1), z = time
    cam_pos: vec4<f32>,   // xyz = camera eye
};

@group(0) @binding(0) var<uniform> g : CloudUniforms;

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
    let t = g.params.z * 0.02; // slow drift
    let p = i.nrm * 3.0 + vec3<f32>(t, t * 0.3, -t * 0.7);
    // 3-octave sin noise, domain-warped: patchy drifting cloud cells.
    let n = sin(p.x * 1.7 + sin(p.y * 2.3)) * 0.5 + 0.5;
    let m = sin(p.y * 1.3 + sin(p.z * 2.9 + t)) * 0.5 + 0.5;
    let k = sin(p.z * 2.1 + sin(p.x * 1.9 - t)) * 0.5 + 0.5;
    let cov = smoothstep(0.30, 0.62, n * m * k);
    if cov <= 0.001 { discard; }
    // Sun-side lighting + warm sunset kiss along the terminator.
    let sd = dot(i.nrm, normalize(g.sun_dir.xyz));
    let night = g.params.y;
    let lit = mix(0.35, 1.0, sd * 0.5 + 0.5) * mix(1.0, 0.45, night);
    var col : vec3<f32> = vec3<f32>(1.0, 0.99, 0.97) * lit;
    col = mix(col, vec3<f32>(1.0, 0.72, 0.42), exp(-sd * sd / 0.05) * 0.35);
    let cam_d = length(g.cam_pos.xyz - g.center.xyz);
    let cloud_fade = smoothstep(95.0, 130.0, cam_d);
    let a = cov * g.params.x * cloud_fade * mix(0.72, 0.42, night);
    return vec4<f32>(col, a);
}