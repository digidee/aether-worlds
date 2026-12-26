// Aether Worlds — voxel chunk pipeline (opaque + water).
// Golden rules: sun_dir points TOWARD the sun; shadow UV =
// vec2(lp.x/lp.w*0.5+0.5, 0.5 - lp.y/lp.w*0.5); AO is baked in vertex color.
// M2: ortho shadow frustum around focus (out-of-range / depth>1 => LIT),
// brighter hemisphere fill, 16 dynamic point lights (night colony glow),
// clean water surface pass (params.w = 1).
// M5: procedural ±6% micro-grain per sub-voxel texel, warm golden sun vs
// cool indigo ambient, animated ripple ocean + sapphire/turquoise depth +
// Fresnel sky/sun glints + baked coastal foam (aux mask), deeper AO.
// M8: the 256×256 continent wraps EXACTLY onto the tangent sphere of the
// constant-size R=140 giant planet (legacy yzw = planet centre); voxel meshes
// use true 3D spherical coordinates and curve.x now selects cutaway mode.

struct Global {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,   // xyz = direction TOWARD sun (normalized)
    focus: vec4<f32>,     // xyz = camera focus (shadow frustum center)
    params : vec4<f32>,    // x = voxel_fade (LOD handoff to globe), y = night, z = time, w = water flag
    curve : vec4<f32>,     // x = cutaway mode 0..3, yzw = slice direction
    model_offset : vec4<f32>, // xyz = galaxy-frame offset of the voxel world
    lights : array<vec4<f32>, 16>,       // xyz = pos, w = intensity (0 = off)
    light_colors: array<vec4<f32>, 16>, // rgb = color
    cam_pos: vec4<f32>,                  // xyz = camera eye (water fresnel)
    era_tint : vec4<f32>,                // rgb = planetary era light tint (M19 Pass B)
};

@group(0) @binding(0) var<uniform> g : Global;
@group(0) @binding(1) var shadow_map : texture_depth_2d;
@group(0) @binding(2) var fog_atlas : texture_2d<f32>;
@group(0) @binding(3) var fog_sampler : sampler;

struct VSIn {
    @location(0) pos      : vec3<f32>,
    @location(1) color    : vec3<f32>,  // rgb * baked AO
    @location(2) normal   : vec3<f32>,
    @location(3) emissive : f32,
    @location(4) aux      : f32,        // coastal foam mask (ocean shell)
};

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) color    : vec3<f32>,
    @location(1) nrm      : vec3<f32>,
    @location(2) emissive : f32,
    @location(3) lp       : vec4<f32>,
    @location(4) wpos     : vec3<f32>,
    @location(5) aux      : f32,
};

// M11: NO wrap_to_globe — the voxel mesh vertices are ALREADY true 3D
// spherical coordinates (cube_to_sphere around the planet centre); the mesh
// IS the 360° planet at every zoom level.

@vertex
fn vs_main(i : VSIn) -> VSOut {
    var o : VSOut;
    let p = i.pos + g.model_offset.xyz;
    let world = vec4<f32>(p, 1.0);
    o.clip = g.view_proj * world;
    o.lp = g.light_view_proj * world;
    o.color = i.color;
    // M11: vertex normals are already outward spherical normals.
    o.nrm = i.normal;
    o.emissive = i.emissive;
    o.wpos = p;
    o.aux = i.aux;
    return o;
}

fn hash13(p : vec3<f32>) -> f32 {
    let q = vec3<f32>(dot(p, vec3<f32>(127.1, 311.7, 74.7)),
                      dot(p, vec3<f32>(269.5, 183.3, 246.1)),
                      dot(p, vec3<f32>(113.5, 271.9, 124.6)));
    return fract(sin(q.x * 12.9898 + q.y * 78.233 + q.z * 37.719) * 43758.5453);
}

// M9 Bug 2: large-scale smooth value noise (water depth variation) —
// bilinearly interpolated hash lattice; slow-drifting blobs, never a
// repeating stripe pattern at grazing angles.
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

