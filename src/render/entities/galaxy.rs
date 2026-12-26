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
