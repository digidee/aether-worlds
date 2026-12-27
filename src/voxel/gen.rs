//! M12 360° cube-sphere generator: 3D FBM noise sampled directly on
//! `tile_normal(face, u, v)` — guaranteed seamless across all 6 faces with
//! zero seams. Continents / oceans (`h < SEA_LEVEL`) / sandy beaches
//! (`h == SEA_LEVEL`) / grasslands & forests (6..=9) / rocky hills (10..11)
//! / alpine snow peaks (12..=14).
//!
//! Surface resource NODES — exactly the 4 harvestable types (trees, stone
//! boulders, iron veins, aether crystal spires) — scatter across the
//! continents with rich biome placement; a flat dry Grass landing plateau
//! at `(Face::PosY, 32, 32)` (radius 4, height 7) is guaranteed with a
//! generous starter ring (18 Wood / 14 Stone / 10 IronOre) within 6–18 tiles
//! so every colony boots from true scratch. Aether crystals begin beyond the
//! starter frontier. Mined nodes NEVER regrow (permanent Minecraft-style removal).

use noise::{Fbm, NoiseFn, Perlin};

use super::{Face, MAX_H, SEA_LEVEL, TileCoord, World, cube_to_sphere};
use super::PlanetTheme;
use crate::voxel::block::Block;

/// Guaranteed landing plateau: centre tile, forced height, flat radius.
pub const LANDING: TileCoord = TileCoord {
    face: Face::PosY,
    u: 32,
    v: 32,
};
pub const LANDING_H: u8 = 7;
pub const PLATEAU_R: i64 = 4;
/// M34: Aether Core is absent from the PosY starter basin. Every other cube
/// face is frontier terrain, regardless of its coordinate distance.
pub const AETHER_FRONTIER_DIST: i32 = 18;

fn in_aether_frontier(tile: TileCoord) -> bool {
    tile.face != Face::PosY || tile.face_dist(LANDING) >= i64::from(AETHER_FRONTIER_DIST)
}
/// Node scatter ring around the plateau (starter resources).
pub const NODE_RING_MIN: i64 = 6;
pub const NODE_RING_MAX: i64 = 18;
/// M17: starter meadow ring — contiguous flat grass shelf at `LANDING_H`
/// around the landing plateau (flat-only movement never soft-locks).
pub const MEADOW_MIN: i64 = PLATEAU_R + 1;
pub const MEADOW_MAX: i64 = PLATEAU_R + 4;

/// Deterministic per-cell hash (node scatter, decoration).
pub fn cell_hash(seed: u64, x: u64, y: u64, z: u64) -> u64 {
    let mut h = seed ^ (x << 32) ^ (y << 16) ^ z ^ 0x9E37_79B9_7F4A_7C15;
    h ^= h >> 33;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h
}

/// Allocation-free value noise on the integer lattice. Sampling a sphere
/// direction makes opposite cube-face edge positions agree exactly.
pub fn value_noise_3d(seed: u64, p: [f64; 3]) -> f64 {
    let x = p[0].floor();
    let y = p[1].floor();
    let z = p[2].floor();
    let f = [p[0] - x, p[1] - y, p[2] - z];
    let s = [
        f[0] * f[0] * (3.0 - 2.0 * f[0]),
        f[1] * f[1] * (3.0 - 2.0 * f[1]),
        f[2] * f[2] * (3.0 - 2.0 * f[2]),
    ];
    let corner = |dx: i64, dy: i64, dz: i64| {
        cell_hash(
            seed,
            (x as i64 + dx) as u64,
            (y as i64 + dy) as u64,
            (z as i64 + dz) as u64,
        ) as f64
            / (u64::MAX as f64)
    };
    let mut value = 0.0;
    for dz in 0..=1 {
        for dy in 0..=1 {
            for dx in 0..=1 {
                let weight = if dx == 0 { 1.0 - s[0] } else { s[0] }
                    * if dy == 0 { 1.0 - s[1] } else { s[1] }
                    * if dz == 0 { 1.0 - s[2] } else { s[2] };
                value += corner(dx, dy, dz) * weight;
            }
        }
    }
    value.clamp(0.0, 1.0)
}

/// Sparse natural underground chambers, revealed only when mining breaches them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NaturalCavern {
    Hollow,
    CrystalGrotto,
    MagmaPocket,
}

impl NaturalCavern {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hollow => "Subterranean Cavern",
            Self::CrystalGrotto => "Crystal Grotto",
            Self::MagmaPocket => "Magma Pocket",
        }
    }
}

pub fn underground_natural_cavern(
    seed: u64,
    theme: PlanetTheme,
    tile: TileCoord,
    depth: u8,
) -> Option<NaturalCavern> {
    if !(2..=5).contains(&depth)
        || (tile.face == Face::PosY && tile.face_dist(LANDING) <= 3)
    {
        return None;
    }
    let h = cell_hash(seed, tile.index() as u64, depth as u64, 0x4341_5645_u64);
    if h % 100 >= 4 {
        return None;
    }
    if depth <= 3 {
        if (h / 100).is_multiple_of(2)
            || matches!(theme, PlanetTheme::FrozenAlpine | PlanetTheme::AetherDesert)
        {
            Some(NaturalCavern::CrystalGrotto)
        } else {
            Some(NaturalCavern::Hollow)
        }
    } else if (h / 100).is_multiple_of(2) || theme == PlanetTheme::VolcanicIron {
        Some(NaturalCavern::MagmaPocket)
    } else {
        Some(NaturalCavern::CrystalGrotto)
    }
}

/// Deterministic, sparse underground strata sampled in spherical space.
pub fn underground_block(seed: u64, theme: PlanetTheme, tile: TileCoord, depth: u8) -> Block {
    if depth == 0 || depth > super::MAX_UNDERGROUND_DEPTH {
        return Block::Bedrock;
    }
    let n = tile.normal();
    let depth_offset = f64::from(depth) * 0.731;
    let vein = value_noise_3d(
        seed ^ 0xD3E5_0000,
        [
            f64::from(n.x) * 7.0 + depth_offset,
            f64::from(n.y) * 7.0 + depth_offset,
            f64::from(n.z) * 7.0 + depth_offset,
        ],
    );
    let detail = value_noise_3d(
        seed ^ 0x0AE_0000,
        [
            f64::from(n.x) * 19.0 - depth_offset,
            f64::from(n.y) * 19.0 - depth_offset,
            f64::from(n.z) * 19.0 - depth_offset,
        ],
    );
    let kind_noise = value_noise_3d(
        seed ^ 0xC17D_0000,
        [
            f64::from(n.x) * 31.0,
            f64::from(n.y) * 31.0,
            f64::from(n.z) * 31.0,
        ],
    );

    match depth {
        1 | 2 => {
            let (coal_threshold, copper_threshold) = match theme {
                PlanetTheme::Archipelago => (0.16, 0.32),
                PlanetTheme::FrozenAlpine => (0.30, 0.14),
                PlanetTheme::VolcanicIron => (0.26, 0.24),
                PlanetTheme::Terran | PlanetTheme::AetherDesert => (0.16, 0.14),
            };
            let coal = vein < coal_threshold;
            let copper = detail < copper_threshold;
            match (coal, copper) {
                (true, false) => Block::Coal,
                (false, true) => Block::CopperOre,
                (true, true) if kind_noise < 0.5 => Block::Coal,
                (true, true) => Block::CopperOre,
                (false, false) => Block::Stone,
            }
        }
        3 | 4 => {
            let (iron_threshold, quartz_threshold) = match theme {
                PlanetTheme::VolcanicIron => (0.32, 0.13),
                PlanetTheme::AetherDesert | PlanetTheme::FrozenAlpine => (0.16, 0.29),
                PlanetTheme::Terran | PlanetTheme::Archipelago => (0.16, 0.13),
            };
            let iron = vein < iron_threshold;
            let quartz = detail < quartz_threshold;
            match (iron, quartz) {
                (true, false) => Block::IronOre,
                (false, true) => Block::Quartz,
                (true, true) if kind_noise < 0.5 => Block::IronOre,
                (true, true) => Block::Quartz,
                (false, false) => Block::Stone,
            }
        }
        5 => {
            if detail < 0.025 {
                Block::Uranium
            } else {
                let titanium_threshold = if matches!(
                    theme,
                    PlanetTheme::VolcanicIron | PlanetTheme::FrozenAlpine
                ) {
                    0.32
                } else {
                    0.16
                };
                if vein < titanium_threshold {
                    Block::TitaniumOre
                } else {
                    Block::Obsidian
                }
            }
        }
        6 => {
            let uranium_threshold = if theme == PlanetTheme::VolcanicIron {
                0.13
            } else {
                0.07
            };
            let titanium_threshold = if theme == PlanetTheme::VolcanicIron {
                0.34
            } else {
                0.18
            };
            if detail < uranium_threshold {
                Block::Uranium
            } else if kind_noise < if theme == PlanetTheme::AetherDesert {
                0.24
            } else {
                0.07
            } {
                Block::AetherCore
            } else if vein < titanium_threshold {
                Block::TitaniumOre
            } else {
                Block::Obsidian
            }
        }
        _ => unreachable!(),
    }
}