// M9 Bug 5: daytime sky horizon colour (matches background.wgsl `hor`) —
// the distance-haze target so terrain dissolves into the horizon.
// These mirror voxel::PLANET_R and voxel::LAYER_H exactly.
const BASE_R : f32 = 64.0;
const STEP_R : f32 = 0.85;

// Two smooth noise octaves projected from the spherical direction. The
// drift is shared by terrain and entities so cloud shadows line up.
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

const HAZE_DAY : vec3<f32> = vec3<f32>(0.30, 0.50, 0.82);

fn shadow_factor(uv : vec2<f32>, depth : f32, ndl : f32) -> f32 {
    // Outside the shadow frustum => lit (no hard bisecting seam).
    if uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 {
        return 1.0;
    }
    // Beyond the far plane => lit as well.
    if depth > 1.0 {
        return 1.0;
    }
    let base = vec2<f32>(uv * 2048.0);
    let angle = hash13(vec3<f32>(floor(base), 0.0)) * 6.283185307179586;
    let rotation = mat2x2<f32>(cos(angle), -sin(angle), sin(angle), cos(angle));
    let disk = array<vec2<f32>, 9>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.45, 0.25),
        vec2<f32>(-1.45, -0.25),
        vec2<f32>(-0.25, 1.45),
        vec2<f32>(0.25, -1.45),
        vec2<f32>(1.05, 1.05),
        vec2<f32>(-1.05, 1.05),
        vec2<f32>(1.05, -1.05),
        vec2<f32>(-1.05, -1.05)
    );
    let bias = max(0.0008, 0.0020 * (1.0 - ndl));
    var occ = 0.0;
    for (var k = 0; k < 9; k = k + 1) {
        let texel = vec2<i32>(clamp(floor(base + rotation * disk[k]), vec2<f32>(0.0), vec2<f32>(2047.0)));
        let dd = textureLoad(shadow_map, texel, 0);
        if depth > dd + bias {
            occ = occ + 1.0;
        }
    }
    return 1.0 - 0.72 * (occ / 9.0);
}

// Inverse of the equiangular cube-sphere mapping in voxel/mod.rs. The
// returned coordinates select one of six 64-pixel atlas strips.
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
    // Continuous texel coordinates are deliberately avoided here: filtered
    // sampling could bleed a surveyed neighbor into an unknown tile.
    let face_i = i32(face);
    let tile_u = clamp(i32(floor(au)), 0, 63);
    let tile_v = clamp(i32(floor(av)), 0, 63);
    return vec2<i32>(face_i * 64 + tile_u, tile_v);
}

fn sample_fog_vis(wpos : vec3<f32>) -> f32 {
    let coord = fog_atlas_coord(wpos);
    return textureLoad(fog_atlas, coord, 0).r;
}

// The green channel stores the exact integer voxel height. Unknown tiles
// return the base radius so hidden terrain cannot cast shadows or reflect.
fn sample_terrain_r(dir : vec3<f32>) -> f32 {
    let coord = fog_atlas_coord(dir);
    let texel = textureLoad(fog_atlas, coord, 0);
    if (texel.r < 128.0 / 255.0) {
        return BASE_R;
    }
    let h = texel.g * 255.0;
    return BASE_R + h * STEP_R;
}

// Fourteen short radial samples along the sun give distant voxel cliffs a
// soft shadow even when they are outside the orthographic shadow frustum.
fn ray_march_voxel_shadow(wpos : vec3<f32>, n : vec3<f32>, sun : vec3<f32>) -> f32 {
    let up = normalize(wpos);
    let ndl = dot(n, sun);
    let sun_elev = dot(up, sun);
    if (ndl <= 0.01 || sun_elev <= -0.05) {
        return 1.0;
    }
    let origin = wpos + n * 0.25;
    var res = 1.0;
    for (var si = 0; si < 14; si = si + 1) {
        let t = 0.7 + (13.3 / 13.0) * f32(si);
        let p = origin + sun * t;
        let terrain_r = sample_terrain_r(normalize(p));
        res = min(res, clamp((length(p) - terrain_r) * 2.2 / t + 0.5, 0.0, 1.0));
        if (res <= 0.0) {
            break;
        }
    }
    return res;
}

