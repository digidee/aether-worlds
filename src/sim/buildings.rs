//! M12 buildings: the crisp zero-to-hero catalogue. Four per-resource
//! storage units (bots deposit carried loot HERE), four refiners
//! (Sawmill/Stonecutter/Smelter/AetherRefinery), the Workshop (auto-crafts
//! WoodPick -> StonePick -> IronPick), ResearchLab, Road + ColonyCore.
//! Every cost uses already-reachable resources (no catch-22). All buildings
//! are placed on `TileCoord`s of the 360° cube-sphere surface.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::sim::economy::Resource;
use crate::sim::tech::Tech;
use crate::voxel::TileCoord;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Building {
    ColonyCore,
    /// M15 satellite city center: claims a distant continent, raises the
    /// bot cap (+12 per city) and anchors local districts.
    CityHub,
    // ---- Per-resource storage (deposit targets for carrying bots) ----
    WoodStorage,
    StoneStorage,
    OreStorage,
    CrystalStorage,
    // ---- Refiners ----
    Sawmill,
    Stonecutter,
    Smelter,
    AetherRefinery,
    // ---- Support ----
    Workshop,
    ResearchLab,
    /// M15 P3: bot recharge pad — restores energy to low & stopped bots.
    ChargingStation,
    /// Paved road tile (1 StoneBrick) — bots move 2.5× faster on it.
    Road,
    /// M17: sloped paved ramp (1 StoneBrick) — bridges a 1-voxel elevation
    /// step at full road speed (flat-only off-road movement, M17 1A).
    Ramp,
    /// M21 Age V: heavy orbital launchpad & gantry (max 1 per planet,
    /// gated on `Tech::OrbitalRocketry`). The 4-stage Colony Starship is
    /// physically assembled on top of it via `BlueprintKind::RocketStage`.
    Launchpad,
    /// Vertical elevator linking the surface to underground strata.
    MineShaft,
}

impl Building {
    /// M20: bold signature color (sRGB, shader-side linearized) used to tint
    /// the 3D construction-site scaffolding of a [`BlueprintKind::Build`]
    /// blueprint — matches the building's own visual palette.
    pub fn signature_color(self) -> [f32; 3] {
        match self {
            Building::ColonyCore => [0.15, 0.88, 1.0],
            Building::CityHub => [0.95, 0.72, 0.22],
            Building::WoodStorage => [0.62, 0.35, 0.14],
            Building::StoneStorage => [0.48, 0.52, 0.58],
            Building::OreStorage => [0.62, 0.26, 0.14],
            Building::CrystalStorage => [0.15, 0.95, 1.0],
            Building::Sawmill => [0.66, 0.42, 0.16],
            Building::Stonecutter => [0.30, 0.44, 0.58],
            Building::Smelter => [0.68, 0.18, 0.14],
            Building::AetherRefinery => [0.42, 0.18, 0.68],
            Building::Workshop => [0.78, 0.44, 0.14],
            Building::ResearchLab => [0.18, 0.36, 0.78],
            Building::ChargingStation => [0.15, 1.0, 0.72],
            Building::Road => [0.50, 0.52, 0.56],
            Building::Ramp => [0.60, 0.63, 0.68],
            Building::Launchpad => [0.92, 0.36, 0.16],
            Building::MineShaft => [0.78, 0.56, 0.18],
        }
    }
    #[allow(dead_code)] // spec catalogue surface; exercised by tests.
    pub const ALL: [Building; 17] = [
        Building::ColonyCore,
        Building::CityHub,
        Building::WoodStorage,
        Building::StoneStorage,
        Building::OreStorage,
        Building::CrystalStorage,
        Building::Sawmill,
        Building::Stonecutter,
        Building::Smelter,
        Building::AetherRefinery,
        Building::Workshop,
        Building::ResearchLab,
        Building::ChargingStation,
        Building::Road,
        Building::Ramp,
        Building::Launchpad,
        Building::MineShaft,
    ];