/// Height-band surface palette (pure; used by `World::surface_block`).
/// Ocean floor / beaches => Sand, lowlands => kind top, rocky hills =>
/// kind sub, alpine => Snow (Obsidian on Volcanic).
pub fn surface_for(h: u8) -> Block {
    if h <= SEA_LEVEL {
        Block::Sand // ocean floor + beaches
    } else if h <= 9 {
        Block::Grass // grasslands / forests
    } else if h <= 11 {
        Block::Stone // rocky hills
    } else {
        Block::Snow // alpine peaks
    }
}

/// 360° cube-sphere generation (rich Terran planet: oceans, beaches,
/// grasslands, forests, hills, stone, iron ore, snow peaks, aether crystals).
pub fn generate(world: &mut World, seed: u64) {
    generate_themed(world, seed, world.theme);
}

/// M22 theme-aware generation. `PlanetTheme::Terran` reproduces the
/// ORIGINAL terrain EXACTLY (zero determinism drift); the 4 new planet
/// classes reshape geography / surface overlays / node abundance while
/// ALWAYS keeping the universal guarantee: flat dry `LANDING` plateau +
/// starter meadow ring with Wood / Stone / IronOre nodes.
pub fn generate_themed(world: &mut World, seed: u64, theme: PlanetTheme) {
    world.seed = seed;
    world.theme = theme;
    let s32 = seed as u32;

    // ---- Seamless 3D FBM sampled on tile normals (all 6 faces) ----
    let mut continent = Fbm::<Perlin>::new(s32 ^ 0xC077);
    continent.octaves = 4;
    continent.frequency = 1.0;
    let mut hills = Fbm::<Perlin>::new(s32 ^ 0xA5A5);
    hills.octaves = 3;
    hills.frequency = 1.0;
    let mut ridge = Fbm::<Perlin>::new(s32 ^ 0x9E1D);
    ridge.octaves = 3;
    ridge.frequency = 1.0;
    let mut forest = Fbm::<Perlin>::new(s32 ^ 0xF0EE);
    forest.octaves = 2;
    forest.frequency = 1.0;
    let iron_n = Perlin::new(s32 ^ 0x1E00);
    let aether_n = Perlin::new(s32 ^ 0xA374);

    // ---- Per-theme liquid palette (mesher + minimap read these) ----
    match theme {
        PlanetTheme::Terran => {
            world.water_tint = [0.10, 0.52, 0.72];
            world.ocean_glow = 0.05;
        }
        PlanetTheme::Archipelago => {
            // Bright turquoise-emerald tropical water.
            world.water_tint = [0.05, 0.66, 0.62];
            world.ocean_glow = 0.07;
        }
        PlanetTheme::FrozenAlpine => {
            // Deep glacial slate-blue water.
            world.water_tint = [0.16, 0.38, 0.62];
            world.ocean_glow = 0.05;
        }
        PlanetTheme::VolcanicIron => {
            // Glowing molten lava seas (emissive liquid quads).
            world.water_tint = [0.95, 0.30, 0.06];
            world.ocean_glow = 0.85;
        }
        PlanetTheme::AetherDesert => {
            // Deep oasis teal water.
            world.water_tint = [0.06, 0.46, 0.50];
            world.ocean_glow = 0.08;
        }
    }

    // ---- M22 per-theme geography modifiers ----
    // (continent offset, continent amplitude multiplier)
    let (c_off, c_amp) = match theme {
        PlanetTheme::Terran => (0.0, 1.0),
        // ~55% ocean: dramatic island chains / atolls requiring bridges.
        PlanetTheme::Archipelago => (-1.3, 1.0),
        // Tall craggy ridges & peaks (h up to 13+).
        PlanetTheme::FrozenAlpine => (0.0, 1.45),
        // Lava seas stay `is_water` at low elevation (bridges required).
        PlanetTheme::VolcanicIron => (0.0, 1.0),
        // Raised sea floor: oceans shrink to oasis basins (~18% water).
        PlanetTheme::AetherDesert => (1.9, 1.0),
    };

    // ---- Heightfield: continents + ridged alpine peaks + hills ----
    for &face in &Face::ALL {
        for u in 0..super::FACE_N {
            for v in 0..super::FACE_N {
                let d = cube_to_sphere(face, u as f32 + 0.5, v as f32 + 0.5);
                let p = [d.x as f64, d.y as f64, d.z as f64];
                let c = continent.get([p[0] * 1.7, p[1] * 1.7, p[2] * 1.7]);
                let mut h = SEA_LEVEL as f64 + c * 6.5 * c_amp + c_off;
                // Ridged alpine peaks masked by continentality.
                if c > 0.12 {
                    let r = (1.0 - ridge.get([p[0] * 2.3, p[1] * 2.3, p[2] * 2.3]).abs() * 2.4)
                        .max(0.0);
                    h += r * 6.5 * ((c - 0.12) / 0.35).min(1.0);
                }
                h += hills.get([p[0] * 5.0, p[1] * 5.0, p[2] * 5.0]) * 1.1;
                let t = TileCoord::new(face, u, v);
                world.heights[t.index()] = (h.round() as i64).clamp(1, MAX_H as i64) as u8;
            }
        }
    }

    // ---- M22 themed surface overlays (before the plateau/meadow so the
    // universal starter ring always stays flat GRASS) ----
    if theme != PlanetTheme::Terran {
        for &face in &Face::ALL {
            for u in 0..super::FACE_N {
                for v in 0..super::FACE_N {
                    let t = TileCoord::new(face, u, v);
                    let h = world.height(t);
                    if h < SEA_LEVEL {
                        continue; // oceans stay clear
                    }
                    let overlay = match theme {
                        PlanetTheme::FrozenAlpine if h >= 11 => Some(Block::Ice),
                        PlanetTheme::FrozenAlpine if h >= 8 => Some(Block::Snow),
                        PlanetTheme::VolcanicIron if h >= 10 => Some(Block::Obsidian),
                        PlanetTheme::VolcanicIron if h >= 8 => Some(Block::Stone),
                        PlanetTheme::VolcanicIron => Some(Block::Dirt), // dark ash valleys
                        PlanetTheme::AetherDesert if (5..=8).contains(&h) => Some(Block::Sand), // rolling dunes
                        _ => None,
                    };
                    if let Some(b) = overlay {
                        world.overlay.insert(t, b);
                    }
                }
            }
        }
    }

    // ---- Guaranteed flat dry Grass landing plateau ----
    for du in -PLATEAU_R..=PLATEAU_R {
        for dv in -PLATEAU_R..=PLATEAU_R {
            let u = (LANDING.u as i64 + du) as u32;
            let v = (LANDING.v as i64 + dv) as u32;
            let t = TileCoord::new(Face::PosY, u, v);
            world.heights[t.index()] = LANDING_H;
            world.overlay.insert(t, Block::Grass);
        }
    }

    // ---- Surface resource nodes: forests, boulders, iron veins, spires ----
    scatter_nodes(world, seed, theme, &forest, &iron_n, &aether_n);
    // ---- Guaranteed starter nodes within 6–18 tiles of the plateau ----
    guarantee_starter_nodes(world, seed);
    // ---- M34: guaranteed global Aether supply beyond the starter basin ----
    guarantee_frontier_aether(world, seed);
    // ---- M17: flat starter meadow ring (flat-only movement guarantee) ----
    guarantee_starter_meadow(world, seed);
    // ---- Constructive starter-solvability invariant after all nodes exist ----
    ensure_starter_solvability(world, seed);
    // ---- Phase 5: one biome-matched signature landmark per cube face ----
    generate_landmarks(world, seed);

    // Mineral helpers edit heights directly during deterministic generation;
    // rebuild every occupancy column once all terrain and nodes are final.
    world.sync_solid_from_heights();
    world.dirty_all();
}

