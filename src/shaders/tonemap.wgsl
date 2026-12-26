// Aether Worlds — final composite (Phase 8): HDR scene + bloom, ACES filmic
// tone mapping (Narkowicz fit) + sRGB gamma. Stars, AetherCore, lava,
// lanterns, ColonyCore and ship exhaust get a soft cinematic glow.

struct PostUniforms {
    params: vec4<f32>, // xy = texel size, z = bloom intensity, w = exposure
    ssao: vec4<f32>,   // x = strength, y = near plane, z = far plane
};

@group(0) @binding(0) var<uniform> pu : PostUniforms;
@group(0) @binding(1) var hdr_tex : texture_2d<f32>;
@group(0) @binding(2) var hdr_smp : sampler;
@group(0) @binding(3) var bloom_tex : texture_2d<f32>;
@group(0) @binding(4) var bloom_smp : sampler;
@group(0) @binding(5) var depth_tex : texture_depth_2d;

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

// FXAA 3.11-style luminance edge detection on the linear HDR scene. Bloom is
// added afterwards and egui is drawn afterwards, so neither glow nor HUD text
// is softened by the edge blend.
fn luma(c : vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn fxaa(uv : vec2<f32>) -> vec3<f32> {
    let texel = pu.params.xy;
    let center = textureSample(hdr_tex, hdr_smp, uv).rgb;
    let nw = textureSample(hdr_tex, hdr_smp, uv + vec2<f32>(-1.0, -1.0) * texel).rgb;
    let ne = textureSample(hdr_tex, hdr_smp, uv + vec2<f32>(1.0, -1.0) * texel).rgb;
    let sw = textureSample(hdr_tex, hdr_smp, uv + vec2<f32>(-1.0, 1.0) * texel).rgb;
    let se = textureSample(hdr_tex, hdr_smp, uv + vec2<f32>(1.0, 1.0) * texel).rgb;
    let lc = luma(center);
    let lnw = luma(nw);
    let lne = luma(ne);
    let lsw = luma(sw);
    let lse = luma(se);
    let lmin = min(lc, min(min(lnw, lne), min(lsw, lse)));
    let lmax = max(lc, max(max(lnw, lne), max(lsw, lse)));
    if lmax - lmin < max(0.0312, lmax * 0.125) {
        return center;
    }
    var dir = vec2<f32>(
        -((lnw + lne) - (lsw + lse)),
        (lnw + lsw) - (lne + lse),
    );
    let reduce = max((lnw + lne + lsw + lse) * (0.25 * 0.125), 1.0 / 128.0);
    let rcp_dir_min = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * rcp_dir_min, vec2<f32>(-6.0), vec2<f32>(6.0));
    let a = 0.5 * (
        textureSample(hdr_tex, hdr_smp, uv + dir * texel * (1.0 / 3.0 - 0.5)).rgb +
        textureSample(hdr_tex, hdr_smp, uv + dir * texel * (2.0 / 3.0 - 0.5)).rgb
    );
    let b = a * 0.5 + 0.25 * (
        textureSample(hdr_tex, hdr_smp, uv + dir * texel * -0.5).rgb +
        textureSample(hdr_tex, hdr_smp, uv + dir * texel * 0.5).rgb
    );
    let lb = luma(b);
    return select(b, a, lb < lmin || lb > lmax);
}

fn lin_z(d: f32, near: f32, far: f32) -> f32 {
    return (near * far) / (far - d * (far - near));
}

fn compute_ssao(uv: vec2<f32>, pixel_coord: vec2<i32>) -> f32 {
    if pu.ssao.x <= 0.001 {
        return 1.0;
    }
    let d0 = textureLoad(depth_tex, pixel_coord, 0);
    if d0 >= 0.9995 {
        return 1.0;
    }
    let z0 = lin_z(d0, pu.ssao.y, pu.ssao.z);
    let dist_fade = 1.0 - smoothstep(110.0, 240.0, z0);
    let angle = fract(sin(dot(uv, vec2<f32>(12.9898, 78.233))) * 43758.5453) * 6.28318530718;
    let rotation = mat2x2<f32>(cos(angle), -sin(angle), sin(angle), cos(angle));
    let offsets = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0) * 3.0,
        vec2<f32>(-1.0, 0.0) * 5.5,
        vec2<f32>(0.0, 1.0) * 8.5,
        vec2<f32>(0.0, -1.0) * 4.0,
        vec2<f32>(0.7071, 0.7071) * 6.0,
        vec2<f32>(-0.7071, 0.7071) * 7.5,
        vec2<f32>(0.7071, -0.7071) * 8.0,
        vec2<f32>(-0.7071, -0.7071) * 3.5
    );
    let dims = vec2<i32>(textureDimensions(depth_tex));
    var occ = 0.0;
    for (var k = 0; k < 8; k = k + 1) {
        let sample_coord = clamp(pixel_coord + vec2<i32>(rotation * offsets[k]), vec2<i32>(0), dims - vec2<i32>(1));
        let zs = lin_z(textureLoad(depth_tex, sample_coord, 0), pu.ssao.y, pu.ssao.z);
        let delta = z0 - zs;
        if delta > 0.06 && delta < 2.8 {
            occ = occ + 1.0;
        }
    }
    return 1.0 - clamp((occ / 8.0) * pu.ssao.x * dist_fade, 0.0, 0.36);
}

@fragment
fn fs_composite(i : VSOut) -> @location(0) vec4<f32> {
    let hdr = fxaa(i.uv) * compute_ssao(i.uv, vec2<i32>(i.clip.xy));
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