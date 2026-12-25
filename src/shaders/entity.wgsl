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
    curve: vec4<f32>,     // x = wrap strength t, yzw = giant-planet centre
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
    return o;
}

fn sample_fog_vis(wpos: vec3<f32>) -> f32 {
    let d = normalize(wpos);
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
    // Use the same discrete atlas lookup as terrain, so interpolation cannot
    // reveal an unknown entity next to a surveyed tile.
    let face_i = i32(face);
    let tile_u = clamp(i32(floor(au)), 0, 63);
    let tile_v = clamp(i32(floor(av)), 0, 63);
    return textureLoad(fog_atlas, vec2<i32>(face_i * 64 + tile_u, tile_v), 0).r;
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

@fragment
fn fs_main(i : VSOut) -> @location(0) vec4<f32> {
    let n = normalize(i.nrm);
    let up = normalize(i.wpos);
    let sun = normalize(g.sun_dir.xyz);
    let sun_elev = dot(up, sun);
    let view_dir = normalize(g.cam_pos.xyz - i.wpos);
    let ndl = max(dot(n, sun), 0.0);
    let fog_vis = sample_fog_vis(i.wpos);
    if (fog_vis < 128.0 / 255.0) {
        discard;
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

    // Sun-tinted Fresnel rim: warm on the lit edge, a restrained cool fill
    // on the shadow edge. The 0.16..0.22 range is deliberately below the
    // bloom threshold so silhouettes stay readable without white blowout.
    let fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 3.0);
    let rim_mod = max(dot(n, sun) * 0.5 + 0.5, 0.15);
    let rim_sun = mix(sun_col, vec3<f32>(0.55, 0.66, 0.98) * g.era_tint.rgb, local_night);
    let rim_color = mix(vec3<f32>(0.16, 0.28, 0.52), rim_sun, rim_mod);
    let rim_strength = 0.16 + 0.06 * rim_mod;
    col = col + rim_color * fresnel * rim_strength;

    // M13: additive emissive glow, boosted at night.
    col = col + i.emissive * mix(0.7, 2.0, local_night);
    col = apply_mist(col, i.wpos, fog_vis, local_night, twilight);
    // M8: clean alpha LOD handoff (params.x = voxel_fade), no dither.
    return vec4<f32>(col, g.params.x);
}