/// M13: mineral nodes ARE full raised 1x1x1 terrain voxels: bump the tile
/// +1 (capped at MAX_H) and paint the mineral as the surface block, so the
/// resource reads as authentic Minecraft terrain instead of a floating
/// pebble. The LANDING plateau is never altered (stays flat + grass).
fn raise_mineral_voxel(world: &mut World, t: TileCoord, kind: Block) {
    if t.face_dist(LANDING) <= PLATEAU_R {
        return;
    }
    if world.height(t) < SEA_LEVEL {
        return; // oceans stay clear
    }
    if world.overlay.get(&t) == Some(&kind) {
        return;
    }
    let idx = t.index();
    world.heights[idx] = (world.heights[idx] + 1).min(MAX_H);
    world.overlay.insert(t, kind);
}

/// Place one deterministic, biome-matched landmark on every cube-sphere face.
///
/// The landing face is kept outside the initial reveal so a fresh planet does
/// not immediately grant a landmark reward. Other faces prefer the central
/// 33x33 area. A dry fallback tile is constructed only for synthetic worlds
/// (or unusually dense generated worlds) that have no suitable ring tile.
pub fn generate_landmarks(world: &mut World, seed: u64) {
    world.landmarks.clear();
    let kind = world.theme.signature_landmark();
    let center_u = super::FACE_N / 2;

    for &face in &Face::ALL {
        let center = TileCoord::new(face, center_u, center_u);
        let min_radius = if face == Face::PosY { 21 } else { 0 };
        let max_radius = if face == Face::PosY {
            (super::FACE_N / 2 - 1) as i32
        } else {
            16
        };
        let mut chosen = None;

        // Search outward one Chebyshev ring at a time, so "near center" is a
        // hard placement rule rather than a preference that can be lost to a
        // distant ocean or mineral scatter.
        for radius in min_radius..=max_radius {
            let mut ring = Vec::new();
            for dv in -radius..=radius {
                for du in -radius..=radius {
                    if du.abs().max(dv.abs()) != radius {
                        continue;
                    }
                    let tile = super::step_tile(center, du, dv);
                    if tile.face != face {
                        continue;
                    }
                    if face == Face::PosY && tile.face_dist(LANDING) < 12 {
                        continue;
                    }
                    if world.node_at(tile).is_some() || world.is_water(tile) {
                        continue;
                    }
                    if matches!(world.surface_block(tile), Block::Water | Block::Lava) {
                        continue;
                    }
                    ring.push(tile);
                }
            }
            if !ring.is_empty() {
                let h = cell_hash(seed, face as u64, radius as u64, 0x4c4d_524b_u64);
                chosen = Some(ring[(h % ring.len() as u64) as usize]);
                break;
            }
        }

        let tile = chosen.unwrap_or_else(|| {
            // Synthetic World::new values are entirely water. Keep the same
            // spatial rules in the fallback, then make the selected tile dry.
            let mut fallback = Vec::new();
            for u in 0..super::FACE_N {
                for v in 0..super::FACE_N {
                    let candidate = TileCoord::new(face, u, v);
                    if face == Face::PosY {
                        if candidate.face_dist(LANDING) < 12 {
                            continue;
                        }
                    } else if candidate.face_dist(center) > 16 {
                        continue;
                    }
                    fallback.push(candidate);
                }
            }
            let h = cell_hash(seed, face as u64, 0xffff_ffff_u64, 0x4c4d_524b_u64);
            fallback[(h % fallback.len() as u64) as usize]
        });

        // A fallback may land on a node or water. Remove only that node and
        // raise/replace the surface; normal generated worlds never need this.
        world.nodes.retain(|node| node.tile != tile);
        if world.is_water(tile)
            || matches!(world.surface_block(tile), Block::Water | Block::Lava)
        {
            let h = world.height(tile).max(SEA_LEVEL);
            world.heights[tile.index()] = h;
            world.overlay.insert(tile, surface_for(h));
        }
        world.landmarks.push(super::BiomeLandmark { tile, kind });
    }

    world.sync_solid_from_heights();
    world.dirty_all();
}

/// Push a surface node; mineral kinds additionally raise into full terrain
/// voxels (M13). Wood/trees keep standing on the grass as before.
fn place_node(world: &mut World, t: TileCoord, kind: Block) {
    world.nodes.push(super::SurfaceNode { tile: t, kind });
    if matches!(kind, Block::Stone | Block::IronOre | Block::AetherCore) {
        raise_mineral_voxel(world, t, kind);
    }
}

/// M22 per-theme node scatter tuning. `Terran` keeps the ORIGINAL
/// probabilities EXACTLY (zero drift); the other classes shift wood /
/// stone / iron / aether abundance per the milestone spec.
struct NodeTune {
    /// `hsh % 100 < wood_pct` gates forest trees.
    wood_pct: u64,
    /// Forest noise threshold for trees.
    forest_min: f64,
    /// Archipelago: extra wood right on the coast lines.
    coastal_wood: bool,
    /// Rocky boulder probability on hills (h >= 10).
    stone_rocky: u64,
    /// Scattered outcrop probability on any dry land.
    stone_scatter: u64,
    /// Iron band on rocky highlands: `iron_lo..iron_hi` (exclusive) of
    /// `hsh % 100`. Terran keeps the ORIGINAL 22..38 exactly.
    iron_lo: u64,
    iron_hi: u64,
    /// Iron noise-patch threshold.
    iron_noise: f64,
    /// Aether crystal noise threshold (lower = more veins).
    aether_min: f64,
}

