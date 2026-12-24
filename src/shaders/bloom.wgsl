// Aether Worlds — bloom chain (Phase 8): bright-pass extraction + separable
// gaussian blur on half-res Rgba16Float targets. HDR in, HDR out.

struct PostUniforms {
    params: vec4<f32>, // bright: z = threshold, w = knee; blur: xy = texel * direction
};

@group(0) @binding(0) var<uniform> pu : PostUniforms;
@group(0) @binding(1) var src_tex : texture_2d<f32>;
@group(0) @binding(2) var src_smp : sampler;

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) uv : vec2<f32>,
};

// Fullscreen triangle. Golden rule: UVs NEVER flip vertically.
@vertex
fn vs_full(@builtin(vertex_index) vi : u32) -> VSOut {
    let p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var o : VSOut;
    let cp = p[vi];
    o.clip = vec4<f32>(cp, 0.0, 1.0);
    o.uv = vec2<f32>(cp.x * 0.5 + 0.5, 0.5 - cp.y * 0.5);
    return o;
}

@fragment
fn fs_bright(i : VSOut) -> @location(0) vec4<f32> {
    let c = textureSample(src_tex, src_smp, i.uv).rgb;
    let lum = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let thr = pu.params.z;
    let knee = pu.params.w;
    let w = smoothstep(thr, thr + knee, lum);
    return vec4<f32>(c * w, 1.0);
}

@fragment
fn fs_blur(i : VSOut) -> @location(0) vec4<f32> {
    // Separable 9-tap gaussian (classic sigma-2 weights).
    let d = pu.params.xy;
    let c0 = textureSample(src_tex, src_smp, i.uv).rgb;
    let o1 = d * 1.0;
    let o2 = d * 2.0;
    let o3 = d * 3.0;
    let o4 = d * 4.0;
    var sum = c0 * 0.227027;
    sum = sum + (textureSample(src_tex, src_smp, i.uv + o1).rgb + textureSample(src_tex, src_smp, i.uv - o1).rgb) * 0.1945946;
    sum = sum + (textureSample(src_tex, src_smp, i.uv + o2).rgb + textureSample(src_tex, src_smp, i.uv - o2).rgb) * 0.1216216;
    sum = sum + (textureSample(src_tex, src_smp, i.uv + o3).rgb + textureSample(src_tex, src_smp, i.uv - o3).rgb) * 0.054054;
    sum = sum + (textureSample(src_tex, src_smp, i.uv + o4).rgb + textureSample(src_tex, src_smp, i.uv - o4).rgb) * 0.016216;
    return vec4<f32>(sum, 1.0);
}