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
@group(0) @binding(1) var fog_atlas : texture_2d<f32>;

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

fn fhash(p: vec3<f32>) -> f32 {
    let q = vec3<f32>(
        dot(p, vec3<f32>(127.1, 311.7, 74.7)),
        dot(p, vec3<f32>(269.5, 183.3, 246.1)),
        dot(p, vec3<f32>(113.5, 271.9, 124.6)),
    );
    return fract(sin(q.x * 12.9898 + q.y * 78.233 + q.z * 37.719) * 43758.5453);
}

fn fnoise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = fhash(i);
    let n100 = fhash(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = fhash(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = fhash(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = fhash(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = fhash(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = fhash(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = fhash(i + vec3<f32>(1.0, 1.0, 1.0));
    let x0 = mix(n000, n100, u.x);
    let x1 = mix(n010, n110, u.x);
    let y0 = mix(x0, x1, u.y);
    let x2 = mix(n001, n101, u.x);
    let x3 = mix(n011, n111, u.x);
    return mix(y0, mix(x2, x3, u.y), u.z);
}

fn fbm_cloud(p: vec3<f32>) -> f32 {
    var s = 0.0;
    var a = 0.5;
    var q = p;
    for (var k = 0; k < 3; k = k + 1) {
        s = s + a * fnoise(q);
        q = q * 2.07 + vec3<f32>(13.1, 7.7, 19.3);
        a = a * 0.5;
    }
    return s / 0.875;
}

fn fbm_cloud_detail(p: vec3<f32>) -> f32 {
    var s = 0.0;
    var a = 0.5;
    var q = p;
    for (var k = 0; k < 2; k = k + 1) {
        s = s + a * fnoise(q);
        q = q * 2.07 + vec3<f32>(13.1, 7.7, 19.3);
        a = a * 0.5;
    }
    return s / 0.75;
}

fn fog_atlas_coord(dir : vec3<f32>) -> vec2<i32> {
    let d = normalize(dir);
    let ad = abs(d);
    var face = 0.0;
    var major = d.y;
    var u_axis = vec3<f32>(0.0, 0.0, 1.0);
    var v_axis = vec3<f32>(1.0, 0.0, 0.0);
    if (ad.x >= ad.y && ad.x >= ad.z) {
        major = d.x;
        if (d.x > 0.0) {
            face = 2.0;
            u_axis = vec3<f32>(0.0, 1.0, 0.0);
            v_axis = vec3<f32>(0.0, 0.0, 1.0);
        } else {
            face = 3.0;
            u_axis = vec3<f32>(0.0, 0.0, 1.0);
            v_axis = vec3<f32>(0.0, 1.0, 0.0);
        }
    } else if (ad.y >= ad.z) {
        major = d.y;
        if (d.y > 0.0) {
            face = 0.0;
            u_axis = vec3<f32>(0.0, 0.0, 1.0);
            v_axis = vec3<f32>(1.0, 0.0, 0.0);
        } else {
            face = 1.0;
            u_axis = vec3<f32>(1.0, 0.0, 0.0);
            v_axis = vec3<f32>(0.0, 0.0, 1.0);
        }
    } else {
        major = d.z;
        if (d.z > 0.0) {
            face = 4.0;
            u_axis = vec3<f32>(1.0, 0.0, 0.0);
            v_axis = vec3<f32>(0.0, 1.0, 0.0);
        } else {
            face = 5.0;
            u_axis = vec3<f32>(0.0, 1.0, 0.0);
            v_axis = vec3<f32>(1.0, 0.0, 0.0);
        }
    }
    let inv = 1.0 / abs(major);
    let pi = 3.14159265358979323846;
    let au = (atan(dot(d, u_axis) * inv) / (pi * 0.25) + 1.0) * 32.0;
    let av = (atan(dot(d, v_axis) * inv) / (pi * 0.25) + 1.0) * 32.0;
    let face_i = i32(face);
    let tile_u = clamp(i32(floor(au)), 0, 63);
    let tile_v = clamp(i32(floor(av)), 0, 63);
    return vec2<i32>(face_i * 64 + tile_u, tile_v);
}

@fragment
fn fs_main(i: VSOut) -> @location(0) vec4<f32> {
    let vis = textureLoad(fog_atlas, fog_atlas_coord(i.nrm), 0).r;
    let night = g.params.y;
    let time = g.params.z;
    let theme = g.params.w;
    let nrm = normalize(i.nrm);
    let sun = normalize(g.sun_dir.xyz);
    let view_dir = normalize(g.cam_pos.xyz - i.wpos);

    // True 3D spherical lighting: clear day/night terminator so the unexplored
    // planet always reads as a crisp 3D globe floating in starry space.
    let ndl_raw = dot(nrm, sun);
    let day_lit = smoothstep(-0.18, 0.25, ndl_raw) * (1.0 - night * 0.82);
    let diffuse = max(ndl_raw, 0.0) * (1.0 - night * 0.85);
    let fresnel = pow(1.0 - max(dot(nrm, view_dir), 0.0), 3.0);

    // Concave dark subterranean interior bowl for Crust/Mantle cutaway modes:
    // replaces bright daytime sky behind the cutaway opening with deep shadowed
    // bedrock and subtle glowing magma fissures so shafts and core pop cleanly.
    if g.params.x < -1.5 {
        let swirl = fbm_cloud(nrm * 4.6 + vec3<f32>(0.0, time * 0.006, 0.0));
        let vein = smoothstep(0.56, 0.78, swirl);
        var deep = vec3<f32>(0.024, 0.028, 0.044);
        var magma = vec3<f32>(0.13, 0.042, 0.018);
        if theme >= 1.5 && theme < 2.5 {
            deep = vec3<f32>(0.022, 0.034, 0.056);
            magma = vec3<f32>(0.05, 0.15, 0.22);
        } else if theme >= 2.5 && theme < 3.5 {
            deep = vec3<f32>(0.042, 0.018, 0.015);
            magma = vec3<f32>(0.24, 0.068, 0.018);
        }
        let col = mix(deep, magma, vein);
        return vec4<f32>(col, 1.0);
    }

    // Solid opaque inner planet crust sphere (params.x < 0): never discards,
    // sealing the entire planet interior against starry space or far-side bleed.
    if g.params.x < 0.0 {
        var crust = vec3<f32>(0.05, 0.07, 0.11);
        if theme >= 2.5 && theme < 3.5 {
            crust = vec3<f32>(0.14, 0.06, 0.04);
        } else if theme >= 3.5 {
            crust = vec3<f32>(0.11, 0.08, 0.05);
        }
        return vec4<f32>(crust * (0.35 + 0.65 * day_lit), 1.0);
    }
    // Sea-level fog-of-war shroud (params.x >= 0): covers unexplored tiles
    // flush with the ocean surface; discovered tiles discard cleanly.
    if vis >= 0.5 {
        discard;
    }

    // Swirling planetary cloud/mist bands over the unexplored surface.
    let drift = vec3<f32>(time * 0.012, 0.0, -time * 0.008);
    let swirl = fbm_cloud(nrm * 3.8 + drift);
    let detail = fbm_cloud_detail(nrm * 8.2 - drift * 1.4);
    let cloud_band = smoothstep(0.32, 0.76, swirl * 0.72 + detail * 0.28);

    var day_base = vec3<f32>(0.13, 0.24, 0.38);
    var day_cloud = vec3<f32>(0.36, 0.48, 0.62);
    var night_base = vec3<f32>(0.018, 0.032, 0.068);
    var rim_col = vec3<f32>(0.24, 0.58, 0.98);
    if theme >= 0.5 && theme < 1.5 {
        day_base = vec3<f32>(0.07, 0.26, 0.40);
        day_cloud = vec3<f32>(0.30, 0.54, 0.64);
        night_base = vec3<f32>(0.012, 0.036, 0.072);
        rim_col = vec3<f32>(0.16, 0.76, 0.92);
    } else if theme >= 1.5 && theme < 2.5 {
        day_base = vec3<f32>(0.16, 0.28, 0.44);
        day_cloud = vec3<f32>(0.48, 0.58, 0.72);
        night_base = vec3<f32>(0.016, 0.036, 0.085);
        rim_col = vec3<f32>(0.42, 0.75, 1.0);
    } else if theme >= 2.5 && theme < 3.5 {
        day_base = vec3<f32>(0.20, 0.09, 0.06);
        day_cloud = vec3<f32>(0.44, 0.20, 0.11);
        night_base = vec3<f32>(0.055, 0.018, 0.014);
        rim_col = vec3<f32>(1.0, 0.36, 0.12);
    } else if theme >= 3.5 {
        day_base = vec3<f32>(0.28, 0.19, 0.10);
        day_cloud = vec3<f32>(0.54, 0.38, 0.20);
        night_base = vec3<f32>(0.038, 0.026, 0.048);
        rim_col = vec3<f32>(0.92, 0.62, 0.24);
    }

    let lit_surface = mix(day_base, day_cloud, cloud_band) * (0.28 + 0.95 * diffuse);
    let dark_surface = night_base * (0.75 + 0.55 * cloud_band);
    var col = mix(dark_surface, lit_surface, day_lit);

    // Golden sunset terminator + sapphire/biome atmospheric rim highlight.
    let terminator = exp(-pow(ndl_raw * 5.0, 2.0)) * (1.0 - night * 0.7);
    col = col + vec3<f32>(0.85, 0.40, 0.14) * terminator * 0.22;
    col = col + rim_col * fresnel * (0.18 + 0.52 * day_lit);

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