fn node_tune(theme: PlanetTheme) -> NodeTune {
    match theme {
        PlanetTheme::Terran => NodeTune {
            wood_pct: 30,
            forest_min: 0.02,
            coastal_wood: false,
            stone_rocky: 22,
            stone_scatter: 3,
            iron_lo: 22,
            iron_hi: 38,
            iron_noise: 0.44,
            aether_min: 0.54,
        },
        // Rich coastal timber + plentiful bridges fuel.
        PlanetTheme::Archipelago => NodeTune {
            wood_pct: 48,
            forest_min: -0.06,
            coastal_wood: true,
            stone_rocky: 22,
            stone_scatter: 3,
            iron_lo: 22,
            iron_hi: 38,
            iron_noise: 0.44,
            aether_min: 0.54,
        },
        // +40% Stone & IronOre (scarcer timber on the ice).
        PlanetTheme::FrozenAlpine => NodeTune {
            wood_pct: 26,
            forest_min: 0.02,
            coastal_wood: false,
            stone_rocky: 31,
            stone_scatter: 4,
            iron_lo: 31,
            iron_hi: 53,
            iron_noise: 0.31,
            aether_min: 0.54,
        },
        // +60% IronOre, ~35% fewer Wood trees.
        PlanetTheme::VolcanicIron => NodeTune {
            wood_pct: 20,
            forest_min: 0.02,
            coastal_wood: false,
            stone_rocky: 24,
            stone_scatter: 3,
            iron_lo: 35,
            iron_hi: 61,
            iron_noise: 0.27,
            aether_min: 0.54,
        },
        // 2x AetherCore veins, scarcer oasis Wood clusters.
        PlanetTheme::AetherDesert => NodeTune {
            wood_pct: 18,
            forest_min: 0.02,
            coastal_wood: false,
            stone_rocky: 22,
            stone_scatter: 3,
            iron_lo: 22,
            iron_hi: 38,
            iron_noise: 0.44,
            aether_min: 0.27,
        },
    }
}

/// Scatter the 4 harvestable surface node types over every face
/// (deterministic): trees in lush forests, boulders on hills, iron veins on
/// rocky highlands, rare aether crystal spires (extra rich on CrystalWorld).
fn scatter_nodes(
    world: &mut World,
    seed: u64,
    theme: PlanetTheme,
    forest: &Fbm<Perlin>,
    iron_n: &Perlin,
    aether_n: &Perlin,
) {
    let tune = node_tune(theme);
    for &face in &Face::ALL {
        for u in 0..super::FACE_N {
            for v in 0..super::FACE_N {
                let t = TileCoord::new(face, u, v);
                let h = world.height(t);
                if h < SEA_LEVEL {
                    continue; // oceans stay clear
                }
                let d = t.normal();
                let p = [d.x as f64, d.y as f64, d.z as f64];
                let hsh = cell_hash(seed, t.index() as u64, 0, 0);
                let plateau_clear = t.face_dist(LANDING) > PLATEAU_R + 1;
                // M22 Archipelago: coastal tiles get a wood bonus.
                let coastal = tune.coastal_wood
                    && [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|&(a, b)| world.height(super::step_tile(t, a, b)) <= SEA_LEVEL);
                let frontier = in_aether_frontier(t);
                let iron_noise_min = if frontier {
                    tune.iron_noise - 0.08
                } else {
                    tune.iron_noise
                };
                // Dense voxel forests on grassland (trees = bare-hands Wood).
                if plateau_clear
                    && (6..=9).contains(&h)
                    && surface_for(h) == Block::Grass
                    && (forest.get([p[0] * 2.6, p[1] * 2.6, p[2] * 2.6]) > tune.forest_min
                        || (coastal && hsh % 100 < 45))
                    && hsh % 100 < tune.wood_pct
                {
                    place_node(world, t, Block::Wood);
                    continue;
                }
                // Rocky boulders on hills + scattered stone outcrops.
                if (h >= 10 && hsh % 100 < tune.stone_rocky)
                    || (hsh % 100 < tune.stone_scatter && h >= SEA_LEVEL)
                {
                    place_node(world, t, Block::Stone);
                    continue;
                }
                // Iron veins: rocky hills/highlands + noise patches. Sparser on
                // the home face (PosY) so late-game Iron requires expanding
                // across seams onto neighboring faces of the globe.
                let home_iron_sparse = face != Face::PosY || hsh.is_multiple_of(4);
                if home_iron_sparse
                    && ((h >= 10 && (tune.iron_lo..tune.iron_hi).contains(&(hsh % 100)))
                        || (h >= 7
                            && iron_n.get([p[0] * 2.0, p[1] * 2.0, p[2] * 2.0]) > iron_noise_min
                            && hsh.is_multiple_of(3)))
                {
                    place_node(world, t, Block::IronOre);
                    continue;
                }
                // M34: crystals are frontier-only and concentrated on the 5
                // outer faces of the globe so colonies must send scouts &
                // orbital observers across multiple hemispheres for Starship Aether.
                if face != Face::PosY
                    && frontier
                    && h >= 8
                    && aether_n.get([p[0] * 1.5, p[1] * 1.5, p[2] * 1.5])
                        > tune.aether_min * 0.5
                    && hsh.is_multiple_of(3)
                {
                    place_node(world, t, Block::AetherCore);
                }
            }
        }
    }
}

/// BFS tile ring (step_tile across seams) around the plateau; force-place
/// the generous M12 starter set (18 trees / 14 boulders / 10 iron veins /
/// 6 aether spires) within NODE_RING_MIN..=NODE_RING_MAX tiles so every
/// colony — on every planet kind — can bootstrap from true scratch.
fn guarantee_starter_nodes(world: &mut World, seed: u64) {
    use std::collections::{HashMap, HashSet, VecDeque};
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((LANDING, 0i64));
    seen.insert(LANDING);
    let mut ring: Vec<(TileCoord, i64)> = Vec::new();
    while let Some((t, d)) = queue.pop_front() {
        if d >= NODE_RING_MAX {
            continue;
        }
        if d >= NODE_RING_MIN && world.height(t) >= SEA_LEVEL {
            ring.push((t, d));
        }
        for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let n = super::step_tile(t, du, dv);
            if seen.insert(n) {
                queue.push_back((n, d + 1));
            }
        }
    }
    // Deterministic candidate order.
    ring.sort_by_key(|&(t, _)| cell_hash(seed ^ 0x51D4, t.index() as u64, 0, 0));
    // ---- Guaranteed starter nodes within 6–18 tiles of the plateau ----
    // M34: AetherCore is deliberately absent; only bootstrap resources remain.
    let need: [(Block, usize); 3] = [
        (Block::Wood, 18),
        (Block::Stone, 14),
        (Block::IronOre, 10),
    ];
    let mut used: HashSet<TileCoord> = HashSet::new();
    let mut placed: HashMap<Block, usize> = HashMap::new();
    for &(t, _) in &ring {
        for &(kind, want) in need.iter() {
            if placed.get(&kind).copied().unwrap_or(0) >= want {
                continue;
            }
            if used.contains(&t) || world.node_at(t).is_some() {
                continue;
            }
            // Trees prefer grass; everything else any dry land.
            if kind == Block::Wood {
                let h = world.height(t);
                if !(6..=9).contains(&h) || surface_for(h) != Block::Grass {
                    continue;
                }
            }
            place_node(world, t, kind);
            used.insert(t);
            *placed.entry(kind).or_insert(0) += 1;
        }
        if need.iter().all(|&(k, w)| placed.get(&k).copied().unwrap_or(0) >= w) {
            break;
        }
    }
    // Absolute guarantee: if the ring was too poor (tiny continents), force
    // the remainder onto the nearest dry tiles regardless of preference.
    let fallback: Vec<super::TileCoord> = ring.iter().map(|&(t, _)| t).filter(|t| !used.contains(t)).collect();
    let mut fallback = fallback.into_iter();
    for &(kind, want) in need.iter() {
        let mut have = placed.get(&kind).copied().unwrap_or(0);
        while have < want {
            let Some(t) = fallback.next() else { break };
            used.insert(t);
            place_node(world, t, kind);
            have += 1;
        }
        placed.insert(kind, have);
    }
}