// Six tangent directions at two distances provide a cheap horizon-AO/GI
// approximation on the spherical voxel surface.
fn voxel_sky_ao(wpos : vec3<f32>, up : vec3<f32>) -> f32 {
    let radial = length(wpos);
    var tangent = cross(up, vec3<f32>(0.0, 1.0, 0.0));
    if (length(tangent) < 0.01) {
        tangent = cross(up, vec3<f32>(1.0, 0.0, 0.0));
    }
    tangent = normalize(tangent);
    let bitangent = normalize(cross(up, tangent));
    var horizon = 0.0;
    for (var di = 0; di < 2; di = di + 1) {
        let dist = mix(2.0, 5.0, f32(di));
        for (var ai = 0; ai < 6; ai = ai + 1) {
            let angle = f32(ai) * 6.283185307179586 / 6.0;
            let tangent_dir = tangent * cos(angle) + bitangent * sin(angle);
            let p = wpos + tangent_dir * dist;
            let rise = sample_terrain_r(normalize(p)) - radial;
            horizon = max(horizon, smoothstep(0.15, 2.8, rise));
        }
    }
    return mix(0.68, 1.0, 1.0 - horizon);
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
    // The voxel world is a sphere centred at the origin. Use its radial
    // direction for local lighting rather than assuming a world-Y up axis.
    let up = normalize(i.wpos);
    let sun = normalize(g.sun_dir.xyz);
    let sun_elev = dot(up, sun);
    let ndl = max(dot(n, sun), 0.0);
    let fog_vis = sample_fog_vis(i.wpos);
    if (fog_vis < 128.0 / 255.0) {
        discard;
    }
    var cut_rim = 0.0;
    if (g.curve.x > 0.5) {
        let slice_dir = normalize(g.curve.yzw);
        let align = dot(up, slice_dir);
        let cut_cos = select(select(0.985, 0.948, g.curve.x >= 1.5), 0.32, g.curve.x >= 2.5);
        let rim_w = select(select(0.008, 0.015, g.curve.x >= 1.5), 0.045, g.curve.x >= 2.5);
        if (align > cut_cos) {
            discard;
        }
        cut_rim = smoothstep(cut_cos - rim_w, cut_cos, align);
    }
    let t = g.params.z;
    var local_night = g.params.y;
    var twilight = 0.0;
    var golden_hour = 0.0;
    if (g.era_tint.w > 0.5) {
        local_night = smoothstep(0.16, -0.16, sun_elev);
        twilight = exp(-pow(sun_elev * 5.5, 2.0));
        // A broad, smooth terminator window: no tint at full noon or deep
        // night, and a gentle amber transition through dawn/dusk.
        golden_hour = smoothstep(-0.12, 0.04, sun_elev)
            * (1.0 - smoothstep(0.28, 0.42, sun_elev));
    }

    // M5 procedural micro-grain: ±6% value variation per sub-voxel texel —
    // grass gets blade texture, stone crisp mineral grain, ores sparkle.
    let cell = floor(i.wpos * 4.0);
    let micro_noise = hash13(cell);
    let grain = 0.94 + 0.12 * micro_noise;
    var albedo : vec3<f32> = i.color * grain;

    // M44: sedimentary bands follow radial distance, with a small noise
    // warp so cliff and canyon walls read as crisp layered rock.
    if g.params.w < 0.5 {
        let cliff = 1.0 - smoothstep(0.42, 0.72, abs(dot(n, up)));
        let r = length(i.wpos);
        let strata = sin((r * 2.8 + micro_noise * 1.4) * 3.14159);
        albedo = albedo * mix(1.0, 0.90 + 0.14 * strata, cliff);

        let flat_top = smoothstep(0.68, 0.90, dot(n, up));
        let dapple = vnoise2(vec2<f32>(
            dot(i.wpos, vec3<f32>(0.7, 0.2, -0.5)),
            dot(i.wpos, vec3<f32>(-0.4, 0.6, 0.7))
        ) * 0.45);
        albedo = albedo * mix(1.0, 0.94 + 0.12 * dapple, flat_top);
    }

    // Hemisphere ambient: cool indigo ground bounce below, sky blue above —
    // warm golden sun against indigo shadows makes blocks pop.
    // M19 Pass B: ambient + sun gently tinted by the planetary era.
    let hemi = mix(vec3<f32>(0.18, 0.24, 0.36), vec3<f32>(0.36, 0.44, 0.60), dot(n, up) * 0.5 + 0.5);
    var amb = mix(hemi, hemi * 0.30, local_night) * g.era_tint.rgb;
    let sun_i = mix(1.0, 0.16, local_night);
    var sun_col = mix(vec3<f32>(1.0, 0.94, 0.82), vec3<f32>(0.55, 0.66, 0.98), local_night) * g.era_tint.rgb;
    amb = amb + vec3<f32>(1.0, 0.48, 0.22) * twilight * 0.12;
    // Blend rather than adding a large warm term: golden hour stays warm
    // without pushing bright snow/ice surfaces into the bloom threshold.
    sun_col = mix(sun_col, vec3<f32>(1.0, 0.72, 0.42) * g.era_tint.rgb, golden_hour * 0.82);
    sun_col = sun_col + vec3<f32>(1.0, 0.48, 0.22) * twilight * 0.12;

    // Horizon occlusion belongs to the ambient/GI term, not the direct sun.
    if g.params.w < 0.5 {
        amb = amb * voxel_sky_ao(i.wpos, up);
    }

    let haze_day = mix(HAZE_DAY, vec3<f32>(0.48, 0.40, 0.32), golden_hour * 0.45);

    var col : vec3<f32> = albedo * (amb + sun_col * ndl * sun_i);
    if g.params.w < 0.5 {
        let uv = vec2<f32>(i.lp.x / i.lp.w * 0.5 + 0.5, 0.5 - i.lp.y / i.lp.w * 0.5);
        let shadow_map_factor = shadow_factor(uv, i.lp.z / i.lp.w * 0.5 + 0.5, ndl);
        let voxel_ray_shadow = ray_march_voxel_shadow(i.wpos, n, sun);
        let shadow = min(shadow_map_factor, mix(0.32, 1.0, voxel_ray_shadow));
        col = col * shadow;
        col = col * cloud_shadow_factor(i.wpos, t, sun_elev);

        // GGX sun highlight plus a restrained hemisphere sky-fill rim.
        let view_dir = normalize(g.cam_pos.xyz - i.wpos);
        col = col + sun_col * ggx_specular(n, view_dir, sun, 0.78, 0.04) * sun_i * 0.26;
        let spec_fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 5.0);
        col = col + hemi * spec_fresnel * 0.08 * (1.0 - local_night);
    }

    // Dynamic point lights (ColonyCore / CityHub / Smelters / AetherRefinery).
    var pl : vec3<f32> = vec3<f32>(0.0);
    for (var li = 0; li < 16; li = li + 1) {
        let inten = g.lights[li].w;
        if inten <= 0.0 { continue; }
        let d = g.lights[li].xyz - i.wpos;
        let dist2 = dot(d, d);
        let att = inten / (1.0 + dist2 * 0.05);
        pl = pl + g.light_colors[li].rgb * att * max(dot(n, normalize(d)), 0.0);
    }
    col = col + albedo * pl * mix(0.4, 1.0, local_night);

    // M44: sparse warm-gold/cyan orbital city-light twinkles on the settled
    // night hemisphere (distance-gated so close-up grass stays clean).
    if g.params.w < 0.5 && local_night > 0.25 {
        let urban_mask = smoothstep(0.10, 0.45, length(pl));
        let orbit_fade = smoothstep(55.0, 145.0, length(g.cam_pos.xyz - i.wpos));
        let window_shimmer = step(0.90, micro_noise);
        let urban_glow = 0.28 * urban_mask * orbit_fade * smoothstep(0.25, 0.75, local_night) * window_shimmer;
        let urban_color = mix(vec3<f32>(1.0, 0.65, 0.24), vec3<f32>(0.35, 0.85, 1.0), step(0.95, micro_noise));
        col = col + urban_color * urban_glow;
    }

    // Emissive glow (AetherCore / Uranium / lanterns / lava) — stronger at night.
    col = col + albedo * i.emissive * mix(0.55, 2.4, local_night);

    if (cut_rim > 0.01) {
        let rim_col = select(vec3<f32>(0.98, 0.64, 0.22), vec3<f32>(0.24, 0.92, 1.0), g.curve.x >= 2.5);
        col = mix(col, rim_col * 1.45, cut_rim * 0.72);
    }

    if g.params.w > 0.5 {
        // M9 Bug 2: soft MULTI-DIRECTIONAL wave ripples (three trains at
        // different directions/frequencies — no single diagonal stripe at
        // grazing angles), smooth turquoise<->sapphire depth variation from
        // large-scale value noise (never a repeating band), gentle Fresnel
        // sky reflection + sun glint. Water skips self-shadowing entirely
        // (shadow_factor is gated to params.w < 0.5), so no acne stripes.
        let v = normalize(g.cam_pos.xyz - i.wpos);
        let wv = i.wpos.xz;
        // Animated micro-ripples perturb the normal for a crisp moving glint.
        let micro = vec3<f32>(
            sin(i.wpos.x * 5.3 + i.wpos.z * 2.1 + t * 3.1),
            0.0,
            sin(i.wpos.z * 4.7 - i.wpos.x * 1.9 - t * 2.6)
        );
        let r1 = sin(wv.x * 0.85 + wv.y * 0.38 - t * 1.5);
        let r2 = sin(wv.x * -0.31 + wv.y * 1.0 + t * 1.1);
        let r3 = sin((wv.x + wv.y) * 0.5 - t * 0.7);
        let rip = vec3<f32>(r1 * 0.5 + r3 * 0.22 + micro.x * 0.12, 0.0, r2 * 0.5 - r3 * 0.22 + micro.z * 0.12);
        let n2 = normalize(n + rip * 0.055);
        let ndl2 = max(dot(n2, sun), 0.0);
        // Smooth depth gradient: slow value-noise blobs of turquoise <->
        // sapphire (smoothstep keeps the transitions gentle, never banded).
        let dn = vnoise2(wv * 0.023 + vec2<f32>(t * 0.010, -t * 0.007));
        let deep = vec3<f32>(0.015, 0.13, 0.38);
        let turq = vec3<f32>(0.09, 0.55, 0.64);
        var wcol : vec3<f32> = mix(deep, turq, smoothstep(0.22, 0.86, dn)) * (0.52 + 0.62 * ndl2);
        wcol = wcol + albedo * 0.30; // keep the kind's fluid tint (lava/ice)
        // March the perturbed reflection ray through the same height atlas.
        // A hit darkens the Fresnel sky colour toward a subtle cliff teal.
        let refl = reflect(-v, n2);
        let refl_origin = i.wpos + n2 * 0.08;
        var cliff_hit = 0.0;
        for (var ri = 0; ri < 10; ri = ri + 1) {
            let rt = 1.0 + (11.0 / 9.0) * f32(ri);
            let rp = refl_origin + refl * rt;
            if (sample_terrain_r(normalize(rp)) > length(rp)) {
                cliff_hit = 1.0;
                break;
            }
        }
        // Fresnel sky reflection and a Blinn-Phong sun sparkle.
        let fres = pow(1.0 - max(dot(n2, v), 0.0), 4.0);
        let reflection_color = mix(
            vec3<f32>(0.30, 0.52, 0.72),
            vec3<f32>(0.025, 0.12, 0.14),
            cliff_hit * 0.72
        );
        wcol = wcol + reflection_color * fres * (0.42 + 0.18 * (1.0 - local_night));
        let h = normalize(sun + v);
        let spec = pow(max(dot(n2, h), 0.0), 48.0);
        wcol = wcol + sun_col * spec * (1.0 - local_night) * 0.85;
        // Two incommensurate, slowly interfering wave trains create sparse
        // sunlit caustic sparks without a repeating diagonal band pattern.
        let caustic_a = sin(wv.x * 2.3 + wv.y * 1.7 + t * 1.8)
            * sin(wv.x * -1.1 + wv.y * 2.9 - t * 1.3);
        let caustic_b = sin(wv.x * 3.7 - wv.y * 1.3 - t * 2.1)
            * sin(wv.x * 0.9 + wv.y * 3.1 + t * 1.6);
        let caustic = pow(max(caustic_a * 0.5 + caustic_b * 0.5, 0.0), 5.0);
        wcol = wcol + vec3<f32>(0.42, 0.82, 1.0) * caustic * (1.0 - local_night) * 0.14;
        // Soft coastal foam (slow, low-frequency — no stripes).
        let foam_n = 0.6 + 0.4 * sin(t * 2.2 + i.wpos.x * 0.5 + i.wpos.z * 0.4);
        wcol = mix(wcol, vec3<f32>(0.92, 0.97, 1.0) * (0.5 + 0.5 * ndl2), i.aux * foam_n * 0.8);
        // M44: an animated lapping crest ribbon inside the coastal foam mask.
        let ripple = rip.x;
        let wave_band = smoothstep(0.35, 0.85, sin(i.aux * 14.0 - t * 2.6 + ripple * 3.2) * 0.5 + 0.5) * smoothstep(0.05, 0.55, i.aux);
        let seafoam = vec3<f32>(0.90, 0.97, 1.0) * (0.30 + 0.70 * (1.0 - local_night));
        wcol = mix(wcol, seafoam, wave_band * 0.42);
        wcol = wcol * cloud_shadow_factor(i.wpos, t, sun_elev);
        if (cut_rim > 0.01) {
            let rim_col = select(vec3<f32>(0.98, 0.64, 0.22), vec3<f32>(0.24, 0.92, 1.0), g.curve.x >= 2.5);
            wcol = mix(wcol, rim_col * 1.45, cut_rim * 0.72);
        }
        // M9 Bug 5: gentle distance haze matched to the sky horizon.
        let hz = smoothstep(90.0, 520.0, length(g.cam_pos.xyz - i.wpos)) * mix(0.5, 0.18, local_night);
        wcol = mix(wcol, mix(haze_day, vec3<f32>(0.045, 0.06, 0.10), local_night), hz);
        wcol = apply_mist(wcol, i.wpos, fog_vis, local_night, twilight);
        return vec4<f32>(wcol, 0.86 * g.params.x);
    }
    // M9 Bug 5: gentle distance atmospheric haze matched to the sky horizon —
    // distant terrain dissolves into the cerulean horizon so the planet feels
    // vast and lush instead of hard-edged.
    let hz = smoothstep(90.0, 520.0, length(g.cam_pos.xyz - i.wpos)) * mix(0.5, 0.18, local_night);
    col = mix(col, mix(haze_day, vec3<f32>(0.045, 0.06, 0.10), local_night), hz);
    col = apply_mist(col, i.wpos, fog_vis, local_night, twilight);
    // M8: clean alpha LOD handoff (params.x = voxel_fade) — the matched
    // R=140 globe texture takes over seamlessly at dist 240..320.
    return vec4<f32>(col, g.params.x);
}