    #[allow(dead_code)] // spec catalogue surface; exercised by tests.
    pub fn name(self) -> &'static str {
        match self {
            Building::ColonyCore => "ColonyCore",
            Building::CityHub => "CityHub",
            Building::WoodStorage => "WoodStorage",
            Building::StoneStorage => "StoneStorage",
            Building::OreStorage => "OreStorage",
            Building::CrystalStorage => "CrystalStorage",
            Building::Sawmill => "Sawmill",
            Building::Stonecutter => "Stonecutter",
            Building::Smelter => "Smelter",
            Building::AetherRefinery => "AetherRefinery",
            Building::Workshop => "Workshop",
            Building::ResearchLab => "ResearchLab",
            Building::ChargingStation => "Charger",
            Building::Road => "Road",
            Building::Ramp => "Ramp",
            Building::Launchpad => "Launchpad",
            Building::MineShaft => "MineShaft",
        }
    }

    /// Construction cost (only reachable resources; ColonyCore is pre-placed).
    pub fn cost(self) -> Vec<(Resource, u32)> {
        match self {
            Building::ColonyCore => vec![], // placed at colony start (free)
            Building::CityHub => vec![
                (Resource::Planks, 6),
                (Resource::StoneBrick, 8),
                (Resource::IronIngot, 2),
            ],
            Building::WoodStorage => vec![(Resource::Planks, 6)],
            Building::StoneStorage => vec![(Resource::Planks, 6)],
            Building::OreStorage => {
                vec![(Resource::Planks, 6), (Resource::StoneBrick, 6)]
            }
            Building::CrystalStorage => {
                vec![(Resource::StoneBrick, 6), (Resource::IronIngot, 6)]
            }
            Building::Sawmill => vec![(Resource::Wood, 4)],
            Building::Stonecutter => vec![(Resource::Planks, 4), (Resource::Stone, 4)],
            Building::Smelter => vec![(Resource::StoneBrick, 8), (Resource::Planks, 4)],
            Building::AetherRefinery => {
                vec![(Resource::StoneBrick, 8), (Resource::IronIngot, 6)]
            }
            Building::Workshop => vec![(Resource::Planks, 6)],
            Building::ResearchLab => {
                vec![(Resource::Planks, 6), (Resource::StoneBrick, 6)]
            }
            Building::ChargingStation => {
                vec![(Resource::Planks, 4), (Resource::StoneBrick, 4)]
            }
            Building::Road | Building::Ramp => vec![(Resource::StoneBrick, 1)],
            Building::Launchpad => vec![
                (Resource::StoneBrick, 16),
                (Resource::IronIngot, 8),
            ],
            Building::MineShaft => vec![
                (Resource::Planks, 6),
                (Resource::StoneBrick, 6),
                (Resource::IronIngot, 2),
            ],
        }
    }

    /// Storage unit dedicated to a raw resource (deposit target for bots).
    pub fn storage_resource(self) -> Option<Resource> {
        match self {
            Building::WoodStorage => Some(Resource::Wood),
            Building::StoneStorage => Some(Resource::Stone),
            Building::OreStorage => Some(Resource::IronOre),
            Building::CrystalStorage => Some(Resource::AetherCrystal),
            _ => None,
        }
    }

    /// Tech gate (None = buildable from the start; no catch-22s anywhere).
    pub fn tech_gate(self) -> Option<Tech> {
        None
    }

    /// Science generated per tick when staffed (ResearchLab).
    pub fn science_rate(self) -> u32 {
        match self {
            Building::ResearchLab => 1,
            _ => 0,
        }
    }

    // ------------------------------------------------- M13 inspector data

    /// Inspector category shown in the Selected Building card.
    pub fn category(self) -> &'static str {
        match self {
            Building::ColonyCore => "Hub",
            Building::CityHub => "City Hub",
            Building::WoodStorage
            | Building::StoneStorage
            | Building::OreStorage
            | Building::CrystalStorage => "Storage",
            Building::Sawmill
            | Building::Stonecutter
            | Building::Smelter
            | Building::AetherRefinery => "Refiner",
            Building::Workshop => "Crafting",
            Building::ResearchLab => "Science",
            Building::ChargingStation => "Energy",
            Building::Road | Building::Ramp => "Infrastructure",
            Building::Launchpad => "Spaceport",
            Building::MineShaft => "Mining",
        }
    }

    /// Concise plain-English usage explanation (ASCII only).
    pub fn description(self) -> &'static str {
        match self {
            Building::ColonyCore => {
                "Colony heart: bot dropoff, power source and bot cap. Pre-built at landing."
            }
            Building::CityHub => {
                "Satellite city center: claims a distant continent, raises bot cap (+12), spawns local bots & anchors local districts."
            }
            Building::WoodStorage => {
                "Bots deposit harvested Wood here instead of hauling it to the core."
            }
            Building::StoneStorage => {
                "Stores harvested Stone so haulers can feed the Stonecutter."
            }
            Building::OreStorage => "Stores IronOre so haulers can feed the Smelter.",
            Building::CrystalStorage => "Stores AetherCrystal mined with the IronPick.",
            Building::Sawmill => "Refines Wood into Planks for tools and building recipes.",
            Building::Stonecutter => "Refines Stone into StoneBricks for roads and buildings.",
            Building::Smelter => "Smelts IronOre + Wood into IronIngots for picks and heavy industry.",
            Building::AetherRefinery => {
                "Refines AetherCrystal + IronIngot into high-density AetherCells."
            }
            Building::Workshop => {
                "Crafts WoodPick -> StonePick -> IronPick tool tiers for faster mining."
            }
            Building::ResearchLab => {
                "Generates +1 Science/tick to unlock the tech tree."
            }
            Building::ChargingStation => {
                "Recharges low-energy & stopped bots (+30 energy/tick within 3 tiles) along city districts and highways."
            }
            Building::Road => {
                "Level paved road & bridge/viaduct: 3.00x speed, low battery drain, spans water and valleys at deck height."
            }
            Building::Ramp => {
                "Sloped paved ramp: lets bots climb or descend a 1-voxel elevation step at full road speed."
            }
            Building::Launchpad => {
                "Heavy orbital launchpad & gantry (max 1). Builds the 4-stage Colony Starship."
            }
            Building::MineShaft => {
                "Vertical mine elevator linking surface (depth 0) to underground strata (depths 1-6)."
            }
        }
    }

    /// Live recipe / function summary for the inspector card (ASCII only).
    pub fn recipe_summary(self) -> &'static str {
        match self {
            Building::Sawmill => "1 Wood -> 2 Planks",
            Building::Stonecutter => "1 Stone -> 2 StoneBricks",
            Building::Smelter => "1 IronOre + 1 Wood -> 2 IronIngets",
            Building::AetherRefinery => "1 Crystal + 1 Ingot -> 1 AetherCell",
            Building::Workshop => {
                "WoodPick: 4 Planks | StonePick: 4 Bricks + 2 Planks | IronPick: 4 Ingots + 2 Planks"
            }
            Building::Road => "3.00x bot speed (eliminates off-road penalty)",
            Building::Ramp => "Bridges |dh| == 1 slope at 3.00x speed",
            Building::ResearchLab => "+1 Science/tick while staffed",
            Building::ChargingStation => "+30 Energy/tick (radius 3) | Bot Recharge Pad",
            Building::ColonyCore => "Pre-built (free)",
            Building::CityHub => "+12 Bot Cap | Local Bot Spawn | Satellite City Anchor",
            Building::Launchpad => "4-Stage Colony Starship Assembly | Age V Space Program",
            Building::MineShaft => "Vertical transit: depth 0 <-> 1..6 | DeepMiner access",
            _ => "Stores harvested resources",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct DigOrder {
    pub tile: TileCoord,
    pub depth: u8,
}

/// Phase 4: Planetary Core Express Tunnel linking two distant `Building::MineShaft`s
/// straight through the planet interior chord.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct CoreTunnel {
    pub shaft_a: TileCoord,
    pub shaft_b: TileCoord,
    /// Boring progress in 0.0..=1.0 (1.0 when complete).
    pub progress: f32,
    pub complete: bool,
    /// Number of 25% milestone ore/aether bursts already yielded (0..=4).
    #[serde(default)]
    pub yielded_steps: u8,
}

