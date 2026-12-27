use glam::{Mat3, Mat4, Quat, Vec3};

use crate::render::{galaxy, models, voyage};
use crate::sim::Colony;
use crate::voxel::tile_normal;

use super::{EInst, MAX_ENTITIES};

/// Voyage instances use the existing entity pipeline. `emissive.a` is a
/// renderer flag for deep-space visuals: it bypasses planet-local fog and
/// terrain contact shading while retaining the same draw calls.
fn voyage_cube(model: Mat4, color: [f32; 3], emissive: [f32; 3]) -> EInst {
    EInst {
        model,
        color: [color[0], color[1], color[2], 1.0],
        emissive: [emissive[0], emissive[1], emissive[2], 1.0],
    }
}

fn voyage_model(
    id: models::ModelId,
    model: Mat4,
    color: [f32; 3],
    emissive: [f32; 3],
) -> (models::ModelId, EInst) {
    (id, voyage_cube(model, color, emissive))
}

fn clear_belt_radius(system: &galaxy::GalaxySystem, r: f32, jitter: f32) -> f32 {
    if system
        .planets
        .iter()
        .all(|planet| (r - planet.orbit_radius).abs() >= 14.0)
    {
        return r;
    }

    let mut cuts = vec![145.0, 260.0];
    for planet in &system.planets {
        cuts.push((planet.orbit_radius - 14.0).clamp(145.0, 260.0));
        cuts.push((planet.orbit_radius + 14.0).clamp(145.0, 260.0));
    }
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|window| {
            let mid = (window[0] + window[1]) * 0.5;
            system
                .planets
                .iter()
                .all(|planet| (mid - planet.orbit_radius).abs() >= 14.0)
                .then_some((window[1] - window[0], window[0], window[1]))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(r, |(w, lo, hi)| {
            let pad = (w * 0.1).min(1.0);
            (lo + pad) + ((hi - pad) - (lo + pad)).max(0.0) * jitter.clamp(0.0, 1.0)
        })
}

/// Build the galaxy transit scene: only the oriented Starship and exactly
/// fourteen samples of its cyan/gold Aether exhaust trail. Planets are drawn
/// separately by the real 3D galaxy renderer.
pub fn build_transit_instances(
    voyage: &voyage::VoyageState,
) -> (Vec<EInst>, Vec<(models::ModelId, EInst)>) {
    use models::ModelId;

    let mut out = Vec::new();
    let t = voyage.act_progress();
    let (ship_pos, forward) = voyage.transit_pos(t);
    for i in 0..14 {
        let age = i as f32 / 13.0;
        let trail_t = t - (i + 1) as f32 * 0.018;
        let (trail_pos, trail_forward) = voyage.transit_pos(trail_t);
        let rotation = Quat::from_rotation_arc(Vec3::Y, trail_forward);
        let scale = (0.72 - age * 0.34).max(0.20);
        let model = Mat4::from_translation(trail_pos)
            * Mat4::from_mat3(Mat3::from_quat(rotation))
            * Mat4::from_scale(Vec3::new(scale, scale * 1.8, scale));
        let cyan = i % 3 != 0;
        let color = if cyan {
            [0.20, 0.90, 1.0]
        } else {
            [1.0, 0.74, 0.22]
        };
        let glow = (1.0 - age * 0.65) * 1.8;
        let emissive = if cyan {
            [0.15 * glow, 0.85 * glow, 1.20 * glow]
        } else {
            [1.20 * glow, 0.62 * glow, 0.12 * glow]
        };
        out.push(voyage_cube(model, color, emissive));
    }

    let rotation = Quat::from_rotation_arc(Vec3::Y, forward);
    let ship = Mat4::from_translation(ship_pos)
        * Mat4::from_mat3(Mat3::from_quat(rotation))
        * Mat4::from_scale(Vec3::splat(3.5));
    let models = vec![voyage_model(
        ModelId::StarshipS4,
        ship,
        [1.0; 3],
        [0.08, 0.16, 0.22],
    )];
    out.truncate(MAX_ENTITIES);
    (out, models)
}

/// M26 Pass B: built Dyson collectors and live interplanetary freighters.
/// All instances use the deep-space entity shading path.
pub fn build_galaxy_empire_instances(
    system: &galaxy::GalaxySystem,
    time: f32,
    dyson_nodes: u32,
) -> (
    Vec<EInst>,
    Vec<(models::ModelId, EInst)>,
) {
    use models::ModelId;

    let mut out = Vec::new();
    let mut models = Vec::new();

    // GalaxySystem predates a standalone seed; planet zero's seed is unique
    // and deterministic for the system.
    let belt_seed = system.planets.first().map_or(0, |planet| planet.seed);
    for i in 0..72u64 {
        let rand = |salt| super::spark_rand(belt_seed, i.wrapping_mul(17).wrapping_add(salt));
        let speed = 0.012 + rand(1) * 0.012;
        let angle = rand(2) * std::f32::consts::TAU + time * speed;
        let r = clear_belt_radius(system, 174.0 + rand(3) * 32.0, rand(14));
        let vertical = rand(4) * 10.0 - 5.0;
        let axis = Vec3::new(rand(5) * 2.0 - 1.0, rand(6) * 2.0 - 1.0, rand(7) * 2.0 - 1.0)
            .normalize_or(Vec3::X);
        let tumble = Quat::from_axis_angle(axis, time * (0.35 + rand(8)) + rand(9) * 6.0);
        let scale = Vec3::new(
            1.1 + rand(10) * 1.15,
            0.75 + rand(11) * 0.85,
            1.1 + rand(12) * 1.25,
        );
        let (sin_a, cos_a) = angle.sin_cos();
        let pos = Mat3::from_rotation_x(0.18)
            * Vec3::new(r * cos_a, vertical, r * sin_a);
        let color = match (rand(13) * 3.0) as u8 {
            0 => [0.58, 0.54, 0.56],
            1 => [0.68, 0.48, 0.36],
            _ => [0.66, 0.72, 0.80],
        };
        let emissive = if (i + 1) % 7 == 0 {
            [0.24, 0.88, 1.15]
        } else {
            [0.22, 0.20, 0.19]
        };
        out.push(voyage_cube(
            Mat4::from_translation(pos)
                * Mat4::from_quat(tumble)
                * Mat4::from_scale(scale),
            color,
            emissive,
        ));
    }

    let colonized: Vec<usize> = system
        .planets
        .iter()
        .enumerate()
        .filter(|(_, planet)| planet.colonized)
        .map(|(idx, _)| idx)
        .collect();
    if colonized.len() >= 2 {
        let a = system.planet_pos(colonized[0], time);
        for idx in colonized.iter().skip(1) {
            let b = system.planet_pos(*idx, time);
            let mid = (a + b) * 0.5 + Vec3::Y * 14.0;
            for k in 0..5 {
                let u = (k + 1) as f32 / 6.0;
                let pos = a * (1.0 - u).powi(2) + mid * (2.0 * (1.0 - u) * u) + b * u.powi(2);
                let pulse = 0.55
                    + 0.85 * ((time * 2.2 - u * 4.5).sin() * 0.5 + 0.5).powi(3);
                let color = if k % 2 == 0 {
                    [0.35, 0.92, 1.0]
                } else {
                    [1.0, 0.82, 0.35]
                };
                out.push(voyage_cube(
                    Mat4::from_translation(pos)
                        * Mat4::from_rotation_y(time * 1.4 + k as f32)
                        * Mat4::from_scale(Vec3::splat(0.62)),
                    color,
                    [color[0] * pulse, color[1] * pulse, color[2] * pulse],
                ));
            }
        }
    }

    for (idx, planet) in system.planets.iter().enumerate() {
        if !planet.surveyed || idx % 2 != 1 {
            continue;
        }
        let center = system.planet_pos(idx, time);
        let angle = time * (0.28 + idx as f32 * 0.05);
        let distance = planet.planet_radius * 1.95;
        let (sin_a, cos_a) = angle.sin_cos();
        let pos = center
            + Vec3::new(
                distance * cos_a,
                distance * sin_a * 0.22f32.sin(),
                distance * sin_a * 0.22f32.cos(),
            );
        let scale = Vec3::splat((planet.planet_radius * 0.24).clamp(1.6, 2.6));
        let tumble = Quat::from_rotation_x(time * 0.7 + idx as f32)
            * Quat::from_rotation_y(time * 0.43);
        out.push(voyage_cube(
            Mat4::from_translation(pos)
                * Mat4::from_quat(tumble)
                * Mat4::from_scale(scale),
            [0.66, 0.70, 0.76],
            [0.24, 0.26, 0.30],
        ));
    }

    for (pos, tangent) in system.dyson_node_transforms(time, dyson_nodes) {
        let radial = pos.normalize_or(Vec3::X);
        let fwd = tangent.normalize_or(Vec3::Z);
        let up = fwd.cross(radial).normalize_or(Vec3::Y);
        let frame = Mat4::from_translation(pos) * Mat4::from_mat3(Mat3::from_cols(radial, up, fwd));

        out.push(voyage_cube(
            frame * Mat4::from_scale(Vec3::new(1.5, 1.5, 2.4)),
            [0.92, 0.76, 0.32],
            [0.55, 0.36, 0.08],
        ));
        for side in [-1.0, 1.0] {
            let wing = frame
                * Mat4::from_translation(Vec3::new(0.0, side * 2.8, 0.0))
                * Mat4::from_rotation_z(side * 0.16)
                * Mat4::from_scale(Vec3::new(0.35, 3.8, 1.8));
            out.push(voyage_cube(
                wing,
                [0.18, 0.82, 1.0],
                [0.18, 0.65, 1.10],
            ));
        }
        out.push(voyage_cube(
            frame
                * Mat4::from_translation(Vec3::new(-1.1, 0.0, 0.0))
                * Mat4::from_scale(Vec3::splat(0.9)),
            [1.0, 0.92, 0.65],
            [1.55, 1.05, 0.28],
        ));
    }

    if dyson_nodes >= Colony::DYSON_MAX_NODES {
        let radius = system.star_radius * 2.55;
        let pulse = 1.65 + 0.65 * (time * 2.7).sin();
        for segment in 0..16 {
            let angle = segment as f32 * std::f32::consts::TAU / 16.0 + time * 0.08;
            let (sin_a, cos_a) = angle.sin_cos();
            let pos = Vec3::new(radius * cos_a, 0.0, radius * sin_a);
            let frame = Mat4::from_translation(pos)
                * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2 - angle)
                * Mat4::from_rotation_z(0.16);
            let cyan = segment % 2 == 0;
            let color = if cyan {
                [0.18, 0.88, 1.0]
            } else {
                [0.82, 0.24, 1.0]
            };
            out.push(voyage_cube(
                frame * Mat4::from_scale(Vec3::new(12.0, 2.2, 2.8)),
                color,
                [color[0] * pulse, color[1] * pulse, color[2] * pulse],
            ));
            out.push(voyage_cube(
                frame * Mat4::from_scale(Vec3::new(7.0, 3.0, 3.0)),
                [0.92, 0.55, 1.0],
                [pulse, 0.42 * pulse, 1.45 * pulse],
            ));
        }
    }

    for (pos, forward) in system.probe_positions(time) {
        let fwd = forward.normalize_or(Vec3::Z);
        let radial = pos.normalize_or(Vec3::Y);
        let right = fwd.cross(radial).normalize_or(Vec3::X);
        let up = right.cross(fwd).normalize_or(Vec3::Y);
        let frame = Mat4::from_translation(pos) * Mat4::from_mat3(Mat3::from_cols(right, up, fwd));

        out.push(voyage_cube(
            frame * Mat4::from_scale(Vec3::new(1.25, 0.22, 1.55)),
            [0.96, 0.91, 0.74],
            [0.32, 0.25, 0.10],
        ));
        out.push(voyage_cube(
            frame
                * Mat4::from_translation(Vec3::new(0.0, 0.20, -0.15))
                * Mat4::from_scale(Vec3::new(0.70, 0.18, 0.85)),
            [0.25, 0.95, 1.0],
            [0.35, 1.45, 1.80],
        ));
        for side in [-1.0, 1.0] {
            out.push(voyage_cube(
                frame
                    * Mat4::from_translation(Vec3::new(side * 1.55, 0.0, 0.0))
                    * Mat4::from_scale(Vec3::new(2.25, 0.10, 0.85)),
                [0.16, 0.65, 0.90],
                [0.20, 1.25, 1.65],
            ));
        }
        for (i, distance) in [1.7, 2.6, 3.5].into_iter().enumerate() {
            let glow = 2.1 - i as f32 * 0.45;
            out.push(voyage_cube(
                frame
                    * Mat4::from_translation(Vec3::new(0.0, 0.0, -distance))
                    * Mat4::from_scale(Vec3::splat(0.30 - i as f32 * 0.05)),
                [0.25, 0.95, 1.0],
                [0.25 * glow, 0.85 * glow, glow],
            ));
        }
    }

    for (idx, planet) in system.planets.iter().enumerate() {
        if !matches!(
            planet.owner,
            galaxy::Faction::Solaris | galaxy::Faction::Vesper
        ) {
            continue;
        }
        let center = system.planet_pos(idx, time);
        let color = planet.owner.color();
        let radius = planet.planet_radius * 1.55;
        for segment in 0..12 {
            let angle = segment as f32 * std::f32::consts::TAU / 12.0 + time * 0.16;
            let (sin_a, cos_a) = angle.sin_cos();
            let pos = center + Vec3::new(radius * cos_a, 0.0, radius * sin_a);
            out.push(voyage_cube(
                Mat4::from_translation(pos)
                    * Mat4::from_rotation_y(-angle)
                    * Mat4::from_scale(Vec3::new(0.28, 0.28, radius * 0.30)),
                color,
                [color[0] * 1.8, color[1] * 1.8, color[2] * 1.8],
            ));
        }
        for corvette in 0..2 {
            let angle = time * 0.9 + corvette as f32 * std::f32::consts::PI;
            let (sin_a, cos_a) = angle.sin_cos();
            let forward = Vec3::new(-sin_a, 0.0, cos_a);
            let pos = center + Vec3::new(radius * cos_a, 0.0, radius * sin_a);
            let rotation = Quat::from_rotation_arc(Vec3::Y, forward);
            out.push(voyage_cube(
                Mat4::from_translation(pos)
                    * Mat4::from_mat3(Mat3::from_quat(rotation))
                    * Mat4::from_scale(Vec3::new(1.2, 0.8, 2.8)),
                color,
                [color[0] * 1.4, color[1] * 1.4, color[2] * 1.4],
            ));
            out.push(voyage_cube(
                Mat4::from_translation(pos - forward * 2.4)
                    * Mat4::from_mat3(Mat3::from_quat(rotation))
                    * Mat4::from_scale(Vec3::new(0.65, 0.65, 1.4)),
                color,
                [color[0] * 2.2, color[1] * 2.2, color[2] * 2.2],
            ));
        }
    }

    for ship in system.freighter_ships(time) {
        let color = ship.color;
        let tint = [
            0.85 + color[0] * 0.15,
            0.85 + color[1] * 0.15,
            0.85 + color[2] * 0.15,
        ];
        let emissive = [color[0] * 0.45, color[1] * 0.45, color[2] * 0.45];
        let rotation = Quat::from_rotation_arc(Vec3::Y, ship.forward);
        models.push(voyage_model(
            ModelId::StarshipS4,
            Mat4::from_translation(ship.pos)
                * Mat4::from_mat3(Mat3::from_quat(rotation))
                * Mat4::from_scale(Vec3::splat(2.35)),
            tint,
            emissive,
        ));
        for (i, dist) in [3.4, 6.2, 9.0, 11.8].into_iter().enumerate() {
            let scale = 0.85 - i as f32 * 0.16;
            let glow = 2.4 - i as f32 * 0.42;
            out.push(voyage_cube(
                Mat4::from_translation(ship.pos - ship.forward * dist)
                    * Mat4::from_mat3(Mat3::from_quat(rotation))
                    * Mat4::from_scale(Vec3::splat(scale)),
                color,
                [color[0] * glow, color[1] * glow, color[2] * glow],
            ));
        }
    }
    out.truncate(MAX_ENTITIES);
    models.truncate(models::MAX_MODEL_INSTANCES);
    (out, models)
}

