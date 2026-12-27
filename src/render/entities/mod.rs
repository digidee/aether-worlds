//! M11 instanced entity visuals for the 360° cube-sphere: unit-cube mesh +
//! multi-part low-poly models for buildings and bots, ALL oriented 100%
//! upright and grounded perpendicular to the sphere surface
//! (`Quat::from_rotation_arc(Y, tile_normal)`), plus:
//! - pulsing 3D ACTION BEACONS (ring + light pillar, color-coded by
//!   FeedKind, fading over BEACON_LIFE_TICKS) on every AI/player action;
//! - harvest sparks;
//! - the glowing brush-ghost footprint (oriented per tile).
//! - M13: bold signature colors for EVERY building (sRGB, shader-side
//!   linearization) + the golden pulsing selection ring.
//!
//! Matches `entity.wgsl` (`EInst` storage).

mod galaxy;
mod landmarks;

pub use galaxy::{
    build_entry_instances, build_galaxy_empire_instances, build_galaxy_selection_reticle,
    build_transit_instances,
};
use landmarks::push_landmark_instances;

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Quat, Vec3};

use crate::sim::actions::{ActionBeacon, FeedKind};
use crate::sim::bot::Bot;
use crate::sim::buildings::{BlueprintKind, Building};
use crate::sim::{Colony, GodPower, WorldEra, bot::BotKind};
use crate::voxel::block::Block;
use crate::voxel::mesher::MeshVertex;
use crate::voxel::{TileCoord, tile_normal};

pub const MAX_ENTITIES: usize = 32_768;
pub const CUBE_INDICES: u32 = 36; // 6 faces * 2 tris

/// Instance data (matches entity.wgsl `EInst`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct EInst {
    pub model: Mat4,
    pub color: [f32; 4],
    pub emissive: [f32; 4],
}

/// Unit-cube entity mesh (CCW, per-face normals, white).
pub fn cube_mesh() -> (Vec<MeshVertex>, Vec<u32>) {
    let mut v = Vec::new();
    let mut idx = Vec::new();
    // (normal, 4 corners CCW viewed from outside)
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1.0, 0.0, 0.0],
            [
                [0.5, -0.5, -0.5],
                [0.5, 0.5, -0.5],
                [0.5, 0.5, 0.5],
                [0.5, -0.5, 0.5],
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, 0.5, -0.5],
                [-0.5, -0.5, -0.5],
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [
                [-0.5, 0.5, -0.5],
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, 0.5, -0.5],
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, -0.5, -0.5],
            ],
        ),
        (
            [0.0, 0.0, 1.0],
            [
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                [0.5, -0.5, -0.5],
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [0.5, 0.5, -0.5],
            ],
        ),
    ];
    for (n, corners) in faces {
        let base = v.len() as u32;
        for c in corners {
            v.push(MeshVertex {
                pos: c,
                color: [1.0, 1.0, 1.0],
                normal: n,
                emissive: 0.0,
                aux: 0.0,
            });
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (v, idx)
}

/// Bridge deck height layer above `SEA_LEVEL` (water surface sits at
/// `SEA_LEVEL - 0.12`, so `SEA_LEVEL + 0.45` gives clean clearance above water).
pub const BRIDGE_DECK_H: f32 = crate::voxel::SEA_LEVEL as f32 + 0.45;

/// True when a Road tile spans water (renders as an elevated bridge).
fn is_water_tile(colony: &Colony, tile: TileCoord) -> bool {
    colony.world.height(tile) < crate::voxel::SEA_LEVEL || colony.world.is_water(tile)
}

/// M17 P2: a road tile is ELEVATED when it spans OCEAN or a LOWER VALLEY
/// (net of its recorded deck) — viaducts span both.
fn road_is_elevated(colony: &Colony, tile: TileCoord) -> bool {
    is_water_tile(colony, tile) || colony.road_deck_h(tile) > colony.world.height(tile)
}

/// World-space deck position (planet-local) for a road/bridge tile or a bot
/// standing on it (M17 P2): a mountain TUNNEL deck snaps to the tunnel floor;
/// an elevated viaduct deck rides `deck_h + clearance` above the planet
/// (water: BRIDGE_DECK_H for clean ocean clearance, valley: +0.05); dry
/// roads sit exactly on the terrain surface.
fn road_deck_pos(colony: &Colony, tile: TileCoord) -> Vec3 {
    if let Some(&floor_h) = colony.tunnels.get(&tile) {
        return crate::voxel::surface_pos_for(tile, floor_h);
    }
    let terrain_h = colony.world.height(tile);
    if is_water_tile(colony, tile) {
        // Ocean viaduct: BRIDGE_DECK_H (SEA_LEVEL + 0.45) clears the water.
        return tile.normal() * (crate::voxel::PLANET_R + BRIDGE_DECK_H * crate::voxel::LAYER_H);
    }
    let deck_h = colony.road_deck_h(tile);
    if deck_h > terrain_h {
        // Valley viaduct: recorded deck + a hair of clearance.
        return tile.normal()
            * (crate::voxel::PLANET_R + (deck_h as f32 + 0.05) * crate::voxel::LAYER_H);
    }
    crate::voxel::surface_pos_for(tile, terrain_h)
}

/// Oriented frame spanning from `a` toward `b` (local +Z along `b - a`,
/// local +Y orthogonalized toward outward normal `up`). Naturally tilts to
/// form smooth ramps across height steps and bridge-to-shore transitions.
fn span_frame(origin: Vec3, dir: Vec3, up_hint: Vec3, offset: Vec3) -> Mat4 {
    let fwd = dir.normalize_or(Vec3::Z);
    let right = up_hint.cross(fwd).normalize_or(Vec3::X);
    let up = fwd.cross(right).normalize_or(up_hint);
    let basis = Mat3::from_cols(right, up, fwd);
    Mat4::from_translation(origin + offset) * Mat4::from_mat3(basis)
}

/// Connected stone-pavement road (on dry land) or elevated timber/stone
/// VIADUCT bridge with piers & side railings (over water OR a lower valley,
/// M17 P2). Zero yellow `+` crosses.
fn push_road_or_bridge<H1: std::hash::BuildHasher, H2: std::hash::BuildHasher>(
    out: &mut Vec<EInst>,
    colony: &Colony,
    tile: TileCoord,
    offset: Vec3,
    roads: &std::collections::HashSet<TileCoord, H1>,
    all_buildings: &std::collections::HashSet<TileCoord, H2>,
) {
    use crate::voxel::step_tile;
    let up = tile_normal(tile);
    let deck = road_deck_pos(colony, tile);
    let terrain_h = colony.world.height(tile);
    let deck_h = colony.road_deck_h(tile);
    let bridge = is_water_tile(colony, tile) || deck_h > terrain_h;
    let frame = Mat4::from_translation(deck + offset)
        * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)));

    // Estimate exact local tile width on the sphere from an adjacent tile.
    let nb_ref = step_tile(tile, 1, 0);
    let tw = (nb_ref.normal() - up).length()
        * (crate::voxel::PLANET_R + crate::voxel::SEA_LEVEL as f32 * crate::voxel::LAYER_H);
    let tw = tw.clamp(1.25, 2.15);

    let dirs: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let connected = |du: i32, dv: i32| {
        let nb = step_tile(tile, du, dv);
        colony.is_tile_discovered(nb) && (roads.contains(&nb) || all_buildings.contains(&nb))
    };

    if !bridge {
        // ---- Dry-land connected stone pavement (no cross) ----
        let paver = [0.35, 0.37, 0.41];
        let curb = [0.50, 0.52, 0.56];
        let seam = [0.43, 0.45, 0.49];
        // Curb plinth + main pavement slab at tile center.
        push_box_local(
            out,
            frame,
            [0.0, 0.03, 0.0],
            [tw * 0.78, 0.06, tw * 0.78],
            curb,
            [0.0, 0.0, 0.0],
            0.0,
        );
        push_box_local(
            out,
            frame,
            [0.0, 0.075, 0.0],
            [tw * 0.68, 0.09, tw * 0.68],
            paver,
            [0.0, 0.0, 0.0],
            0.0,
        );
        // Subtle paver cap inset (gives stone-tile depth; mild night visibility).
        push_box_local(
            out,
            frame,
            [0.0, 0.125, 0.0],
            [tw * 0.48, 0.015, tw * 0.48],
            seam,
            [0.55, 0.60, 0.68],
            0.08,
        );

        // Seamless connected pavement arms toward every adjacent road/building.
        for &(du, dv) in &dirs {
            if !connected(du, dv) {
                continue;
            }
            let nb = step_tile(tile, du, dv);
            let nb_deck = road_deck_pos(colony, nb);
            let diff = nb_deck - deck;
            let len = diff.length();
            if len < 0.05 {
                continue;
            }
            let arm_len = len * 0.56;
            let sf = span_frame(deck + diff * 0.27, diff, up, offset);
            // Continuous curb base + pavement surface + raised side curbs.
            push_box_local(
                out,
                sf,
                [0.0, 0.03, 0.0],
                [tw * 0.76, 0.06, arm_len],
                curb,
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                sf,
                [0.0, 0.075, 0.0],
                [tw * 0.66, 0.09, arm_len],
                paver,
                [0.0, 0.0, 0.0],
                0.0,
            );
            for sx in [-tw * 0.35, tw * 0.35] {
                push_box_local(
                    out,
                    sf,
                    [sx, 0.105, 0.0],
                    [0.09, 0.06, arm_len],
                    curb,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
            }
        }
    } else {
        // ---- Elevated Viaduct (water OR valley: piers + connected railings) ----
        let deck_timber = [0.48, 0.35, 0.22];
        let girder = [0.24, 0.27, 0.32];
        let pier_stone = [0.32, 0.35, 0.40];
        let rail = [0.60, 0.58, 0.54];

        // Vertical stone support piers descending from deck down to the
        // seabed / valley floor below.
        let seabed_r =
            crate::voxel::PLANET_R + colony.world.height(tile) as f32 * crate::voxel::LAYER_H;
        let deck_r = deck.length();
        let pier_h = (deck_r - seabed_r + 0.55).max(0.9);
        let pier_mid_y = -pier_h * 0.5 + 0.02;
        push_box_local(
            out,
            frame,
            [-tw * 0.24, pier_mid_y, 0.0],
            [0.24, pier_h, 0.28],
            pier_stone,
            [0.0, 0.0, 0.0],
            0.0,
        );
        push_box_local(
            out,
            frame,
            [tw * 0.24, pier_mid_y, 0.0],
            [0.24, pier_h, 0.28],
            pier_stone,
            [0.0, 0.0, 0.0],
            0.0,
        );
        // Cross-beam cap tying the two piers together under the deck.
        push_box_local(
            out,
            frame,
            [0.0, -0.14, 0.0],
            [tw * 0.78, 0.18, tw * 0.74],
            girder,
            [0.0, 0.0, 0.0],
            0.0,
        );
        // Elevated timber bridge deck slab.
        push_box_local(
            out,
            frame,
            [0.0, 0.05, 0.0],
            [tw * 0.74, 0.16, tw * 0.74],
            deck_timber,
            [0.0, 0.0, 0.0],
            0.0,
        );
        for sx in [-tw * 0.38, tw * 0.38] {
            push_box_local(
                out,
                frame,
                [sx, 0.34, 0.0],
                [0.075, 0.09, 0.075],
                [0.45, 0.92, 1.0],
                [0.30, 0.88, 1.0],
                0.95,
            );
        }

        // Connected bridge spans (plus shore ramps when meeting dry land) and
        // protective side railings along open water edges.
        let mut any_conn = false;
        for &(du, dv) in &dirs {
            let nb = step_tile(tile, du, dv);
            let (diff, len) = if colony.is_tile_discovered(nb) {
                let diff = road_deck_pos(colony, nb) - deck;
                (diff, diff.length())
            } else {
                // Unknown neighbours must not affect visible bridge geometry.
                (Vec3::ZERO, 1.0)
            };
            if len < 0.05 {
                continue;
            }
            if connected(du, dv) {
                any_conn = true;
                let arm_len = len * 0.56;
                let sf = span_frame(deck + diff * 0.27, diff, up, offset);
                // Continuous steel under-girder + elevated timber roadway.
                push_box_local(
                    out,
                    sf,
                    [0.0, -0.10, 0.0],
                    [tw * 0.72, 0.14, arm_len],
                    girder,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
                push_box_local(
                    out,
                    sf,
                    [0.0, 0.05, 0.0],
                    [tw * 0.72, 0.15, arm_len],
                    deck_timber,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
                // Continuous side railings + stanchion posts flanking the span!
                for sx in [-tw * 0.36, tw * 0.36] {
                    push_box_local(
                        out,
                        sf,
                        [sx, 0.34, 0.0],
                        [0.08, 0.08, arm_len],
                        rail,
                        [0.0, 0.0, 0.0],
                        0.0,
                    );
                    push_box_local(
                        out,
                        sf,
                        [sx, 0.20, 0.0],
                        [0.09, 0.28, 0.09],
                        pier_stone,
                        [0.0, 0.0, 0.0],
                        0.0,
                    );
                }
            } else {
                // Open water edge: guardrail + corner posts along this side.
                let edge_dir = (nb.normal() - up).normalize_or(Vec3::Z);
                let sf = span_frame(deck + edge_dir * (tw * 0.36), edge_dir, up, offset);
                push_box_local(
                    out,
                    sf,
                    [0.0, 0.34, 0.0],
                    [tw * 0.76, 0.08, 0.08],
                    rail,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
                push_box_local(
                    out,
                    sf,
                    [-tw * 0.34, 0.20, 0.0],
                    [0.10, 0.30, 0.10],
                    pier_stone,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
                push_box_local(
                    out,
                    sf,
                    [tw * 0.34, 0.20, 0.0],
                    [0.10, 0.30, 0.10],
                    pier_stone,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
            }
        }
        // Subtle warm bridge lantern cap on corner post (every tile if isolated,
        // or alternate tiles on long bridges for a sleek lit-bridge look).
        if !any_conn || (tile.u + tile.v).is_multiple_of(2) {
            push_box_local(
                out,
                frame,
                [tw * 0.36, 0.44, tw * 0.36],
                [0.12, 0.12, 0.12],
                [1.0, 0.85, 0.40],
                [1.0, 0.82, 0.35],
                0.9,
            );
        }
    }
}

/// Surface frame at `tile`: translation to the tile surface (+ lift along
/// the normal) times the rotation that puts local +Y on the sphere normal.
/// Everything built on top stands 100% upright and grounded.
fn tile_frame(colony: &Colony, tile: TileCoord, lift: f32, offset: Vec3) -> Mat4 {
    let up = tile_normal(tile);
    let h = colony.world.height(tile);
    let base = crate::voxel::surface_pos_for(tile, h) + up * lift + offset;
    Mat4::from_translation(base)
        * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)))
}

/// Bot surface frame: stands on terrain normally, rides ON TOP of an
/// elevated viaduct deck when crossing a bridged water/valley tile, or
/// inside a mountain tunnel on the bored floor (M17 P2).
fn bot_frame<H: std::hash::BuildHasher>(
    colony: &Colony,
    tile: TileCoord,
    lift: f32,
    offset: Vec3,
    roads: &std::collections::HashSet<TileCoord, H>,
) -> Mat4 {
    let up = tile_normal(tile);
    let base = if let Some(&floor_h) = colony.tunnels.get(&tile) {
        // M17 P2: bot boring through a mountain rides the tunnel floor.
        crate::voxel::surface_pos_for(tile, floor_h) + up * lift + offset
    } else if roads.contains(&tile) && road_is_elevated(colony, tile) {
        // M17 P2: bot rides ON TOP of an elevated viaduct deck.
        road_deck_pos(colony, tile) + up * (lift + 0.14) + offset
    } else {
        crate::voxel::surface_pos_for(tile, colony.world.height(tile)) + up * lift + offset
    };
    Mat4::from_translation(base)
        * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)))
}

/// M22 Pass B: smooth tile-to-tile GLIDING bot frame. A bot that stepped
/// mid-tick (`prev_tile != tile`, `step_t < 0.999`) renders BETWEEN the two
/// tiles: smoothstep interpolation of direction & radial height, a gentle
/// walk bob (`0.06 * sin(pi*t)`), and a tangent frame physically TURNED
/// toward the travel direction. Stationary bots keep the exact legacy
/// `bot_frame` behavior (unit tests unchanged).
fn bot_visual_frame<H: std::hash::BuildHasher>(
    colony: &Colony,
    b: &Bot,
    offset: Vec3,
    roads: &std::collections::HashSet<TileCoord, H>,
) -> Mat4 {
    if b.depth >= 1 {
        let underground_pos = |tile: TileCoord, depth: u8| {
            if depth >= 1 {
                crate::voxel::World::underground_pos(tile, depth)
                    + tile_normal(tile) * 0.45
                    + offset
            } else {
                crate::voxel::surface_pos_for(tile, colony.world.height(tile))
                    + tile_normal(tile) * 0.45
                    + offset
            }
        };
        let cur_pos = underground_pos(b.tile, b.depth);
        let pos = if (b.prev_tile != b.tile || b.prev_depth != b.depth)
            && b.step_t < 0.999
        {
            let t = b.step_t.clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            underground_pos(b.prev_tile, b.prev_depth).lerp(cur_pos, s)
        } else {
            cur_pos
        };
        return Mat4::from_translation(pos)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                tile_normal(b.tile),
            )));
    }
    if b.prev_tile == b.tile || b.step_t >= 0.999 || !colony.is_tile_discovered(b.prev_tile) {
        return bot_frame(colony, b.tile, 0.45, offset, roads);
    }
    let t = b.step_t.clamp(0.0, 1.0);
    let s = t * t * (3.0 - 2.0 * t); // smoothstep
    // Walk/deck surface radius of a tile (tunnel floor, elevated viaduct
    // deck, or plain terrain) — the same heights the legacy frames use.
    let walk_r = |tile: TileCoord| -> f32 {
        if let Some(&floor_h) = colony.tunnels.get(&tile) {
            crate::voxel::PLANET_R + floor_h as f32 * crate::voxel::LAYER_H
        } else if roads.contains(&tile) && road_is_elevated(colony, tile) {
            road_deck_pos(colony, tile).length()
        } else {
            crate::voxel::PLANET_R + colony.world.height(tile) as f32 * crate::voxel::LAYER_H
        }
    };
    let p0 = b.prev_tile.normal() * walk_r(b.prev_tile);
    let p1 = b.tile.normal() * walk_r(b.tile);
    // Interpolated direction + radial height with a gentle walk bob.
    let n = p0.lerp(p1, s).normalize();
    let r = p0.length() + (p1.length() - p0.length()) * s + 0.06 * (t * std::f32::consts::PI).sin();
    // Tangent frame: up = n, fwd = travel direction projected perpendicular
    // to n (the bot physically turns toward travel), right = fwd x up.
    let travel = p1 - p0;
    let travel_perp = travel - n * travel.dot(n);
    let fwd = if travel_perp.length_squared() > 1e-12 {
        travel_perp.normalize()
    } else {
        n.cross(Vec3::Z).normalize_or(Vec3::X)
    };
    let right = fwd.cross(n).normalize();
    let basis = Mat3::from_cols(right, n, fwd);
    Mat4::from_translation(n * r - offset) * Mat4::from_mat3(basis)
}

/// M17 P2: sloped stone-pavement ramp. Finds the HIGHER cardinal
/// neighbour (terrain_h + 1), tilts a wedge slab from the tile surface up
/// to the high side with `span_frame`, adds raised side curbs + glowing
/// amber-cyan chevron guide strips so Ramps read instantly vs flat Roads.
fn push_ramp(out: &mut Vec<EInst>, colony: &Colony, tile: TileCoord, offset: Vec3) {
    use crate::voxel::step_tile;
    let up = tile_normal(tile);
    let terrain_h = colony.world.height(tile);
    let lo_pos = crate::voxel::surface_pos_for(tile, terrain_h);
    // Cardinal scan: the higher side (terrain_h + 1) gives the slope run.
    let dirs: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let mut hi_tile = None;
    for &(du, dv) in &dirs {
        let nb = step_tile(tile, du, dv);
        if !colony.is_tile_discovered(nb) {
            continue;
        }
        if colony.world.height(nb) == terrain_h + 1 && hi_tile.is_none() {
            hi_tile = Some(nb);
        }
    }
    // Fallback: first known neighbour (keeps the wedge valid on flat ground).
    let hi_tile = hi_tile.unwrap_or_else(|| {
        dirs.iter()
            .map(|&(du, dv)| step_tile(tile, du, dv))
            .find(|nb| colony.is_tile_discovered(*nb))
            .unwrap_or(tile)
    });
    let hi_pos = crate::voxel::surface_pos_for(hi_tile, colony.world.height(hi_tile));
    let diff = hi_pos - lo_pos;
    let len = diff.length().max(0.05);
    // Tile width estimate (same as roads).
    let nb_ref = step_tile(tile, 1, 0);
    let tw = ((nb_ref.normal() - up).length()
        * (crate::voxel::PLANET_R + crate::voxel::SEA_LEVEL as f32 * crate::voxel::LAYER_H))
        .clamp(1.25, 2.15);
    // Crisp stone-pavement wedge slab rising toward the high side.
    let wedge = span_frame(lo_pos + diff * 0.35, diff, up, offset);
    push_box_local(
        out,
        wedge,
        [0.0, 0.06, 0.0],
        [tw * 0.72, 0.13, len * 0.85],
        [0.46, 0.48, 0.52],
        [0.0, 0.0, 0.0],
        0.0,
    );
    // Raised side curbs along the slope.
    for sx in [-tw * 0.38, tw * 0.38] {
        push_box_local(
            out,
            wedge,
            [sx, 0.16, 0.0],
            [0.08, 0.10, len * 0.85],
            [0.56, 0.58, 0.62],
            [0.0, 0.0, 0.0],
            0.0,
        );
    }
    // Glowing amber-cyan chevron guide strips (two chevrons up the slope).
    for i in 0..2 {
        let z = -len * 0.4 + len * (0.3 + i as f32 * 0.35);
        push_box_local(
            out,
            wedge,
            [0.0, 0.14, z],
            [tw * 0.30, 0.035, 0.09],
            [0.40, 0.85, 0.75],
            [1.0, 0.65, 0.20],
            0.75,
        );
        push_box_local(
            out,
            wedge,
            [tw * 0.16, 0.14, z + 0.13],
            [tw * 0.14, 0.035, 0.09],
            [0.40, 0.85, 0.75],
            [0.25, 0.92, 0.65],
            0.75,
        );
        push_box_local(
            out,
            wedge,
            [-tw * 0.16, 0.14, z + 0.13],
            [tw * 0.14, 0.035, 0.09],
            [0.40, 0.85, 0.75],
            [0.25, 0.92, 0.65],
            0.75,
        );
    }
    // Landing pad on the high side so the ramp meets the step cleanly.
    let hi_frame = Mat4::from_translation(hi_pos + offset)
        * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
            Vec3::Y,
            tile_normal(hi_tile),
        )));
    push_box_local(
        out,
        hi_frame,
        [0.0, 0.04, 0.0],
        [tw * 0.74, 0.10, tw * 0.74],
        [0.52, 0.54, 0.58],
        [0.0, 0.0, 0.0],
        0.0,
    );
}

/// M17 P2: mountain tunnel portals. Each open cliff entrance gets an archway
/// flush with the boundary between the tunnel and its walkable neighbour.
/// The carved bore stays completely open behind twin stone pillars and a
/// timber lintel; warm lanterns mark both the portal and tunnel interior.
fn push_tunnels(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    use crate::voxel::step_tile;
    let dirs: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let open_stone = [0.30, 0.32, 0.37];
    let timber = [0.45, 0.32, 0.18];
    let lantern = [1.0, 0.72, 0.25];
    for (&tile, &floor_h) in &colony.tunnels {
        if !colony.is_tile_discovered(tile) {
            continue;
        }
        // A warm ceiling strip makes the real carved bore readable from inside.
        let interior =
            Mat4::from_translation(crate::voxel::surface_pos_for(tile, floor_h) + offset)
                * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                    Vec3::Y,
                    tile.normal(),
                )));
        push_box_local(
            out,
            interior,
            [0.0, 0.78, 0.0],
            [0.62, 0.08, 0.16],
            lantern,
            lantern,
            1.0,
        );

        for &(du, dv) in &dirs {
            let nb = step_tile(tile, du, dv);
            if !colony.is_tile_discovered(nb) {
                continue;
            }
            if colony.tunnels.contains_key(&nb) {
                continue; // interior bore: no portal on tunnel-to-tunnel edges
            }
            if colony.walk_elevation(nb) != Some(floor_h) {
                continue; // not an open cliff entrance/exit
            }
            let tile_pos = crate::voxel::surface_pos_for(tile, floor_h);
            let nb_pos = crate::voxel::surface_pos_for(nb, floor_h);
            let edge_pos = (tile_pos + nb_pos) * 0.5;
            let out_dir = (nb_pos - tile_pos).normalize_or(Vec3::Z);
            // Local +Z points OUT of the tunnel toward the walkable neighbour.
            let portal = span_frame(edge_pos, out_dir, tile.normal(), offset);
            let h = colony.world.height(tile);
            let lintel_y = if h >= floor_h.saturating_add(3) {
                1.45 // two-layer bore
            } else {
                0.98 // one-layer bore / open trench
            };
            let pillar_h = lintel_y + 0.10;
            // Twin heavy stone arch pillars frame (never fill) the passage.
            for sx in [-0.44, 0.44] {
                push_box_local(
                    out,
                    portal,
                    [sx, pillar_h * 0.5, 0.04],
                    [0.18, pillar_h, 0.26],
                    open_stone,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
            }
            push_box_local(
                out,
                portal,
                [0.0, lintel_y, 0.04],
                [1.10, 0.13, 0.30],
                timber,
                [0.0, 0.0, 0.0],
                0.0,
            );
            // Warm amber keystone lantern, mounted above and facing outward.
            push_box_local(
                out,
                portal,
                [0.0, lintel_y + 0.16, 0.20],
                [0.16, 0.16, 0.16],
                lantern,
                lantern,
                1.2,
            );
        }
    }
}

/// Model-backed tunnel portals. The carved-bore ceiling lantern stays on the
/// procedural cube pass; only the outer arch role moves to `TunnelArch`.
fn push_tunnels_models<F>(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3, mut push_model: F)
where
    F: FnMut(super::models::ModelId, Mat4),
{
    use super::models::ModelId;
    use crate::voxel::step_tile;
    let dirs: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let lantern = [1.0, 0.72, 0.25];
    for (&tile, &floor_h) in &colony.tunnels {
        if !colony.is_tile_discovered(tile) {
            continue;
        }
        let interior =
            Mat4::from_translation(crate::voxel::surface_pos_for(tile, floor_h) + offset)
                * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                    Vec3::Y,
                    tile.normal(),
                )));
        push_box_local(
            out,
            interior,
            [0.0, 0.78, 0.0],
            [0.62, 0.08, 0.16],
            lantern,
            lantern,
            1.0,
        );

        for &(du, dv) in &dirs {
            let nb = step_tile(tile, du, dv);
            if !colony.is_tile_discovered(nb) {
                continue;
            }
            if colony.tunnels.contains_key(&nb) || colony.walk_elevation(nb) != Some(floor_h) {
                continue;
            }
            let tile_pos = crate::voxel::surface_pos_for(tile, floor_h);
            let nb_pos = crate::voxel::surface_pos_for(nb, floor_h);
            let edge_pos = (tile_pos + nb_pos) * 0.5;
            let out_dir = (nb_pos - tile_pos).normalize_or(Vec3::Z);
            // Local +Z faces the walkable neighbour; the asset is flush with
            // the cliff boundary and upright on the tunnel floor normal.
            let portal = span_frame(edge_pos, out_dir, tile.normal(), offset);
            push_model(ModelId::TunnelArch, portal);
        }
    }
}

