// Aether Worlds — final composite (Phase 8): HDR scene + bloom, ACES filmic
// tone mapping (Narkowicz fit) + sRGB gamma. Stars, AetherCore, lava,
// lanterns, ColonyCore and ship exhaust get a soft cinematic glow.

struct PostUniforms {
    params: vec4<f32>, // z = bloom intensity, w = exposure
};

@group(0) @binding(0) var<uniform> pu : PostUniforms;
@group(0) @binding(1) var hdr_tex : texture_2d<f32>;
@group(0) @binding(2) var hdr_smp : sampler;
@group(0) @binding(3) var bloom_tex : texture_2d<f32>;
@group(0) @binding(4) var bloom_smp : sampler;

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

// ACES filmic fit (Narkowicz 2015): HDR -> display-referred [0,1].
fn aces(x : vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    let n = x * (a * x + b) / (x * (c * x + d) + e);
    return clamp(n, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_composite(i : VSOut) -> @location(0) vec4<f32> {
    let hdr = textureSample(hdr_tex, hdr_smp, i.uv).rgb;
    let bloom = textureSample(bloom_tex, bloom_smp, i.uv).rgb;
    var c = (hdr + bloom * pu.params.z) * pu.params.w;
    c = aces(c);
    // Subtle cinematic edge falloff; the center remains untouched.
    let d = length(i.uv - vec2<f32>(0.5)) * 1.414;
    let vig = 1.0 - smoothstep(0.55, 1.35, d) * 0.18;
    c = c * vig;
    // Linear -> sRGB-ish gamma for the unorm surface format.
    c = pow(c, vec3<f32>(1.0 / 2.2));
    return vec4<f32>(c, 1.0);
}