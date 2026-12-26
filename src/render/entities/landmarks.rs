use glam::{Mat4, Vec3};

use crate::sim::Colony;
use crate::voxel::LandmarkKind;

use super::{push_box_local, tile_frame, EInst};

/// Phase 5 signature landmarks are procedural FX rather than Blender assets.
/// Keeping them here means both the cube-only and model-backed render paths
/// show the same silhouettes, while the discovery check remains the sole fog
/// boundary before any landmark frame or terrain position is evaluated.
pub(super) fn push_landmark_instances(
    out: &mut Vec<EInst>,
    colony: &Colony,
    offset: Vec3,
    time: f32,
) {
    let pulse = 0.78 + 0.22 * (time * 2.4).sin();
    for landmark in &colony.world.landmarks {
        if !colony.is_tile_discovered(landmark.tile) {
            continue;
        }
        let frame = tile_frame(colony, landmark.tile, 0.08, offset);
        match landmark.kind {
            LandmarkKind::AncientMonolith => {
                let amber = [1.0, 0.58, 0.16];
                let cyan = [0.25, 0.95, 1.0];
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.10, 0.0],
                    [1.45, 0.20, 1.45],
                    [0.18, 0.20, 0.25],
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.05, 0.0],
                    [0.72, 1.90, 0.72],
                    amber,
                    [0.35, 0.16, 0.03],
                    0.45,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 2.35, 0.0],
                    [0.48, 1.10, 0.48],
                    [1.0, 0.72, 0.24],
                    [0.55, 0.30, 0.06],
                    0.65,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 3.25, 0.0],
                    [0.11, 5.70, 0.11],
                    cyan,
                    cyan,
                    1.65 * pulse,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 3.00, 0.0],
                    [0.28, 0.28, 0.28],
                    [0.75, 1.0, 1.0],
                    cyan,
                    2.0 * pulse,
                );
            }
            LandmarkKind::GeothermalVent => {
                let basalt = [0.12, 0.10, 0.13];
                let magma = [1.0, 0.20, 0.035];
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.12, 0.0],
                    [1.85, 0.24, 1.85],
                    basalt,
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.58, 0.0],
                    [1.30, 0.82, 1.30],
                    [0.18, 0.14, 0.16],
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.12, 0.0],
                    [0.78, 0.72, 0.78],
                    basalt,
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.48, 0.0],
                    [0.52, 0.34, 0.52],
                    [1.0, 0.48, 0.08],
                    magma,
                    2.1 * pulse,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.28, 0.0],
                    [1.15, 0.08, 1.15],
                    magma,
                    magma,
                    1.25 * pulse,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.90, 0.0],
                    [0.72, 0.18, 0.72],
                    [1.0, 0.32, 0.06],
                    magma,
                    0.85 * pulse,
                );
            }
            LandmarkKind::CrystallineRidge => {
                let frost = [0.40, 0.88, 1.0];
                let ice = [0.72, 0.95, 1.0];
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.10, 0.0],
                    [1.65, 0.20, 1.65],
                    [0.24, 0.38, 0.48],
                    [0.0; 3],
                    0.0,
                );
                let spires: [(f32, f32, f32, f32); 3] = [
                    (-0.52, 0.10, 2.25, -0.24),
                    (0.12, -0.18, 3.05, 0.16),
                    (0.58, 0.24, 1.75, 0.30),
                ];
                for (x, z, h, tilt) in spires {
                    let spire = frame
                        * Mat4::from_translation(Vec3::new(x, 0.0, z))
                        * Mat4::from_rotation_z(tilt);
                    push_box_local(
                        out,
                        spire,
                        [0.0, h * 0.5, 0.0],
                        [0.34, h, 0.34],
                        frost,
                        [0.10, 0.32, 0.42],
                        0.55,
                    );
                    push_box_local(
                        out,
                        spire,
                        [0.0, h + 0.12, 0.0],
                        [0.20, 0.24, 0.20],
                        ice,
                        frost,
                        1.25 * pulse,
                    );
                }
            }
            LandmarkKind::TidalBeacon => {
                let sapphire = [0.06, 0.22, 0.82];
                let cyan = [0.20, 0.90, 1.0];
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.12, 0.0],
                    [1.55, 0.24, 1.55],
                    [0.08, 0.16, 0.30],
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.65, 0.0],
                    [0.68, 3.10, 0.68],
                    sapphire,
                    [0.02, 0.10, 0.35],
                    0.65,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 3.35, 0.0],
                    [0.30, 0.30, 0.30],
                    cyan,
                    cyan,
                    1.8 * pulse,
                );
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::TAU / 8.0;
                    push_box_local(
                        out,
                        frame,
                        [a.cos() * 0.98, 0.38, a.sin() * 0.98],
                        [0.20, 0.12, 0.20],
                        cyan,
                        cyan,
                        1.45 * pulse,
                    );
                }
            }
            LandmarkKind::HeartwoodGrove => {
                let emerald = [0.12, 0.62, 0.25];
                let gold = [1.0, 0.72, 0.20];
                push_box_local(
                    out,
                    frame,
                    [0.0, 0.12, 0.0],
                    [1.70, 0.24, 1.70],
                    [0.20, 0.16, 0.10],
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.55, 0.0],
                    [0.58, 2.90, 0.58],
                    [0.28, 0.20, 0.10],
                    [0.0; 3],
                    0.0,
                );
                push_box_local(
                    out,
                    frame,
                    [0.0, 1.45, 0.0],
                    [0.22, 2.35, 0.22],
                    gold,
                    [1.0, 0.52, 0.12],
                    1.25 * pulse,
                );
                let canopy: [(f32, f32, [f32; 3]); 3] = [
                    (2.85, 2.85, emerald),
                    (3.45, 2.20, [0.20, 0.72, 0.28]),
                    (4.00, 1.45, gold),
                ];
                for (y, width, color) in canopy {
                    push_box_local(
                        out,
                        frame,
                        [0.0, y, 0.0],
                        [width, 0.48, width],
                        color,
                        [0.08, 0.20, 0.04],
                        0.35,
                    );
                }
                push_box_local(
                    out,
                    frame,
                    [0.0, 4.42, 0.0],
                    [0.32, 0.32, 0.32],
                    gold,
                    gold,
                    1.1 * pulse,
                );
            }
        }
    }
}