/// M17 P2: blueprint construction ghosts. Crisp glowing corner-frame per
/// queued blueprint, colour-coded by kind, pulsing with `tick`, plus a
/// progress pillar filling inside the frame (bp.progress / work_required)
/// so players literally watch bots construct each tile.
/// M20: PAID building construction sites (`BlueprintKind::Build`) render
/// 4 slender glowing gold/amber corner scaffolding posts + a central
/// RISING progress block (height 0.15..0.95 scaling with progress)
/// tinted in the target building's signature color.
fn push_blueprints(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3, tick: u64) {
    let pulse = if tick.is_multiple_of(2) { 1.0 } else { 0.6 };
    let e = 0.5;
    let th = 0.05;
    for bp in &colony.blueprints {
        if !colony.is_tile_discovered(bp.tile) {
            continue;
        }
        let (col, em): ([f32; 3], [f32; 3]) = match bp.kind {
            BlueprintKind::Cut { .. } => ([1.0, 0.55, 0.15], [1.0, 0.55, 0.15]),
            BlueprintKind::Fill { .. } => ([0.85, 0.72, 0.35], [0.85, 0.72, 0.35]),
            BlueprintKind::Road { .. } => ([0.30, 0.78, 1.0], [0.30, 0.78, 1.0]),
            BlueprintKind::Ramp => ([0.25, 0.92, 0.65], [0.25, 0.92, 0.65]),
            BlueprintKind::Tunnel { .. } => ([0.78, 0.45, 1.0], [0.78, 0.45, 1.0]),
            BlueprintKind::Build { .. } => ([1.0, 0.72, 0.15], [1.0, 0.72, 0.15]),
            // M21: starship stage builds glow the gantry orange-red.
            BlueprintKind::RocketStage { .. } => ([0.92, 0.36, 0.16], [0.92, 0.36, 0.16]),
        };
        // M20: building construction site — scaffolding + rising block.
        if let BlueprintKind::Build { kind } = bp.kind {
            let target_h = colony.world.height(bp.tile);
            let base = crate::voxel::surface_pos_for(bp.tile, target_h) + offset;
            let frame = Mat4::from_translation(base)
                * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                    Vec3::Y,
                    tile_normal(bp.tile),
                )));
            // 4 slender glowing gold/amber corner scaffolding posts.
            let se = 0.42;
            for sx in [-se, se] {
                for sz in [-se, se] {
                    push_box_local(
                        out,
                        frame,
                        [sx, 0.5, sz],
                        [0.06, 1.0, 0.06],
                        col,
                        em,
                        0.9 * pulse,
                    );
                }
            }
            // Central rising progress block: height 0.15..0.95 scales with
            // (progress / work_required), tinted in the building's signature
            // color — you literally watch the building rise out of the ground.
            let frac = (bp.progress / bp.kind.work_required()).clamp(0.0, 1.0);
            let h = 0.15 + 0.80 * frac;
            let sig = kind.signature_color();
            push_box_local(
                out,
                frame,
                [0.0, h * 0.5, 0.0],
                [0.5, h, 0.5],
                sig,
                sig,
                0.35 + 0.65 * frac,
            );
            continue;
        }
        // Ghost frame at the blueprint's target elevation.
        let target_h = match bp.kind {
            BlueprintKind::Cut { target_h } | BlueprintKind::Fill { target_h } => target_h,
            BlueprintKind::Road { deck_h } => deck_h,
            BlueprintKind::Tunnel { floor_h } => floor_h,
            BlueprintKind::Ramp => colony.world.height(bp.tile),
            BlueprintKind::Build { .. } => colony.world.height(bp.tile),
            // M21: starship stages rise on the completed Launchpad tile.
            BlueprintKind::RocketStage { .. } => colony.world.height(bp.tile),
        };
        let base = crate::voxel::surface_pos_for(bp.tile, target_h) + offset;
        let frame = Mat4::from_translation(base)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                tile_normal(bp.tile),
            )));
        // 4 corner posts + 4 top rails (12 instances per ghost).
        for sx in [-e, e] {
            for sz in [-e, e] {
                push_box_local(
                    out,
                    frame,
                    [sx, 0.45, sz],
                    [th, 0.95, th],
                    col,
                    em,
                    0.8 * pulse,
                );
            }
        }
        for a in [-e, e] {
            push_box_local(
                out,
                frame,
                [0.0, 0.92, a],
                [2.0 * e, th, th],
                col,
                em,
                0.8 * pulse,
            );
            push_box_local(
                out,
                frame,
                [a, 0.92, 0.0],
                [th, th, 2.0 * e],
                col,
                em,
                0.8 * pulse,
            );
        }
        // Progress pillar: fills up as bots accumulate work.
        let frac = (bp.progress / bp.kind.work_required()).clamp(0.0, 1.0);
        if frac > 0.0 {
            push_box_local(
                out,
                frame,
                [0.0, 0.05 + 0.8 * frac, 0.0],
                [0.16, 0.9 * frac.max(0.02), 0.16],
                col,
                em,
                1.1 * pulse,
            );
        }
        // M21 Pass B: a queued starship stage physically RISES out of the
        // gantry while bots hammer it (stage geometry scaled by progress).
        if let BlueprintKind::RocketStage { stage } = bp.kind {
            rocket_stage_geometry(out, frame, stage, frac, pulse);
        }
    }
}

/// One scaled box instance in the tile frame (local coords: +Y = up).
fn push_box_local(
    out: &mut Vec<EInst>,
    frame: Mat4,
    local: [f32; 3],
    scale: [f32; 3],
    base: [f32; 3],
    em: [f32; 3],
    ems: f32,
) {
    out.push(EInst {
        model: frame
            * Mat4::from_translation(Vec3::from(local))
            * Mat4::from_scale(Vec3::from(scale)),
        color: [base[0], base[1], base[2], 1.0],
        emissive: [em[0] * ems, em[1] * ems, em[2] * ems, 0.0],
    });
}

/// Fully illuminated underground geometry, unaffected by surface cutaway and fog.
fn push_box_interior(
    out: &mut Vec<EInst>,
    frame: Mat4,
    pos: [f32; 3],
    scale: [f32; 3],
    col: [f32; 3],
    em: [f32; 3],
    ems: f32,
) {
    let m = frame
        * Mat4::from_translation(Vec3::from(pos))
        * Mat4::from_scale(Vec3::from(scale));
    out.push(EInst {
        model: m,
        color: [col[0], col[1], col[2], 1.0],
        emissive: [em[0] * ems, em[1] * ems, em[2] * ems, 1.0],
    });
}

/// Thick stepped geological strata lining the active cutaway rim.
pub fn push_cutaway_strata_cross_section(
    out: &mut Vec<EInst>,
    colony: &Colony,
    slice_dir: Vec3,
    offset: Vec3,
) {
    if !colony.world.cutaway_mode.is_active() {
        return;
    }
    let axis = slice_dir.normalize_or(Vec3::Y);
    let ref_v = if axis.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let t1 = axis.cross(ref_v).normalize();
    let t2 = axis.cross(t1).normalize();
    let (cut_cos, seg_count) = match colony.world.cutaway_mode {
        crate::voxel::CutawayMode::Crust => (0.985_f32, 28usize),
        crate::voxel::CutawayMode::Mantle => (0.948_f32, 42usize),
        crate::voxel::CutawayMode::CoreXRay => (0.32_f32, 56usize),
        crate::voxel::CutawayMode::Off => return,
    };
    let base_theta = cut_cos.acos();
    let max_depth = colony
        .world
        .cutaway_mode
        .max_visible_depth()
        .clamp(1, crate::voxel::MAX_UNDERGROUND_DEPTH);
    for depth in 1..=max_depth {
        let outer_r = if depth == 1 {
            crate::voxel::PLANET_R
                + (crate::voxel::SEA_LEVEL as f32 - 0.15) * crate::voxel::LAYER_H
        } else {
            crate::voxel::PLANET_R
                - (depth - 1) as f32 * crate::voxel::LAYER_H * 2.0
        };
        let inner_r =
            crate::voxel::PLANET_R - depth as f32 * crate::voxel::LAYER_H * 2.0;
        let mid_r = 0.5 * (outer_r + inner_r);
        let radial_h = (outer_r - inner_r).max(1.2) * 1.12;
        let theta = base_theta.max(0.06);
        let ring_r = mid_r * theta.sin();
        let arc_w = (std::f32::consts::TAU * ring_r / seg_count as f32).max(1.1) * 1.16;
        let wall_thick = if matches!(
            colony.world.cutaway_mode,
            crate::voxel::CutawayMode::CoreXRay
        ) {
            2.15
        } else {
            2.45
        };
        let (col, em, ems) = match depth {
            1 => {
                let col = match colony.world.theme {
                    crate::voxel::PlanetTheme::FrozenAlpine => [0.34, 0.40, 0.48],
                    crate::voxel::PlanetTheme::VolcanicIron => [0.20, 0.16, 0.15],
                    crate::voxel::PlanetTheme::AetherDesert => [0.50, 0.36, 0.22],
                    _ => [0.36, 0.28, 0.20],
                };
                (col, [0.0; 3], 0.0)
            }
            2 => ([0.34, 0.36, 0.41], [0.38, 0.20, 0.08], 0.04),
            3 => ([0.23, 0.25, 0.31], [0.22, 0.40, 0.56], 0.06),
            4 => ([0.15, 0.14, 0.22], [0.20, 0.38, 0.62], 0.10),
            5 => ([0.20, 0.11, 0.10], [0.75, 0.26, 0.06], 0.22),
            _ => ([0.28, 0.12, 0.08], [0.95, 0.42, 0.10], 0.45),
        };
        for seg in 0..seg_count {
            let phi = (seg as f32 + 0.5) * std::f32::consts::TAU / seg_count as f32;
            let radial_dir = (t1 * phi.cos() + t2 * phi.sin()).normalize();
            let dir = (axis * theta.cos() + radial_dir * theta.sin()).normalize();
            let h = colony
                .seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add((depth as u64) * 131 + (seg as u64) * 997);
            let jitter = 0.85 + (h & 0xffff) as f32 / 65535.0 * 0.30;
            let col = [
                col[0] * jitter,
                col[1] * jitter,
                col[2] * jitter,
            ];
            let em = [em[0] * jitter, em[1] * jitter, em[2] * jitter];
            let mut block_ems = ems;
            let vein_em = if depth >= 2 && h.is_multiple_of(8) {
                let vein = match depth {
                    2 => [0.90, 0.48, 0.14],
                    3 => [0.30, 0.68, 0.98],
                    4 => [0.58, 0.86, 1.0],
                    _ if h & 1 == 0 => [0.50, 0.95, 0.22],
                    _ => [0.16, 0.82, 1.0],
                };
                block_ems = 0.42 + ((h >> 8) & 0xff) as f32 / 255.0 * 0.38;
                Some(vein)
            } else {
                None
            };
            let tang = axis.cross(radial_dir).normalize();
            let up = dir;
            let right = tang;
            let fwd = right.cross(up).normalize();
            let rot = Mat4::from_mat3(Mat3::from_cols(right, up, fwd));
            let radial_nudge = (jitter - 1.0) * 0.55;
            let pos = dir * mid_r + radial_dir * radial_nudge + offset;
            push_box_interior(
                out,
                Mat4::from_translation(pos) * rot,
                [0.0; 3],
                [arc_w, radial_h, wall_thick],
                col,
                vein_em.unwrap_or(em),
                block_ems,
            );
        }
    }
}

/// Underground cutaway entities: shafts, chambers, dig markers, and core aura.
pub fn push_underground_cutaway(
    out: &mut Vec<EInst>,
    colony: &Colony,
    offset: Vec3,
    time: f32,
) {
    if !colony.world.cutaway_mode.is_active() {
        return;
    }
    let max_depth = colony.world.cutaway_mode.max_visible_depth();
    let mut shafts: Vec<TileCoord> = colony.mine_shaft_tiles().into_iter().collect();
    shafts.sort_by_key(|tile| tile.index());

    // Vertical elevator columns, collars, landing rings, and animated cars.
    for shaft_tile in &shafts {
        if !colony.is_tile_discovered(*shaft_tile) {
            continue;
        }
        let up = tile_normal(*shaft_tile);
        let top = crate::voxel::surface_pos_for(*shaft_tile, colony.world.height(*shaft_tile))
            + offset;
        let bottom =
            crate::voxel::World::underground_pos(*shaft_tile, max_depth) + offset;
        let rotation = Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
            Vec3::Y, up,
        )));
        push_box_interior(
            out,
            Mat4::from_translation((top + bottom) * 0.5) * rotation,
            [0.0; 3],
            [0.42, (top - bottom).length(), 0.42],
            [0.38, 0.42, 0.48],
            [0.45, 0.30, 0.10],
            0.25,
        );
        push_box_interior(
            out,
            Mat4::from_translation(top) * rotation,
            [0.0; 3],
            [1.25, 0.22, 1.25],
            [0.85, 0.62, 0.20],
            [1.0, 0.72, 0.20],
            0.6,
        );
        for depth in 1..=max_depth {
            let landing = crate::voxel::World::underground_pos(*shaft_tile, depth) + offset;
            push_box_interior(
                out,
                Mat4::from_translation(landing) * rotation,
                [0.0; 3],
                [1.10, 0.16, 1.10],
                [0.50, 0.54, 0.60],
                [0.95, 0.68, 0.22],
                0.35,
            );
        }
        let t_car = 0.5 + 0.5 * (time * 1.4).sin();
        let car_pos = bottom.lerp(top, t_car);
        push_box_interior(
            out,
            Mat4::from_translation(car_pos) * rotation,
            [0.0; 3],
            [0.66, 0.55, 0.66],
            [1.0, 0.82, 0.28],
            [1.0, 0.76, 0.22],
            1.6,
        );
    }

    // Sort sparse HashMap entries so chamber output is deterministic.
    let mut chambers: Vec<(TileCoord, u8, bool)> = colony
        .world
        .underground
        .overrides
        .iter()
        .filter_map(|(&(tile, depth), &cell)| {
            if !(1..=max_depth).contains(&depth) || !colony.is_tile_discovered(tile) {
                return None;
            }
            let crate::voxel::UndergroundCell::Excavated { lantern } = cell else {
                return None;
            };
            Some((tile, depth, lantern))
        })
        .collect();
    chambers.sort_by_key(|(tile, depth, _)| (*depth, tile.index()));

    for (tile, depth, lantern) in chambers {
        let up = tile_normal(tile);
        let center = crate::voxel::World::underground_pos(tile, depth) + offset;
        let frame = Mat4::from_translation(center)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)));
        push_box_interior(
            out,
            frame,
            [0.0, -0.42, 0.0],
            [1.38, 0.16, 1.38],
            [0.34, 0.37, 0.43],
            [0.10, 0.12, 0.16],
            0.25,
        );
        push_box_interior(
            out,
            frame,
            [0.0, 0.44, 0.0],
            [1.20, 0.10, 0.16],
            [0.55, 0.38, 0.20],
            [0.0; 3],
            0.0,
        );

        for (du, dv) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let nb = crate::voxel::step_tile(tile, du, dv);
            if !colony.world.is_underground_excavated(nb, depth) && !shafts.contains(&nb) {
                let wall_block = colony.world.underground_block(nb, depth);
                let nb_pos = crate::voxel::World::underground_pos(nb, depth) + offset;
                let wall_pos = center.lerp(nb_pos, 0.48);
                let wall_dir = (nb_pos - center).normalize_or(Vec3::X);
                let wall_frame = span_frame(wall_pos, wall_dir, up, Vec3::ZERO);
                let wc = wall_block.color();
                let w_ems = wall_block.emissive().max(
                    if wall_block.deep_mineral().is_some() || wall_block.yields().is_some() {
                        0.45
                    } else {
                        0.08
                    },
                );
                push_box_interior(
                    out,
                    wall_frame,
                    [0.0; 3],
                    [1.28, 0.92, 0.22],
                    wc,
                    wc,
                    w_ems,
                );
            }
        }

        if lantern {
            let flicker = 0.85 + 0.15 * (time * 4.5 + tile.index() as f32 * 0.13).sin();
            push_box_interior(
                out,
                frame,
                [0.0, 0.24, 0.0],
                [0.28, 0.34, 0.28],
                [1.0, 0.86, 0.36],
                [1.0, 0.72, 0.20],
                2.1 * flicker,
            );
        }
        match colony.world.natural_cavern_at(tile, depth) {
            Some(crate::voxel::NaturalCavern::CrystalGrotto) => {
                for (local, color) in [
                    ([-0.28, 0.02, 0.22], [0.25, 0.85, 1.0]),
                    ([0.30, 0.08, -0.20], [0.68, 0.38, 1.0]),
                ] {
                    push_box_interior(
                        out,
                        frame,
                        local,
                        [0.18, 0.68, 0.18],
                        color,
                        color,
                        2.2,
                    );
                }
            }
            Some(crate::voxel::NaturalCavern::MagmaPocket) => {
                let color = [1.0, 0.38, 0.08];
                push_box_interior(
                    out,
                    frame,
                    [0.0, -0.30, 0.0],
                    [0.76, 0.08, 0.76],
                    [1.0, 0.68, 0.16],
                    color,
                    2.6,
                );
            }
            _ => {}
        }
    }

    for order in &colony.dig_orders {
        if !(1..=max_depth).contains(&order.depth)
            || !colony.is_tile_discovered(order.tile)
        {
            continue;
        }
        let center = crate::voxel::World::underground_pos(order.tile, order.depth) + offset;
        let frame = Mat4::from_translation(center)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                tile_normal(order.tile),
            )));
        push_box_interior(
            out,
            frame,
            [0.0; 3],
            [0.85, 0.24, 0.85],
            [0.25, 0.90, 1.0],
            [0.25, 0.90, 1.0],
            1.2 * (1.0 + 0.2 * (time * 5.0).sin()),
        );
    }

    if matches!(
        colony.world.cutaway_mode,
        crate::voxel::CutawayMode::Mantle | crate::voxel::CutawayMode::CoreXRay
    ) {
        let radius = crate::voxel::PLANET_R * 0.43;
        for ring_index in 0..2 {
            let spin = if ring_index == 0 {
                time * 0.35
            } else {
                -time * 0.27
            };
            let rotation = Mat3::from_rotation_x(0.45 + ring_index as f32 * 0.9)
                * Mat3::from_rotation_z(spin);
            let normal = rotation * Vec3::Z;
            for segment in 0..16 {
                let angle = segment as f32 * std::f32::consts::TAU / 16.0;
                let next_angle = (segment + 1) as f32 * std::f32::consts::TAU / 16.0;
                let a = rotation
                    * Vec3::new(radius * angle.cos(), radius * angle.sin(), 0.0);
                let b = rotation
                    * Vec3::new(
                        radius * next_angle.cos(),
                        radius * next_angle.sin(),
                        0.0,
                    );
                let color = if segment % 2 == 0 {
                    [1.0, 0.68, 0.18]
                } else {
                    [0.22, 0.92, 1.0]
                };
                push_box_interior(
                    out,
                    span_frame((a + b) * 0.5 + offset, b - a, normal, Vec3::ZERO),
                    [0.0; 3],
                    [0.65, 0.42, (b - a).length() * 0.90],
                    color,
                    color,
                    1.6,
                );
            }
        }
    }

    for (ct_idx, ct) in colony.core_tunnels.iter().enumerate() {
        let p_a = crate::voxel::World::underground_pos(
            ct.shaft_a,
            crate::voxel::MAX_UNDERGROUND_DEPTH,
        ) + offset;
        let p_b = crate::voxel::World::underground_pos(
            ct.shaft_b,
            crate::voxel::MAX_UNDERGROUND_DEPTH,
        ) + offset;
        let delta = p_b - p_a;
        let len = delta.length();
        if len < 0.5 {
            continue;
        }
        let dir = delta / len;
        let up_hint = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };

        if ct.complete {
            push_box_interior(
                out,
                span_frame((p_a + p_b) * 0.5, delta, up_hint, Vec3::ZERO),
                [0.0; 3],
                [1.15, 1.15, len],
                [0.16, 0.92, 1.0],
                [0.18, 0.95, 1.0],
                1.45,
            );
            push_box_interior(
                out,
                span_frame((p_a + p_b) * 0.5, delta, up_hint, Vec3::ZERO),
                [0.0; 3],
                [0.48, 0.48, len],
                [0.85, 0.98, 1.0],
                [0.80, 0.98, 1.0],
                2.0,
            );
            let ring_count = (len / 7.5).round().clamp(4.0, 18.0) as usize;
            for k in 1..ring_count {
                let ring_pos = p_a.lerp(p_b, k as f32 / ring_count as f32);
                let color = if k % 2 == 0 {
                    [0.22, 0.95, 1.0]
                } else {
                    [1.0, 0.78, 0.22]
                };
                push_box_interior(
                    out,
                    span_frame(ring_pos, delta, up_hint, Vec3::ZERO),
                    [0.0; 3],
                    [2.20, 2.20, 0.55],
                    color,
                    color,
                    1.6,
                );
            }
            for k in 0..4usize {
                let s = (time * 0.45 + k as f32 * 0.25 + ct_idx as f32 * 0.17)
                    .rem_euclid(1.0);
                push_box_interior(
                    out,
                    span_frame(p_a.lerp(p_b, s), delta, up_hint, Vec3::ZERO),
                    [0.0; 3],
                    [1.45, 1.45, 4.8],
                    [1.0, 0.92, 0.45],
                    [1.0, 0.92, 0.45],
                    2.6,
                );
            }
        } else {
            let tip = p_a.lerp(p_b, ct.progress.clamp(0.06, 1.0));
            push_box_interior(
                out,
                span_frame((p_a + tip) * 0.5, tip - p_a, up_hint, Vec3::ZERO),
                [0.0; 3],
                [1.05, 1.05, (tip - p_a).length()],
                [1.0, 0.56, 0.14],
                [1.0, 0.52, 0.12],
                1.5,
            );
            push_box_interior(
                out,
                span_frame(tip, delta, up_hint, Vec3::ZERO),
                [0.0; 3],
                [2.1, 2.1, 2.4],
                [1.0, 0.90, 0.38],
                [1.0, 0.85, 0.30],
                2.4 * (0.85 + 0.15 * (time * 8.0).sin()),
            );
            for k in 0..6usize {
                let marker_pos = tip.lerp(p_b, (k as f32 + 0.5) / 6.0);
                push_box_interior(
                    out,
                    span_frame(marker_pos, p_b - tip, up_hint, Vec3::ZERO),
                    [0.0; 3],
                    [0.65, 0.65, 1.8],
                    [0.22, 0.88, 1.0],
                    [0.22, 0.88, 1.0],
                    1.1,
                );
            }
        }
    }
}

/// M43: evolved bots get species-specific anatomy and motion cues in both
/// model-backed and procedural rendering.
fn push_evolved_bot_visuals(out: &mut Vec<EInst>, bot: &Bot, frame: Mat4) {
    if bot.genome.speed >= 1.20 {
        let cyan = [0.18, 0.95, 1.25];
        for side in [-0.34, 0.34] {
            push_box_local(
                out,
                frame,
                [side, 0.36, -0.06],
                [0.22, 0.08, 0.34],
                cyan,
                cyan,
                1.1,
            );
        }
        if !bot.path.is_empty() {
            for (local, scale, glow) in [
                ([0.0, 0.30, -0.48], [0.20, 0.10, 0.28], 1.1),
                ([0.0, 0.28, -0.82], [0.12, 0.06, 0.24], 0.55),
            ] {
                push_box_local(out, frame, local, scale, cyan, cyan, glow);
            }
        }
    }
    if bot.genome.mining_power >= 1.20 {
        let amber = [1.35, 0.72, 0.15];
        for side in [-0.28, 0.28] {
            push_box_local(
                out,
                frame,
                [side, 0.44, 0.06],
                [0.24, 0.20, 0.30],
                amber,
                amber,
                0.45,
            );
        }
        push_box_local(
            out,
            frame,
            [0.24, 0.28, 0.44],
            [0.14, 0.14, 0.30],
            [1.35, 0.85, 0.20],
            [1.35, 0.72, 0.15],
            1.6,
        );
    }
    if bot.generation >= 5 {
        let gold = [1.0, 0.78, 0.25];
        push_box_local(
            out,
            frame,
            [0.0, 0.86, 0.0],
            [0.16, 0.07, 0.16],
            gold,
            gold,
            1.1,
        );
    }
}

/// M43: discovered neighboring buildings drive visible colony/city growth.
fn push_city_tier_visuals(
    out: &mut Vec<EInst>,
    colony: &Colony,
    tile: TileCoord,
    offset: Vec3,
    time: f32,
) {
    let local_buildings = colony
        .buildings
        .iter()
        .filter(|building| {
            colony.is_tile_discovered(building.tile) && building.tile.face_dist(tile) <= 10
        })
        .count();
    if local_buildings < 6 {
        return;
    }

    let frame = tile_frame(colony, tile, 0.0, offset);
    let warm = [1.0, 0.68, 0.22];
    for x in [-1.15, 1.15] {
        for z in [-1.15, 1.15] {
            push_box_local(
                out,
                frame,
                [x, 0.45, z],
                [0.10, 0.90, 0.10],
                [0.30, 0.24, 0.16],
                warm,
                0.35,
            );
            push_box_local(
                out,
                frame,
                [x, 0.94, z],
                [0.16, 0.14, 0.16],
                warm,
                warm,
                1.4,
            );
        }
    }

    if local_buildings < 12 {
        return;
    }
    let crystal = [0.18, 0.85, 1.0];
    let gold = [1.0, 0.82, 0.25];
    push_box_local(
        out,
        frame,
        [0.0, 3.8, 0.0],
        [0.24, 2.2, 0.24],
        crystal,
        crystal,
        1.0,
    );
    push_box_local(
        out,
        frame,
        [0.0, 5.1, 0.0],
        [0.34, 0.34, 0.34],
        [0.45, 0.95, 1.0],
        gold,
        1.8,
    );
    for segment in 0..6u32 {
        let angle = -time * 1.3 + segment as f32 * std::f32::consts::TAU / 6.0;
        let segment_frame = frame
            * Mat4::from_translation(Vec3::new(0.72 * angle.cos(), 3.6, 0.72 * angle.sin()))
            * Mat4::from_rotation_y(-angle);
        push_box_local(
            out,
            segment_frame,
            [0.0; 3],
            [0.07, 0.06, 0.52],
            gold,
            gold,
            1.3,
        );
    }
}

/// M19 Pass B: live energy-transfer beams. For each arc in
/// `colony.energy_arcs` (source, target, is_charger): surface anchor points
/// lifted +0.9 / +0.8 along the tile normals, joined by a thin glowing
/// 4-SEGMENT ARCHED tether (segments lifted outward along the midpoint
/// normal, sin-arch peaking at mid-span) so it curves cleanly over the
/// sphere and reads from both surface and orbit zoom. Charger recharges
/// glow electric cyan-blue; teammate energy shares glow warm emerald-gold.
fn push_energy_arcs(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    const SEGMENTS: usize = 4;
    const THICKNESS: f32 = 0.10;
    for &(from_tile, to_tile, is_charger) in &colony.energy_arcs {
        if !colony.is_tile_discovered(from_tile) || !colony.is_tile_discovered(to_tile) {
            continue;
        }
        let n0 = tile_normal(from_tile);
        let n1 = tile_normal(to_tile);
        let p0 =
            crate::voxel::surface_pos_for(from_tile, colony.world.height(from_tile)) + n0 * 0.9;
        let p1 = crate::voxel::surface_pos_for(to_tile, colony.world.height(to_tile)) + n1 * 0.8;
        let col = if is_charger {
            [0.25, 0.85, 1.0]
        } else {
            [0.35, 1.0, 0.62]
        };
        // Sin-arch lift peaks at mid-span along the outward radial direction.
        let span = (p1 - p0).length();
        let arch = 0.30 + span * 0.14;
        let mut prev = p0;
        for s in 1..=SEGMENTS {
            let t = s as f32 / SEGMENTS as f32;
            let base = p0.lerp(p1, t);
            let outward = base.normalize_or(Vec3::Y);
            let p = base + outward * (arch * (std::f32::consts::PI * t).sin());
            let diff = p - prev;
            let seg_len = diff.length();
            if seg_len > 0.02 {
                // Thin glowing rod segment: local +Z along the segment,
                // cross-section orthogonalized against the outward normal.
                let sf = span_frame((prev + p) * 0.5, diff, outward, offset);
                push_box_local(
                    out,
                    sf,
                    [0.0, 0.0, 0.0],
                    [THICKNESS, THICKNESS, seg_len * 1.08],
                    col,
                    col,
                    1.8,
                );
            }
            prev = p;
        }
        // Bright emitter nodes at both ends (readable at any zoom level).
        for end in [p0, p1] {
            push_box_local(
                out,
                Mat4::from_translation(end + offset),
                [0.0, 0.0, 0.0],
                [0.16, 0.16, 0.16],
                col,
                col,
                1.8,
            );
        }
    }
}

/// M19 Pass B: the Rally / Expand banner spire on `colony.rally_tile` —
/// slender metallic pole (~2.4 tall) + bright magenta pennant + gold trim
/// band + pulsing glowing gold base ring (emissive ~1.6), so the player
/// immediately sees the expansion target on the 3D globe.
fn push_rally_beacon(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    let Some(rally) = colony.rally_tile else {
        return;
    };
    if !colony.is_tile_discovered(rally) {
        return;
    }
    let frame = tile_frame(colony, rally, 0.0, offset);
    let pulse = 0.75 + 0.45 * (colony.tick_count as f32 * 0.5).sin();
    let gold = [1.0, 0.82, 0.25];
    // Pulsing glowing gold base ring.
    push_box_local(
        out,
        frame,
        [0.0, 0.03, 0.0],
        [1.15, 0.06, 1.15],
        gold,
        gold,
        1.6 * pulse,
    );
    // Slender metallic pole.
    push_box_local(
        out,
        frame,
        [0.0, 1.2, 0.0],
        [0.07, 2.4, 0.07],
        [0.62, 0.65, 0.70],
        [0.0, 0.0, 0.0],
        0.0,
    );
    // Bright magenta pennant + gold trim band.
    push_box_local(
        out,
        frame,
        [0.34, 2.18, 0.0],
        [0.62, 0.32, 0.03],
        [1.0, 0.30, 0.85],
        [1.0, 0.35, 0.9],
        0.9,
    );
    push_box_local(
        out,
        frame,
        [0.30, 1.96, 0.0],
        [0.52, 0.14, 0.03],
        gold,
        gold,
        0.7,
    );
    // Glowing magenta tip cap.
    push_box_local(
        out,
        frame,
        [0.0, 2.48, 0.0],
        [0.13, 0.13, 0.13],
        [1.0, 0.35, 0.9],
        [1.0, 0.35, 0.9],
        1.2,
    );
}

const STEEL: [f32; 3] = [0.5, 0.53, 0.58];
const CYAN: [f32; 3] = [0.25, 0.85, 1.0];

/// Stable per-building phase keeps the living-world pulses desynchronized.
fn building_phase(tile: TileCoord) -> f32 {
    ((tile.u.wrapping_mul(31) ^ tile.v.wrapping_mul(17)) % 628) as f32 / 100.0
}

/// Furnaces breathe warmly; labs and chargers use a softer cyan beacon pulse.
fn building_pulse(kind: Building, time: f32, phase: f32) -> f32 {
    match kind {
        Building::Smelter | Building::AetherRefinery => 0.78 + 0.22 * (time * 3.2 + phase).sin(),
        Building::ChargingStation | Building::ResearchLab => {
            0.82 + 0.18 * (time * 2.4 + phase).sin()
        }
        _ => 1.0,
    }
}

