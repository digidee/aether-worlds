//! M11 TRUE 360° CUBE-SPHERE VOXEL WORLD: six cube-map faces (64×64 tiles
//! each = 24,576 surface tiles covering 100% of the sphere) mapped onto a
//! planet sphere with the watertight EQUiANGULAR cube→sphere warp
//! (`tan(π/4)` — every tile nearly square + equal-area, every shared vertex
//! across all 12 cube edges computing the EXACT same 3D point => zero
//! cracks, zero flat corners, zero smooth globe needed underneath).
//!
//! Surface-only colony (no underground mining yet): heights 1..=14 above
//! `SEA_LEVEL = 5`, surface resource NODES (trees / stone boulders / coal
//! seams / copper / iron / quartz / titanium / aether crystal clusters)
//! scattered procedurally on the continents. A flat dry landing plateau at
//! `(Face::PosY, 32, 32)` (radius 4, height 7) is guaranteed with rich
//! starter nodes within 6–18 tiles.

pub mod block;
pub mod r#gen;
pub use r#gen::NaturalCavern;
pub mod mesher;
pub mod raycast;

use std::collections::HashMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::voxel::block::Block;

/// Tiles per face edge (6 × 64 × 64 = 24,576 surface tiles).
pub const FACE_N: u32 = 64;
/// Tiles per face.
pub const FACE_TILES: usize = (FACE_N * FACE_N) as usize; // 4096
/// Planet sphere radius (world units, planet-local frame; centre = origin).
/// Circumference ≈ 402 units ≈ 256 tiles around: a zoomed-in 28-tile
/// viewport spans only ~10% of the globe (gently flat, easy to build on)
/// while zooming out reveals the crisp 360° voxel sphere.
pub const PLANET_R: f32 = 64.0;
/// Radial thickness of one height layer.
pub const LAYER_H: f32 = 0.85;
/// Sea level: tiles with `height < SEA_LEVEL` are ocean.
pub const SEA_LEVEL: u8 = 5;
/// Maximum terrain height.
pub const MAX_H: u8 = 14;
/// Deepest generated underground stratum.
pub const MAX_UNDERGROUND_DEPTH: u8 = 6;
/// Chunks per face axis (4×4 chunks of 16×16 tiles per face = 96 chunks).
pub const FACE_CHUNKS: u32 = 4;
pub const CHUNK: u32 = 16;
pub const CHUNK_COUNT: usize = 6 * ((FACE_N / CHUNK) as usize).pow(2); // 96

/// One of the six cube-sphere faces.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Face {
    PosY = 0,
    NegY = 1,
    PosX = 2,
    NegX = 3,
    PosZ = 4,
    NegZ = 5,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::PosY,
        Face::NegY,
        Face::PosX,
        Face::NegX,
        Face::PosZ,
        Face::NegZ,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Face::PosY => "+Y",
            Face::NegY => "-Y",
            Face::PosX => "+X",
            Face::NegX => "-X",
            Face::PosZ => "+Z",
            Face::NegZ => "-Z",
        }
    }

    /// Outward normal (unit axis).
    pub fn normal(self) -> Vec3 {
        match self {
            Face::PosY => Vec3::Y,
            Face::NegY => Vec3::NEG_Y,
            Face::PosX => Vec3::X,
            Face::NegX => Vec3::NEG_X,
            Face::PosZ => Vec3::Z,
            Face::NegZ => Vec3::NEG_Z,
        }
    }

    /// Face-local u axis (right-handed: normal = u_axis × v_axis).
    pub fn u_axis(self) -> Vec3 {
        match self {
            Face::PosY => Vec3::Z,
            Face::NegY => Vec3::X,
            Face::PosX => Vec3::Y,
            Face::NegX => Vec3::Z,
            Face::PosZ => Vec3::X,
            Face::NegZ => Vec3::Y,
        }
    }

    /// Face-local v axis (right-handed: normal = u_axis × v_axis).
    pub fn v_axis(self) -> Vec3 {
        match self {
            Face::PosY => Vec3::X,
            Face::NegY => Vec3::Z,
            Face::PosX => Vec3::Z,
            Face::NegX => Vec3::Y,
            Face::PosZ => Vec3::Y,
            Face::NegZ => Vec3::X,
        }
    }
}

/// A surface tile: face + integer (u, v) in `0..FACE_N`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct TileCoord {
    pub face: Face,
    pub u: u32,
    pub v: u32,
}

impl TileCoord {
    pub fn new(face: Face, u: u32, v: u32) -> Self {
        Self {
            face,
            u: u % FACE_N,
            v: v % FACE_N,
        }
    }
    /// Height-index into `World::heights`.
    pub fn index(self) -> usize {
        (self.face as usize * FACE_N as usize + self.u as usize) * FACE_N as usize + self.v as usize
    }
    /// Unit sphere direction of the tile CENTRE.
    pub fn normal(self) -> Vec3 {
        cube_to_sphere(self.face, self.u as f32 + 0.5, self.v as f32 + 0.5)
    }
    /// Surface world position (planet-local frame) at the tile's height.
    pub fn surface_pos(self, h: u8) -> Vec3 {
        self.normal() * (PLANET_R + h as f32 * LAYER_H)
    }
    /// Chebyshev tile distance within the same face (gen / node scatter).
    pub fn face_dist(self, o: TileCoord) -> i64 {
        if self.face != o.face {
            return i64::MAX / 4;
        }
        ((self.u as i64 - o.u as i64).unsigned_abs() as i64)
            .max((self.v as i64 - o.v as i64).unsigned_abs() as i64)
    }
}

