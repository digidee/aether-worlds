// Aether Worlds — cosmic background (Phase 8): procedural multi-layer
// starfield + soft nebula glow behind Globe/Galaxy views and the Surface
// night sky; day sky gradient + sun glow on the Surface daytime view.
// Drawn first in the main pass (depth write off, LessEqual at z=1) into the
// HDR target so stars bloom.

struct SkyUniforms {
    inv_view_proj: mat4x4<f32>,
    params: vec4<f32>, // x = time, y = night (0..1), z = scale id (0 surface, 1 globe, 2 galaxy)
    sun_dir: vec4<f32>, // xyz = live planetary sun direction
};

@group(0) @binding(0) var<uniform> sky : SkyUniforms;

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) uv : vec2<f32>,
};

// Fullscreen triangle. Golden rule: UVs NEVER flip vertically.
@vertex
fn vs_main(@builtin(vertex_index) vi : u32) -> VSOut {
    let p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var o : VSOut;
    let cp = p[vi];
    o.clip = vec4<f32>(cp, 1.0, 1.0); // NDC z = far plane
    o.uv = vec2<f32>(cp.x * 0.5 + 0.5, 0.5 - cp.y * 0.5);
    return o;
}

// ---- hash / value noise / fbm (shared with globe.wgsl) ----
fn vhash(p : vec3<f32>) -> f32 {
    let q = vec3<f32>(
        dot(p, vec3<f32>(127.1, 311.7, 74.7)),
        dot(p, vec3<f32>(269.5, 183.3, 246.1)),
        dot(p, vec3<f32>(113.5, 271.9, 124.6)));
    return fract(sin(q.x * 12.9898 + q.y * 78.233 + q.z * 37.719) * 43758.5453);
}