/// M22 Pass B: rising industrial chimney smoke / steam puffs. For each
/// built Smelter, Sawmill, Stonecutter & AetherRefinery (capped at 40
/// buildings so instance counts stay tiny): 3 looping puffs rising from
/// local `[0.2, 1.3..2.9, 0.0]` with gentle wind drift and expanding
/// scale (0.12 -> 0.24), animated by scene `time_secs` + a deterministic
/// per-tile phase. Smelter = warm dark-amber/ash smoke with a subtle ember
/// glow; Sawmill/Stonecutter = soft pale steam; AetherRefinery = glowing
/// violet-cyan energy vapor.
fn push_chimney_smoke(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    let time = super::scene_time(colony);
    let mut emitted = 0usize;
    for p in &colony.buildings {
        if !colony.is_tile_discovered(p.tile) {
            continue;
        }
        if emitted >= 40 {
            break;
        }
        let (smoke, em, ems) = match p.kind {
            Building::Smelter => ([0.52, 0.46, 0.42], [0.95, 0.42, 0.12], 0.25),
            Building::Sawmill | Building::Stonecutter => {
                ([0.86, 0.90, 0.94], [0.86, 0.90, 0.94], 0.10)
            }
            Building::AetherRefinery => ([0.55, 0.35, 0.98], [0.55, 0.35, 0.98], 0.95),
            _ => continue,
        };
        emitted += 1;
        // Deterministic per-tile phase so puffs never sync up.
        let tile_phase =
            ((p.tile.u.wrapping_mul(31) ^ p.tile.v.wrapping_mul(17)) % 100) as f32 / 100.0;
        let frame = tile_frame(colony, p.tile, 0.0, offset);
        for k in 0..3u32 {
            // 3 looping puffs: rise 1.3 -> 2.9, wind drift +X, scale
            // expands 0.12 -> 0.24 (all finite by construction).
            let loop_t = (time * 0.55 + tile_phase + k as f32 / 3.0).rem_euclid(1.0);
            let y = 1.3 + 1.6 * loop_t;
            let drift = 0.30 * loop_t * loop_t;
            let scale = 0.12 + 0.12 * loop_t;
            push_box_local(
                out,
                frame,
                [0.2 + drift, y, 0.0],
                [scale, scale, scale],
                smoke,
                em,
                ems,
            );
        }
    }
}

/// Multi-part building model in the tile frame (local +Y = surface up).
/// Every building gets >= 3 readable parts and a BOLD signature palette
/// (M13: sRGB values, linearized in entity.wgsl).
fn building_visuals(out: &mut Vec<EInst>, frame: Mat4, kind: Building, time: f32, phase: f32) {
    let pulse = building_pulse(kind, time, phase);
    match kind {
        Building::ColonyCore => {
            // Deep navy-steel stepped base + vivid electric cyan spire.
            push_box_local(
                out,
                frame,
                [0.0, 0.2, 0.0],
                [2.4, 0.4, 2.4],
                [0.16, 0.24, 0.36],
                CYAN,
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.55, 0.0],
                [1.6, 0.3, 1.6],
                [0.22, 0.30, 0.44],
                CYAN,
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.9, 0.0],
                [0.32, 2.6, 0.32],
                [0.15, 0.88, 1.0],
                CYAN,
                1.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 3.3, 0.0],
                [0.5, 0.25, 0.5],
                [0.15, 0.88, 1.0],
                CYAN,
                1.2,
            );
        }
        // ---- M15 satellite city hub: bold emerald-teal + dark slate civic
        // foundation, four amber-gold corner pillars and a tall warm
        // golden-amber spire with a glowing beacon crown — unmistakable
        // from orbit across all 6 faces, distinct from the cyan ColonyCore.
        Building::CityHub => {
            // Wide stepped civic foundation: dark slate base + emerald-teal
            // upper terrace.
            push_box_local(
                out,
                frame,
                [0.0, 0.175, 0.0],
                [2.2, 0.35, 2.2],
                [0.16, 0.20, 0.26],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.5, 0.0],
                [1.5, 0.3, 1.5],
                [0.08, 0.52, 0.44],
                [0.0, 0.0, 0.0],
                0.0,
            );
            // Four corner amber-gold civic pillars.
            for sx in [-0.85f32, 0.85] {
                for sz in [-0.85f32, 0.85] {
                    push_box_local(
                        out,
                        frame,
                        [sx, 0.95, sz],
                        [0.18, 0.8, 0.18],
                        [0.85, 0.60, 0.16],
                        [1.0, 0.78, 0.22],
                        0.35,
                    );
                }
            }
            // Tall central warm golden-amber spire...
            push_box_local(
                out,
                frame,
                [0.0, 1.85, 0.0],
                [0.34, 2.4, 0.34],
                [0.95, 0.72, 0.22],
                [1.0, 0.78, 0.22],
                0.5,
            );
            // ...topped by the glowing beacon crown (bright gold x1.2).
            push_box_local(
                out,
                frame,
                [0.0, 3.25, 0.0],
                [0.55, 0.3, 0.55],
                [1.0, 0.78, 0.22],
                [1.0, 0.78, 0.22],
                1.2,
            );
        }
        // ---- Per-resource storage units (bots deposit carried loot) ----
        Building::WoodStorage => {
            // Rich cedar-oak brown logs + warm amber timber frame.
            push_box_local(
                out,
                frame,
                [-0.3, 0.22, 0.0],
                [0.9, 0.4, 0.4],
                [0.52, 0.28, 0.10],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.35, 0.22, 0.25],
                [0.8, 0.4, 0.36],
                [0.62, 0.35, 0.14],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.62, -0.2],
                [0.7, 0.36, 0.36],
                [0.57, 0.31, 0.12],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.95, 0.0],
                [0.16, 0.16, 0.16],
                [0.72, 0.48, 0.16],
                [1.0, 0.75, 0.3],
                0.8,
            );
        }
        Building::StoneStorage => {
            // Cool charcoal-slate stone blocks + steel blue-grey trim.
            push_box_local(
                out,
                frame,
                [-0.35, 0.28, -0.2],
                [0.8, 0.55, 0.8],
                [0.36, 0.40, 0.46],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.4, 0.28, 0.2],
                [0.7, 0.55, 0.7],
                [0.48, 0.52, 0.58],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.78, 0.0],
                [0.6, 0.45, 0.6],
                [0.42, 0.46, 0.52],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.35, 0.0],
                [1.35, 0.06, 1.35],
                [0.44, 0.50, 0.58],
                [0.55, 0.65, 0.78],
                0.5,
            );
        }
        Building::OreStorage => {
            // Deep burnt-rust terracotta crates + dark iron hopper +
            // glowing copper-orange ore pile seam.
            push_box_local(
                out,
                frame,
                [-0.35, 0.26, 0.2],
                [0.8, 0.5, 0.7],
                [0.58, 0.22, 0.12],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.38, 0.26, -0.22],
                [0.72, 0.5, 0.72],
                [0.62, 0.26, 0.14],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.72, 0.0],
                [0.62, 0.42, 0.62],
                [0.30, 0.26, 0.26],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.3, 0.0],
                [1.3, 0.06, 1.3],
                [0.72, 0.36, 0.14],
                [1.0, 0.5, 0.15],
                0.6,
            );
        }
        Building::CrystalStorage => {
            // Deep midnight-indigo vault + bright electric turquoise crystal
            // core.
            push_box_local(
                out,
                frame,
                [0.0, 0.3, 0.0],
                [1.5, 0.6, 1.5],
                [0.14, 0.18, 0.34],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [-0.45, 0.75, 0.0],
                [0.14, 0.9, 0.14],
                STEEL,
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.45, 0.75, 0.0],
                [0.14, 0.9, 0.14],
                STEEL,
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.85, 0.0],
                [0.3, 0.6, 0.3],
                [0.15, 0.95, 1.0],
                CYAN,
                1.1,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.35, 0.0],
                [1.2, 0.1, 1.2],
                [0.15, 0.95, 1.0],
                CYAN,
                0.7,
            );
        }
        // ---- Refiners ----
        Building::Sawmill => {
            // Warm golden-ochre timber walls + FOREST-GREEN pitched roof +
            // gleaming silver circular saw blade.
            push_box_local(
                out,
                frame,
                [0.0, 0.5, 0.0],
                [1.5, 1.0, 1.3],
                [0.66, 0.42, 0.16],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.08, 0.0],
                [1.64, 0.16, 1.44],
                [0.16, 0.50, 0.22],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.55, 0.62, 0.5],
                [0.5, 0.5, 0.06],
                [0.82, 0.85, 0.90],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.55, 0.62, 0.5],
                [0.14, 0.14, 0.1],
                [0.9, 0.75, 0.4],
                [1.0, 0.8, 0.35],
                0.7,
            );
        }
        Building::Stonecutter => {
            // Cool steel-blue masonry walls + dark slate roof + pale stone
            // slab & bright cutting disc.
            push_box_local(
                out,
                frame,
                [0.0, 0.45, 0.0],
                [1.4, 0.9, 1.2],
                [0.30, 0.44, 0.58],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.98, 0.0],
                [1.54, 0.14, 1.34],
                [0.22, 0.26, 0.32],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [-0.5, 0.35, 0.45],
                [0.42, 0.3, 0.42],
                [0.62, 0.64, 0.68],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [-0.5, 0.55, 0.45],
                [0.3, 0.08, 0.3],
                [0.85, 0.88, 0.92],
                [0.9, 0.92, 1.0],
                0.6,
            );
        }
        Building::Smelter => {
            // Deep CRIMSON-RED brick furnace + dark charcoal chimney +
            // blazing orange magma hearth with a warm breathing pulse.
            push_box_local(
                out,
                frame,
                [0.0, 0.55, 0.0],
                [1.3, 1.1, 1.3],
                [0.68, 0.18, 0.14],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.42, 0.56],
                [0.55, 0.5, 0.22],
                [0.30, 0.12, 0.08],
                [1.0, 0.42, 0.06],
                1.6 * pulse,
            );
            push_box_local(
                out,
                frame,
                [0.35, 1.55, -0.3],
                [0.3, 1.3, 0.3],
                [0.20, 0.20, 0.22],
                [0.0, 0.0, 0.0],
                0.0,
            );
        }
        Building::AetherRefinery => {
            // ROYAL PURPLE / VIOLET reactor tower + warm breathing plasma rings.
            push_box_local(
                out,
                frame,
                [0.0, 0.4, 0.0],
                [1.6, 0.8, 1.6],
                [0.42, 0.18, 0.68],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.3, 0.0],
                [0.7, 1.4, 0.7],
                [0.30, 0.14, 0.50],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 2.15, 0.0],
                [0.9, 0.24, 0.9],
                [0.25, 0.95, 1.0],
                [1.0, 0.55, 0.16],
                1.2 * pulse,
            );
            push_box_local(
                out,
                frame,
                [0.0, 2.55, 0.0],
                [0.34, 0.5, 0.34],
                [0.25, 0.95, 1.0],
                [1.0, 0.55, 0.16],
                1.6 * pulse,
            );
        }
        Building::Workshop => {
            // Warm TERRACOTTA-AMBER walls + dark iron roof + glowing gold
            // anvil.
            push_box_local(
                out,
                frame,
                [0.0, 0.5, 0.0],
                [1.7, 1.0, 1.5],
                [0.78, 0.44, 0.14],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.06, 0.0],
                [1.84, 0.14, 1.64],
                [0.26, 0.28, 0.34],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [-0.35, 0.35, 0.6],
                [0.45, 0.32, 0.32],
                [0.30, 0.28, 0.28],
                [1.0, 0.72, 0.15],
                0.9,
            );
            push_box_local(
                out,
                frame,
                [0.45, 0.75, -0.4],
                [0.12, 0.9, 0.12],
                [0.26, 0.28, 0.34],
                [0.0, 0.0, 0.0],
                0.0,
            );
        }
        Building::ResearchLab => {
            // Royal cobalt-blue base + bright white-ivory observatory dome
            // + soft cyan beacon with a gentle breathing pulse.
            push_box_local(
                out,
                frame,
                [0.0, 0.3, 0.0],
                [1.8, 0.6, 1.8],
                [0.18, 0.36, 0.78],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.75, 0.0],
                [1.2, 0.5, 1.2],
                [0.88, 0.92, 0.98],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.12, 0.0],
                [0.6, 0.4, 0.6],
                [0.82, 0.87, 0.95],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.42, 0.0],
                [0.18, 0.3, 0.18],
                [0.5, 0.7, 0.9],
                CYAN,
                1.4 * pulse,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.62, 0.0],
                [1.86, 0.07, 1.86],
                [0.4, 0.85, 1.0],
                CYAN,
                0.9 * pulse,
            );
        }
        // ---- M15 P3 energy pad: dark slate capacitor base + glowing
        // cyan-blue charge ring + twin dark-steel pylons
        // bridged by a bright electric-cyan plasma arc.
        Building::ChargingStation => {
            push_box_local(
                out,
                frame,
                [0.0, 0.14, 0.0],
                [1.6, 0.28, 1.6],
                [0.20, 0.23, 0.28],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.33, 0.0],
                [1.2, 0.10, 1.2],
                [0.25, 0.75, 1.0],
                [0.25, 0.75, 1.0],
                1.3 * pulse,
            );
            push_box_local(
                out,
                frame,
                [-0.52, 0.85, 0.0],
                [0.16, 1.1, 0.16],
                [0.30, 0.33, 0.38],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.52, 0.85, 0.0],
                [0.16, 1.1, 0.16],
                [0.30, 0.33, 0.38],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 1.35, 0.0],
                [1.1, 0.16, 0.16],
                [0.2, 0.85, 1.0],
                [0.2, 0.85, 1.0],
                1.6 * pulse,
            );
        }
        // ---- M21 Pass B: Launchpad visuals are routed through
        // `push_starship` (full 4-stage Colony Starship + liftoff anim);
        // this arm only keeps the match exhaustive.
        Building::Launchpad => {}
        Building::Road => {
            // Standalone fallback (build_entity_instances routes roads through
            // `push_road_or_bridge` for seamless neighbor connections & bridges).
            push_box_local(
                out,
                frame,
                [0.0, 0.03, 0.0],
                [1.2, 0.06, 1.2],
                [0.50, 0.52, 0.56],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.075, 0.0],
                [1.05, 0.09, 1.05],
                [0.35, 0.37, 0.41],
                [0.55, 0.60, 0.68],
                0.08,
            );
        }
        // ---- M17 ramp: paved base slab + lighter sloped cap bridging a
        // 1-voxel step (emissive edge so it reads at night).
        Building::Ramp => {
            push_box_local(
                out,
                frame,
                [0.0, 0.03, 0.0],
                [1.2, 0.06, 1.2],
                [0.46, 0.48, 0.52],
                [0.0, 0.0, 0.0],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.13, 0.0],
                [1.0, 0.18, 1.0],
                [0.60, 0.63, 0.68],
                [0.78, 0.82, 0.90],
                0.12,
            );
        }
        Building::MineShaft => {
            push_box_local(
                out,
                frame,
                [0.0, 0.10, 0.0],
                [1.10, 0.20, 1.10],
                [0.22, 0.24, 0.28],
                [0.0; 3],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.21, 0.0],
                [0.62, 0.05, 0.62],
                [0.06, 0.07, 0.09],
                [0.0; 3],
                0.0,
            );
            for [x, z] in [
                [-0.42, -0.42],
                [-0.42, 0.42],
                [0.42, -0.42],
                [0.42, 0.42],
            ] {
                push_box_local(
                    out,
                    frame,
                    [x, 0.95, z],
                    [0.12, 1.70, 0.12],
                    [0.78, 0.56, 0.18],
                    [0.0; 3],
                    0.0,
                );
            }
            push_box_local(
                out,
                frame,
                [0.0, 1.82, 0.0],
                [1.05, 0.16, 0.42],
                [0.48, 0.52, 0.58],
                [0.0; 3],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 0.95, 0.0],
                [0.08, 1.65, 0.08],
                [0.35, 0.38, 0.42],
                [0.0; 3],
                0.0,
            );
            push_box_local(
                out,
                frame,
                [0.0, 2.02, 0.0],
                [0.22, 0.18, 0.22],
                [1.0, 0.78, 0.22],
                [1.0, 0.72, 0.18],
                1.5 * pulse,
            );
        }
    }
}

/// M21 Pass B: rocket radial acceleration along the tile normal —
/// `rocket_lift = 0.45 * t * t * 3.8 + 0.55 * t` (heavy ignition rumble,
/// then smooth skyward climb into space). Seated (`None`) = 0.0.
fn rocket_lift(anim: Option<f32>) -> f32 {
    match anim {
        None => 0.0,
        Some(t) => 0.45 * t * t * 3.8 + 0.55 * t,
    }
}

/// M21 Pass B: one physical Colony Starship stage in the pad/rocket frame
/// (local +Y = up). `frac` 0..1 scales the build-in height so a queued
/// `RocketStage` blueprint literally RISES out of the gantry while bots
/// hammer it; `pulse` drives the glowing Aether Drive / viewport bands.
/// Stage 2 = white-titanium fuselage + dark aero fins; stage 3 = 4 engine
/// bells + pulsing electric-cyan Aether Drive Reactor ring; stage 4 =
/// golden-white tapered nosecone + cyan viewport band + gold antenna.
fn rocket_stage_geometry(out: &mut Vec<EInst>, frame: Mat4, stage: u8, frac: f32, pulse: f32) {
    let frac = frac.clamp(0.02, 1.0);
    match stage {
        // ---- Stage 2: Starship Hull & Frame ----
        2 => {
            let h = 2.1 * frac;
            // Tall sleek white-and-titanium fuselage.
            push_box_local(
                out,
                frame,
                [0.0, 0.10 + h * 0.5, 0.0],
                [0.58, h, 0.58],
                [0.88, 0.90, 0.95],
                [0.55, 0.60, 0.70],
                0.15,
            );
            // Dark aerodynamic fins at the base.
            for (sx, sz, bx, bz) in [
                (0.34f32, 0.0f32, 0.10, 0.30),
                (-0.34, 0.0, 0.10, 0.30),
                (0.0, 0.34, 0.30, 0.10),
                (0.0, -0.34, 0.30, 0.10),
            ] {
                push_box_local(
                    out,
                    frame,
                    [sx, 0.10 + 0.22 * frac, sz],
                    [bx, 0.44 * frac, bz],
                    [0.18, 0.20, 0.24],
                    [0.0, 0.0, 0.0],
                    0.0,
                );
            }
            // Dark engine skirt ring.
            push_box_local(
                out,
                frame,
                [0.0, 0.10, 0.0],
                [0.64, 0.14, 0.64],
                [0.30, 0.32, 0.38],
                [0.0, 0.0, 0.0],
                0.0,
            );
        }
        // ---- Stage 3: Thruster Bells & Aether Drive ----
        3 => {
            // 4 dark metallic engine nozzles at the base of the fuselage.
            for sx in [-0.18f32, 0.18] {
                for sz in [-0.18f32, 0.18] {
                    push_box_local(
                        out,
                        frame,
                        [sx, -0.02, sz],
                        [0.16, 0.24, 0.16],
                        [0.16, 0.17, 0.20],
                        [1.0, 0.50, 0.20],
                        0.30,
                    );
                }
            }
            // Bright pulsing electric-cyan Aether Drive Reactor ring
            // wrapped around the lower hull (emissive ~1.7).
            let ry = 0.18 + 0.30 * frac;
            for (sx, sz, bx, bz) in [
                (0.34f32, 0.0f32, 0.10, 0.58),
                (-0.34, 0.0, 0.10, 0.58),
                (0.0, 0.34, 0.58, 0.10),
                (0.0, -0.34, 0.58, 0.10),
            ] {
                push_box_local(
                    out,
                    frame,
                    [sx, ry, sz],
                    [bx, 0.14, bz],
                    [0.25, 0.95, 1.0],
                    [0.25, 0.95, 1.0],
                    1.7 * pulse,
                );
            }
        }
        // ---- Stage 4: Cryo-Seed Capsule & Fueled Standby ----
        _ => {
            let hull_top = 2.20; // fuselage top (0.10 skirt + 2.1 hull).
            // Golden-white tapered nosecone & crew capsule.
            push_box_local(
                out,
                frame,
                [0.0, hull_top + 0.14 * frac, 0.0],
                [0.50, 0.28 * frac, 0.50],
                [0.98, 0.92, 0.75],
                [1.0, 0.90, 0.60],
                0.25,
            );
            push_box_local(
                out,
                frame,
                [0.0, hull_top + 0.34 * frac, 0.0],
                [0.32, 0.22 * frac, 0.32],
                [0.98, 0.92, 0.75],
                [1.0, 0.90, 0.60],
                0.25,
            );
            // Glowing cyan viewport band.
            push_box_local(
                out,
                frame,
                [0.0, hull_top - 0.04, 0.0],
                [0.60, 0.10, 0.60],
                [0.25, 0.95, 1.0],
                [0.25, 0.95, 1.0],
                1.3 * pulse,
            );
            // Golden antenna spire.
            push_box_local(
                out,
                frame,
                [0.0, hull_top + 0.45 * frac + 0.12, 0.0],
                [0.05, 0.44 * frac, 0.05],
                [1.0, 0.82, 0.25],
                [1.0, 0.82, 0.25],
                0.9,
            );
        }
    }
}

/// M21 Pass B: the dramatic 3-layer exhaust plume directly beneath the
/// engine bells during liftoff (flickering with `t`): inner blinding
/// white-cyan Aether plasma core (emissive ~3.5), mid bright gold-orange
/// flame cone (emissive ~2.6), plus warm smoke/ember cubes billowing near
/// the blast pad while `lift < 24.0`.
fn push_liftoff_plume(
    out: &mut Vec<EInst>,
    rocket_frame: Mat4,
    pad_frame: Mat4,
    t: f32,
    lift: f32,
) {
    // A bounded ignition boost makes the moving exhaust visibly punchier.
    let boost = if t > 0.0 { 1.35 } else { 1.0 };
    // Layer 1: inner blinding white-cyan Aether plasma core.
    for k in 0..3usize {
        let flick = 0.80 + 0.20 * (t * 47.0 + k as f32 * 2.1).sin();
        let w = 0.30 + k as f32 * 0.07;
        push_box_local(
            out,
            rocket_frame,
            [0.0, -0.30 - k as f32 * 0.34, 0.0],
            [w, 0.36, w],
            [0.75, 0.97, 1.0],
            [0.75, 0.97, 1.0],
            3.5 * flick * boost,
        );
    }
    // Layer 2: bright gold-orange flame cone.
    for k in 0..3usize {
        let flick = 0.80 + 0.20 * (t * 39.0 + 1.3 + k as f32 * 1.7).sin();
        let w = 0.42 + k as f32 * 0.10;
        push_box_local(
            out,
            rocket_frame,
            [0.0, -0.85 - k as f32 * 0.40, 0.0],
            [w, 0.40, w],
            [1.0, 0.62, 0.18],
            [1.0, 0.62, 0.18],
            2.6 * flick * boost,
        );
    }
    // Layer 3: warm smoke/ember cubes billowing near the blast pad.
    if lift < 24.0 {
        for i in 0..8usize {
            let a = i as f32 * 0.785 + t * 0.6;
            let r = 0.85 + 0.35 * (t * 2.2 + i as f32).sin().abs();
            let flick = 0.7 + 0.3 * (t * 31.0 + i as f32 * 2.3).sin();
            push_box_local(
                out,
                pad_frame,
                [
                    a.cos() * r,
                    0.16 + 0.10 * (t * 1.7 + i as f32).sin().abs(),
                    a.sin() * r,
                ],
                [0.24, 0.18, 0.24],
                [0.45, 0.38, 0.32],
                [1.0, 0.50, 0.15],
                0.55 * flick * boost,
            );
        }
    }
}

/// M21 Pass B: the FULL 4-stage Colony Starship on its Launchpad tile —
/// stage 1 heavy armored blast foundation + orange-red lattice gantry +
/// hazard stripes + 4 warning lights + fuel umbilical (ALWAYS on the
/// tile), stages 2-4 rising with `rocket_lift` along the tile normal
/// during liftoff, pulsing cyan-gold READY beacons + venting fuel-shimmer
/// chips while stage 4 is fueled & standby, and the blazing 3-layer HDR
/// exhaust plume during `launch_anim`. The ascending rocket (and plume)
/// STOP emitting past `rocket_lift > 160` — deep space!
fn push_starship(out: &mut Vec<EInst>, colony: &Colony, tile: TileCoord, offset: Vec3) {
    let pad_frame = tile_frame(colony, tile, 0.0, offset);
    let pulse = 0.75 + 0.45 * (colony.tick_count as f32 * 0.5).sin();
    // ---- Stage 1: heavy launchpad & lattice gantry (always stays) ----
    // Wide armored dark-steel blast foundation + steel deck plate.
    push_box_local(
        out,
        pad_frame,
        [0.0, 0.09, 0.0],
        [2.35, 0.18, 2.35],
        [0.15, 0.16, 0.20],
        [0.0, 0.0, 0.0],
        0.0,
    );
    push_box_local(
        out,
        pad_frame,
        [0.0, 0.21, 0.0],
        [1.92, 0.08, 1.92],
        [0.24, 0.25, 0.30],
        [0.0, 0.0, 0.0],
        0.0,
    );
    // Hazard stripes around the blast deck (alternating orange-red / dark).
    for i in 0..6usize {
        let x = -0.9 + i as f32 * 0.36;
        let col = if i % 2 == 0 {
            [0.92, 0.36, 0.16]
        } else {
            [0.10, 0.10, 0.12]
        };
        push_box_local(
            out,
            pad_frame,
            [x, 0.26, 0.99],
            [0.20, 0.03, 0.10],
            col,
            [0.0, 0.0, 0.0],
            0.0,
        );
        push_box_local(
            out,
            pad_frame,
            [x, 0.26, -0.99],
            [0.20, 0.03, 0.10],
            col,
            [0.0, 0.0, 0.0],
            0.0,
        );
    }
    // Orange-red lattice gantry rails rising on the +X side (~4.2 tall).
    for sz in [-0.32f32, 0.32] {
        push_box_local(
            out,
            pad_frame,
            [1.06, 2.1, sz],
            [0.09, 4.2, 0.09],
            [0.92, 0.36, 0.16],
            [0.0, 0.0, 0.0],
            0.0,
        );
    }
    for y in [0.9f32, 2.0, 3.1, 4.05] {
        push_box_local(
            out,
            pad_frame,
            [1.06, y, 0.0],
            [0.07, 0.06, 0.74],
            STEEL,
            [0.0, 0.0, 0.0],
            0.0,
        );
    }
    // Gantry apex beacon (aerospace orange-red, pulsing).
    push_box_local(
        out,
        pad_frame,
        [1.06, 4.30, 0.0],
        [0.14, 0.12, 0.14],
        [1.0, 0.55, 0.25],
        [1.0, 0.55, 0.25],
        1.6 * pulse,
    );
    // 4 red-amber corner warning lights.
    for sx in [-1.02f32, 1.02] {
        for sz in [-1.02f32, 1.02] {
            push_box_local(
                out,
                pad_frame,
                [sx, 0.36, sz],
                [0.08, 0.08, 0.08],
                [1.0, 0.40, 0.20],
                [1.0, 0.40, 0.20],
                1.2,
            );
        }
    }
    // Fuel umbilical arm reaching from the gantry to the rocket base.
    push_box_local(
        out,
        pad_frame,
        [0.62, 1.35, 0.0],
        [0.95, 0.10, 0.12],
        STEEL,
        [0.0, 0.0, 0.0],
        0.0,
    );
    push_box_local(
        out,
        pad_frame,
        [0.24, 1.35, 0.0],
        [0.14, 0.18, 0.16],
        [0.20, 0.21, 0.25],
        [0.0, 0.0, 0.0],
        0.0,
    );
    // ---- Radial acceleration: the starship rises off the gantry ----
    let lift = rocket_lift(colony.launch_anim);
    if lift > 160.0 {
        return; // deep space — the ascending rocket stops emitting!
    }
    let rocket_frame = tile_frame(colony, tile, lift, offset);
    // ---- Stages 2-4: hull / thrusters / capsule rise with the rocket ----
    if colony.starship_stage >= 2 {
        rocket_stage_geometry(out, rocket_frame, 2, 1.0, pulse);
    }
    if colony.starship_stage >= 3 {
        rocket_stage_geometry(out, rocket_frame, 3, 1.0, pulse);
    }
    if colony.starship_stage >= 4 {
        rocket_stage_geometry(out, rocket_frame, 4, 1.0, pulse);
        // 100% READY (fueled standby): gentle pulsing cyan-gold ready
        // beacons + subtle venting fuel-shimmer chips around the pad so
        // it is UNMISTAKABLY ready for liftoff.
        if colony.launch_anim.is_none() {
            for (i, (sx, sz)) in [
                (-0.95f32, -0.95f32),
                (0.95, -0.95),
                (-0.95, 0.95),
                (0.95, 0.95),
            ]
            .iter()
            .enumerate()
            {
                let col = if i % 2 == 0 {
                    [0.25, 0.95, 1.0]
                } else {
                    [1.0, 0.82, 0.25]
                };
                push_box_local(
                    out,
                    pad_frame,
                    [*sx, 0.62, *sz],
                    [0.06, 0.55, 0.06],
                    col,
                    col,
                    1.5 * pulse,
                );
            }
            for i in 0..6usize {
                let a = i as f32 * 1.047; // deterministic shimmer ring
                let dy = 0.30 + 0.12 * ((colony.tick_count as f32 * 0.7 + i as f32).sin().abs());
                push_box_local(
                    out,
                    pad_frame,
                    [a.cos() * 1.25, dy, a.sin() * 1.25],
                    [0.05, 0.05, 0.05],
                    [0.45, 0.95, 1.0],
                    [0.25, 0.95, 1.0],
                    1.2,
                );
            }
        }
    }
    // ---- Stage 5: blazing HDR liftoff plume ----
    if let Some(t) = colony.launch_anim {
        push_liftoff_plume(out, rocket_frame, pad_frame, t, lift);
    }
}