/// Guarantee frontier AetherCore deposits spread across the entire 6-face
/// globe: 6 on the far rim of PosY (Chebyshev 22..28) plus 4 on each of the
/// 5 outer faces so colonies organically explore across the planet.
fn guarantee_frontier_aether(world: &mut World, seed: u64) {
    let place_aether = |world: &mut World, tile: TileCoord| {
        if world.is_water(tile) || matches!(world.surface_block(tile), Block::Water | Block::Lava) {
            world.heights[tile.index()] = SEA_LEVEL;
            world.overlay.insert(tile, Block::Sand);
        }
        place_node(world, tile, Block::AetherCore);
    };

    // 2 trace deposits on the far rim of the landing face (24..=28) to hint
    // at Aether; major veins live across the 5 outer faces of the cube-sphere.
    let mut rim = Vec::new();
    for u in 0..super::FACE_N {
        for v in 0..super::FACE_N {
            let tile = TileCoord::new(Face::PosY, u, v);
            let d = tile.face_dist(LANDING);
            if (24..=28).contains(&d) && world.node_at(tile).is_none() {
                rim.push(tile);
            }
        }
    }
    rim.sort_by_key(|&tile| (cell_hash(seed ^ 0xA37E_2024, tile.index() as u64, 0, 0), tile.index()));
    for tile in rim.into_iter().take(2) {
        place_aether(world, tile);
    }

    // 6 deposits spread onto each of the 5 outer faces of the cube-sphere (30 total).
    for &face in &Face::ALL {
        if face == Face::PosY {
            continue;
        }
        let mut face_tiles = Vec::new();
        for u in 4..(super::FACE_N - 4) {
            for v in 4..(super::FACE_N - 4) {
                let tile = TileCoord::new(face, u, v);
                if world.node_at(tile).is_none() {
                    face_tiles.push(tile);
                }
            }
        }
        face_tiles.sort_by_key(|&tile| {
            (cell_hash(seed ^ 0xA37E_5F4C, tile.index() as u64, 0, 0), tile.index())
        });
        for tile in face_tiles.into_iter().take(6) {
            place_aether(world, tile);
        }
    }
}

/// M17: level every dry tile of the BFS ring `MEADOW_MIN..=max_d` around
/// the landing plateau to a contiguous flat grass shelf at `LANDING_H`
/// (mineral-overlay tiles keep their mineral at ground level). Returns the
/// leveled tiles in deterministic order.
fn level_meadow_ring(world: &mut World, max_d: i64) -> Vec<TileCoord> {
    use std::collections::{HashSet, VecDeque};
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((LANDING, 0i64));
    seen.insert(LANDING);
    let mut meadow: Vec<TileCoord> = Vec::new();
    while let Some((t, d)) = queue.pop_front() {
        if d >= max_d {
            continue;
        }
        if d >= MEADOW_MIN && world.height(t) >= SEA_LEVEL {
            meadow.push(t);
        }
        for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let n = super::step_tile(t, du, dv);
            if seen.insert(n) {
                queue.push_back((n, d + 1));
            }
        }
    }
    meadow.sort_by_key(|t| cell_hash(0x4D45_4144, t.index() as u64, 0, 0));
    for &t in &meadow {
        let keep_mineral = matches!(
            world.overlay.get(&t),
            Some(Block::Stone) | Some(Block::IronOre) | Some(Block::AetherCore)
        );
        world.heights[t.index()] = LANDING_H;
        if !keep_mineral {
            world.overlay.insert(t, Block::Grass);
        }
    }
    meadow
}

/// M17: flat starter meadow — because off-road movement is strictly flat
/// (Δh == 0), a fresh planet must NEVER soft-lock at tick 0: level a
/// contiguous meadow ring to `LANDING_H` and force 12 Wood / 8 Stone /
/// 6 IronOre starter nodes onto it (all adjacent to flat ground). AetherCore
/// remains beyond the meadow frontier. Tiny continents extend the leveled
/// ring until it can host the forced set.
fn guarantee_starter_meadow(world: &mut World, _seed: u64) {
    use std::collections::HashSet;
    let need: [(Block, usize); 3] = [
        (Block::Wood, 12),
        (Block::Stone, 8),
        (Block::IronOre, 6),
    ];
    let want_total: usize = need.iter().map(|&(_, w)| w).sum();
    let mut meadow = level_meadow_ring(world, MEADOW_MAX);
    // Tiny continents: extend the leveled ring until it can host the set.
    if meadow.len() < want_total {
        let extra = level_meadow_ring(world, MEADOW_MAX + 6);
        let mut seen: HashSet<TileCoord> = meadow.iter().copied().collect();
        meadow.extend(extra.into_iter().filter(|t| seen.insert(*t)));
    }
    let mut placed: std::collections::HashMap<Block, usize> =
        std::collections::HashMap::new();
    let mut used: HashSet<TileCoord> = HashSet::new();
    for &t in &meadow {
        for &(kind, want) in need.iter() {
            if placed.get(&kind).copied().unwrap_or(0) >= want {
                continue;
            }
            if used.contains(&t) || world.node_at(t).is_some() {
                continue;
            }
            place_node(world, t, kind);
            used.insert(t);
            *placed.entry(kind).or_insert(0) += 1;
        }
        if need.iter().all(|&(k, w)| placed.get(&k).copied().unwrap_or(0) >= w) {
            break;
        }
    }
}

/// Minimum reachable starter nodes required to bootstrap the first industry
/// chain without relying on a fortunate scatter.
const STARTER_SOLVABILITY_NEED: [(Block, usize); 3] = [
    (Block::Wood, 18),
    (Block::Stone, 18),
    (Block::IronOre, 10),
];

/// Flat, dry tiles connected to the landing center by cardinal steps at the
/// center's elevation. Non-flat and water tiles are not traversed.
fn flat_starter_basin(world: &World) -> std::collections::HashSet<TileCoord> {
    use std::collections::{HashSet, VecDeque};

    let core_h = world.height(LANDING);
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    let mut basin = HashSet::new();
    seen.insert(LANDING);
    queue.push_back((LANDING, 0i64));
    while let Some((tile, distance)) = queue.pop_front() {
        if world.height(tile) != core_h || world.is_water(tile) {
            continue;
        }
        basin.insert(tile);
        if distance >= NODE_RING_MAX {
            continue;
        }
        for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let next = super::step_tile(tile, du, dv);
            if world.height(next) == core_h
                && !world.is_water(next)
                && seen.insert(next)
            {
                queue.push_back((next, distance + 1));
            }
        }
    }
    basin
}