// ------------------------------------------------- equiangular cube→sphere

/// Watertight EQUiANGULAR cube→sphere mapping. `u_f, v_f ∈ [0..=FACE_N]`
/// are CORNER coordinates (tile (u,v) spans [u, u+1]×[v, v+1]; its centre is
/// `u+0.5, v+0.5`). The `tan(π/4)` warp makes every tile across the entire
/// sphere nearly square and equal-area, and every shared vertex — including
/// across all 12 cube-face edges — computes the EXACT same 3D point.
pub fn cube_to_sphere(face: Face, u_f: f32, v_f: f32) -> Vec3 {
    let a = (u_f / FACE_N as f32) * 2.0 - 1.0;
    let b = (v_f / FACE_N as f32) * 2.0 - 1.0;
    let ta = (a * std::f32::consts::FRAC_PI_4).tan();
    let tb = (b * std::f32::consts::FRAC_PI_4).tan();
    (face.normal() + face.u_axis() * ta + face.v_axis() * tb).normalize()
}

/// Exact O(1) inverse: dominant axis selects the face; `atan(major)`
/// recovers (u, v). Used for mouse ray-sphere picking and the step tables.
pub fn sphere_to_tile(dir: Vec3) -> TileCoord {
    let d = dir.normalize();
    let (major, face) = if d.x.abs() >= d.y.abs() && d.x.abs() >= d.z.abs() {
        (d.x, if d.x > 0.0 { Face::PosX } else { Face::NegX })
    } else if d.y.abs() >= d.z.abs() {
        (d.y, if d.y > 0.0 { Face::PosY } else { Face::NegY })
    } else {
        (d.z, if d.z > 0.0 { Face::PosZ } else { Face::NegZ })
    };
    let inv = 1.0 / major.abs();
    let u_ax = face.u_axis();
    let v_ax = face.v_axis();
    let au = ((d.dot(u_ax) * inv).atan() / std::f32::consts::FRAC_PI_4 + 1.0) * 0.5 * FACE_N as f32;
    let av = ((d.dot(v_ax) * inv).atan() / std::f32::consts::FRAC_PI_4 + 1.0) * 0.5 * FACE_N as f32;
    TileCoord {
        face,
        u: (au.floor() as i64).clamp(0, FACE_N as i64 - 1) as u32,
        v: (av.floor() as i64).clamp(0, FACE_N as i64 - 1) as u32,
    }
}

// ------------------------------------------------- cross-face stepping

/// Which face edge a step crosses (from a tile's (u, v) frame).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    U0, // u = 0,   stepping -u
    U1, // u = FACE_N-1 -> N, stepping +u
    V0, // v = 0,   stepping -v
    V1, // v = FACE_N-1 -> N, stepping +v
}

/// One precomputed edge crossing: neighbour face + entry tile + the
/// along-edge coordinate mapping (identity or reversed). Built once from the
/// exact geometry (see `build_edge_table`) — integer stepping is then exact.
#[derive(Clone, Copy, Debug)]
struct EdgeMap {
    neighbor: Face,
    /// Entry coordinate on the neighbour's U axis (None = along-axis carries it).
    enter_u: u32,
    /// Entry coordinate on the neighbour's V axis.
    enter_v: u32,
    /// True when the along-edge coordinate maps to the neighbour's U axis
    /// (false = V axis).
    along_is_u: bool,
    /// True when the along-edge coordinate is reversed (N-1-p).
    along_rev: bool,
}

fn build_edge_table() -> [[EdgeMap; 4]; 6] {
    let n = FACE_N as f32;
    let mut table = [[EdgeMap {
        neighbor: Face::PosY,
        enter_u: 0,
        enter_v: 0,
        along_is_u: false,
        along_rev: false,
    }; 4]; 6];
    for (fi, &face) in Face::ALL.iter().enumerate() {
        for ei in 0..4usize {
            let edge = [Edge::U0, Edge::U1, Edge::V0, Edge::V1][ei];
            // Exact edge direction samples (corner coords ON the boundary),
            // at quarter points so floors are unambiguous.
            let dirs: Vec<Vec3> = [0.25, 0.5, 0.75]
                .iter()
                .map(|&f| match edge {
                    Edge::U0 => cube_to_sphere(face, 0.0, f * n),
                    Edge::U1 => cube_to_sphere(face, n, f * n),
                    Edge::V0 => cube_to_sphere(face, f * n, 0.0),
                    Edge::V1 => cube_to_sphere(face, f * n, n),
                })
                .collect();
            // Outward crossing axis; nudge past the edge to find the
            // neighbour face (dominant axis breaks the edge tie).
            let outward = match edge {
                Edge::U0 => -face.u_axis(),
                Edge::U1 => face.u_axis(),
                Edge::V0 => -face.v_axis(),
                Edge::V1 => face.v_axis(),
            };
            let neighbor = sphere_to_tile((dirs[1] + outward * 0.02).normalize()).face;
            // Map the exact edge samples into the neighbour's frame: the
            // crossing-axis coordinate is constant (the entry edge), the
            // along-edge coordinate varies with the sample (identity or
            // reversed — the warp preserves the edge parameterisation).
            let s = dirs
                .iter()
                .map(|&d| sphere_to_tile((d + outward * 0.02).normalize()))
                .collect::<Vec<_>>();
            debug_assert!(s.iter().all(|t| t.face == neighbor), "seam sample off-face");
            let (u0, v0) = (s[0].u, s[0].v);
            let (u2, v2) = (s[2].u, s[2].v);
            table[fi][ei] = if u0 != u2 {
                EdgeMap {
                    neighbor,
                    enter_u: 0,
                    enter_v: v0,
                    along_is_u: true,
                    along_rev: u2 < u0,
                }
            } else {
                debug_assert_eq!(u0, u2, "edge sample degenerate");
                EdgeMap {
                    neighbor,
                    enter_u: u0,
                    enter_v: 0,
                    along_is_u: false,
                    along_rev: v2 < v0,
                }
            };
        }
    }
    table
}