/// Carried-resource cargo look (overhead on ANY carrying bot). M19 Pass B
/// palette: warm timber brown (elongated LOG proportions for Wood/Planks),
/// crisp light stone grey, copper-rust orange, bright glowing cyan crystal
/// (high emissive), rich earthy brown Dirt. Returns (base, emissive,
/// emissive_scale, box scale).
fn carried_look(res: crate::sim::economy::Resource) -> ([f32; 3], [f32; 3], f32, [f32; 3]) {
    use crate::sim::economy::Resource as R;
    const BLOCK: [f32; 3] = [0.34, 0.30, 0.34];
    match res {
        R::Wood | R::Planks => (
            [0.62, 0.38, 0.18],
            [0.8, 0.55, 0.25],
            0.35,
            [0.52, 0.24, 0.24],
        ),
        R::Stone | R::StoneBrick => ([0.68, 0.72, 0.78], [0.78, 0.82, 0.88], 0.30, BLOCK),
        R::IronOre | R::IronIngot => ([0.86, 0.48, 0.24], [1.0, 0.6, 0.25], 0.40, BLOCK),
        R::AetherCrystal | R::AetherCell => ([0.25, 0.95, 1.0], [0.5, 1.0, 1.0], 1.60, BLOCK),
        R::Dirt => ([0.48, 0.34, 0.20], [0.62, 0.45, 0.28], 0.25, BLOCK),
    }
}

fn deep_mineral_look(
    dm: crate::sim::economy::DeepMineral,
) -> ([f32; 3], [f32; 3], f32, [f32; 3]) {
    use crate::sim::economy::DeepMineral as D;
    const BLOCK: [f32; 3] = [0.24, 0.24, 0.24];
    match dm {
        D::Coal => ([0.16, 0.16, 0.20], [0.0; 3], 0.0, BLOCK),
        D::Copper => ([0.88, 0.48, 0.20], [0.95, 0.55, 0.24], 0.25, BLOCK),
        D::Quartz => ([0.82, 0.92, 1.0], [0.85, 0.95, 1.0], 0.65, BLOCK),
        D::Titanium => ([0.42, 0.68, 0.86], [0.50, 0.78, 0.95], 0.40, BLOCK),
        D::Obsidian => ([0.22, 0.16, 0.30], [0.45, 0.25, 0.65], 0.35, BLOCK),
        D::Uranium => ([0.28, 0.96, 0.44], [0.30, 1.0, 0.45], 1.50, BLOCK),
    }
}

/// Equipped pickaxe head color by tool tier (Tier 0 = bare hands).
fn pick_head(tier: u8) -> Option<[f32; 3]> {
    match tier {
        1 => Some([0.5, 0.35, 0.18]),  // WoodPick
        2 => Some([0.55, 0.55, 0.58]), // StonePick
        3 => Some([0.85, 0.88, 0.92]), // IronPick
        4 => Some([0.22, 0.96, 1.0]),  // AetherBore
        _ => None,                     // BareHands
    }
}

fn bot_visual(kind: BotKind) -> ([f32; 3], [f32; 3]) {
    // (body color, visor emissive) — M13: vivid, distinct per kind:
    // Miner = bright amber-gold, Hauler = bold crimson-orange,
    // Researcher = bright cobalt blue.
    match kind {
        BotKind::Miner => ([1.0, 0.72, 0.12], [1.0, 0.9, 0.3]),
        BotKind::Hauler => ([0.90, 0.28, 0.10], [1.0, 0.6, 0.2]),
        BotKind::Researcher => ([0.20, 0.45, 1.0], [0.6, 0.7, 1.0]),
        BotKind::DeepMiner => ([0.92, 0.56, 0.14], [1.0, 0.96, 0.72]),
    }
}

fn push_deep_miner_attachments(out: &mut Vec<EInst>, frame: Mat4, tier: u8, time: f32) {
    for x in [-0.36, 0.36] {
        push_box_local(
            out,
            frame,
            [x, 0.28, 0.0],
            [0.16, 0.28, 0.44],
            [0.34, 0.38, 0.44],
            [0.0; 3],
            0.0,
        );
    }

    let spin = Mat4::from_rotation_z(time * 2.0);
    let drill_frame = frame * Mat4::from_translation(Vec3::new(0.0, 0.24, 0.34)) * spin;
    push_box_local(
        out,
        drill_frame,
        [0.0; 3],
        [0.24, 0.24, 0.22],
        [0.48, 0.52, 0.58],
        [0.0; 3],
        0.0,
    );
    let tip_frame = frame * Mat4::from_translation(Vec3::new(0.0, 0.24, 0.52)) * spin;
    push_box_local(
        out,
        tip_frame,
        [0.0; 3],
        [0.13, 0.13, 0.24],
        pick_head(tier).unwrap_or([0.75, 0.78, 0.82]),
        [0.0; 3],
        0.0,
    );
    push_box_local(
        out,
        frame,
        [0.0, 0.62, 0.24],
        [0.16, 0.10, 0.12],
        [1.0, 0.97, 0.86],
        [1.0, 0.94, 0.74],
        2.0,
    );
}

/// M42 fiery meteor core, four plasma tail segments, and impact shock ring.
fn push_meteor_instances(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    for meteor in &colony.meteors {
        if !colony.is_tile_discovered(meteor.tile) {
            continue;
        }
        let up = tile_normal(meteor.tile);
        let altitude = 42.0 * (1.0 - meteor.progress);
        let frame = Mat4::from_translation(
            crate::voxel::surface_pos_for(meteor.tile, colony.world.height(meteor.tile))
                + up * altitude
                + offset,
        ) * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)));
        push_box_local(
            out,
            frame,
            [0.0; 3],
            [0.55; 3],
            [1.65, 0.72, 0.16],
            [0.25, 1.45, 2.0],
            1.8,
        );
        for segment in 0..4 {
            let fade = 1.0 - segment as f32 * 0.18;
            let color = if segment % 2 == 0 {
                [1.8, 0.62, 0.10]
            } else {
                [0.20, 1.25, 1.85]
            };
            push_box_local(
                out,
                frame,
                [0.0, 0.48 + segment as f32 * 0.48, 0.0],
                [0.34 - segment as f32 * 0.055; 3],
                color,
                color,
                fade,
            );
        }
        if meteor.progress > 0.85 {
            let burst = ((meteor.progress - 0.85) / 0.15).clamp(0.0, 1.0);
            let radius = 0.8 + burst * 3.4;
            let right = up.cross(Vec3::Z).normalize_or(Vec3::X);
            let forward = up.cross(right).normalize();
            let base = crate::voxel::surface_pos_for(
                meteor.tile,
                colony.world.height(meteor.tile),
            ) + up * 0.14
                + offset;
            for segment in 0..12 {
                let a0 = segment as f32 * std::f32::consts::TAU / 12.0;
                let a1 = (segment + 1) as f32 * std::f32::consts::TAU / 12.0;
                let p0 = base + right * (radius * a0.cos()) + forward * (radius * a0.sin());
                let p1 = base + right * (radius * a1.cos()) + forward * (radius * a1.sin());
                let ring = span_frame((p0 + p1) * 0.5, p1 - p0, up, Vec3::ZERO);
                push_box_local(
                    out,
                    ring,
                    [0.0; 3],
                    [0.15, 0.10, (p1 - p0).length() + 0.08],
                    [1.0, 0.78, 0.25],
                    [0.25, 1.35, 1.85],
                    (1.0 - burst) * 2.4,
                );
            }
        }
    }
}

/// M52: ascending lanterns and radial milestone sparks in tile-local space.
fn push_celebration_instances(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    for burst in &colony.celebrations {
        if !colony.is_tile_discovered(burst.tile) {
            continue;
        }
        let frame = tile_frame(colony, burst.tile, 0.0, offset);
        if burst.age < 0.35 {
            let u = burst.age / 0.35;
            let lantern_y = 1.2 + u * 7.0;
            for segment in 0..5 {
                let fade = 1.0 - segment as f32 / 5.0;
                push_box_local(
                    out,
                    frame,
                    [0.0, (lantern_y - 0.42 * (segment + 1) as f32).max(1.2), 0.0],
                    [0.18 - segment as f32 * 0.02; 3],
                    [1.0, 0.72, 0.24],
                    [1.0, 0.62, 0.16],
                    1.5 * fade,
                );
            }
            push_box_local(
                out,
                frame,
                [0.0, lantern_y, 0.0],
                [0.48, 0.62, 0.48],
                [1.0, 0.82, 0.35],
                burst.color,
                1.8,
            );
        } else {
            let u = ((burst.age - 0.35) / 0.65).clamp(0.0, 1.0);
            let fade = (1.0 - u).powi(2);
            let height = 8.2 - u * u * 1.8;
            for spark in 0..12 {
                let angle = spark as f32 * std::f32::consts::TAU / 12.0;
                let color = if spark % 2 == 0 {
                    burst.color
                } else {
                    [1.0, 0.88, 0.45]
                };
                push_box_local(
                    out,
                    frame,
                    [
                        angle.cos() * u * 3.6,
                        height,
                        angle.sin() * u * 3.6,
                    ],
                    [0.18; 3],
                    color,
                    color,
                    2.2 * fade,
                );
            }
        }
    }
}

/// M52: the Age V orbital habitat, unlocked by Orbital Rocketry.
fn push_orbital_station(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3, sat_t: f32) {
    if !colony
        .tech
        .researched
        .contains(&crate::sim::tech::Tech::OrbitalRocketry)
    {
        return;
    }
    let orbit_angle = sat_t * 0.055 + 0.85;
    let dir = Vec3::new(
        orbit_angle.cos() * 0.78,
        0.62,
        orbit_angle.sin() * 0.78,
    )
    .normalize();
    let tangent = Vec3::new(
        -orbit_angle.sin() * 0.78,
        0.0,
        orbit_angle.cos() * 0.78,
    )
    .normalize();
    let right = dir.cross(tangent).normalize_or(Vec3::Z);
    let frame = Mat4::from_translation(dir * (crate::voxel::PLANET_R + 17.5) + offset)
        * Mat4::from_mat3(Mat3::from_cols(right, dir, tangent));
    let spin = sat_t * 0.35;
    let ring_frame = frame * Mat4::from_rotation_y(spin);
    let hull = [0.82, 0.88, 0.96];
    let cyan = [0.25, 0.92, 1.0];

    push_box_local(
        out,
        frame,
        [0.0; 3],
        [1.05, 0.95, 1.35],
        [0.78, 0.86, 0.96],
        [0.0; 3],
        0.0,
    );
    for segment in 0..8 {
        let angle = segment as f32 * std::f32::consts::TAU / 8.0;
        push_box_local(
            out,
            ring_frame,
            [angle.cos() * 0.74, 0.0, angle.sin() * 0.74],
            [0.16, 0.20, 0.42],
            cyan,
            cyan,
            1.6,
        );
    }

    let radius = 3.2;
    let segment_len = std::f32::consts::TAU * radius / 12.0;
    for segment in 0..12 {
        let angle = segment as f32 * std::f32::consts::TAU / 12.0;
        let segment_frame = ring_frame
            * Mat4::from_translation(Vec3::new(angle.cos() * radius, 0.0, angle.sin() * radius))
            * Mat4::from_rotation_y(-angle);
        push_box_local(
            out,
            segment_frame,
            [0.0; 3],
            [0.38, 0.32, segment_len],
            hull,
            cyan,
            0.45,
        );
    }
    for spoke in 0..4 {
        let angle = spoke as f32 * std::f32::consts::FRAC_PI_2;
        let spoke_frame = ring_frame
            * Mat4::from_translation(Vec3::new(angle.cos() * 1.85, 0.0, angle.sin() * 1.85))
            * Mat4::from_rotation_y(-angle);
        push_box_local(
            out,
            spoke_frame,
            [0.0; 3],
            [2.65, 0.12, 0.12],
            hull,
            cyan,
            0.25,
        );
    }
    for side in [-1.0, 1.0] {
        push_box_local(
            out,
            frame,
            [side * 5.2, 0.0, 0.0],
            [2.6, 0.08, 1.1],
            [0.95, 0.72, 0.22],
            [0.95, 0.72, 0.22],
            0.30,
        );
    }
    let uplink = 0.65 + 0.25 * (sat_t * 4.0).sin();
    push_box_local(
        out,
        frame,
        [0.0, -1.25, 0.0],
        [0.12, 2.1, 0.12],
        [0.20, 0.85, 0.78],
        [0.20, 0.92, 0.82],
        uplink,
    );
}

/// Dynasty-wide orbital megastructures, rendered in planet-centered space.
fn push_orbital_megastructures(
    out: &mut Vec<EInst>,
    colony: &Colony,
    offset: Vec3,
    time: f32,
) {
    use crate::sim::OrbitalMegastructure;

    if colony.orbital_megastructures == 0 {
        return;
    }

    let planet_r = crate::voxel::PLANET_R;
    if colony.has_megastructure(OrbitalMegastructure::OrbitalElevator) {
        let up = tile_normal(colony.core_tile);
        let surface_r = planet_r + 7.0 * crate::voxel::LAYER_H;
        let summit_r = planet_r + 34.0;
        let tether_len = summit_r - surface_r;
        let tether_frame = Mat4::from_translation(up * surface_r + offset)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                up,
            )));
        let cyan = [0.20, 0.92, 1.0];
        let gold = [1.0, 0.72, 0.20];
        for segment in 0..18 {
            let color = if segment % 2 == 0 { cyan } else { gold };
            push_box_local(
                out,
                tether_frame,
                [0.0, (segment as f32 + 0.5) * tether_len / 18.0, 0.0],
                [0.24, tether_len / 17.5, 0.24],
                [0.12, 0.24, 0.30],
                color,
                1.1,
            );
        }
        let summit = Mat4::from_translation(up * summit_r + offset)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                up,
            )));
        push_box_local(
            out,
            summit,
            [0.0; 3],
            [2.3, 0.65, 2.3],
            [0.55, 0.65, 0.72],
            cyan,
            0.5,
        );
        for segment in 0..8 {
            let angle = segment as f32 * std::f32::consts::TAU / 8.0;
            let color = if segment % 2 == 0 { cyan } else { gold };
            push_box_local(
                out,
                summit,
                [angle.cos() * 1.75, 0.0, angle.sin() * 1.75],
                [0.34, 0.40, 0.72],
                color,
                color,
                1.8,
            );
        }
        for pod in 0..2 {
            let phase = (time * 0.12 + pod as f32 * 0.5).fract();
            let travel = if pod == 0 { phase } else { 1.0 - phase };
            let color = if pod == 0 { cyan } else { gold };
            push_box_local(
                out,
                tether_frame,
                [0.0, travel * tether_len, 0.0],
                [0.85, 1.1, 0.85],
                color,
                color,
                2.2,
            );
        }
    }

    if colony.has_megastructure(OrbitalMegastructure::PlanetaryShield) {
        let radius = planet_r + 14.5;
        let pulse = 1.2 + 0.45 * (time * 2.1).sin();
        for ring in 0..3 {
            let ring_frame = Mat4::from_translation(offset)
                * Mat4::from_rotation_x(ring as f32 * std::f32::consts::FRAC_PI_3 + time * 0.025)
                * Mat4::from_rotation_z((ring as f32 - 1.0) * 0.55)
                * Mat4::from_rotation_y(time * (0.04 + ring as f32 * 0.01));
            let segment_len = std::f32::consts::TAU * radius / 20.0;
            for segment in 0..20 {
                let angle = segment as f32 * std::f32::consts::TAU / 20.0;
                let segment_frame = ring_frame
                    * Mat4::from_translation(Vec3::new(
                        angle.cos() * radius,
                        0.0,
                        angle.sin() * radius,
                    ))
                    * Mat4::from_rotation_y(-angle);
                let color = if (segment + ring) % 2 == 0 {
                    [0.20, 0.95, 1.0]
                } else {
                    [0.20, 1.0, 0.58]
                };
                push_box_local(
                    out,
                    segment_frame,
                    [0.0; 3],
                    [0.16, 0.16, segment_len * 1.06],
                    color,
                    color,
                    pulse,
                );
            }
        }
    }

    if colony.has_megastructure(OrbitalMegastructure::AetherAccelerator) {
        let radius = planet_r + 22.0;
        let torus_frame = Mat4::from_translation(offset)
            * Mat4::from_rotation_x(0.52 + time * 0.01)
            * Mat4::from_rotation_z(-0.32)
            * Mat4::from_rotation_y(time * 0.12);
        let segment_len = std::f32::consts::TAU * radius / 28.0;
        for segment in 0..28 {
            let angle = segment as f32 * std::f32::consts::TAU / 28.0;
            let segment_frame = torus_frame
                * Mat4::from_translation(Vec3::new(
                    angle.cos() * radius,
                    0.0,
                    angle.sin() * radius,
                ))
                * Mat4::from_rotation_y(-angle);
            push_box_local(
                out,
                segment_frame,
                [0.0; 3],
                [0.65, 0.48, segment_len],
                [0.42, 0.46, 0.55],
                [0.30, 0.45, 0.58],
                0.15,
            );
            let color = if segment % 2 == 0 {
                [1.0, 0.20, 0.85]
            } else {
                [0.20, 0.90, 1.0]
            };
            push_box_local(
                out,
                segment_frame,
                [0.0, 0.28, 0.0],
                [0.78, 0.16, segment_len * 0.72],
                color,
                color,
                1.9,
            );
        }
        for pulse in 0..4 {
            let angle = time * 1.7 + pulse as f32 * std::f32::consts::FRAC_PI_2;
            let color = if pulse % 2 == 0 {
                [1.0, 0.35, 0.95]
            } else {
                [0.35, 1.0, 1.0]
            };
            push_box_local(
                out,
                torus_frame,
                [
                    angle.cos() * (radius + 0.45),
                    0.0,
                    angle.sin() * (radius + 0.45),
                ],
                [0.85; 3],
                color,
                color,
                2.6,
            );
        }
    }
}

fn push_energy_arch(
    out: &mut Vec<EInst>,
    frame: Mat4,
    radius: f32,
    color: [f32; 3],
    pulse: f32,
    plane: u8,
) {
    let up = frame.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
    for segment in 0..10u32 {
        let point = |step: u32| {
            let angle = step as f32 * std::f32::consts::PI / 10.0;
            let (x, z) = if plane == 0 {
                (angle.cos() * radius, 0.0)
            } else {
                (0.0, angle.cos() * radius)
            };
            frame.transform_point3(Vec3::new(x, angle.sin() * radius, z))
        };
        let p0 = point(segment);
        let p1 = point(segment + 1);
        let segment_frame = span_frame((p0 + p1) * 0.5, p1 - p0, up, Vec3::ZERO);
        push_box_local(
            out,
            segment_frame,
            [0.0; 3],
            [0.13, 0.13, (p1 - p0).length() + 0.05],
            color,
            color,
            pulse,
        );
    }
}

fn push_hover_drone_instances(
    out: &mut Vec<EInst>,
    colony: &Colony,
    offset: Vec3,
    time: f32,
) {
    for drone in &colony.hover_drones {
        if !colony.is_tile_discovered(drone.tile) {
            continue;
        }
        let altitude = 2.4 + 0.18 * (time * 3.0 + drone.id as f32).sin();
        let position = crate::voxel::surface_pos_for(drone.tile, colony.world.height(drone.tile))
            + tile_normal(drone.tile) * altitude
            + offset;
        let frame = Mat4::from_translation(position)
            * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                Vec3::Y,
                tile_normal(drone.tile),
            )));
        push_box_local(
            out,
            frame,
            [0.0; 3],
            [0.65, 0.22, 0.65],
            [0.65, 0.78, 0.82],
            [0.10, 0.32, 0.38],
            0.35,
        );
        for x in [-0.28, 0.28] {
            for z in [-0.28, 0.28] {
                push_box_local(
                    out,
                    frame * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4),
                    [x, 0.0, z],
                    [0.30, 0.18, 0.30],
                    [0.65, 0.78, 0.82],
                    [0.10, 0.32, 0.38],
                    0.35,
                );
            }
        }
        for x in [-0.38, 0.38] {
            for z in [-0.38, 0.38] {
                push_box_local(
                    out,
                    frame,
                    [x, -0.06, z],
                    [0.15, 0.13, 0.15],
                    [0.20, 0.95, 1.0],
                    [0.20, 0.95, 1.0],
                    1.8,
                );
            }
        }
        if let Some(target) = drone.target
            && crate::sim::pathfinding::heuristic(drone.tile, target) <= 2
            && colony
                .blueprints
                .iter()
                .any(|bp| bp.tile == target && colony.is_tile_discovered(bp.tile))
        {
            let end = crate::voxel::surface_pos_for(target, colony.world.height(target))
                + tile_normal(target) * 0.10
                + offset;
            let delta = end - position;
            let length = delta.length();
            if length > 0.05 {
                let pulse = 1.0 + 0.35 * (time * 9.0 + drone.id as f32).sin();
                let beam = Mat4::from_translation((position + end) * 0.5)
                    * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                        Vec3::Y,
                        delta / length,
                    )));
                push_box_local(
                    out,
                    beam,
                    [0.0; 3],
                    [0.07, length, 0.07],
                    [1.0, 0.72, 0.20],
                    [1.0, 0.62, 0.12],
                    pulse,
                );
            }
        }
    }
}

fn push_hazard_shield_domes(
    out: &mut Vec<EInst>,
    colony: &Colony,
    offset: Vec3,
    time: f32,
) {
    if !matches!(colony.era, WorldEra::SolarFlare | WorldEra::DeepFrost) {
        return;
    }
    let color = if colony.era == WorldEra::SolarFlare {
        [0.85, 0.95, 0.35]
    } else {
        [0.25, 0.65, 1.0]
    };
    let pulse = 1.0 + 0.25 * (time * 4.0).sin();
    for building in &colony.buildings {
        if !colony.is_tile_discovered(building.tile)
            || !matches!(
                building.kind,
                Building::ColonyCore | Building::CityHub | Building::ChargingStation
            )
        {
            continue;
        }
        let frame = tile_frame(colony, building.tile, 0.0, offset);
        push_energy_arch(out, frame, 4.2, color, pulse, 0);
        push_energy_arch(out, frame, 4.2, color, pulse, 1);
    }
    if colony.era != WorldEra::SolarFlare {
        return;
    }
    let perimeter = (0..colony.discovered.len())
        .filter(|&idx| colony.discovered[idx] >= crate::sim::DISCOVERED_KNOWN_THRESHOLD)
        .map(|idx| TileCoord {
            face: crate::voxel::Face::ALL[idx / crate::voxel::FACE_TILES],
            u: ((idx % crate::voxel::FACE_TILES) / crate::voxel::FACE_N as usize) as u32,
            v: (idx % crate::voxel::FACE_N as usize) as u32,
        })
        .filter(|tile| {
            [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .any(|(du, dv)| !colony.is_tile_discovered(crate::voxel::step_tile(*tile, du, dv)))
        })
        .take(3);
    for (arc, tile) in perimeter.enumerate() {
        let frame = tile_frame(colony, tile, 0.0, offset)
            * Mat4::from_rotation_y(arc as f32 * std::f32::consts::FRAC_PI_3);
        let flicker = 0.65 + 0.45 * (time * 11.0 + arc as f32 * 2.3).sin();
        push_energy_arch(
            out,
            frame,
            4.8,
            [1.0, 0.58, 0.12],
            flicker,
            0,
        );
    }
}

/// Build the instance list for buildings + bots (multi-part silhouettes,
/// sphere-oriented). `offset` places the voxel world at its planet position.
pub fn build_entity_instances(colony: &Colony, offset: Vec3) -> Vec<EInst> {
    let mut insts: Vec<EInst> = Vec::new();
    push_meteor_instances(&mut insts, colony, offset);
    let time = super::scene_time(colony);
    let roads: std::collections::HashSet<TileCoord> =
        crate::sim::buildings::road_tiles(&colony.buildings)
            .into_iter()
            .filter(|tile| colony.is_tile_discovered(*tile))
            .collect();
    let all_buildings: std::collections::HashSet<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| colony.is_tile_discovered(b.tile))
        .map(|b| b.tile)
        .collect();
    // 1. Non-road/non-ramp colony buildings FIRST.
    for p in &colony.buildings {
        if !colony.is_tile_discovered(p.tile) {
            continue;
        }
        if p.kind != Building::Road && p.kind != Building::Ramp {
            if p.kind == Building::Launchpad {
                // M21 Pass B: the Launchpad tile hosts the FULL multi-stage
                // Colony Starship + animated liftoff (needs colony state).
                push_starship(&mut insts, colony, p.tile, offset);
            } else {
                let frame = tile_frame(colony, p.tile, 0.0, offset);
                building_visuals(&mut insts, frame, p.kind, time, building_phase(p.tile));
                if matches!(p.kind, Building::ColonyCore | Building::CityHub) {
                    push_city_tier_visuals(&mut insts, colony, p.tile, offset, time);
                }
            }
        }
    }
    // M22 Pass B: rising industrial chimney smoke / steam from the built
    // refiners (after the buildings so the instance mix stays readable).
    push_chimney_smoke(&mut insts, colony, offset);
    // 2. Bots BEFORE roads/bridges so bots are NEVER truncated even when
    //    hundreds of highway & bridge tiles wrap the entire 360° planet!
    for b in &colony.bots {
        if !colony.is_tile_discovered(b.tile) {
            continue;
        }
        let underground = b.depth >= 1;
        if underground
            && (!colony.world.cutaway_mode.is_active()
                || b.depth > colony.world.cutaway_mode.max_visible_depth())
        {
            continue;
        }
        let bot_start = insts.len();
        let (body, visor) = bot_visual(b.kind);
        // M15: STRAIN PIGMENT — blend 35% of the heritable strain color into
        // the body (kind stays recognizable) so distinct evolutionary
        // lineages visually pop on the 3D globe.
        let strain_col = crate::sim::bot::BotGenome::strain_rgb(b.genome.strain_hue);
        let body = [
            body[0] * 0.65 + strain_col[0] * 0.35,
            body[1] * 0.65 + strain_col[1] * 0.35,
            body[2] * 0.65 + strain_col[2] * 0.35,
        ];
        // M22 Pass B: smooth tile-to-tile gliding frame (settled bots fall
        // back to the exact legacy behavior).
        let frame = bot_visual_frame(colony, b, offset, &roads);
        // M14: body width reflects the STRENGTH gene (0.52 sleek .. 0.72
        // chunky Hauler+), and elders nearing retirement get a silvered,
        // faded visor so the crew's life stages read at a glance.
        // M15: hungry / starving harvesters (< 25 energy) get a dimmed visor.
        let w = 0.52
            + ((b.genome.strength - crate::sim::bot::GENE_LO)
                / (crate::sim::bot::GENE_HI - crate::sim::bot::GENE_LO))
                .clamp(0.0, 1.0)
                * 0.20;
        let elder = b.age.saturating_mul(5) > b.max_age.saturating_mul(4); // age > 80%
        // M15 P3: depleted (stopped) bots get a dark pulsing amber-red visor.
        let depleted = b.is_depleted();
        let (visor, visor_em) = if depleted {
            let pulse = if colony.tick_count.is_multiple_of(2) {
                0.35
            } else {
                0.15
            };
            ([1.0, 0.25, 0.12], pulse)
        } else if elder {
            let silver = [0.86, 0.89, 0.94];
            (
                [
                    visor[0] * 0.45 + silver[0] * 0.55,
                    visor[1] * 0.45 + silver[1] * 0.55,
                    visor[2] * 0.45 + silver[2] * 0.55,
                ],
                0.45, // faded
            )
        } else if b.kind.harvests() && b.energy < 25.0 {
            (visor, 0.25) // M15: starving — visor barely lit
        } else {
            (visor, 0.9)
        };
        // Body + glowing visor.
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.0, 0.0],
            [w, 0.9, w],
            body,
            [0.0, 0.0, 0.0],
            0.0,
        );
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.32, 0.28],
            [0.34, 0.16, 0.1],
            visor,
            visor,
            visor_em,
        );
        // Backpack (faction-tinted, darker).
        let pack = [body[0] * 0.7, body[1] * 0.7, body[2] * 0.7];
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.12, -0.32],
            [0.34, 0.4, 0.18],
            pack,
            [0.0, 0.0, 0.0],
            0.0,
        );
        // M15: strain crest / shoulder band on top/back in vivid strain
        // color. Well-fed harvesters (energy >= 120, about to reproduce)
        // make the crest emit a subtle warm glow.
        let crest_em = if b.kind.harvests() && b.energy >= 120.0 {
            [
                strain_col[0] * 0.85,
                strain_col[1] * 0.85,
                strain_col[2] * 0.85,
            ]
        } else {
            [0.0, 0.0, 0.0]
        };
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.52, -0.16],
            [w * 0.92, 0.12, w * 0.6],
            strain_col,
            crest_em,
            1.0,
        );
        push_evolved_bot_visuals(&mut insts, b, frame);
        // Per-kind tool / carried pack (resource block when carrying).
        match b.kind {
            BotKind::Miner => {
                // Pickaxe: handle always; head color by equipped tier
                // (Tier 0 = bare hands: no pickaxe at all).
                if let Some(head) = pick_head(b.tier) {
                    push_box_local(
                        &mut insts,
                        frame,
                        [0.36, 0.18, 0.0],
                        [0.06, 0.5, 0.06],
                        [0.42, 0.3, 0.18],
                        [0.0, 0.0, 0.0],
                        0.0,
                    );
                    push_box_local(
                        &mut insts,
                        frame,
                        [0.36, 0.44, 0.0],
                        [0.28, 0.08, 0.08],
                        head,
                        [0.0, 0.0, 0.0],
                        0.0,
                    );
                }
            }
            BotKind::Hauler => {
                // Empty crate (filled crate is drawn below for ANY carrier).
                push_box_local(
                    &mut insts,
                    frame,
                    [0.0, 0.62, 0.0],
                    [0.4, 0.3, 0.4],
                    [0.55, 0.4, 0.22],
                    [1.0, 0.8, 0.3],
                    0.0,
                );
            }
            BotKind::Researcher => {
                push_box_local(
                    &mut insts,
                    frame,
                    [0.34, 0.3, 0.1],
                    [0.2, 0.14, 0.16],
                    [0.4, 0.5, 0.7],
                    CYAN,
                    0.7,
                );
            }
            BotKind::DeepMiner => {
                push_deep_miner_attachments(&mut insts, frame, b.tier, time);
            }
        }
        // Carried resource blocks overhead (ANY bot with loot in hand),
        // color-coded by resource (M19 Pass B palette; AetherCrystal glows
        // bright cyan). M14: a multi-carry stack — `amt` blocks stacked
        // vertically so 1/2/3-unit hauls are super readable. M19 Pass B:
        // multi-unit hauls (amt >= 2) render slightly scaled UP.
        if let Some((res, amt)) = b.carrying {
            let (col, em, ems, base_scale) = carried_look(res);
            let grow = if amt >= 2 { 1.15 } else { 1.0 };
            let scale = [
                base_scale[0] * grow,
                base_scale[1] * grow,
                base_scale[2] * grow,
            ];
            for i in 0..amt.max(1) {
                push_box_local(
                    &mut insts,
                    frame,
                    [0.0, 0.78 + i as f32 * 0.32, 0.0],
                    scale,
                    col,
                    em,
                    ems,
                );
            }
        }
        if b.carrying.is_none() && let Some((dm, amt)) = b.carrying_deep {
            let (col, em, ems, base_scale) = deep_mineral_look(dm);
            let grow = if amt >= 2 { 1.15 } else { 1.0 };
            let scale = [
                base_scale[0] * grow,
                base_scale[1] * grow,
                base_scale[2] * grow,
            ];
            for i in 0..amt.max(1) {
                push_box_local(
                    &mut insts,
                    frame,
                    [0.0, 0.78 + i as f32 * 0.32, 0.0],
                    scale,
                    col,
                    em,
                    ems,
                );
            }
        }
        // M15 P3: low-battery beacon pip floating above a stopped bot so
        // stranded bots are findable from orbit (need a share or Charger).
        if depleted {
            let pulse = if colony.tick_count.is_multiple_of(4) {
                1.0
            } else {
                0.5
            };
            push_box_local(
                &mut insts,
                frame,
                [0.0, 1.05, 0.0],
                [0.14, 0.14, 0.14],
                [1.0, 0.45, 0.15],
                [1.0, 0.35, 0.12],
                1.4 * pulse,
            );
        }
        // Active mining sparks (bot mid-swing on a node / hammering a
        // blueprint): M19 Pass B — 2 small animated ORBITING spark/dust
        // chips pulsing with scene `time` around the tool tip, bright
        // golden-amber.
        if b.mining_accum > 0.0 {
            let t = super::scene_time(colony);
            let tip = Vec3::new(0.40, 0.24, 0.04); // tool-tip anchor (pick/anvil side)
            for i in 0..2u32 {
                let ph = t * 7.0 + i as f32 * std::f32::consts::PI;
                let orbit = Vec3::new(ph.cos() * 0.15, ph.sin() * 0.09, ph.sin() * 0.15);
                let flick = (0.9 + 0.7 * (t * 9.0 + i as f32 * 1.7).sin()).max(0.15);
                push_box_local(
                    &mut insts,
                    frame,
                    [tip.x + orbit.x, tip.y + orbit.y, tip.z + orbit.z],
                    [0.07, 0.07, 0.07],
                    [1.0, 0.85, 0.45],
                    [1.0, 0.72, 0.3],
                    flick,
                );
            }
        }
        // M17 P2: underground tracker — a bot boring through a mountain
        // tunnel is hidden under the peak; paint a small glowing
        // cyan-amber pip just above the surface so the player sees it.
        if let Some(&floor_h) = colony.tunnels.get(&b.tile)
            && floor_h < colony.world.height(b.tile)
        {
            let pulse = if colony.tick_count.is_multiple_of(2) {
                1.0
            } else {
                0.55
            };
            push_box_local(
                &mut insts,
                frame,
                [0.0, 1.02, 0.0],
                [0.15, 0.15, 0.15],
                [0.45, 0.9, 1.0],
                [1.0, 0.72, 0.25],
                1.35 * pulse,
            );
        }
        if underground {
            for instance in &mut insts[bot_start..] {
                instance.emissive[3] = 1.0;
            }
            push_box_interior(
                &mut insts,
                frame,
                [0.0, 0.36, 0.35],
                [0.24, 0.20, 0.16],
                [1.0, 0.96, 0.72],
                [1.0, 0.82, 0.38],
                2.0,
            );
        }
    }
    // 3. Connected stone pavement roads, elevated viaduct bridges (water OR
    //    valley), sloped ramps, tunnel portals & blueprint construction ghosts.
    for p in &colony.buildings {
        if !colony.is_tile_discovered(p.tile) {
            continue;
        }
        match p.kind {
            Building::Road => {
                push_road_or_bridge(&mut insts, colony, p.tile, offset, &roads, &all_buildings)
            }
            Building::Ramp => push_ramp(&mut insts, colony, p.tile, offset),
            _ => {}
        }
    }
    push_tunnels(&mut insts, colony, offset);
    push_blueprints(&mut insts, colony, offset, colony.tick_count);
    // M19 Pass B: live energy-transfer arcs + the Rally banner spire —
    // emitted AFTER the bots so the first bot instance stays index 0.
    push_energy_arcs(&mut insts, colony, offset);
    push_rally_beacon(&mut insts, colony, offset);
    push_hover_drone_instances(&mut insts, colony, offset, time);
    push_underground_cutaway(&mut insts, colony, offset, time);
    insts.truncate(MAX_ENTITIES);
    insts
}

