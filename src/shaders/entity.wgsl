// Aether Worlds — instanced entity pipeline (bots + buildings).
// Per-instance: model matrix, base color (rgb + visor flag), emissive rgb.
// M7: the Global uniform is a prefix-compatible subset of the scene buffer.
// M8: entities ride the SAME exact tangent-sphere wrap as the voxels
// (curve.yzw = planet centre, curve.x = wrap strength) and hand off via
// params.x = voxel_fade alpha (no dither).
// M13: sRGB -> linear conversion of instance colors + emissive RGB actually
// reaches the fragment stage (was reading e.emissive.a == 0 -> washed out).

struct Global {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    focus: vec4<f32>,
    params: vec4<f32>,    // x = voxel_fade (LOD handoff), y = night 0..1
    curve: vec4<f32>,     // x = cutaway mode, yzw = slice direction
    // Prefix-compatible continuation of the scene Uniforms struct —
    // entity.wgsl only reads `era_tint` (M19 Pass B era light tint); the
    // rest keeps byte offsets exact.
    model_offset: vec4<f32>,
    lights: array<vec4<f32>, 16>,
    light_colors: array<vec4<f32>, 16>,
    cam_pos: vec4<f32>,
    era_tint: vec4<f32>,   // rgb = planetary era light tint (M19 Pass B)
};

struct EInst {
    model : mat4x4<f32>,
    color : vec4<f32>,    // rgb base, a = glow strength
    emissive : vec4<f32>, // rgb emissive
};

@group(0) @binding(0) var<uniform> g : Global;
@group(0) @binding(1) var<storage, read> inst : array<EInst>;
@group(0) @binding(2) var fog_atlas : texture_2d<f32>;
@group(0) @binding(3) var fog_sampler : sampler;

// Matches voxel::PLANET_R and voxel::LAYER_H in the Rust world.
const BASE_R : f32 = 64.0;
const STEP_R : f32 = 0.85;

struct VSIn {
    @location(0) pos      : vec3<f32>,
    @location(1) color    : vec3<f32>,
    @location(2) normal   : vec3<f32>,
    @location(3) emissive : f32,
    @location(4) aux      : f32,
};

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) color    : vec3<f32>,
    @location(1) nrm      : vec3<f32>,
    @location(2) emissive : vec3<f32>,
    @location(3) wpos     : vec3<f32>,
    @location(4) space    : f32,
};

// M11: NO wrap — entity model matrices already place every part on the
// true 360° sphere (tile_frame: translation + Y->normal rotation).

