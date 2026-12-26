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

fn fbm2(p : vec3<f32>) -> f32 {
    return vnoise(p) * 0.666667 + vnoise(p * 2.13 + vec3<f32>(17.3)) * 0.333333;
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
    // Star center jittered inside the cell; tight pinpoint falloff.
    let c = id + vec3<f32>(0.5) + (vec3<f32>(h2, h3, h1) - 0.5) * 0.72;
    let d = length(p - c);
    let tw = 0.72 + 0.28 * sin(time * (1.2 + h1 * 3.0) + h2 * 40.0);
    let b = pow(smoothstep(0.11, 0.0, d), 2.2) * tw;
    // Blue-white, crisp white, warm gold, and soft amber spectral classes.
    let blue = vec3<f32>(0.58, 0.74, 1.0);
    let white = vec3<f32>(1.0, 0.98, 0.92);
    let gold = vec3<f32>(1.0, 0.76, 0.38);
    let amber = vec3<f32>(1.0, 0.58, 0.25);
    var tint = mix(blue, white, smoothstep(0.0, 0.42, h3));
    tint = mix(tint, gold, smoothstep(0.42, 0.72, h3));
    tint = mix(tint, amber, smoothstep(0.72, 1.0, h3));
    return tint * b * (0.8 + h2 * 1.25);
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

// Deep-space spiral galaxy in a tilted galactic frame. The luminous plane,
// warm core, logarithmic arm modulation, and dark dust lanes remain visible
// independently of the daytime atmosphere blend.
fn spiral_galaxy(dir : vec3<f32>, time : f32) -> vec3<f32> {
    let tilt = 0.5235988;
    let ct = cos(tilt);
    let st = sin(tilt);
    var g = vec3<f32>(dir.x, ct * dir.y - st * dir.z, st * dir.y + ct * dir.z);
    let roll = 0.31;
    let cr = cos(roll);
    let sr = sin(roll);
    g = vec3<f32>(cr * g.x - sr * g.y, sr * g.x + cr * g.y, g.z);
    let radius = length(g.xz);
    let angle = atan2(g.z, g.x);
    let band = exp(-g.y * g.y / 0.020);
    let wide_band = exp(-g.y * g.y / 0.085);
    let dust_field = fbm(g * 7.0 + vec3<f32>(time * 0.001));
    let arms = pow(0.5 + 0.5 * sin(angle * 2.0 - radius * 10.0 + dust_field * 3.0), 5.0);
    let clouds = smoothstep(0.35, 0.76, fbm(g * 4.2 + vec3<f32>(arms * 1.8)));
    let dust = smoothstep(0.38, 0.62, dust_field);
    let core = exp(-radius * radius * 16.0) * exp(-g.y * g.y / 0.030);
    let indigo = vec3<f32>(0.12, 0.075, 0.30);
    let teal = vec3<f32>(0.055, 0.24, 0.29);
    let amber = vec3<f32>(0.72, 0.34, 0.10);
    let light = (indigo * wide_band * 0.32 + teal * arms * clouds * band * 0.82)
        * (1.0 - dust * 0.58) + amber * core * 1.15;
    return light;
}

// Rippling two-octave curtains: horizontal folds steer the ribbon while a
// second vertical octave breaks it into shimmering, hanging strips.
fn aurora(dir : vec3<f32>, time : f32) -> vec3<f32> {
    let up = clamp(dir.y, -1.0, 1.0);
    let azimuth = atan2(dir.z, dir.x);
    let horizontal = sin(azimuth * 3.0 + time * 0.35)
        + 0.5 * sin(azimuth * 7.0 - time * 0.60);
    let vertical = sin(azimuth * 11.0 + up * 15.0 - time * 0.80)
        + 0.5 * sin(azimuth * 19.0 - up * 27.0 + time * 0.40);
    let center = 0.05 + 0.12 * horizontal;
    let width = 0.18 + 0.04 * vertical;
    let ribbon = exp(-pow((up - center) / width, 2.0));
    let envelope = smoothstep(-0.35, -0.10, up) * (1.0 - smoothstep(0.48, 0.72, up));
    let folds = pow(0.5 + 0.5 * sin(azimuth * 18.0 + horizontal * 3.0 + up * 16.0 - time), 2.2);
    let emerald = vec3<f32>(0.12, 1.25, 0.68);
    let cyan = vec3<f32>(0.16, 0.90, 1.35);
    let violet = vec3<f32>(0.68, 0.24, 1.05);
    var color = mix(emerald, cyan, smoothstep(-0.5, 0.7, vertical));
    color = mix(color, violet, smoothstep(0.18, 0.58, up));
    return color * ribbon * envelope * folds * 1.15;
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

    let theme = sky.params.w;

    // ---- Day atmosphere: biome-specific pre-ACES zenith/mid/horizon stops.
    var zen = vec3<f32>(0.07, 0.24, 0.70); // Terran deep cerulean zenith
    var mid = vec3<f32>(0.16, 0.38, 0.80); // Terran cerulean mid-sky
    var hor = vec3<f32>(0.30, 0.50, 0.82); // Terran rich horizon blue
    if theme >= 0.5 && theme < 1.5 {
        zen = vec3<f32>(0.05, 0.28, 0.74);
        mid = vec3<f32>(0.14, 0.44, 0.82);
        hor = vec3<f32>(0.24, 0.58, 0.80);
    } else if theme >= 1.5 && theme < 2.5 {
        zen = vec3<f32>(0.05, 0.16, 0.56);
        mid = vec3<f32>(0.16, 0.34, 0.68);
        hor = vec3<f32>(0.34, 0.52, 0.74);
    } else if theme >= 2.5 && theme < 3.5 {
        zen = vec3<f32>(0.14, 0.08, 0.10);
        mid = vec3<f32>(0.32, 0.14, 0.09);
        hor = vec3<f32>(0.58, 0.24, 0.09);
    } else if theme >= 3.5 {
        zen = vec3<f32>(0.10, 0.14, 0.44);
        mid = vec3<f32>(0.28, 0.24, 0.46);
        hor = vec3<f32>(0.56, 0.36, 0.18);
    }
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
    base = base + vec3<f32>(0.20, 0.075, 0.035) * pow(sdh, 4.0) * golden_hour * (1.0 - smoothstep(-0.05, 0.42, up));
    base = mix(base, vec3<f32>(0.07, 0.12, 0.28), golden_hour * band2 * 0.12);
    let sd = max(dot(dir, sun), 0.0);
    let sun_disc = smoothstep(0.9992, 0.9997, sd);
    let corona = pow(sd, 180.0) * 1.8 + pow(sd, 16.0) * 0.12;
    let sunset_band = pow(sdh, 10.0) * (1.0 - smoothstep(-0.08, 0.32, up));
    let solar = vec3<f32>(1.0, 0.86, 0.62) * (sun_disc * 8.0 + corona)
        + vec3<f32>(1.0, 0.38, 0.12) * sunset_band * 0.22;
    var day_col = base + solar;
    if up > 0.03 {
        let projected = dir.xz / max(up + 0.16, 0.18);
        let cirrus_field = fbm2(vec3<f32>(projected, 0.0) + vec3<f32>(time * 0.018, 0.0, -time * 0.011));
        let cirrus_mask = smoothstep(0.56, 0.84, cirrus_field)
            * smoothstep(0.03, 0.22, up) * (1.0 - smoothstep(0.65, 0.95, up)) * (1.0 - space);
        var cirrus_color = vec3<f32>(1.0, 0.94, 0.82);
        cirrus_color = mix(cirrus_color, vec3<f32>(1.0, 0.58, 0.22), golden_hour);
        if theme >= 2.5 && theme < 3.5 {
            cirrus_color = vec3<f32>(0.16, 0.065, 0.035);
        }
        day_col = day_col + cirrus_color * cirrus_mask * 0.14;
    }

    // ---- Deep space: multi-layer pinpoint starfield + spiral galaxy band ----
    var col = vec3<f32>(0.004, 0.007, 0.020); // rich velvet deep space base
    col = col + nebula(dir, time) * 0.48;
    let galactic_frame = vec3<f32>(dir.x, 0.8660254 * dir.y - 0.5 * dir.z, 0.5 * dir.y + 0.8660254 * dir.z);
    let plane_stars = 0.45 + 2.10 * exp(-galactic_frame.y * galactic_frame.y / 0.025);
    col = col + star_layer(dir, 115.0, 0.11, time) * plane_stars * 1.45;
    col = col + star_layer(dir, 230.0, 0.17, time) * (0.75 + plane_stars * 0.55) * 1.35;
    col = col + star_layer(dir, 420.0, 0.24, time) * 0.65;
    col = col + spiral_galaxy(dir, time) * 1.35;
    // The sun remains visible in space as well as through the atmosphere.
    col = col + solar * (0.35 + 0.65 * space);
    // Low-altitude night keeps a hint of atmosphere at the horizon.
    col = col + vec3<f32>(0.05, 0.06, 0.10) * (1.0 - space) * (1.0 - smoothstep(-0.1, 0.35, up));
    if theme >= 2.5 && theme < 3.5 {
        col = col + vec3<f32>(0.24, 0.06, 0.015) * night * (1.0 - space) * (1.0 - smoothstep(-0.08, 0.26, up)) * (0.85 + 0.15 * sin(time * 0.8));
    }
    if abs(theme - 2.0) < 0.5 {
        col = col + aurora(dir, time) * smoothstep(0.15, 0.75, night) * (1.0 - space);
    }

    // Smooth altitude blend: atmosphere -> cosmic starfield + nebula.
    let day_w = (1.0 - night) * (1.0 - space);
    return vec4<f32>(mix(col, day_col, day_w), 1.0);
}