/// M30: subtle warm windows and lanterns on model-backed industrial buildings.
fn push_night_accents(out: &mut Vec<EInst>, colony: &Colony, offset: Vec3) {
    for building in &colony.buildings {
        if !colony.is_tile_discovered(building.tile)
            || !matches!(
                building.kind,
                Building::CityHub | Building::Sawmill | Building::Stonecutter | Building::Workshop
            )
        {
            continue;
        }
        let frame = tile_frame(colony, building.tile, 0.0, offset);
        for x in [-0.38, 0.38] {
            push_box_local(
                out,
                frame,
                [x, 0.68, 0.76],
                [0.24, 0.16, 0.05],
                [0.95, 0.68, 0.28],
                [0.95, 0.68, 0.28],
                0.55,
            );
        }
    }
}

/// Blender 3D mesh + FX instance builder: emits sculpted `.glb` model
/// instances for all buildings, bots, starship stages, and road/bridge decks
/// when `use_models` is true, keeping dynamic procedural geometry (connecting
/// bridge spans/piers, carried cargo blocks, sparks, chimney smoke, tunnel
/// ceiling lanterns, blueprint scaffolding, energy arcs, liftoff plume) on the
/// cube pass. Falls back cleanly to `build_entity_instances` when models are absent.
pub fn build_scene_instances(
    colony: &Colony,
    offset: Vec3,
    use_models: bool,
) -> (Vec<EInst>, Vec<(super::models::ModelId, EInst)>) {
    use super::models::ModelId;
    if !use_models {
        let mut insts = build_entity_instances(colony, offset);
        push_landmark_instances(&mut insts, colony, offset, super::scene_time(colony));
        push_celebration_instances(&mut insts, colony, offset);
        push_orbital_station(&mut insts, colony, offset, super::scene_time(colony));
        push_orbital_megastructures(&mut insts, colony, offset, super::scene_time(colony));
        push_night_accents(&mut insts, colony, offset);
        push_hazard_shield_domes(&mut insts, colony, offset, super::scene_time(colony));
        return (insts, Vec::new());
    }
    let mut insts: Vec<EInst> = Vec::with_capacity(512 + colony.bots.len() * 6);
    let mut models: Vec<(ModelId, EInst)> =
        Vec::with_capacity(colony.buildings.len() + colony.bots.len() + 256);
    push_meteor_instances(&mut insts, colony, offset);
    push_celebration_instances(&mut insts, colony, offset);
    push_orbital_station(&mut insts, colony, offset, super::scene_time(colony));
    push_orbital_megastructures(&mut insts, colony, offset, super::scene_time(colony));
    push_night_accents(&mut insts, colony, offset);
    let time = super::scene_time(colony);
    let mut roads = rustc_hash::FxHashSet::default();
    let mut all_buildings = rustc_hash::FxHashSet::default();
    for b in &colony.buildings {
        if colony.is_tile_discovered(b.tile) {
            all_buildings.insert(b.tile);
            if b.kind == Building::Road {
                roads.insert(b.tile);
            }
        }
    }

    let push_model = |models: &mut Vec<(ModelId, EInst)>,
                      id: ModelId,
                      mat: Mat4,
                      tint: [f32; 3],
                      em: [f32; 3]| {
        if models.len() >= super::models::MAX_MODEL_INSTANCES {
            return;
        }
        models.push((
            id,
            EInst {
                model: mat,
                color: [tint[0], tint[1], tint[2], 1.0],
                emissive: [em[0], em[1], em[2], 0.0],
            },
        ));
    };

    // 1. Colony buildings & Starship stages (Blender sculpted .glb models).
    for (idx, p) in colony.buildings.iter().enumerate() {
        if !colony.is_tile_discovered(p.tile) {
            continue;
        }
        if p.kind == Building::Road || p.kind == Building::Ramp {
            continue;
        }
        let frame = tile_frame(colony, p.tile, 0.0, offset);
        if p.kind == Building::MineShaft {
            let pulse = building_pulse(p.kind, time, building_phase(p.tile));
            push_model(
                &mut models,
                ModelId::MineShaft,
                frame * Mat4::from_scale(Vec3::splat(1.65)),
                [1.0; 3],
                [0.16 * pulse, 0.11 * pulse, 0.03 * pulse],
            );
        } else if p.kind == Building::Launchpad {
            let pad_mat = frame * Mat4::from_scale(Vec3::splat(1.90));
            push_model(&mut models, ModelId::Launchpad, pad_mat, [1.0; 3], [0.0; 3]);
            let lift = rocket_lift(colony.launch_anim);
            if lift <= 160.0 {
                let rocket_frame = tile_frame(colony, p.tile, lift, offset);
                let rs = 1.95f32;
                if colony.starship_stage >= 1 {
                    let m = rocket_frame
                        * Mat4::from_translation(Vec3::new(0.0, 0.34, 0.0))
                        * Mat4::from_scale(Vec3::splat(rs));
                    push_model(&mut models, ModelId::StarshipS1, m, [1.0; 3], [0.0; 3]);
                }
                if colony.starship_stage >= 2 {
                    let m = rocket_frame
                        * Mat4::from_translation(Vec3::new(0.0, 0.34 + 0.90 * rs, 0.0))
                        * Mat4::from_scale(Vec3::splat(rs));
                    push_model(&mut models, ModelId::StarshipS2, m, [1.0; 3], [0.0; 3]);
                }
                if colony.starship_stage >= 3 {
                    let m = rocket_frame
                        * Mat4::from_translation(Vec3::new(0.0, 0.34 + 1.68 * rs, 0.0))
                        * Mat4::from_scale(Vec3::splat(rs));
                    push_model(&mut models, ModelId::StarshipS3, m, [1.0; 3], [0.0; 3]);
                }
                if colony.starship_stage >= 4 {
                    let m = rocket_frame
                        * Mat4::from_translation(Vec3::new(0.0, 0.34 + 2.34 * rs, 0.0))
                        * Mat4::from_scale(Vec3::splat(rs));
                    push_model(&mut models, ModelId::StarshipS4, m, [1.0; 3], [0.0; 3]);
                }
                if let Some(t) = colony.launch_anim {
                    push_liftoff_plume(&mut insts, rocket_frame, frame, t, lift);
                }
            }
        } else if let Some(mid) = ModelId::for_building(p.kind) {
            let scale = match p.kind {
                Building::ColonyCore | Building::CityHub => 1.85,
                _ => 1.55,
            };
            let pulse = building_pulse(p.kind, time, building_phase(p.tile));
            let em = match p.kind {
                Building::Smelter | Building::AetherRefinery => {
                    [0.20 * pulse, 0.09 * pulse, 0.025 * pulse]
                }
                Building::ChargingStation | Building::ResearchLab => {
                    [0.035 * pulse, 0.11 * pulse, 0.20 * pulse]
                }
                _ => [0.0; 3],
            };
            let m = frame * Mat4::from_scale(Vec3::splat(scale));
            push_model(&mut models, mid, m, [1.0; 3], em);
            if matches!(p.kind, Building::ColonyCore | Building::CityHub) {
                push_city_tier_visuals(&mut insts, colony, p.tile, offset, time);
            }
            let accent = match p.kind {
                Building::ResearchLab => Some((2.55, [0.20, 0.90, 1.0], [0.35, 0.65, 1.0])),
                Building::AetherRefinery => Some((2.65, [1.0, 0.58, 0.16], [0.20, 0.85, 1.0])),
                Building::ChargingStation => Some((1.95, [0.18, 1.0, 0.65], [0.20, 0.85, 1.0])),
                _ => None,
            };
            if let Some((height, primary, secondary)) = accent {
                // Eight rotating holographic segments make the colony's
                // energy infrastructure visibly alive without extra draw calls.
                for segment in 0..8u32 {
                    let angle = time * 1.3
                        + idx as f32 * 0.37
                        + segment as f32 * std::f32::consts::FRAC_PI_4;
                    let color = if segment % 2 == 0 { primary } else { secondary };
                    push_box_local(
                        &mut insts,
                        frame,
                        [angle.cos() * 0.82, height, angle.sin() * 0.82],
                        [0.24, 0.07, 0.07],
                        color,
                        color,
                        1.25,
                    );
                }
            }
        }
    }
    push_chimney_smoke(&mut insts, colony, offset);

    let landmark_pulse = 0.78 + 0.22 * (time * 2.4).sin();
    for landmark in &colony.world.landmarks {
        if !colony.is_tile_discovered(landmark.tile) {
            continue;
        }
        let color = match landmark.kind {
            crate::voxel::LandmarkKind::HeartwoodGrove => [0.12, 0.62, 0.25],
            crate::voxel::LandmarkKind::GeothermalVent => [1.0, 0.20, 0.035],
            crate::voxel::LandmarkKind::AncientMonolith => [1.0, 0.58, 0.16],
            crate::voxel::LandmarkKind::CrystallineRidge => [0.40, 0.88, 1.0],
            crate::voxel::LandmarkKind::TidalBeacon => [0.20, 0.90, 1.0],
        };
        let frame = tile_frame(colony, landmark.tile, 0.04, offset);
        push_model(
            &mut models,
            ModelId::for_landmark(landmark.kind),
            frame * Mat4::from_scale(Vec3::splat(1.95)),
            [1.0; 3],
            [
                0.14 * landmark_pulse * color[0],
                0.14 * landmark_pulse * color[1],
                0.14 * landmark_pulse * color[2],
            ],
        );
    }

    // 2. Sculpted nature and ore nodes replace the flat-tile voxel nodules.
    //    Wood keeps its surface placement and gets a stable per-(u, v) yaw.
    for node in colony.known_nodes() {
        let tile = node.tile;
        let yaw = spark_rand(tile.u as u64, tile.v as u64) * std::f32::consts::TAU;
        let frame = tile_frame(colony, tile, 0.0, offset) * Mat4::from_rotation_y(yaw);
        match node.kind {
            Block::Wood => {
                push_model(
                    &mut models,
                    ModelId::for_tree(colony.world.theme),
                    frame,
                    [1.0; 3],
                    [0.0; 3],
                );
            }
            Block::AetherCore if colony.world.overlay.get(&tile) != Some(&Block::AetherCore) => {
                push_model(&mut models, ModelId::OreCrystal, frame, [1.0; 3], [0.0; 3]);
            }
            _ => {}
        }
    }

    // 3. Sculpted Blender Bots (Miner / Hauler / Researcher) tinted by
    //    genetic strain pigment, with dynamic cargo/sparks/status pips.
    for b in &colony.bots {
        if !colony.is_tile_discovered(b.tile) {
            continue;
        }
        let underground = b.depth >= 1;
        if underground
            && (!colony.world.cutaway_mode.is_active()
                || b.depth > colony.world.cutaway_mode.max_visible_depth())
        {
            continue;
        }
        let model_start = models.len();
        let (kind_col, _) = bot_visual(b.kind);
        let strain_col = crate::sim::bot::BotGenome::strain_rgb(b.genome.strain_hue);
        let tint = [
            kind_col[0] * 0.55 + strain_col[0] * 0.45,
            kind_col[1] * 0.55 + strain_col[1] * 0.45,
            kind_col[2] * 0.55 + strain_col[2] * 0.45,
        ];
        let bob = if b.step_t < 0.99 {
            (time * 7.5 + b.id as f32 * 1.7).sin() * 0.08
        } else {
            0.0
        };
        let vibration = if b.mining_accum > 0.01 {
            (time * 31.0 + b.id as f32 * 2.3).sin() * 0.025
        } else {
            0.0
        };
        let frame = bot_visual_frame(colony, b, offset, &roads)
            * Mat4::from_translation(Vec3::new(0.0, bob + vibration, 0.0));
        let strength_t = ((b.genome.strength - crate::sim::bot::GENE_LO)
            / (crate::sim::bot::GENE_HI - crate::sim::bot::GENE_LO))
            .clamp(0.0, 1.0);
        let sxz = 1.38 + strength_t * 0.28;
        let sy = 1.42;
        // Blender +Y forward exports as -Z in glTF; rotate PI around Y so
        // visors/drills/headlights face local +Z (the bot's walk direction).
        let bot_mat = frame
            * Mat4::from_translation(Vec3::new(0.0, -0.45, 0.0))
            * Mat4::from_rotation_y(std::f32::consts::PI)
            * Mat4::from_scale(Vec3::new(sxz, sy, sxz));
        let depleted = b.is_depleted();
        let em = if depleted {
            let pulse = if colony.tick_count.is_multiple_of(2) {
                0.18
            } else {
                0.05
            };
            [pulse, 0.02, 0.01]
        } else if b.kind.harvests() && b.energy >= 120.0 {
            [
                strain_col[0] * 0.12,
                strain_col[1] * 0.12,
                strain_col[2] * 0.12,
            ]
        } else {
            [0.0; 3]
        };
        let inst_start = insts.len();
        push_model(&mut models, ModelId::for_bot(b.kind), bot_mat, tint, em);
        if underground {
            for (_, instance) in &mut models[model_start..] {
                instance.emissive[3] = 1.0;
            }
        }

        if !depleted {
            push_box_local(
                &mut insts,
                frame,
                [0.0, 0.56, 0.25],
                [0.13, 0.055, 0.05],
                [1.0, 0.96, 0.84],
                [1.0, 0.92, 0.65],
                1.10,
            );
        }

        // M28 visual speciation: high physical genes add readable anatomy.
        if b.genome.strength >= 1.25 {
            for side in [-1.0, 1.0] {
                push_box_local(
                    &mut insts,
                    frame,
                    [side * 0.34, 0.24, 0.0],
                    [0.20, 0.30, 0.42],
                    [0.88, 0.58, 0.18],
                    [0.0; 3],
                    0.0,
                );
            }
        }
        push_evolved_bot_visuals(&mut insts, b, frame);
        if b.kind == BotKind::DeepMiner && (underground || b.mining_accum > 0.01) {
            push_box_local(
                &mut insts,
                frame,
                [0.0, 0.24, 0.52],
                [0.09; 3],
                [1.0, 0.58, 0.12],
                [1.0, 0.95, 0.55],
                1.2,
            );
        }

        if b.mining_accum > 0.01
            && let Some(target) = b.target
        {
            let start = frame.transform_point3(Vec3::new(0.0, 0.42, 0.30));
            let end = crate::voxel::surface_pos_for(target, colony.world.height(target)) + offset
                + tile_normal(target) * 0.10;
            let delta = end - start;
            let beam_len = delta.length();
            if beam_len > 0.05 {
                let beam_frame = Mat4::from_translation((start + end) * 0.5)
                    * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(
                        Vec3::Y,
                        delta / beam_len,
                    )));
                push_box_local(
                    &mut insts,
                    beam_frame,
                    [0.0; 3],
                    [0.065, beam_len, 0.065],
                    [0.25, 1.35, 1.85],
                    [0.25, 1.35, 1.85],
                    1.0,
                );
            }
            push_box_local(
                &mut insts,
                Mat4::from_translation(end),
                [0.0; 3],
                [0.18; 3],
                [1.8, 1.1, 0.3],
                [1.8, 1.1, 0.3],
                1.0,
            );
        }

        // Carried resource blocks stacked overhead.
        if let Some((res, amt)) = b.carrying {
            let (col, em_c, ems, base_scale) = carried_look(res);
            let grow = if amt >= 2 { 1.15 } else { 1.0 };
            let scale = [
                base_scale[0] * grow,
                base_scale[1] * grow,
                base_scale[2] * grow,
            ];
            for i in 0..amt.max(1) {
                push_box_local(
                    &mut insts,
                    frame,
                    [0.0, 0.62 + i as f32 * 0.30, 0.0],
                    scale,
                    col,
                    em_c,
                    ems,
                );
            }
        }
        if b.carrying.is_none() && let Some((dm, amt)) = b.carrying_deep {
            let (col, em_c, ems, base_scale) = deep_mineral_look(dm);
            let grow = if amt >= 2 { 1.15 } else { 1.0 };
            let scale = [
                base_scale[0] * grow,
                base_scale[1] * grow,
                base_scale[2] * grow,
            ];
            for i in 0..amt.max(1) {
                push_box_local(
                    &mut insts,
                    frame,
                    [0.0, 0.62 + i as f32 * 0.30, 0.0],
                    scale,
                    col,
                    em_c,
                    ems,
                );
            }
        }
        // Low-battery beacon pip above stopped bots.
        if depleted {
            let pulse = if colony.tick_count.is_multiple_of(4) {
                1.0
            } else {
                0.5
            };
            push_box_local(
                &mut insts,
                frame,
                [0.0, 0.92, 0.0],
                [0.14, 0.14, 0.14],
                [1.0, 0.45, 0.15],
                [1.0, 0.35, 0.12],
                1.4 * pulse,
            );
        }
        // Active mining/hammering orbiting sparks.
        if b.mining_accum > 0.0 {
            let t = super::scene_time(colony);
            let tip = Vec3::new(0.32, 0.12, 0.34);
            for i in 0..2u32 {
                let ph = t * 7.0 + i as f32 * std::f32::consts::PI;
                let orbit = Vec3::new(ph.cos() * 0.14, ph.sin() * 0.08, ph.sin() * 0.14);
                let flick = (0.9 + 0.7 * (t * 9.0 + i as f32 * 1.7).sin()).max(0.15);
                push_box_local(
                    &mut insts,
                    frame,
                    [tip.x + orbit.x, tip.y + orbit.y, tip.z + orbit.z],
                    [0.07, 0.07, 0.07],
                    [1.0, 0.85, 0.45],
                    [1.0, 0.72, 0.3],
                    flick,
                );
            }
        }
        // Tunnel tracker pip when inside a bored mountain tunnel.
        if let Some(&floor_h) = colony.tunnels.get(&b.tile)
            && floor_h < colony.world.height(b.tile)
        {
            let pulse = if colony.tick_count.is_multiple_of(2) {
                1.0
            } else {
                0.55
            };
            push_box_local(
                &mut insts,
                frame,
                [0.0, 0.90, 0.0],
                [0.14, 0.14, 0.14],
                [0.45, 0.9, 1.0],
                [1.0, 0.72, 0.25],
                1.35 * pulse,
            );
        }
        if underground {
            for instance in &mut insts[inst_start..] {
                instance.emissive[3] = 1.0;
            }
            push_box_interior(
                &mut insts,
                frame,
                [0.0, 0.36, 0.35],
                [0.24, 0.20, 0.16],
                [1.0, 0.96, 0.72],
                [1.0, 0.82, 0.38],
                2.0,
            );
        }
    }

    // 4. Local Orbital Recon Satellites (planetary Observer Rockets) orbiting
    //    above the planet with twin golden solar wings & cyan ground scanner beam.
    let sat_t = super::scene_time(colony);
    for sat in 0..colony.recon_satellites {
        let dir = crate::sim::Colony::recon_satellite_dir(sat, colony.sim_seconds);
        let dir_next = crate::sim::Colony::recon_satellite_dir(sat, colony.sim_seconds + 0.05);
        let fwd = (dir_next - dir).normalize_or(Vec3::X);
        let right = dir.cross(fwd).normalize_or(Vec3::Z);
        let up = dir;
        let sat_pos = dir * (crate::voxel::PLANET_R + 13.5) + offset;
        let basis = Mat3::from_cols(right, up, fwd);
        let frame = Mat4::from_translation(sat_pos) * Mat4::from_mat3(basis);
        // Satellite core hull
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.0, 0.0],
            [0.75, 0.55, 1.05],
            [0.82, 0.88, 0.96],
            [0.25, 0.85, 1.0],
            0.35,
        );
        // Bright cyan sensor dish on top of the hull.
        push_box_local(
            &mut insts,
            frame,
            [0.0, 0.42, 0.0],
            [0.24, 0.24, 0.24],
            [0.45, 0.95, 1.0],
            [0.18, 0.92, 1.0],
            2.2,
        );
        // Twin golden solar panels
        push_box_local(
            &mut insts,
            frame,
            [1.65, 0.0, 0.0],
            [2.1, 0.08, 0.72],
            [0.95, 0.72, 0.22],
            [0.95, 0.70, 0.20],
            0.25,
        );
        push_box_local(
            &mut insts,
            frame,
            [-1.65, 0.0, 0.0],
            [2.1, 0.08, 0.72],
            [0.95, 0.72, 0.22],
            [0.95, 0.70, 0.20],
            0.25,
        );
        // Pulsing cyan ground scanner beam toward the planet surface
        let pulse = 0.75 + 0.35 * (sat_t * 5.0 + sat as f32 * 2.1).sin();
        push_box_local(
            &mut insts,
            frame,
            [0.0, -4.2, 0.0],
            [0.16, 7.6, 0.16],
            [0.20, 0.92, 1.0],
            [0.25, 0.95, 1.0],
            1.4 * pulse,
        );

        // Rotating eight-segment scan footprint tangent to the planet surface.
        let ground_radius = crate::voxel::PLANET_R
            + (crate::voxel::SEA_LEVEL as f32 + 1.4) * crate::voxel::LAYER_H;
        let ground_frame = Mat4::from_translation(dir * ground_radius + offset)
            * Mat4::from_mat3(basis);
        let scan_pulse = 0.85 + 0.15 * (sat_t * 3.0 + sat as f32).sin();
        for segment in 0..8u32 {
            let angle = sat_t * 0.7
                + sat as f32 * 0.4
                + segment as f32 * std::f32::consts::FRAC_PI_4;
            let center = [angle.cos() * 3.2, 0.03, angle.sin() * 3.2];
            let segment_frame = ground_frame
                * Mat4::from_translation(Vec3::from(center))
                * Mat4::from_rotation_y(-angle - std::f32::consts::FRAC_PI_2);
            push_box_local(
                &mut insts,
                segment_frame,
                [0.0; 3],
                [0.9, 0.06, 0.20],
                [0.18, 0.92, 1.0],
                [0.18, 0.92, 1.0],
                scan_pulse,
            );
        }
    }

    // 4. Roads, Bridges (sculpted Blender deck pads + connected procedural
    //    spans/piers/railings), Ramps, model tunnel arches, Blueprints & FX.
    for p in &colony.buildings {
        if !colony.is_tile_discovered(p.tile) {
            continue;
        }
        match p.kind {
            Building::Road => {
                let up = tile_normal(p.tile);
                let deck = road_deck_pos(colony, p.tile);
                let nb_ref = crate::voxel::step_tile(p.tile, 1, 0);
                let tw = if colony.is_tile_discovered(nb_ref) {
                    (road_deck_pos(colony, nb_ref) - deck).length()
                } else {
                    (nb_ref.normal() - up).length()
                        * (crate::voxel::PLANET_R
                            + crate::voxel::SEA_LEVEL as f32 * crate::voxel::LAYER_H)
                }
                .clamp(1.2, 2.2);
                let deck_frame = Mat4::from_translation(deck + offset)
                    * Mat4::from_mat3(Mat3::from_quat(Quat::from_rotation_arc(Vec3::Y, up)))
                    * Mat4::from_scale(Vec3::new(tw * 0.84, 1.0, tw * 0.84));
                let id = if road_is_elevated(colony, p.tile) {
                    ModelId::BridgeDeck
                } else {
                    ModelId::RoadTile
                };
                push_model(&mut models, id, deck_frame, [1.0; 3], [0.0; 3]);
                push_road_or_bridge(&mut insts, colony, p.tile, offset, &roads, &all_buildings);
            }
            Building::Ramp => push_ramp(&mut insts, colony, p.tile, offset),
            _ => {}
        }
    }
    push_tunnels_models(&mut insts, colony, offset, |id, mat| {
        push_model(&mut models, id, mat, [1.0; 3], [0.0; 3]);
    });
    push_blueprints(&mut insts, colony, offset, colony.tick_count);
    push_energy_arcs(&mut insts, colony, offset);
    push_rally_beacon(&mut insts, colony, offset);
    push_hover_drone_instances(&mut insts, colony, offset, time);
    push_hazard_shield_domes(&mut insts, colony, offset, time);
    push_underground_cutaway(&mut insts, colony, offset, time);
    insts.truncate(MAX_ENTITIES);
    (insts, models)
}