fn vnoise(p : vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = vhash(i);
    let n100 = vhash(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = vhash(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = vhash(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = vhash(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = vhash(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = vhash(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = vhash(i + vec3<f32>(1.0, 1.0, 1.0));
    let x0 = mix(n000, n100, u.x);
    let x1 = mix(n010, n110, u.x);
    let y0 = mix(x0, x1, u.y);
    let x2 = mix(n001, n101, u.x);
    let x3 = mix(n011, n111, u.x);
    let y1 = mix(x2, x3, u.y);
    return mix(y0, y1, u.z);
}

fn fbm(p : vec3<f32>) -> f32 {
    var s = 0.0;
    var a = 0.5;
    var fp = p;
    for (var k = 0; k < 4; k = k + 1) {
        s = s + a * vnoise(fp);
        fp = fp * 2.13 + vec3<f32>(17.3);
        a = a * 0.5;
    }
    return s;
}

// One star layer: quantized direction cells, deterministic star per cell.
fn star_layer(dir : vec3<f32>, scale : f32, density : f32, time : f32) -> vec3<f32> {
    let p = dir * scale;
    let id = floor(p);
    var h1 = vhash(id + vec3<f32>(scale));
    var h2 = vhash(id * 1.7 + vec3<f32>(scale * 2.0));
    var h3 = vhash(id * 2.3 + vec3<f32>(scale * 3.0));
    if h1 > density {
        return vec3<f32>(0.0);
    }
    // Star center jittered inside the cell; bright point with soft falloff.
    let c = id + vec3<f32>(0.5) + (vec3<f32>(h2, h3, h1) - 0.5) * 0.72;
    let d = length(p - c);
    let tw = 0.65 + 0.35 * sin(time * (1.2 + h1 * 3.0) + h2 * 40.0);
    let b = smoothstep(0.30, 0.0, d) * tw;
    // Spectral tint: warm dwarfs <-> blue giants.
    let warm = vec3<f32>(1.0, 0.78, 0.55);
    let cool = vec3<f32>(0.72, 0.84, 1.0);
    let tint = mix(warm, cool, h3);
    return tint * b * (0.7 + h2 * 0.9);
}

// Soft cosmic nebula: two fbm bands, magenta/teal, slow drift.
fn nebula(dir : vec3<f32>, time : f32) -> vec3<f32> {
    let drift = vec3<f32>(time * 0.004, time * 0.002, -time * 0.003);
    let n1 = fbm(dir * 2.1 + vec3<f32>(3.7) + drift);
    let n2 = fbm(dir * 3.7 + vec3<f32>(11.2) - drift);
    let m1 = pow(smoothstep(0.48, 0.85, n1), 2.0);
    let m2 = pow(smoothstep(0.52, 0.88, n2), 2.0);
    let c1 = vec3<f32>(0.42, 0.16, 0.58); // magenta-purple
    let c2 = vec3<f32>(0.10, 0.30, 0.55); // deep teal-blue
    return c1 * m1 * 0.16 + c2 * m2 * 0.13;
}

@fragment
fn fs_main(i : VSOut) -> @location(0) vec4<f32> {
    let time = sky.params.x;
    let night = sky.params.y;
    // Continuous altitude blend: 0 = pure atmosphere (close), 1 = deep space.
    let space = clamp(sky.params.z, 0.0, 1.0);

    // Reconstruct the world-space view ray from the fullscreen UV.
    // (uv is y-down: ndc.y = 1 - 2*uv.y; see fulltri_uv tests.)
    let ndc = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
    let far = sky.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w);

    let up = clamp(dir.y, -1.0, 1.0);
    let sun = normalize(sky.sun_dir.xyz); // live orbital sun direction

    // The sky has no per-fragment surface position or planet-centre uniform.
    // Use the already-uploaded local night factor to find the terminator;
    // this preserves the SkyUniforms layout and leaves noon/deep night clean.
    let terminator = 4.0 * night * (1.0 - night);
    let golden_hour = smoothstep(0.02, 0.20, terminator)
        * (1.0 - smoothstep(0.72, 0.96, night)) * (1.0 - space);

    // ---- Day atmosphere: rich cerulean -> warm horizon gradient (M9 Bug 5:
    // never washed-out white — deep cerulean zenith through a warm pale
    // horizon, with a gentle warm bloom around the sun's azimuth).
    let zen = vec3<f32>(0.07, 0.24, 0.70); // deep cerulean zenith
    let mid = vec3<f32>(0.16, 0.38, 0.80); // cerulean mid-sky
    var hor = vec3<f32>(0.30, 0.50, 0.82); // warm-leaning rich horizon blue
    hor = mix(hor, vec3<f32>(0.48, 0.40, 0.32), golden_hour * 0.45);
    // Bands start BELOW the horizon line so even low-elevation sky (the
    // Alt-42 view) reads cerulean — never washed-out white. Stops are
    // pre-ACES: Narkowicz + gamma 1/2.2 lifts them back to rich blues.
    let band1 = smoothstep(-0.08, 0.06, up);
    let band2 = smoothstep(0.04, 0.42, up);
    var base = mix(hor, mid, band1);
    base = mix(base, zen, band2);
    // Warm horizon bloom around the sun's azimuth (low elevations only).
    let sun_h = normalize(vec3<f32>(sun.x, 0.0, sun.z));
    let sdh = max(dot(dir, sun_h), 0.0);
    base = base + vec3<f32>(0.12, 0.07, 0.02) * pow(sdh, 6.0) * (1.0 - smoothstep(-0.05, 0.30, up));
    let sd = max(dot(dir, sun), 0.0);
    let sun_disc = smoothstep(0.9992, 0.9997, sd);
    let corona = pow(sd, 180.0) * 1.8 + pow(sd, 16.0) * 0.12;
    let sunset_band = pow(sdh, 10.0) * (1.0 - smoothstep(-0.08, 0.32, up));
    let solar = vec3<f32>(1.0, 0.86, 0.62) * (sun_disc * 8.0 + corona)
        + vec3<f32>(1.0, 0.38, 0.12) * sunset_band * 0.22;
    let day_col = base + solar;

    // ---- Deep space: multi-layer starfield + nebula (fades in with altitude)
    var col = vec3<f32>(0.012, 0.018, 0.05); // deep space base
    col = col + nebula(dir, time);
    col = col + star_layer(dir, 42.0, 0.16, time) * 0.9;  // sparse bright giants
    col = col + star_layer(dir, 110.0, 0.22, time) * 0.6; // mid layer
    col = col + star_layer(dir, 300.0, 0.30, time) * 0.35; // dense dust layer
    // The sun remains visible in space as well as through the atmosphere.
    col = col + solar * (0.35 + 0.65 * space);
    // Low-altitude night keeps a hint of atmosphere at the horizon.
    col = col + vec3<f32>(0.05, 0.06, 0.10) * (1.0 - space) * (1.0 - smoothstep(-0.1, 0.35, up));

    // Smooth altitude blend: atmosphere -> cosmic starfield + nebula.
    let day_w = (1.0 - night) * (1.0 - space);
    return vec4<f32>(mix(col, day_col, day_w), 1.0);
}