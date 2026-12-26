// Aether Worlds — real 3D star and planet renderer. All bodies share one
// instanced draw; per-body data is read from storage by instance_index.

struct GalaxyGlobal {
    view_proj : mat4x4<f32>,
    cam_pos : vec4<f32>,
    sun_pos_time : vec4<f32>,
};

struct GalaxyBody {
    center_radius : vec4<f32>,
    params : vec4<f32>, // theme, seed hash, colonized, selected
    tint : vec4<f32>,
};

@group(0) @binding(0) var<uniform> glob : GalaxyGlobal;
@group(0) @binding(1) var<storage, read> bodies : array<GalaxyBody>;

struct VSIn {
    @location(0) pos : vec3<f32>,
    @location(1) uv : vec2<f32>,
};

struct VSOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) world : vec3<f32>,
    @location(1) normal : vec3<f32>,
    @location(2) params : vec4<f32>,
    @location(3) tint : vec4<f32>,
};

@vertex
fn vs_main(i : VSIn, @builtin(instance_index) instance : u32) -> VSOut {
    let body = bodies[instance];
    let world = body.center_radius.xyz + i.pos * body.center_radius.w;
    var out : VSOut;
    out.clip = glob.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = i.pos;
    out.params = body.params;
    out.tint = body.tint;
    return out;
}

fn hash13(p : vec3<f32>) -> f32 {
    let q = vec3<f32>(
        dot(p, vec3<f32>(127.1, 311.7, 74.7)),
        dot(p, vec3<f32>(269.5, 183.3, 246.1)),
        dot(p, vec3<f32>(113.5, 271.9, 124.6)));
    return fract(sin(q.x * 12.9898 + q.y * 78.233 + q.z * 37.719) * 43758.5453);
}