/// M32: optional logistics knowledge overlay. Three hover segments trace each
/// known bot's active arc; coverage rings mark every discovered energy hub.
pub fn build_logistics_overlay(colony: &Colony, offset: Vec3) -> Vec<EInst> {
    let mut out = Vec::new();
    for b in &colony.bots {
        if !colony.is_tile_discovered(b.tile) {
            continue;
        }
        let Some(target) = b.target else {
            continue;
        };
        if !colony.is_tile_discovered(target) {
            continue;
        }
        let color = if b.energy >= 35.0 && !b.is_depleted() {
            [0.18, 0.92, 0.85]
        } else {
            [1.0, 0.35, 0.15]
        };
        let n0 = b.tile.normal();
        let n1 = target.normal();
        let r0 = crate::voxel::surface_pos_for(b.tile, colony.world.height(b.tile)).length();
        let r1 = crate::voxel::surface_pos_for(target, colony.world.height(target)).length();
        for step in 1..=3 {
            let t = step as f32 / 4.0;
            let up = (n0 + (n1 - n0) * t).normalize_or(n0);
            let tangent = (n1 - n0 - up * (n1 - n0).dot(up)).normalize_or(Vec3::Z);
            let right = up.cross(tangent).normalize_or(Vec3::X);
            let forward = up.cross(right).normalize_or(tangent);
            let frame = Mat4::from_translation(up * (r0 + (r1 - r0) * t + 0.55) + offset)
                * Mat4::from_mat3(Mat3::from_cols(right, up, forward));
            push_box_local(
                &mut out,
                frame,
                [0.0; 3],
                [0.18, 0.055, 0.72],
                color,
                color,
                1.4,
            );
        }
    }
    for building in &colony.buildings {
        if !colony.is_tile_discovered(building.tile)
            || !matches!(
                building.kind,
                Building::ChargingStation | Building::ColonyCore | Building::CityHub
            )
        {
            continue;
        }
        let normal = building.tile.normal();
        let neighbor = crate::voxel::step_tile(building.tile, 1, 0).normal();
        let tangent = (neighbor - normal * neighbor.dot(normal)).normalize_or(Vec3::X);
        let bitangent = normal.cross(tangent).normalize_or(Vec3::Y);
        let radius = crate::voxel::surface_pos_for(building.tile, colony.world.height(building.tile))
            .length();
        let tile_width = (neighbor - normal).length() * radius;
        let angle = 5.8 * tile_width / radius;
        let segment_len = 2.0 * radius * angle.sin() * (std::f32::consts::PI / 16.0).sin() * 0.92;
        for segment in 0..16 {
            let a = segment as f32 * std::f32::consts::TAU / 16.0;
            let radial = tangent * a.cos() + bitangent * a.sin();
            let up = (normal * angle.cos() + radial * angle.sin()).normalize_or(normal);
            let around = -tangent * a.sin() + bitangent * a.cos();
            let right = up.cross(around).normalize_or(Vec3::X);
            let forward = up.cross(right).normalize_or(around);
            let frame = Mat4::from_translation(up * (radius + 0.45) + offset)
                * Mat4::from_mat3(Mat3::from_cols(right, up, forward));
            push_box_local(
                &mut out,
                frame,
                [0.0; 3],
                [0.10, 0.045, segment_len],
                [0.18, 0.92, 0.85],
                [0.18, 0.92, 0.85],
                1.35,
            );
        }
    }
    out
}