/// Count each reachable node tile once. A node on a flat basin tile or on a
/// cardinal neighbor can be worked from that basin.
fn starter_counts_in_basin(
    world: &World,
    basin: &std::collections::HashSet<TileCoord>,
) -> [usize; 3] {
    use std::collections::HashSet;

    let mut counts = [0usize; 3];
    let mut seen: [HashSet<TileCoord>; 3] = std::array::from_fn(|_| HashSet::new());
    for node in &world.nodes {
        let Some(index) = STARTER_SOLVABILITY_NEED
            .iter()
            .position(|&(kind, _)| kind == node.kind)
        else {
            continue;
        };
        if world.is_water(node.tile) {
            continue;
        }
        let on_or_adjacent = basin.contains(&node.tile)
            || [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .any(|(du, dv)| basin.contains(&super::step_tile(node.tile, du, dv)));
        if on_or_adjacent && seen[index].insert(node.tile) {
            counts[index] += 1;
        }
    }
    counts
}

#[cfg(test)]
fn starter_reachable_counts(world: &World) -> [usize; 3] {
    let basin = flat_starter_basin(world);
    starter_counts_in_basin(world, &basin)
}

/// Deterministic empty dry tiles on or beside the flat starter basin. The
/// flags let the stamper preserve both the basin and the landing pad when a
/// mineral would otherwise be raised into a navigation barrier.
fn starter_stamp_candidates(
    world: &World,
    basin: &std::collections::HashSet<TileCoord>,
    seed: u64,
) -> Vec<(TileCoord, bool, bool)> {
    use std::collections::HashSet;

    let occupied: HashSet<TileCoord> = world.nodes.iter().map(|node| node.tile).collect();
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for &tile in basin {
        let neighbours = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .map(|(du, dv)| super::step_tile(tile, du, dv));
        for candidate in std::iter::once(tile).chain(neighbours) {
            if !seen.insert(candidate)
                || candidate.face_dist(LANDING) < 4
                || world.is_water(candidate)
                || occupied.contains(&candidate)
            {
                continue;
            }
            candidates.push((
                candidate,
                basin.contains(&candidate),
                candidate.face_dist(LANDING) <= PLATEAU_R,
            ));
        }
    }
    candidates.sort_by_key(|&(tile, inside, on_pad)| {
        (
            on_pad,
            inside,
            cell_hash(seed ^ 0x057A_7E12, tile.index() as u64, 0, 0),
            tile.index(),
        )
    });
    candidates
}

/// Constructive world-gen invariant: every landing basin can bootstrap
/// Sawmill -> Stonecutter -> Smelter without depending on a rich natural
/// scatter. Existing dry candidates are used first; if they are insufficient,
/// adjacent rim tiles are raised to the basin elevation before stamping the
/// shortfall without overwriting existing nodes.
fn ensure_starter_solvability(world: &mut World, seed: u64) {
    let basin = flat_starter_basin(world);
    let candidates = starter_stamp_candidates(world, &basin, seed);
    let counts = starter_counts_in_basin(world, &basin);
    let mut remaining: [usize; 3] = std::array::from_fn(|index| {
        STARTER_SOLVABILITY_NEED[index].1.saturating_sub(counts[index])
    });
    let mut candidates = candidates.into_iter();

    // Share scarce empty tiles between resource types instead of letting the
    // first type consume every candidate before the next type is stamped.
    loop {
        let mut placed_any = false;
        for index in [2, 1, 0] {
            if remaining[index] == 0 {
                continue;
            }
            let kind = STARTER_SOLVABILITY_NEED[index].0;
            for (tile, inside, on_pad) in candidates.by_ref() {
                if world.node_at(tile).is_some()
                    || world.is_water(tile)
                    || tile.face_dist(LANDING) < 4
                {
                    continue;
                }
                if kind == Block::Wood || (!inside && !on_pad) {
                    place_node(world, tile, kind);
                } else {
                    // Ground-level mineral nodes are valid (and mesh with a
                    // small nodule). Keeping these tiles flat preserves the
                    // connected basin and the guaranteed landing plateau.
                    world.nodes.push(super::SurfaceNode { tile, kind });
                }
                remaining[index] -= 1;
                placed_any = true;
                break;
            }
        }
        if !placed_any {
            break;
        }
    }

    if remaining.iter().any(|&shortfall| shortfall > 0) {
        use std::collections::HashSet;

        let core_h = world.height(LANDING);
        let occupied: HashSet<TileCoord> = world.nodes.iter().map(|node| node.tile).collect();
        let mut seen = HashSet::new();
        let mut rim = Vec::new();
        for &tile in &basin {
            for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let candidate = super::step_tile(tile, du, dv);
                if candidate.face_dist(LANDING) >= 4
                    && !occupied.contains(&candidate)
                    && seen.insert(candidate)
                {
                    rim.push(candidate);
                }
            }
        }
        rim.sort_by_key(|&tile| {
            (
                cell_hash(seed ^ 0x057A_7E12, tile.index() as u64, 0, 0),
                tile.index(),
            )
        });

        let mut rim = rim.into_iter();
        let mut heights_changed = false;
        loop {
            let mut placed_any = false;
            for index in [2, 1, 0] {
                if remaining[index] == 0 {
                    continue;
                }
                let Some(tile) = rim.next() else {
                    continue;
                };
                if world.height(tile) != core_h {
                    world.heights[tile.index()] = core_h;
                    heights_changed = true;
                }
                // Keep the raised shoreline flat and connected to the basin.
                world.nodes.push(super::SurfaceNode {
                    tile,
                    kind: STARTER_SOLVABILITY_NEED[index].0,
                });
                remaining[index] -= 1;
                placed_any = true;
            }
            if !placed_any {
                break;
            }
        }
        if heights_changed {
            world.sync_solid_from_heights();
        }
    }
    debug_assert!(
        remaining.iter().all(|&shortfall| shortfall == 0),
        "starter solvability shortfall: {remaining:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underground_is_deterministic_on_every_face_depth_and_seed() {
        for &seed in &[0, 1, u64::MAX] {
            for &theme in &PlanetTheme::ALL {
                for &face in &Face::ALL {
                    let tile = TileCoord::new(face, 17, 43);
                    for depth in 0..=7 {
                        assert_eq!(
                            underground_block(seed, theme, tile, depth),
                            underground_block(seed, theme, tile, depth)
                        );
                    }
                    assert_eq!(underground_block(seed, theme, tile, 0), Block::Bedrock);
                    assert_eq!(underground_block(seed, theme, tile, 7), Block::Bedrock);
                }
            }
        }
        for point in [
            [-2.75, -1.25, 0.5],
            [0.0, 0.0, 0.0],
            [3.2, -4.8, 7.1],
        ] {
            let a = value_noise_3d(42, point);
            assert_eq!(a, value_noise_3d(42, point));
            assert!((0.0..=1.0).contains(&a));
        }
    }

    #[test]
    fn underground_has_only_legal_blocks_and_tool_tiers() {
        for &theme in &PlanetTheme::ALL {
            for &face in &Face::ALL {
                for u in (0..64).step_by(7) {
                    for v in (0..64).step_by(11) {
                        let tile = TileCoord::new(face, u, v);
                        for depth in 1..=6 {
                            let block = underground_block(91, theme, tile, depth);
                            let legal = match depth {
                                1 | 2 => matches!(
                                    block,
                                    Block::Stone | Block::Coal | Block::CopperOre
                                ),
                                3 | 4 => matches!(block, Block::Stone | Block::IronOre | Block::Quartz),
                                5 => matches!(block, Block::Obsidian | Block::TitaniumOre | Block::Uranium),
                                6 => matches!(
                                    block,
                                    Block::Obsidian | Block::TitaniumOre | Block::Uranium | Block::AetherCore
                                ),
                                _ => unreachable!(),
                            };
                            assert!(legal, "{theme:?} {block:?} at depth {depth}");
                            let expected_tier = match block {
                                Block::Stone | Block::Coal | Block::CopperOre => 1,
                                Block::IronOre | Block::Quartz => 2,
                                Block::Obsidian | Block::TitaniumOre => 3,
                                Block::Uranium | Block::AetherCore => 4,
                                _ => unreachable!(),
                            };
                            assert_eq!(block.min_tool_tier_at_depth(depth), expected_tier);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn underground_biome_minerals_differ_from_terran() {
        fn count(theme: PlanetTheme, depth: u8, kind: Block) -> usize {
            let mut count = 0;
            for &face in &Face::ALL {
                for u in 0..64 {
                    for v in 0..64 {
                        count += usize::from(underground_block(
                            2026, theme, TileCoord::new(face, u, v), depth,
                        ) == kind);
                    }
                }
            }
            count
        }
        for (theme, depth, kind) in [
            (PlanetTheme::VolcanicIron, 3, Block::IronOre),
            (PlanetTheme::VolcanicIron, 5, Block::TitaniumOre),
            (PlanetTheme::AetherDesert, 3, Block::Quartz),
            (PlanetTheme::AetherDesert, 6, Block::AetherCore),
            (PlanetTheme::Archipelago, 1, Block::CopperOre),
        ] {
            let terran = count(PlanetTheme::Terran, depth, kind);
            let themed = count(theme, depth, kind);
            assert!(terran > 0, "missing Terran {kind:?} at depth {depth}");
            assert!(
                themed > terran,
                "{theme:?} {kind:?} at depth {depth}: {themed} <= Terran {terran}"
            );
        }
    }

    fn mk(seed: u64) -> World {
        let mut w = World::new(seed);
        generate(&mut w, seed);
        w
    }

    #[test]
    fn landing_plateau_is_flat_dry_and_grass() {
        let w = mk(7);
        for du in -PLATEAU_R..=PLATEAU_R {
            for dv in -PLATEAU_R..=PLATEAU_R {
                let t = TileCoord::new(Face::PosY, (LANDING.u as i64 + du) as u32, (LANDING.v as i64 + dv) as u32);
                assert_eq!(w.height(t), LANDING_H, "plateau height {t:?}");
                assert!(w.height(t) >= SEA_LEVEL, "plateau dry");
                assert_eq!(w.surface_block(t), Block::Grass, "plateau grass {t:?}");
            }
        }
    }

    #[test]
    fn starter_nodes_ring_the_plateau() {
        let w = mk(11);
        let need = [
            (Block::Wood, 18usize),
            (Block::Stone, 14),
            (Block::IronOre, 10),
        ];
        let census = w.node_census();
        for (kind, want) in need {
            let near = w
                .nodes
                .iter()
                .filter(|n| n.kind == kind && n.tile.face_dist(LANDING) <= NODE_RING_MAX)
                .count();
            assert!(
                near >= want,
                "seed 11: {kind:?} near plateau: {near} < {want}"
            );
            assert!(census.get(&kind).copied().unwrap_or(0) >= want);
        }
        assert!(
            census.get(&Block::AetherCore).copied().unwrap_or(0) >= 24,
            "global AetherCore count must cover the explored globe"
        );
        let near_starter = w
            .nodes
            .iter()
            .filter(|n| n.kind == Block::AetherCore && n.tile.face_dist(LANDING) < 16)
            .count();
        assert_eq!(near_starter, 0, "starter basin must not reveal AetherCore");
        let near_frontier = w
            .nodes
            .iter()
            .filter(|n| {
                n.kind == Block::AetherCore
                    && (20..=28).contains(&n.tile.face_dist(LANDING))
            })
            .count();
        assert!(near_frontier >= 2, "frontier AetherCore: {near_frontier}");
        let outer_aether = w
            .nodes
            .iter()
            .filter(|n| n.kind == Block::AetherCore && n.tile.face != Face::PosY)
            .count();
        assert!(outer_aether >= 24, "outer-face AetherCore: {outer_aether}");
        // M12: NO decorative ore nodes scattered any more.
        assert_eq!(census.get(&Block::Coal).copied(), None);
        assert_eq!(census.get(&Block::CopperOre).copied(), None);
        assert_eq!(census.get(&Block::Quartz).copied(), None);
        assert_eq!(census.get(&Block::TitaniumOre).copied(), None);
    }

    #[test]
    fn starter_meadow_is_flat_and_stocked() {
        let w = mk(7);
        // BFS ring MEADOW_MIN..=MEADOW_MAX around LANDING.
        use std::collections::{HashSet, VecDeque};
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((LANDING, 0i64));
        seen.insert(LANDING);
        let mut meadow: Vec<TileCoord> = Vec::new();
        while let Some((t, d)) = queue.pop_front() {
            if d >= MEADOW_MAX {
                continue;
            }
            if d >= MEADOW_MIN && w.height(t) >= SEA_LEVEL {
                meadow.push(t);
            }
            for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let n = crate::voxel::step_tile(t, du, dv);
                if seen.insert(n) {
                    queue.push_back((n, d + 1));
                }
            }
        }
        // Flat shelf: LANDING_H, or a mineral raised +1 (worked from the
        // adjacent flat ground).
        for &t in &meadow {
            let h = w.height(t);
            assert!(
                (LANDING_H..=LANDING_H + 1).contains(&h),
                "meadow {t:?} h={h}"
            );
            if h > LANDING_H {
                assert!(matches!(
                    w.overlay.get(&t),
                    Some(Block::Stone) | Some(Block::IronOre) | Some(Block::AetherCore)
                ));
            }
        }
        // Wood / Stone / IronOre are stocked; AetherCore stays on the frontier.
        let flat_adjacent = |t: TileCoord| {
            w.height(t) == LANDING_H
                || [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|&(du, dv)| w.height(crate::voxel::step_tile(t, du, dv)) == LANDING_H)
        };
        let near = |kind: Block| {
            w.nodes
                .iter()
                .filter(|n| n.kind == kind && meadow.contains(&n.tile) && flat_adjacent(n.tile))
                .count()
        };
        assert!(near(Block::Wood) >= 12, "wood: {}", near(Block::Wood));
        assert!(near(Block::Stone) >= 8, "stone: {}", near(Block::Stone));
        assert!(near(Block::IronOre) >= 6, "iron: {}", near(Block::IronOre));
        assert_eq!(near(Block::AetherCore), 0);
    }

    #[test]
    fn continents_oceans_beaches_peaks_all_present() {
        let w = mk(1337);
        let mut ocean = 0usize;
        let mut beach = 0usize;
        let mut grass = 0usize;
        let mut rocky = 0usize;
        let mut snow = 0usize;
        for &face in &Face::ALL {
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    let h = w.height(TileCoord::new(face, u, v));
                    match h {
                        0..=4 => ocean += 1,
                        5 => beach += 1,
                        6..=9 => grass += 1,
                        10..=11 => rocky += 1,
                        _ => snow += 1,
                    }
                }
            }
        }
        assert!(ocean > 2_000, "oceans: {ocean}");
        assert!(beach > 100, "beaches: {beach}");
        assert!(grass > 2_000, "grasslands: {grass}");
        assert!(rocky > 100, "rocky hills: {rocky}");
        assert!(snow > 100, "alpine peaks: {snow}");
    }

    #[test]
    fn noise_is_seamless_across_face_edges() {
        // 3D FBM on tile normals => continent noise must be continuous
        // across every shared cube edge (no seams).
        let mut continent = Fbm::<Perlin>::new(42 ^ 0xC077);
        continent.octaves = 4;
        continent.frequency = 1.0;
        let eps = 1e-3;
        for &face in &Face::ALL {
            for f in [0.2, 0.5, 0.8] {
                // Point just inside the u=N edge of `face`, and just outside
                // (on the neighbour) — same geometric location, both sides.
                let d_in = cube_to_sphere(face, crate::voxel::FACE_N as f32 - eps, f * crate::voxel::FACE_N as f32);
                let outward = face.u_axis();
                let d_out = (d_in + outward * 2.0 * eps).normalize();
                let n_in = continent.get([d_in.x as f64, d_in.y as f64, d_in.z as f64]);
                let n_out = continent.get([d_out.x as f64, d_out.y as f64, d_out.z as f64]);
                assert!((n_in - n_out).abs() < 0.02, "seam {face:?} f={f}: {n_in} vs {n_out}");
            }
        }
    }

    #[test]
    fn deterministic_and_themed() {
        let a = mk(2026_1222);
        let b = mk(2026_1222);
        assert_eq!(a.heights, b.heights);
        assert_eq!(a.nodes.len(), b.nodes.len());
        let c = {
            let mut w = World::new(2026_1223);
            generate(&mut w, 2026_1223);
            w
        };
        assert_ne!(a.heights, c.heights);

        assert_eq!(surface_for(8), Block::Grass);
        assert_eq!(surface_for(10), Block::Stone);
        assert_eq!(surface_for(13), Block::Snow);
        assert_eq!(surface_for(5), Block::Sand);
        use crate::voxel::{LAYER_H, surface_pos_for};
        let _ = surface_pos_for(TileCoord::new(Face::PosY, 0, 0), 5);
        let _ = LAYER_H;
    }

    #[test]
    fn every_theme_generates_six_deterministic_dry_biome_landmarks() {
        let seed = 2026_1224;
        for &theme in &PlanetTheme::ALL {
            let mut a = World::new_themed(seed, theme);
            generate_themed(&mut a, seed, theme);
            let mut b = World::new_themed(seed, theme);
            generate_themed(&mut b, seed, theme);

            assert_eq!(a.landmarks, b.landmarks, "{theme:?}: nondeterministic landmarks");
            assert_eq!(a.landmarks.len(), 6, "{theme:?}: landmark count");
            let expected_kind = theme.signature_landmark();
            let mut faces = [0usize; 6];
            for landmark in &a.landmarks {
                assert_eq!(landmark.kind, expected_kind, "{theme:?}: wrong biome landmark");
                assert!(!a.is_water(landmark.tile), "{theme:?}: landmark is underwater");
                assert!(
                    !matches!(a.surface_block(landmark.tile), Block::Water | Block::Lava),
                    "{theme:?}: landmark surface is not dry"
                );
                faces[landmark.tile.face as usize] += 1;
            }
            assert!(faces.iter().all(|&count| count == 1), "{theme:?}: {faces:?}");
        }
    }

    #[test]
    fn every_biome_and_seed_satisfies_starter_solvability_invariant() {
        let seeds = [
            7,
            11,
            42,
            101,
            202,
            1337,
            2026,
            4096,
            12221,
            590_278_744_785_759_813,
        ];
        for seed in seeds {
            for &theme in PlanetTheme::ALL.iter() {
                let mut world = World::new_themed(seed, theme);
                generate_themed(&mut world, seed, theme);
                let counts = starter_reachable_counts(&world);
                assert!(
                    counts[0] >= 18,
                    "seed {seed} {theme:?}: only {} reachable Wood",
                    counts[0]
                );
                assert!(
                    counts[1] >= 18,
                    "seed {seed} {theme:?}: only {} reachable Stone",
                    counts[1]
                );
                assert!(
                    counts[2] >= 10,
                    "seed {seed} {theme:?}: only {} reachable IronOre",
                    counts[2]
                );
            }
        }
    }

    /// M22: ALL 5 planet classes generate valid playable surfaces — the
    /// universal flat dry GRASS landing plateau + starter Wood/Stone/
    /// IronOre nodes near it, distinct terrain statistics per class
    /// (Archipelago wetter than AetherDesert; AetherDesert richer in
    /// AetherCore; VolcanicIron richer in IronOre; FrozenAlpine richer
    /// in Stone+IronOre), and non-empty watertight meshes on every face.
    #[test]
    fn all_five_planet_themes_generate_valid_play_surfaces() {
        use crate::voxel::mesher::{MeshMode, mesh_face_chunk};
        let seed = 2026_1223;
        let idx = |t: PlanetTheme| PlanetTheme::ALL.iter().position(|&x| x == t).unwrap();
        let mut ocean = [0usize; 5];
        let mut aether = [0usize; 5];
        let mut iron = [0usize; 5];
        let mut stone_iron = [0usize; 5];
        for (ti, &theme) in PlanetTheme::ALL.iter().enumerate() {
            let mut w = World::new_themed(seed, theme);
            generate_themed(&mut w, seed, theme);
            // Universal guarantee: flat dry GRASS landing plateau.
            for du in -PLATEAU_R..=PLATEAU_R {
                for dv in -PLATEAU_R..=PLATEAU_R {
                    let t = TileCoord::new(
                        Face::PosY,
                        (LANDING.u as i64 + du) as u32,
                        (LANDING.v as i64 + dv) as u32,
                    );
                    assert_eq!(w.height(t), LANDING_H, "{theme:?} plateau {t:?}");
                    assert!(w.height(t) >= SEA_LEVEL, "{theme:?} plateau dry");
                    assert_eq!(w.surface_block(t), Block::Grass, "{theme:?} plateau grass");
                }
            }
            // Universal guarantee: starter Wood / Stone / IronOre near the
            // plateau (meadow-ring level counts).
            let census = w.node_census();
            for kind in [Block::Wood, Block::Stone, Block::IronOre] {
                let near = w
                    .nodes
                    .iter()
                    .filter(|n| n.kind == kind && n.tile.face_dist(LANDING) <= NODE_RING_MAX)
                    .count();
                assert!(near >= 6, "{theme:?}: only {near} {kind:?} near plateau");
            }
            // Distinct geography / resource statistics.
            ocean[ti] = w
                .heights
                .iter()
                .filter(|&&h| (h as usize) < SEA_LEVEL as usize)
                .count();
            aether[ti] = census.get(&Block::AetherCore).copied().unwrap_or(0);
            iron[ti] = census.get(&Block::IronOre).copied().unwrap_or(0);
            stone_iron[ti] = census.get(&Block::Stone).copied().unwrap_or(0)
                + census.get(&Block::IronOre).copied().unwrap_or(0);
            // Non-empty watertight meshes on all 6 faces (index sanity).
            for &face in &Face::ALL {
                let mut verts = 0usize;
                let mut tris = 0usize;
                for cx in 0..crate::voxel::FACE_CHUNKS {
                    for cy in 0..crate::voxel::FACE_CHUNKS {
                        let m = mesh_face_chunk(&w, face, cx, cy, MeshMode::Opaque);
                        assert!(!m.vertices.is_empty(), "{theme:?} {face:?} empty chunk");
                        assert_eq!(m.indices.len() % 3, 0, "{theme:?} partial triangles");
                        assert!(
                            m.indices.iter().all(|&i| (i as usize) < m.vertices.len()),
                            "{theme:?} index overflow"
                        );
                        verts += m.vertices.len();
                        tris += m.indices.len() / 3;
                    }
                }
                assert!(verts > 0 && tris > 0, "{theme:?} {face:?} empty mesh");
            }
        }
        // Archipelago (~55% ocean) >> AetherDesert (~18%) > Terran baseline.
        let (terr, arch, alp, vol, des) = (
            idx(PlanetTheme::Terran),
            idx(PlanetTheme::Archipelago),
            idx(PlanetTheme::FrozenAlpine),
            idx(PlanetTheme::VolcanicIron),
            idx(PlanetTheme::AetherDesert),
        );
        assert!(
            ocean[arch] > ocean[des],
            "arch {} vs des {}",
            ocean[arch],
            ocean[des]
        );
        assert!(ocean[des] < ocean[terr], "des {} < terran {}", ocean[des], ocean[terr]);
        // AetherDesert: 2x AetherCore veins vs Terran.
        assert!(
            aether[des] > aether[terr],
            "des {} vs terran {}",
            aether[des],
            aether[terr]
        );
        // VolcanicIron: +60% IronOre vs Terran.
        assert!(iron[vol] > iron[terr], "vol {} vs terran {}", iron[vol], iron[terr]);
        // FrozenAlpine: +40% Stone+IronOre vs Terran.
        assert!(
            stone_iron[alp] > stone_iron[terr],
            "alp {} vs terran {}",
            stone_iron[alp],
            stone_iron[terr]
        );
    }
}