static EDGE_TABLE: std::sync::OnceLock<[[EdgeMap; 4]; 6]> = std::sync::OnceLock::new();

fn edge_table() -> &'static [[EdgeMap; 4]; 6] {
    EDGE_TABLE.get_or_init(build_edge_table)
}

/// Step `(du, dv)` across all 6 faces, ALSO returning the rotated `(du, dv)`
/// direction in the destination face's local frame (so stepping repeatedly
/// walks a true great circle across cube-face seams).
pub fn step_tile_with_dir(t: TileCoord, du: i32, dv: i32) -> (TileCoord, (i32, i32)) {
    let nu = t.u as i64 + du as i64;
    let nv = t.v as i64 + dv as i64;
    if nu >= 0 && nu < FACE_N as i64 && nv >= 0 && nv < FACE_N as i64 {
        return (TileCoord::new(t.face, nu as u32, nv as u32), (du, dv));
    }
    let m = &edge_table()[t.face as usize];
    let n = FACE_N - 1;
    let (em, p) = if du != 0 {
        (m[if du < 0 { 0 } else { 1 }], t.v as i64)
    } else {
        (m[if dv < 0 { 2 } else { 3 }], t.u as i64)
    };
    let along = (if em.along_rev { (n as i64) - p } else { p }) as u32;
    if em.along_is_u {
        let ndir = if em.enter_v == 0 { (0, 1) } else { (0, -1) };
        (TileCoord::new(em.neighbor, along, em.enter_v), ndir)
    } else {
        let ndir = if em.enter_u == 0 { (1, 0) } else { (-1, 0) };
        (TileCoord::new(em.neighbor, em.enter_u, along), ndir)
    }
}

/// Step `(du, dv)` (single-axis: exactly one of du/dv nonzero, |·| = 1 per
/// call here) across all 6 faces. Exact integer stepping via the precomputed
/// edge table (cross-face seams included).
pub fn step_tile(t: TileCoord, du: i32, dv: i32) -> TileCoord {
    step_tile_with_dir(t, du, dv).0
}

// ------------------------------------------------- signature biome landmarks

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LandmarkKind {
    HeartwoodGrove,
    GeothermalVent,
    AncientMonolith,
    CrystallineRidge,
    TidalBeacon,
}