/// M20: pulsing cyan-gold ANCHOR ring on the pinned highway start tile
/// (Tool::Highway first click) — ground ring + 4 golden corner pins so the
/// player clearly sees where their point-to-point highway begins.
pub fn build_highway_anchor(
    colony: &Colony,
    tile: TileCoord,
    offset: Vec3,
    tick: u64,
) -> Vec<EInst> {
    let mut out: Vec<EInst> = Vec::new();
    if !colony.is_tile_discovered(tile) {
        return out;
    }
    let frame = tile_frame(colony, tile, 0.06, offset);
    let pulse = 0.7 + 0.5 * (tick as f32 * 0.5).sin();
    let cyan = [0.30, 0.85, 1.0];
    let gold = [1.0, 0.82, 0.25];
    // Pulsing cyan-gold ground ring.
    push_box_local(
        &mut out,
        frame,
        [0.0, 0.03, 0.0],
        [1.30, 0.07, 1.30],
        cyan,
        cyan,
        1.5 * pulse,
    );
    // 4 golden corner pins.
    for sx in [-0.55f32, 0.55] {
        for sz in [-0.55f32, 0.55] {
            push_box_local(
                &mut out,
                frame,
                [sx, 0.30, sz],
                [0.09, 0.50, 0.09],
                gold,
                gold,
                1.2 * pulse,
            );
        }
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// M22 Pass B: camera-centered 3D era weather. 72 lightweight instanced
/// particles distributed in an ~18-unit radius around `cam_focus_dir` at
/// surface radius `PLANET_R + 7.5`, looping smoothly with `time_secs`:
///   - BloomRain: slender diagonal falling cyan-white rain streaks;
///   - DeepFrost: swirling crisp snowflakes drifting down;
///   - SolarFlare: glowing golden-amber aurora / solar-mote ribbons rising;
///   - Temperate: 20 ultra-subtle warm drifting pollen/sunlight motes.
///
/// Skipped entirely when zoomed way out to deep space (`cam_dist > 140`).
pub fn build_era_weather(
    colony: &Colony,
    offset: Vec3,
    cam_focus_dir: Vec3,
    time_secs: f32,
    cam_dist: f32,
) -> Vec<EInst> {
    let mut out: Vec<EInst> = Vec::new();
    if cam_dist > 140.0 {
        return out;
    }
    use crate::sim::WorldEra;
    let up = cam_focus_dir.normalize_or(Vec3::Y);
    // Tangent basis around the camera focus direction.
    let t_right = if up.cross(Vec3::Z).length() > 0.01 {
        up.cross(Vec3::Z).normalize()
    } else {
        Vec3::X
    };
    let t_fwd = if up.cross(Vec3::X).length() > 0.01 {
        up.cross(Vec3::X).normalize()
    } else {
        Vec3::Z
    };
    let anchor = up * (crate::voxel::PLANET_R + 7.5);
    // Shared per-particle scatter (deterministic hash i = 0..72; radius
    // 2..9 keeps every particle inside the ~18-unit weather cell).
    let scatter = |i: u32, salt: u64| -> (f32, f32) {
        let a = spark_rand(i as u64, salt) * std::f32::consts::TAU;
        let r = 2.0 + spark_rand(i as u64, salt + 1) * 7.0;
        (a.cos() * r, a.sin() * r)
    };
    match colony.era {
        WorldEra::BloomRain => {
            for i in 0..72u32 {
                // Brisk fall: +12 -> 0 over ~2.6s, looping with per-particle
                // phase + gentle sideways sway.
                let phase = spark_rand(i as u64, 3);
                let cycle = (time_secs / 2.6 + phase).rem_euclid(1.0);
                let alt = 12.0 * (1.0 - cycle);
                let sway = (time_secs * 0.6 + i as f32 * 0.7).sin() * 0.35;
                let (dx, dz) = scatter(i, 4);
                let pos = anchor + t_right * (dx + sway) + t_fwd * dz + up * alt;
                // Slender diagonal streak: tangent frame tilted ~18 deg.
                let basis = Mat3::from_cols(t_right, up, t_fwd);
                let frame = Mat4::from_translation(pos + offset)
                    * Mat4::from_mat3(basis)
                    * Mat4::from_rotation_z(0.32);
                push_box_local(
                    &mut out,
                    frame,
                    [0.0, 0.0, 0.0],
                    [0.035, 0.65, 0.035],
                    [0.55, 0.85, 1.0],
                    [0.55, 0.85, 1.0],
                    0.45,
                );
            }
        }
        WorldEra::DeepFrost => {
            for i in 0..72u32 {
                // Gentle swirl down: +11 -> 0 over ~6s with sin/cos swirl.
                let phase = spark_rand(i as u64, 3);
                let cycle = (time_secs / 6.0 + phase).rem_euclid(1.0);
                let alt = 11.0 * (1.0 - cycle);
                let swirl_x = (time_secs * 0.8 + i as f32).sin() * 0.7;
                let swirl_z = (time_secs * 0.7 + i as f32 * 1.3).cos() * 0.7;
                let (dx, dz) = scatter(i, 4);
                let pos = anchor + t_right * (dx + swirl_x) + t_fwd * (dz + swirl_z) + up * alt;
                let frame = Mat4::from_translation(pos + offset);
                push_box_local(
                    &mut out,
                    frame,
                    [0.0, 0.0, 0.0],
                    [0.10, 0.10, 0.10],
                    [0.92, 0.97, 1.0],
                    [0.92, 0.97, 1.0],
                    0.35,
                );
            }
        }
        WorldEra::SolarFlare => {
            for i in 0..72u32 {
                // Rising shimmering aurora motes at altitude +4..+13 (~5s).
                let phase = spark_rand(i as u64, 3);
                let cycle = (time_secs / 5.0 + phase).rem_euclid(1.0);
                let alt = 4.0 + 9.0 * cycle;
                let (dx, dz) = scatter(i, 4);
                let pos = anchor + t_right * dx + t_fwd * dz + up * alt;
                // Ribbon: long along local X, slow yaw spin for shimmer.
                let spin = time_secs * 0.5 + i as f32 * 0.9;
                let basis = Mat3::from_cols(
                    t_right * spin.cos() + t_fwd * spin.sin(),
                    up,
                    t_fwd * spin.cos() - t_right * spin.sin(),
                );
                let shimmer = 0.7 + 0.3 * (time_secs * 3.0 + i as f32).sin();
                let frame = Mat4::from_translation(pos + offset) * Mat4::from_mat3(basis);
                push_box_local(
                    &mut out,
                    frame,
                    [0.0, 0.0, 0.0],
                    [0.42, 0.07, 0.12],
                    [1.0, 0.78, 0.28],
                    [1.0, 0.78, 0.28],
                    1.65 * shimmer,
                );
            }
        }
        WorldEra::Temperate => {
            use crate::voxel::PlanetTheme;
            match colony.world.theme {
                PlanetTheme::VolcanicIron => {
                    for i in 0..28u32 {
                        let phase = spark_rand(i as u64, 3);
                        let cycle = (time_secs / 4.0 + phase).rem_euclid(1.0);
                        let (dx, dz) = scatter(i, 4);
                        let sway = (time_secs * 0.7 + i as f32).sin() * 0.35;
                        let pos = anchor + t_right * (dx + sway) + t_fwd * dz + up * (0.2 + cycle * 9.0);
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.09; 3],
                            [1.6, 0.5, 0.08],
                            [1.6, 0.5, 0.08],
                            1.0,
                        );
                    }
                    for i in 28..40u32 {
                        let phase = spark_rand(i as u64, 3);
                        let (dx, dz) = scatter(i, 4);
                        let drift = (time_secs * 0.25 + i as f32).sin() * 0.8;
                        let pos = anchor + t_right * (dx + drift) + t_fwd * dz + up * (1.0 + phase * 6.0);
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.07; 3],
                            [0.18, 0.16, 0.17],
                            [0.0; 3],
                            0.0,
                        );
                    }
                }
                PlanetTheme::FrozenAlpine => {
                    for i in 0..32u32 {
                        let phase = spark_rand(i as u64, 3);
                        let cycle = (time_secs / 6.0 + phase).rem_euclid(1.0);
                        let (dx, dz) = scatter(i, 4);
                        let sway = (time_secs * 0.6 + i as f32 * 0.7).sin() * 0.6;
                        let pos = anchor + t_right * (dx + sway) + t_fwd * dz + up * (12.0 * (1.0 - cycle));
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.10; 3],
                            [0.92, 0.97, 1.0],
                            [0.92, 0.97, 1.0],
                            0.35,
                        );
                    }
                }
                PlanetTheme::AetherDesert => {
                    for i in 0..24u32 {
                        let phase = spark_rand(i as u64, 3);
                        let cycle = (time_secs / 5.0 + phase).rem_euclid(1.0);
                        let (dx, dz) = scatter(i, 4);
                        let pos = anchor + t_right * (dx + (cycle - 0.5) * 5.0) + t_fwd * dz + up * (1.0 + phase * 5.0);
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.07, 0.045, 0.07],
                            [0.65, 0.46, 0.26],
                            [0.65, 0.46, 0.26],
                            0.25,
                        );
                    }
                    for i in 24..34u32 {
                        let phase = spark_rand(i as u64, 3);
                        let (dx, dz) = scatter(i, 4);
                        let drift = (time_secs * 0.5 + i as f32).sin() * 0.7;
                        let pos = anchor + t_right * (dx + drift) + t_fwd * dz + up * (1.0 + phase * 6.0);
                        let shimmer = 0.65 + 0.35 * (time_secs * 4.0 + i as f32).sin();
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.08; 3],
                            [0.20, 0.85, 1.0],
                            [0.20, 0.85, 1.0],
                            0.9 * shimmer,
                        );
                    }
                }
                PlanetTheme::Archipelago | PlanetTheme::Terran => {
                    let count = if colony.world.theme == PlanetTheme::Archipelago { 18 } else { 20 };
                    for i in 0..count {
                        let phase = spark_rand(i as u64, 3);
                        let alt = 2.0 + phase * 6.0 + (time_secs * 0.4 + i as f32).sin() * 0.5;
                        let drift = (time_secs * 0.3 + i as f32 * 0.8).sin() * 1.2;
                        let (dx, dz) = scatter(i, 4);
                        let pos = anchor + t_right * (dx + drift) + t_fwd * dz + up * alt;
                        let coastal = colony.world.theme == PlanetTheme::Archipelago;
                        let color = if coastal { [0.70, 0.95, 1.0] } else { [1.0, 0.92, 0.62] };
                        push_box_local(
                            &mut out,
                            Mat4::from_translation(pos + offset),
                            [0.0; 3],
                            [0.05; 3],
                            color,
                            color,
                            if coastal { 0.55 } else { 0.25 },
                        );
                    }
                }
            }
        }
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// M22 Pass B: live highway hover preview frames along every planned
/// `(tile, kind)` pair — crisp glowing translucent-feel bars so the player
/// sees the EXACT bridges, cuts, ramps & tunnels BEFORE clicking the
/// destination: electric cyan-emerald for Road/Ramp, warm gold for
/// Cut/Fill, bright sky-violet for Tunnel, with a subtle pulse.
pub fn build_highway_preview(
    colony: &Colony,
    preview: &[(TileCoord, BlueprintKind)],
    offset: Vec3,
) -> Vec<EInst> {
    let mut out: Vec<EInst> = Vec::new();
    let pulse = 0.75 + 0.25 * (super::scene_time(colony) * 2.0).sin();
    for &(tile, kind) in preview {
        if !colony.is_tile_discovered(tile) {
            continue;
        }
        let (col, em): ([f32; 3], [f32; 3]) = match kind {
            BlueprintKind::Road { .. } | BlueprintKind::Ramp => {
                ([0.30, 0.90, 1.0], [0.25, 0.92, 0.65])
            }
            BlueprintKind::Cut { .. } | BlueprintKind::Fill { .. } => {
                ([1.0, 0.78, 0.25], [1.0, 0.72, 0.15])
            }
            BlueprintKind::Tunnel { .. } => ([0.62, 0.55, 1.0], [0.78, 0.45, 1.0]),
            BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. } => {
                ([0.30, 0.78, 1.0], [0.30, 0.78, 1.0])
            }
        };
        let frame = tile_frame(colony, tile, 0.0, offset);
        // Ground preview pad + 4 short corner ticks (cheap & readable).
        push_box_local(
            &mut out,
            frame,
            [0.0, 0.035, 0.0],
            [1.05, 0.07, 1.05],
            col,
            em,
            0.9 * pulse,
        );
        for sx in [-0.48f32, 0.48] {
            for sz in [-0.48f32, 0.48] {
                push_box_local(
                    &mut out,
                    frame,
                    [sx, 0.18, sz],
                    [0.06, 0.30, 0.06],
                    col,
                    em,
                    1.1 * pulse,
                );
            }
        }
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// M13: bright pulsing GOLDEN corner-bracket ring around the selected
/// building: ground halo + 4 corner posts + top bracket arms, pulsing with
/// `tick`. Returns the instance list (empty when no selection).
pub fn build_selection_ring(
    colony: &Colony,
    tile: TileCoord,
    offset: Vec3,
    tick: u64,
) -> Vec<EInst> {
    let mut out: Vec<EInst> = Vec::new();
    if !colony.is_tile_discovered(tile) {
        return out;
    }
    let frame = tile_frame(colony, tile, 0.10, offset);
    let pulse = 0.85 + 0.45 * (tick as f32 * 0.35).sin();
    let gold = [1.0, 0.82, 0.25];
    let e = 0.56; // corner offset (half tile + margin)
    // Ground halo ring.
    push_box_local(
        &mut out,
        frame,
        [0.0, 0.02, 0.0],
        [1.34, 0.05, 1.34],
        gold,
        gold,
        0.9 * pulse,
    );
    // Corner posts + bracket arms toward the tile centre.
    for sx in [-e, e] {
        for sz in [-e, e] {
            push_box_local(
                &mut out,
                frame,
                [sx, 0.30, sz],
                [0.08, 0.55, 0.08],
                gold,
                gold,
                1.1 * pulse,
            );
            push_box_local(
                &mut out,
                frame,
                [sx * 0.5, 0.56, sz],
                [e, 0.07, 0.07],
                gold,
                gold,
                1.1 * pulse,
            );
            push_box_local(
                &mut out,
                frame,
                [sx, 0.56, sz * 0.5],
                [0.07, 0.07, e],
                gold,
                gold,
                1.1 * pulse,
            );
        }
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// M49: floating magenta-cyan halos for bots matching the pinned strain.
pub fn build_pinned_strain_halos(
    colony: &Colony,
    pinned_strain: &str,
    offset: Vec3,
    time: f32,
) -> Vec<EInst> {
    let mut out = Vec::new();
    let roads: std::collections::HashSet<TileCoord> =
        crate::sim::buildings::road_tiles(&colony.buildings)
            .into_iter()
            .filter(|tile| colony.is_tile_discovered(*tile))
            .collect();
    let pulse = 0.8 + 0.2 * (time * 4.0).sin();
    let halo_y = 1.12 + 0.08 * (time * 4.0).sin();
    let magenta = [1.0, 0.25, 0.92];
    let cyan = [0.45, 0.95, 1.0];

    for bot in &colony.bots {
        if out.len() >= MAX_ENTITIES {
            break;
        }
        if !colony.is_tile_discovered(bot.tile) {
            continue;
        }
        let raw_name = bot.genome.species_name();
        if pinned_strain != raw_name && colony.display_species_name(raw_name) != pinned_strain {
            continue;
        }
        let frame = bot_visual_frame(colony, bot, offset, &roads);
        let point = |segment: u32| {
            let angle = segment as f32 * std::f32::consts::FRAC_PI_2;
            frame.transform_point3(Vec3::new(
                0.48 * angle.cos(),
                halo_y,
                0.48 * angle.sin(),
            ))
        };
        for segment in 0..4u32 {
            let a0 = point(segment);
            let a1 = point(segment + 1);
            let segment_frame = span_frame(
                (a0 + a1) * 0.5,
                a1 - a0,
                tile_normal(bot.tile),
                Vec3::ZERO,
            );
            push_box_local(
                &mut out,
                segment_frame,
                [0.0; 3],
                [0.055, 0.055, (a1 - a0).length()],
                magenta,
                magenta,
                1.25 * pulse,
            );
        }
        push_box_local(
            &mut out,
            frame
                * Mat4::from_translation(Vec3::new(0.0, 1.48, 0.0))
                * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4)
                * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4),
            [0.0; 3],
            [0.14; 3],
            cyan,
            cyan,
            1.3,
        );
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// Pulsing 3D action beacon: glowing ground ring + vertical light pillar,
/// color-coded by FeedKind, pulsing and fading with age.
pub fn build_beacon_instances(
    beacons: &[ActionBeacon],
    colony: &Colony,
    offset: Vec3,
    tick: u64,
) -> Vec<EInst> {
    use crate::sim::actions::BEACON_LIFE_TICKS;
    let mut out: Vec<EInst> = Vec::new();
    for b in beacons {
        if !colony.is_tile_discovered(b.tile) {
            continue;
        }
        let age = tick.saturating_sub(b.born_tick) as f32;
        let k = (1.0 - age / BEACON_LIFE_TICKS as f32).clamp(0.0, 1.0);
        if k <= 0.0 {
            continue;
        }
        let pulse = 0.65 + 0.35 * (tick as f32 * 0.45).sin();
        let glow = k * pulse;
        let frame = tile_frame(colony, b.tile, 0.06, offset);
        let col = match b.kind {
            FeedKind::Build => [1.0, 0.8, 0.25],
            FeedKind::Bot => [0.3, 0.85, 1.0],
            FeedKind::Road => [0.5, 0.6, 0.9],
            FeedKind::Tech => [0.75, 0.5, 1.0],
        };
        // Ground ring (flat wide box).
        push_box_local(
            &mut out,
            frame,
            [0.0, 0.0, 0.0],
            [1.7, 0.1, 1.7],
            col,
            col,
            glow * 1.6,
        );
        // Vertical light pillar.
        push_box_local(
            &mut out,
            frame,
            [0.0, 1.5, 0.0],
            [0.14, 3.0, 0.14],
            col,
            col,
            glow * 2.0,
        );
        // Bright cap.
        push_box_local(
            &mut out,
            frame,
            [0.0, 3.1, 0.0],
            [0.3, 0.3, 0.3],
            col,
            col,
            glow * 2.4,
        );
    }
    out.truncate(MAX_ENTITIES);
    out
}

/// One harvest spark particle (voxel-local frame; rendered as a tiny glowing
/// cube). Analytic motion: `pos + vel * age`, killed after `SPARK_LIFE`.
pub struct Spark {
    pub pos: Vec3,
    pub vel: Vec3,
    pub birth: f32,
}

pub const SPARK_LIFE: f32 = 0.9;

/// Deterministic pseudo-random from an integer (spark velocity scatter).
pub fn spark_rand(seed: u64, salt: u64) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    ((x.wrapping_mul(0x94D0_49BB_1331_11EB) ^ (x >> 31)) as u32) as f32 / (u32::MAX as f32)
}

/// M11 brush ghost: the glowing oriented footprint under the mouse.
#[derive(Clone, Debug)]
pub struct GhostBox {
    pub cells: Vec<TileCoord>,
    pub color: [f32; 3],
    pub emissive: [f32; 3],
    pub emissive_scale: f32,
}

/// FX instances: harvest sparks (recent bursts, deterministic on `time`),
/// the oriented brush ghost, and the pulsing action beacons.
pub fn build_fx_instances(
    colony: &Colony,
    offset: Vec3,
    time: f32,
    sparks: &[Spark],
    ghost: Option<&GhostBox>,
    beacons: &[ActionBeacon],
    tick: u64,
) -> Vec<EInst> {
    let mut out: Vec<EInst> = Vec::new();
    // Harvest sparks: glowing orange/white debris cubes fading out.
    for (i, s) in sparks.iter().enumerate() {
        let age = (time - s.birth).max(0.0);
        if age > SPARK_LIFE {
            continue;
        }
        let k = 1.0 - age / SPARK_LIFE;
        let p = s.pos + s.vel * age + Vec3::Y * (-2.2 * age * age); // gravity arc
        let scale = 0.05 + 0.09 * k;
        push_box_local(
            &mut out,
            Mat4::from_translation(offset),
            [p.x, p.y, p.z],
            [scale, scale, scale],
            [1.0, 0.85, 0.45],
            [1.0, 0.7, 0.3],
            1.2 + 1.6 * k + spark_rand(i as u64, 7) * 0.4,
        );
    }
    // Oriented brush ghost: one glowing edge frame per footprint tile.
    if let Some(g) = ghost {
        let e = 0.53; // half-edge of the 1.06 frame box
        let th = 0.055; // tube thickness
        for cell in &g.cells {
            if !colony.is_tile_discovered(*cell) {
                continue;
            }
            let frame = tile_frame(colony, *cell, 0.55, offset);
            for a in [-e, e] {
                for b in [-e, e] {
                    // 4 edges along X, Y, Z at the frame's corners (local).
                    push_box_local(
                        &mut out,
                        frame,
                        [0.0, a, b],
                        [1.06, th, th],
                        g.color,
                        g.emissive,
                        g.emissive_scale,
                    );
                    push_box_local(
                        &mut out,
                        frame,
                        [a, 0.0, b],
                        [th, 1.06, th],
                        g.color,
                        g.emissive,
                        g.emissive_scale,
                    );
                    push_box_local(
                        &mut out,
                        frame,
                        [a, b, 0.0],
                        [th, th, 1.06],
                        g.color,
                        g.emissive,
                        g.emissive_scale,
                    );
                }
            }
        }
    }
    // M30 orbital drop pods: cyan capsule + orange re-entry tail, then a
    // golden twelve-segment touchdown shock ring.
    for pod in &colony.drop_pods {
        if !colony.is_tile_discovered(pod.tile) {
            continue;
        }
        let elapsed = colony.tick_count.saturating_sub(pod.start_tick) as f32;
        let frame = tile_frame(colony, pod.tile, 0.08, offset);
        if elapsed <= 30.0 {
            let t = elapsed / 30.0;
            let alt = 36.0 * (1.0 - t * t);
            push_box_local(
                &mut out,
                frame,
                [0.0, alt, 0.0],
                [0.55, 1.15, 0.55],
                [0.38, 0.82, 0.92],
                [0.25, 1.10, 1.55],
                1.0,
            );
            for i in 0..5 {
                let fade = 1.0 - i as f32 / 6.0;
                push_box_local(
                    &mut out,
                    frame,
                    [0.0, alt + 0.85 + i as f32 * 0.46, 0.0],
                    [0.24; 3],
                    [1.0, 0.58, 0.12],
                    [2.0, 0.85, 0.15],
                    fade,
                );
            }
        } else if elapsed <= 48.0 {
            let burst = (elapsed - 30.0) / 18.0;
            let radius = 1.0 + burst * 4.5;
            let up = tile_normal(pod.tile);
            let right = up.cross(Vec3::Z).normalize_or(Vec3::X);
            let forward = up.cross(right).normalize();
            let base = crate::voxel::surface_pos_for(pod.tile, colony.world.height(pod.tile))
                + up * 0.12
                + offset;
            for segment in 0..12 {
                let a0 = segment as f32 * std::f32::consts::TAU / 12.0;
                let a1 = (segment + 1) as f32 * std::f32::consts::TAU / 12.0;
                let p0 = base + right * (radius * a0.cos()) + forward * (radius * a0.sin());
                let p1 = base + right * (radius * a1.cos()) + forward * (radius * a1.sin());
                let ring_frame = span_frame((p0 + p1) * 0.5, p1 - p0, up, Vec3::ZERO);
                push_box_local(
                    &mut out,
                    ring_frame,
                    [0.0; 3],
                    [0.16, 0.12, (p1 - p0).length() + 0.10],
                    [1.0, 0.72, 0.24],
                    [1.0, 0.68, 0.20],
                    (1.0 - burst) * 2.4,
                );
            }
        }
    }

    // M30 blueprint welding: three deterministic amber-cyan sparks whenever
    // a bot is close enough to work the discovered construction site.
    for bp in &colony.blueprints {
        if !colony.is_tile_discovered(bp.tile)
            || !colony
                .bots
                .iter()
                .any(|bot| crate::sim::pathfinding::heuristic(bot.tile, bp.tile) <= 2)
        {
            continue;
        }
        let frame = tile_frame(colony, bp.tile, 0.12, offset);
        for i in 0..3u64 {
            let flicker = 0.75 + 0.25 * (time * 17.0 + i as f32 * 2.1).sin();
            let rise = (time * 2.4 + i as f32 * 0.31).fract();
            push_box_local(
                &mut out,
                frame,
                [
                    (spark_rand(bp.tile.u as u64, i) - 0.5) * 0.55,
                    0.18 + rise * 0.42,
                    (spark_rand(bp.tile.v as u64, i + 9) - 0.5) * 0.55,
                ],
                [0.11; 3],
                [1.0, 0.82, 0.36],
                [1.6, 1.0, 0.3],
                flicker,
            );
        }
    }
    // M29 god-power shockwaves: 16 glowing segments follow the sphere surface.
    for &(center, power, cast_tick) in &colony.god_vfx {
        if !colony.is_tile_discovered(center) {
            continue;
        }
        let age = (colony.tick_count.saturating_sub(cast_tick) as f32 / 36.0).clamp(0.0, 1.0);
        let radius = 8.5 * age + 1.2;
        let up = tile_normal(center);
        let right = up.cross(Vec3::Z).normalize_or(Vec3::X);
        let forward = up.cross(right).normalize();
        let ring_radius = crate::voxel::PLANET_R
            + colony.world.height(center) as f32 * crate::voxel::LAYER_H
            + 0.35;
        let angular_radius = radius / crate::voxel::PLANET_R;
        let point = |angle: f32| {
            let tangent = right * angle.cos() + forward * angle.sin();
            (up * angular_radius.cos() + tangent * angular_radius.sin()).normalize()
                * ring_radius
        };
        let color = power.color();
        for segment in 0..16 {
            let a0 = segment as f32 * std::f32::consts::TAU / 16.0;
            let a1 = (segment + 1) as f32 * std::f32::consts::TAU / 16.0;
            let p0 = point(a0);
            let p1 = point(a1);
            let frame = span_frame((p0 + p1) * 0.5, p1 - p0, up, offset);
            push_box_local(
                &mut out,
                frame,
                [0.0; 3],
                [0.12, 0.10, (p1 - p0).length() + 0.12],
                color,
                color,
                (1.0 - age) * 2.2,
            );
        }
        // M30 signature 3D effects beyond the shared shockwave ring.
        let local_frame = tile_frame(colony, center, 0.18, offset);
        match power {
            GodPower::OverchargeAura => {
                for i in 0..6 {
                    let angle = i as f32 * std::f32::consts::TAU / 6.0;
                    push_box_local(
                        &mut out,
                        local_frame,
                        [(2.2 + age) * angle.cos(), 1.9 * (1.0 - age), (2.2 + age) * angle.sin()],
                        [0.12, 3.8 * (1.0 - age), 0.12],
                        [0.20, 0.92, 1.0],
                        [0.20, 1.10, 1.35],
                        1.2 + 0.5 * (time * 12.0 + i as f32).sin(),
                    );
                }
            }
            GodPower::TerraformBurst => {
                for i in 0..8 {
                    let angle = i as f32 * std::f32::consts::TAU / 8.0;
                    push_box_local(
                        &mut out,
                        local_frame,
                        [
                            (1.0 + age * 2.8) * angle.cos(),
                            0.25 + age * 4.5 + i as f32 * 0.06,
                            (1.0 + age * 2.8) * angle.sin(),
                        ],
                        [0.32; 3],
                        [1.0, 0.78, 0.25],
                        [1.0, 0.72, 0.20],
                        (1.0 - age) * 1.8,
                    );
                }
            }
            GodPower::AetherBloom => {
                for i in 0..6 {
                    let angle = i as f32 * std::f32::consts::TAU / 6.0;
                    push_box_local(
                        &mut out,
                        local_frame,
                        [2.0 * angle.cos(), 1.6 * (1.0 - age * 0.5), 2.0 * angle.sin()],
                        [0.24, 3.2 * (1.0 - age * 0.5), 0.24],
                        [0.20, 0.98, 0.62],
                        [0.18, 1.20, 0.88],
                        (1.0 - age) * 2.0,
                    );
                }
            }
            GodPower::MutationPulse => {
                for i in 0..12 {
                    for strand in 0..2 {
                        let direction = if strand == 0 { 1.0 } else { -1.0 };
                        let angle = i as f32 * std::f32::consts::TAU / 12.0
                            + strand as f32 * std::f32::consts::PI
                            + direction * (time * 2.5 + age * 4.0);
                        let radius = 1.15 + age * 0.45;
                        let color = if strand == 0 { [0.82, 0.35, 1.0] } else { [1.0, 0.76, 0.24] };
                        push_box_local(
                            &mut out,
                            local_frame,
                            [
                                radius * angle.cos(),
                                age * 6.5 + strand as f32 * 0.12,
                                radius * angle.sin(),
                            ],
                            [0.22; 3],
                            color,
                            color,
                            (1.0 - age) * 2.2,
                        );
                    }
                }
            }
            GodPower::ClimateHarmony => {
                for i in 0..10 {
                    let angle = i as f32 * std::f32::consts::TAU / 10.0;
                    let radius = 1.5 + age * 3.0;
                    push_box_local(
                        &mut out,
                        local_frame,
                        [
                            radius * angle.cos(),
                            1.8 + age * 5.0 + i as f32 * 0.08,
                            radius * angle.sin(),
                        ],
                        [0.18; 3],
                        [0.35, 0.95, 0.85],
                        [0.25, 1.20, 1.05],
                        (1.0 - age) * 2.0,
                    );
                }
            }
        }
    }
    // Pulsing action beacons.
    out.extend(build_beacon_instances(beacons, colony, offset, tick));
    out.truncate(MAX_ENTITIES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Colony;
    use crate::sim::bot::Bot;
    use crate::sim::buildings::Placed;
    use crate::voxel::step_tile;

    fn colony_with(kind: Building) -> Colony {
        let mut c = Colony::new(7);
        let tile = step_tile(c.core_tile, 6, 0);
        c.buildings.push(Placed { kind, tile });
        c
    }

    fn emissive_count(insts: &[EInst]) -> usize {
        insts
            .iter()
            .filter(|i| i.emissive.iter().any(|&v| v > 0.0))
            .count()
    }

    fn max_scale_y(insts: &[EInst]) -> f32 {
        insts
            .iter()
            .map(|i| i.model.col(1).truncate().length())
            .fold(0.0f32, f32::max)
    }

    #[test]
    fn orbital_megastructures_emit_finite_3d_instances() {
        let mut c = Colony::new(7);
        let mut none = Vec::new();
        push_orbital_megastructures(&mut none, &c, Vec3::ZERO, 1.25);
        assert!(none.is_empty());

        for kind in crate::sim::OrbitalMegastructure::ALL {
            c.orbital_megastructures = kind.bit();
            let mut instances = Vec::new();
            push_orbital_megastructures(&mut instances, &c, Vec3::ZERO, 1.25);
            assert!(!instances.is_empty(), "missing visuals for {kind:?}");
            for instance in instances {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
                assert!(instance.color.iter().all(|v| v.is_finite()));
                assert!(instance.emissive.iter().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn scene_instances_perf_smoke_60_bots() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.discovered.fill(255);
        for i in 0..40 {
            let tile = step_tile(c.core_tile, i % 7 - 3, i / 7 - 2);
            let kind = if i < 2 { Building::MineShaft } else { Building::WoodStorage };
            c.buildings.push(Placed { kind, tile });
        }
        for i in 0usize..60 {
            let kind = [BotKind::Miner, BotKind::Hauler, BotKind::Researcher, BotKind::DeepMiner]
                [i % 4];
            c.bots.push(Bot::spawn(
                i as u32,
                kind,
                step_tile(c.core_tile, (i % 10 - 5) as i32, (i / 10 - 2) as i32),
                1,
                1,
                crate::sim::bot::BotGenome::random_starter(7, i),
                0,
            ));
        }

        let mut total = std::time::Duration::ZERO;
        for _ in 0..10 {
            let started = std::time::Instant::now();
            let (insts, models) = build_scene_instances(&c, Vec3::ZERO, true);
            total += started.elapsed();
            assert!(!insts.is_empty() || !models.is_empty());
            for instance in insts.iter().chain(models.iter().map(|(_, instance)| instance)) {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
            }
        }
        let avg_ms = total.as_secs_f64() * 1000.0 / 10.0;
        eprintln!("scene_instances average: {avg_ms:.3} ms");
        assert!(avg_ms < 25.0, "average {avg_ms:.3} ms exceeded 25 ms");
    }

    #[test]
    fn new_deep_mining_and_landmark_models_emit_on_model_path() {
        use crate::render::models::ModelId;
        use crate::voxel::{BiomeLandmark, LandmarkKind};

        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.discovered.fill(255);
        c.buildings.push(Placed {
            kind: Building::MineShaft,
            tile: step_tile(c.core_tile, 2, 0),
        });
        c.bots.push(Bot::spawn(
            0,
            BotKind::DeepMiner,
            step_tile(c.core_tile, 3, 0),
            0,
            1,
            crate::sim::bot::BotGenome::random_starter(7, 0),
            0,
        ));
        let kinds = [
            LandmarkKind::HeartwoodGrove,
            LandmarkKind::GeothermalVent,
            LandmarkKind::AncientMonolith,
            LandmarkKind::CrystallineRidge,
            LandmarkKind::TidalBeacon,
        ];
        c.world.landmarks = kinds
            .into_iter()
            .enumerate()
            .map(|(i, kind)| BiomeLandmark {
                tile: step_tile(c.core_tile, 4, i as i32),
                kind,
            })
            .collect();

        let (_, models) = build_scene_instances(&c, Vec3::ZERO, true);
        for expected in [
            ModelId::MineShaft,
            ModelId::BotDeepMiner,
            ModelId::LandmarkHeartwood,
            ModelId::LandmarkGeothermal,
            ModelId::LandmarkMonolith,
            ModelId::LandmarkCrystalRidge,
            ModelId::LandmarkTidalBeacon,
        ] {
            assert!(
                models.iter().any(|(id, _)| *id == expected),
                "missing model {expected:?}"
            );
        }

        let (procedural, fallback_models) = build_scene_instances(&c, Vec3::ZERO, false);
        assert!(fallback_models.is_empty());
        assert!(!procedural.is_empty());
    }

    #[test]
    fn cutaway_modes_emit_finite_underground_chambers_shafts_lanterns_and_core() {
        use crate::voxel::{CutawayMode, UndergroundCell};

        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.discovered.fill(255);
        let shaft = step_tile(c.core_tile, 2, 0);
        c.buildings.push(Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });
        for (depth, lantern) in [(1, true), (2, false), (5, true)] {
            c.world.underground.overrides.insert(
                (shaft, depth),
                UndergroundCell::Excavated { lantern },
            );
        }
        c.dig_orders.push(crate::sim::buildings::DigOrder {
            tile: shaft,
            depth: 2,
        });
        let mut miner = Bot::spawn(
            0,
            BotKind::DeepMiner,
            shaft,
            4,
            1,
            crate::sim::bot::BotGenome::random_starter(7, 0),
            0,
        );
        miner.depth = 2;
        miner.prev_depth = 2;
        c.bots.push(miner);

        let mut counts = |mode| {
            c.world.cutaway_mode = mode;
            let entity = build_entity_instances(&c, Vec3::ZERO);
            let (scene, models) = build_scene_instances(&c, Vec3::ZERO, true);
            for instance in entity.iter().chain(&scene) {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
            }
            for (_, instance) in &models {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
            }
            (entity.len(), scene.len() + models.len())
        };

        let off = counts(CutawayMode::Off);
        let crust = counts(CutawayMode::Crust);
        let mantle = counts(CutawayMode::Mantle);
        let core = counts(CutawayMode::CoreXRay);
        assert!(off.0 > 0 && off.1 > 0, "missing Off baseline: {off:?}");
        assert!(crust.0 > off.0 && crust.1 > off.1, "Crust: {crust:?} > {off:?}");
        assert!(
            mantle.0 > crust.0 && mantle.1 > crust.1,
            "Mantle: {mantle:?} > {crust:?}"
        );
        assert!(
            core.0 > crust.0 && core.1 > crust.1,
            "CoreXRay: {core:?} > {crust:?}"
        );
        assert_eq!(CutawayMode::ALL.len(), 4);
    }

    #[test]
    fn cutaway_strata_cross_section_emits_layered_blocks_when_active() {
        use crate::voxel::CutawayMode;

        let mut c = Colony::new(7);
        let mut counts = |mode| {
            c.world.cutaway_mode = mode;
            let mut insts = Vec::new();
            push_cutaway_strata_cross_section(&mut insts, &c, Vec3::ZERO, Vec3::ZERO);
            for instance in &insts {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
            }
            insts.len()
        };

        assert_eq!(counts(CutawayMode::Off), 0);
        let crust = counts(CutawayMode::Crust);
        let mantle = counts(CutawayMode::Mantle);
        let core = counts(CutawayMode::CoreXRay);
        assert!(crust < mantle && mantle < core, "{crust}, {mantle}, {core}");
    }

    #[test]
    fn core_tunnels_emit_finite_boring_and_maglev_instances() {
        use crate::voxel::{CutawayMode, Face};

        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.dig_orders.clear();
        c.discovered.fill(255);
        let shaft_a = step_tile(c.core_tile, 2, 0);
        let shaft_b = TileCoord::new(Face::NegY, 32, 32);
        for tile in [shaft_a, shaft_b] {
            c.buildings.push(Placed {
                kind: Building::MineShaft,
                tile,
            });
        }
        c.world.cutaway_mode = CutawayMode::CoreXRay;

        let mut without_tunnels = Vec::new();
        push_underground_cutaway(&mut without_tunnels, &c, Vec3::ZERO, 1.25);
        c.core_tunnels.push(crate::sim::buildings::CoreTunnel {
            shaft_a,
            shaft_b,
            progress: 1.0,
            complete: true,
            yielded_steps: 4,
        });
        c.core_tunnels.push(crate::sim::buildings::CoreTunnel {
            shaft_a,
            shaft_b,
            progress: 0.5,
            complete: false,
            yielded_steps: 2,
        });
        let mut with_tunnels = Vec::new();
        push_underground_cutaway(&mut with_tunnels, &c, Vec3::ZERO, 1.25);

        assert!(
            with_tunnels.len() >= without_tunnels.len() + 17,
            "core tunnels emitted too few instances: {} vs {}",
            with_tunnels.len(),
            without_tunnels.len()
        );
        for instance in with_tunnels {
            assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn natural_cavern_chambers_emit_finite_accents() {
        use crate::voxel::{CutawayMode, Face, NaturalCavern, UndergroundCell};

        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.dig_orders.clear();
        c.discovered.fill(255);
        c.world.cutaway_mode = CutawayMode::CoreXRay;
        let mut found = [None, None];
        'search: for &face in &Face::ALL {
            for u in 0..64 {
                for v in 0..64 {
                    let tile = TileCoord::new(face, u, v);
                    for depth in 2..=5 {
                        let index = match c.world.natural_cavern_at(tile, depth) {
                            Some(NaturalCavern::CrystalGrotto) => 0,
                            Some(NaturalCavern::MagmaPocket) => 1,
                            _ => continue,
                        };
                        found[index] = Some((tile, depth));
                        if found.iter().all(Option::is_some) {
                            break 'search;
                        }
                    }
                }
            }
        }
        for (index, extra) in [2, 1].into_iter().enumerate() {
            let (tile, depth) = found[index].expect("deterministic cavern accent");
            c.world.underground.overrides.clear();
            c.world.underground.overrides.insert(
                (tile, depth),
                UndergroundCell::Excavated { lantern: true },
            );
            let mut instances = Vec::new();
            push_underground_cutaway(&mut instances, &c, Vec3::ZERO, 1.25);
            assert!(instances.len() >= 32 + 6 + extra);
            for instance in instances {
                assert!(instance.model.to_cols_array().iter().all(|v| v.is_finite()));
                assert!(instance.color.iter().all(|v| v.is_finite()));
                assert!(instance.emissive.iter().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn fog_hides_all_tile_knowledge_from_entity_builders() {
        use crate::sim::buildings::Blueprint;

        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(0);

        let hidden = step_tile(c.core_tile, 30, 0);
        let adjacent = step_tile(hidden, 1, 0);
        c.buildings.push(Placed {
            kind: Building::Sawmill,
            tile: hidden,
        });
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: adjacent,
        });
        c.buildings.push(Placed {
            kind: Building::Ramp,
            tile: step_tile(hidden, 2, 0),
        });
        c.bots.push(Bot::spawn(
            0,
            BotKind::Miner,
            hidden,
            0,
            1,
            crate::sim::bot::BotGenome::random_starter(7, 0),
            0,
        ));
        c.blueprints.push(Blueprint {
            tile: hidden,
            kind: BlueprintKind::Cut { target_h: 6 },
            progress: 1.0,
        });
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: hidden,
            kind: Block::Wood,
        });
        c.tunnels
            .insert(hidden, c.world.height(hidden).saturating_sub(1));
        c.energy_arcs.push((hidden, adjacent, true));
        c.set_rally(Some(hidden));

        assert!(build_entity_instances(&c, Vec3::ZERO).is_empty());
        let (insts, models) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(
            insts.is_empty(),
            "fog leaked procedural entities: {}",
            insts.len()
        );
        assert!(
            models.is_empty(),
            "fog leaked model entities: {}",
            models.len()
        );
        assert!(build_selection_ring(&c, hidden, Vec3::ZERO, 100).is_empty());
        let beacons = [ActionBeacon {
            tile: hidden,
            kind: FeedKind::Build,
            born_tick: 95,
        }];
        assert!(build_beacon_instances(&beacons, &c, Vec3::ZERO, 100).is_empty());
    }

    #[test]
    fn fog_hides_tile_specific_ui_effects() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(0);
        let hidden = step_tile(c.core_tile, 30, 0);

        assert!(build_highway_anchor(&c, hidden, Vec3::ZERO, 100).is_empty());
        assert!(
            build_highway_preview(
                &c,
                &[(hidden, BlueprintKind::Road { deck_h: 6 })],
                Vec3::ZERO,
            )
            .is_empty()
        );
        let ghost = GhostBox {
            cells: vec![hidden],
            color: [1.0; 3],
            emissive: [1.0; 3],
            emissive_scale: 1.0,
        };
        assert!(build_fx_instances(&c, Vec3::ZERO, 1.0, &[], Some(&ghost), &[], 100).is_empty());
    }

    #[test]
    fn hidden_buildings_and_roads_do_not_change_visible_road_geometry() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(255);

        let visible = step_tile(c.core_tile, 2, 0);
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: visible,
        });
        let expected = build_entity_instances(&c, Vec3::ZERO);

        let mut fogged = c.clone();
        fogged.discovered[step_tile(visible, 1, 0).index()] = 0;
        fogged.discovered[step_tile(visible, 0, 1).index()] = 0;
        fogged.buildings.push(Placed {
            kind: Building::Road,
            tile: step_tile(visible, 1, 0),
        });
        fogged.buildings.push(Placed {
            kind: Building::Sawmill,
            tile: step_tile(visible, 0, 1),
        });
        let actual = build_entity_instances(&fogged, Vec3::ZERO);

        assert_eq!(
            actual.len(),
            expected.len(),
            "hidden entities changed road instance count"
        );
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden entities changed visible road geometry"
            );
        }
    }

    #[test]
    fn hidden_tunnels_do_not_change_visible_tunnel_geometry() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(255);

        let visible = step_tile(c.core_tile, 7, 0);
        let adjacent = step_tile(c.core_tile, 8, 0);
        c.world.set_height(visible, 12);
        c.world.set_height(adjacent, 9);
        c.tunnels.insert(visible, 9);
        c.discovered[adjacent.index()] = 0;
        let expected = build_entity_instances(&c, Vec3::ZERO);

        let mut fogged = c.clone();
        fogged.tunnels.insert(adjacent, 9);
        let actual = build_entity_instances(&fogged, Vec3::ZERO);

        assert_eq!(
            actual.len(),
            expected.len(),
            "hidden tunnel changed visible tunnel instance count"
        );
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden tunnel changed visible tunnel geometry"
            );
        }
    }

    #[test]
    fn hidden_ramp_neighbours_do_not_change_visible_ramp_geometry() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(255);

        let visible = step_tile(c.core_tile, 5, 0);
        let hidden = step_tile(visible, 1, 0);
        c.world.set_height(visible, 7);
        c.world.set_height(hidden, 8);
        c.buildings.push(Placed {
            kind: Building::Ramp,
            tile: visible,
        });
        c.discovered[hidden.index()] = 0;
        let expected = build_entity_instances(&c, Vec3::ZERO);

        let mut fogged = c.clone();
        fogged.world.set_height(hidden, 20);
        let actual = build_entity_instances(&fogged, Vec3::ZERO);

        assert_eq!(
            actual.len(),
            expected.len(),
            "hidden terrain changed ramp instance count"
        );
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden terrain changed visible ramp geometry"
            );
        }
    }

    #[test]
    fn hidden_tunnels_do_not_change_visible_bridge_geometry() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.road_decks.clear();
        c.set_rally(None);
        c.discovered.fill(255);

        let visible = step_tile(c.core_tile, 3, 0);
        let hidden = step_tile(visible, 1, 0);
        c.world.set_height(visible, 4);
        c.world.set_height(hidden, 5);
        c.road_decks.insert(visible, 6);
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: visible,
        });
        c.discovered[hidden.index()] = 0;
        let (expected_insts, expected_models) = build_scene_instances(&c, Vec3::ZERO, true);

        let mut fogged = c.clone();
        fogged.tunnels.insert(hidden, 9);
        let (actual_insts, actual_models) = build_scene_instances(&fogged, Vec3::ZERO, true);

        assert_eq!(
            actual_insts.len(),
            expected_insts.len(),
            "hidden tunnel changed bridge instance count"
        );
        for (actual, expected) in actual_insts.iter().zip(&expected_insts) {
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden tunnel changed visible bridge geometry"
            );
        }
        assert_eq!(
            actual_models.len(),
            expected_models.len(),
            "hidden tunnel changed bridge model count"
        );
        for ((actual_id, actual), (expected_id, expected)) in
            actual_models.iter().zip(&expected_models)
        {
            assert_eq!(actual_id, expected_id);
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden tunnel changed visible bridge model"
            );
        }
    }

    #[test]
    fn hidden_previous_bot_tile_does_not_change_visible_bot_geometry() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.set_rally(None);
        c.discovered.fill(255);

        let visible = step_tile(c.core_tile, 3, 0);
        let hidden = step_tile(c.core_tile, 2, 0);
        c.world.set_height(hidden, 9);
        let mut bot = Bot::spawn(
            0,
            BotKind::Miner,
            visible,
            0,
            1,
            crate::sim::bot::BotGenome::random_starter(7, 0),
            0,
        );
        bot.prev_tile = hidden;
        bot.step_t = 0.5;
        c.bots.push(bot);
        c.discovered[hidden.index()] = 0;
        let actual = build_entity_instances(&c, Vec3::ZERO);

        let mut settled = c.clone();
        settled.bots[0].prev_tile = visible;
        settled.bots[0].step_t = 1.0;
        let expected = build_entity_instances(&settled, Vec3::ZERO);

        assert_eq!(
            actual.len(),
            expected.len(),
            "hidden previous tile changed bot instance count"
        );
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(
                bytemuck::bytes_of(actual),
                bytemuck::bytes_of(expected),
                "hidden previous tile changed visible bot geometry"
            );
        }
    }

    #[test]
    fn every_building_is_multi_part_with_glow() {
        for kind in Building::ALL {
            let insts = build_entity_instances(&colony_with(kind), Vec3::ZERO);
            assert!(insts.len() >= 2, "{kind:?} too few parts: {}", insts.len());
            assert!(emissive_count(&insts) >= 1, "{kind:?} has no glow");
        }
    }

    #[test]
    fn cityhub_has_upright_spire() {
        let insts = build_entity_instances(&colony_with(Building::CityHub), Vec3::ZERO);
        // Golden spire + beacon crown stand >= 1.5 units above the base.
        assert!(
            max_scale_y(&insts) >= 1.5,
            "spire missing: {}",
            max_scale_y(&insts)
        );
    }

    /// M11: every entity frame stands perpendicular to the sphere surface —
    /// the model's local +Y column must align with the tile normal.
    #[test]
    fn entities_stand_perpendicular_to_sphere() {
        let c = colony_with(Building::ColonyCore);
        let insts = build_entity_instances(&c, Vec3::ZERO);
        let core_tile = c.core_tile;
        let up = tile_normal(core_tile);
        // ColonyCore spire parts: at least one instance's model Y column
        // aligned with the surface normal (|dot| ~ 1).
        let aligned = insts.iter().any(|i| {
            let ycol = i.model.col(1).truncate().normalize();
            ycol.dot(up) > 0.999
        });
        assert!(aligned, "no sphere-upright instance found");
    }

    /// M21 Pass B: the Colony Starship progressively emits MORE 3D
    /// instances per stage (1 -> 2 -> 3 -> 4), lifts radially along the
    /// pad tile normal during liftoff (`rocket_lift = 0.45*t*t*3.8 +
    /// 0.55*t`), emits high-emissive HDR exhaust plume instances
    /// (emissive_scale >= 2.0), and STOPS emitting the ascending rocket
    /// once lift > 160 (deep space).
    #[test]
    fn starship_stages_and_liftoff_plume_emit_ascending_instances() {
        let mut c = Colony::new(7);
        let pad = step_tile(c.core_tile, 6, 0);
        c.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: pad,
        });
        let up = tile_normal(pad);
        let base = crate::voxel::surface_pos_for(pad, c.world.height(pad));
        // Radial height of an instance translation above the pad surface.
        let radial = |i: &EInst| (i.model.col(3).truncate() - base).dot(up);
        // Instances above the gantry line (~4.4): ONLY the rocket stack
        // qualifies while seated; the ascending rocket + plume qualify
        // during liftoff; deep space stops ALL rocket emission.
        let high = |insts: &[EInst]| insts.iter().filter(|i| radial(i) > 5.0).count();
        let hdr = |insts: &[EInst]| {
            insts
                .iter()
                .any(|i| i.emissive.iter().cloned().fold(0.0f32, f32::max) >= 2.0)
        };
        // Stage 1 -> 4: progressively MORE instances (hull / thrusters /
        // capsule + ready beacons stack on the pad & gantry).
        c.starship_stage = 1;
        let n1 = build_entity_instances(&c, Vec3::ZERO).len();
        c.starship_stage = 2;
        let n2 = build_entity_instances(&c, Vec3::ZERO).len();
        c.starship_stage = 3;
        let n3 = build_entity_instances(&c, Vec3::ZERO).len();
        c.starship_stage = 4;
        let seated = build_entity_instances(&c, Vec3::ZERO);
        let n4 = seated.len();
        assert!(
            n1 < n2 && n2 < n3 && n3 < n4,
            "stage counts {n1} {n2} {n3} {n4}"
        );
        assert_eq!(
            high(&seated),
            0,
            "seated rocket stays under the gantry line"
        );
        assert!(!hdr(&seated), "seated rocket must not emit the plume");
        // Liftoff at t = 2.0: lift = 0.45*4*3.8 + 0.55*2 = 7.94 along the
        // tile normal; the HDR plume + ascending stack blaze above it.
        c.starship_stage = 5;
        c.launch_anim = Some(2.0);
        let lifted = build_entity_instances(&c, Vec3::ZERO);
        assert!(lifted.len() > n4, "liftoff plume must add instances");
        assert!(hdr(&lifted), "HDR exhaust plume missing (emissive >= 2.0)");
        assert!(high(&lifted) >= 8, "ascending rocket above the gantry line");
        // Deep space (t = 10 => lift 176.5 > 160): the ascending rocket +
        // plume STOP emitting — only the pad & gantry remain.
        c.launch_anim = Some(10.0);
        let deep = build_entity_instances(&c, Vec3::ZERO);
        assert_eq!(high(&deep), 0, "deep space: rocket stops emitting");
        assert!(!hdr(&deep), "deep space: plume stops emitting");
    }

    #[test]
    fn bots_have_visor_pack_and_tool() {
        let mut c = Colony::new(7);
        for (i, kind) in [BotKind::Miner, BotKind::Hauler, BotKind::Researcher, BotKind::DeepMiner]
            .iter()
            .enumerate()
        {
            c.bots.push(Bot::spawn(
                i as u32,
                *kind,
                step_tile(c.core_tile, 2, 2),
                0,
                1,
                crate::sim::bot::BotGenome {
                    speed: 1.0,
                    mining_power: 1.0,
                    strength: 1.0,
                    longevity: 1.0,
                    road_affinity: 0.5,
                    roam_range: 1.0,
                    ore_bias: 0.5,
                    strain_hue: 0.0,
                },
                0,
            ));
        }
        let insts = build_entity_instances(&c, Vec3::ZERO);
        // 3 bots * (body + visor + backpack + tool) >= 12 instances.
        assert!(insts.len() >= 12, "bot parts missing: {}", insts.len());
        assert!(emissive_count(&insts) >= 3, "no visors/tools glowing");
    }

    /// M14: genetics read in 3D — a strong Hauler+ is chunkier, a multi-unit
    /// cargo stack draws one block per unit, and an elder's visor silvers.
    #[test]
    fn bot_genetics_show_in_3d() {
        let mk = |strength: f32, amt: u32, age: u32, max_age: u32| {
            let mut c = Colony::new(7);
            c.buildings.clear(); // isolate OUR bot's instances
            c.bots.clear();
            let mut b = Bot::spawn(
                0,
                BotKind::Hauler,
                step_tile(c.core_tile, 2, 2),
                0,
                1,
                crate::sim::bot::BotGenome {
                    speed: 1.0,
                    mining_power: 1.0,
                    strength,
                    longevity: 1.0,
                    road_affinity: 0.5,
                    roam_range: 1.0,
                    ore_bias: 0.5,
                    strain_hue: 0.0,
                },
                0,
            );
            if amt > 0 {
                b.carrying = Some((crate::sim::economy::Resource::Wood, amt));
            }
            b.age = age;
            b.max_age = max_age;
            c.bots.push(b);
            c
        };
        let insts = |c: &Colony| build_entity_instances(c, Vec3::ZERO);
        // Body width scales with the strength gene (0.52 sleek .. 0.72 chunky).
        let width_of = |c: &Colony| {
            insts(c)
                .iter()
                .map(|i| i.model.col(0).truncate().length())
                .fold(0.0f32, f32::max)
        };
        let sleek = width_of(&mk(0.65, 0, 0, 600));
        let chunky = width_of(&mk(1.65, 0, 0, 600));
        assert!((sleek - 0.52).abs() < 1e-3, "sleek {sleek}");
        assert!((chunky - 0.72).abs() < 1e-3, "chunky {chunky}");
        assert!(chunky > sleek + 0.15, "{sleek} vs {chunky}");
        // Multi-carry: one overhead block per carried unit.
        const WOOD: [f32; 3] = [0.62, 0.38, 0.18];
        let is_cargo = |i: &EInst| {
            i.color
                .iter()
                .take(3)
                .zip(WOOD)
                .all(|(a, b)| (a - b).abs() < 1e-3)
        };
        assert_eq!(
            insts(&mk(1.0, 3, 0, 600))
                .iter()
                .filter(|i| is_cargo(i))
                .count(),
            3
        );
        assert_eq!(
            insts(&mk(1.0, 2, 0, 600))
                .iter()
                .filter(|i| is_cargo(i))
                .count(),
            2
        );
        assert_eq!(
            insts(&mk(1.0, 0, 0, 600))
                .iter()
                .filter(|i| is_cargo(i))
                .count(),
            0
        );
        // Elder visor: silvered AND faded vs a young bot's vivid kind color.
        let brightest = |c: &Colony| {
            insts(c)
                .iter()
                .filter(|i| i.emissive.iter().any(|&v| v > 0.0))
                .map(|i| i.emissive.iter().copied().fold(0.0f32, f32::max))
                .fold(0.0f32, f32::max)
        };
        let young = brightest(&mk(1.0, 0, 0, 600));
        let elder = brightest(&mk(1.0, 0, 500, 600));
        assert!(
            young > 0.0 && elder < young,
            "elder visor not faded: {elder} vs {young}"
        );
        // The elder visor desaturates toward grey-silver; the young one does
        // not (Hauler visor is faction-cyan blended, clearly redder/darker).
        let silvered = |c: &Colony| {
            insts(c)
                .iter()
                .filter(|i| i.emissive.iter().any(|&v| v > 0.0))
                .any(|i| {
                    let (r, g, b) = (i.color[0], i.color[1], i.color[2]);
                    r > 0.6 && (r - g).abs() < 0.20 && (g - b).abs() < 0.20
                })
        };
        assert!(silvered(&mk(1.0, 0, 500, 600)), "elder visor not silvered");
        assert!(!silvered(&mk(1.0, 0, 0, 600)), "young visor already silver");
    }

    #[test]
    fn beacons_are_color_coded_and_fading() {
        let c = Colony::new(11);
        let tile = step_tile(c.core_tile, 3, 0);
        let beacons = vec![
            ActionBeacon {
                tile,
                kind: FeedKind::Build,
                born_tick: 95,
            },
            ActionBeacon {
                tile,
                kind: FeedKind::Road,
                born_tick: 10,
            }, // expired
        ];
        let insts = build_beacon_instances(&beacons, &c, Vec3::ZERO, 100);
        // Live beacon: ring + pillar + cap = 3 instances; expired: 0.
        assert_eq!(insts.len(), 3, "beacon parts: {}", insts.len());
        // Ring/pillar/cap all carry the gold BUILD color (rgb ~ 1, 0.8, .25).
        assert!(insts.iter().all(|i| i.color[0] > 0.9 && i.color[1] > 0.7));
    }

    /// M13: player buildings keep their bold signature colors (faction tint
    /// is a tiny 0.04 blend, not the old 0.14 washout).
    #[test]
    fn player_buildings_keep_bold_colors() {
        let c = colony_with(Building::ColonyCore);
        let insts = build_entity_instances(&c, Vec3::ZERO);
        // The navy base platform must stay deep navy-steel: blue-dominant,
        // barely touched by the cyan faction accent.
        let base = insts
            .iter()
            .find(|i| i.emissive[3] == 0.0 && i.color[2] > i.color[0])
            .expect("base part");
        assert!(
            base.color[0] < 0.22,
            "navy base washed out: {:?}",
            base.color
        );
        // The electric cyan spire glows.
        assert!(insts.iter().any(|i| i.emissive[2] > 0.9));
    }

    #[test]
    fn pinned_strain_halos_match_raw_and_custom_names() {
        let mut c = Colony::new(49);
        c.discovered.fill(255);
        let strain = c.bots[0].genome.species_name();
        let matching = c
            .bots
            .iter()
            .filter(|b| b.genome.species_name() == strain)
            .count();
        assert!(matching >= 1);
        let halos = build_pinned_strain_halos(&c, strain, Vec3::ZERO, 0.5);
        assert_eq!(halos.len(), matching * 5, "4 ring segments + 1 diamond per matching bot");
        assert!(
            halos
                .iter()
                .take(4)
                .all(|instance| instance.color[..3] == [1.0, 0.25, 0.92])
        );
        assert!(build_pinned_strain_halos(&c, "Unmatched Strain", Vec3::ZERO, 0.5).is_empty());

        c.custom_strain_names
            .insert(strain.to_string(), "Custom Lineage".to_string());
        assert_eq!(
            build_pinned_strain_halos(&c, "Custom Lineage", Vec3::ZERO, 0.5).len(),
            matching * 5
        );
    }

    /// M13: the golden selection ring renders around the selected tile.
    #[test]
    fn selection_ring_is_golden_and_pulsing() {
        let c = colony_with(Building::ColonyCore);
        let ring = build_selection_ring(&c, c.core_tile, Vec3::ZERO, 100);
        assert!(ring.len() >= 8, "ring parts: {}", ring.len());
        assert!(
            ring.iter()
                .all(|i| i.color[0] > 0.9 && i.color[1] > 0.7 && i.color[2] < 0.4)
        );
        assert!(ring.iter().all(|i| i.emissive.iter().any(|&v| v > 0.0)));
    }

    /// Connected land roads render continuous pavement (zero yellow crosses),
    /// and water road tiles render elevated bridges above SEA_LEVEL with piers
    /// and bots riding cleanly on top of the bridge deck.
    #[test]
    fn roads_connect_and_bridges_elevate_above_water() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        let t0 = step_tile(c.core_tile, 2, 0);
        let t1 = step_tile(c.core_tile, 3, 0);
        let t2 = step_tile(c.core_tile, 4, 0);
        // t0 = dry land shore road, t1 & t2 = water bridge tiles.
        c.world.set_height(t0, crate::voxel::SEA_LEVEL + 1);
        c.world.set_height(t1, 2);
        c.world.set_height(t2, 2);
        for t in [t0, t1, t2] {
            c.buildings.push(Placed {
                kind: Building::Road,
                tile: t,
            });
        }
        let insts = build_entity_instances(&c, Vec3::ZERO);
        // No yellow cross stripes anywhere on dry pavement.
        let has_old_cross = insts
            .iter()
            .any(|i| (i.color[0] - 0.88).abs() < 0.02 && (i.color[1] - 0.72).abs() < 0.02);
        assert!(!has_old_cross, "old yellow cross still present");
        // Bridge tiles sit strictly above the water surface radius.
        let water_r = crate::voxel::PLANET_R
            + (crate::voxel::SEA_LEVEL as f32 - 0.12) * crate::voxel::LAYER_H;
        let bridge_top_r = insts
            .iter()
            .map(|i| i.model.col(3).truncate().length())
            .fold(0.0f32, f32::max);
        assert!(
            bridge_top_r > water_r + 0.3,
            "bridge not elevated above water"
        );
        // A bot standing on the water bridge rides ABOVE the water surface.
        c.bots.push(Bot::spawn(
            99,
            BotKind::Miner,
            t1,
            1,
            1,
            crate::sim::bot::BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.0,
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            },
            0,
        ));
        let with_bot = build_entity_instances(&c, Vec3::ZERO);
        // Bots are emitted before roads now, so the bot's body sits at index 0.
        let bot_r = with_bot[0].model.col(3).truncate().length();
        assert!(
            bot_r > water_r + 0.5,
            "bot not walking on elevated bridge: {bot_r} vs {water_r}"
        );
    }

    /// M17 P2: valley viaducts, sloped ramps, tunnel portals + queued
    /// blueprint ghosts all emit finite, multi-part instances cleanly.
    #[test]
    fn viaduct_ramp_tunnel_and_blueprint_ghosts_emit_instances() {
        use crate::sim::buildings::Blueprint;
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        let t0 = step_tile(c.core_tile, 2, 0); // dry shore road
        let t1 = step_tile(c.core_tile, 3, 0); // ocean viaduct deck
        let t2 = step_tile(c.core_tile, 4, 0); // valley viaduct deck
        let ramp = step_tile(c.core_tile, 5, 0);
        let high = step_tile(c.core_tile, 6, 0);
        let tun = step_tile(c.core_tile, 7, 0);
        let tun_exit = step_tile(c.core_tile, 8, 0);
        c.world.set_height(t0, crate::voxel::SEA_LEVEL + 1);
        c.world.set_height(t1, 2); // ocean
        c.world.set_height(t2, 4); // lower valley
        c.world.set_height(ramp, 7);
        c.world.set_height(high, 8); // ramp climbs +1
        c.world.set_height(tun, 12); // mountain
        c.world.set_height(tun_exit, 9); // cliff entrance side
        c.world.carve_tunnel(tun, 9);
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: t0,
        });
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: t1,
        });
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: t2,
        });
        c.road_decks.insert(t0, crate::voxel::SEA_LEVEL + 1);
        c.road_decks.insert(t1, crate::voxel::SEA_LEVEL);
        c.road_decks.insert(t2, 6); // valley deck above the h=4 floor
        c.buildings.push(Placed {
            kind: Building::Ramp,
            tile: ramp,
        });
        c.tunnels.insert(tun, 9); // floor matches the cliff-side walk elevation
        c.blueprints.push(Blueprint {
            tile: t0,
            kind: BlueprintKind::Cut { target_h: 6 },
            progress: 1.0,
        });
        c.blueprints.push(Blueprint {
            tile: t2,
            kind: BlueprintKind::Road { deck_h: 6 },
            progress: 0.5,
        });
        c.blueprints.push(Blueprint {
            tile: tun,
            kind: BlueprintKind::Tunnel { floor_h: 9 },
            progress: 2.5,
        });

        let insts = build_entity_instances(&c, Vec3::ZERO);
        // Every emitted instance is finite (no NaN geometry anywhere).
        for i in &insts {
            for col in 0..4 {
                assert!(
                    i.model.col(col).as_ref().iter().all(|v| v.is_finite()),
                    "non-finite instance"
                );
            }
        }
        // Multi-part emission: viaduct decks + ramp wedge + portal archway
        // + 3 ghost frames with progress pillars.
        assert!(insts.len() >= 40, "too few instances: {}", insts.len());
        // The valley viaduct deck rides ABOVE its h=4 valley floor.
        let valley_r = crate::voxel::PLANET_R + 4.0 * crate::voxel::LAYER_H;
        let deck_r = insts
            .iter()
            .map(|i| i.model.col(3).truncate().length())
            .fold(0.0f32, f32::max);
        assert!(
            deck_r > valley_r + 1.0,
            "valley viaduct not elevated: {deck_r}"
        );
        // Tunnel portal lantern glows warm amber at the keystone.
        assert!(
            insts
                .iter()
                .any(|i| i.emissive[0] > 1.0 && i.emissive[1] > 0.6 && i.emissive[2] < 0.45)
        );
        // Ghost frames are colour-coded (Cut orange / Tunnel violet).
        let has_cut = insts
            .iter()
            .any(|i| (i.color[0] - 1.0).abs() < 0.01 && (i.color[1] - 0.55).abs() < 0.01);
        let has_tunnel = insts
            .iter()
            .any(|i| (i.color[0] - 0.78).abs() < 0.01 && (i.color[2] - 1.0).abs() < 0.01);
        assert!(has_cut && has_tunnel, "ghost colours missing");
    }

    /// M20: a PAID building construction site emits 4 slender glowing gold
    /// scaffolding posts + a central rising block whose height scales
    /// smoothly (0.15..0.95) with progress, tinted in the building's
    /// signature color.
    #[test]
    fn building_construction_site_emits_scaffolding_and_progress() {
        use crate::sim::buildings::Blueprint;
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        let site = step_tile(c.core_tile, 3, 0);
        c.blueprints.push(Blueprint {
            tile: site,
            kind: BlueprintKind::Build {
                kind: Building::Sawmill,
            },
            progress: 0.0,
        });
        // 4 slender glowing gold/amber corner scaffolding posts.
        let insts = build_entity_instances(&c, Vec3::ZERO);
        let posts = insts
            .iter()
            .filter(|i| {
                (i.color[0] - 1.0).abs() < 0.01
                    && (i.color[1] - 0.72).abs() < 0.01
                    && (i.color[2] - 0.15).abs() < 0.01
                    && i.model.col(0).truncate().length() < 0.1
            })
            .count();
        assert_eq!(posts, 4, "scaffolding posts: {posts}");
        // Central rising block: Sawmill signature color, height scales with
        // progress (0.15 at 0%, 0.55 at 50%, 0.95 at 100% of 3.0 work).
        let mut block_h = |prog: f32| {
            c.blueprints[0].progress = prog;
            build_entity_instances(&c, Vec3::ZERO)
                .iter()
                .filter(|i| {
                    (i.color[0] - 0.66).abs() < 0.01
                        && (i.color[1] - 0.42).abs() < 0.01
                        && (i.color[2] - 0.16).abs() < 0.01
                })
                .map(|i| i.model.col(1).truncate().length())
                .fold(0.0f32, f32::max)
        };
        let h0 = block_h(0.0);
        let h_mid = block_h(1.5);
        let h_full = block_h(3.0);
        assert!(
            (h0 - 0.15).abs() < 1e-3 && (h_mid - 0.55).abs() < 1e-3 && (h_full - 0.95).abs() < 1e-3,
            "rising block heights: {h0} {h_mid} {h_full}"
        );
        assert!(h0 < h_mid && h_mid < h_full);
    }

    /// M19 Pass B: carried cargo voxels (M19 palette, slightly scaled up
    /// for amt >= 2), live energy-arc beams (cyan charger / emerald-gold
    /// share), orbiting golden mining sparks and the magenta-gold Rally
    /// beacon all increase emitted instances with finite transforms and
    /// non-zero emissive glows.
    #[test]
    fn carried_voxels_energy_arcs_and_rally_beacon_emit_instances() {
        use crate::sim::economy::Resource;
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        let genome = || crate::sim::bot::BotGenome {
            speed: 1.0,
            mining_power: 1.0,
            strength: 1.0,
            longevity: 1.0,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        let t_src = step_tile(c.core_tile, 2, 2);
        let t_dst = step_tile(c.core_tile, 3, 3);
        let rally = step_tile(c.core_tile, 4, 4);
        // Carrier bot hauling 3 Wood (stacked + scaled-up cargo).
        let mut carrier = Bot::spawn(0, BotKind::Hauler, t_src, 0, 1, genome(), 0);
        carrier.carrying = Some((Resource::Wood, 3));
        c.bots.push(carrier);
        // Actively mining bot (orbiting sparks around the tool tip).
        let mut miner = Bot::spawn(1, BotKind::Miner, t_dst, 0, 1, genome(), 0);
        miner.mining_accum = 0.5;
        c.bots.push(miner);
        let base = build_entity_instances(&c, Vec3::ZERO).len();
        // Live energy arcs: charger (cyan) + teammate share (emerald-gold).
        c.energy_arcs.push((t_src, t_dst, true));
        c.energy_arcs.push((t_dst, t_src, false));
        c.set_rally(Some(rally));
        let insts = build_entity_instances(&c, Vec3::ZERO);
        assert!(
            insts.len() > base,
            "M19 FX added no instances: {base} -> {}",
            insts.len()
        );
        // Every emitted transform is finite (no NaN geometry anywhere).
        for i in &insts {
            for col in 0..4 {
                assert!(
                    i.model.col(col).as_ref().iter().all(|v| v.is_finite()),
                    "non-finite instance"
                );
            }
        }
        let emissive = |i: &EInst| i.emissive.iter().copied().fold(0.0f32, f32::max);
        // Wood cargo: 3 warm timber-brown blocks, scaled up for amt >= 2.
        const WOOD: [f32; 3] = [0.62, 0.38, 0.18];
        let cargo: Vec<&EInst> = insts
            .iter()
            .filter(|i| {
                i.color
                    .iter()
                    .take(3)
                    .zip(WOOD)
                    .all(|(a, b)| (a - b).abs() < 1e-3)
            })
            .collect();
        assert_eq!(cargo.len(), 3, "wood cargo blocks: {}", cargo.len());
        let cargo_h = cargo
            .iter()
            .map(|i| i.model.col(1).truncate().length())
            .fold(0.0f32, f32::max);
        assert!(
            cargo_h > 0.24 * 1.10,
            "amt>=2 cargo not scaled up: {cargo_h}"
        );
        // Energy arcs: emissive 1.8 cyan-blue charger + emerald-gold share.
        assert!(
            insts.iter().any(|i| (i.color[0] - 0.25).abs() < 0.01
                && i.color[2] > 0.95
                && emissive(i) > 1.7),
            "charger arc glow missing"
        );
        assert!(
            insts
                .iter()
                .any(|i| (i.color[1] - 1.0).abs() < 0.01 && i.color[0] < 0.4 && emissive(i) > 1.7),
            "teammate share arc glow missing"
        );
        // Mining sparks: bright golden-amber glow (non-zero emissive).
        assert!(
            insts.iter().any(|i| i.color[0] > 0.95
                && i.color[1] > 0.7
                && i.color[2] < 0.55
                && emissive(i) > 0.3),
            "mining sparks missing"
        );
        // Rally beacon: pulsing gold base ring + bright magenta pennant.
        assert!(
            insts.iter().any(|i| i.color[0] > 0.95
                && (i.color[1] - 0.82).abs() < 0.02
                && i.color[2] < 0.35
                && emissive(i) > 1.0),
            "rally gold ring missing"
        );
        assert!(
            insts
                .iter()
                .any(|i| i.color[0] > 0.95 && i.color[1] < 0.4 && i.color[2] > 0.75),
            "magenta pennant missing"
        );
    }

    /// M22 Pass B: smooth tile-to-tile gliding (a mid-step bot renders
    /// BETWEEN prev_tile and tile), era weather particles (BloomRain /
    /// DeepFrost / SolarFlare) with finite transforms + deep-space gating,
    /// and chimney smoke puffs from a built Smelter.
    #[test]
    fn bot_gliding_weather_and_chimney_smoke_emit_valid_instances() {
        let mut c = Colony::new(7);
        c.buildings.clear();
        c.bots.clear();
        let a = step_tile(c.core_tile, 2, 0);
        let b_tile = step_tile(c.core_tile, 3, 0);
        c.world.set_height(b_tile, 9); // distinct radii -> clear glide geometry
        let mut bot = Bot::spawn(
            0,
            BotKind::Miner,
            b_tile,
            0,
            1,
            crate::sim::bot::BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.0,
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            },
            0,
        );
        bot.prev_tile = a;
        bot.step_t = 0.5;
        c.bots.push(bot);
        let roads = std::collections::HashSet::new();
        let frame = bot_visual_frame(&c, &c.bots[0], Vec3::ZERO, &roads);
        let pos = frame.col(3).truncate();
        let r_of =
            |tile: TileCoord| crate::voxel::surface_pos_for(tile, c.world.height(tile)).length();
        let p0 = a.normal() * r_of(a);
        let p1 = b_tile.normal() * r_of(b_tile);
        let mid = (p0 + p1) * 0.5;
        let d_mid = (pos - mid).length();
        let d0 = (pos - p0).length();
        let d1 = (pos - p1).length();
        assert!(
            d_mid < d0 && d_mid < d1,
            "glide not between endpoints: {d_mid} {d0} {d1}"
        );
        for col in 0..4 {
            assert!(
                frame.col(col).as_ref().iter().all(|v| v.is_finite()),
                "non-finite glide frame"
            );
        }
        // Era weather: BloomRain / DeepFrost / SolarFlare emit finite
        // particles; deep-space zoom (cam_dist > 140) skips them entirely.
        for era in [
            crate::sim::WorldEra::BloomRain,
            crate::sim::WorldEra::DeepFrost,
            crate::sim::WorldEra::SolarFlare,
        ] {
            c.era = era;
            let w = build_era_weather(&c, Vec3::ZERO, Vec3::Y, 3.7, 36.0);
            assert!(!w.is_empty(), "{era:?} weather missing");
            for i in &w {
                for col in 0..4 {
                    assert!(
                        i.model.col(col).as_ref().iter().all(|v| v.is_finite()),
                        "{era:?} non-finite weather"
                    );
                }
            }
        }
        c.era = crate::sim::WorldEra::BloomRain;
        assert!(build_era_weather(&c, Vec3::ZERO, Vec3::Y, 3.7, 200.0).is_empty());
        // Chimney smoke: a built Smelter emits 3 warm ash puffs + ember glow.
        c.era = crate::sim::WorldEra::Temperate;
        c.buildings.push(Placed {
            kind: Building::Smelter,
            tile: step_tile(c.core_tile, 2, 0),
        });
        let insts = build_entity_instances(&c, Vec3::ZERO);
        const ASH: [f32; 3] = [0.52, 0.46, 0.42];
        let ash = insts
            .iter()
            .filter(|i| {
                i.color
                    .iter()
                    .take(3)
                    .zip(ASH)
                    .all(|(a, b)| (a - b).abs() < 1e-3)
            })
            .count();
        assert_eq!(ash, 3, "smelter puffs: {ash}");
        assert!(
            insts.iter().any(|i| {
                (i.emissive[0] - 0.95 * 0.25).abs() < 1e-3
                    && (i.emissive[1] - 0.42 * 0.25).abs() < 1e-3
            }),
            "smelter ember glow missing"
        );
    }

    #[test]
    fn drop_pod_and_signature_god_power_vfx_are_finite() {
        let mut c = Colony::new(41);
        c.tick_count = 12;
        c.spawn_drop_pod(c.core_tile, crate::sim::economy::Resource::Wood, 2, "Test".to_string());
        c.drop_pods[0].start_tick = 0;
        let pods = build_fx_instances(&c, Vec3::ZERO, 0.5, &[], None, &[], 12);
        assert!(pods.len() >= 6, "drop pod capsule and tail missing");
        assert!(pods.iter().all(|instance| {
            (0..4).all(|column| instance.model.col(column).as_ref().iter().all(|v| v.is_finite()))
                && instance.color.iter().all(|v| v.is_finite())
                && instance.emissive.iter().all(|v| v.is_finite())
        }));

        for power in crate::sim::GodPower::ALL {
            c.god_vfx.clear();
            c.god_vfx.push((c.core_tile, power, 0));
            let instances = build_fx_instances(&c, Vec3::ZERO, 0.5, &[], None, &[], 12);
            assert!(!instances.is_empty(), "{power:?} emitted no instances");
            assert!(instances.iter().all(|instance| {
                (0..4).all(|column| instance.model.col(column).as_ref().iter().all(|v| v.is_finite()))
                    && instance.color.iter().all(|v| v.is_finite())
                    && instance.emissive.iter().all(|v| v.is_finite())
            }), "{power:?} emitted non-finite instances");
        }
    }

    #[test]
    fn logistics_overlay_emits_finite_rings_and_flow_segments() {
        let mut c = Colony::new(41);
        c.discovered.fill(255);
        c.buildings.clear();
        for (kind, du, dv) in [
            (Building::ColonyCore, 0, 0),
            (Building::ChargingStation, 2, 0),
            (Building::CityHub, 0, 2),
            (Building::Sawmill, 4, 0),
        ] {
            c.buildings.push(Placed {
                kind,
                tile: step_tile(c.core_tile, du, dv),
            });
        }
        let mut bot = c.bots[0].clone();
        bot.tile = step_tile(c.core_tile, -2, 0);
        bot.target = Some(step_tile(c.core_tile, 3, 3));
        bot.energy = 50.0;
        c.bots = vec![bot];
        let insts = build_logistics_overlay(&c, Vec3::ZERO);
        assert_eq!(insts.len(), 51, "3 flow segments + 3 x 16 ring segments");
        assert_eq!(
            insts
                .iter()
                .filter(|i| i.color[..3] == [1.0, 0.35, 0.15])
                .count(),
            0
        );
        c.bots[0].energy = 12.0;
        let low_energy = build_logistics_overlay(&c, Vec3::ZERO);
        assert_eq!(
            low_energy
                .iter()
                .filter(|i| i.color[..3] == [1.0, 0.35, 0.15])
                .count(),
            3
        );
        assert!(insts.iter().all(|instance| {
            (0..4).all(|column| {
                instance
                    .model
                    .col(column)
                    .as_ref()
                    .iter()
                    .all(|v| v.is_finite())
            }) && instance.color.iter().all(|v| v.is_finite())
                && instance.emissive.iter().all(|v| v.is_finite())
        }));
        c.discovered.fill(0);
        assert!(build_logistics_overlay(&c, Vec3::ZERO).is_empty());
    }

    #[test]
    fn hover_drone_and_hazard_shield_domes_emit_finite_instances() {
        let mut c = Colony::new(46);
        c.bots.clear();
        c.buildings.clear();
        c.hover_drones.push(crate::sim::HoverDrone {
            id: 1,
            tile: c.core_tile,
            target: None,
        });

        let (drone_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(!drone_insts.is_empty());

        c.buildings.push(Placed {
            kind: Building::ColonyCore,
            tile: c.core_tile,
        });
        c.era = WorldEra::SolarFlare;
        let (insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(insts.len() > drone_insts.len());
        assert!(insts.iter().all(|instance| {
            (0..4).all(|column| {
                instance
                    .model
                    .col(column)
                    .as_ref()
                    .iter()
                    .all(|v| v.is_finite())
            }) && instance.color.iter().all(|v| v.is_finite())
                && instance.emissive.iter().all(|v| v.is_finite())
        }));
    }

    #[test]
    fn visual_speciation_adds_chassis_accents_for_evolved_traits() {
        let mut base = Colony::new(28);
        base.bots.truncate(1);
        base.bots[0].genome = crate::sim::bot::BotGenome::random_starter(28, 0);
        base.bots[0].genome.speed = 1.0;
        base.bots[0].genome.mining_power = 1.0;
        base.bots[0].genome.strength = 1.0;
        base.bots[0].genome.longevity = 1.0;
        let (base_insts, _) = build_scene_instances(&base, Vec3::ZERO, true);

        let mut evolved = base.clone();
        evolved.bots[0].genome.strength = 1.4;
        evolved.bots[0].genome.speed = 1.4;
        evolved.bots[0].genome.mining_power = 1.4;
        let (evolved_insts, _) = build_scene_instances(&evolved, Vec3::ZERO, true);

        assert!(
            evolved_insts.len() > base_insts.len(),
            "evolved bot should emit speciation armor/thruster/drill accents ({} vs {})",
            evolved_insts.len(),
            base_insts.len()
        );
    }

    #[test]
    fn evolved_bot_trails_and_metropolis_hub_emit_extra_instances() {
        let make_colony = |generation, speed, mining_power, local_buildings: usize| {
            let mut c = Colony::new(43);
            c.discovered.fill(255);
            c.buildings.clear();
            c.bots.clear();
            let hub = c.core_tile;
            c.buildings.push(Placed {
                kind: Building::CityHub,
                tile: hub,
            });
            for i in 1..local_buildings {
                c.buildings.push(Placed {
                    kind: Building::OreStorage,
                    tile: step_tile(hub, (i % 5) as i32 + 1, (i / 5) as i32 + 1),
                });
            }
            let mut genome = crate::sim::bot::BotGenome::random_starter(43, 0);
            genome.speed = speed;
            genome.mining_power = mining_power;
            genome.strength = 1.0;
            let bot_tile = step_tile(hub, 8, 8);
            let mut bot = Bot::spawn(
                0,
                BotKind::Miner,
                bot_tile,
                3,
                generation,
                genome,
                0,
            );
            if generation >= 5 {
                bot.path = vec![step_tile(bot_tile, 1, 0), step_tile(bot_tile, 2, 0)];
            }
            c.bots.push(bot);
            c
        };

        let (evolved, _) = build_scene_instances(&make_colony(5, 1.25, 1.25, 12), Vec3::ZERO, true);
        let (base, _) = build_scene_instances(&make_colony(1, 1.0, 1.0, 1), Vec3::ZERO, true);
        assert!(evolved.len() > base.len(), "{} vs {}", evolved.len(), base.len());
        assert!(evolved.iter().all(|instance| {
            (0..4).all(|column| {
                instance
                    .model
                    .col(column)
                    .as_ref()
                    .iter()
                    .all(|v| v.is_finite())
            }) && instance.color.iter().all(|v| v.is_finite())
                && instance.emissive.iter().all(|v| v.is_finite())
        }));

        let procedural = build_scene_instances(
            &make_colony(5, 1.25, 1.25, 12),
            Vec3::ZERO,
            false,
        )
        .0;
        let procedural_base = build_scene_instances(&make_colony(1, 1.0, 1.0, 1), Vec3::ZERO, false).0;
        assert!(procedural.len() > procedural_base.len());
    }

    #[test]
    fn celebration_fireworks_and_orbital_station_emit_finite_instances() {
        let mut c = Colony::new(52);
        c.discovered.fill(255);
        let (base_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);

        // Ascent phase firework
        c.spawn_celebration(c.core_tile, [0.45, 0.92, 1.0]);
        let (ascent_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(ascent_insts.len() > base_insts.len());

        // Bloom phase firework (12 radial sparks)
        c.celebrations[0].age = 0.55;
        let (bloom_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(bloom_insts.len() >= base_insts.len() + 12);

        // Age V Orbital Space Station unlocks with OrbitalRocketry
        c.celebrations.clear();
        c.tech.researched.push(crate::sim::tech::Tech::OrbitalRocketry);
        let (station_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert!(station_insts.len() >= base_insts.len() + 20);
        assert!(station_insts.iter().all(|instance| {
            (0..4).all(|col| instance.model.col(col).as_ref().iter().all(|v| v.is_finite()))
                && instance.color.iter().all(|v| v.is_finite())
                && instance.emissive.iter().all(|v| v.is_finite())
        }));
    }

    #[test]
    fn viaduct_lanterns_and_awake_bot_headlamps_respect_fog() {
        let mut c = Colony::new(58);
        c.discovered.fill(255);
        c.buildings.clear();
        c.bots.clear();
        c.blueprints.clear();
        c.energy_arcs.clear();
        c.tunnels.clear();
        c.road_decks.clear();
        c.celebrations.clear();
        c.set_rally(None);

        let bridge = step_tile(c.core_tile, 3, 0);
        c.world.set_height(bridge, 4);
        c.road_decks.insert(bridge, 6);
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: bridge,
        });
        let bot_tile = step_tile(c.core_tile, 8, 0);
        c.bots.push(Bot::spawn(
            0,
            BotKind::Miner,
            bot_tile,
            0,
            1,
            crate::sim::bot::BotGenome::random_starter(58, 0),
            0,
        ));
        c.bots[0].energy = 100.0;

        let lantern_count = |insts: &[EInst]| {
            insts
                .iter()
                .filter(|i| {
                    i.color[..3] == [0.45, 0.92, 1.0]
                        && i.emissive == [0.30 * 0.95, 0.88 * 0.95, 1.0 * 0.95, 0.0]
                })
                .count()
        };
        let headlamp_count = |insts: &[EInst]| {
            insts
                .iter()
                .filter(|i| {
                    i.color[..3] == [1.0, 0.96, 0.84]
                        && i.emissive == [1.0 * 1.10, 0.92 * 1.10, 0.65 * 1.10, 0.0]
                })
                .count()
        };

        let (model_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert_eq!(lantern_count(&model_insts), 2);
        assert_eq!(headlamp_count(&model_insts), 1);
        let procedural_insts = build_scene_instances(&c, Vec3::ZERO, false).0;
        assert_eq!(lantern_count(&procedural_insts), 2);

        c.bots[0].energy = 0.0;
        let (depleted_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert_eq!(headlamp_count(&depleted_insts), 0);

        c.discovered.fill(0);
        let (hidden_insts, _) = build_scene_instances(&c, Vec3::ZERO, true);
        assert_eq!(lantern_count(&hidden_insts), 0);
        assert_eq!(headlamp_count(&hidden_insts), 0);
    }
}