/// M62: eight rotating equatorial brackets and four polar lock pips.
pub fn build_galaxy_selection_reticle(
    system: &galaxy::GalaxySystem,
    selected_planet: Option<usize>,
    time: f32,
) -> Vec<EInst> {
    let Some(idx) = selected_planet else {
        return Vec::new();
    };
    let Some(planet) = system.planets.get(idx) else {
        return Vec::new();
    };
    let center = system.planet_pos(idx, time);
    let radius = planet.planet_radius * 1.52;
    let pulse = 1.35 + 0.35 * (time * 3.5).sin();
    let mut out = Vec::with_capacity(12);
    for k in 0..8 {
        let angle = k as f32 * std::f32::consts::TAU / 8.0 + time * 0.45;
        let (sin_a, cos_a) = angle.sin_cos();
        let pos = center + Vec3::new(radius * cos_a, 0.0, radius * sin_a);
        let color = if k % 2 == 0 {
            [0.25, 0.94, 1.0]
        } else {
            [1.0, 0.82, 0.30]
        };
        out.push(voyage_cube(
            Mat4::from_translation(pos)
                * Mat4::from_rotation_y(-angle)
                * Mat4::from_scale(Vec3::new(0.45, 0.45, planet.planet_radius * 0.52)),
            color,
            [color[0] * pulse, color[1] * pulse, color[2] * pulse],
        ));
    }
    for k in 0..4 {
        let angle = k as f32 * std::f32::consts::FRAC_PI_2 + time * 0.45;
        let offset = Mat3::from_rotation_x(0.55)
            * Vec3::new(radius * angle.cos(), radius * angle.sin(), 0.0);
        let pos = if k < 2 {
            center + Vec3::Y * radius * if k == 0 { 1.0 } else { -1.0 }
        } else {
            center + offset
        };
        out.push(voyage_cube(
            Mat4::from_translation(pos)
                * Mat4::from_rotation_y(angle)
                * Mat4::from_scale(Vec3::splat(0.38)),
            [0.65, 0.90, 1.0],
            [0.55 * pulse, 0.75 * pulse, 1.0 * pulse],
        ));
    }
    out
}