impl LandmarkKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::HeartwoodGrove => "Heartwood Grove",
            Self::GeothermalVent => "Geothermal Vent",
            Self::AncientMonolith => "Ancient Monolith",
            Self::CrystallineRidge => "Crystalline Ridge",
            Self::TidalBeacon => "Tidal Beacon",
        }
    }

    pub fn lore(self) -> &'static str {
        match self {
            Self::HeartwoodGrove => {
                "An ancient bio-resonant canopy hums with the song of a vanished forest."
            }
            Self::GeothermalVent => {
                "A deep mantle energy plume breathes through the fractured crust."
            }
            Self::AncientMonolith => {
                "A precursor obelisk is inscribed with orbital charts of lost worlds."
            }
            Self::CrystallineRidge => {
                "A harmonic quartz prism formation rings with distant starlight."
            }
            Self::TidalBeacon => {
                "A coastal navigation spire from a lost starfaring age still guides the tide."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiomeLandmark {
    pub tile: TileCoord,
    pub kind: LandmarkKind,
}

// ------------------------------------------------- planet themes (M22)

/// M22: the 5 distinct planet classes. Every theme keeps the universal
/// guarantee — a flat dry `LANDING` plateau + starter meadow ring with
/// Wood / Stone / IronOre nodes — so each class boots 100% playable under
/// both Manual & Optimal play.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum PlanetTheme {
    #[default]
    Terran,
    Archipelago,
    FrozenAlpine,
    VolcanicIron,
    AetherDesert,
}

impl PlanetTheme {
    pub const ALL: [PlanetTheme; 5] = [
        PlanetTheme::Terran,
        PlanetTheme::Archipelago,
        PlanetTheme::FrozenAlpine,
        PlanetTheme::VolcanicIron,
        PlanetTheme::AetherDesert,
    ];

    /// The signature landmark placed once on each cube-sphere face.
    pub fn signature_landmark(self) -> LandmarkKind {
        match self {
            PlanetTheme::Terran => LandmarkKind::HeartwoodGrove,
            PlanetTheme::Archipelago => LandmarkKind::TidalBeacon,
            PlanetTheme::FrozenAlpine => LandmarkKind::CrystallineRidge,
            PlanetTheme::VolcanicIron => LandmarkKind::GeothermalVent,
            PlanetTheme::AetherDesert => LandmarkKind::AncientMonolith,
        }
    }

    /// Full biome name (CITIES badge / insights / save).
    pub fn name(self) -> &'static str {
        match self {
            PlanetTheme::Terran => "Terran Cradle",
            PlanetTheme::Archipelago => "Oceanic Archipelago",
            PlanetTheme::FrozenAlpine => "Frozen Alpine",
            PlanetTheme::VolcanicIron => "Volcanic Iron",
            PlanetTheme::AetherDesert => "Aether Desert",
        }
    }

    /// Ultra-compact tag (Biome cycle button / roster rows).
    pub fn short_tag(self) -> &'static str {
        match self {
            PlanetTheme::Terran => "Terran",
            PlanetTheme::Archipelago => "Ocean",
            PlanetTheme::FrozenAlpine => "Alpine",
            PlanetTheme::VolcanicIron => "Volcanic",
            PlanetTheme::AetherDesert => "Desert",
        }
    }

    /// Crisp 1-line ASCII survival summary (tooltips / insights).
    pub fn description(self) -> &'static str {
        match self {
            PlanetTheme::Terran => {
                "Balanced continents & grasslands; generous Wood/Stone/IronOre for all strains"
            }
            PlanetTheme::Archipelago => {
                "~55% ocean, island chains & atolls; bridges/Roads are life; rich coastal timber"
            }
            PlanetTheme::FrozenAlpine => {
                "Craggy peaks, snow & ice, +40% Stone/IronOre; cold drain rewards Longevity"
            }
            PlanetTheme::VolcanicIron => {
                "Basalt ridges, magma seas & abundant IronOre; scarce timber favors high-Speed/Road strains"
            }
            PlanetTheme::AetherDesert => {
                "Golden dunes & 2x AetherCore veins; heavy sand drain rewards Road Affinity"
            }
        }
    }

    /// Concise ASCII gameplay summary shown in planet survey cards.
    pub fn summary(self) -> &'static str {
        self.description()
    }

    /// Concise ASCII gameplay modifier shown in the world and deploy HUDs.
    pub fn modifier_desc(self) -> &'static str {
        match self {
            PlanetTheme::Terran => "Balanced cradle: 1.0x speed, drain & refining",
            PlanetTheme::Archipelago => {
                "Bridge Masters: +15% paved viaduct speed, 1.25x forest regrowth"
            }
            PlanetTheme::FrozenAlpine => {
                "Permafrost Frontier: 0.85x off-road speed, +20% Stone/Iron mining"
            }
            PlanetTheme::VolcanicIron => {
                "Magma Forge: +1 bonus IronIngot every 3rd Smelter run, 1.20x off-road drain"
            }
            PlanetTheme::AetherDesert => {
                "Crystal Wastes: +1 bonus AetherCell every 3rd Refinery run, 1.15x off-road drain"
            }
        }
    }

    pub fn paved_speed_mult(self) -> f32 {
        if self == PlanetTheme::Archipelago { 1.15 } else { 1.0 }
    }

    pub fn offroad_speed_mult(self) -> f32 {
        if self == PlanetTheme::FrozenAlpine { 0.85 } else { 1.0 }
    }

    pub fn offroad_drain_mult(self) -> f32 {
        match self {
            PlanetTheme::VolcanicIron => 1.20,
            PlanetTheme::AetherDesert => 1.15,
            _ => 1.0,
        }
    }

    pub fn mineral_mining_mult(self) -> f32 {
        if self == PlanetTheme::FrozenAlpine { 1.20 } else { 1.0 }
    }

    /// Fractional regrowth bonus; Archipelago forests regrow at 1.25x.
    pub fn regrowth_bonus(self) -> f32 {
        if self == PlanetTheme::Archipelago { 0.25 } else { 0.0 }
    }

    /// Deterministically pick a theme from `ALL` that is `!= prev`, keyed
    /// by `seed` — Starship deployment always lands on a fresh biome.
    pub fn next_for_seed(seed: u64, prev: PlanetTheme) -> PlanetTheme {
        let mut h = seed ^ 0x5DE6_CE03_9D21_0F4B;
        h ^= h >> 33;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 29;
        let mut candidates: [PlanetTheme; 4] = [prev; 4];
        let mut n = 0usize;
        for &t in &Self::ALL {
            if t != prev {
                candidates[n] = t;
                n += 1;
            }
        }
        debug_assert_eq!(n, 4, "5 themes minus prev => 4 candidates");
        candidates[(h % 4) as usize]
    }
}

// ------------------------------------------------- surface nodes

