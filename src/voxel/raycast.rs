//! M11 exact mouse ray→sphere picking on all 6 faces: adaptive radial march
//! (tile arc ≈ 1.76 world units, relief ≤ 12) + bisection refinement, with
//! `sphere_to_tile` at every sample — exact tile picks across every cube-face
//! seam. Water counts as a hit surface so causeways/bridges snap to it.

use glam::Vec3;

use super::{MAX_H, PLANET_R, SEA_LEVEL, TileCoord, World, sphere_to_tile};

/// One exact surface hit: tile + outward normal + hit point + the tile the
/// ray entered from (Add / building placement target).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileHit {
    pub tile: TileCoord,
    /// Outward tile normal (`tile_normal`) — entity up-vector basis.
    pub normal: Vec3,
    /// World position (planet-local frame) of the hit point.
    pub pos: Vec3,
    /// Tile stepped in from (same tile for heightfield tops).
    pub prev_tile: TileCoord,
}

fn target_radius(w: &World, t: TileCoord) -> f32 {
    let mut r = PLANET_R + w.height(t) as f32 * super::LAYER_H;
    if w.height(t) < SEA_LEVEL {
        // Water surface is pickable (bridge snapping).
        r = r.max(PLANET_R + (SEA_LEVEL as f32 - 0.12) * super::LAYER_H);
    }
    r
}

/// Exact radial march + bisection. `origin`/`dir` in planet-local frame
/// (dir normalized internally). None when no surface within `max_dist`.
pub fn raycast(w: &World, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<TileHit> {
    let d = dir.normalize();
    let r_out = PLANET_R + MAX_H as f32 * super::LAYER_H + 1.0;
    // Bounding-sphere entry/exit.
    let oc = origin;
    let b = oc.dot(d);
    let c = oc.length_squared() - r_out * r_out;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let mut t = (-b - sq).max(0.0);
    let t1 = (-b + sq).min(max_dist);
    if t > t1 {
        return None;
    }
    // Coarse adaptive march.
    let mut t_prev = t;
    let step = 0.30f32;
    while t <= t1 {
        let p = origin + d * t;
        let r = p.length();
        let tile = sphere_to_tile(p / r);
        if r <= target_radius(w, tile) + 0.02 {
            // Bisect between t_prev (outside) and t (inside).
            let mut lo = t_prev;
            let mut hi = t;
            for _ in 0..26 {
                let mid = (lo + hi) * 0.5;
                let pm = origin + d * mid;
                let rm = pm.length();
                let tm = sphere_to_tile(pm / rm);
                if rm <= target_radius(w, tm) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let pf = origin + d * hi;
            let rf = pf.length();
            let tf = sphere_to_tile(pf / rf);
            return Some(TileHit {
                tile: tf,
                normal: tf.normal(),
                pos: pf,
                prev_tile: tf,
            });
        }
        t_prev = t;
        t += step.max((r - PLANET_R) * 0.25).min(1.2);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::r#gen::{LANDING, generate};
    use crate::voxel::{Face, SEA_LEVEL};

    fn mk(seed: u64) -> World {
        let mut w = World::new(seed);
        generate(&mut w, seed);
        w
    }

    #[test]
    fn top_down_picks_landing_plateau() {
        let w = mk(11);
        let center = LANDING.surface_pos(w.height(LANDING));
        let hit = raycast(&w, center + Vec3::Y * 60.0, Vec3::NEG_Y, 200.0).expect("hit");
        assert_eq!(hit.tile.face, Face::PosY);
        assert_eq!(hit.tile.u, LANDING.u);
        assert_eq!(hit.tile.v, LANDING.v);
        assert!(hit.normal.dot(Vec3::Y) > 0.99, "normal {:?}", hit.normal);
    }

    #[test]
    fn water_is_pickable_and_normal_is_outward() {
        let w = mk(1337);
        // Find an ocean tile, aim straight down at it.
        let ocean = (0..4096u32)
            .map(|i| TileCoord::new(Face::PosZ, i % 64, i / 64))
            .find(|t| w.height(*t) < SEA_LEVEL)
            .expect("ocean on +Z face");
        let center = ocean.surface_pos(SEA_LEVEL);
        let hit = raycast(&w, center + ocean.normal() * 60.0, -ocean.normal(), 200.0)
            .expect("water hit");
        assert_eq!(hit.tile, ocean);
        assert!(hit.normal.dot(ocean.normal()) > 0.99);
    }

    #[test]
    fn tangent_ray_misses_and_seam_picks_are_contiguous() {
        let w = mk(11);
        // Tangential ray never hits.
        assert!(raycast(&w, Vec3::new(300.0, 0.0, 0.0), Vec3::Y, 600.0).is_none());
        // Rays straddling the +Y/+Z seam pick contiguous tiles.
        let seam = Vec3::new(0.0, 1.0, 1.0).normalize();
        let a = raycast(&w, seam * 200.0, -seam, 400.0).expect("seam hit a");
        let b = raycast(&w, seam * 200.0 + Vec3::X * 0.4, -seam, 400.0).expect("seam hit b");
        let da = a.tile.normal().angle_between(b.tile.normal());
        assert!(da < 0.25, "seam picks far apart: {da}");
    }
}