impl CoreTunnel {
    pub fn links(&self, a: TileCoord, b: TileCoord) -> bool {
        (self.shaft_a == a && self.shaft_b == b) || (self.shaft_a == b && self.shaft_b == a)
    }

    pub fn partner(&self, tile: TileCoord) -> Option<TileCoord> {
        if self.shaft_a == tile {
            Some(self.shaft_b)
        } else if self.shaft_b == tile {
            Some(self.shaft_a)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Placed {
    pub kind: Building,
    /// Surface tile on the 360° cube-sphere (bot/building placement frame).
    pub tile: TileCoord,
}

/// M17: one queued earthworks/construction job. Bots physically walk to a
/// tile adjacent to `tile` and accumulate `progress` until
/// [`BlueprintKind::work_required`] is met, then the colony applies the
/// edit (cut/fill terrain, pave a road deck, build a ramp, bore a tunnel)
/// and pays/refunds the real resources.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BlueprintKind {
    /// Dig terrain down by 1 layer toward `target_h` (yields +1 Dirt or +1 Stone).
    Cut { target_h: u8 },
    /// Raise terrain up by 1 layer toward `target_h` (spends 1 Dirt, else 1 Stone).
    Fill { target_h: u8 },
    /// Build a flat paved Road / elevated viaduct bridge at `deck_h` (spends 1 StoneBrick).
    Road { deck_h: u8 },
    /// Build a sloped paved Ramp bridging a 1-voxel step (spends 1 StoneBrick).
    Ramp,
    /// Mine a horizontal mountain Tunnel at `floor_h < terrain_h` (requires WoodPick, yields +1 Stone).
    Tunnel { floor_h: u8 },
    /// M20: a building construction SITE — queued PAID-UPFRONT
    /// (`Colony::queue_building_site` deducts `kind.cost()` immediately);
    /// any empty-handed harvester engineers it and the finished building
    /// physically rises out of the ground.
    Build { kind: Building },
    /// M21: one physical stage of the 4-stage Colony Starship, built
    /// (PAID-UPFRONT via `Colony::queue_rocket_stage`) on top of the
    /// completed `Building::Launchpad` tile. `stage` is 2..=4:
    /// 2 = Hull & Frame, 3 = Thruster & Aether Drive,
    /// 4 = Cryo-Seed Capsule & Fuel.
    RocketStage { stage: u8 },
}

impl BlueprintKind {
    /// Work ticks (scaled by the engineer's mining-power gene) needed to
    /// finish this blueprint. Tunnels are deep bores: 5.0. M20 building
    /// sites: storages/chargers 2.0, refiners/workshop/labs 3.0, else 4.0.
    pub fn work_required(self) -> f32 {
        match self {
            BlueprintKind::Cut { .. } => 2.0,
            BlueprintKind::Fill { .. } => 2.0,
            BlueprintKind::Road { .. } => 2.0,
            BlueprintKind::Ramp => 2.0,
            BlueprintKind::Tunnel { .. } => 5.0,
            BlueprintKind::Build { kind } => match kind {
                Building::WoodStorage
                | Building::StoneStorage
                | Building::OreStorage
                | Building::CrystalStorage
                | Building::ChargingStation => 2.0,
                Building::Sawmill
                | Building::Stonecutter
                | Building::Smelter
                | Building::AetherRefinery
                | Building::Workshop
                | Building::ResearchLab => 3.0,
                // M21: the heavy orbital gantry is a deep build.
                Building::Launchpad => 5.0,
                _ => 4.0,
            },
            // M21: compact orbital assembly keeps the space program on the
            // early wood/stone/iron supply chain rather than requiring the
            // late Aether industry before the first launch.
            BlueprintKind::RocketStage { stage } => match stage {
                2 => 3.0,
                _ => 4.0,
            },
        }
    }

    /// Short label for HUD / toasts. M20: building sites render as
    /// `Build <Kind>` (the only dynamic label).
    #[allow(dead_code)] // spec surface; exercised by tests.
    pub fn label(self) -> String {
        match self {
            BlueprintKind::Cut { .. } => "Cut".to_string(),
            BlueprintKind::Fill { .. } => "Fill".to_string(),
            BlueprintKind::Road { .. } => "Road".to_string(),
            BlueprintKind::Ramp => "Ramp".to_string(),
            BlueprintKind::Tunnel { .. } => "Tunnel".to_string(),
            BlueprintKind::Build { kind } => format!("Build {}", kind.name()),
            BlueprintKind::RocketStage { stage } => {
                format!("Starship Stage {stage}: {}", rocket_stage_name(stage))
            }
        }
    }
}

/// M21: crisp stage name of the Colony Starship assembly (1 = the
/// Launchpad foundation itself; 5+ = the starship has launched).
pub fn rocket_stage_name(stage: u8) -> &'static str {
    match stage {
        1 => "Launchpad Foundation",
        2 => "Starship Hull & Frame",
        3 => "Thruster & Aether Drive",
        4 => "Cryo-Seed Capsule & Fuel",
        _ => "Starship Launched",
    }
}

/// M21: upfront resource cost of starship stage `stage` (2..=4); `&[]`
/// for any other stage value.
pub fn rocket_stage_cost(stage: u8) -> &'static [(Resource, u32)] {
    match stage {
        2 => &[
            (Resource::Planks, 8),
            (Resource::IronIngot, 8),
        ],
        3 => &[
            (Resource::StoneBrick, 12),
            (Resource::IronIngot, 8),
        ],
        4 => &[
            (Resource::Planks, 8),
            (Resource::StoneBrick, 8),
        ],
        _ => &[],
    }
}