fn noise3(p : vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = hash13(cell);
    let n100 = hash13(cell + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash13(cell + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash13(cell + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash13(cell + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash13(cell + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash13(cell + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash13(cell + vec3<f32>(1.0, 1.0, 1.0));
    let x0 = mix(n000, n100, u.x);
    let x1 = mix(n010, n110, u.x);
    let y0 = mix(x0, x1, u.y);
    let x2 = mix(n001, n101, u.x);
    let x3 = mix(n011, n111, u.x);
    return mix(y0, mix(x2, x3, u.y), u.z);
}

fn fbm(p : vec3<f32>) -> f32 {
    var sum = 0.0;
    var amplitude = 0.5;
    var point = p;
    for (var octave = 0; octave < 5; octave = octave + 1) {
        sum = sum + amplitude * noise3(point);
        point = point * 2.07 + vec3<f32>(13.1, 7.7, 19.3);
        amplitude = amplitude * 0.5;
    }
    return sum;
}

fn rotate_y(p : vec3<f32>, angle : f32) -> vec3<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec3<f32>(c * p.x - s * p.z, p.y, s * p.x + c * p.z);
}

struct Surface {
    color : vec3<f32>,
    ocean : f32,
    emission : vec3<f32>,
};

fn terrain(theme : f32, n : vec3<f32>, p : vec3<f32>, polar_cap : f32) -> Surface {
    let warp = vec3<f32>(
        fbm(p * 1.35 + vec3<f32>(4.2)),
        fbm(p * 1.35 + vec3<f32>(17.8)),
        fbm(p * 1.35 + vec3<f32>(29.1))) - vec3<f32>(0.5);
    let q = p + warp * 0.42;
    let elevation = fbm(q * 1.85);
    let detail = fbm(q * 4.6);
    let ridge = abs(fbm(q * 3.1) - 0.5) * 2.0;
    var result : Surface;
    result.ocean = 0.0;
    result.emission = vec3<f32>(0.0);

    if theme < 0.5 {
        let deep = vec3<f32>(0.008, 0.075, 0.19);
        let shallow = vec3<f32>(0.015, 0.34, 0.43);
        var color = mix(deep, shallow, smoothstep(0.28, 0.51, elevation));
        result.ocean = 1.0 - smoothstep(0.495, 0.515, elevation);
        let land = mix(vec3<f32>(0.12, 0.34, 0.10), vec3<f32>(0.32, 0.48, 0.16), detail);
        color = mix(color, vec3<f32>(0.62, 0.53, 0.30), smoothstep(0.50, 0.535, elevation));
        color = mix(color, land, smoothstep(0.525, 0.57, elevation));
        color = mix(color, vec3<f32>(0.29, 0.27, 0.24), smoothstep(0.66, 0.76, elevation));
        color = mix(color, vec3<f32>(0.88, 0.94, 1.0), smoothstep(0.74, 0.84, elevation));
        color = mix(color, vec3<f32>(0.82, 0.92, 1.0), smoothstep(0.69, 0.82, abs(n.y)) * polar_cap);
        result.color = color;
    } else if theme < 1.5 {
        var color = mix(vec3<f32>(0.008, 0.12, 0.30), vec3<f32>(0.01, 0.46, 0.52), smoothstep(0.12, 0.30, elevation));
        result.ocean = 1.0 - smoothstep(0.285, 0.315, elevation);
        color = mix(color, vec3<f32>(0.025, 0.52, 0.40), smoothstep(0.29, 0.34, elevation));
        color = mix(color, vec3<f32>(0.08, 0.39, 0.16), smoothstep(0.32, 0.43, elevation) * detail);
        color = mix(color, vec3<f32>(0.70, 0.82, 0.88), smoothstep(0.76, 0.86, elevation));
        color = mix(color, vec3<f32>(0.80, 0.94, 1.0), smoothstep(0.76, 0.86, abs(n.y)));
        result.color = color;
    } else if theme < 2.5 {
        var color = mix(vec3<f32>(0.025, 0.16, 0.29), vec3<f32>(0.12, 0.43, 0.58), smoothstep(0.25, 0.48, elevation));
        result.ocean = 1.0 - smoothstep(0.465, 0.50, elevation);
        color = mix(color, vec3<f32>(0.12, 0.20, 0.29), smoothstep(0.47, 0.53, elevation));
        color = mix(color, vec3<f32>(0.55, 0.70, 0.80), smoothstep(0.53, 0.64, elevation));
        color = mix(color, vec3<f32>(0.90, 0.96, 1.0), smoothstep(0.62, 0.73, elevation + detail * 0.12));
        color = mix(color, vec3<f32>(0.88, 0.96, 1.0), smoothstep(0.48, 0.75, abs(n.y)));
        result.color = color;
    } else if theme < 3.5 {
        var color = mix(vec3<f32>(0.025, 0.022, 0.027), vec3<f32>(0.12, 0.10, 0.105), detail);
        color = mix(color, vec3<f32>(0.25, 0.20, 0.18), smoothstep(0.63, 0.79, elevation) * ridge);
        let lava_river = 1.0 - smoothstep(0.008, 0.030, abs(elevation - 0.40 - ridge * 0.035));
        let caldera = 1.0 - smoothstep(0.025, 0.065, abs(elevation - 0.31));
        let lava = max(lava_river, caldera);
        color = mix(color, vec3<f32>(0.65, 0.12, 0.018), lava * 0.75);
        result.emission = vec3<f32>(2.2, 0.55, 0.10) * lava * (0.75 + detail * 0.5);
        result.color = color;
    } else {
        var color = mix(vec3<f32>(0.38, 0.16, 0.065), vec3<f32>(0.76, 0.43, 0.16), detail);
        color = mix(color, vec3<f32>(0.48, 0.22, 0.10), smoothstep(0.32, 0.43, 1.0 - elevation) * 0.65);
        let basin = (1.0 - smoothstep(0.26, 0.36, elevation)) * smoothstep(0.40, 0.68, detail);
        color = mix(color, vec3<f32>(0.08, 0.30, 0.32), basin);
        result.emission = vec3<f32>(0.18, 1.35, 1.55) * basin * 1.25;
        result.color = color;
    }
    return result;
}

@fragment
fn fs_main(i : VSOut) -> @location(0) vec4<f32> {
    let theme = i.params.x;
    let seed = i.params.y;
    let time = glob.sun_pos_time.w;
    let n = normalize(i.normal);
    let view_dir = normalize(glob.cam_pos.xyz - i.world);
    let fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 3.0);

    if theme < -1.5 {
        let p = rotate_y(n * 4.5, time * 0.04 + seed);
        let warp = fbm(p * 1.6 + vec3<f32>(time * 0.03));
        let magma = fbm(p * 2.2 + vec3<f32>(warp * 2.2, -warp * 1.6, warp * 1.7));
        let crystal_band = smoothstep(0.56, 0.74, abs(fbm(p * 3.6 - vec3<f32>(0.0, time * 0.05, 0.0)) - 0.5) * 2.0);
        let facing = max(dot(n, view_dir), 0.0);
        let core_crust = vec3<f32>(0.24, 0.05, 0.02);
        let core_magma = vec3<f32>(1.15, 0.32, 0.03);
        let core_hot = vec3<f32>(1.55, 0.85, 0.18);
        let crystal_cyan = vec3<f32>(0.12, 1.20, 1.75);
        var color = mix(core_crust, core_magma, smoothstep(0.28, 0.62, magma));
        color = mix(color, core_hot, smoothstep(0.60, 0.86, magma * 0.8 + facing * 0.25));
        color = mix(color, crystal_cyan, crystal_band * 0.78);
        color = color + mix(vec3<f32>(1.0, 0.42, 0.08), vec3<f32>(0.18, 0.92, 1.0), 0.5) * fresnel * 1.35;
        return vec4<f32>(color, 1.0);
    }

    if theme < -0.5 {
        let p = rotate_y(n * 5.2, time * 0.025 + seed);
        let warp = fbm(p * 1.8 + vec3<f32>(time * 0.025));
        let plasma = fbm(p * 2.4 + vec3<f32>(warp * 2.0, warp * 1.4, warp * 1.7));
        let granules = smoothstep(0.30, 0.76, plasma);
        let facing = max(dot(n, view_dir), 0.0);
        let center = vec3<f32>(1.0, 0.94, 0.72);
        let limb = vec3<f32>(1.0, 0.30, 0.035);
        var color = mix(limb, center, smoothstep(0.05, 0.82, facing));
        color = color * (2.15 + granules * 1.95);
        let prominence = fbm(rotate_y(n * 8.5, -time * 0.05) + vec3<f32>(0.0, time * 0.04, 0.0));
        color = color + vec3<f32>(1.0, 0.26, 0.045) * fresnel * smoothstep(0.38, 0.76, prominence) * 0.72;
        color = color + vec3<f32>(1.0, 0.58, 0.16) * pow(granules, 3.0) * 0.65;
        color = color + vec3<f32>(1.0, 0.52, 0.10) * fresnel * 1.25;
        return vec4<f32>(color, 1.0);
    }

    let angle = time * 0.045 + seed;
    let rotated = rotate_y(n, angle);
    let p = rotated * (2.5 + fract(seed) * 2.0);
    let sun_dir = normalize(glob.sun_pos_time.xyz - i.world);
    let ndotl_raw = dot(n, sun_dir);
    let day = smoothstep(-0.055, 0.075, ndotl_raw);
    let diffuse = max(ndotl_raw, 0.0);

    // Fog-of-war shrouded cloud globe matching fog.wgsl identically for
    // uncharted worlds (tint.w < 0.01) and partially explored colonies
    // (0.01 <= tint.w < 0.99).
    var shroud_col = vec3<f32>(0.0);
    if i.tint.w < 0.99 {
        let drift = vec3<f32>(time * 0.012, 0.0, -time * 0.008);
        let swirl = fbm(n * 3.8 + drift);
        let detail = fbm(n * 8.2 - drift * 1.4);
        let cloud_band = smoothstep(0.32, 0.76, swirl * 0.72 + detail * 0.28);
        var day_base = vec3<f32>(0.13, 0.24, 0.38);
        var day_cloud = vec3<f32>(0.36, 0.48, 0.62);
        var night_base = vec3<f32>(0.018, 0.032, 0.068);
        var rim_col = vec3<f32>(0.24, 0.58, 0.98);
        if i.tint.w >= 0.01 {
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
        }
        let day_lit = smoothstep(-0.18, 0.25, ndotl_raw);
        let lit_surface = mix(day_base, day_cloud, cloud_band) * (0.28 + 0.95 * diffuse);
        let dark_surface = night_base * (0.75 + 0.55 * cloud_band);
        shroud_col = mix(dark_surface, lit_surface, day_lit);
        let term = exp(-pow(ndotl_raw * 5.0, 2.0));
        shroud_col = shroud_col + vec3<f32>(0.85, 0.40, 0.14) * term * 0.22;
        shroud_col = shroud_col + rim_col * fresnel * (0.18 + 0.52 * day_lit);
        if i.tint.w < 0.01 {
            if i.params.w > 0.5 {
                shroud_col = shroud_col + vec3<f32>(1.0, 0.85, 0.35) * fresnel * 0.55;
            }
            return vec4<f32>(shroud_col, 1.0);
        }
    }

    let surface = terrain(theme, n, p, select(0.0, 1.0, i.tint.w >= 0.99));

    let cloud_p = rotate_y(n, angle + time * 0.009) * 3.7 + vec3<f32>(time * 0.018, 0.0, 0.0);
    let cloud_field = fbm(cloud_p);
    let clouds = smoothstep(0.55, 0.73, cloud_field);
    let shadow_field = fbm(rotate_y(n, angle) * 3.7 + vec3<f32>(0.16, -0.10, 0.08));
    let cloud_shadow = mix(1.0, 0.76, smoothstep(0.52, 0.70, shadow_field));
    let ambient = select(0.035, 0.34, i.tint.w < 0.99);
    let diff_gain = select(1.18, 0.88, i.tint.w < 0.99);
    var color = surface.color * (ambient + diffuse * diff_gain) * cloud_shadow;
    color = mix(color, vec3<f32>(0.72, 0.80, 0.88) * (0.055 + diffuse * 0.82), clouds * 0.68);

    if i.tint.w >= 0.01 {
        let twilight = exp(-pow(ndotl_raw * 6.0, 2.0)) * (1.0 - clouds * 0.35);
        color = color + vec3<f32>(0.55, 0.22, 0.06) * twilight * 0.16;
    }

    let half_dir = normalize(sun_dir + view_dir);
    let specular = pow(max(dot(n, half_dir), 0.0), 96.0) * surface.ocean * day;
    color = color + vec3<f32>(1.0, 0.92, 0.72) * specular * 1.65;

    var atmosphere_tint = i.tint.rgb;
    if theme < 0.5 {
        atmosphere_tint = vec3<f32>(0.20, 0.52, 1.0);
    } else if theme < 1.5 {
        atmosphere_tint = vec3<f32>(0.12, 0.85, 0.78);
    } else if theme < 2.5 {
        atmosphere_tint = vec3<f32>(0.42, 0.72, 1.0);
    } else if theme < 3.5 {
        atmosphere_tint = vec3<f32>(1.0, 0.24, 0.07);
    } else {
        atmosphere_tint = vec3<f32>(0.95, 0.58, 0.20);
    }
    let terminator = exp(-ndotl_raw * ndotl_raw / 0.018);
    color = color + atmosphere_tint * fresnel * (0.16 + day * 0.24);
    color = color + vec3<f32>(1.0, 0.38, 0.08) * terminator * fresnel * 0.42;
    color = color + surface.emission * (0.45 + day * 0.75);

    if i.params.z > 0.5 && surface.ocean < 0.5 && i.tint.w >= 0.99 {
        let city_noise = fbm(rotate_y(n, -angle) * 38.0);
        let cities = smoothstep(0.64, 0.79, city_noise) * (1.0 - day);
        color = color + mix(vec3<f32>(1.0, 0.52, 0.12), vec3<f32>(0.20, 0.90, 1.0), detail_mask(p)) * cities * 1.8;
    }
    if i.tint.w < 0.99 {
        let cap_y = mix(0.90, -1.05, i.tint.w);
        let explored = smoothstep(cap_y - 0.05, cap_y + 0.05, n.y);
        color = mix(shroud_col, color, explored);
    }
    color = color + vec3<f32>(1.0, 0.72, 0.22) * fresnel * i.params.w * 0.48;
    return vec4<f32>(color, 1.0);
}

fn detail_mask(p : vec3<f32>) -> f32 {
    return smoothstep(0.48, 0.72, noise3(p * 7.0));
}