/// A visible surface resource node (tree / boulder / seam / crystal cluster).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SurfaceNode {
    pub tile: TileCoord,
    /// Block whose color/emissive/yield the node renders + harvests as.
    pub kind: Block,
}

// ------------------------------------------------- underground strata

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum UndergroundCell {
    Solid(Block),
    Excavated { lantern: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UndergroundMineError {
    InvalidDepth,
    AlreadyExcavated,
    Unmineable,
    ToolTierTooLow { required: u8, have: u8 },
}

/// Sparse underground strata storage (depth 1..=MAX_UNDERGROUND_DEPTH).
/// Unmodified cells are evaluated deterministically from `(seed, theme, tile, depth)`
/// so memory and save footprint stay minimal until excavation begins.
#[derive(Clone, Debug, Default)]
pub struct UndergroundStrata {
    pub overrides: HashMap<(TileCoord, u8), UndergroundCell>,
}

// ------------------------------------------------- cutaway view

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum CutawayMode {
    #[default]
    Off,
    Crust,
    Mantle,
    CoreXRay,
}

impl CutawayMode {
    #[allow(dead_code)]
    pub const ALL: [CutawayMode; 4] = [
        CutawayMode::Off,
        CutawayMode::Crust,
        CutawayMode::Mantle,
        CutawayMode::CoreXRay,
    ];

    pub fn next(self) -> Self {
        match self {
            CutawayMode::Off => CutawayMode::Crust,
            CutawayMode::Crust => CutawayMode::Mantle,
            CutawayMode::Mantle => CutawayMode::CoreXRay,
            CutawayMode::CoreXRay => CutawayMode::Off,
        }
    }

    pub fn is_active(self) -> bool {
        self != CutawayMode::Off
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            CutawayMode::Off => "Cutaway: Off",
            CutawayMode::Crust => "Cutaway: Crust",
            CutawayMode::Mantle => "Cutaway: Mantle",
            CutawayMode::CoreXRay => "Cutaway: Core X-Ray",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            CutawayMode::Off => "Cutaway",
            CutawayMode::Crust => "Cut:Crust",
            CutawayMode::Mantle => "Cut:Mantle",
            CutawayMode::CoreXRay => "Cut:Core",
        }
    }

    pub fn max_visible_depth(self) -> u8 {
        match self {
            CutawayMode::Off => 0,
            CutawayMode::Crust => 2,
            CutawayMode::Mantle | CutawayMode::CoreXRay => MAX_UNDERGROUND_DEPTH,
        }
    }

    pub fn shader_mode(self) -> f32 {
        match self {
            CutawayMode::Off => 0.0,
            CutawayMode::Crust => 1.0,
            CutawayMode::Mantle => 2.0,
            CutawayMode::CoreXRay => 3.0,
        }
    }
}

// ------------------------------------------------- world

/// The 360° cube-sphere solid voxel world: per-tile surface heights, 3D
/// occupancy columns, player surface overlays, resource nodes, and 96 dirty
/// 16×16 face-chunks for incremental remeshing.
#[derive(Clone, Debug)]
pub struct World {
    pub heights: Vec<u8>,
    /// Bit `y` is solid when set; bit 0 is always solid bedrock.
    pub solid_mask: Vec<u32>,
    pub seed: u64,
    /// M22: planet class — drives themed generation, palettes & minimap.
    pub theme: PlanetTheme,
    /// Player-painted surface blocks (Add tool causeways etc.).
    pub overlay: HashMap<TileCoord, Block>,
    pub nodes: Vec<SurfaceNode>,
    /// One deterministic signature landmark per cube-sphere face.
    pub landmarks: Vec<BiomeLandmark>,
    pub water_tint: [f32; 3],
    pub ocean_glow: f32,
    /// Use sculpted Blender trees instead of voxel tree geometry.
    pub skip_wood_nodes: bool,
    /// Remove tunnel roof layers so carved corridors are visible from above.
    pub tunnel_cutaway: bool,
    pub cutaway_mode: CutawayMode,
    /// Sparse excavated underground cells and lantern states.
    pub underground: UndergroundStrata,
    dirty_chunks: Vec<bool>,
}

impl World {
    pub fn new(seed: u64) -> Self {
        let heights = vec![1; 6 * FACE_TILES];
        let solid_mask = heights
            .iter()
            .map(|&h| Self::full_column_mask(h))
            .collect();
        Self {
            heights,
            solid_mask,
            seed,
            theme: PlanetTheme::Terran,
            overlay: HashMap::new(),
            nodes: Vec::new(),
            landmarks: Vec::new(),
            water_tint: [0.10, 0.52, 0.72],
            ocean_glow: 0.05,
            skip_wood_nodes: false,
            tunnel_cutaway: false,
            cutaway_mode: CutawayMode::Off,
            underground: UndergroundStrata::default(),
            dirty_chunks: vec![true; CHUNK_COUNT],
        }
    }

    /// M22: boot a world of a specific planet class (theme).
    pub fn new_themed(seed: u64, theme: PlanetTheme) -> Self {
        let mut w = Self::new(seed);
        w.theme = theme;
        w
    }

    #[inline]
    pub fn height(&self, t: TileCoord) -> u8 {
        self.heights[t.index()]
    }

    #[inline]
    pub fn full_column_mask(h: u8) -> u32 {
        (1u32 << (h.clamp(1, MAX_H) as u32 + 1)) - 1
    }

    #[inline]
    pub fn is_solid(&self, t: TileCoord, y: u8) -> bool {
        y <= MAX_H && (self.solid_mask[t.index()] & (1u32 << y)) != 0
    }

    #[inline]
    pub fn has_carved_cavity(&self, t: TileCoord) -> bool {
        self.solid_mask[t.index()] != Self::full_column_mask(self.height(t))
    }

    pub fn sync_solid_from_heights(&mut self) {
        for i in 0..self.heights.len() {
            self.solid_mask[i] = Self::full_column_mask(self.heights[i]);
        }
    }

    /// Carve a two-layer walk-through bore. Short columns retain a one-layer
    /// stone roof; taller columns retain a two-layer bore and a solid roof.
    pub fn carve_tunnel(&mut self, t: TileCoord, floor_h: u8) {
        let h = self.height(t);
        // Never turn a low tile into a hill: a tunnel can only use the
        // existing column's floor, never fill terrain above its surface.
        let floor_h = floor_h.clamp(1, MAX_H).min(h);
        let mut mask = Self::full_column_mask(floor_h);
        if h >= floor_h.saturating_add(2) {
            let headroom = if h >= floor_h.saturating_add(3) { 2 } else { 1 };
            let roof_base = floor_h.saturating_add(headroom);
            for y in roof_base + 1..=h {
                mask |= 1u32 << y;
            }
        } else {
            // Open trenches must not leave floating phantom surface heights.
            self.heights[t.index()] = floor_h;
        }
        self.solid_mask[t.index()] = mask | 1;
        self.mark_dirty_with_neighbors(t);
    }

    #[inline]
    pub fn set_height(&mut self, t: TileCoord, h: u8) {
        let h = h.clamp(1, MAX_H);
        let idx = t.index();
        let old_h = self.heights[idx];
        let had_cavity = self.has_carved_cavity(t);
        self.heights[idx] = h;
        if !had_cavity || h > old_h {
            self.solid_mask[idx] = Self::full_column_mask(h);
        } else {
            let mut mask = self.solid_mask[idx];
            for y in h + 1..=MAX_H {
                mask &= !(1u32 << y);
            }
            mask |= 1 | (1u32 << h);
            self.solid_mask[idx] = mask;
        }
        self.mark_dirty_with_neighbors(t);
    }

    #[inline]
    pub fn is_water(&self, t: TileCoord) -> bool {
        self.height(t) < SEA_LEVEL
    }

    /// Surface block: player overlay wins, else ocean or height-band palette.
    pub fn surface_block(&self, t: TileCoord) -> Block {
        if let Some(&b) = self.overlay.get(&t) {
            return b;
        }
        if self.is_water(t) {
            return Block::Water;
        }
        r#gen::surface_for(self.height(t))
    }

    #[inline]
    pub fn node_at(&self, t: TileCoord) -> Option<&SurfaceNode> {
        self.nodes.iter().find(|n| n.tile == t)
    }

    pub fn remove_node(&mut self, t: TileCoord) -> Option<SurfaceNode> {
        if let Some(i) = self.nodes.iter().position(|n| n.tile == t) {
            let n = self.nodes.swap_remove(i);
            // M13: mineral nodes ARE complete 1x1x1 terrain voxels — removing
            // one makes the whole block vanish: lower the tile and expose the
            // excavated earth (Dirt) underneath. Neighbours get remeshed too
            // so no stale seam walls are left behind.
            if matches!(n.kind, Block::Stone | Block::IronOre | Block::AetherCore) {
                let h = self.height(t).saturating_sub(1).max(SEA_LEVEL);
                self.overlay.insert(t, Block::Dirt);
                self.set_height(t, h);
            } else {
                // Wood/tree: the node just disappears; grass remains.
                self.mark_dirty(t);
            }
            return Some(n);
        }
        None
    }

    pub fn add_node(&mut self, n: SurfaceNode) {
        if !self.nodes.iter().any(|x| x.tile == n.tile) {
            self.nodes.push(n);
            // M13: adding a mineral node raises it into a full 1x1x1 terrain
            // voxel (height +1, mineral surface block) so the resource reads
            // as authentic Minecraft-style terrain, not a floating pebble.
            if matches!(n.kind, Block::Stone | Block::IronOre | Block::AetherCore)
                && self.overlay.get(&n.tile) != Some(&n.kind)
            {
                let h = (self.height(n.tile) + 1).min(MAX_H);
                self.overlay.insert(n.tile, n.kind);
                self.set_height(n.tile, h);
            } else {
                self.mark_dirty(n.tile);
            }
        }
    }

    /// M13: mark `t` and all eight surrounding tiles dirty. This includes
    /// adjacent chunks and cube-face seams/corners, where cliff walls and AO
    /// change even though the neighbouring tile belongs to another face.
    pub fn mark_dirty_with_neighbors(&mut self, t: TileCoord) {
        self.mark_dirty(t);
        for (du, dv) in [
            (1i32, 0i32),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            self.mark_dirty(step_tile(t, du, dv));
        }
    }

    /// Mark the 16×16 chunk containing `t` dirty (plus neighbour chunks when
    /// the tile sits on a chunk boundary — their faces change too).
    pub fn mark_dirty(&mut self, t: TileCoord) {
        let cx = t.u / CHUNK;
        let cy = t.v / CHUNK;
        let mut cells: [(u32, u32); 7] = [(cx, cy); 7];
        let mut n = 1;
        if t.u.is_multiple_of(CHUNK) && cx > 0 {
            cells[n] = (cx - 1, cy);
            n += 1;
        }
        if t.u % CHUNK == CHUNK - 1 && cx + 1 < FACE_N / CHUNK {
            cells[n] = (cx + 1, cy);
            n += 1;
        }
        if t.v.is_multiple_of(CHUNK) && cy > 0 {
            cells[n] = (cx, cy - 1);
            n += 1;
        }
        if t.v % CHUNK == CHUNK - 1 && cy + 1 < FACE_N / CHUNK {
            cells[n] = (cx, cy + 1);
            n += 1;
        }
        for &(a, b) in &cells[..n] {
            self.dirty_chunks[t.face as usize * 16 + a as usize * 4 + b as usize] = true;
        }
    }

    pub fn is_dirty(&self, face: Face, cx: u32, cy: u32) -> bool {
        self.dirty_chunks[face as usize * 16 + cx as usize * 4 + cy as usize]
    }

    pub fn clear_dirty(&mut self, face: Face, cx: u32, cy: u32) {
        self.dirty_chunks[face as usize * 16 + cx as usize * 4 + cy as usize] = false;
    }

    /// Every chunk dirty (full remesh — used after gen / overlay paint).
    pub fn dirty_all(&mut self) {
        for d in self.dirty_chunks.iter_mut() {
            *d = true;
        }
    }

    /// M19: explicit full-remesh marker for save/load — after a loaded
    /// world is swapped in, the renderer must re-mesh every chunk.
    pub fn mark_all_dirty(&mut self) {
        self.dirty_all();
    }

    /// Surface node census by block kind.
    #[allow(dead_code)]
    pub fn node_census(&self) -> HashMap<Block, usize> {
        let mut m = HashMap::new();
        for n in &self.nodes {
            *m.entry(n.kind).or_insert(0) += 1;
        }
        m
    }

    #[allow(dead_code)]
    pub fn natural_cavern_at(
        &self,
        t: TileCoord,
        depth: u8,
    ) -> Option<r#gen::NaturalCavern> {
        r#gen::underground_natural_cavern(self.seed, self.theme, t, depth)
    }

    #[allow(dead_code)]
    pub fn underground_cell(&self, t: TileCoord, depth: u8) -> UndergroundCell {
        if depth == 0 || depth > MAX_UNDERGROUND_DEPTH {
            return UndergroundCell::Solid(Block::Bedrock);
        }
        if let Some(&cell) = self.underground.overrides.get(&(t, depth)) {
            return cell;
        }
        UndergroundCell::Solid(r#gen::underground_block(self.seed, self.theme, t, depth))
    }

    #[allow(dead_code)]
    pub fn underground_block(&self, t: TileCoord, depth: u8) -> Block {
        match self.underground_cell(t, depth) {
            UndergroundCell::Solid(block) => block,
            UndergroundCell::Excavated { .. } => Block::Air,
        }
    }

    #[allow(dead_code)]
    pub fn is_underground_excavated(&self, t: TileCoord, depth: u8) -> bool {
        matches!(
            self.underground_cell(t, depth),
            UndergroundCell::Excavated { .. }
        )
    }

    pub fn excavate_underground(
        &mut self,
        t: TileCoord,
        depth: u8,
        tool_tier: u8,
    ) -> Result<Block, UndergroundMineError> {
        if depth == 0 || depth > MAX_UNDERGROUND_DEPTH {
            return Err(UndergroundMineError::InvalidDepth);
        }
        match self.underground_cell(t, depth) {
            UndergroundCell::Excavated { .. } => Err(UndergroundMineError::AlreadyExcavated),
            UndergroundCell::Solid(block) => {
                let required = block.min_tool_tier_at_depth(depth);
                if required == crate::voxel::block::TIER_UNMINABLE {
                    return Err(UndergroundMineError::Unmineable);
                }
                if tool_tier < required {
                    return Err(UndergroundMineError::ToolTierTooLow {
                        required,
                        have: tool_tier,
                    });
                }
                self.underground
                    .overrides
                    .insert((t, depth), UndergroundCell::Excavated { lantern: false });
                self.mark_dirty(t);
                Ok(block)
            }
        }
    }

    #[allow(dead_code)]
    pub fn set_underground_lantern(
        &mut self,
        t: TileCoord,
        depth: u8,
        lantern: bool,
    ) -> bool {
        let key = (t, depth);
        let Some(cell) = self.underground.overrides.get_mut(&key) else {
            return false;
        };
        let UndergroundCell::Excavated { lantern: current } = cell else {
            return false;
        };
        *current = lantern;
        self.mark_dirty(t);
        true
    }

    #[allow(dead_code)]
    pub fn underground_excavated_count(&self) -> usize {
        self.underground
            .overrides
            .values()
            .filter(|cell| matches!(cell, UndergroundCell::Excavated { .. }))
            .count()
    }

    #[allow(dead_code)]
    pub fn underground_pos(t: TileCoord, depth: u8) -> Vec3 {
        t.normal() * (PLANET_R - depth as f32 * LAYER_H * 2.0)
    }

    #[allow(dead_code)]
    pub fn underground_census(&self, depth: u8) -> HashMap<Block, usize> {
        let mut census = HashMap::new();
        for &face in &Face::ALL {
            for u in 0..FACE_N {
                for v in 0..FACE_N {
                    let block = self.underground_block(TileCoord::new(face, u, v), depth);
                    *census.entry(block).or_insert(0) += 1;
                }
            }
        }
        census
    }
}

/// Surface world position (planet-local frame) at height `h`.
pub fn surface_pos_for(t: TileCoord, h: u8) -> Vec3 {
    t.surface_pos(h)
}

/// Outward unit normal (sphere direction) at a tile — the local "up".
pub fn tile_normal(t: TileCoord) -> Vec3 {
    t.surface_pos(0).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_to_sphere_is_unit_and_face_consistent() {
        for &face in &Face::ALL {
            for uv in [(0.0, 0.0), (32.0, 32.0), (64.0, 64.0), (17.3, 48.9)] {
                let d = cube_to_sphere(face, uv.0, uv.1);
                assert!((d.length() - 1.0).abs() < 1e-5, "{face:?} {uv:?}: {d:?}");
                // Dominant axis must agree with the face (interior points).
                if uv.0 > 1.0 && uv.0 < 63.0 && uv.1 > 1.0 && uv.1 < 63.0 {
                    assert_eq!(sphere_to_tile(d).face, face, "{face:?} at {uv:?}");
                }
            }
        }
    }

    #[test]
    fn shared_vertices_across_edges_are_identical() {
        // Every cube vertex (±1,±1,±1) is computed by exactly 3 faces; the
        // equiangular warp must give the SAME point from all of them.
        let eps = 1e-4;
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    let v = Vec3::new(sx, sy, sz);
                    let mut found: Vec<Vec3> = Vec::new();
                    for &face in &Face::ALL {
                        // Corner (u_f, v_f) ∈ {0, N} for each face; the vertex
                        // dirs are the 8 cube corners from 3 faces each.
                        for uf in [0.0, FACE_N as f32] {
                            for vf in [0.0, FACE_N as f32] {
                                let d = cube_to_sphere(face, uf, vf);
                                if (d - v.normalize()).length() < eps {
                                    found.push(d);
                                }
                            }
                        }
                    }
                    assert!(found.len() >= 3, "vertex {v:?} only found {}/3", found.len());
                    for d in &found {
                        assert!((d - found[0]).length() < 1e-5, "crack at vertex {v:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn sphere_to_tile_roundtrips_all_faces() {
        for &face in &Face::ALL {
            for (u, v) in [(0, 0), (1, 2), (32, 33), (63, 63), (7, 58), (31, 32)] {
                let t = TileCoord::new(face, u, v);
                let d = t.normal();
                let back = sphere_to_tile(d);
                assert_eq!(back, t, "roundtrip {face:?} ({u},{v}) -> {back:?}");
            }
        }
    }

    #[test]
    fn step_tile_invertible_and_circumnavigates() {
        // Forward-then-backward: for every face + every cardinal direction,
        // stepping forward k times then back k times (each step possibly
        // crossing a seam) returns to the EXACT starting tile.
        let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        for &face in &Face::ALL {
            for (u, v) in [(5, 7), (32, 32), (60, 40)] {
                let start = TileCoord::new(face, u, v);
                for &(du, dv) in dirs.iter() {
                    let mut t = start;
                    let mut dir = (du, dv);
                    for _ in 0..(FACE_N as i32) {
                        let (nt, nd) = step_tile_with_dir(t, dir.0, dir.1);
                        t = nt;
                        dir = nd;
                    }
                    // Walk back with the inverse direction: must return to start.
                    let mut b = t;
                    let mut bdir = (-dir.0, -dir.1);
                    for _ in 0..(FACE_N as i32) {
                        let (nb, nd) = step_tile_with_dir(b, bdir.0, bdir.1);
                        b = nb;
                        bdir = nd;
                    }
                    assert_eq!(
                        b, start,
                        "{face:?} ({u},{v}) dir ({du},{dv}): inverse did not return to start"
                    );
                }
            }
        }
    }

    #[test]
    fn equator_row_circumnavigates_in_four_faces() {
        // Stepping 4×FACE_N along any face's u/v equator row must return to
        // the exact starting tile (the classic cube-sphere circumnavigation).
        let dirs = [(1, 0), (0, 1)];
        for &face in &Face::ALL {
            for &(du, dv) in dirs.iter() {
                let start = TileCoord::new(face, 32, 32);
                let mut t = start;
                let mut dir = (du, dv);
                for _ in 0..(4 * FACE_N as i32) {
                    let (nt, nd) = step_tile_with_dir(t, dir.0, dir.1);
                    t = nt;
                    dir = nd;
                }
                assert_eq!(t, start, "{face:?} ({du},{dv}) equator loop open: {t:?}");
            }
        }
    }
}