/// Build the descending Starship and its retro-thruster flare for Entry.
pub fn build_entry_instances(
    colony: &Colony,
    voyage: &voyage::VoyageState,
) -> (Vec<EInst>, Vec<(models::ModelId, EInst)>) {
    use models::ModelId;

    let progress = voyage.act_progress();
    let altitude = 32.0 * (1.0 - progress);
    let up = tile_normal(colony.core_tile);
    let base =
        crate::voxel::surface_pos_for(colony.core_tile, colony.world.height(colony.core_tile));
    let frame = Mat4::from_translation(base + up * altitude)
        * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)));
    let ship = frame * Mat4::from_scale(Vec3::splat(1.95));
    let models = vec![voyage_model(
        ModelId::StarshipS4,
        ship,
        [1.0; 3],
        [0.08, 0.16, 0.22],
    )];

    let mut out = Vec::new();
    let flare = 0.25 + (1.0 - progress) * 0.75;
    for i in 0..6 {
        let flicker = 0.82 + 0.18 * (voyage.elapsed * 37.0 + i as f32 * 1.7).sin();
        let local = Vec3::new(
            if i % 2 == 0 { -0.22 } else { 0.22 },
            -0.48 - (i / 2) as f32 * 0.34,
            if i % 3 == 0 { -0.18 } else { 0.18 },
        );
        let scale = (0.30 + (i % 2) as f32 * 0.08) * flare;
        let model = frame
            * Mat4::from_translation(local)
            * Mat4::from_scale(Vec3::new(scale, scale * 1.8, scale));
        let cyan = i % 3 != 0;
        let color = if cyan {
            [0.25, 0.92, 1.0]
        } else {
            [1.0, 0.72, 0.20]
        };
        let glow = flare * flicker * 1.8;
        let emissive = if cyan {
            [0.15 * glow, 0.85 * glow, 1.20 * glow]
        } else {
            [1.20 * glow, 0.62 * glow, 0.12 * glow]
        };
        out.push(voyage_cube(model, color, emissive));
    }
    (out, models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::PlanetTheme;

    #[test]
    fn galaxy_selection_reticle_is_finite_and_centered_on_target() {
        let system = galaxy::GalaxySystem::generate(
            42,
            PlanetTheme::Terran,
            &[PlanetTheme::Terran],
        );
        assert!(build_galaxy_selection_reticle(&system, None, 3.0).is_empty());
        assert!(build_galaxy_selection_reticle(&system, Some(999), 3.0).is_empty());

        let center = system.planet_pos(1, 3.0);
        let instances = build_galaxy_selection_reticle(&system, Some(1), 3.0);
        assert!(instances.len() >= 8);
        for instance in instances {
            assert!(instance.model.to_cols_array().into_iter().all(|v| v.is_finite()));
            assert!(instance.color.into_iter().all(|v| v.is_finite()));
            assert!(instance.emissive.into_iter().all(|v| v.is_finite()));
            let offset = (instance.model.w_axis.truncate() - center).length();
            assert!((offset - system.planets[1].planet_radius * 1.52).abs() < 0.001);
        }
    }

    #[test]
    fn galaxy_belt_moonlets_and_trade_relays_are_finite() {
        let mut system = galaxy::GalaxySystem::generate(
            42,
            PlanetTheme::Terran,
            &[PlanetTheme::Terran],
        );
        let (initial, _) = build_galaxy_empire_instances(&system, 3.0, 0);
        assert!(!initial.iter().any(|instance| {
            matches!(instance.color[..3], [0.35, 0.92, 1.0] | [1.0, 0.82, 0.35])
        }));

        system.planets[1].surveyed = true;
        system.planets[1].colonized = true;
        let (instances, _) = build_galaxy_empire_instances(&system, 3.0, 0);
        assert!(instances.len() <= MAX_ENTITIES);
        for instance in &instances {
            assert!(instance.model.to_cols_array().into_iter().all(|v| v.is_finite()));
            assert!(instance.color.into_iter().all(|v| v.is_finite()));
            assert!(instance.emissive.into_iter().all(|v| v.is_finite()));
        }

        let rocks: Vec<&EInst> = instances
            .iter()
            .filter(|instance| {
                matches!(
                    instance.color[..3],
                    [0.58, 0.54, 0.56] | [0.68, 0.48, 0.36] | [0.66, 0.72, 0.80]
                )
            })
            .collect();
        assert_eq!(rocks.len(), 72);
        assert_eq!(
            rocks
                .iter()
                .filter(|instance| instance.emissive[..3] == [0.24, 0.88, 1.15])
                .count(),
            10
        );
        for rock in rocks {
            let radius = rock.model.w_axis.truncate().length();
            assert!(
                (140.0..=265.0).contains(&radius),
                "asteroid radius out of belt bounds: {radius}"
            );
            assert!(system.planets.iter().all(|planet| {
                (radius - planet.orbit_radius).abs() >= 13.5
            }));
        }

        assert_eq!(
            instances
                .iter()
                .filter(|instance| instance.color[..3] == [0.66, 0.70, 0.76])
                .count(),
            1
        );
        assert_eq!(
            instances
                .iter()
                .filter(|instance| {
                    matches!(instance.color[..3], [0.35, 0.92, 1.0] | [1.0, 0.82, 0.35])
                })
                .count(),
            5
        );
    }
}