/// M17: one queued blueprint awaiting physical bot construction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blueprint {
    pub tile: TileCoord,
    pub kind: BlueprintKind,
    /// Work progress accumulated by bots (completes when >= work_required()).
    pub progress: f32,
}

/// Paved Road tiles (bot pathfinding speed bonus + causeway passability).
pub fn road_tiles(placed: &[Placed]) -> HashSet<TileCoord> {
    placed
        .iter()
        .filter(|p| p.kind == Building::Road)
        .map(|p| p.tile)
        .collect()
}

/// ColonyCore tile (dropoff + power source); first placed core wins.
#[allow(dead_code)]
pub fn colony_core(placed: &[Placed]) -> Option<TileCoord> {
    placed
        .iter()
        .find(|p| p.kind == Building::ColonyCore)
        .map(|p| p.tile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::TileCoord;

    #[test]
    fn costs_reachable_no_catch22() {
        // M12 DAG from ZERO: Wood (bare hands) -> Sawmill (4 Wood) ->
        // Planks -> Workshop/WoodStorage/StoneStorage/Stonecutter ->
        // StoneBrick -> Smelter/ResearchLab/OreStorage -> IronIngot ->
        // CrystalStorage/AetherRefinery.
        assert_eq!(Building::Sawmill.cost(), vec![(Resource::Wood, 4)]);
        assert_eq!(Building::Workshop.cost(), vec![(Resource::Planks, 6)]);
        assert_eq!(Building::WoodStorage.cost(), vec![(Resource::Planks, 6)]);
        assert_eq!(Building::StoneStorage.cost(), vec![(Resource::Planks, 6)]);
        assert_eq!(
            Building::Stonecutter.cost(),
            vec![(Resource::Planks, 4), (Resource::Stone, 4)]
        );
        assert_eq!(Building::Road.cost(), vec![(Resource::StoneBrick, 1)]);
        assert_eq!(
            Building::Smelter.cost(),
            vec![(Resource::StoneBrick, 8), (Resource::Planks, 4)]
        );
        assert_eq!(
            Building::ResearchLab.cost(),
            vec![(Resource::Planks, 6), (Resource::StoneBrick, 6)]
        );
        assert_eq!(
            Building::OreStorage.cost(),
            vec![(Resource::Planks, 6), (Resource::StoneBrick, 6)]
        );
        assert_eq!(
            Building::CrystalStorage.cost(),
            vec![(Resource::StoneBrick, 6), (Resource::IronIngot, 6)]
        );
        assert_eq!(
            Building::AetherRefinery.cost(),
            vec![(Resource::StoneBrick, 8), (Resource::IronIngot, 6)]
        );
        // No tech gates anywhere: zero catch-22s in tests/AI.
        for b in Building::ALL {
            assert_eq!(b.tech_gate(), None);
        }
        // M15 CityHub: no tech gate (IronIngot cost is the natural gate).
        // M15 P2: trimmed to 6/8/2 so the city stays affordable under the
        // petri-dish economy (energy burn + depleted local resource rings).
        assert_eq!(Building::CityHub.cost(), vec![
            (Resource::Planks, 6),
            (Resource::StoneBrick, 8),
            (Resource::IronIngot, 2)
        ]);
        assert_eq!(Building::CityHub.tech_gate(), None);
        assert_eq!(Building::CityHub.storage_resource(), None);
        assert_eq!(Building::CityHub.science_rate(), 0);
        assert_eq!(Building::CityHub.category(), "City Hub");
        // M15 P3 Charger: cheap, ungated, pure support (energy category).
        assert_eq!(
            Building::ChargingStation.cost(),
            vec![(Resource::Planks, 4), (Resource::StoneBrick, 4)]
        );
        assert_eq!(Building::ChargingStation.name(), "Charger");
        assert_eq!(Building::ChargingStation.tech_gate(), None);
        assert_eq!(Building::ChargingStation.storage_resource(), None);
        assert_eq!(Building::ChargingStation.science_rate(), 0);
        assert_eq!(Building::ChargingStation.category(), "Energy");
        assert_eq!(
            Building::ChargingStation.recipe_summary(),
            "+30 Energy/tick (radius 3) | Bot Recharge Pad"
        );
        // M17 Ramp: cheap infrastructure, no tech gate, no storage/science.
        assert_eq!(Building::Ramp.name(), "Ramp");
        assert_eq!(Building::Ramp.cost(), vec![(Resource::StoneBrick, 1)]);
        assert_eq!(Building::Ramp.tech_gate(), None);
        assert_eq!(Building::Ramp.storage_resource(), None);
        assert_eq!(Building::Ramp.science_rate(), 0);
        assert_eq!(Building::Ramp.category(), "Infrastructure");
        assert_eq!(
            Building::Ramp.description(),
            "Sloped paved ramp: lets bots climb or descend a 1-voxel elevation step at full road speed."
        );
        assert_eq!(
            Building::Ramp.recipe_summary(),
            "Bridges |dh| == 1 slope at 3.00x speed"
        );
        // M21 Age V Launchpad: heavy orbital gantry, max 1 per planet.
        assert_eq!(Building::Launchpad.name(), "Launchpad");
        assert_eq!(
            Building::Launchpad.cost(),
            vec![(Resource::StoneBrick, 16), (Resource::IronIngot, 8)]
        );
        assert_eq!(Building::Launchpad.signature_color(), [0.92, 0.36, 0.16]);
        assert_eq!(Building::Launchpad.tech_gate(), None);
        assert_eq!(Building::Launchpad.storage_resource(), None);
        assert_eq!(Building::Launchpad.science_rate(), 0);
        assert_eq!(Building::Launchpad.category(), "Spaceport");
        assert_eq!(
            Building::Launchpad.description(),
            "Heavy orbital launchpad & gantry (max 1). Builds the 4-stage Colony Starship."
        );
        assert_eq!(Building::ALL.len(), 17);
        assert_eq!(Building::MineShaft.name(), "MineShaft");
        assert_eq!(
            Building::MineShaft.cost(),
            vec![
                (Resource::Planks, 6),
                (Resource::StoneBrick, 6),
                (Resource::IronIngot, 2)
            ]
        );
        assert_eq!(Building::MineShaft.category(), "Mining");
        assert_eq!(Building::MineShaft.storage_resource(), None);
    }

    /// M21: 4-stage Colony Starship blueprint helpers.
    #[test]
    fn rocket_stage_names_costs_and_work() {
        assert_eq!(rocket_stage_name(1), "Launchpad Foundation");
        assert_eq!(rocket_stage_name(2), "Starship Hull & Frame");
        assert_eq!(rocket_stage_name(3), "Thruster & Aether Drive");
        assert_eq!(rocket_stage_name(4), "Cryo-Seed Capsule & Fuel");
        assert_eq!(rocket_stage_name(5), "Starship Launched");
        assert_eq!(rocket_stage_name(0), "Starship Launched");
        assert_eq!(
            rocket_stage_cost(2),
            &[(Resource::Planks, 8), (Resource::IronIngot, 8)]
        );
        assert_eq!(
            rocket_stage_cost(3),
            &[(Resource::StoneBrick, 12), (Resource::IronIngot, 8)]
        );
        assert_eq!(
            rocket_stage_cost(4),
            &[(Resource::Planks, 8), (Resource::StoneBrick, 8)]
        );
        assert_eq!(rocket_stage_cost(1), &[]);
        assert_eq!(rocket_stage_cost(5), &[]);
        // Work requirements: Launchpad site 5.0, stage 2 = 3.0, 3/4 = 4.0.
        assert_eq!(
            BlueprintKind::Build { kind: Building::Launchpad }.work_required(),
            5.0
        );
        assert_eq!(BlueprintKind::RocketStage { stage: 2 }.work_required(), 3.0);
        assert_eq!(BlueprintKind::RocketStage { stage: 3 }.work_required(), 4.0);
        assert_eq!(BlueprintKind::RocketStage { stage: 4 }.work_required(), 4.0);
        // Labels.
        assert_eq!(
            BlueprintKind::Build { kind: Building::Launchpad }.label(),
            "Build Launchpad"
        );
        assert_eq!(
            BlueprintKind::RocketStage { stage: 2 }.label(),
            "Starship Stage 2: Starship Hull & Frame"
        );
        assert_eq!(
            BlueprintKind::RocketStage { stage: 4 }.label(),
            "Starship Stage 4: Cryo-Seed Capsule & Fuel"
        );
    }

    #[test]
    fn blueprint_kinds_work_and_labels() {
        use super::{Blueprint, BlueprintKind};
        assert_eq!(BlueprintKind::Cut { target_h: 7 }.work_required(), 2.0);
        assert_eq!(BlueprintKind::Fill { target_h: 7 }.work_required(), 2.0);
        assert_eq!(
            BlueprintKind::Road { deck_h: 7 }.work_required(),
            2.0
        );
        assert_eq!(BlueprintKind::Ramp.work_required(), 2.0);
        assert_eq!(BlueprintKind::Tunnel { floor_h: 7 }.work_required(), 5.0);
        assert_eq!(BlueprintKind::Cut { target_h: 7 }.label(), "Cut");
        assert_eq!(BlueprintKind::Fill { target_h: 7 }.label(), "Fill");
        assert_eq!(BlueprintKind::Road { deck_h: 7 }.label(), "Road");
        assert_eq!(BlueprintKind::Ramp.label(), "Ramp");
        assert_eq!(BlueprintKind::Tunnel { floor_h: 7 }.label(), "Tunnel");
        let bp = Blueprint {
            tile: crate::voxel::TileCoord::new(crate::voxel::Face::PosY, 0, 0),
            kind: BlueprintKind::Cut { target_h: 6 },
            progress: 0.0,
        };
        assert_eq!(bp.kind.label(), "Cut");
    }

    #[test]
    fn storage_resource_mapping() {
        assert_eq!(
            Building::WoodStorage.storage_resource(),
            Some(Resource::Wood)
        );
        assert_eq!(
            Building::StoneStorage.storage_resource(),
            Some(Resource::Stone)
        );
        assert_eq!(
            Building::OreStorage.storage_resource(),
            Some(Resource::IronOre)
        );
        assert_eq!(
            Building::CrystalStorage.storage_resource(),
            Some(Resource::AetherCrystal)
        );
        assert_eq!(Building::Sawmill.storage_resource(), None);
        assert_eq!(Building::ColonyCore.storage_resource(), None);
        // Every storage resource is distinct.
        let mut seen = std::collections::HashSet::new();
        for b in [
            Building::WoodStorage,
            Building::StoneStorage,
            Building::OreStorage,
            Building::CrystalStorage,
        ] {
            assert!(seen.insert(b.storage_resource().unwrap()));
        }
    }

    #[test]
    fn road_tiles_and_core() {
        let t = |f: u8, u: u32, v: u32| TileCoord::new(
            [
                crate::voxel::Face::PosY,
                crate::voxel::Face::NegY,
                crate::voxel::Face::PosX,
                crate::voxel::Face::NegX,
                crate::voxel::Face::PosZ,
                crate::voxel::Face::NegZ,
            ][f as usize],
            u,
            v,
        );
        let placed = vec![
            Placed {
                kind: Building::ColonyCore,
                tile: t(0, 32, 32),
            },
            Placed {
                kind: Building::Road,
                tile: t(0, 33, 32),
            },
            Placed {
                kind: Building::Road,
                tile: t(0, 34, 32),
            },
            Placed {
                kind: Building::Smelter,
                tile: t(0, 36, 32),
            },
        ];
        let roads = road_tiles(&placed);
        assert_eq!(roads.len(), 2);
        assert!(roads.contains(&t(0, 33, 32)));
        assert!(!roads.contains(&t(0, 36, 32)));
        assert_eq!(colony_core(&placed), Some(t(0, 32, 32)));
        assert_eq!(colony_core(&[]), None);
    }

    #[test]
    fn science_rate_only_research_lab() {
        assert_eq!(Building::ResearchLab.science_rate(), 1);
        assert_eq!(Building::ColonyCore.science_rate(), 0);
        assert_eq!(Building::Sawmill.science_rate(), 0);
    }
}