@vertex
fn vs_main(@builtin(instance_index) ii : u32, i : VSIn) -> VSOut {
    let e = inst[ii];
    var o : VSOut;
    let wp = (e.model * vec4<f32>(i.pos, 1.0)).xyz;
    o.clip = g.view_proj * vec4<f32>(wp, 1.0);
    // M13: sRGB -> linear so the bold palette survives the HDR pipeline.
    // Blender multi-material meshes mark fixed-color parts with `aux >= 0.5`
    // (already linear from glTF 2.0) while leaving tintable parts & cubes at
    // `aux == 0.0` so genetic strain colors tint bot armor shells cleanly.
    let lin = pow(max(e.color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    o.color = select(i.color * lin, i.color, i.aux >= 0.5);
    o.nrm = normalize(mat3x3<f32>(e.model[0].xyz, e.model[1].xyz, e.model[2].xyz) * i.normal);
    // M13 + Blender GLB: per-vertex emissive uses the vertex RGB so glowing
    // visors, crystals, furnaces, and lanterns emit true colored HDR bloom.
    o.emissive = e.emissive.rgb + i.color * i.emissive;
    o.wpos = wp;
    o.space = e.emissive.a;
    return o;
}

fn hash13(p : vec3<f32>) -> f32 {
    let q = vec3<f32>(dot(p, vec3<f32>(127.1, 311.7, 74.7)),
                      dot(p, vec3<f32>(269.5, 183.3, 246.1)),
                      dot(p, vec3<f32>(113.5, 271.9, 124.6)));
    return fract(sin(q.x * 12.9898 + q.y * 78.233 + q.z * 37.719) * 43758.5453);
}

fn vnoise2(p : vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let n00 = hash13(vec3<f32>(i, 0.0));
    let n10 = hash13(vec3<f32>(i + vec2<f32>(1.0, 0.0), 0.0));
    let n01 = hash13(vec3<f32>(i + vec2<f32>(0.0, 1.0), 0.0));
    let n11 = hash13(vec3<f32>(i + vec2<f32>(1.0, 1.0), 0.0));
    return mix(mix(n00, n10, u.x), mix(n01, n11, u.x), u.y);
}

// Keep the entity cloud pattern identical to the voxel cloud pattern.
fn cloud_shadow_factor(wpos : vec3<f32>, time : f32, sun_elev : f32) -> f32 {
    if (sun_elev <= 0.05) {
        return 1.0;
    }
    let up = normalize(wpos);
    let p = vec2<f32>(
        dot(up, vec3<f32>(0.83, 0.55, 0.12)),
        dot(up, vec3<f32>(-0.27, 0.41, 0.87))
    ) * 3.0 + vec2<f32>(time * 0.012, time * 0.008);
    let n0 = vnoise2(p);
    let n1 = vnoise2(p * 2.07 + vec2<f32>(17.3, 9.2));
    let n = n0 * 0.65 + n1 * 0.35;
    let cloud_clear = smoothstep(0.22, 0.78, n);
    return mix(0.84, 1.0, cloud_clear);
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

fn sample_fog_vis(wpos : vec3<f32>) -> f32 {
    let coord = fog_atlas_coord(wpos);
    return textureLoad(fog_atlas, coord, 0).r;
}

fn sample_terrain_r(dir : vec3<f32>) -> f32 {
    let coord = fog_atlas_coord(dir);
    let texel = textureLoad(fog_atlas, coord, 0);
    if (texel.r < 128.0 / 255.0) {
        return BASE_R;
    }
    let h = texel.g * 255.0;
    return BASE_R + h * STEP_R;
}

fn apply_mist(col: vec3<f32>, wpos: vec3<f32>, vis: f32, local_night: f32, twilight: f32) -> vec3<f32> {
    let fog = 1.0 - smoothstep(0.05, 0.95, vis);
    if (fog <= 0.001) {
        return col;
    }
    let p = normalize(wpos) * 14.0 + vec3<f32>(g.params.z * 0.18, -g.params.z * 0.11, g.params.z * 0.14);
    let swirl = 0.5 + 0.5 * sin(p.x * 1.7 + sin(p.y * 1.3 + p.z))
        * sin(p.y * 1.9 + sin(p.z * 1.1 - p.x)) * sin(p.z * 1.5 + p.x * 0.7);
    let tone = 0.72 + 0.56 * swirl;
    let day_mist = vec3<f32>(0.085, 0.095, 0.11) * tone;
    let night_mist = vec3<f32>(0.012, 0.014, 0.020) * tone;
    var mist = mix(night_mist, day_mist, 1.0 - local_night);
    mist = mist + vec3<f32>(0.42, 0.16, 0.08) * twilight * 0.12;
    return mix(col, mist, fog * (0.88 + 0.12 * swirl));
}

fn ggx_specular(n: vec3<f32>, view_dir: vec3<f32>, sun: vec3<f32>, roughness: f32, f0: f32) -> vec3<f32> {
    let half_dir = normalize(sun + view_dir);
    let ndh = max(dot(n, half_dir), 0.0);
    let ndv = max(dot(n, view_dir), 0.001);
    let ndl = max(dot(n, sun), 0.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = ndh * ndh * (a2 - 1.0) + 1.0;
    let distribution = a2 / max(3.14159265359 * denom * denom, 0.00001);
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - max(dot(view_dir, half_dir), 0.0), 5.0);
    return vec3<f32>(distribution * fresnel * ndl / (4.0 * ndv));
}

@fragment
fn fs_main(i : VSOut) -> @location(0) vec4<f32> {
    let n = normalize(i.nrm);
    let up = normalize(i.wpos);
    let sun = normalize(g.sun_dir.xyz);
    let sun_elev = dot(up, sun);
    let view_dir = normalize(g.cam_pos.xyz - i.wpos);
    let ndl = max(dot(n, sun), 0.0);
    var fog_vis = 1.0;
    if (i.space < 0.5) {
        fog_vis = sample_fog_vis(i.wpos);
        if (fog_vis < 128.0 / 255.0) {
            discard;
        }
    }
    if (i.space > 0.5) {
        // Galaxy-frame objects are not planet-local fog/cloud geometry.
        // Keep the existing entity pipeline, but use space lighting and HDR
        // emission so orbs, trails, and the Starship read against the stars.
        let space_fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 3.0);
        let space_col = i.color * (0.42 + 0.68 * ndl)
            + i.emissive * 1.35
            + vec3<f32>(0.16, 0.28, 0.52) * space_fresnel * 0.10;
        return vec4<f32>(space_col, g.params.x);
    }
    if (g.curve.x > 0.5 && length(i.wpos) >= BASE_R + 0.15) {
        let slice_dir = normalize(g.curve.yzw);
        let cut_cos = select(select(0.985, 0.948, g.curve.x >= 1.5), 0.32, g.curve.x >= 2.5);
        if (dot(up, slice_dir) > cut_cos) {
            discard;
        }
    }
    var local_night = g.params.y;
    var twilight = 0.0;
    var golden_hour = 0.0;
    if (g.era_tint.w > 0.5) {
        local_night = smoothstep(0.16, -0.16, sun_elev);
        twilight = exp(-pow(sun_elev * 5.5, 2.0));
        golden_hour = smoothstep(-0.12, 0.04, sun_elev)
            * (1.0 - smoothstep(0.28, 0.42, sun_elev));
    }
    // M13: crisper hemisphere ambient + directional sun (vivid palette).
    // M19 Pass B: ambient + sun gently tinted by the planetary era.
    let hemi = mix(vec3<f32>(0.14, 0.19, 0.28), vec3<f32>(0.30, 0.38, 0.52), dot(n, up) * 0.5 + 0.5);
    var amb = mix(hemi, hemi * 0.30, local_night) * g.era_tint.rgb;
    let sun_i = mix(0.95, 0.14, local_night);
    var sun_col = vec3<f32>(1.0, 0.94, 0.82) * g.era_tint.rgb;
    amb = amb + vec3<f32>(1.0, 0.48, 0.22) * twilight * 0.12;
    sun_col = mix(sun_col, vec3<f32>(1.0, 0.72, 0.42) * g.era_tint.rgb, golden_hour * 0.82);
    sun_col = sun_col + vec3<f32>(1.0, 0.48, 0.22) * twilight * 0.12;
    var col = i.color * (amb + sun_col * ndl * sun_i);

    // Neutral bright metals read as rough steel; saturated or dark paint stays matte.
    let luma = dot(i.color, vec3<f32>(0.2126, 0.7152, 0.0722));
    let saturation = max(i.color.r, max(i.color.g, i.color.b)) - min(i.color.r, min(i.color.g, i.color.b));
    let metallic = smoothstep(0.45, 0.75, luma) * (1.0 - smoothstep(0.08, 0.24, saturation));
    let roughness = mix(0.60, 0.30, metallic);
    let f0 = mix(0.04, 0.22, metallic);
    col = col + sun_col * ggx_specular(n, view_dir, sun, roughness, f0) * sun_i;

    // Ground every asset at its base, then let the same drifting cloud
    // field pass over buildings, bots, trees, and terrain.
    let terrain_r = sample_terrain_r(up);
    let above = max(length(i.wpos) - terrain_r, 0.0);
    let contact = mix(0.68, 1.0, smoothstep(0.0, 0.75, above));
    let cloud_shadow = cloud_shadow_factor(i.wpos, g.params.z, sun_elev);
    col = col * contact * cloud_shadow;

    // Sun-tinted Fresnel rim: warm on the lit edge, a restrained cool fill
    // on the shadow edge. The 0.16..0.22 range is deliberately below the
    // bloom threshold so silhouettes stay readable without white blowout.
    let fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 3.0);
    let rim_mod = max(dot(n, sun) * 0.5 + 0.5, 0.15);
    let rim_sun = mix(sun_col, vec3<f32>(0.55, 0.66, 0.98) * g.era_tint.rgb, local_night);
    let rim_color = mix(vec3<f32>(0.16, 0.28, 0.52), rim_sun, rim_mod);
    let rim_strength = 0.16 + 0.06 * rim_mod;
    col = col + rim_color * fresnel * rim_strength;
    let up_dot = dot(n, up);
    let sky_ground = mix(
        vec3<f32>(0.10, 0.075, 0.055),
        vec3<f32>(0.42, 0.58, 0.82) * g.era_tint.rgb,
        0.5 + 0.5 * up_dot
    );
    col = col + sky_ground * fresnel * 0.20 * (1.0 - local_night * 0.65);

    // M13: additive emissive glow, boosted at night.
    col = col + i.emissive * mix(0.7, 2.0, local_night);
    col = apply_mist(col, i.wpos, fog_vis, local_night, twilight);
    // M8: clean alpha LOD handoff (params.x = voxel_fade), no dither.
    return vec4<f32>(col, g.params.x);
}