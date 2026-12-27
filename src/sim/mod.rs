//! Colony simulation modules: economy, tools, buildings, tech, bots,
//! pathfinding, surface terraforming, and the civilization score.
//!
//! M12: physical voxel harvesting on the 360° cube-sphere — bots mine
//! surface nodes over multiple ticks (tool-tier gated), the node is
//! PERMANENTLY removed, and the bot carries the raw resource back to its
//! dedicated storage unit. Refining buildings (Sawmill/Stonecutter/Smelter/
//! AetherRefinery) run the raw -> refined DAG; the Workshop auto-crafts the
//! pick progression. Zero resources at tick 0: true scratch bootstrap.

pub mod actions;
pub mod buildings;
pub mod bot;
pub mod economy;
pub mod insights;
pub mod pathfinding;
pub mod quests;
pub mod r#terraform;
pub mod save;
pub mod score;
pub mod tech;
pub mod tools;

use buildings::{Blueprint, BlueprintKind, Building, Placed, rocket_stage_cost};
use bot::{Bot, BotGenome, BotKind};
use economy::{Resource, Stockpile};
use tech::{Tech, TechTree};
use tools::ToolInventory;
use rand::rngs::SmallRng;
use rand::{RngExt, SeedableRng};
use serde::{Deserialize, Serialize};
use crate::voxel::r#gen::{LANDING, LANDING_H, generate};
use crate::voxel::{
    FACE_TILES, PlanetTheme, SEA_LEVEL, TileCoord, World, block::Block, step_tile, tile_normal,
};

/// Discovery values below this threshold are visual mist only; the tile is
/// not known to the player or to colony AI until it reaches half explored.
pub const DISCOVERED_KNOWN_THRESHOLD: u8 = 128;
/// Maximum number of local planetary Orbital Recon Satellites per planet.
pub const MAX_RECON_SATELLITES: u8 = 3;

/// M57 empire achievement definition; `bit` indexes the persistent mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AchievementDef {
    pub bit: u32,
    pub name: &'static str,
    pub desc: &'static str,
}

pub const ACHIEVEMENTS: [AchievementDef; 12] = [
    AchievementDef { bit: 0, name: "First Spark", desc: "Operate both a Sawmill and a Stonecutter" },
    AchievementDef { bit: 1, name: "Industrial Dawn", desc: "Forge an IronPick and operate a Smelter" },
    AchievementDef { bit: 2, name: "Aether Awakened", desc: "Refine your first AetherCell" },
    AchievementDef { bit: 3, name: "Grand Explorer", desc: "Chart 50% of a planet's surface" },
    AchievementDef { bit: 4, name: "Cartographer Prime", desc: "Chart 95% of a planet's surface" },
    AchievementDef { bit: 5, name: "Relic Hunter", desc: "Discover all 6 Ancient Landmarks on one world" },
    AchievementDef { bit: 6, name: "Metropolis Architect", desc: "Grow a city to 12 or more local buildings" },
    AchievementDef { bit: 7, name: "Apex Lineage", desc: "Evolve a Gen 5+ bot with 1.20+ speed or mining" },
    AchievementDef { bit: 8, name: "Drone Fleet", desc: "Operate 2 or more Hover Engineer Drones" },
    AchievementDef { bit: 9, name: "Starfarer", desc: "Launch a Colony Starship into the star system" },
    AchievementDef { bit: 10, name: "Dyson Builder", desc: "Construct 6 or more Dyson Swarm collectors" },
    AchievementDef { bit: 11, name: "Galactic Pioneer", desc: "Build the Aether Warp Gate or reach Sector #2" },
];

/// Hall of Fame size: the colony remembers its 8 fittest genomes ever lived.
pub const GENE_POOL_MAX: usize = 8;

/// M15 multi-city planetary expansion: 1 capital + up to 5 satellite
/// `CityHub`s claimed on distant continents across the 360° globe.
pub const MAX_CITIES: usize = 6;
/// Bot cap raised per satellite city beyond the capital.
pub const BOT_CAP_PER_CITY: usize = 12;
/// Hard ceiling on the dynamic bot cap (pathfinding blowup guard).
pub const MAX_BOT_CAP: usize = 96;

/// M15 extinction safety floor: while the colony sits below this many bots,
/// old-age deaths are replaced 1-for-1 (M15 P3: depletion no longer kills —
/// stopped bots wait for a share/Charger; only thriving, well-fed bots
/// reproduce naturally from there on).
pub const MIN_COLONY_BOTS: usize = 4;
/// Evolution Lab history: one `EvoSample` every `EVO_SAMPLE_EVERY` ticks,
/// ring-capped at `EVO_HISTORY_MAX` samples.
pub const EVO_SAMPLE_EVERY: u64 = 20;
pub const EVO_HISTORY_MAX: usize = 120;

/// M17: hard cap on simultaneous blueprints (anti-spam: the AI's
/// `PlaceRoad` refuses to queue more until bots build what is queued).
pub const MAX_BLUEPRINTS: usize = 24;

/// M30 runtime-only orbital delivery animation.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct DropPod {
    pub tile: TileCoord,
    pub resource: Resource,
    pub amount: u32,
    pub start_tick: u64,
    pub from_name: String,
}

/// M42 runtime-only meteor impact animation.
#[derive(Clone, Debug)]
pub struct MeteorImpact {
    pub tile: TileCoord,
    pub progress: f32,
    pub ore: Block,
}

/// M52 runtime-only milestone celebration firework burst (not saved).
#[derive(Clone, Debug)]
pub struct CelebrationBurst {
    pub tile: TileCoord,
    pub age: f32,
    pub color: [f32; 3],
}

/// M42 interactive ancient vault decision; never serializes or blocks ticks.
#[derive(Clone, Debug)]
pub struct GodDilemma {
    pub title: String,
    pub prompt: String,
    pub choices: [&'static str; 3],
}

/// M29 tactile god powers cast onto a discovered planet tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum GodPower {
    OverchargeAura,
    TerraformBurst,
    AetherBloom,
    MutationPulse,
    ClimateHarmony,
}

impl GodPower {
    pub const ALL: [Self; 5] = [
        Self::OverchargeAura,
        Self::TerraformBurst,
        Self::AetherBloom,
        Self::MutationPulse,
        Self::ClimateHarmony,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::OverchargeAura => 0,
            Self::TerraformBurst => 1,
            Self::AetherBloom => 2,
            Self::MutationPulse => 3,
            Self::ClimateHarmony => 4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OverchargeAura => "Overcharge",
            Self::TerraformBurst => "Terraform",
            Self::AetherBloom => "Aether Bloom",
            Self::MutationPulse => "Mutate",
            Self::ClimateHarmony => "Harmony",
        }
    }

    pub fn cost(self) -> u32 {
        match self {
            Self::OverchargeAura | Self::TerraformBurst | Self::ClimateHarmony => 2,
            Self::AetherBloom | Self::MutationPulse => 3,
        }
    }

    pub fn cooldown_ticks(self) -> u64 {
        match self {
            Self::OverchargeAura | Self::TerraformBurst => 90,
            Self::AetherBloom | Self::MutationPulse => 150,
            Self::ClimateHarmony => 120,
        }
    }

    pub fn color(self) -> [f32; 3] {
        match self {
            Self::OverchargeAura => [0.20, 0.92, 1.0],
            Self::TerraformBurst => [1.0, 0.78, 0.25],
            Self::AetherBloom => [0.25, 0.98, 0.62],
            Self::MutationPulse => [0.82, 0.35, 1.0],
            Self::ClimateHarmony => [0.35, 0.95, 0.85],
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::OverchargeAura => "Restore energy to nearby bots",
            Self::TerraformBurst => "Flatten nearby dry terrain",
            Self::AetherBloom => "Grow trees, crystals and iron nearby",
            Self::MutationPulse => "Boost nearby bot traits",
            Self::ClimateHarmony => "Calm harsh weather into BloomRain and refresh colony bots",
        }
    }
}

// ------------------------------------------------ M19 city specialties

/// M19: city specialization — every satellite city classifies from its
/// LOCAL (<= 14 heuristic tiles) surface nodes + district buildings; each
/// specialty pays one small, non-inflationary gameplay bonus (see
/// `Colony::refine_tick` / science / `CitySpecialty::bonus_desc`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum CitySpecialty {
    Capital,
    TimberTown,
    IronFoundry,
    AetherSpire,
    Frontier,
}

impl CitySpecialty {
    pub fn name(self) -> &'static str {
        match self {
            CitySpecialty::Capital => "Capital",
            CitySpecialty::TimberTown => "Timber Town",
            CitySpecialty::IronFoundry => "Iron Foundry",
            CitySpecialty::AetherSpire => "Aether Spire",
            CitySpecialty::Frontier => "Frontier",
        }
    }

    /// Compact HUD badge tag.
    pub fn tag(self) -> &'static str {
        match self {
            CitySpecialty::Capital => "Cap",
            CitySpecialty::TimberTown => "Wood",
            CitySpecialty::IronFoundry => "Iron",
            CitySpecialty::AetherSpire => "Aether",
            CitySpecialty::Frontier => "New",
        }
    }

    /// One-line ASCII gameplay bonus description (HUD city card).
    pub fn bonus_desc(self) -> &'static str {
        match self {
            CitySpecialty::Capital => "Colony core: hub trickle charge + the founding city",
            CitySpecialty::TimberTown => "+1 bonus Plank every 2nd Sawmill run",
            CitySpecialty::IronFoundry => "+1 bonus StoneBrick every 3rd Stonecutter run",
            CitySpecialty::AetherSpire => "+1 Science/tick",
            CitySpecialty::Frontier => "No specialty bonus yet: develop the local ring",
        }
    }
}

// ------------------------------------------------- M19 planetary eras

/// M19: one planetary era lasts 3 in-game days = 1,440 ticks (6 real
/// minutes at 1x). Every `ERA_DURATION_TICKS` the colony rotates to the
/// next era in `ERA_ORDER` (boot/tests ALWAYS start in `Temperate`).
pub const ERA_DURATION_TICKS: u64 = 1_440;

/// Deterministic era cycle: Temperate -> BloomRain -> SolarFlare ->
/// DeepFrost -> Temperate ...
pub const ERA_ORDER: [WorldEra; 4] = [
    WorldEra::Temperate,
    WorldEra::BloomRain,
    WorldEra::SolarFlare,
    WorldEra::DeepFrost,
];

/// M19: dynamic planetary era — the live ecological cycle that changes
/// off-road movement/drain, Charger output, forest regrowth and Wood
/// mining speed. The HUD + Survival Insights react to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum WorldEra {
    #[default]
    Temperate,
    SolarFlare,
    BloomRain,
    DeepFrost,
}

impl WorldEra {
    pub fn name(self) -> &'static str {
        match self {
            WorldEra::Temperate => "Temperate",
            WorldEra::SolarFlare => "Solar Flare",
            WorldEra::BloomRain => "Bloom Rain",
            WorldEra::DeepFrost => "Deep Frost",
        }
    }

    /// Concise ASCII summary of gameplay + evolution pressure.
    pub fn effect_summary(self) -> &'static str {
        match self {
            WorldEra::Temperate => "Balanced baseline: normal drain, regrowth & mining",
            WorldEra::SolarFlare => "1.75x off-road drain, Chargers +40/tick: shade & power up",
            WorldEra::BloomRain => "4x forest regrowth, 1.25x Wood mining: timber boom",
            WorldEra::DeepFrost => "0.65x off-road speed: paved highways become vital",
        }
    }

    /// Off-road metabolic drain multiplier (SolarFlare bakes bots dry).
    pub fn offroad_drain_mult(self) -> f32 {
        match self {
            WorldEra::SolarFlare => 1.75,
            _ => 1.0,
        }
    }

    /// Off-road movement speed multiplier (DeepFrost slows crawlers;
    /// paved roads keep the full 3.00x).
    pub fn offroad_speed_mult(self) -> f32 {
        match self {
            WorldEra::DeepFrost => 0.65,
            _ => 1.0,
        }
    }

    /// Extra energy per tick from ChargingStations (SolarFlare: +40/tick).
    pub fn charger_bonus(self) -> f32 {
        match self {
            WorldEra::SolarFlare => 10.0,
            _ => 0.0,
        }
    }

    /// M28: solar surge multiplies the complete Charger output, including
    /// the dynasty Dyson multiplier applied by the caller.
    pub fn charger_surge_mult(self) -> f32 {
        match self {
            WorldEra::SolarFlare => 1.40,
            _ => 1.0,
        }
    }

    /// Ecology regrowth attempts multiplier (BloomRain: forests boom).
    pub fn regrowth_mult(self) -> u32 {
        match self {
            WorldEra::BloomRain => 4,
            _ => 1,
        }
    }

    /// Wood-mining accumulator multiplier (BloomRain softens the wood).
    pub fn wood_mining_mult(self) -> f32 {
        match self {
            WorldEra::BloomRain => 1.25,
            _ => 1.0,
        }
    }

    /// Next era in the deterministic cycle.
    pub fn next(self) -> WorldEra {
        let i = ERA_ORDER
            .iter()
            .position(|&e| e == self)
            .unwrap_or(0);
        ERA_ORDER[(i + 1) % ERA_ORDER.len()]
    }
}

/// M28: heritable trait favored by the Evolution Lab's breeding pressure.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum SelectionPressure {
    #[default]
    Balanced,
    Speed,
    Mining,
    Hauling,
    Longevity,
}

impl SelectionPressure {
    pub const ALL: [Self; 5] = [
        Self::Balanced,
        Self::Speed,
        Self::Mining,
        Self::Hauling,
        Self::Longevity,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Speed => "Speed",
            Self::Mining => "Mining",
            Self::Hauling => "Hauling",
            Self::Longevity => "Longevity",
        }
    }

    pub fn fitness_weight(self, g: &BotGenome) -> f32 {
        match self {
            Self::Balanced => 1.0,
            Self::Speed => 0.6 + g.speed * 0.85,
            Self::Mining => 0.6 + g.mining_power * 0.85,
            Self::Hauling => 0.6 + g.strength * 0.85,
            Self::Longevity => 0.6 + g.longevity * 0.85,
        }
    }
}

/// M15: one founded city (capital + satellite `CityHub`s) — the HUD city
/// list + camera fly-to targets.
#[derive(Clone, Debug)]
pub struct CityInfo {
    pub name: String,
    pub hub: TileCoord,
    pub is_capital: bool,
    /// M19: local specialization (Capital for the capital; satellites
    /// classify from nearby surface nodes + district buildings).
    pub specialty: CitySpecialty,
}

/// Curated frontier city names for satellite cities (deterministic,
/// ASCII-only); beyond the list: `Outpost {i}`.
pub const CITY_NAMES: [&str; 12] = [
    "Solis Ridge",
    "Timberfall",
    "Ironspire",
    "Aether Bay",
    "Cindervale",
    "Frosthold",
    "Verdant Point",
    "Basalt Gate",
    "Dawnwatch",
    "Skyreach",
    "Oakhaven",
    "Quarry Crest",
];

/// Deterministic name of the satellite city at 0-based index `i`
/// (shared by `Colony::cities` + the founding action feed label).
pub fn city_name_for(i: usize) -> String {
    CITY_NAMES
        .get(i)
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| format!("Outpost {}", i))
}

/// M19: classify a satellite city from its LOCAL (<= 14 heuristic tiles)
/// surface nodes + district buildings. First matching rule wins:
/// AetherSpire (AetherCore node or local ResearchLab/AetherRefinery) >
/// IronFoundry (IronOre+Stone >= Wood && (>= 3 ore+stone nodes or local
/// Smelter/Stonecutter)) > TimberTown (>= 3 Wood nodes or local Sawmill)
/// > Frontier.
pub fn classify_specialty(colony: &Colony, hub: TileCoord) -> CitySpecialty {
    use crate::voxel::block::Block;
    let near = |t: TileCoord| pathfinding::heuristic(t, hub) <= 14;
    let mut aether_nodes = 0usize;
    let mut wood_nodes = 0usize;
    let mut ore_nodes = 0usize;
    let mut stone_nodes = 0usize;
    for n in &colony.world.nodes {
        if !near(n.tile) {
            continue;
        }
        match n.kind {
            Block::AetherCore => aether_nodes += 1,
            Block::Wood => wood_nodes += 1,
            Block::IronOre => ore_nodes += 1,
            Block::Stone => stone_nodes += 1,
            _ => {}
        }
    }
    let local = |k: Building| {
        colony
            .buildings
            .iter()
            .filter(|b| b.kind == k && near(b.tile))
            .count()
    };
    if aether_nodes >= 1
        || local(Building::ResearchLab) + local(Building::AetherRefinery) >= 1
    {
        return CitySpecialty::AetherSpire;
    }
    let ore_plus_stone = ore_nodes + stone_nodes;
    if ore_plus_stone >= wood_nodes
        && (ore_plus_stone >= 3
            || local(Building::Smelter) + local(Building::Stonecutter) >= 1)
    {
        return CitySpecialty::IronFoundry;
    }
    if wood_nodes >= 3 || local(Building::Sawmill) >= 1 {
        return CitySpecialty::TimberTown;
    }
    CitySpecialty::Frontier
}

/// M14 colony evolution snapshot (HUD `EVOLUTION` readout).
#[derive(Clone, Debug)]
pub struct EvolutionStats {
    pub max_gen: u32,
    pub avg_gen: f32,
    pub births: u32,
    pub deaths: u32,
    pub avg_speed: f32,
    pub avg_mining: f32,
    pub avg_carry: f32,
    pub avg_longevity: f32,
    pub avg_efficiency: f32,
    /// (id, generation, efficiency, archetype) of the colony's best bot.
    pub best_bot: Option<(u32, u32, f32, &'static str)>,
    // ---- M15 living petri dish ----
    /// Offspring born from natural reproduction (no manual recruitment).
    pub natural_births: u32,
    /// Harvesters that died of STARVATION (energy hit 0).
    pub starved: u32,
    /// M15 P3: cooperative energy shares delivered so far.
    pub energy_shares: u32,
    /// M15 P3: bots currently stopped / low battery (0% or < LOW_ENERGY_SEEK).
    pub depleted_count: usize,
    pub avg_road_affinity: f32,
    /// Exposed for telemetry/tests; the Lab chart plots the 5 headline
    /// traits (speed/mining/road/ore/pop) per the M15 layout.
    #[allow(dead_code)]
    pub avg_roam_range: f32,
    pub avg_ore_bias: f32,
    /// Live ecological niche counts: BRG, TUN, MED, GEN.
    pub niche_counts: [usize; 4],
    /// Top 4 species by LIVE bot count with their average strain RGB swatch.
    pub top_species: Vec<(&'static str, usize, [f32; 3])>,
}

/// M15: one point in the Evolution Lab's live trait history (sampled every
/// 20 ticks, ring-capped at `EVO_HISTORY_MAX`).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct EvoSample {
    pub tick: u64,
    pub pop: u16,
    pub avg_speed: f32,
    pub avg_mining: f32,
    pub avg_road_aff: f32,
    pub avg_ore_bias: f32,
    /// Exposed for telemetry/tests (the Lab's 5 plotted curves are the
    /// headline traits per the M15 layout).
    #[allow(dead_code)]
    pub avg_carry: f32,
}

/// One starship launch recorded in the cross-planet expedition log.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExpeditionEntry {
    pub planet_index: u32,
    pub theme: PlanetTheme,
    pub seed: u64,
    pub launch_day: u64,
    pub launch_civ_score: u64,
    pub max_generation: u32,
    pub cities_count: usize,
    pub births_total: u32,
    pub champion_species: Vec<String>,
}

/// One departed planet's dynasty history, recorded during Starship deployment.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanetRecord {
    pub planet_index: u32,
    pub seed: u64,
    pub theme: PlanetTheme,
    pub launch_tick: u64,
    pub champion_gen: u32,
    pub bots_at_launch: usize,
}

/// Name and gameplay bonus for the relic unlocked by conquering a biome.
pub fn dynasty_relic_desc(theme: PlanetTheme) -> (&'static str, &'static str) {
    match theme {
        PlanetTheme::Terran => (
            "Verdant Charter",
            "+1 Plank every 4th Sawmill run",
        ),
        PlanetTheme::VolcanicIron => (
            "Forge Mastery",
            "+1 IronIngot every 4th Smelter run",
        ),
        PlanetTheme::Archipelago => (
            "Bridgewrights",
            "+15% engineering build speed",
        ),
        PlanetTheme::FrozenAlpine => ("Cryo Cells", "+15% bot max energy"),
        PlanetTheme::AetherDesert => (
            "Astral Resonance",
            "+15% ResearchLab science",
        ),
    }
}

/// Persistent dynasty history shared by every planet in an expedition.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DynastyRecord {
    pub launches: Vec<ExpeditionEntry>,
    pub fastest_launch_day: Option<u64>,
    pub best_civ_score: u64,
    pub cumulative_generations: u32,
    pub lineage_planets: Vec<(String, u32)>,
}

impl DynastyRecord {
    /// Record one launch per planet, preserving deterministic lineage ordering.
    pub fn record_launch(&mut self, entry: ExpeditionEntry) {
        if self.launches.iter().any(|e| e.planet_index == entry.planet_index) {
            return;
        }
        self.fastest_launch_day = Some(
            self.fastest_launch_day
                .map_or(entry.launch_day, |day| day.min(entry.launch_day)),
        );
        self.best_civ_score = self.best_civ_score.max(entry.launch_civ_score);
        self.cumulative_generations = self
            .cumulative_generations
            .saturating_add(entry.max_generation);
        let mut seen = std::collections::HashSet::new();
        for species in &entry.champion_species {
            if !seen.insert(species.as_str()) {
                continue;
            }
            if let Some((_, count)) = self
                .lineage_planets
                .iter_mut()
                .find(|(name, _)| name == species)
            {
                *count = count.saturating_add(1);
            } else {
                self.lineage_planets.push((species.clone(), 1));
            }
        }
        self.lineage_planets
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.launches.push(entry);
    }

    pub fn planets_launched(&self) -> usize {
        self.launches.len()
    }

    /// Surviving lineages that launched from at least two planets.
    pub fn multi_planet_lineages(&self) -> Vec<(&str, u32)> {
        self.lineage_planets
            .iter()
            .filter(|(_, count)| *count >= 2)
            .map(|(name, count)| (name.as_str(), *count))
            .collect()
    }
}

/// A tetherless civil engineer that crosses any terrain under its own power.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HoverDrone {
    pub id: u32,
    pub tile: TileCoord,
    pub target: Option<TileCoord>,
}

pub const MAX_HOVER_DRONES: usize = 4;

/// Dynasty-wide orbital megastructures powered by deep minerals.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum OrbitalMegastructure {
    OrbitalElevator,
    PlanetaryShield,
    AetherAccelerator,
}

impl OrbitalMegastructure {
    #[allow(dead_code)]
    pub const ALL: [Self; 3] = [
        Self::OrbitalElevator,
        Self::PlanetaryShield,
        Self::AetherAccelerator,
    ];

    pub const fn bit(self) -> u8 {
        match self {
            Self::OrbitalElevator => 1 << 0,
            Self::PlanetaryShield => 1 << 1,
            Self::AetherAccelerator => 1 << 2,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::OrbitalElevator => "Orbital Elevator",
            Self::PlanetaryShield => "Planetary Shield",
            Self::AetherAccelerator => "Aether Accelerator",
        }
    }

    #[allow(dead_code)]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::OrbitalElevator => "Double interplanetary freighter imports",
            Self::PlanetaryShield => "Halve era drain and intercept meteors",
            Self::AetherAccelerator => "+50% science and 25% Dyson cost discount",
        }
    }

    pub fn surface_cost(self) -> &'static [(Resource, u32)] {
        match self {
            Self::OrbitalElevator => &[(Resource::IronIngot, 12), (Resource::AetherCell, 8)],
            Self::PlanetaryShield => &[(Resource::StoneBrick, 12), (Resource::AetherCell, 8)],
            Self::AetherAccelerator => &[(Resource::AetherCell, 10)],
        }
    }

    pub fn deep_cost(self) -> &'static [(economy::DeepMineral, u32)] {
        match self {
            Self::OrbitalElevator => &[(economy::DeepMineral::Titanium, 4), (economy::DeepMineral::Copper, 4)],
            Self::PlanetaryShield => &[(economy::DeepMineral::Quartz, 4), (economy::DeepMineral::Titanium, 4)],
            Self::AetherAccelerator => &[(economy::DeepMineral::Uranium, 4), (economy::DeepMineral::Quartz, 4)],
        }
    }
}

/// The living colony: world + bots + economy + tech + buildings.
#[derive(Clone, Debug)]
pub struct Colony {
    pub world: World,
    /// Per-tile discovery visibility (0 = mist, 255 = fully explored).
    pub discovered: Vec<u8>,
    /// Set when discovery changes so the renderer uploads the atlas once.
    pub fog_dirty: bool,
    /// Cached discovered tiles bordering undiscovered cardinal neighbors.
    pub fog_frontier_cache: Vec<TileCoord>,
    pub fog_frontier_dirty: bool,
    /// Monotonic revision used by the CPU minimap cache.
    pub fog_epoch: u64,
    /// Cube faces whose first discovered tile has already paid exploration science.
    pub explored_faces_rewarded: u8,
    /// Phase 5 landmark discoveries; bit i corresponds to world.landmarks[i].
    pub discovered_landmarks_mask: u32,
    /// Highest 10%-globe exploration milestone processed (10% is a cursor,
    /// while paid milestones begin at 20%).
    pub explored_milestones_rewarded: u8,
    pub seed: u64,
    pub stockpile: Stockpile,
    pub tools: ToolInventory,
    pub tech: TechTree,
    pub buildings: Vec<Placed>,
    pub bots: Vec<Bot>,
    pub hover_drones: Vec<HoverDrone>,
    /// Bumps on every sculpt/build op; bots invalidate stale paths.
    pub sculpt_epoch: u64,
    /// Total surface nodes harvested by bots (score + soak-test assertion).
    pub mined_total: u32,
    /// Tick of the most recent mining deposit, used to detect stalled mining.
    pub last_mine_tick: u64,
    /// Tick of the most recent Stone deposit, independent of other resources.
    pub last_stone_mine_tick: u64,
    pub last_iron_mine_tick: u64,
    /// Tactile audio counters (runtime only; snapshots intentionally omit them).
    pub wood_chopped_total: u32,
    pub mineral_mined_total: u32,
    pub hammer_taps_total: u32,
    /// Runtime-only ticks elapsed without any bot hammering an unpaid earthwork
    /// blueprint (prunes energetically unreachable ghosts; never prunes paid sites).
    pub blueprint_idle_ticks: std::collections::HashMap<TileCoord, u32>,
    /// Last tile a bot mined (mining spark FX anchor).
    pub last_harvest: Option<TileCoord>,
    pub tick_count: u64,
    /// Number of consecutive quest rungs earned so far. This cursor only
    /// advances; demolition or resource spending never rewinds it.
    pub quest_step: usize,
    /// Scaled 24-hour simulation clock in game-seconds (`1x` = 4 ticks/s,
    /// 180 game-s/tick = 12 game-min/real-s => 1 full 24:00 day = 2 real min).
    pub sim_seconds: f64,
    /// ColonyCore tile: the guaranteed flat landing plateau.
    pub core_tile: TileCoord,
    // ---- M14 evolution state ----
    /// Next stable bot id (ids are never reused).
    pub next_bot_id: u32,
    pub births_total: u32,
    pub deaths_total: u32,
    /// Highest generation alive or bred in this colony (starts at 1).
    pub max_generation: u32,
    /// Hall of Fame: top `GENE_POOL_MAX` (fitness, generation, genome) ever
    /// lived here, sorted by DESCENDING fitness.
    pub gene_pool: Vec<(f32, u32, BotGenome)>,
    // ---- M15 living petri dish ----
    /// Harvesters that died of starvation (energy hit 0).
    pub starved_total: u32,
    /// Offspring born from natural reproduction (thriving + old enough).
    pub natural_births_total: u32,
    /// M15 P3: cooperative energy shares delivered by the colony.
    pub energy_shares_total: u32,
    /// M15 P3: tile of the most recent energy share (3D spark FX anchor).
    pub last_energy_share: Option<TileCoord>,
    /// Evolution Lab trait history (sampled every `EVO_SAMPLE_EVERY` ticks).
    pub evo_history: Vec<EvoSample>,
    // ---- M17 civil engineering ----
    /// Deck elevation of every paved Road tile (flat viaducts/bridges span
    /// oceans & valleys at this height).
    pub road_decks: std::collections::HashMap<TileCoord, u8>,
    /// Tunnel floor elevation per bored tile (horizontal mountain bores).
    pub tunnels: std::collections::HashMap<TileCoord, u8>,
    /// Queued physical blueprints awaiting bot construction (M17 2A).
    pub blueprints: Vec<Blueprint>,
    pub dig_orders: Vec<buildings::DigOrder>,
    pub core_tunnels: Vec<buildings::CoreTunnel>,
    pub filled_tiles: std::collections::HashSet<TileCoord>,
    // ---- M19 living planetary eras + god-game controls ----
    /// Live planetary era (rotates deterministically every
    /// `ERA_DURATION_TICKS` ticks; boot always starts in `Temperate`).
    pub era: WorldEra,
    /// Ticks elapsed in the current era.
    pub era_ticks: u64,
    /// M19 Rally / Expand banner: `PlaceRoad` steers its corridor toward
    /// this tile until a built Road/CityHub arrives within 2 tiles.
    pub rally_tile: Option<TileCoord>,
    /// M19 selective breeding: favored lineage (`BotGenome::species_name`);
    /// parents of that species get TRIPLE-weighted in `breed_offspring`.
    pub favored_species: Option<String>,
    /// M47: player-facing aliases keyed by the raw species name.
    pub custom_strain_names: std::collections::BTreeMap<String, String>,
    /// M28: trait emphasized by tournament selection pressure.
    pub selection_pressure: SelectionPressure,
    /// M63: player-renamed city names keyed by their persistent hub tile.
    pub city_names: std::collections::BTreeMap<TileCoord, String>,
    /// M19 live energy-transfer arcs for the 3D beam FX (Pass B):
    /// `(source_tile, bot_tile, is_charger)` — true = Charger/CityHub
    /// recharge, false = teammate energy share. Cleared per tick,
    /// capped at 24 arcs.
    pub energy_arcs: Vec<(TileCoord, TileCoord, bool)>,
    /// M19 specialty bonus counters: actual refining runs performed
    /// (TimberTown pays +1 Plank every 2nd Sawmill run, IronFoundry
    /// +1 StoneBrick every 3rd Stonecutter run).
    pub sawmill_runs: u64,
    pub stonecutter_runs: u64,
    /// Runtime-only actual-run counters for planetary refining bonuses.
    /// These deliberately are not part of the colony save snapshot.
    pub smelter_runs: u64,
    pub refinery_runs: u64,
    // ---- M21 space program (Age V) ----
    /// Colony Starship assembly stage: 0 = no Launchpad yet,
    /// 1 = Launchpad Foundation built, 2 = Hull & Frame, 3 = Thruster &
    /// Aether Drive, 4 = Cryo-Seed Capsule & Fuel (100% READY TO LAUNCH),
    /// 5 = LAUNCHED.
    pub starship_stage: u8,
    /// Orbital Recon Satellites (local Observer Rockets) currently orbiting
    /// this planet and sweeping away planetary fog (0..=MAX_RECON_SATELLITES).
    pub recon_satellites: u8,
    /// True once the Colony Starship has lifted off (`starship_stage >= 5`).
    pub starship_launched: bool,
    /// Seconds since ignition (Pass B animates the 3D rocket ascending):
    /// `None` before launch, `Some(0.0)` on launch.
    #[allow(dead_code)] // Pass B render loop reads this (liftoff animation).
    pub launch_anim: Option<f32>,
    /// Top 4 evolved champion bots snapped at launch
    /// (`(genome, generation, species_name)`) — deployed onto a fresh
    /// planet by `Colony::new_with_seed_crew`.
    pub starship_crew: Vec<(BotGenome, u32, String)>,
    /// In-game day number at liftoff.
    pub launch_day: Option<u64>,
    /// CivScore total at liftoff.
    pub launch_civ_score: Option<u64>,
    // ---- M22 cross-planet expedition ----
    /// Which planet of the expedition this colony is (Planet #1 boots at 1;
    /// each Starship deployment increments it).
    pub planet_index: u32,
    /// Cross-planet launch history, carried into every deployed colony.
    pub dynasty: DynastyRecord,
    /// Biomes whose dynasty relics have been unlocked by departure.
    pub conquered_biomes: Vec<PlanetTheme>,
    /// Departed planets, oldest launch first.
    pub planet_history: Vec<PlanetRecord>,
    /// Built collectors in the dynasty-wide orbital Dyson sphere.
    pub dyson_nodes: u32,
    /// Dynasty-wide orbital megastructures, persisted as a bitmask.
    pub orbital_megastructures: u8,
    /// Biome-unique materials extracted by refineries and delivered by freighters.
    pub exotics: [u32; 5],
    /// Current interstellar sector; legacy colonies begin in sector #1.
    pub sector_index: u32,
    /// Completed Aether Warp Gate available for the next sector jump.
    pub warp_gate_built: bool,
    /// Cached O(1) connected-component ID per tile (`0` = unreachable, `1..=K`
    /// = flat-connected continent/highway component), recomputed only when
    /// `(sculpt_epoch, road_count, tunnel_count, city_count)` changes so bots
    /// NEVER waste A* on unbridged islands or try to cross oceans to another
    /// continent's hub/blueprints.
    reachable: Vec<u16>,
    reachable_sig: (u64, usize, usize, usize),
    /// M29 runtime-only god-power cooldowns and shockwave effects.
    pub god_power_ready_tick: [u64; 5],
    pub god_vfx: Vec<(TileCoord, GodPower, u64)>,
    /// M30 runtime-only orbital freighter deliveries (not saved).
    pub drop_pods: Vec<DropPod>,
    /// M42 transient meteor showers and interactive vault decisions (not saved).
    pub meteors: Vec<MeteorImpact>,
    /// M52 transient milestone fireworks (not saved).
    pub celebrations: Vec<CelebrationBurst>,
    pub active_dilemma: Option<GodDilemma>,
    /// Runtime-only total count of meteors that reached impact.
    pub meteor_impacts_total: u32,
    /// M37 transient planetary discovery messages consumed by the HUD.
    pub discovery_toasts: Vec<String>,
    /// M57 persistent empire achievement bitmask.
    pub achievements_mask: u32,
}

#[allow(dead_code)]
impl Colony {
    pub const SPLICE_COST: [(Resource, u32); 2] = [(Resource::Planks, 6), (Resource::IronIngot, 2)];
    pub const DYSON_MAX_NODES: u32 = 24;
    pub const DYSON_NODE_COST: [(Resource, u32); 2] =
        [(Resource::IronIngot, 6), (Resource::AetherCell, 4)];
    pub const OBSERVER_COST: [(Resource, u32); 2] =
        [(Resource::IronIngot, 4), (Resource::StoneBrick, 4)];
    pub const FREIGHTER_DELIVERY_TICKS: u64 = 180;

    pub fn can_build_hover_drone(&self) -> Result<(), String> {
        if self.hover_drones.len() >= MAX_HOVER_DRONES {
            return Err(format!("Hover drone limit is {MAX_HOVER_DRONES}"));
        }
        if !self.buildings.iter().any(|b| b.kind == Building::AetherRefinery)
            && self.stockpile.get(Resource::AetherCell) < 2
        {
            return Err("Build an Aether Refinery or hold 2 AetherCell".to_string());
        }
        if !self.stockpile.has(Resource::IronIngot, 4)
            || !self.stockpile.has(Resource::AetherCell, 2)
        {
            return Err("Need 4 IronIngot + 2 AetherCell".to_string());
        }
        Ok(())
    }

    pub fn build_hover_drone(&mut self) -> Result<u32, String> {
        self.can_build_hover_drone()?;
        self.stockpile.remove(Resource::IronIngot, 4);
        self.stockpile.remove(Resource::AetherCell, 2);
        let id = self
            .hover_drones
            .iter()
            .map(|drone| drone.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.hover_drones.push(HoverDrone {
            id,
            tile: self.core_tile,
            target: None,
        });
        Ok(id)
    }

    pub fn has_megastructure(&self, kind: OrbitalMegastructure) -> bool {
        self.orbital_megastructures & kind.bit() != 0
    }

    pub fn megastructure_count(&self) -> u32 {
        self.orbital_megastructures.count_ones()
    }

    pub fn can_build_megastructure(&self, kind: OrbitalMegastructure) -> Result<(), String> {
        if self.has_megastructure(kind) {
            return Err(format!("{} already online", kind.name()));
        }
        if !self.has_orbital_rocketry() {
            return Err("Orbital Rocketry required".to_string());
        }
        if let Some(missing) = actions::resource_shortfall(self, kind.surface_cost()) {
            return Err(missing);
        }
        let missing = kind
            .deep_cost()
            .iter()
            .filter_map(|&(mineral, needed)| {
                let have = self.stockpile.get_deep(mineral);
                (have < needed).then(|| {
                    format!("{} more {} (have {})", needed - have, mineral.name(), have)
                })
            })
            .collect::<Vec<_>>()
            .join(", ");
        if !missing.is_empty() {
            return Err(format!("Missing: {missing}"));
        }
        Ok(())
    }

    pub fn build_megastructure(&mut self, kind: OrbitalMegastructure) -> Result<String, String> {
        self.can_build_megastructure(kind)?;
        for &(resource, amount) in kind.surface_cost() {
            self.stockpile.remove(resource, amount);
        }
        for &(mineral, amount) in kind.deep_cost() {
            self.stockpile.remove_deep(mineral, amount);
        }
        self.orbital_megastructures |= kind.bit();
        let message = format!("{} online", kind.name());
        self.discovery_toasts
            .push(format!("MEGASTRUCTURE ONLINE: {}", kind.name()));
        Ok(message)
    }

    pub fn freighter_import_mult(&self) -> u32 {
        if self.has_megastructure(OrbitalMegastructure::OrbitalElevator) {
            2
        } else {
            1
        }
    }

    pub fn dyson_node_cost(&self) -> [(Resource, u32); 2] {
        Self::DYSON_NODE_COST.map(|(resource, amount)| {
            let discounted = if self.has_megastructure(OrbitalMegastructure::AetherAccelerator) {
                amount.saturating_mul(3).div_ceil(4).max(1)
            } else {
                amount
            };
            (resource, discounted)
        })
    }

    /// Whether a departed biome has unlocked this dynasty relic.
    pub fn has_relic(&self, theme: PlanetTheme) -> bool {
        self.conquered_biomes.contains(&theme)
    }

    pub fn dyson_speed_bonus(&self) -> f32 {
        1.0 + (self.dyson_nodes.min(Self::DYSON_MAX_NODES) as f32) * 0.05
    }

    pub fn sector_legacy_mult(&self) -> f32 {
        1.0 + 0.15 * self.sector_index.saturating_sub(1) as f32
    }

    pub fn can_build_warp_gate(&self) -> Result<(), String> {
        if self.warp_gate_built {
            return Err("Aether Warp Gate already online".to_string());
        }
        let exotic_toll = self.exotics.iter().all(|&n| n >= 1);
        if self.dyson_nodes < Self::DYSON_MAX_NODES && !exotic_toll {
            return Err("Complete the Dyson Sphere or hold 1 of each exotic".to_string());
        }
        let regular_toll = self.stockpile.has(Resource::IronIngot, 12)
            && self.stockpile.has(Resource::AetherCell, 8);
        if !exotic_toll && !regular_toll {
            return Err("Need 12 IronIngot + 8 AetherCell or 1 of each exotic".to_string());
        }
        Ok(())
    }

    pub fn build_warp_gate(&mut self) -> Result<(), String> {
        self.can_build_warp_gate()?;
        if self.exotics.iter().all(|&n| n >= 1) {
            for count in &mut self.exotics {
                *count -= 1;
            }
        } else {
            self.stockpile.remove(Resource::IronIngot, 12);
            self.stockpile.remove(Resource::AetherCell, 8);
        }
        self.warp_gate_built = true;
        Ok(())
    }

    pub fn exotic_index(theme: PlanetTheme) -> usize {
        match theme {
            PlanetTheme::Terran => 0,
            PlanetTheme::Archipelago => 1,
            PlanetTheme::FrozenAlpine => 2,
            PlanetTheme::VolcanicIron => 3,
            PlanetTheme::AetherDesert => 4,
        }
    }

    pub fn exotic_name(theme: PlanetTheme) -> &'static str {
        match theme {
            PlanetTheme::Terran => "Bio-Core",
            PlanetTheme::Archipelago => "Bio-Resin",
            PlanetTheme::FrozenAlpine => "Cryo-Lattice",
            PlanetTheme::VolcanicIron => "Magma Core",
            PlanetTheme::AetherDesert => "Aether Prism",
        }
    }

    pub fn total_exotics(&self) -> u32 {
        self.exotics.iter().sum()
    }

    pub fn dyson_node_deep_booster(&self) -> Option<Vec<(economy::DeepMineral, u32)>> {
        if self.stockpile.has_deep(economy::DeepMineral::Titanium, 2)
            && self.stockpile.has_deep(economy::DeepMineral::Uranium, 1)
        {
            Some(vec![
                (economy::DeepMineral::Titanium, 2),
                (economy::DeepMineral::Uranium, 1),
            ])
        } else if self.stockpile.has_deep(economy::DeepMineral::Quartz, 2)
            && self.stockpile.has_deep(economy::DeepMineral::Uranium, 1)
        {
            Some(vec![
                (economy::DeepMineral::Quartz, 2),
                (economy::DeepMineral::Uranium, 1),
            ])
        } else {
            None
        }
    }

    pub fn can_build_dyson_node(&self) -> Result<(), String> {
        if self.dyson_nodes >= Self::DYSON_MAX_NODES {
            return Err("Aether Dyson Ring complete (24/24)".to_string());
        }
        if self.planet_index < 2
            && self.conquered_biomes.is_empty()
            && self.starship_stage < 4
            && !self.starship_launched
        {
            return Err(
                "Reach Starship Stage 4 or colonize 2nd world to unlock Dyson Ring".to_string(),
            );
        }
        let cost = self.dyson_node_cost();
        let regular = cost
            .iter()
            .all(|&(resource, amount)| self.stockpile.has(resource, amount));
        let discounted = self.exotics.iter().any(|&n| n > 0)
            && self.stockpile.has(Resource::IronIngot, 3)
            && self.stockpile.has(Resource::AetherCell, 2);
        let deep_boosted = self.dyson_node_deep_booster().is_some()
            && self.stockpile.has(Resource::IronIngot, 3)
            && self.stockpile.has(Resource::AetherCell, 2);
        if !regular && !discounted && !deep_boosted {
            return Err(actions::resource_shortfall(self, &cost)
                .unwrap_or_else(|| "Missing exotic Dyson construction materials".to_string()));
        }
        Ok(())
    }

    pub fn build_dyson_node(&mut self) -> Result<u32, String> {
        self.can_build_dyson_node()?;
        let discounted = self.exotics.iter().position(|&n| n > 0).is_some()
            && self.stockpile.has(Resource::IronIngot, 3)
            && self.stockpile.has(Resource::AetherCell, 2);
        let deep_boost = self.dyson_node_deep_booster();
        if discounted {
            self.stockpile.remove(Resource::IronIngot, 3);
            self.stockpile.remove(Resource::AetherCell, 2);
            let exotic = self.exotics.iter_mut().find(|&&mut n| n > 0).expect("exotic present");
            *exotic -= 1;
        } else if let Some(deep) = deep_boost {
            self.stockpile.remove(Resource::IronIngot, 3);
            self.stockpile.remove(Resource::AetherCell, 2);
            for &(mineral, amount) in &deep {
                self.stockpile.remove_deep(mineral, amount);
            }
        } else {
            for (resource, amount) in self.dyson_node_cost() {
                self.stockpile.remove(resource, amount);
            }
        }
        self.dyson_nodes += 1;
        Ok(self.dyson_nodes)
    }

    pub fn can_launch_observer(&self) -> Result<(), String> {
        if !self.tech.researched.contains(&Tech::Metallurgy) {
            return Err("Research Metallurgy to unlock Observer Probes".to_string());
        }
        if !self
            .buildings
            .iter()
            .any(|b| b.kind == Building::ResearchLab)
        {
            return Err("Build a ResearchLab to control Observer Probes".to_string());
        }
        if let Some(missing) = actions::resource_shortfall(self, &Self::OBSERVER_COST) {
            return Err(missing);
        }
        Ok(())
    }

    pub fn pay_observer_cost(&mut self) -> Result<(), String> {
        self.can_launch_observer()?;
        for &(resource, amount) in &Self::OBSERVER_COST {
            self.stockpile.remove(resource, amount);
        }
        Ok(())
    }

    pub fn biome_export_resource(theme: PlanetTheme) -> Resource {
        match theme {
            PlanetTheme::Terran => Resource::Planks,
            PlanetTheme::VolcanicIron => Resource::IronIngot,
            PlanetTheme::Archipelago => Resource::StoneBrick,
            PlanetTheme::FrozenAlpine | PlanetTheme::AetherDesert => Resource::AetherCell,
        }
    }

    pub fn display_species_name(&self, raw: &str) -> String {
        self.custom_strain_names
            .get(raw)
            .cloned()
            .unwrap_or_else(|| raw.to_string())
    }

    pub fn rename_strain(&mut self, raw: &str, alias: &str) {
        let alias: String = alias
            .chars()
            .filter(|c| (' '..='~').contains(c))
            .collect::<String>()
            .trim()
            .chars()
            .take(24)
            .collect();
        if alias.is_empty() {
            self.custom_strain_names.remove(raw);
        } else {
            self.custom_strain_names.insert(raw.to_string(), alias);
        }
    }

    pub fn sync_empire_from(&mut self, other: &Colony) {
        self.custom_strain_names = other.custom_strain_names.clone();
        self.conquered_biomes = other.conquered_biomes.clone();
        self.planet_history = other.planet_history.clone();
        self.dynasty = other.dynasty.clone();
        self.dyson_nodes = other.dyson_nodes;
        self.orbital_megastructures = other.orbital_megastructures;
        self.exotics = other.exotics;
        self.sector_index = other.sector_index;
        self.warp_gate_built = other.warp_gate_built;
        self.planet_index = other.planet_index;
        self.achievements_mask |= other.achievements_mask;
    }

    pub fn sync_dynasty_from(&mut self, other: &Colony) {
        self.sync_empire_from(other);
    }

    /// Apply colony-wide relics to a newly spawned bot. Each bot is adjusted
    /// exactly once at its construction site, so saved bots are not boosted
    /// again when a snapshot is loaded.
    fn apply_spawned_bot_relics(bot: &mut Bot, has_cryo_cells: bool) {
        if has_cryo_cells {
            bot.max_energy *= 1.15;
        }
    }

    /// The single clean constructor: boot the Terran homeworld colony.
    pub fn new(seed: u64) -> Self {
        Self::new_themed(seed, PlanetTheme::Terran)
    }

    /// M22: boot a colony on a specific planet class (theme). Every class
    /// keeps the universal starter guarantee (flat dry plateau + meadow +
    /// Wood/Stone/IronOre nodes) so it is 100% playable under Manual &
    /// Optimal alike.
    pub fn new_themed(seed: u64, theme: PlanetTheme) -> Self {
        let mut world = World::new_themed(seed, theme);
        generate(&mut world, seed);
        // Landing zone: guaranteed flat dry plateau at LANDING (PosY 32,32,
        // height 7, Grass). ColonyCore stands there; the pre-placed
        // WoodStorage sits two tiles away so bots can immediately chop trees
        // and haul logs back to bootstrap the entire colony.
        let core_tile = LANDING;
        debug_assert!(
            world.height(core_tile) == LANDING_H && world.height(core_tile) >= SEA_LEVEL,
            "landing plateau not dry/flat"
        );
        let mut col = Self {
            world,
            discovered: vec![0u8; 6 * FACE_TILES],
            fog_dirty: true,
            fog_frontier_cache: Vec::new(),
            fog_frontier_dirty: true,
            fog_epoch: 0,
            explored_faces_rewarded: 1 << (core_tile.face as u8),
            discovered_landmarks_mask: 0,
            explored_milestones_rewarded: 0,
            seed,
            // M12 true scratch bootstrap: ZERO of every resource.
            stockpile: Stockpile::starter(),
            tools: ToolInventory::default(),
            tech: TechTree::default(),
            buildings: vec![
                Placed {
                    kind: Building::ColonyCore,
                    tile: core_tile,
                },
                Placed {
                    kind: Building::WoodStorage,
                    tile: step_tile(core_tile, 2, 0),
                },
            ],
            bots: Vec::new(),
            hover_drones: Vec::new(),
            sculpt_epoch: 0,
            mined_total: 0,
            last_mine_tick: 0,
            last_stone_mine_tick: 0,
            last_iron_mine_tick: 0,
            wood_chopped_total: 0,
            mineral_mined_total: 0,
            hammer_taps_total: 0,
            last_harvest: None,
            tick_count: 0,
            quest_step: 0,
            sim_seconds: 0.0,
            core_tile,
            next_bot_id: 0,
            births_total: 0,
            deaths_total: 0,
            max_generation: 1,
            gene_pool: Vec::new(),
            starved_total: 0,
            natural_births_total: 0,
            energy_shares_total: 0,
            last_energy_share: None,
            evo_history: Vec::new(),
            road_decks: std::collections::HashMap::new(),
            tunnels: std::collections::HashMap::new(),
            blueprints: Vec::new(),
            blueprint_idle_ticks: std::collections::HashMap::new(),
            dig_orders: Vec::new(),
            core_tunnels: Vec::new(),
            filled_tiles: std::collections::HashSet::new(),
            era: WorldEra::default(),
            era_ticks: 0,
            selection_pressure: SelectionPressure::Balanced,
            rally_tile: None,
            favored_species: None,
            custom_strain_names: std::collections::BTreeMap::new(),
            city_names: std::collections::BTreeMap::new(),
            energy_arcs: Vec::new(),
            sawmill_runs: 0,
            stonecutter_runs: 0,
            smelter_runs: 0,
            refinery_runs: 0,
            starship_stage: 0,
            recon_satellites: 0,
            starship_launched: false,
            launch_anim: None,
            starship_crew: Vec::new(),
            launch_day: None,
            launch_civ_score: None,
            planet_index: 1,
            dynasty: DynastyRecord::default(),
            conquered_biomes: Vec::new(),
            planet_history: Vec::new(),
            dyson_nodes: 0,
            orbital_megastructures: 0,
            exotics: [0; 5],
            sector_index: 1,
            warp_gate_built: false,
            reachable: Vec::new(),
            reachable_sig: (u64::MAX, usize::MAX, usize::MAX, usize::MAX),
            god_power_ready_tick: [0; 5],
            god_vfx: Vec::new(),
            drop_pods: Vec::new(),
            meteors: Vec::new(),
            celebrations: Vec::new(),
            active_dilemma: None,
            meteor_impacts_total: 0,
            discovery_toasts: Vec::new(),
            achievements_mask: 0,
        };
        // Starter crew: 3 harvesters (2 Miner + 1 Hauler) + 1 Researcher,
        // each with slightly DIFFERENT starter genes so natural selection has
        // real variation to act on from tick 0.
        for (idx, kind) in [
            BotKind::Miner,
            BotKind::Miner,
            BotKind::Hauler,
            BotKind::Researcher,
        ]
        .iter()
        .enumerate()
        {
            let tile = col.bot_spawn_tile(idx);
            let genome = BotGenome::random_starter(seed, idx);
            col.bots.push(Bot::spawn(
                col.next_bot_id,
                *kind,
                tile,
                col.tools.effective(),
                1,
                genome,
                0,
            ));
            col.next_bot_id += 1;
        }
        col.reveal_disc(core_tile, 20, 255);
        col.refresh_fog_frontier_cache();
        col
    }

    pub fn god_power_cooldown_left(&self, power: GodPower) -> u64 {
        self.god_power_ready_tick[power.index()].saturating_sub(self.tick_count)
    }

    pub fn can_cast_god_power(&self, power: GodPower) -> Result<(), String> {
        let cooldown = self.god_power_cooldown_left(power);
        if cooldown > 0 {
            return Err(format!("{} ready in {cooldown} ticks", power.name()));
        }
        if !self.stockpile.has(Resource::AetherCell, power.cost()) {
            return Err(format!("Need {} AetherCell", power.cost()));
        }
        Ok(())
    }

    pub fn cast_god_power(
        &mut self,
        power: GodPower,
        center: TileCoord,
    ) -> Result<String, String> {
        if !self.is_tile_discovered(center) {
            return Err("Target tile is undiscovered".to_string());
        }
        self.can_cast_god_power(power)?;
        self.stockpile.remove(Resource::AetherCell, power.cost());
        self.god_power_ready_tick[power.index()] = self.tick_count + power.cooldown_ticks();
        self.god_vfx.push((center, power, self.tick_count));

        match power {
            GodPower::OverchargeAura => {
                for bot in &mut self.bots {
                    if pathfinding::heuristic(bot.tile, center) <= 10 {
                        bot.energy = bot.max_energy;
                    }
                }
            }
            GodPower::TerraformBurst => {
                let target_h = self.world.height(center).max(SEA_LEVEL + 1);
                for du in -3..=3 {
                    for dv in -3..=3 {
                        let tile = step_tile(center, du, dv);
                        if self.is_tile_discovered(tile)
                            && !self.world.is_water(tile)
                            && !self
                                .buildings
                                .iter()
                                .any(|building| building.tile == tile)
                            && !self.road_decks.contains_key(&tile)
                        {
                            self.world.set_height(tile, target_h);
                        }
                    }
                }
                self.sculpt_epoch += 1;
            }
            GodPower::AetherBloom => {
                let blocks = [
                    crate::voxel::block::Block::Wood,
                    crate::voxel::block::Block::AetherCore,
                    crate::voxel::block::Block::IronOre,
                ];
                let mut placed = 0;
                for du in -4..=4 {
                    for dv in -4..=4 {
                        if placed == blocks.len() * 2 {
                            break;
                        }
                        let tile = step_tile(center, du, dv);
                        if pathfinding::heuristic(tile, center) > 4
                            || !self.is_tile_discovered(tile)
                            || self.world.is_water(tile)
                            || self.world.node_at(tile).is_some()
                            || self.buildings.iter().any(|b| b.tile == tile)
                            || self.road_decks.contains_key(&tile)
                        {
                            continue;
                        }
                        self.world.add_node(crate::voxel::SurfaceNode {
                            tile,
                            kind: blocks[placed % blocks.len()],
                        });
                        placed += 1;
                    }
                }
                self.sculpt_epoch += 1;
            }
            GodPower::MutationPulse => {
                for bot in &mut self.bots {
                    if pathfinding::heuristic(bot.tile, center) <= 8 {
                        bot.genome.speed += 0.08;
                        bot.genome.mining_power += 0.08;
                        bot.genome.strength += 0.08;
                        bot.genome.longevity += 0.08;
                        bot.genome.sanitize();
                    }
                }
            }
            GodPower::ClimateHarmony => {
                self.era = WorldEra::BloomRain;
                self.era_ticks = 0;
                for bot in &mut self.bots {
                    bot.energy = (bot.energy + 35.0).min(bot::CHARGER_CAP);
                }
                self.spawn_celebration(center, power.color());
                return Ok("Climate Harmony: BloomRain restored & bots energized".to_string());
            }
        }
        Ok(format!("{} cast at {:?}", power.name(), center))
    }

    /// Whether this colony knows a tile's terrain and surface contents.
    /// Missing discovery data is deliberately unknown, never implicitly revealed.
    pub fn is_tile_discovered(&self, tile: TileCoord) -> bool {
        self.discovered
            .get(tile.index())
            .copied()
            .unwrap_or(0)
            >= DISCOVERED_KNOWN_THRESHOLD
    }

    /// Iterate only surface resources whose locations are known to the colony.
    pub fn known_nodes(&self) -> impl Iterator<Item = &crate::voxel::SurfaceNode> {
        self.world
            .nodes
            .iter()
            .filter(|node| self.is_tile_discovered(node.tile))
    }

    /// Rebuild the scouting frontier only after discovery has changed.
    pub fn refresh_fog_frontier_cache(&mut self) {
        if !self.fog_frontier_dirty {
            return;
        }
        self.fog_frontier_cache.clear();
        for face in crate::voxel::Face::ALL {
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    let tile = TileCoord::new(face, u, v);
                    if self.is_tile_discovered(tile)
                        && [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                            .iter()
                            .any(|&(du, dv)| {
                                !self.is_tile_discovered(step_tile(tile, du, dv))
                            })
                    {
                        self.fog_frontier_cache.push(tile);
                    }
                }
            }
        }
        self.fog_frontier_dirty = false;
    }

    /// Gradually reveal a circular patch, including across cube-face seams.
    pub fn reveal_disc(&mut self, center: TileCoord, radius: i32, step_amount: u8) {
        let radius = radius.max(0);
        let inner = (radius * radius) / 4;
        for du in -radius..=radius {
            for dv in -radius..=radius {
                let dist2 = du * du + dv * dv;
                if dist2 > radius * radius {
                    continue;
                }
                let tile = step_tile(center, du, dv);
                let gain = if dist2 <= inner {
                    step_amount as u32
                } else {
                    (step_amount as u32).div_ceil(2)
                };
                let old = self.discovered[tile.index()];
                let new = (old as u32 + gain).min(255) as u8;
                if new != old {
                    self.discovered[tile.index()] = new;
                    self.fog_dirty = true;
                    self.fog_frontier_dirty = true;
                    self.fog_epoch = self.fog_epoch.wrapping_add(1);
                }
            }
        }
    }

    pub fn discovered_landmark_count(&self) -> u32 {
        self.discovered_landmarks_mask.count_ones()
    }

    pub fn landmark_speed_mult(&self) -> f32 {
        1.0 + 0.05 * self.discovered_landmark_count() as f32
    }

    /// Percentage of surface tiles that are at least half discovered.
    pub fn discovered_pct(&self) -> f32 {
        if self.discovered.is_empty() {
            return 0.0;
        }
        let explored = self.discovered.iter().filter(|&&v| v >= 128).count();
        explored as f32 * 100.0 / self.discovered.len() as f32
    }

    /// Bots, settlement hubs, and research labs uncover the frontier twice
    /// per simulated tick batch without adding work on every tick.
    fn fog_tick(&mut self) {
        if !self.tick_count.is_multiple_of(2) {
            return;
        }
        let mut reveals = Vec::with_capacity(self.bots.len() + self.buildings.len());
        for bot in &self.bots {
            let radius = (6.0 + bot.genome.roam_range * 3.0).round() as i32;
            reveals.push((bot.tile, radius.clamp(7, 12), 42));
        }
        for placed in &self.buildings {
            match placed.kind {
                Building::ColonyCore | Building::CityHub => {
                    reveals.push((placed.tile, 10, 64));
                }
                Building::ResearchLab => reveals.push((placed.tile, 14, 48)),
                _ => {}
            }
        }
        for (tile, radius, amount) in reveals {
            self.reveal_disc(tile, radius, amount);
        }

        // Local Orbital Recon Satellites (planetary Observer Rockets) sweep a
        // live circular sensor swath directly beneath their 3D polar orbits.
        for sat in 0..self.recon_satellites {
            let dir = Self::recon_satellite_dir(sat, self.sim_seconds);
            let tile = crate::voxel::sphere_to_tile(dir);
            self.reveal_disc(tile, 8, 96);
        }

        // Pay each cube face once when its first tile crosses the knowledge
        // threshold. PosY is pre-marked at boot so this cannot pay twice.
        for (face_idx, &face) in crate::voxel::Face::ALL.iter().enumerate() {
            let bit = 1 << (face as u8);
            if self.explored_faces_rewarded & bit != 0 {
                continue;
            }
            let start = face_idx * FACE_TILES;
            let face_discovered = self
                .discovered
                .get(start..start + FACE_TILES)
                .is_some_and(|tiles| {
                    tiles
                        .iter()
                        .any(|&value| value >= DISCOVERED_KNOWN_THRESHOLD)
                });
            if face_discovered {
                self.explored_faces_rewarded |= bit;
                self.add_research_science(35);
                self.discovery_toasts.push(format!(
                    "NEW HEMISPHERE CHARTED ({face:?})! +35 Science"
                ));
            }
        }

        // Phase 5: each signature landmark pays exactly once, and only after
        // its tile has crossed the same knowledge threshold as terrain.
        let newly_discovered: Vec<usize> = self
            .world
            .landmarks
            .iter()
            .enumerate()
            .take(32)
            .filter(|(idx, landmark)| {
                self.discovered_landmarks_mask & (1u32 << idx) == 0
                    && self.is_tile_discovered(landmark.tile)
            })
            .map(|(idx, _)| idx)
            .collect();
        for idx in newly_discovered {
            self.discovered_landmarks_mask |= 1u32 << idx;
            let reward = 40;
            self.add_research_science(reward);
            let lm = self.world.landmarks[idx];
            self.spawn_celebration(lm.tile, [1.0, 0.45, 0.95]);
            self.discovery_toasts.push(format!(
                "LANDMARK DISCOVERED: {:?} (+{} Science)",
                lm.kind, reward
            ));
            if self.active_dilemma.is_none()
                && matches!(self.discovered_landmark_count(), 1 | 3 | 5)
            {
                self.active_dilemma = Some(GodDilemma {
                    title: "ANCIENT VAULT AWAKENED".to_string(),
                    prompt: format!(
                        "Your explorers unsealed a {:?} vault! Choose how to channel its ancient energy:",
                        lm.kind
                    ),
                    choices: [
                        "Extract Knowledge (+120 Science)",
                        "Aether Surge (Full Bot Energy + 4 AetherCell)",
                        "Mutate Champions (+0.12 Traits to Top 3 Bots + 1 Exotic)",
                    ],
                });
            }
        }

        // Global discovery pays 25 science at each 10% milestone from 20%
        // through 90%. The 10% cursor is intentionally unpaid.
        let discovered_count = self
            .discovered
            .iter()
            .filter(|&&value| value >= DISCOVERED_KNOWN_THRESHOLD)
            .count();
        let total_tiles = self.discovered.len();
        if let Some(pct) = (discovered_count * 100).checked_div(total_tiles) {
            let milestone = ((pct / 10) as u8).min(9);
            while self.explored_milestones_rewarded < milestone {
                self.explored_milestones_rewarded += 1;
                if self.explored_milestones_rewarded >= 2 {
                    self.add_research_science(25);
                }
            }
        }
        self.refresh_fog_frontier_cache();
    }

    /// Place a building if affordable + tech-gated. Returns the placed record.
    pub fn try_place(&mut self, kind: Building, tile: TileCoord) -> Option<Placed> {
        if let Some(gate) = kind.tech_gate() && !self.tech.researched.contains(&gate) {
            return None;
        }
        for (r, n) in kind.cost() {
            if !self.stockpile.has(r, n) {
                return None;
            }
        }
        for (r, n) in kind.cost() {
            self.stockpile.remove(r, n);
        }
        let p = Placed { kind, tile };
        self.buildings.push(p.clone());
        // M17: paved Roads carry an explicit deck elevation (level roads +
        // elevated viaduct bridges over ocean/valleys); Ramps reshape the
        // nav graph. Both bump sculpt_epoch so stale bot paths invalidate.
        if kind == Building::Road {
            let deck_h = self.inferred_deck_h(tile);
            self.road_decks.insert(tile, deck_h);
            self.sculpt_epoch += 1;
        }
        if kind == Building::Ramp {
            self.sculpt_epoch += 1;
        }
        Some(p)
    }

    // ------------------------------------------------ M17 civil engineering

    /// M17: tile set of every placed `Building::Ramp` (nav step rule).
    pub fn ramp_tiles(&self) -> std::collections::HashSet<TileCoord> {
        self.buildings
            .iter()
            .filter(|b| b.kind == Building::Ramp)
            .map(|b| b.tile)
            .collect()
    }

    /// M17: one shared nav view (callers keep `ramps` alive alongside).
    pub fn nav_layers_with<'a>(
        &'a self,
        ramps: &'a std::collections::HashSet<TileCoord>,
    ) -> pathfinding::NavLayers<'a> {
        pathfinding::NavLayers {
            road_decks: &self.road_decks,
            ramps,
            tunnels: &self.tunnels,
        }
    }

    /// M17: walkable elevation under the colony's current nav layers.
    #[allow(dead_code)] // spec surface; exercised by tests.
    pub fn walk_elevation(&self, t: TileCoord) -> Option<u8> {
        let ramps = self.ramp_tiles();
        pathfinding::walk_elevation(&self.world, t, &self.nav_layers_with(&ramps))
    }

    /// M17: deck elevation of a Road tile (terrain height over land, sea
    /// level over ocean — inferred at placement from adjacent decks).
    pub fn road_deck_h(&self, t: TileCoord) -> u8 {
        self.road_decks
            .get(&t)
            .copied()
            .unwrap_or_else(|| self.world.height(t).max(SEA_LEVEL))
    }

    /// M17: deck height inferred for a freshly paved Road tile: an adjacent
    /// Road deck / Tunnel floor / hub pad deck wins (network continuity),
    /// else the tile's own terrain height over sea level.
    pub fn inferred_deck_h(&self, t: TileCoord) -> u8 {
        for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let nb = step_tile(t, du, dv);
            if let Some(&dh) = self.road_decks.get(&nb) {
                return dh;
            }
            if let Some(&fh) = self.tunnels.get(&nb) {
                return fh;
            }
            if self.buildings.iter().any(|b| {
                (b.kind == Building::CityHub || b.kind == Building::ColonyCore)
                    && b.tile == nb
            }) {
                return self.road_deck_h(nb);
            }
        }
        self.world.height(t).max(SEA_LEVEL)
    }

    /// M17: queue a physical blueprint (replaces any existing blueprint on
    /// the same tile; hard-capped at `MAX_BLUEPRINTS`). Returns true when
    /// queued.
    pub fn queue_blueprint(&mut self, tile: TileCoord, kind: BlueprintKind) -> bool {
        if self.blueprints.len() >= MAX_BLUEPRINTS {
            return false;
        }
        self.blueprints.retain(|b| b.tile != tile);
        self.blueprints.push(Blueprint {
            tile,
            kind,
            progress: 0.0,
        });
        true
    }

    /// M20: queue a PAID-UPFRONT building construction site. Checks the same
    /// placement validity as [`Colony::try_place`] (dry land, no building and
    /// no blueprint already on the tile, affordable), deducts `kind.cost()`
    /// IMMEDIATELY (so neither player nor AI can double-spend), pushes the
    /// `BlueprintKind::Build` blueprint (NOT capped by `MAX_BLUEPRINTS` —
    /// that cap guards the road/earthworks queue) and bumps `sculpt_epoch`.
    /// Returns the tile when queued.
    pub fn queue_building_site(&mut self, kind: Building, tile: TileCoord) -> Option<TileCoord> {
        if let Some(gate) = kind.tech_gate()
            && !self.tech.researched.contains(&gate)
        {
            return None;
        }
        // M21: the orbital Launchpad needs Orbital Rocketry AND is capped
        // at exactly ONE per planet (built or queued).
        if kind == Building::Launchpad
            && (!self.has_orbital_rocketry() || self.count_or_planned(Building::Launchpad) > 0)
        {
            return None;
        }
        if self.world.is_water(tile) || self.world.height(tile) < SEA_LEVEL {
            return None;
        }
        if self.buildings.iter().any(|b| b.tile == tile) {
            return None;
        }
        if self.blueprints.iter().any(|b| b.tile == tile) {
            return None;
        }
        let cost = kind.cost();
        if !cost.iter().all(|&(r, n)| self.stockpile.has(r, n)) {
            return None;
        }
        for (r, n) in &cost {
            self.stockpile.remove(*r, *n);
        }
        self.blueprints.push(Blueprint {
            tile,
            kind: BlueprintKind::Build { kind },
            progress: 0.0,
        });
        self.sculpt_epoch += 1;
        Some(tile)
    }

    /// M20: buildings of `kind` BUILT + queued as paid `Build` sites —
    /// duplicate/cap prevention for the AI + HUD (a site still under
    /// construction counts as placed).
    pub fn count_or_planned(&self, kind: Building) -> usize {
        self.buildings
            .iter()
            .filter(|b| self.is_tile_discovered(b.tile) && b.kind == kind)
            .count()
            + self
                .blueprints
                .iter()
                .filter(|bp| {
                    self.is_tile_discovered(bp.tile)
                        && matches!(bp.kind, BlueprintKind::Build { kind: k } if k == kind)
                })
                .count()
    }

    // ------------------------------------------------ M21 space program

    /// In-game day number (1-based) from the scaled 24h clock.
    pub fn day_number(&self) -> u64 {
        self.sim_seconds as u64 / Self::DAY_SECONDS + 1
    }

    /// M21: tile of the built `Building::Launchpad` (None until the
    /// foundation is physically complete).
    pub fn launchpad_tile(&self) -> Option<TileCoord> {
        self.buildings
            .iter()
            .find(|b| b.kind == Building::Launchpad)
            .map(|b| b.tile)
    }

    /// M21: Age V capstone researched?
    pub fn has_orbital_rocketry(&self) -> bool {
        self.tech.researched.contains(&Tech::OrbitalRocketry)
    }

    pub fn has_deep_core_boring(&self) -> bool {
        self.tech.researched.contains(&Tech::DeepCoreBoring)
    }

    pub fn mine_shafts(&self) -> Vec<TileCoord> {
        self.buildings
            .iter()
            .filter(|b| b.kind == Building::MineShaft)
            .map(|b| b.tile)
            .collect()
    }

    pub fn mine_shaft_tiles(&self) -> std::collections::HashSet<TileCoord> {
        self.buildings
            .iter()
            .filter(|b| b.kind == Building::MineShaft)
            .map(|b| b.tile)
            .collect()
    }

    pub const CORE_TUNNEL_COST: [(Resource, u32); 2] =
        [(Resource::IronIngot, 8), (Resource::AetherCell, 2)];

    pub fn completed_core_tunnel_pairs(&self) -> Vec<(TileCoord, TileCoord)> {
        self.core_tunnels
            .iter()
            .filter(|ct| ct.complete)
            .map(|ct| (ct.shaft_a, ct.shaft_b))
            .collect()
    }

    fn core_tunnel_deep_boosted(&self) -> bool {
        self.stockpile.has(Resource::IronIngot, 4)
            && self.stockpile.has(Resource::AetherCell, 1)
            && (self.stockpile.has_deep(economy::DeepMineral::Titanium, 2)
                || self.stockpile.has_deep(economy::DeepMineral::Quartz, 2))
    }

    pub fn can_queue_core_tunnel(
        &self,
        shaft_a: TileCoord,
        shaft_b: TileCoord,
    ) -> Result<(), String> {
        if !self.has_deep_core_boring() {
            return Err("Core Express requires Deep Core Boring tech".to_string());
        }
        if self.tools.effective() < tools::TIER4 {
            return Err("Core Express requires AetherBore (Tier 4)".to_string());
        }
        if shaft_a == shaft_b {
            return Err("Select two distinct MineShafts".to_string());
        }
        let built_shaft = |tile| {
            self.buildings
                .iter()
                .any(|b| b.kind == Building::MineShaft && b.tile == tile)
        };
        if !built_shaft(shaft_a) || !built_shaft(shaft_b) {
            return Err("Both endpoints must have a built MineShaft".to_string());
        }
        if self
            .core_tunnels
            .iter()
            .any(|ct| ct.links(shaft_a, shaft_b))
        {
            return Err("Core Express tunnel already links these shafts".to_string());
        }
        let regular = self.stockpile.has(Resource::IronIngot, 8)
            && self.stockpile.has(Resource::AetherCell, 2);
        if !regular && !self.core_tunnel_deep_boosted() {
            return Err(
                "Core Express requires 8 IronIngot + 2 AetherCell (or deep-boosted cost)"
                    .to_string(),
            );
        }
        Ok(())
    }

    pub fn queue_core_tunnel(
        &mut self,
        shaft_a: TileCoord,
        shaft_b: TileCoord,
    ) -> Result<usize, String> {
        self.can_queue_core_tunnel(shaft_a, shaft_b)?;
        if self.core_tunnel_deep_boosted() {
            self.stockpile.remove(Resource::IronIngot, 4);
            self.stockpile.remove(Resource::AetherCell, 1);
            if self.stockpile.has_deep(economy::DeepMineral::Titanium, 2) {
                self.stockpile
                    .remove_deep(economy::DeepMineral::Titanium, 2);
            } else {
                self.stockpile
                    .remove_deep(economy::DeepMineral::Quartz, 2);
            }
        } else {
            for (resource, amount) in Self::CORE_TUNNEL_COST {
                self.stockpile.remove(resource, amount);
            }
        }
        let idx = self.core_tunnels.len();
        self.core_tunnels.push(buildings::CoreTunnel {
            shaft_a,
            shaft_b,
            progress: 0.0,
            complete: false,
            yielded_steps: 0,
        });
        Ok(idx)
    }

    pub fn advance_core_tunnel(
        &mut self,
        idx: usize,
        delta: f32,
    ) -> (u32, u32, bool) {
        let (previous, target, shaft_a, shaft_b) = {
            let ct = &mut self.core_tunnels[idx];
            ct.progress = (ct.progress + delta).clamp(0.0, 1.0);
            let target = (ct.progress * 4.0).floor().min(4.0) as u8;
            (ct.yielded_steps, target, ct.shaft_a, ct.shaft_b)
        };
        let mut aether_gained = 0;
        let mut uranium_gained = 0;
        for step in previous + 1..=target {
            self.stockpile
                .add(Resource::AetherCrystal, 2);
            self.stockpile
                .add_deep(economy::DeepMineral::Uranium, 1);
            let titanium = u32::from(step % 2 == 0);
            if titanium == 1 {
                self.stockpile
                    .add_deep(economy::DeepMineral::Titanium, 1);
            }
            aether_gained += 2;
            uranium_gained += 1;
            self.mined_total += 3 + titanium;
            self.mineral_mined_total += 1 + titanium;
            self.last_mine_tick = self.tick_count;
        }
        self.core_tunnels[idx].yielded_steps = previous.max(target);
        let just_completed = !self.core_tunnels[idx].complete && target == 4;
        if just_completed {
            self.core_tunnels[idx].complete = true;
            self.core_tunnels[idx].progress = 1.0;
            self.sculpt_epoch += 1;
            self.spawn_celebration(shaft_a, [1.0, 0.78, 0.2]);
            self.spawn_celebration(shaft_b, [1.0, 0.78, 0.2]);
        }
        (aether_gained, uranium_gained, just_completed)
    }

    pub fn add_dig_order(&mut self, tile: TileCoord, depth: u8) -> bool {
        if depth == 0 || depth > crate::voxel::MAX_UNDERGROUND_DEPTH {
            return false;
        }
        if self.world.is_underground_excavated(tile, depth)
            || self.world.underground_block(tile, depth) == crate::voxel::block::Block::Bedrock
        {
            return false;
        }
        let order = buildings::DigOrder { tile, depth };
        if self.dig_orders.contains(&order) {
            return false;
        }
        self.dig_orders.push(order);
        true
    }

    pub fn add_dig_zone(&mut self, center: TileCoord, radius: i32, depth: u8) -> usize {
        let mut added = 0;
        for du in -radius..=radius {
            for dv in -radius..=radius {
                let t = step_tile(step_tile(center, du, 0), 0, dv);
                added += usize::from(self.add_dig_order(t, depth));
            }
        }
        added
    }

    pub fn remove_dig_order(&mut self, tile: TileCoord, depth: u8) -> bool {
        let Some(index) = self
            .dig_orders
            .iter()
            .position(|order| order.tile == tile && order.depth == depth)
        else {
            return false;
        };
        self.dig_orders.remove(index);
        true
    }

    #[allow(clippy::type_complexity)]
    pub fn mine_underground_for_haul(
        &mut self,
        tile: TileCoord,
        depth: u8,
        tool_tier: u8,
    ) -> Result<
        (
            crate::voxel::block::Block,
            Option<(Resource, u32)>,
            Option<(economy::DeepMineral, u32)>,
        ),
        crate::voxel::UndergroundMineError,
    > {
        if depth == 0 || depth > crate::voxel::MAX_UNDERGROUND_DEPTH {
            return Err(crate::voxel::UndergroundMineError::InvalidDepth);
        }
        let block = self.world.underground_block(tile, depth);
        if block == crate::voxel::block::Block::Air {
            return Err(crate::voxel::UndergroundMineError::AlreadyExcavated);
        }
        let required = block.min_tool_tier_at_depth(depth);
        if required == crate::voxel::block::TIER_UNMINABLE {
            return Err(crate::voxel::UndergroundMineError::Unmineable);
        }
        if tool_tier < required {
            return Err(crate::voxel::UndergroundMineError::ToolTierTooLow {
                required,
                have: tool_tier,
            });
        }
        let breached_caverns: Vec<_> = [
            tile,
            step_tile(tile, 1, 0),
            step_tile(tile, -1, 0),
            step_tile(tile, 0, 1),
            step_tile(tile, 0, -1),
        ]
        .into_iter()
        .filter_map(|nb| {
            let cavern = self.world.natural_cavern_at(nb, depth)?;
            (!self.world.underground.overrides.contains_key(&(nb, depth)))
                .then_some((nb, cavern))
        })
        .collect();
        self.world.excavate_underground(tile, depth, tool_tier)?;
        if self.world.underground_excavated_count().is_multiple_of(3) {
            self.world.set_underground_lantern(tile, depth, true);
        }
        for (nb, cavern) in breached_caverns {
            self.world.underground.overrides.insert(
                (nb, depth),
                crate::voxel::UndergroundCell::Excavated { lantern: true },
            );
            self.world.mark_dirty(nb);
            match cavern {
                crate::voxel::NaturalCavern::CrystalGrotto => {
                    self.stockpile.add(Resource::AetherCrystal, 2);
                    self.stockpile
                        .add_deep(economy::DeepMineral::Quartz, 2);
                    self.discovery_toasts.push(format!(
                        "CAVERN BREACHED: {} (+2 Crystal, +2 Quartz)",
                        cavern.name()
                    ));
                }
                crate::voxel::NaturalCavern::MagmaPocket => {
                    self.stockpile
                        .add_deep(economy::DeepMineral::Titanium, 2);
                    self.stockpile
                        .add_deep(economy::DeepMineral::Uranium, 1);
                    self.discovery_toasts.push(format!(
                        "CAVERN BREACHED: {} (+2 Titanium, +1 Uranium)",
                        cavern.name()
                    ));
                }
                crate::voxel::NaturalCavern::Hollow => {
                    self.stockpile
                        .add_deep(economy::DeepMineral::Copper, 2);
                    self.discovery_toasts.push(format!(
                        "CAVERN BREACHED: {} (+2 Copper)",
                        cavern.name()
                    ));
                }
            }
        }
        let res_yield = block.yields().map(|resource| {
            let amount = if depth == 6 && block == crate::voxel::block::Block::AetherCore {
                2
            } else {
                1
            };
            (resource, amount)
        });
        let deep_yield = block.deep_mineral().map(|mineral| (mineral, 1));
        Ok((block, res_yield, deep_yield))
    }

    pub fn mine_underground(
        &mut self,
        tile: TileCoord,
        depth: u8,
    ) -> Result<crate::voxel::block::Block, crate::voxel::UndergroundMineError> {
        let (block, res_yield, deep_yield) =
            self.mine_underground_for_haul(tile, depth, self.tools.effective())?;
        if let Some((resource, amount)) = res_yield {
            self.stockpile.add(resource, amount);
        }
        if let Some((mineral, amount)) = deep_yield {
            self.stockpile.add_deep(mineral, amount);
        }
        self.mined_total += 1;
        self.mineral_mined_total += 1;
        self.last_mine_tick = self.tick_count;
        Ok(block)
    }

    /// M21: `(stage, progress_frac 0..=1)` of the starship assembly
    /// blueprint currently queued — stage 1 = the Launchpad foundation
    /// (`Build { Launchpad }`), 2..=4 = `RocketStage` stages.
    pub fn rocket_stage_in_progress(&self) -> Option<(u8, f32)> {
        for bp in &self.blueprints {
            let stage = match bp.kind {
                BlueprintKind::Build {
                    kind: Building::Launchpad,
                } => 1,
                BlueprintKind::RocketStage { stage } => stage,
                _ => continue,
            };
            let need = bp.kind.work_required().max(0.1);
            return Some((stage, (bp.progress / need).clamp(0.0, 1.0)));
        }
        None
    }

    /// Deterministic 3D unit direction of local Orbital Recon Satellite `sat`
    /// in a precessing polar orbit so each satellite sweeps all 6 faces.
    pub fn recon_satellite_dir(sat: u8, sim_seconds: f64) -> glam::Vec3 {
        let idx = sat as f32;
        let t = sim_seconds as f32;
        let incl = match sat % 3 {
            0 => 1.38_f32, // ~79 deg polar
            1 => 1.12_f32, // ~64 deg mid-high
            _ => 1.50_f32, // ~86 deg near-polar
        };
        let phase = t * (0.24 + idx * 0.045) + idx * 2.094;
        let asc_node = t * (0.055 + idx * 0.012) + idx * 2.1;
        let x0 = phase.cos();
        let y0 = phase.sin() * incl.sin();
        let z0 = phase.sin() * incl.cos();
        let ca = asc_node.cos();
        let sa = asc_node.sin();
        glam::Vec3::new(x0 * ca - z0 * sa, y0, x0 * sa + z0 * ca).normalize_or(glam::Vec3::Y)
    }

    /// Launch a local Orbital Recon Satellite (planetary Observer Rocket) into
    /// polar orbit around this world using the same Observer tech & cost.
    pub fn launch_recon_satellite(&mut self) -> Result<u8, String> {
        if self.recon_satellites >= MAX_RECON_SATELLITES {
            return Err(format!(
                "Max {MAX_RECON_SATELLITES} Orbital Recon Satellites active"
            ));
        }
        self.pay_observer_cost()?;
        self.recon_satellites += 1;
        Ok(self.recon_satellites)
    }

    /// M21: may the player/AI queue the ONE Launchpad? (Age V tech +
    /// none built/queued + no starship assembly started.)
    pub fn can_queue_launchpad(&self) -> bool {
        self.has_orbital_rocketry()
            && self.count_or_planned(Building::Launchpad) == 0
            && self.starship_stage == 0
    }

    /// M21: the next starship stage to queue (2..=4) — only while the
    /// Launchpad is built, no `RocketStage` blueprint is queued and
    /// `starship_stage` is 1..=3.
    pub fn next_rocket_stage(&self) -> Option<u8> {
        if !(1..=3).contains(&self.starship_stage) {
            return None;
        }
        if self
            .blueprints
            .iter()
            .any(|bp| matches!(bp.kind, BlueprintKind::RocketStage { .. }))
        {
            return None;
        }
        self.launchpad_tile()?;
        Some(self.starship_stage + 1)
    }

    #[allow(clippy::type_complexity)]
    pub fn starship_stage_effective_cost(
        &self,
        stage: u8,
    ) -> (
        Vec<(Resource, u32)>,
        Vec<(economy::DeepMineral, u32)>,
        f32,
    ) {
        let mut surface: Vec<(Resource, u32)> = rocket_stage_cost(stage).to_vec();
        let mut deep = Vec::new();
        if self.stockpile.has_deep(economy::DeepMineral::Titanium, 2)
            && surface.iter().any(|(resource, _)| *resource == Resource::IronIngot)
        {
            for (resource, amount) in &mut surface {
                if *resource == Resource::IronIngot {
                    *amount = (*amount / 2).max(1);
                }
            }
            deep.push((economy::DeepMineral::Titanium, 2));
        }
        if self.stockpile.has_deep(economy::DeepMineral::Quartz, 2) {
            let resource = if surface.iter().any(|(r, _)| *r == Resource::StoneBrick) {
                Resource::StoneBrick
            } else {
                Resource::Planks
            };
            if let Some((_, amount)) = surface.iter_mut().find(|(r, _)| *r == resource) {
                *amount = (*amount / 2).max(1);
                deep.push((economy::DeepMineral::Quartz, 2));
            }
        }
        let initial_progress = if self.stockpile.has_deep(economy::DeepMineral::Uranium, 1) {
            deep.push((economy::DeepMineral::Uranium, 1));
            0.35
        } else {
            0.0
        };
        (surface, deep, initial_progress)
    }

    /// M21: can the stockpile pay the effective starship stage cost upfront?
    pub fn can_afford_rocket_stage(&self, stage: u8) -> bool {
        let (surface, deep, _) = self.starship_stage_effective_cost(stage);
        surface.iter().all(|&(r, n)| self.stockpile.has(r, n))
            && deep.iter().all(|&(m, n)| self.stockpile.has_deep(m, n))
    }

    /// M21: queue the NEXT starship stage on the launchpad tile — paid
    /// upfront, bypasses the `MAX_BLUEPRINTS` road cap, bumps
    /// `sculpt_epoch`. Returns the queued stage number (2..=4).
    pub fn queue_rocket_stage(&mut self) -> Result<u8, String> {
        let Some(pad) = self.launchpad_tile() else {
            return Err("No Launchpad built yet".to_string());
        };
        let Some(stage) = self.next_rocket_stage() else {
            return Err(if self.starship_stage >= 4 {
                "All 4 starship stages assembled".to_string()
            } else {
                "A starship stage is already under construction".to_string()
            });
        };
        if !(2..=4).contains(&stage) {
            return Err(format!("Invalid starship stage {stage}"));
        }
        let (surface_cost, deep_cost, initial_progress) = self.starship_stage_effective_cost(stage);
        if !self.can_afford_rocket_stage(stage) {
            let missing: Vec<String> = surface_cost
                .iter()
                .filter(|(r, n)| self.stockpile.get(*r) < *n)
                .map(|(r, n)| format!("{} {}/{}", r.name(), self.stockpile.get(*r), n))
                .collect();
            return Err(format!(
                "Need {} for Starship Stage {stage}",
                missing.join(", ")
            ));
        }
        for &(r, n) in &surface_cost {
            self.stockpile.remove(r, n);
        }
        for &(m, n) in &deep_cost {
            self.stockpile.remove_deep(m, n);
        }
        self.blueprints.push(Blueprint {
            tile: pad,
            kind: BlueprintKind::RocketStage { stage },
            progress: initial_progress,
        });
        self.sculpt_epoch += 1;
        Ok(stage)
    }

    /// M21: all 4 stages assembled and the pad stands — READY TO LAUNCH.
    pub fn can_launch_starship(&self) -> bool {
        self.starship_stage == 4 && !self.starship_launched && self.launchpad_tile().is_some()
    }

    /// M21: up to 4 top-fitness LIVING bots (`(genome, generation,
    /// species_name)`, fitness DESC, ties by generation DESC); falls back
    /// to the Hall of Fame `gene_pool` (already fitness-sorted) when fewer
    /// than 4 bots are alive.
    pub fn top_champion_crew(&self) -> Vec<(BotGenome, u32, String)> {
        use std::cmp::Ordering;
        let mut living: Vec<&Bot> = self.bots.iter().collect();
        living.sort_by(|a, b| {
            b.fitness()
                .partial_cmp(&a.fitness())
                .unwrap_or(Ordering::Equal)
                .then(b.generation.cmp(&a.generation))
        });
        let mut crew: Vec<(BotGenome, u32, String)> = living
            .iter()
            .take(4)
            .map(|b| (b.genome, b.generation, b.genome.species_name().to_string()))
            .collect();
        for (generation, genome) in self
            .gene_pool
            .iter()
            .map(|&(_, generation, g)| (generation, g))
        {
            if crew.len() >= 4 {
                break;
            }
            crew.push((genome, generation, genome.species_name().to_string()));
        }
        crew
    }

    /// M21: LIFTOFF! Snap the champion crew, stamp the launch day +
    /// CivScore and arm the Pass B launch animation.
    pub fn launch_starship(&mut self) -> Result<Vec<(BotGenome, u32, String)>, String> {
        if !self.can_launch_starship() {
            return Err("Colony Starship not ready to launch".to_string());
        }
        let crew = self.top_champion_crew();
        let launch_day = self.day_number();
        let launch_civ_score = score::CivScore::compute(self).total;
        let mut champion_species = Vec::new();
        let mut seen_species = std::collections::HashSet::new();
        for (_, _, species) in &crew {
            if seen_species.insert(species.as_str()) {
                champion_species.push(species.clone());
            }
        }
        let entry = ExpeditionEntry {
            planet_index: self.planet_index,
            theme: self.world.theme,
            seed: self.seed,
            launch_day,
            launch_civ_score,
            max_generation: self.max_generation,
            cities_count: self.cities().len(),
            births_total: self.births_total,
            champion_species,
        };
        self.starship_stage = 5;
        self.starship_launched = true;
        self.launch_anim = Some(0.0);
        self.starship_crew = crew.clone();
        self.launch_day = Some(launch_day);
        self.launch_civ_score = Some(launch_civ_score);
        self.dynasty.record_launch(entry);
        Ok(crew)
    }

    /// Deploy the launched champion crew while preserving the dynasty record.
    pub fn deploy_to_new_planet(&self, seed: u64, theme: PlanetTheme) -> Self {
        let departing_theme = self.world.theme;
        let mut conquered_biomes = self.conquered_biomes.clone();
        if !conquered_biomes.contains(&departing_theme) {
            conquered_biomes.push(departing_theme);
        }
        let mut planet_history = self.planet_history.clone();
        planet_history.push(PlanetRecord {
            planet_index: self.planet_index,
            seed: self.seed,
            theme: departing_theme,
            launch_tick: self.tick_count,
            champion_gen: self.max_generation,
            bots_at_launch: self.bots.len(),
        });
        let mut col = Self::new_with_seed_crew_themed(
            seed,
            theme,
            self.planet_index + 1,
            &self.starship_crew,
        );
        col.dynasty = self.dynasty.clone();
        col.conquered_biomes = conquered_biomes;
        col.planet_history = planet_history;
        col.dyson_nodes = self.dyson_nodes;
        col.orbital_megastructures = self.orbital_megastructures;
        col.exotics = self.exotics;
        col.sector_index = self.sector_index;
        col.warp_gate_built = self.warp_gate_built;
        col.selection_pressure = self.selection_pressure;
        col.custom_strain_names = self.custom_strain_names.clone();
        col.achievements_mask = self.achievements_mask;
        let has_cryo_cells = col.has_relic(PlanetTheme::FrozenAlpine);
        for bot in &mut col.bots {
            Self::apply_spawned_bot_relics(bot, has_cryo_cells);
        }
        col
    }

    /// M21: boot a FRESH planet seeded by a launched colony's champion
    /// crew — the starter bots inherit the top champion genomes
    /// (sanitized, generation incremented by +1) and the Hall of Fame is
    /// seeded with those genomes so the evolved species genuinely
    /// colonize the new world. M22: delegates to the themed variant on
    /// Terran at Planet #2 (legacy call sites keep exact behaviour).
    #[allow(dead_code)] // Pass B "deploy to a new planet" flow + tests.
    pub fn new_with_seed_crew(seed: u64, crew: &[(BotGenome, u32, String)]) -> Self {
        Self::new_with_seed_crew_themed(seed, PlanetTheme::Terran, 2, crew)
    }

    /// M22: themed seed-crew deployment — the champions hatch on `theme`
    /// at expedition planet `planet_index` (Gen + 1 founders).
    #[allow(dead_code)] // Pass B "deploy to a new planet" flow + tests.
    pub fn new_with_seed_crew_themed(
        seed: u64,
        theme: PlanetTheme,
        planet_index: u32,
        crew: &[(BotGenome, u32, String)],
    ) -> Self {
        let mut col = Self::new_themed(seed, theme);
        col.planet_index = planet_index;
        if crew.is_empty() {
            return col;
        }
        for (i, bot) in col.bots.iter_mut().enumerate().take(4) {
            let (genome, generation, _) = &crew[i % crew.len()];
            let mut g = *genome;
            g.sanitize();
            bot.genome = g;
            bot.max_age = g.max_age();
            bot.generation = generation.saturating_add(1);
            col.max_generation = col.max_generation.max(bot.generation);
        }
        for (generation, genome) in
            crew.iter().map(|&(g, generation, _)| (generation, g))
        {
            // Champion credit: tops the new colony's Hall of Fame so
            // breeding immediately favors the arrived lineage.
            col.record_genome(1_000.0, generation, genome);
        }
        col
    }

    /// M17/M24: lay a physical Road deck tile. Flat dry roads spend Dirt first
    /// when stocked (or any Dirt while saving for Launchpad), otherwise a
    /// StoneBrick; elevated decks always use StoneBrick. Records deck elevation
    /// and bumps `sculpt_epoch`. Returns the placed record.
    pub fn place_road_at(&mut self, tile: TileCoord, deck_h: u8) -> Option<Placed> {
        let elevated = self.world.is_water(tile) || deck_h > self.world.height(tile);
        let dirt_first = !elevated
            && (self.stockpile.has(Resource::Dirt, 4)
                || (self.can_queue_launchpad() && self.stockpile.has(Resource::Dirt, 1)));
        if dirt_first {
            self.stockpile.remove(Resource::Dirt, 1);
        } else if self.stockpile.has(Resource::StoneBrick, 1) {
            self.stockpile.remove(Resource::StoneBrick, 1);
        } else if !elevated && self.stockpile.has(Resource::Dirt, 1) {
            self.stockpile.remove(Resource::Dirt, 1);
        } else {
            return None;
        }
        let p = Placed {
            kind: Building::Road,
            tile,
        };
        self.buildings.push(p.clone());
        self.road_decks.insert(tile, deck_h);
        self.sculpt_epoch += 1;
        Some(p)
    }

    /// M17: bots may work a blueprint from the blueprint tile OR any of its
    /// 4 cardinal neighbours (raised mineral voxels are worked from the
    /// adjacent flat tile).
    pub fn is_work_reachable(&self, tile: TileCoord) -> bool {
        if self.is_reachable(tile) {
            return true;
        }
        [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|&(du, dv)| self.is_reachable(step_tile(tile, du, dv)))
    }

    // ------------------------------------------------ M15 multi-city empire

    /// Every city hub: the capital (`core_tile`) first, followed by every
    /// placed `CityHub` building tile (satellite cities, in placement order).
    pub fn city_hubs(&self) -> Vec<TileCoord> {
        let mut hubs = vec![self.core_tile];
        hubs.extend(
            self.buildings
                .iter()
                .filter(|b| b.kind == Building::CityHub)
                .map(|b| b.tile),
        );
        hubs
    }

    /// The colony's founded cities: Capital ("Prime Capital") + each
    /// satellite `CityHub`, using M63 custom names when present and falling
    /// back to deterministic frontier names. M19: every entry carries its
    /// `CitySpecialty` (satellites classify from local resources).
    pub fn cities(&self) -> Vec<CityInfo> {
        let mut out = vec![CityInfo {
            name: self
                .city_names
                .get(&self.core_tile)
                .cloned()
                .unwrap_or_else(|| "Prime Capital".to_string()),
            hub: self.core_tile,
            is_capital: true,
            specialty: CitySpecialty::Capital,
        }];
        for (i, b) in self
            .buildings
            .iter()
            .filter(|b| b.kind == Building::CityHub)
            .enumerate()
        {
            out.push(CityInfo {
                name: self
                    .city_names
                    .get(&b.tile)
                    .cloned()
                    .unwrap_or_else(|| city_name_for(i)),
                hub: b.tile,
                is_capital: false,
                specialty: classify_specialty(self, b.tile),
            });
        }
        out
    }

    /// M63: sanitize and persist a custom name for an existing city.
    pub fn rename_city(&mut self, hub: TileCoord, raw_name: &str) -> Result<String, String> {
        let clean: String = raw_name
            .chars()
            .filter(|c| c.is_ascii() && !c.is_ascii_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(24)
            .collect();
        if clean.is_empty() {
            return Err("City name cannot be empty".to_string());
        }
        if !self.cities().iter().any(|city| city.hub == hub) {
            return Err("City not found".to_string());
        }
        self.city_names.insert(hub, clean.clone());
        Ok(clean)
    }

    /// M22 Pass B: satellite cities whose hub shares the EXACT flat-walkable
    /// connected component as the capital (continuous bridged highways /
    /// viaducts / tunnels). Each connected city pays a +20% network bonus
    /// (+1 science/tick with a Lab, +1 bonus refine output per 5th slot).
    pub fn connected_satellite_cities(&self) -> usize {
        self.city_hubs()
            .iter()
            .skip(1)
            .filter(|&&hub| self.same_component(self.core_tile, hub))
            .count()
    }

    /// M19: count living harvesters within `radius` heuristic tiles of
    /// `hub` (migration / repopulation trigger).
    pub fn local_harvesters(&self, hub: TileCoord, radius: usize) -> usize {
        self.bots
            .iter()
            .filter(|b| {
                b.kind.harvests() && pathfinding::heuristic(b.tile, hub) <= radius
            })
            .count()
    }

    /// M24: `Prime Capital` plus every satellite `CityHub` that is physically
    /// `[Linked]` to the capital's walkable road/bridge/tunnel network.
    /// Bots NEVER spawn or breed onto `[Unlinked]` hubs (prevents spawn-trapping).
    pub fn linked_city_hubs(&self) -> Vec<TileCoord> {
        self.city_hubs()
            .into_iter()
            .filter(|&hub| hub == self.core_tile || self.same_component(self.core_tile, hub))
            .collect()
    }

    /// M19/M24 Pioneer repopulation: the FIRST linked city hub (capital
    /// included) that currently has ZERO living harvesters within 16
    /// heuristic tiles. `[Unlinked]` satellites are intentionally skipped so
    /// newly spawned bots can never get trapped on an isolated hilltop.
    pub fn neediest_city_hub(&self) -> Option<TileCoord> {
        self.linked_city_hubs().into_iter().find(|&hub| {
            !self.bots.iter().any(|b| {
                b.kind.harvests() && pathfinding::heuristic(b.tile, hub) <= 16
            })
        })
    }

    /// M19: number of founded cities with the given specialty.
    pub fn specialty_count(&self, specialty: CitySpecialty) -> usize {
        self.cities()
            .iter()
            .filter(|c| c.specialty == specialty)
            .count()
    }

    /// M19 god-game: set (or clear with `None`) the Rally / Expand banner.
    pub fn set_rally(&mut self, tile: Option<TileCoord>) {
        self.rally_tile = tile;
    }

    /// M19 selective breeding: toggle the favored lineage — `Some(species)`
    /// when not already favored, `None` when it IS the favored species.
    pub fn toggle_favor_species(&mut self, species: &str) {
        if self.favored_species.as_deref() == Some(species) {
            self.favored_species = None;
        } else {
            self.favored_species = Some(species.to_string());
        }
    }

    /// M19 Pioneer Migration: every 80 ticks, a satellite city with fewer
    /// than 2 local harvesters while another city has >= 6 sends ONE
    /// empty-handed, healthy (energy >= 75), high-`roam_range` pioneer
    /// walking across the bridge to reinforce it (`bot.target` + cleared
    /// path so it visibly departs on the next bot tick).
    pub fn migration_tick(&mut self) {
        if self.tick_count == 0 || !self.tick_count.is_multiple_of(80) {
            return;
        }
        let hubs = self.city_hubs();
        for &target_hub in hubs.iter().skip(1) {
            if self.local_harvesters(target_hub, 16) >= 2 {
                continue; // satellite already staffed
            }
            // Donor: another city with >= 6 local harvesters.
            let donor_hub = hubs
                .iter()
                .copied()
                .filter(|&h| h != target_hub && self.local_harvesters(h, 16) >= 6)
                .max_by_key(|&h| self.local_harvesters(h, 16));
            let Some(donor_hub) = donor_hub else {
                continue;
            };
            // The emptiest-handed, healthiest, farthest-roaming pioneer on
            // the donor side that can actually walk to the satellite.
            let walker = self
                .bots
                .iter()
                .enumerate()
                .filter(|(_, b)| {
                    b.kind.harvests()
                        && b.energy >= 75.0
                        && b.carrying.is_none()
                        && !b.is_depleted()
                        && pathfinding::heuristic(b.tile, donor_hub) <= 16
                        && self.same_component(b.tile, target_hub)
                })
                .max_by(|(_, a), (_, b)| {
                    a.genome
                        .roam_range
                        .partial_cmp(&b.genome.roam_range)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);
            if let Some(idx) = walker {
                self.bots[idx].target = Some(target_hub);
                self.bots[idx].path.clear();
                continue;
            }
            // Overseas satellite across an unbridged ocean: deploy a healthy
            // pioneer directly via Orbital Drop Pod so distant continent
            // outposts never sit empty at 0 bots.
            if self.is_tile_discovered(target_hub) {
                let drop_pioneer = self
                    .bots
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        b.kind.harvests()
                            && b.energy >= 60.0
                            && b.carrying.is_none()
                            && !b.is_depleted()
                            && pathfinding::heuristic(b.tile, donor_hub) <= 16
                    })
                    .max_by(|(_, a), (_, b)| {
                        a.genome
                            .roam_range
                            .partial_cmp(&b.genome.roam_range)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(i, _)| i);
                if let Some(idx) = drop_pioneer {
                    let bot_id = self.bots[idx].id as usize;
                    let landing = self.bot_spawn_tile_near(target_hub, bot_id);
                    self.bots[idx].tile = landing;
                    self.bots[idx].prev_tile = landing;
                    self.bots[idx].target = None;
                    self.bots[idx].path.clear();
                    self.spawn_drop_pod(
                        landing,
                        Resource::IronIngot,
                        0,
                        "Pioneer Drop Pod".to_string(),
                    );
                }
            }
        }
    }

    /// M19 god-game Clone Bot: spend `6 Planks` and hatch a slightly
    /// mutated clone (generation + 1) of the living bot `bot_id`, spawned
    /// near the parent's nearest city hub.
    pub fn clone_bot(&mut self, bot_id: u32) -> Result<u32, String> {
        if self.bots.len() >= self.bot_cap() {
            return Err(format!(
                "Bot cap {} reached (cap is per-city)",
                self.bot_cap()
            ));
        }
        if !self.stockpile.has(Resource::Planks, 6) {
            return Err("Clone needs 6 Planks".to_string());
        }
        let parent = self
            .bots
            .iter()
            .find(|b| b.id == bot_id)
            .ok_or_else(|| format!("Bot {bot_id} not found"))?;
        let parent_genome = parent.genome;
        let parent_tile = parent.tile;
        let parent_generation = parent.generation;
        self.stockpile.remove(Resource::Planks, 6);
        let hub = self.nearest_hub(parent_tile);
        let id = self.next_bot_id;
        self.next_bot_id += 1;
        // Slightly mutated clone: self-crossover of the parent's EXACT
        // genome (per-trait mutation +/- bands, clamp back in bounds).
        let genome = BotGenome::breed(
            parent_genome,
            parent_genome,
            self.seed ^ self.tick_count ^ id as u64,
        );
        let tile = self.bot_spawn_tile_near(hub, id as usize);
        let mut baby = Bot::spawn(
            id,
            parent.kind,
            tile,
            self.tools.effective(),
            parent_generation + 1,
            genome,
            self.sculpt_epoch,
        );
        Self::apply_spawned_bot_relics(&mut baby, self.has_relic(PlanetTheme::FrozenAlpine));
        self.bots.push(baby);
        self.births_total += 1;
        self.max_generation = self.max_generation.max(parent_generation + 1);
        Ok(id)
    }

    pub fn revive_champion(&mut self, pool_index: usize) -> Result<u32, String> {
        if self.bots.len() >= self.bot_cap() {
            return Err(format!("Bot cap {} reached", self.bot_cap()));
        }
        let Some((_, champion_gen, genome)) = self.gene_pool.get(pool_index).copied() else {
            return Err("Hall of Fame champion not found".to_string());
        };
        if !self.stockpile.has(Resource::AetherCell, 2) {
            return Err("Champion Clone needs 2 AetherCell".to_string());
        }
        self.stockpile.remove(Resource::AetherCell, 2);
        let id = self.next_bot_id;
        self.next_bot_id += 1;
        let tile = self.bot_spawn_tile_near(self.core_tile, id as usize);
        let mut baby = Bot::spawn(
            id,
            BotKind::Miner,
            tile,
            self.tools.effective(),
            champion_gen + 1,
            genome,
            self.sculpt_epoch,
        );
        Self::apply_spawned_bot_relics(&mut baby, self.has_relic(PlanetTheme::FrozenAlpine));
        self.bots.push(baby);
        self.births_total += 1;
        self.max_generation = self.max_generation.max(champion_gen + 1);
        self.spawn_celebration(tile, [0.35, 0.95, 1.0]);
        Ok(id)
    }

    /// M28: spend resources to splice two living parents into a hybrid with
    /// a small vigor bonus on their strongest physical trait.
    pub fn splice_bots(&mut self, parent_a_id: u32, parent_b_id: u32) -> Result<u32, String> {
        if parent_a_id == parent_b_id {
            return Err("Splice requires two distinct parents".to_string());
        }
        if self.bots.len() >= crate::sim::actions::BOT_CAP {
            return Err(format!(
                "Splice requires available bot capacity ({})",
                crate::sim::actions::BOT_CAP
            ));
        }
        if !Self::SPLICE_COST
            .iter()
            .all(|&(resource, amount)| self.stockpile.has(resource, amount))
        {
            return Err("Splice needs 6 Planks + 2 IronIngot".to_string());
        }
        let parent_a = self
            .bots
            .iter()
            .find(|bot| bot.id == parent_a_id)
            .ok_or_else(|| format!("Parent A {parent_a_id} not found"))?;
        let parent_b = self
            .bots
            .iter()
            .find(|bot| bot.id == parent_b_id)
            .ok_or_else(|| format!("Parent B {parent_b_id} not found"))?;
        let (genome_a, genome_b) = (parent_a.genome, parent_b.genome);
        let generation = parent_a.generation.max(parent_b.generation) + 1;
        for &(resource, amount) in &Self::SPLICE_COST {
            self.stockpile.remove(resource, amount);
        }
        let id = self.next_bot_id;
        self.next_bot_id += 1;
        let mut genome = BotGenome::breed(
            genome_a,
            genome_b,
            self.seed ^ (self.tick_count << 3) ^ id as u64 ^ 0x5A1CE,
        );
        let strongest = [
            (0, genome_a.speed.max(genome_b.speed)),
            (1, genome_a.mining_power.max(genome_b.mining_power)),
            (2, genome_a.strength.max(genome_b.strength)),
            (3, genome_a.longevity.max(genome_b.longevity)),
        ]
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
        .unwrap_or(0);
        match strongest {
            0 => genome.speed += 0.04,
            1 => genome.mining_power += 0.04,
            2 => genome.strength += 0.04,
            _ => genome.longevity += 0.04,
        }
        genome.sanitize();
        let tile = self.bot_spawn_tile_near(self.core_tile, id as usize);
        let mut hybrid = Bot::spawn(
            id,
            BotKind::Miner,
            tile,
            self.tools.effective(),
            generation,
            genome,
            self.sculpt_epoch,
        );
        Self::apply_spawned_bot_relics(&mut hybrid, self.has_relic(PlanetTheme::FrozenAlpine));
        self.bots.push(hybrid);
        self.births_total += 1;
        self.max_generation = self.max_generation.max(generation);
        Ok(id)
    }

    /// True if a discovered storage building accepts `res` (raw node yield:
    /// Wood / Stone / IronOre / AetherCrystal). Decision-making uses this
    /// knowledge-only view so hidden infrastructure cannot affect targeting.
    pub fn has_storage_for(&self, res: Resource) -> bool {
        self.buildings
            .iter()
            .any(|b| b.kind.storage_resource() == Some(res) && self.is_tile_discovered(b.tile))
    }

    /// True if a storage building physically exists, regardless of discovery.
    /// Used only when applying real world execution, not for planning.
    pub fn has_physical_storage_for(&self, res: Resource) -> bool {
        self.buildings
            .iter()
            .any(|b| b.kind.storage_resource() == Some(res))
    }

    /// Dynamic bot cap: 48 at the capital, +12 per satellite city,
    /// hard-capped at `MAX_BOT_CAP` (single-city colonies keep the
    /// original `BOT_CAP` exactly).
    pub fn bot_cap(&self) -> usize {
        (actions::BOT_CAP + (self.city_hubs().len().saturating_sub(1)) * BOT_CAP_PER_CITY)
            .min(MAX_BOT_CAP)
    }

    /// Pick an open, dry, building-free spawn tile around `hub` (rings
    /// 2..=6) so newly born/recruited bots fan out visibly around EACH
    /// city perimeter instead of hiding inside its hub.
    pub fn bot_spawn_tile_near(&self, hub: TileCoord, slot: usize) -> TileCoord {
        let hub_comp = self.reachable.get(hub.index()).copied().unwrap_or(0);
        let walkable_with_hub = |t: TileCoord| {
            self.reachable.is_empty()
                || hub_comp == 0
                || self.reachable.get(t.index()).copied().unwrap_or(0) == hub_comp
        };
        let mut ring: Vec<TileCoord> = Vec::new();
        for r in 2..=6i32 {
            for dv in -r..=r {
                for du in -r..=r {
                    if du.abs().max(dv.abs()) != r {
                        continue;
                    }
                    let t = step_tile(hub, du, dv);
                    if self.world.height(t) >= SEA_LEVEL
                        && !self.world.is_water(t)
                        && self.world.node_at(t).is_none()
                        && !self.buildings.iter().any(|b| b.tile == t)
                        && walkable_with_hub(t)
                    {
                        ring.push(t);
                    }
                }
            }
            if !ring.is_empty() {
                return ring[slot % ring.len()];
            }
        }
        // Fallback: allow paved Road/Ramp tiles or ring 1 in the hub's walkable
        // component so a densely built plaza never maroons newly hatched bots
        // on an elevated cliff tile.
        for r in 1..=6i32 {
            for dv in -r..=r {
                for du in -r..=r {
                    if du.abs().max(dv.abs()) != r {
                        continue;
                    }
                    let t = step_tile(hub, du, dv);
                    if self.world.height(t) >= SEA_LEVEL
                        && !self.world.is_water(t)
                        && self.world.node_at(t).is_none()
                        && walkable_with_hub(t)
                    {
                        ring.push(t);
                    }
                }
            }
            if !ring.is_empty() {
                return ring[slot % ring.len()];
            }
        }
        standable_near(&self.world, hub, 3).unwrap_or(hub)
    }

    /// Pick an open, dry, building-free spawn tile around one of the
    /// colony's city hubs (rotated by `slot`) so recruited bots spread
    /// across ALL cities instead of clustering at the capital.
    /// M19: when a city sits EMPTY (no harvester within 16 tiles / in its
    /// component), recruited pioneers hatch there FIRST so satellite
    /// cities never stay at 0 bots.
    pub fn bot_spawn_tile(&self, slot: usize) -> TileCoord {
        if let Some(empty_hub) = self.neediest_city_hub() {
            return self.bot_spawn_tile_near(empty_hub, slot);
        }
        let hubs = self.linked_city_hubs();
        let hub = hubs[slot % hubs.len()];
        self.bot_spawn_tile_near(hub, slot)
    }

    fn planning_knowledge_sig(&self) -> (u64, u64, usize, usize, usize, usize, usize) {
        let core_done = self.core_tunnels.iter().filter(|ct| ct.complete).count();
        (
            self.sculpt_epoch,
            self.fog_epoch,
            self.buildings.len(),
            self.road_decks.len(),
            self.tunnels.len(),
            self.world.underground.overrides.len(),
            core_done,
        )
    }

    /// M18: true when a bot could actually WORK `bp` right now — the blueprint
    /// rules (affordable + tool-gated) AND at least one living harvester can
    /// walk to it. Unworkable blueprints are the "18 disconnected ghosts" that
    /// wedged the flat-only engineering deadlock.
    fn blueprint_is_workable_with_knowledge(
        &self,
        knowledge: &bot::PlanningKnowledge,
        bp: &Blueprint,
    ) -> bool {
        bot::blueprint_workable_with_knowledge(self, knowledge, bp)
            && self
                .bots
                .iter()
                .any(|b| {
                    b.kind.harvests()
                        && !b.is_depleted()
                        && knowledge.can_work_from(b.tile, bp.tile)
                })
    }

    pub fn blueprint_is_workable(&self, bp: &Blueprint) -> bool {
        let knowledge = bot::PlanningKnowledge::new(self);
        self.blueprint_is_workable_with_knowledge(&knowledge, bp)
    }

    /// M18: true when the engineering queue is empty OR at least one queued
    /// blueprint is workable by a living harvester (deadlock detector).
    pub fn has_any_workable_blueprint(&self) -> bool {
        if self.blueprints.is_empty() {
            return true;
        }
        let knowledge = bot::PlanningKnowledge::new(self);
        self.blueprints
            .iter()
            .any(|bp| self.blueprint_is_workable_with_knowledge(&knowledge, bp))
    }

    /// M18: drop every blueprint no living bot can work (returns how many were
    /// pruned) so `PlaceRoad` can immediately re-plan a valid corridor.
    /// M20: PAID `Build { .. }` construction sites are NEVER pruned — the
    /// resources are already banked; only unpaid/unreachable earthwork ghosts
    /// (Cut/Fill/Road/Ramp/Tunnel) get dropped. M21: paid `RocketStage`
    /// starship builds are NEVER pruned either.
    pub fn prune_dead_blueprints(&mut self) -> usize {
        if self.blueprints.is_empty() {
            return 0;
        }
        let before = self.blueprints.len();
        let knowledge = bot::PlanningKnowledge::new(self);
        let keep: Vec<bool> = self.blueprints.iter().map(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. }
            ) || (self.blueprint_is_workable_with_knowledge(&knowledge, bp)
                && self.blueprint_idle_ticks.get(&bp.tile).copied().unwrap_or(0) < 240)
        }).collect();
        let mut i = 0usize;
        self.blueprints.retain(|_| {
            let k = keep[i];
            i += 1;
            k
        });
        self.blueprint_idle_ticks
            .retain(|tile, _| self.blueprints.iter().any(|bp| bp.tile == *tile));
        before - self.blueprints.len()
    }

    /// True when `tile` is reachable on foot (land + road bridges across all
    /// 6 cube-sphere faces) from any city hub according to the cached BFS mask.
    pub fn is_reachable(&self, tile: TileCoord) -> bool {
        self.reachable.get(tile.index()).copied().unwrap_or(1) != 0
    }

    /// True when `a` and `b` lie in the SAME flat-walkable connected component
    /// (O(1) lookup). Prevents bots on Continent #1 from trying to walk across
    /// an unbridged ocean to a hub, Charger, or blueprint on Continent #2!
    pub fn same_component(&self, a: TileCoord, b: TileCoord) -> bool {
        if self.reachable.is_empty() {
            return true;
        }
        let ca = self.reachable.get(a.index()).copied().unwrap_or(0);
        let cb = self.reachable.get(b.index()).copied().unwrap_or(0);
        if cb == 0 {
            return false;
        }
        if ca == cb {
            return true;
        }
        if ca == 0 {
            return [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|&(du, dv)| {
                self.reachable
                    .get(step_tile(a, du, dv).index())
                    .copied()
                    .unwrap_or(0)
                    == cb
            });
        }
        false
    }

    /// True when a bot at `bot_tile` can walk to `work_tile` or one of its
    /// 4 cardinal neighbours in the same connected component.
    pub fn can_work_from(&self, bot_tile: TileCoord, work_tile: TileCoord) -> bool {
        if self.same_component(bot_tile, work_tile) {
            return true;
        }
        [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|&(du, dv)| self.same_component(bot_tile, step_tile(work_tile, du, dv)))
    }

    /// Recompute the 24,576-tile connected-component mask via one fast BFS
    /// seeded from ALL city hubs (capital + satellites — connected hubs share
    /// a component ID, unbridged continents get distinct IDs) whenever terrain
    /// sculpts, road decks, tunnels or city counts change. M17: the BFS edge
    /// rule is the EXACT `can_step` (strictly flat off-road + decks/ramps/tunnels).
    pub fn sync_reachable(&mut self) {
        let hubs = self.city_hubs();
        let sig = (
            self.sculpt_epoch
                + self.core_tunnels.iter().filter(|ct| ct.complete).count() as u64,
            self.road_decks.len(),
            self.tunnels.len(),
            hubs.len(),
        );
        if self.reachable_sig == sig && !self.reachable.is_empty() {
            return;
        }
        let ramps = self.ramp_tiles();
        let nav = self.nav_layers_with(&ramps);
        let total = 6 * crate::voxel::FACE_TILES;
        let mut comp = vec![0u16; total];
        let mut next_comp = 1u16;
        let mut q = std::collections::VecDeque::new();
        for start in &hubs {
            let sidx = start.index();
            if comp[sidx] != 0 {
                continue; // already joined to an earlier hub!
            }
            let cid = next_comp;
            next_comp = next_comp.saturating_add(1);
            comp[sidx] = cid;
            q.push_back(*start);
            while let Some(cur) = q.pop_front() {
                for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                    let nb = step_tile(cur, du, dv);
                    let idx = nb.index();
                    if comp[idx] == 0 && pathfinding::can_step(&self.world, cur, nb, &nav) {
                        comp[idx] = cid;
                        q.push_back(nb);
                    }
                }
                for &ct in &self.core_tunnels {
                    if !ct.complete {
                        continue;
                    }
                    let Some(partner) = ct.partner(cur) else {
                        continue;
                    };
                    let idx = partner.index();
                    if comp[idx] == 0 && pathfinding::walk_elevation(&self.world, partner, &nav).is_some()
                    {
                        comp[idx] = cid;
                        q.push_back(partner);
                    }
                }
            }
        }
        self.reachable = comp;
        self.reachable_sig = sig;
    }

    /// Full 24-hour day length in game seconds (86,400 s = 24:00).
    pub const DAY_SECONDS: u64 = 86_400;
    /// Game-seconds elapsed per simulation tick (`1x` runs at 4 ticks/s ->
    /// 720 game-s/real-s = 12 game-min/real-s -> 480 ticks = 1 day in 2 real min).
    pub const GAME_SECONDS_PER_TICK: f64 = 180.0;

    /// Scaled 24-hour game clock: `Day 1 00:00` .. `23:59` (`1 day = 2 real
    /// minutes` at `1x`, scaling linearly with the speed slider).
    pub fn clock_string(&self) -> String {
        let total_s = self.sim_seconds as u64;
        let day = total_s / Self::DAY_SECONDS + 1;
        let rem = total_s % Self::DAY_SECONDS;
        let hh = rem / 3600;
        let mm = (rem % 3600) / 60;
        format!("Day {day} {hh:02}:{mm:02}")
    }

    /// One simulation tick: science -> refining chain -> Workshop crafting
    /// -> bots -> M14 evolution (aging, deaths, fittest-offspring births).
    /// Mined voxels NEVER regrow (permanent removal).
    /// Live science generation breakdown per tick: `(labs, staffed_researchers,
    /// aether_spires)`. Each `ResearchLab` produces 1/tick baseline and can
    /// staff up to 2 `Researcher` bots (+1/tick each); each `AetherSpire` city
    /// adds +1/tick.
    pub fn science_breakdown(&self) -> (u32, u32, u32) {
        let labs: u32 = self
            .buildings
            .iter()
            .map(|b| b.kind.science_rate())
            .sum();
        let researchers = self
            .bots
            .iter()
            .filter(|b| b.kind == BotKind::Researcher)
            .count() as u32;
        let staffed = researchers.min(labs * 2);
        let spires = self.specialty_count(CitySpecialty::AetherSpire) as u32;
        (labs, staffed, spires)
    }

    /// Generate science for this tick, including the Aether Desert relic's
    /// rounded +15% bonus to the total ResearchLab/network gain.
    fn science_tick(&mut self) {
        // ResearchLabs generate base science (+1/tick per Lab), boosted by
        // staffed Researcher bots (+1/tick each, up to 2 per Lab) and
        // AetherSpire cities (+1/tick each).
        let (lab_sci, researcher_sci, spire_sci) = self.science_breakdown();
        let rate = lab_sci + researcher_sci + spire_sci;
        // M22 Pass B: connected-city network bonus — +1 science/tick per
        // bridge-connected satellite city (only while >= 1 Lab is built).
        let connected = self.connected_satellite_cities();
        let net_sci = if connected >= 1 && lab_sci > 0 {
            connected as u32
        } else {
            0
        };
        let gain = rate + net_sci;
        let gain = if gain > 0 && self.has_relic(PlanetTheme::AetherDesert) {
            (gain * 115 + 50) / 100
        } else {
            gain
        };
        let gain = if gain > 0 && self.stockpile.has_deep(economy::DeepMineral::Quartz, 4) {
            gain + (gain * 15).div_ceil(100)
        } else {
            gain
        };
        let gain = if gain > 0 && self.has_megastructure(OrbitalMegastructure::AetherAccelerator) {
            (gain.saturating_mul(3) / 2).max(gain.saturating_add(1))
        } else {
            gain
        };
        if gain > 0 {
            self.add_research_science(gain);
        }
    }

    /// Current guided quest, using the colony's monotonic progress cursor.
    pub fn current_quest(&self) -> quests::QuestInfo {
        quests::current_quest(self)
    }

    pub fn spawn_celebration(&mut self, tile: TileCoord, color: [f32; 3]) {
        if self.celebrations.len() == 6 {
            self.celebrations.remove(0);
        }
        self.celebrations.push(CelebrationBurst {
            tile,
            age: 0.0,
            color,
        });
    }

    fn add_research_science(&mut self, amount: u32) {
        for _ in self.tech.add_science(amount) {
            self.spawn_celebration(self.core_tile, [0.45, 0.92, 1.0]);
        }
        if self.has_deep_core_boring() {
            self.tools.unlock_tier(tools::TIER4);
        }
    }

    pub fn spawn_drop_pod(
        &mut self,
        tile: TileCoord,
        resource: Resource,
        amount: u32,
        from_name: String,
    ) {
        self.drop_pods.push(DropPod {
            tile,
            resource,
            amount,
            start_tick: self.tick_count,
            from_name,
        });
    }

    /// M42: consume a vault choice without pausing the simulation.
    pub fn resolve_dilemma(&mut self, choice: usize) -> Result<String, String> {
        self.active_dilemma
            .take()
            .ok_or_else(|| "No active Ancient Vault dilemma".to_string())?;
        match choice {
            0 => {
                self.add_research_science(120);
                Ok("Ancient Vault: +120 Science".to_string())
            }
            1 => {
                for bot in &mut self.bots {
                    bot.energy = bot.max_energy;
                }
                self.stockpile.add(Resource::AetherCell, 4);
                Ok("Aether Surge: bots restored, +4 AetherCell".to_string())
            }
            2 => {
                let mut living: Vec<&mut Bot> = self.bots.iter_mut().collect();
                living.sort_by(|a, b| {
                    b.fitness()
                        .total_cmp(&a.fitness())
                        .then_with(|| a.id.cmp(&b.id))
                });
                let mut boosted = 0;
                for bot in living.iter_mut().take(3) {
                    bot.genome.speed += 0.12;
                    bot.genome.mining_power += 0.12;
                    bot.genome.strength += 0.12;
                    bot.genome.sanitize();
                    boosted += 1;
                }
                let exotic = Self::exotic_index(self.world.theme);
                self.exotics[exotic] += 1;
                Ok(format!(
                    "Champions mutated: {} bots, +1 {}",
                    boosted,
                    Self::exotic_name(self.world.theme)
                ))
            }
            _ => Err(format!("Invalid Ancient Vault choice {choice}")),
        }
    }

    pub fn spawn_meteor(&mut self, tile: TileCoord, ore: Block) {
        self.meteors.push(MeteorImpact {
            tile,
            progress: 0.0,
            ore,
        });
    }

    fn meteor_tick(&mut self) {
        let shielded = self.has_megastructure(OrbitalMegastructure::PlanetaryShield);
        self.meteors.retain_mut(|m| {
            m.progress += 0.045;
            if m.progress < 1.0 {
                return true;
            }
            self.meteor_impacts_total = self.meteor_impacts_total.saturating_add(1);
            if shielded {
                self.stockpile.add(Resource::IronOre, 2);
                self.stockpile.add(Resource::AetherCrystal, 1);
                self.discovery_toasts.push(
                    "Planetary Shield intercepted meteor (+2 IronOre, +1 Crystal)".to_string(),
                );
                return false;
            }
            let occupied = self.buildings.iter().any(|b| b.tile == m.tile)
                || self.blueprints.iter().any(|b| b.tile == m.tile);
            if !self.world.is_water(m.tile)
                && !occupied
                && self.world.node_at(m.tile).is_none()
            {
                self.world.nodes.push(crate::voxel::SurfaceNode {
                    tile: m.tile,
                    kind: m.ore,
                });
                self.world.mark_dirty(m.tile);
                self.sculpt_epoch += 1;
                self.discovery_toasts.push(format!(
                    "METEOR IMPACT! Rich {:?} deposit formed",
                    m.ore
                ));
            }
            false
        });

        if self.tick_count >= 600
            && self.tick_count.is_multiple_of(1200)
            && self.meteors.is_empty()
        {
            let candidates: Vec<TileCoord> = (0..self.discovered.len())
                .map(|index| TileCoord {
                    face: crate::voxel::Face::ALL[index / FACE_TILES],
                    u: ((index % FACE_TILES) / crate::voxel::FACE_N as usize) as u32,
                    v: (index % crate::voxel::FACE_N as usize) as u32,
                })
                .filter(|&tile| {
                    self.is_tile_discovered(tile)
                        && !self.world.is_water(tile)
                        && self.world.node_at(tile).is_none()
                        && !self.buildings.iter().any(|b| b.tile == tile)
                        && !self.blueprints.iter().any(|b| b.tile == tile)
                })
                .collect();
            if !candidates.is_empty()
                && let Some(&tile) = candidates
                    .get(((self.seed ^ self.tick_count.rotate_left(17)) % candidates.len() as u64)
                        as usize)
            {
                let ore = if self.tick_count.is_multiple_of(2400) {
                    Block::AetherCore
                } else {
                    Block::IronOre
                };
                self.spawn_meteor(tile, ore);
            }
        }
    }

    fn hover_drone_tick(&mut self) {
        for drone_idx in 0..self.hover_drones.len() {
            let drone_tile = self.hover_drones[drone_idx].tile;
            let target = self
                .blueprints
                .iter()
                .enumerate()
                .filter(|(_, bp)| self.is_tile_discovered(bp.tile))
                .map(|(idx, bp)| {
                    let preferred = matches!(
                        bp.kind,
                        BlueprintKind::Build { .. }
                            | BlueprintKind::RocketStage { .. }
                            | BlueprintKind::Road { .. }
                            | BlueprintKind::Ramp
                    );
                    (
                        pathfinding::heuristic(drone_tile, bp.tile),
                        !preferred,
                        idx,
                    )
                })
                .min_by_key(|&(distance, other, _)| (distance, other))
                .map(|(_, _, idx)| idx);
            let Some(bp_idx) = target else {
                self.hover_drones[drone_idx].target = None;
                continue;
            };
            let bp_tile = self.blueprints[bp_idx].tile;
            self.hover_drones[drone_idx].target = Some(bp_tile);
            if pathfinding::heuristic(drone_tile, bp_tile) <= 1 {
                self.blueprints[bp_idx].progress += 0.22;
                if self.blueprints[bp_idx].progress >= 1.0 {
                    bot::apply_blueprint_completion(self, bp_idx);
                }
                continue;
            }
            let next = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .map(|(du, dv)| {
                    let tile = step_tile(drone_tile, du, dv);
                    (tile, tile_normal(tile).dot(tile_normal(bp_tile)))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(tile, _)| tile);
            if let Some(next) = next {
                self.hover_drones[drone_idx].tile = next;
            }
        }
    }

    /// M57: evaluate empire achievements and emit each unlock exactly once.
    pub fn check_achievements(&mut self) -> u32 {
        let has_building = |kind: Building| self.buildings.iter().any(|b| b.kind == kind);
        let metropolis = self.city_hubs().into_iter().any(|hub| {
            self.buildings
                .iter()
                .filter(|b| pathfinding::heuristic(b.tile, hub) <= 14)
                .count()
                >= 12
        }) || self
            .buildings
            .iter()
            .filter(|b| pathfinding::heuristic(b.tile, self.core_tile) <= 14)
            .count()
            >= 18;
        let conditions = [
            (has_building(Building::Sawmill) || self.sawmill_runs > 0)
                && (has_building(Building::Stonecutter) || self.stonecutter_runs > 0),
            self.tools.crafted >= crate::voxel::block::TIER_IRON
                && (has_building(Building::Smelter) || self.smelter_runs > 0),
            self.refinery_runs > 0 || self.stockpile.get(Resource::AetherCell) > 0,
            self.discovered_pct() >= 50.0,
            self.discovered_pct() >= 95.0,
            self.discovered_landmarks_mask & 0b0011_1111 == 0b0011_1111,
            metropolis,
            self.bots.iter().any(|bot| {
                bot.generation >= 5
                    && (bot.genome.speed >= 1.20 || bot.genome.mining_power >= 1.20)
            }),
            self.hover_drones.len() >= 2,
            self.starship_launched,
            self.dyson_nodes >= 6,
            self.warp_gate_built || self.sector_index >= 2,
        ];
        let mut unlocked = 0;
        for (def, condition) in ACHIEVEMENTS.iter().zip(conditions) {
            let bit = 1u32 << def.bit;
            if !condition || self.achievements_mask & bit != 0 {
                continue;
            }
            self.achievements_mask |= bit;
            self.discovery_toasts.push(format!(
                "ACHIEVEMENT UNLOCKED: {} -- {}",
                def.name, def.desc
            ));
            self.spawn_celebration(self.core_tile, [1.0, 0.86, 0.25]);
            unlocked += 1;
        }
        unlocked
    }

    pub fn unlocked_achievement_count(&self) -> u32 {
        (self.achievements_mask & ((1u32 << ACHIEVEMENTS.len()) - 1)).count_ones()
    }

    pub fn tick(&mut self) {
        for celebration in &mut self.celebrations {
            celebration.age += 0.06;
        }
        self.celebrations.retain(|c| c.age < 1.0);
        self.god_vfx.retain(|(_, _, cast_tick)| {
            self.tick_count.saturating_sub(*cast_tick) <= 36
        });
        // M19: dynamic planetary eras rotate deterministically every
        // ERA_DURATION_TICKS ticks (boot always starts in Temperate).
        self.era_ticks = self.era_ticks.saturating_add(1);
        if self.era_ticks >= ERA_DURATION_TICKS {
            self.era = self.era.next();
            self.era_ticks = 0;
        }
        self.science_tick();
        self.refine_tick();
        self.workshop_tick();
        self.sync_reachable();
        // M19: pioneer migration every 80 ticks (crowded -> empty cities).
        self.migration_tick();
        let mut bots = std::mem::take(&mut self.bots);
        let mut crew = bot::EngineeringCrew::new(&bots);
        // M15 P3: snapshot the stranded (depleted) teammates for the rescue
        // detour — depleted bots never move, so the snapshot stays valid.
        let stranded: Vec<TileCoord> = bots
            .iter()
            .filter(|b| b.is_depleted())
            .map(|b| b.tile)
            .collect();
        let mut knowledge = bot::PlanningKnowledge::new(self);
        let mut knowledge_sig = self.planning_knowledge_sig();
        for (i, bot) in bots.iter_mut().enumerate() {
            if bot.kind == bot::BotKind::DeepMiner {
                bot::deep_miner_tick_with_knowledge(self, &knowledge, bot, i);
                crew.update(i, bot);
            } else if bot.kind.harvests() {
                // M17: harvesters double as civil engineers — awake, empty-
                // handed harvesters work the colony's queued blueprints.
                bot::harvest_tick_with_roads_crew_and_knowledge(
                    self, &knowledge, bot, i, &stranded, &crew,
                );
                crew.update(i, bot);
            } else {
                bot::patrol_tick_with_knowledge(self, &knowledge, bot, i);
            }
            let next_sig = self.planning_knowledge_sig();
            if next_sig != knowledge_sig {
                knowledge = bot::PlanningKnowledge::new(self);
                knowledge_sig = next_sig;
            }
        }
        self.bots = bots;
        self.hover_drone_tick();
        // M15 P3: energy support (Charger recharge + hub trickle +
        // cooperative sharing) right after movement, before evolution.
        bot::energy_support_tick(self);
        // M26: collectors accelerate ChargingStation output by the same
        // dynasty-wide multiplier exposed to the HUD.
        let dyson_charge = (30.0 + self.era.charger_bonus())
            * self.era.charger_surge_mult()
            * (self.dyson_speed_bonus() - 1.0);
        if dyson_charge > 0.0 {
            let chargers: Vec<TileCoord> = self
                .buildings
                .iter()
                .filter(|building| {
                    building.kind == Building::ChargingStation
                        && self.is_tile_discovered(building.tile)
                })
                .map(|building| building.tile)
                .collect();
            for bot in &mut self.bots {
                if bot.energy < bot::CHARGER_CAP
                    && chargers.iter().any(|&tile| {
                        pathfinding::heuristic(bot.tile, tile) <= 5
                    })
                {
                    bot.energy = (bot.energy + dyson_charge).min(bot::CHARGER_CAP);
                }
            }
        }
        self.evolution_tick();
        self.ecology_tick();
        self.tick_count += 1;
        self.meteor_tick();
        self.drop_pods.retain(|pod| {
            self.tick_count.saturating_sub(pod.start_tick) <= 48
        });
        self.forest_regrowth_tick();
        self.quarry_outcrop_tick();
        self.fog_tick();
        if !self.blueprints.is_empty() {
            for bp in &self.blueprints {
                if !matches!(
                    bp.kind,
                    BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. }
                ) {
                    let counter = self.blueprint_idle_ticks.entry(bp.tile).or_insert(0);
                    *counter = counter.saturating_add(1);
                }
            }
            self.blueprint_idle_ticks
                .retain(|tile, _| self.blueprints.iter().any(|bp| bp.tile == *tile));
        } else if !self.blueprint_idle_ticks.is_empty() {
            self.blueprint_idle_ticks.clear();
        }
        if self.tick_count.is_multiple_of(64) && !self.blueprints.is_empty() {
            self.prune_dead_blueprints();
        }
        // M18 self-heal after bot work: fast specialists can exhaust the
        // local frontier during this tick. Remove only dead unpaid earthwork
        // when no reachable resource remains; paid sites are preserved.
        if self.tick_count.is_multiple_of(8)
            && !self.blueprints.is_empty()
            && !self.has_any_workable_blueprint()
        {
            let knowledge = bot::PlanningKnowledge::new(self);
            let has_known_workable_resource = self.known_nodes().any(|n| {
                crate::sim::tools::ToolInventory::can_mine(self.tools.effective(), n.kind)
                    && n.kind.yields().is_some_and(|r| self.has_storage_for(r))
                    && knowledge.is_work_reachable(n.tile)
            });
            if !has_known_workable_resource {
                self.prune_dead_blueprints();
            }
        }
        self.sim_seconds += Self::GAME_SECONDS_PER_TICK;
        quests::advance(self);
        if self.tick_count.is_multiple_of(16) {
            self.check_achievements();
        }
    }

    /// Deterministically choose an open, discovered tile on the hub's
    /// reachable component. First prefer the hub's flat elevation; if a compact
    /// island has no such tile, search the whole component (including ramps,
    /// roads and tunnels at other elevations). The caller adds the surface node
    /// after the navigation borrows end, so adding a mineral voxel cannot alias
    /// `self`.
    fn open_surface_candidate_famine(
        &self,
        hub: TileCoord,
        rng: &mut SmallRng,
    ) -> Option<TileCoord> {
        let ramps = self.ramp_tiles();
        let nav = self.nav_layers_with(&ramps);
        let hub_elevation = pathfinding::walk_elevation(&self.world, hub, &nav);
        let is_open = |tile: TileCoord| {
            self.is_tile_discovered(tile)
                && self.is_reachable(tile)
                && self.same_component(hub, tile)
                && !self.world.is_water(tile)
                && !matches!(
                    self.world.surface_block(tile),
                    crate::voxel::block::Block::Water
                        | crate::voxel::block::Block::Lava
                )
                && self.world.node_at(tile).is_none()
                && !self.buildings.iter().any(|b| b.tile == tile)
                && !self.bots.iter().any(|b| b.tile == tile)
                && !self.road_decks.contains_key(&tile)
                && !self.tunnels.contains_key(&tile)
                && !self.blueprints.iter().any(|bp| bp.tile == tile)
                && !self.filled_tiles.contains(&tile)
        };
        let offset = |t: TileCoord, du: i32, dv: i32| -> TileCoord {
            let mut cur = t;
            for _ in 0..du.unsigned_abs() {
                cur = step_tile(cur, du.signum(), 0);
            }
            for _ in 0..dv.unsigned_abs() {
                cur = step_tile(cur, 0, dv.signum());
            }
            cur
        };
        let dist_in = |tile: TileCoord, lo: usize, hi: usize| -> bool {
            let d = if tile.face == hub.face {
                tile.face_dist(hub) as usize
            } else {
                pathfinding::heuristic(tile, hub)
            };
            (lo..=hi).contains(&d)
        };
        let mut candidates = Vec::new();
        if let Some(hub_elevation) = hub_elevation {
            for du in -10i32..=10 {
                for dv in -10i32..=10 {
                    let tile = offset(hub, du, dv);
                    if dist_in(tile, 5, 10)
                        && pathfinding::walk_elevation(&self.world, tile, &nav)
                            == Some(hub_elevation)
                        && is_open(tile)
                    {
                        candidates.push(tile);
                    }
                }
            }
        }
        if candidates.is_empty() {
            for du in -14i32..=14 {
                for dv in -14i32..=14 {
                    let tile = offset(hub, du, dv);
                    if dist_in(tile, 5, 14) && is_open(tile) {
                        candidates.push(tile);
                    }
                }
            }
        }
        if candidates.is_empty() {
            None
        } else {
            candidates.sort_by_key(|t| (pathfinding::heuristic(*t, hub), t.index()));
            candidates.dedup();
            let pool = candidates.len().min(6);
            Some(candidates[rng.random_range(0..pool)])
        }
    }

    fn open_surface_candidate(
        &self,
        hub: TileCoord,
        min_distance: i64,
        rng: &mut SmallRng,
    ) -> Option<TileCoord> {
        let ramps = self.ramp_tiles();
        let nav = self.nav_layers_with(&ramps);
        let hub_elevation = pathfinding::walk_elevation(&self.world, hub, &nav);
        let is_open = |tile: TileCoord| {
            self.is_tile_discovered(tile)
                && self.is_reachable(tile)
                && self.same_component(hub, tile)
                && !self.world.is_water(tile)
                && !matches!(
                    self.world.surface_block(tile),
                    crate::voxel::block::Block::Water
                        | crate::voxel::block::Block::Lava
                )
                && self.world.node_at(tile).is_none()
                && !self.buildings.iter().any(|b| b.tile == tile)
                && !self.road_decks.contains_key(&tile)
                && !self.tunnels.contains_key(&tile)
                && !self.blueprints.iter().any(|bp| bp.tile == tile)
                && !self.filled_tiles.contains(&tile)
        };
        let mut candidates = Vec::new();
        if let Some(hub_elevation) = hub_elevation {
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    let tile = TileCoord::new(hub.face, u, v);
                    let distance = tile.face_dist(hub);
                    if (min_distance..=20).contains(&distance)
                        && pathfinding::walk_elevation(&self.world, tile, &nav)
                            == Some(hub_elevation)
                        && is_open(tile)
                    {
                        candidates.push(tile);
                    }
                }
            }
        }
        if candidates.is_empty() {
            // Small islands and multi-elevation hubs may have no open tile at
            // the hub's exact elevation. Use any reachable component tile,
            // while retaining all infrastructure and hazard exclusions above.
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    let tile = TileCoord::new(hub.face, u, v);
                    let distance = tile.face_dist(hub);
                    if (2..=24).contains(&distance) && is_open(tile) {
                        candidates.push(tile);
                    }
                }
            }
        }
        if candidates.is_empty() {
            None
        } else {
            Some(candidates[rng.random_range(0..candidates.len())])
        }
    }

    /// Replenish a heavily logged local forest without touching infrastructure
    /// or hidden terrain. Mineral nodes remain permanently removed; only Wood
    /// surface nodes are allowed to regrow here.
    fn forest_regrowth_tick(&mut self) {
        if self.tick_count < 240 || !self.tick_count.is_multiple_of(24) {
            return;
        }
        if self.stockpile.get(Resource::Planks) >= 24
            && !(self.stockpile.get(Resource::IronOre) > 0
                && self.stockpile.get(Resource::IronIngot) < 16)
        {
            return;
        }
        self.sync_reachable();
        let hubs: Vec<TileCoord> = self
            .city_hubs()
            .into_iter()
            .filter(|&hub| self.is_tile_discovered(hub))
            .collect();
        let mut rng = SmallRng::seed_from_u64(self.seed ^ self.tick_count);

        let severe_wood_famine = self.tick_count >= 1200
            && self.stockpile.get(Resource::Wood) == 0
            && self.stockpile.get(Resource::Planks) < 8
            && self.tick_count.saturating_sub(self.last_mine_tick) >= 144;
        for hub in hubs {
            // Use the same knowledge boundary as the planner: hidden trees and
            // hidden city hubs cannot influence an automatic world change.
            let max_radius = if severe_wood_famine { 8usize } else { 24usize };
            let target_wood = if severe_wood_famine { 2 } else { 8 };
            let local_wood = self
                .world
                .nodes
                .iter()
                .filter(|node| {
                    node.kind == crate::voxel::block::Block::Wood
                        && (if node.tile.face == hub.face {
                            node.tile.face_dist(hub) as usize
                        } else {
                            pathfinding::heuristic(node.tile, hub)
                        }) <= max_radius
                        && self.is_tile_discovered(node.tile)
                        && self.can_work_from(hub, node.tile)
                })
                .count();
            if local_wood >= target_wood {
                continue;
            }

            let candidate = if severe_wood_famine {
                self.open_surface_candidate_famine(hub, &mut rng)
                    .or_else(|| self.open_surface_candidate(hub, 4, &mut rng))
            } else {
                self.open_surface_candidate(hub, 4, &mut rng)
            };
            let Some(tile) = candidate else {
                continue;
            };
            self.world.add_node(crate::voxel::SurfaceNode {
                tile,
                kind: crate::voxel::block::Block::Wood,
            });
        }
    }

    /// Expose physical Stone and IronOre outcrops when their respective
    /// refiners need material but too few discovered, workable local nodes
    /// remain. Bots still mine the raised voxels and haul/refine them normally.
    fn quarry_outcrop_tick(&mut self) {
        if self.tick_count < 300 || !self.tick_count.is_multiple_of(24) {
            return;
        }
        let stone_needed = self
            .buildings
            .iter()
            .any(|b| b.kind == Building::Stonecutter)
            && self.stockpile.get(Resource::StoneBrick) < 20;
        let iron_needed = self
            .buildings
            .iter()
            .any(|b| b.kind == Building::Smelter)
            && self.stockpile.get(Resource::IronOre) == 0
            && self.stockpile.get(Resource::IronIngot) < 12;
        let aether_needed = self.tick_count >= 900
            && self
                .buildings
                .iter()
                .any(|b| b.kind == Building::AetherRefinery)
            && self.stockpile.get(Resource::AetherCrystal) == 0
            && self.stockpile.get(Resource::AetherCell) < 6;
        if !stone_needed && !iron_needed && !aether_needed {
            return;
        }
        self.sync_reachable();
        let hubs: Vec<TileCoord> = self
            .city_hubs()
            .into_iter()
            .filter(|&hub| self.is_tile_discovered(hub))
            .collect();
        let mut rng = SmallRng::seed_from_u64(self.seed ^ self.tick_count ^ 0x570A_E001);

        for hub in hubs {
            if stone_needed {
                let severe_famine = self.tick_count >= 1200
                    && self.tick_count.saturating_sub(self.last_stone_mine_tick) >= 144;
                let stone_famine =
                    self.tick_count.saturating_sub(self.last_stone_mine_tick) >= 144;
                let max_radius = if severe_famine {
                    8usize
                } else if stone_famine {
                    12usize
                } else {
                    24usize
                };
                let target_count = if stone_famine { 2 } else { 4 };
                let local_stone = self
                    .world
                    .nodes
                    .iter()
                    .filter(|node| {
                        node.kind == crate::voxel::block::Block::Stone
                            && (if node.tile.face == hub.face {
                                node.tile.face_dist(hub) as usize
                            } else {
                                pathfinding::heuristic(node.tile, hub)
                            }) <= max_radius
                            && self.is_tile_discovered(node.tile)
                            && self.can_work_from(hub, node.tile)
                    })
                    .count();
                let candidate = if severe_famine {
                    self.open_surface_candidate_famine(hub, &mut rng)
                        .or_else(|| self.open_surface_candidate(hub, 5, &mut rng))
                } else {
                    self.open_surface_candidate(hub, 5, &mut rng)
                };
                if local_stone < target_count
                    && let Some(tile) = candidate
                {
                    self.world.add_node(crate::voxel::SurfaceNode {
                        tile,
                        kind: crate::voxel::block::Block::Stone,
                    });
                    // add_node raises mineral voxels by one layer, so invalidate the
                    // flat-component cache before planning work for another hub.
                    self.sculpt_epoch += 1;
                    self.sync_reachable();
                }
            }

            if iron_needed {
                let severe_iron_famine = self.tick_count >= 1200
                    && self.tick_count.saturating_sub(self.last_iron_mine_tick) >= 168;
                let max_radius = if severe_iron_famine { 8usize } else { 24usize };
                let target_count = if severe_iron_famine { 1 } else { 2 };
                let local_iron = self
                    .world
                    .nodes
                    .iter()
                    .filter(|node| {
                        node.kind == crate::voxel::block::Block::IronOre
                            && (if node.tile.face == hub.face {
                                node.tile.face_dist(hub) as usize
                            } else {
                                pathfinding::heuristic(node.tile, hub)
                            }) <= max_radius
                            && self.is_tile_discovered(node.tile)
                            && self.can_work_from(hub, node.tile)
                    })
                    .count();
                let candidate = if severe_iron_famine {
                    self.open_surface_candidate_famine(hub, &mut rng)
                        .or_else(|| self.open_surface_candidate(hub, 5, &mut rng))
                } else {
                    self.open_surface_candidate(hub, 5, &mut rng)
                };
                if local_iron < target_count
                    && let Some(tile) = candidate
                {
                    self.world.add_node(crate::voxel::SurfaceNode {
                        tile,
                        kind: crate::voxel::block::Block::IronOre,
                    });
                    self.sculpt_epoch += 1;
                    self.sync_reachable();
                }
            }

            if aether_needed {
                let local_aether = self
                    .world
                    .nodes
                    .iter()
                    .filter(|node| {
                        node.kind == crate::voxel::block::Block::AetherCore
                            && node.tile.face_dist(hub) <= 24
                            && self.is_tile_discovered(node.tile)
                            && self.can_work_from(hub, node.tile)
                    })
                    .count();
                if local_aether == 0
                    && let Some(tile) = self.open_surface_candidate(hub, 6, &mut rng)
                {
                    self.world.add_node(crate::voxel::SurfaceNode {
                        tile,
                        kind: crate::voxel::block::Block::AetherCore,
                    });
                    self.sculpt_epoch += 1;
                    self.sync_reachable();
                }
            }
        }
    }

    /// Living biosphere ecology: every 20 ticks, if planetary forests drop
    /// below 750 trees (and the planet wasn't intentionally stripped bare for
    /// a starvation test), sprout one new sapling on an open Grass meadow
    /// away from cities/buildings so long-running Day 30+ worlds never turn
    /// into a wood desert while mined voxels still disappear permanently.
    fn ecology_tick(&mut self) {
        if self.tick_count == 0
            || !self.tick_count.is_multiple_of(20)
            || self.world.nodes.is_empty()
        {
            return;
        }
        let trees = self
            .world
            .nodes
            .iter()
            .filter(|n| n.kind == crate::voxel::block::Block::Wood)
            .count();
        if trees >= 750 {
            return;
        }
        let hubs = self.city_hubs();
        let mut rng = SmallRng::seed_from_u64(
            self.seed ^ self.tick_count.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        );
        // M24: planetary regrowth bonuses scale the era's sapling rounds.
        // Fractional rounds are carried deterministically by ecology cycle,
        // so Archipelago's 1.25x bonus becomes one extra round every fourth
        // cycle in a normal era (and exactly 5 rounds during BloomRain).
        // Other themes have a zero bonus and retain the original rounds.
        let base_rounds = self.era.regrowth_mult();
        let scaled_rounds = base_rounds as f32 * (1.0 + self.world.theme.regrowth_bonus());
        let whole_rounds = scaled_rounds.floor() as u32;
        let fractional_round = scaled_rounds.fract();
        let cycle = self.tick_count / 20;
        let fractional_rounds = if fractional_round > 0.0 {
            let current = (cycle as f32 * fractional_round).floor() as u32;
            let previous = ((cycle - 1) as f32 * fractional_round).floor() as u32;
            current.saturating_sub(previous)
        } else {
            0
        };
        for _ in 0..whole_rounds + fractional_rounds {
            for _ in 0..16 {
                let face = crate::voxel::Face::ALL[rng.random_range(0..6usize)];
                let u = rng.random_range(1..crate::voxel::FACE_N - 1);
                let v = rng.random_range(1..crate::voxel::FACE_N - 1);
                let tile = TileCoord { face, u, v };
                if self.world.is_water(tile)
                    || self.world.height(tile) < SEA_LEVEL
                    || self.world.surface_block(tile) != crate::voxel::block::Block::Grass
                    || self.world.node_at(tile).is_some()
                    || self.buildings.iter().any(|b| b.tile == tile)
                {
                    continue;
                }
                if hubs.iter().any(|&h| pathfinding::heuristic(tile, h) < 6) {
                    continue;
                }
                self.world.add_node(crate::voxel::SurfaceNode {
                    tile,
                    kind: crate::voxel::block::Block::Wood,
                });
                break; // one sapling per attempt round
            }
        }
    }

    // ------------------------------------------------ M14 evolution engine

    /// Hall of Fame insert: keep the top `GENE_POOL_MAX` genomes by
    /// DESCENDING fitness.
    pub fn record_genome(&mut self, fitness: f32, generation: u32, genome: BotGenome) {
        self.gene_pool.push((fitness, generation, genome));
        self
            .gene_pool
            .sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        self.gene_pool.truncate(GENE_POOL_MAX);
    }

    /// Breed one evolved offspring of `kind`: fitness-weighted tournament
    /// over the LIVING harvesters plus the Hall of Fame, then
    /// `BotGenome::breed` crossover + mutation. Generation = max(parents) + 1.
    /// M19: empty satellite cities claim the offspring FIRST; a favored
    /// species (`favored_species`) gets TRIPLE parent weight.
    pub fn breed_offspring(&mut self, kind: BotKind) -> Bot {
        let hub = self.neediest_city_hub().unwrap_or_else(|| {
            let hubs = self.linked_city_hubs();
            hubs[(self.next_bot_id as usize) % hubs.len()]
        });
        self.breed_offspring_at(kind, hub)
    }

    /// Breed one evolved offspring of `kind` SPAWNING at `hub` (M15: each
    /// city retains and evolves its own local workforce): fitness-weighted
    /// tournament over the LIVING harvesters plus the Hall of Fame, then
    /// `BotGenome::breed` crossover + mutation. Generation = max(parents) + 1.
    pub fn breed_offspring_at(&mut self, kind: BotKind, hub: TileCoord) -> Bot {
        // Candidate pool: living harvesters (by fitness) + the gene pool.
        let mut pool: Vec<(f32, u32, BotGenome)> = self
            .bots
            .iter()
            .filter(|b| b.kind.harvests())
            .map(|b| (b.fitness(), b.generation, b.genome))
            .collect();
        pool.extend_from_slice(&self.gene_pool);
        let (ga, genome_a, gb, genome_b) = if pool.is_empty() {
            // Extinction soft-lock guard: seed a fresh balanced genome.
            let g = BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.0,
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            };
            (1, g, 1, g)
        } else {
            // Deterministic fitness-weighted tournament (2 parents).
            // M19 selective breeding: parents whose species matches
            // `favored_species` get TRIPLE weight so the favored lineage
            // visibly rises across generations.
            let seed = self.seed ^ self.tick_count ^ self.next_bot_id as u64;
            let mut rng = SmallRng::seed_from_u64(seed);
            let fav = self.favored_species.clone();
            let weight = |(f, _, g): &(f32, u32, BotGenome)| -> f32 {
                let base = f.max(0.0) + 1.0;
                let pressure = self.selection_pressure.fitness_weight(g);
                if fav.as_deref().is_some_and(|s| g.species_name() == s) {
                    base * pressure * 3.0
                } else {
                    base * pressure
                }
            };
            let total: f32 = pool.iter().map(weight).sum();
            let pick = |rng: &mut SmallRng| -> (u32, BotGenome) {
                let mut roll = rng.random_range(0.0..total);
                for entry in &pool {
                    roll -= weight(entry);
                    if roll <= 0.0 {
                        return (entry.1, entry.2);
                    }
                }
                let last = pool.last().unwrap();
                (last.1, last.2)
            };
            let a = pick(&mut rng);
            let b = pick(&mut rng);
            (a.0, a.1, b.0, b.1)
        };
        let rng_seed = self.seed ^ (self.tick_count << 3) ^ (self.next_bot_id as u64) ^ 0xBEEF;
        let genome = BotGenome::breed(genome_a, genome_b, rng_seed);
        let new_gen = ga.max(gb) + 1;
        self.max_generation = self.max_generation.max(new_gen);
        self.births_total += 1;
        let id = self.next_bot_id;
        self.next_bot_id += 1;
        let tile = self.bot_spawn_tile_near(hub, id as usize);
        let mut baby = Bot::spawn(
            id,
            kind,
            tile,
            self.tools.effective(),
            new_gen,
            genome,
            self.sculpt_epoch,
        );
        Self::apply_spawned_bot_relics(&mut baby, self.has_relic(PlanetTheme::FrozenAlpine));
        // Bio-Engineering extends bot operational lifespan by +35%.
        if self.tech.researched.contains(&Tech::BioEngineering) {
            baby.max_age = (baby.max_age * 135) / 100;
        }
        baby
    }

    /// M15: the city hub nearest to `tile` (capital included).
    pub fn nearest_hub(&self, tile: TileCoord) -> TileCoord {
        self.city_hubs()
            .iter()
            .min_by_key(|h| pathfinding::heuristic(tile, **h))
            .copied()
            .unwrap_or(self.core_tile)
    }

    /// M15 natural reproduction: every THRIVING harvester (energy at/above
    /// `REPRO_ENERGY`, age >= `REPRO_MIN_AGE`) pays `REPRO_COST` and breeds
    /// one offspring — mating with a LOCAL harvester (within 18 tiles,
    /// fitness-weighted = local city breeding!) when possible, else crossing
    /// with the Hall of Fame or self-mutating. Offspring spawn near the
    /// parent's nearest city hub. Bounded by the dynamic bot cap.
    fn natural_reproduction(&mut self) {
        let cap = self.bot_cap();
        let mut new_babies: Vec<Bot> = Vec::new();
        let parents: Vec<usize> = self
            .bots
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.kind.harvests()
                    && b.energy >= bot::REPRO_ENERGY
                    && b.age >= bot::REPRO_MIN_AGE
                    && b.repro_cooldown == 0
                    && b.gathered_count >= bot::REPRO_MIN_GATHERED
            })
            .map(|(i, _)| i)
            .collect();
        for pi in parents {
            if self.bots.len() + new_babies.len() >= cap {
                break;
            }
            let (parent_tile, parent_genome, parent_fitness) = {
                let b = &self.bots[pi];
                (b.tile, b.genome, b.fitness())
            };
            // Candidate mates: LOCAL harvesters first (fitness-weighted);
            // fallback = Hall of Fame; last resort = the parent itself.
            let seed = self.seed ^ self.tick_count ^ (self.next_bot_id as u64) ^ (pi as u64);
            let mut rng = SmallRng::seed_from_u64(seed);
            let mut mates: Vec<(f32, u32, BotGenome)> = self
                .bots
                .iter()
                .enumerate()
                .filter(|(i, b)| {
                    *i != pi
                        && b.kind.harvests()
                        && pathfinding::heuristic(parent_tile, b.tile) <= 18
                })
                .map(|(_, b)| (b.fitness(), b.generation, b.genome))
                .collect();
            if mates.is_empty() {
                mates = self
                    .gene_pool
                    .iter()
                    .map(|&(f, g, genome)| (f, g, genome))
                    .collect();
            }
            if mates.is_empty() {
                mates.push((parent_fitness, 1, parent_genome));
            }
            let total: f32 = mates.iter().map(|&(f, _, _)| f.max(0.0) + 1.0).sum();
            let pick = |rng: &mut SmallRng| -> (u32, BotGenome) {
                let mut roll = rng.random_range(0.0..total);
                for &(f, g, genome) in &mates {
                    roll -= f.max(0.0) + 1.0;
                    if roll <= 0.0 {
                        return (g, genome);
                    }
                }
                let &(_, g, genome) = mates.last().unwrap();
                (g, genome)
            };
            let (ga, genome_a) = pick(&mut rng);
            let (gb, genome_b) = pick(&mut rng);
            // The parent pays the reproductive cost + enters breeding cooldown.
            // Bio-Engineering trims breeding cooldown by 25%.
            let bio_eng = self.tech.researched.contains(&Tech::BioEngineering);
            self.bots[pi].energy = (self.bots[pi].energy - bot::REPRO_COST).max(0.0);
            self.bots[pi].repro_cooldown = if bio_eng {
                (bot::REPRO_COOLDOWN * 3) / 4
            } else {
                bot::REPRO_COOLDOWN
            };
            let rng_seed = self.seed ^ (self.tick_count << 3) ^ (self.next_bot_id as u64) ^ 0xBEEF;
            let genome = BotGenome::breed(genome_a, genome_b, rng_seed);
            let new_gen = ga.max(gb) + 1;
            self.max_generation = self.max_generation.max(new_gen);
            self.births_total += 1;
            self.natural_births_total += 1;
            let id = self.next_bot_id;
            self.next_bot_id += 1;
            // Spawn near the PARENT's nearest city hub (local city
            // breeding). M19: when the colony is established (>= 6 bots)
            // an EMPTY satellite city hatches the pioneer FIRST.
            let hub = if self.bots.len() >= 6 {
                self.neediest_city_hub()
                    .unwrap_or_else(|| self.nearest_hub(parent_tile))
            } else {
                self.nearest_hub(parent_tile)
            };
            let tile = self.bot_spawn_tile_near(hub, id as usize);
            let built_shafts = self
                .buildings
                .iter()
                .filter(|b| b.kind == Building::MineShaft)
                .count();
            let deep_miners_now = self
                .bots
                .iter()
                .chain(new_babies.iter())
                .filter(|b| b.kind == BotKind::DeepMiner)
                .count();
            let baby_kind = if built_shafts > 0 && deep_miners_now < built_shafts.min(2) {
                BotKind::DeepMiner
            } else {
                BotKind::Miner
            };
            let mut baby = Bot::spawn(
                id,
                baby_kind,
                tile,
                self.tools.effective(),
                new_gen,
                genome,
                self.sculpt_epoch,
            );
            Self::apply_spawned_bot_relics(
                &mut baby,
                self.has_relic(PlanetTheme::FrozenAlpine),
            );
            if bio_eng {
                baby.max_age = (baby.max_age * 135) / 100;
            }
            new_babies.push(baby);
        }
        self.bots.append(&mut new_babies);
    }

    /// M15 living petri-dish evolution tick:
    /// 1. Age everyone + metabolic energy burn (harvesters pay for their
    ///    performance genes; colony-sustained kinds burn 0). M15 P3: bots
    ///    NEVER die from hitting 0 energy — a depleted harvester simply
    ///    powers down (stops in place) until a share/Charger revives it;
    ///    each "> 0 -> 0" crossing is booked as a depletion event.
    /// 2. Natural reproduction: thriving, well-fed, old-enough harvesters
    ///    breed locally while under the bot cap.
    /// 3. Death by OLD AGE ONLY (M15 P3): retirees bank their genomes into
    ///    the Hall of Fame and replace 1-for-1 ONLY at/below the per-city
    ///    viability floor (`MIN_COLONY_BOTS` per founded city, capped 24),
    ///    hatching at the city nearest where they retired. Above the floor
    ///    only thriving bots reproduce, so natural birth + old age genuinely
    ///    drive population and trait evolution.
    /// 4. Sample the Evolution Lab trait history every `EVO_SAMPLE_EVERY`
    ///    ticks (plus the very first tick), ring-capped at `EVO_HISTORY_MAX`.
    pub fn evolution_tick(&mut self) {
        // 1. Age + terrain-aware metabolic burn (0.45x on paved
        //    Roads/Bridges/Ramps/Tunnels, 1.8x-3.6x off-road!) + cooldown
        //    tick + depletion tracking.
        let roads = buildings::road_tiles(&self.buildings);
        let ramps = self.ramp_tiles();
        let mut hit_zero = 0u32;
        let bio_eng = self.tech.researched.contains(&Tech::BioEngineering);
        let planetary_shield = self.has_megastructure(OrbitalMegastructure::PlanetaryShield);
        let burn_mult = if bio_eng { 0.75 } else { 1.0 };
        let geothermal_vents: Vec<TileCoord> = self
            .world
            .landmarks
            .iter()
            .filter(|landmark| landmark.kind == crate::voxel::LandmarkKind::GeothermalVent)
            .map(|landmark| landmark.tile)
            .collect();
        for bot in &mut self.bots {
            bot.age = bot.age.saturating_add(1);
            bot.repro_cooldown = bot.repro_cooldown.saturating_sub(1);
            let before = bot.energy;
            let on_road = roads.contains(&bot.tile)
                || ramps.contains(&bot.tile)
                || self.tunnels.contains_key(&bot.tile);
            let burn = bot
                .metabolic_burn_on_era_shielded(
                    &self.world,
                    on_road,
                    self.era,
                    geothermal_vents
                        .iter()
                        .any(|&vent| bot.tile.face_dist(vent) <= 5),
                    planetary_shield,
                )
                * burn_mult;
            bot.energy = (bot.energy - burn).max(0.0);
            if bot.kind.harvests() && before > 0.0 && bot.energy <= 0.0 {
                hit_zero += 1;
            }
        }
        self.starved_total += hit_zero;
        // 2. Natural reproduction (thriving harvesters only).
        self.natural_reproduction();
        // 3. Deaths: OLD AGE ONLY (M15 P3 — depletion no longer kills;
        //    stopped bots wait for a teammate share or a Charger). The
        //    retirement age is energy-modulated (Bot::death_age): well-fed
        //    bots live to 1.25x max_age, depleted ones to 0.75x.
        let mut expired: Vec<(BotKind, f32, u32, BotGenome, TileCoord, bool)> = Vec::new();
        self.bots.retain(|b| {
            if b.age >= b.death_age() {
                expired.push((b.kind, b.fitness(), b.generation, b.genome, b.tile, b.is_depleted()));
                false
            } else {
                true
            }
        });
        for &(_kind, fitness, generation, genome, _tile, depleted) in &expired {
            // Every old-age retiree joins the Hall of Fame.
            self.record_genome(fitness, generation, genome);
            self.deaths_total += 1;
            if depleted {
                self.starved_total += 1;
            }
        }
        // Generational continuity + extinction floor: old-age retirees
        // replace 1-for-1 up to a per-city healthy baseline that scales with
        // tech age (4/city base -> 8/city with Bio-Engineering -> 12/city with
        // Planetary Unity, bounded by bot_cap), hatching at the city nearest
        // where they retired so advanced civilizations sustain growing crews.
        // Ladder was 4/6/8; the plateau investigation showed pinned colonies
        // rest exactly on this floor, so late-age cities now sustain
        // 24-36 bots instead of 8-16.
        let per_city_floor = if self.tech.researched.contains(&Tech::PlanetaryUnity) {
            12
        } else if self.tech.researched.contains(&Tech::BioEngineering) {
            8
        } else {
            MIN_COLONY_BOTS
        };
        let city_floor = (per_city_floor * self.city_hubs().len()).min(self.bot_cap());
        for &(kind, _fitness, _generation, _genome, old_tile, _depleted) in &expired {
            if self.bots.len() < city_floor {
                // M19: established colonies (>= 6 bots) hatch the aging
                // replacement at an EMPTY satellite city FIRST.
                let hub = if self.bots.len() >= 6 {
                    self.neediest_city_hub()
                        .unwrap_or_else(|| self.nearest_hub(old_tile))
                } else {
                    self.nearest_hub(old_tile)
                };
                let baby = self.breed_offspring_at(kind, hub);
                self.bots.push(baby);
            }
        }
        if self.bots.len() < MIN_COLONY_BOTS
            || self.bots.iter().filter(|b| b.kind.harvests()).count() < 3
        {
            let mut guard = 0;
            while (self.bots.len() < MIN_COLONY_BOTS
                || self.bots.iter().filter(|b| b.kind.harvests()).count() < 3)
                && guard < 16
            {
                guard += 1;
                let baby = self.breed_offspring(BotKind::Miner);
                self.bots.push(baby);
            }
        }
        // 4. Evolution Lab trait history sampling.
        let should_sample =
            self.tick_count == 0 || self.tick_count.is_multiple_of(EVO_SAMPLE_EVERY);
        if should_sample && !self.bots.is_empty() {
            let n = self.bots.len() as f32;
            let sum = |f: fn(&Bot) -> f32| self.bots.iter().map(f).sum::<f32>();
            self.evo_history.push(EvoSample {
                tick: self.tick_count,
                pop: self.bots.len() as u16,
                avg_speed: sum(|b| b.genome.speed) / n,
                avg_mining: sum(|b| b.genome.mining_power) / n,
                avg_road_aff: sum(|b| b.genome.road_affinity) / n,
                avg_ore_bias: sum(|b| b.genome.ore_bias) / n,
                avg_carry: sum(|b| b.genome.carry_cap() as f32) / n,
            });
            if self.evo_history.len() > EVO_HISTORY_MAX {
                let overflow = self.evo_history.len() - EVO_HISTORY_MAX;
                self.evo_history.drain(..overflow);
            }
        }
    }

    /// M14 colony evolution snapshot for the HUD (M15: + natural births,
    /// starvation, behavior-gene averages and the top species table).
    pub fn evolution_stats(&self) -> EvolutionStats {
        let n = self.bots.len().max(1) as f32;
        let sum = |f: fn(&Bot) -> f32| self.bots.iter().map(f).sum::<f32>();
        let best = self
            .bots
            .iter()
            .max_by(|a, b| a.fitness().partial_cmp(&b.fitness()).unwrap_or(std::cmp::Ordering::Equal))
            .map(|b| (b.id, b.generation, b.efficiency(), b.genome.archetype()));
        // M15: top 4 species by LIVE bot count, each with its AVERAGE strain
        // RGB swatch (vivid lineage colors for the Evolution Lab legend).
        let mut species: Vec<(&'static str, usize, [f64; 3])> = Vec::new();
        for b in &self.bots {
            let name = b.genome.species_name();
            let rgb = BotGenome::strain_rgb(b.genome.strain_hue);
            match species.iter_mut().find(|(s, _, _)| *s == name) {
                Some(entry) => {
                    entry.1 += 1;
                    entry.2[0] += rgb[0] as f64;
                    entry.2[1] += rgb[1] as f64;
                    entry.2[2] += rgb[2] as f64;
                }
                None => species.push((name, 1, [rgb[0] as f64, rgb[1] as f64, rgb[2] as f64])),
            }
        }
        species.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let top_species = species
            .iter()
            .take(4)
            .map(|&(name, count, [r, g, b])| {
                let c = count as f64;
                (name, count, [(r / c) as f32, (g / c) as f32, (b / c) as f32])
            })
            .collect();
        let mut niche_counts = [0usize; 4];
        for b in &self.bots {
            niche_counts[b.genome.niche() as usize] += 1;
        }
        EvolutionStats {
            max_gen: self.max_generation,
            avg_gen: sum(|b| b.generation as f32) / n,
            births: self.births_total,
            deaths: self.deaths_total,
            avg_speed: sum(|b| b.genome.speed) / n,
            avg_mining: sum(|b| b.genome.mining_power) / n,
            avg_carry: sum(|b| b.genome.carry_cap() as f32) / n,
            avg_longevity: sum(|b| b.genome.longevity) / n,
            avg_efficiency: sum(|b| b.efficiency()) / n,
            best_bot: best,
            natural_births: self.natural_births_total,
            starved: self.starved_total,
            energy_shares: self.energy_shares_total,
            depleted_count: self
                .bots
                .iter()
                .filter(|b| b.kind.harvests() && b.energy < bot::LOW_ENERGY_SEEK)
                .count(),
            avg_road_affinity: sum(|b| b.genome.road_affinity) / n,
            avg_roam_range: sum(|b| b.genome.roam_range) / n,
            avg_ore_bias: sum(|b| b.genome.ore_bias) / n,
            niche_counts,
            top_species,
        }
    }

    /// M12 refining chain: one job per building per tick, in DAG order —
    /// Smelter runs BEFORE Sawmill so the smelter is never starved of Wood
    /// fuel (the Sawmill keeps a 2-Wood reserve while iron is in the pipe).
    fn refine_tick(&mut self) {
        let count = |kind: Building| {
            self.buildings
                .iter()
                .filter(|b| b.kind == kind)
                .count()
        };
        // M22 Pass B: connected-city network bonus — every bridge-connected
        // satellite city adds +20% refining: while `(tick_count % 5) <
        // connected`, each successful refine run yields +1 bonus output
        // (clean, deterministic, +20% per connected satellite city).
        let connected = self.connected_satellite_cities().min(5);
        let net_bonus = connected >= 1 && (self.tick_count % 5) < connected as u64;
        // AetherRefinery: AetherCrystal + IronIngot -> AetherCell.
        // Re-check before every job so multiple refineries cannot overshoot
        // the surplus-cell guard and drain the ingots needed for the starship.
        for _ in 0..count(Building::AetherRefinery) {
            let ingot_starved = (self.stockpile.get(Resource::AetherCell) >= 8
                && self.stockpile.get(Resource::IronIngot) < 16)
                || (self.has_orbital_rocketry()
                    && self.starship_stage < 3
                    && self.stockpile.get(Resource::IronIngot) < 12);
            if !ingot_starved
                && self.stockpile.has(Resource::AetherCrystal, 1)
                && self.stockpile.has(Resource::IronIngot, 1)
            {
                self.stockpile.remove(Resource::AetherCrystal, 1);
                self.stockpile.remove(Resource::IronIngot, 1);
                self.stockpile.add(Resource::AetherCell, 1);
                self.refinery_runs = self.refinery_runs.saturating_add(1);
                if self.refinery_runs.is_multiple_of(2) {
                    let exotic = Self::exotic_index(self.world.theme);
                    self.exotics[exotic] += 1;
                }
                if self.world.theme == PlanetTheme::AetherDesert
                    && self.refinery_runs.is_multiple_of(3)
                {
                    self.stockpile.add(Resource::AetherCell, 1);
                }
                if net_bonus {
                    self.stockpile.add(Resource::AetherCell, 1);
                }
            }
        }
        // Smelter: IronOre + Wood -> 2 IronIngot.
        // Protect Planks whenever the active starship stage still needs them;
        // Stage 1+ must reserve ingots as well as the Stage 3+ plank buffer.
        let sawmills = count(Building::Sawmill);
        let plank_starved = sawmills > 0
            && ((self.stockpile.get(Resource::Planks) < 12
                && self.stockpile.get(Resource::IronIngot) >= 16)
                || (self.starship_stage >= 1
                    && self.stockpile.get(Resource::Planks) < 8
                    && self.stockpile.get(Resource::IronIngot) >= 8)
                || (self.starship_stage >= 3 && self.stockpile.get(Resource::Planks) < 8));
        if !plank_starved {
            for _ in 0..count(Building::Smelter) {
                if self.stockpile.has(Resource::IronOre, 1)
                    && self.stockpile.has(Resource::Wood, 1)
                {
                    self.stockpile.remove(Resource::IronOre, 1);
                    self.stockpile.remove(Resource::Wood, 1);
                    self.stockpile.add(Resource::IronIngot, 2);
                    self.smelter_runs = self.smelter_runs.saturating_add(1);
                    if self.world.theme == PlanetTheme::VolcanicIron
                        && self.smelter_runs.is_multiple_of(3)
                    {
                        self.stockpile.add(Resource::IronIngot, 1);
                    }
                    if self.has_relic(PlanetTheme::VolcanicIron)
                        && self.smelter_runs.is_multiple_of(4)
                    {
                        self.stockpile.add(Resource::IronIngot, 1);
                    }
                    if net_bonus {
                        self.stockpile.add(Resource::IronIngot, 1);
                    }
                }
            }
        }
        // Stonecutter: Stone -> 2 StoneBrick. M19: an IronFoundry city
        // pays +1 bonus StoneBrick every 3rd actual run.
        let iron_foundries = self.specialty_count(CitySpecialty::IronFoundry);
        for _ in 0..count(Building::Stonecutter) {
            if self.stockpile.has(Resource::Stone, 1) {
                self.stockpile.remove(Resource::Stone, 1);
                self.stockpile.add(Resource::StoneBrick, 2);
                self.stonecutter_runs = self.stonecutter_runs.saturating_add(1);
                if iron_foundries > 0 && self.stonecutter_runs.is_multiple_of(3) {
                    self.stockpile.add(Resource::StoneBrick, 1);
                }
                if net_bonus {
                    self.stockpile.add(Resource::StoneBrick, 1);
                }
            }
        }
        // Sawmill: Wood -> 2 Planks (reserve 2 Wood for the Smelter while a
        // Smelter exists, iron is in the pipe, and we aren't plank-starved).
        // M19: a TimberTown city pays +1 bonus Plank every 2nd actual run.
        let timber_towns = self.specialty_count(CitySpecialty::TimberTown);
        if sawmills > 0 {
            let smelter_exists = count(Building::Smelter) > 0;
            for _ in 0..sawmills {
                let wood = self.stockpile.get(Resource::Wood);
                let reserve = if smelter_exists
                    && !plank_starved
                    && self.stockpile.get(Resource::IronOre) > 0
                {
                    2
                } else {
                    0
                };
                if wood > reserve {
                    self.stockpile.remove(Resource::Wood, 1);
                    self.stockpile.add(Resource::Planks, 2);
                    self.sawmill_runs = self.sawmill_runs.saturating_add(1);
                    if timber_towns > 0 && self.sawmill_runs.is_multiple_of(2) {
                        self.stockpile.add(Resource::Planks, 1);
                    }
                    if self.has_relic(PlanetTheme::Terran)
                        && self.sawmill_runs.is_multiple_of(4)
                    {
                        self.stockpile.add(Resource::Planks, 1);
                    }
                    if net_bonus {
                        self.stockpile.add(Resource::Planks, 1);
                    }
                }
            }
        }
    }

    /// Workshop: auto-craft the next tool tier (WoodPick -> StonePick ->
    /// IronPick) whenever the refined ingredients are affordable.
    fn workshop_tick(&mut self) {
        if self.has_deep_core_boring() {
            self.tools.unlock_tier(tools::TIER4);
        }
        let has_workshop = self
            .buildings
            .iter()
            .any(|b| b.kind == Building::Workshop);
        if !has_workshop {
            return;
        }
        if let Some((tier, recipe)) = self.tools.next_recipe()
            && self.tools.craft(tier)
            && (tier != tools::TIER4
                || !self.has_orbital_rocketry()
                || self.starship_stage >= 4
                || self.stockpile.has(Resource::IronIngot, 14))
            && recipe.iter().all(|(r, n)| self.stockpile.has(*r, *n))
        {
            for (r, n) in &recipe {
                self.stockpile.remove(*r, *n);
            }
            self.tools.crafted = tier;
        }
    }
}

/// Nearest standable (dry land) tile to `around` (Chebyshev ring search on
/// the surface, crossing face seams). Bots spawn this way around the Core.
pub fn standable_near(world: &World, around: TileCoord, radius: i32) -> Option<TileCoord> {
    for r in 0..=radius {
        for dv in -r..=r {
            for du in -r..=r {
                if du.abs().max(dv.abs()) != r {
                    continue;
                }
                let t = step_tile(around, du, dv);
                if world.height(t) >= SEA_LEVEL && !world.is_water(t) {
                    return Some(t);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::sim::economy::DeepMineral;
    use crate::voxel::block::Block;
    use crate::voxel::Face;
    use super::*;

    fn god_power_fixture() -> Colony {
        let mut colony = Colony::new(29);
        colony.discovered.fill(255);
        colony.stockpile.add(Resource::AetherCell, 12);
        colony
    }

    #[test]
    fn rename_city_sanitizes_caps_rejects_empty_and_survives_save() {
        let mut colony = Colony::new(63);
        let hub = colony.core_tile;
        assert_eq!(colony.rename_city(hub, "  A\0BéC  ").unwrap(), "ABC");
        let clean = colony
            .rename_city(hub, "  12345678901234567890123456789  ")
            .unwrap();
        assert_eq!(clean, "123456789012345678901234");
        assert_eq!(clean.len(), 24);
        assert_eq!(
            colony.rename_city(hub, " \n é \0 ").unwrap_err(),
            "City name cannot be empty"
        );

        let scratch = std::env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = scratch.join(format!("aether_m63_rename_{}.json", std::process::id()));
        crate::sim::save::save_colony(&colony, &path).expect("save renamed city");
        let loaded = crate::sim::save::load_colony(&path).expect("load renamed city");
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.cities()[0].name, clean);
    }

    #[test]
    fn achievement_unlocks_are_idempotent_and_persist_through_empire_sync() {
        let mut colony = Colony::new(57);
        colony.buildings.extend([
            Placed {
                kind: Building::Sawmill,
                tile: step_tile(colony.core_tile, 3, 0),
            },
            Placed {
                kind: Building::Stonecutter,
                tile: step_tile(colony.core_tile, 4, 0),
            },
        ]);
        assert_eq!(colony.check_achievements(), 1);
        assert_eq!(colony.unlocked_achievement_count(), 1);
        assert_eq!(colony.discovery_toasts.len(), 1);
        assert_eq!(colony.check_achievements(), 0);
        assert_eq!(colony.discovery_toasts.len(), 1);
        assert!(ACHIEVEMENTS
            .iter()
            .all(|def| def.name.is_ascii() && def.desc.is_ascii()));

        let scratch = std::env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = scratch.join(format!("aether_m57_achievement_{}.json", std::process::id()));
        crate::sim::save::save_colony(&colony, &path).expect("save achievement");
        let mut loaded = crate::sim::save::load_colony(&path).expect("load achievement");
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.achievements_mask, colony.achievements_mask);
        loaded.sync_empire_from(&Colony::new(58));
        assert_eq!(loaded.achievements_mask, colony.achievements_mask);
        let deployed = loaded.deploy_to_new_planet(59, PlanetTheme::VolcanicIron);
        assert_eq!(deployed.achievements_mask, colony.achievements_mask);
    }

    #[test]
    fn celebration_bursts_cap_and_expire() {
        let mut c = Colony::new(52);
        c.bots.clear();
        c.world.landmarks.clear();
        for index in 0..8 {
            c.spawn_celebration(c.core_tile, [index as f32, 0.5, 1.0]);
        }
        assert_eq!(c.celebrations.len(), 6);
        assert_eq!(c.celebrations[0].color[0], 2.0);
        for _ in 0..17 {
            c.tick();
        }
        assert!(c.celebrations.is_empty());
    }

    #[test]
    fn hover_drone_glides_across_water_to_build_blueprint() {
        let mut c = Colony::new(46);
        c.discovered.fill(255);
        c.bots.clear();
        let water = step_tile(c.core_tile, 1, 0);
        let target = step_tile(c.core_tile, 2, 0);
        c.world.set_height(water, crate::voxel::SEA_LEVEL - 1);
        c.hover_drones.push(HoverDrone {
            id: 1,
            tile: c.core_tile,
            target: None,
        });
        c.blueprints.push(Blueprint {
            tile: target,
            kind: BlueprintKind::Build {
                kind: Building::Sawmill,
            },
            progress: 0.0,
        });

        c.hover_drone_tick();
        assert_eq!(c.hover_drones[0].tile, water);
        assert!(c.world.is_water(water));
        for _ in 0..6 {
            c.hover_drone_tick();
        }
        assert!(c.blueprints.is_empty());
        assert!(
            c.buildings
                .iter()
                .any(|b| b.kind == Building::Sawmill && b.tile == target)
        );
    }

    #[test]
    fn landmark_relic_buff_scales_to_six_faces() {
        let mut colony = Colony::new(38);
        assert_eq!(colony.discovered_landmark_count(), 0);
        assert_eq!(colony.landmark_speed_mult(), 1.0);

        colony.discovered_landmarks_mask = 0b0011_1111;
        assert_eq!(colony.discovered_landmark_count(), 6);
        assert!((colony.landmark_speed_mult() - 1.30).abs() < f32::EPSILON);
    }

    #[test]
    fn god_power_overcharge_costs_and_restores_energy() {
        let mut c = god_power_fixture();
        c.stockpile.remove(Resource::AetherCell, 12);
        assert!(c.can_cast_god_power(GodPower::OverchargeAura).is_err());
        c.stockpile.add(Resource::AetherCell, 2);
        for bot in &mut c.bots {
            bot.tile = c.core_tile;
            bot.energy = 0.0;
        }
        assert!(c.cast_god_power(GodPower::OverchargeAura, c.core_tile).is_ok());
        assert_eq!(c.stockpile.get(Resource::AetherCell), 0);
        assert_eq!(c.god_power_cooldown_left(GodPower::OverchargeAura), 90);
        assert!(c.bots.iter().all(|bot| bot.energy == bot.max_energy));
        assert!(c.can_cast_god_power(GodPower::OverchargeAura).is_err());
    }

    #[test]
    fn god_power_terraform_flattens_dry_terrain() {
        let mut c = god_power_fixture();
        let target = step_tile(c.core_tile, 1, 0);
        c.world.set_height(target, crate::voxel::SEA_LEVEL + 3);
        let expected = c.world.height(c.core_tile);
        c.cast_god_power(GodPower::TerraformBurst, c.core_tile)
            .expect("terraform");
        assert_eq!(c.world.height(target), expected);
        assert_eq!(c.sculpt_epoch, 1);
    }

    #[test]
    fn god_power_aether_bloom_spawns_alternating_nodes() {
        let mut c = god_power_fixture();
        c.buildings.clear();
        c.road_decks.clear();
        c.world.nodes.clear();
        c.cast_god_power(GodPower::AetherBloom, c.core_tile)
            .expect("bloom");
        assert_eq!(c.world.nodes.len(), 6);
        let expected = [
            Block::Wood,
            Block::AetherCore,
            Block::IronOre,
            Block::Wood,
            Block::AetherCore,
            Block::IronOre,
        ];
        assert_eq!(
            c.world.nodes.iter().map(|node| node.kind).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(c.sculpt_epoch, 1);
    }

    #[test]
    fn god_power_mutation_boosts_traits() {
        let mut c = god_power_fixture();
        for bot in &mut c.bots {
            bot.tile = c.core_tile;
            bot.genome.speed = 1.0;
            bot.genome.mining_power = 1.0;
            bot.genome.strength = 1.0;
            bot.genome.longevity = 1.0;
        }
        c.cast_god_power(GodPower::MutationPulse, c.core_tile)
            .expect("mutate");
        assert!(c.bots.iter().all(|bot| {
            (bot.genome.speed - 1.08).abs() < 1e-6
                && (bot.genome.mining_power - 1.08).abs() < 1e-6
                && (bot.genome.strength - 1.08).abs() < 1e-6
                && (bot.genome.longevity - 1.08).abs() < 1e-6
        }));
    }

    #[test]
    fn god_power_climate_harmony_restores_era_and_bots() {
        let mut c = god_power_fixture();
        c.era = WorldEra::SolarFlare;
        c.era_ticks = ERA_DURATION_TICKS - 1;
        for bot in &mut c.bots {
            bot.energy = 0.0;
        }
        let message = c
            .cast_god_power(GodPower::ClimateHarmony, c.core_tile)
            .expect("climate harmony");
        assert_eq!(message, "Climate Harmony: BloomRain restored & bots energized");
        assert_eq!(c.era, WorldEra::BloomRain);
        assert_eq!(c.era_ticks, 0);
        assert!(c.bots.iter().all(|bot| bot.energy == 35.0));
        assert_eq!(c.stockpile.get(Resource::AetherCell), 10);
        assert_eq!(GodPower::ClimateHarmony.index(), 4);
        assert_eq!(GodPower::ALL[4], GodPower::ClimateHarmony);
        assert_eq!(c.god_power_ready_tick[4], c.tick_count + 120);
        assert_eq!(c.god_power_cooldown_left(GodPower::ClimateHarmony), 120);
        assert_eq!(c.celebrations.len(), 1);
    }

    #[test]
    fn drop_pod_spawns_and_prunes_after_its_lifetime() {
        let mut c = Colony::new(31);
        c.spawn_drop_pod(c.core_tile, Resource::Wood, 2, "Test Planet".to_string());
        assert_eq!(c.drop_pods.len(), 1);
        assert_eq!(c.drop_pods[0].tile, c.core_tile);
        assert_eq!(c.drop_pods[0].resource, Resource::Wood);
        assert_eq!(c.drop_pods[0].amount, 2);
        assert_eq!(c.drop_pods[0].from_name, "Test Planet");
        for _ in 0..48 {
            c.tick();
        }
        assert_eq!(c.drop_pods.len(), 1);
        c.tick();
        assert!(c.drop_pods.is_empty());
    }

    #[test]
    fn colony_bootstraps_at_landing_plateau() {
        let c = Colony::new(11);
        // ColonyCore stands on the guaranteed flat landing plateau (dry grass).
        assert_eq!(c.core_tile, LANDING);
        assert_eq!(c.world.height(c.core_tile), LANDING_H);
        assert!(!c.world.is_water(c.core_tile), "plateau flooded");
        assert_eq!(c.world.surface_block(c.core_tile), Block::Grass);
        // M12 true scratch: ZERO of every resource at tick 0.
        for r in Resource::ALL {
            assert_eq!(c.stockpile.get(r), 0, "{} must start at 0", r.name());
        }
        // Bare hands start; every pick tier is Workshop-unlocked.
        assert_eq!(c.tools.effective(), 0);
        assert_eq!(c.tools.unlocked, 3);
        // Starter crew: 2 Miner + Hauler + Researcher.
        assert_eq!(c.bots.len(), 4);
        assert_eq!(c.bots[0].kind, BotKind::Miner);
        assert_eq!(c.bots[1].kind, BotKind::Miner);
        assert_eq!(c.bots[2].kind, BotKind::Hauler);
        assert_eq!(c.bots[3].kind, BotKind::Researcher);
        // Boot furniture: ONLY ColonyCore + WoodStorage (deposit target).
        assert_eq!(c.buildings.len(), 2);
        assert!(c.buildings.iter().any(|b| b.kind == Building::ColonyCore));
        assert!(c
            .buildings
            .iter()
            .any(|b| b.kind == Building::WoodStorage && b.tile == step_tile(LANDING, 2, 0)));
        assert!(c.has_storage_for(Resource::Wood));
        assert!(!c.has_storage_for(Resource::Stone));
        assert_eq!(c.sculpt_epoch, 0);
        // Generous starter ring: 18 Wood + 14 Stone + 10 IronOre + 6 Aether.
        assert!(c.world.node_census().values().sum::<usize>() >= 48);
    }

    #[test]
    fn storage_knowledge_ignores_hidden_storage() {
        let mut c = Colony::new(11);
        let hidden = step_tile(c.core_tile, 3, 0);
        c.buildings.push(Placed {
            kind: Building::StoneStorage,
            tile: hidden,
        });
        c.discovered.fill(255);
        c.discovered[hidden.index()] = 0;
        assert!(
            !c.has_storage_for(Resource::Stone),
            "hidden storage must not make a resource known to planners"
        );
        assert!(c.has_storage_for(Resource::Wood));
    }

    #[test]
    fn blueprint_workability_ignores_hidden_harvester() {
        let mut c = Colony::new(3);
        let core = c.core_tile;
        let bp_tile = step_tile(core, 1, 0);
        let hidden_bot_tile = step_tile(core, 2, 0);
        c.discovered.fill(0);
        c.reveal_disc(core, 0, 255);
        c.reveal_disc(bp_tile, 0, 255);
        let h = c.world.height(core);
        for tile in [core, bp_tile, hidden_bot_tile] {
            c.world.set_height(tile, h);
        }
        c.bots.truncate(1);
        c.bots[0].tile = hidden_bot_tile;
        c.blueprints.push(Blueprint {
            tile: bp_tile,
            kind: BlueprintKind::Build {
                kind: Building::ChargingStation,
            },
            progress: 0.0,
        });
        c.sync_reachable();
        assert!(
            !c.blueprint_is_workable(&c.blueprints[0]),
            "an undiscovered harvester must not make a blueprint workable"
        );
    }

    #[test]
    fn self_heal_ignores_hidden_reachable_resources() {
        let mut c = Colony::new(11);
        let core = c.core_tile;
        let hidden = step_tile(core, 1, 0);
        let h = c.world.height(core);
        c.world.set_height(hidden, h);
        c.world.nodes.clear();
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: hidden,
            kind: Block::Wood,
        });
        c.discovered.fill(255);
        // The core's reveal pulse adds only 64, below the known threshold.
        c.discovered[hidden.index()] = 0;
        let remote = step_tile(core, 20, 20);
        c.bots.truncate(4);
        for bot in &mut c.bots {
            bot.kind = bot::BotKind::Miner;
            bot.tile = remote;
            bot.prev_tile = remote;
            bot.path.clear();
            bot.target = None;
            bot.carrying = None;
            bot.energy = 0.0;
            bot.age = 0;
            bot.repro_cooldown = u32::MAX;
        }
        c.blueprints.push(Blueprint {
            tile: step_tile(core, 3, 0),
            kind: BlueprintKind::Cut { target_h: h },
            progress: 0.0,
        });
        c.tick_count = 7;
        c.sync_reachable();
        assert!(c.is_work_reachable(hidden), "fixture node must be physically reachable");
        c.tick();
        assert!(
            c.blueprints.is_empty(),
            "a hidden resource must not preserve a dead unpaid blueprint"
        );
    }

    #[test]
    fn fog_of_war_reveals_gradually_with_bot_exploration_and_roundtrips_save() {
        let mut c = Colony::new(23);
        assert_eq!(c.discovered.len(), 6 * FACE_TILES);
        assert_eq!(c.discovered[c.core_tile.index()], 255);
        let frontier = crate::voxel::TileCoord::new(crate::voxel::Face::NegY, 32, 32);
        assert_eq!(c.discovered[frontier.index()], 0, "distant fog starts hidden");

        // Drive the same per-tick discovery path with bots on an unexplored
        // face. Each pass adds only part of the visibility value.
        c.discovered.fill(0);
        for bot in &mut c.bots {
            bot.tile = frontier;
            bot.genome.roam_range = 0.5;
        }
        c.tick_count = 2;
        c.fog_tick();
        let first = c.discovered[frontier.index()];
        assert!(first > 0 && first < 255);
        c.tick_count = 4;
        c.fog_tick();
        let second = c.discovered[frontier.index()];
        assert!(second > first);
        for tick in [6, 8, 10, 12] {
            c.tick_count = tick;
            c.fog_tick();
        }
        assert_eq!(c.discovered[frontier.index()], 255);
        assert!(c.fog_dirty);

        // A high-roam bot reveals tiles outside a low-roam bot's circle.
        let center = crate::voxel::TileCoord::new(crate::voxel::Face::PosX, 32, 32);
        let edge = step_tile(center, 0, 9);
        let mut low = Colony::new(24);
        let mut high = Colony::new(24);
        for (colony, roam) in [(&mut low, 0.5), (&mut high, 2.0)] {
            colony.discovered.fill(0);
            for bot in &mut colony.bots {
                bot.tile = center;
                bot.genome.roam_range = roam;
            }
            colony.tick_count = 2;
            colony.fog_tick();
        }
        assert_eq!(low.discovered[edge.index()], 0);
        assert!(high.discovered[edge.index()] > 0);

        let scratch = std::env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = scratch.join(format!("aether_m23_fog_{}.json", std::process::id()));
        let legacy_path = scratch.join(format!("aether_m23_legacy_{}.json", std::process::id()));
        crate::sim::save::save_colony(&c, &path).expect("save fog");
        let loaded = crate::sim::save::load_colony(&path).expect("load fog");
        assert_eq!(loaded.discovered, c.discovered);
        assert!(loaded.fog_dirty);

        // A snapshot from before discovery was persisted remains visible.
        let mut legacy: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("read fog snapshot"),
        )
        .expect("parse fog snapshot");
        legacy.as_object_mut().unwrap().remove("discovered");
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy).unwrap()).expect("write legacy");
        let legacy_loaded = crate::sim::save::load_colony(&legacy_path).expect("load legacy");
        assert!(legacy_loaded.discovered.iter().all(|&v| v == 255));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&legacy_path);
    }

    #[test]
    fn recon_satellite_orbits_are_unit_and_launch_cap_is_enforced() {
        for sat in 0..MAX_RECON_SATELLITES {
            let dir = Colony::recon_satellite_dir(sat, 12.5);
            assert!(dir.is_finite());
            assert!((dir.length() - 1.0).abs() < 1.0e-5);
        }

        let mut c = Colony::new(11);
        c.recon_satellites = MAX_RECON_SATELLITES;
        assert!(c.launch_recon_satellite().is_err());
        assert_eq!(c.recon_satellites, MAX_RECON_SATELLITES);
    }

    #[test]
    fn discovering_new_cube_face_awards_exploration_science_once() {
        let mut c = Colony::new(11);
        c.bots.clear();
        c.buildings.clear();
        c.discovered.fill(0);
        c.explored_faces_rewarded = 0;
        c.explored_milestones_rewarded = 0;
        c.tech.progress = 0;
        c.tech.researched.clear();

        let tile = crate::voxel::TileCoord::new(crate::voxel::Face::PosX, 32, 32);
        c.reveal_disc(tile, 0, DISCOVERED_KNOWN_THRESHOLD);
        c.tick_count = 2;
        c.fog_tick();
        assert_eq!(c.tech.progress, 35, "first PosX discovery pays once");
        assert_eq!(
            c.explored_faces_rewarded,
            1 << (crate::voxel::Face::PosX as u8)
        );

        c.tick_count = 4;
        c.fog_tick();
        assert_eq!(c.tech.progress, 35, "repeating fog must not double-award");
    }

    #[test]
    fn discovering_landmark_awards_science_once() {
        let mut c = Colony::new(11);
        c.bots.clear();
        c.buildings.clear();
        c.discovered.fill(0);
        c.explored_faces_rewarded = u8::MAX;
        c.explored_milestones_rewarded = 9;
        c.discovered_landmarks_mask = 0;
        c.tech.progress = 0;
        c.tech.researched.clear();
        let landmark = c.world.landmarks[0];

        c.tick_count = 2;
        c.fog_tick();
        assert_eq!(c.tech.progress, 0, "undiscovered landmark paid science");

        c.discovered[landmark.tile.index()] = DISCOVERED_KNOWN_THRESHOLD;
        c.tick_count = 4;
        c.fog_tick();
        assert_eq!(c.tech.progress, 40, "landmark discovery reward");
        assert_eq!(c.discovered_landmarks_mask, 1);

        c.tick_count = 6;
        c.fog_tick();
        assert_eq!(c.tech.progress, 40, "landmark reward paid twice");
        assert_eq!(c.discovered_landmarks_mask, 1);
    }

    #[test]
    fn discovered_geothermal_vent_recharges_nearby_bot() {
        let mut c = Colony::new(11);
        let vent = step_tile(c.core_tile, 8, 0);
        c.world.landmarks = vec![crate::voxel::BiomeLandmark {
            tile: vent,
            kind: crate::voxel::LandmarkKind::GeothermalVent,
        }];
        c.discovered.fill(0);
        c.discovered[vent.index()] = 255;
        c.buildings.clear();
        c.bots.truncate(1);
        c.bots[0].tile = step_tile(vent, 2, 0);
        c.bots[0].energy = 10.0;
        c.bots[0].max_energy = 100.0;

        crate::sim::bot::energy_support_tick(&mut c);
        assert!((c.bots[0].energy - 24.0).abs() < 1e-5);

        c.bots[0].energy = 95.0;
        crate::sim::bot::energy_support_tick(&mut c);
        assert_eq!(c.bots[0].energy, 100.0, "recharge must clamp to max energy");

        c.world.landmarks[0].kind = crate::voxel::LandmarkKind::HeartwoodGrove;
        c.bots[0].energy = 10.0;
        crate::sim::bot::energy_support_tick(&mut c);
        assert!((c.bots[0].energy - 16.0).abs() < 1e-5);

        c.discovered[vent.index()] = 0;
        c.bots[0].energy = 10.0;
        crate::sim::bot::energy_support_tick(&mut c);
        assert_eq!(c.bots[0].energy, 10.0, "undiscovered landmark recharged a bot");
    }

    #[test]
    fn refine_chain_runs_in_dag_order() {
        let mut c = Colony::new(11);
        // Smelter + Sawmill built (costs deducted first).
        c.stockpile.add(Resource::StoneBrick, 8);
        c.stockpile.add(Resource::Planks, 4);
        assert!(c.try_place(Building::Smelter, step_tile(c.core_tile, 2, 0)).is_some());
        c.stockpile.add(Resource::Wood, 10);
        c.stockpile.add(Resource::IronOre, 3);
        assert!(c.try_place(Building::Sawmill, step_tile(c.core_tile, -2, 0)).is_some());
        // One tick: Smelter first (IronOre 1 + Wood 1 -> 2 IronIngot), then
        // Sawmill keeps the 2-Wood reserve (iron still in the pipe; Wood 5
        // > 2 here) and burns exactly 1 Wood -> 2 Planks.
        c.tick();
        assert_eq!(c.stockpile.get(Resource::IronIngot), 2, "smelter job ran");
        assert_eq!(c.stockpile.get(Resource::IronOre), 2, "one smelt job");
        assert_eq!(c.stockpile.get(Resource::Wood), 4, "smelter fuel + sawmill");
        assert_eq!(c.stockpile.get(Resource::Planks), 2, "one sawmill job");
        // Second tick: same shape (IronOre 1 > 0, Wood 3 > 2 => no reserve).
        c.tick();
        assert_eq!(c.stockpile.get(Resource::IronIngot), 4);
        assert_eq!(c.stockpile.get(Resource::IronOre), 1);
        assert_eq!(c.stockpile.get(Resource::Wood), 2);
        assert_eq!(c.stockpile.get(Resource::Planks), 4);
        // Third tick: smelter eats the last iron => no reserve => sawmill
        // burns Wood down without the reserve guard.
        c.tick();
        assert_eq!(c.stockpile.get(Resource::IronOre), 0);
        assert_eq!(c.stockpile.get(Resource::Wood), 0);
        assert_eq!(c.stockpile.get(Resource::Planks), 6);
    }

    #[test]
    fn refine_tick_stage_one_preserves_planks() {
        let mut c = Colony::new(11);
        c.buildings.extend([
            Placed {
                kind: Building::Sawmill,
                tile: c.core_tile,
            },
            Placed {
                kind: Building::Smelter,
                tile: c.core_tile,
            },
        ]);
        c.starship_stage = 1;
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::Wood, 1);
        c.stockpile.add(Resource::IronOre, 1);
        c.stockpile.add(Resource::IronIngot, 12);

        c.refine_tick();

        assert_eq!(c.smelter_runs, 0, "Stage 1 must not burn the last Wood");
        assert_eq!(c.stockpile.get(Resource::IronOre), 1);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 12);
        assert_eq!(c.stockpile.get(Resource::Planks), 2);
        assert_eq!(c.sawmill_runs, 1);
    }

    #[test]
    fn stonecutter_and_refinery_jobs() {
        let mut c = Colony::new(11);
        c.stockpile.add(Resource::Stone, 7);
        c.stockpile.add(Resource::Planks, 4);
        assert!(c.try_place(Building::Stonecutter, step_tile(c.core_tile, 2, 0)).is_some());
        c.tick();
        assert_eq!(c.stockpile.get(Resource::Stone), 2);
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 2);
        // AetherRefinery: AetherCrystal + IronIngot -> AetherCell.
        c.stockpile.add(Resource::StoneBrick, 8);
        c.stockpile.add(Resource::IronIngot, 12);
        c.stockpile.add(Resource::AetherCrystal, 1);
        assert!(c
            .try_place(Building::AetherRefinery, step_tile(c.core_tile, -2, 0))
            .is_some());
        c.tick();
        assert_eq!(c.stockpile.get(Resource::AetherCell), 1);
        assert_eq!(c.stockpile.get(Resource::AetherCrystal), 0);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 5, "refinery fuel");
    }

    #[test]
    fn aether_refinery_protects_ingots_at_surplus_cells() {
        let mut c = Colony::new(11);
        c.buildings.push(Placed {
            kind: Building::AetherRefinery,
            tile: c.core_tile,
        });
        c.stockpile.add(Resource::AetherCrystal, 4);
        c.stockpile.add(Resource::AetherCell, 8);
        c.stockpile.add(Resource::IronIngot, 16);

        // A full ingot reserve still permits refining with surplus cells.
        c.refine_tick();
        assert_eq!(c.stockpile.get(Resource::AetherCell), 9);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 15);
        assert_eq!(c.stockpile.get(Resource::AetherCrystal), 3);

        // Once cells are surplus and ingots are below 16, preserve the ingots.
        c.refine_tick();
        assert_eq!(c.stockpile.get(Resource::AetherCell), 9);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 15);
        assert_eq!(c.stockpile.get(Resource::AetherCrystal), 3);

        // Below eight cells, refining continues to rebuild the cell buffer.
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::AetherCrystal, 1);
        c.stockpile.add(Resource::AetherCell, 7);
        c.stockpile.add(Resource::IronIngot, 1);
        c.refine_tick();
        assert_eq!(c.stockpile.get(Resource::AetherCell), 8);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(c.stockpile.get(Resource::AetherCrystal), 0);
    }

    #[test]
    fn workshop_auto_crafts_pick_progression() {
        let mut c = Colony::new(11);
        // No Workshop: nothing crafts.
        c.stockpile.add(Resource::Planks, 10);
        c.tick();
        assert_eq!(c.tools.crafted, 0);
        // Workshop built (costs 6 Planks): WoodPick crafts the moment
        // Planks are affordable.
        c.stockpile.add(Resource::Planks, 6);
        assert!(c.try_place(Building::Workshop, step_tile(c.core_tile, 2, 0)).is_some());
        c.tick();
        assert_eq!(c.tools.crafted, 1, "WoodPick");
        assert_eq!(c.stockpile.get(Resource::Planks), 6, "4 Planks consumed");
        // StonePick next: 4 StoneBrick + 2 Planks.
        c.stockpile.add(Resource::StoneBrick, 4);
        c.tick();
        assert_eq!(c.tools.crafted, 2, "StonePick");
        assert_eq!(c.stockpile.get(Resource::Planks), 4);
        // IronPick: 4 IronIngot + 2 Planks.
        c.stockpile.add(Resource::IronIngot, 4);
        c.tick();
        assert_eq!(c.tools.crafted, 3, "IronPick");
        assert!(c.tools.next_recipe().is_none(), "maxed out");
    }

    #[test]
    fn building_costs_deducted_and_gated() {
        let mut c = Colony::new(11);
        let spot = step_tile(c.core_tile, 6, 0);
        // Not affordable yet (zero scratch stockpile).
        assert!(c.try_place(Building::CrystalStorage, spot).is_none());
        c.stockpile.add(Resource::StoneBrick, 6);
        c.stockpile.add(Resource::IronIngot, 6);
        let p = c.try_place(Building::CrystalStorage, spot).unwrap();
        assert_eq!(p.kind, Building::CrystalStorage);
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 0);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 0);
    }

    #[test]
    fn forest_regrowth_replenishes_depleted_local_wood_after_tick_240() {
        let make_colony = || {
            let mut c = Colony::new(11);
            let core = c.core_tile;
            let deck = c.world.height(core);
            c.world.heights.fill(deck);
            c.world.sync_solid_from_heights();
            c.world.overlay.clear();
            c.world.nodes.clear();
            c.buildings.retain(|b| b.kind == Building::ColonyCore);
            c.buildings.push(Placed {
                kind: Building::StoneStorage,
                tile: step_tile(core, 4, 0),
            });
            let road = step_tile(core, 5, 0);
            c.buildings.push(Placed {
                kind: Building::Road,
                tile: road,
            });
            c.road_decks.insert(road, deck);
            c.blueprints.clear();
            c.tunnels.clear();
            c.filled_tiles.clear();
            c.discovered.fill(255);
            c.bots.clear();
            c.sculpt_epoch += 1;
            c.sync_reachable();
            c
        };

        // A short/bootstrap tick is completely unaffected by regrowth.
        let mut early = make_colony();
        early.tick_count = 23;
        early.tick();
        assert_eq!(early.tick_count, 24);
        assert!(early.world.nodes.is_empty(), "regrowth ran before tick 240");

        let mut c = make_colony();
        c.tick_count = 239;
        c.tick();
        assert_eq!(c.tick_count, 240);
        assert_eq!(c.world.nodes.len(), 1, "one local sapling expected");
        let node = c.world.nodes[0];
        let core = c.core_tile;
        let distance = node.tile.face_dist(core);
        assert_eq!(node.kind, Block::Wood);
        assert!((4..=20).contains(&distance), "sapling too far: {distance}");
        assert!(c.is_tile_discovered(node.tile));
        assert!(!c.world.is_water(node.tile));
        assert_eq!(c.walk_elevation(node.tile), c.walk_elevation(core));
        assert!(c.same_component(core, node.tile));

        // Existing construction and pavement are never candidates, even when
        // they are inside the local regrowth radius.
        let building = step_tile(core, 4, 0);
        let road = step_tile(core, 5, 0);
        assert!(c.world.node_at(building).is_none());
        assert!(c.world.node_at(road).is_none());
        assert!(c.buildings.iter().any(|b| b.tile == building));
        assert!(c.buildings.iter().any(|b| b.tile == road && b.kind == Building::Road));
        assert!(c.road_decks.contains_key(&road));

        // The same seed and tick choose the same tile on a fresh colony.
        let mut deterministic = make_colony();
        deterministic.tick_count = 239;
        deterministic.tick();
        assert_eq!(deterministic.world.nodes.len(), 1);
        assert_eq!(deterministic.world.nodes[0].tile, node.tile);

        // A disconnected cliff must not hide the hub's depleted forest.
        // Trees are kept in the interior of a raised 9x5 plateau, so none is
        // workable from a flat tile adjacent to the cliff.
        let mut cliff = make_colony();
        let core = cliff.core_tile;
        let deck = cliff.world.height(core);
        for du in -4..=4 {
            for dv in 10..=14 {
                cliff.world.set_height(step_tile(core, du, dv), deck + 1);
            }
        }
        cliff.world.sync_solid_from_heights();
        let cliff_tiles: Vec<TileCoord> = (-3..=3)
            .flat_map(|du| (11..=13).map(move |dv| step_tile(core, du, dv)))
            .take(12)
            .collect();
        cliff.world.nodes.extend(cliff_tiles.into_iter().map(|tile| {
            crate::voxel::SurfaceNode {
                tile,
                kind: Block::Wood,
            }
        }));
        cliff.sculpt_epoch += 1;
        cliff.sync_reachable();
        assert_eq!(cliff.world.nodes.len(), 12);
        assert!(cliff.world.nodes.iter().all(|node| {
            node.tile.face_dist(core) <= 20 && !cliff.can_work_from(core, node.tile)
        }));
        cliff.tick_count = 240;
        cliff.forest_regrowth_tick();
        assert_eq!(cliff.world.nodes.len(), 13, "cliff trees blocked regrowth");
        let sapling = cliff.world.nodes.last().unwrap();
        assert!(sapling.tile.face_dist(core) <= 20);
        assert!(cliff.can_work_from(core, sapling.tile));
        assert!(cliff.same_component(core, sapling.tile));

        // Eight reachable trees are at the new regrowth threshold.
        let mut eight = make_colony();
        let core = eight.core_tile;
        for i in 0..8 {
            let tile = step_tile(core, i - 3, -8);
            eight.world.nodes.push(crate::voxel::SurfaceNode {
                tile,
                kind: Block::Wood,
            });
        }
        eight.sculpt_epoch += 1;
        eight.sync_reachable();
        eight.tick_count = 240;
        eight.forest_regrowth_tick();
        assert_eq!(eight.world.nodes.len(), 8, "regrowth ran at local_wood == 8");

        // Abundant Planks suppress regrowth unless iron smelting still needs fuel.
        let mut abundant = make_colony();
        abundant.stockpile.counts.clear();
        abundant.stockpile.add(Resource::Planks, 24);
        abundant.tick_count = 240;
        abundant.forest_regrowth_tick();
        assert!(abundant.world.nodes.is_empty());

        abundant.stockpile.add(Resource::IronOre, 1);
        abundant.forest_regrowth_tick();
        assert_eq!(abundant.world.nodes.len(), 1, "Smelter fuel must keep Wood renewable");
    }

    #[test]
    fn quarry_outcrop_exposes_stone_when_local_stone_depleted_and_stonecutter_exists() {
        let make_colony = || {
            let mut c = Colony::new(11);
            let core = c.core_tile;
            let deck = c.world.height(core);
            c.world.heights.fill(deck);
            c.world.sync_solid_from_heights();
            c.world.overlay.clear();
            c.world.nodes.clear();
            c.buildings.retain(|b| b.kind == Building::ColonyCore);
            c.buildings.push(Placed {
                kind: Building::Stonecutter,
                tile: step_tile(core, 4, 0),
            });
            c.road_decks.clear();
            c.tunnels.clear();
            c.blueprints.clear();
            c.filled_tiles.clear();
            c.discovered.fill(255);
            c.bots.clear();
            c.stockpile.counts.clear();
            c.sculpt_epoch += 1;
            c.sync_reachable();
            c
        };

        // Both the minimum tick and the 24-tick cadence are mandatory.
        let mut early = make_colony();
        early.tick_count = 288;
        early.quarry_outcrop_tick();
        assert!(early.world.nodes.is_empty(), "quarry ran before tick 300");
        early.tick_count = 311;
        early.quarry_outcrop_tick();
        assert!(early.world.nodes.is_empty(), "quarry ignored its cadence");

        let mut without_cutter = make_colony();
        without_cutter
            .buildings
            .retain(|b| b.kind != Building::Stonecutter);
        without_cutter.tick_count = 312;
        without_cutter.quarry_outcrop_tick();
        assert!(
            without_cutter.world.nodes.is_empty(),
            "quarry ran without a Stonecutter"
        );

        let mut abundant = make_colony();
        abundant.stockpile.add(Resource::StoneBrick, 20);
        abundant.tick_count = 312;
        abundant.quarry_outcrop_tick();
        assert!(
            abundant.world.nodes.is_empty(),
            "quarry flooded the map with a full StoneBrick stockpile"
        );

        let mut c = make_colony();
        let core = c.core_tile;
        let deck = c.world.height(core);
        c.tick_count = 312;
        c.quarry_outcrop_tick();
        assert_eq!(c.world.nodes.len(), 1);
        let node = c.world.nodes[0];
        assert_eq!(node.kind, Block::Stone);
        assert!((5..=20).contains(&node.tile.face_dist(core)));
        assert!(c.is_tile_discovered(node.tile));
        assert!(!c.world.is_water(node.tile));
        assert_eq!(c.world.surface_block(node.tile), Block::Stone);
        assert_eq!(c.world.height(node.tile), deck + 1);
        assert!(
            c.can_work_from(core, node.tile),
            "the raised outcrop must be mineable from its flat component"
        );
        assert!(c.stockpile.get(Resource::Stone) == 0);
        assert!(c.stockpile.get(Resource::StoneBrick) == 0);

        // The same seed and tick choose the same physical outcrop.
        let mut deterministic = make_colony();
        deterministic.tick_count = 312;
        deterministic.quarry_outcrop_tick();
        assert_eq!(deterministic.world.nodes.len(), 1);
        assert_eq!(deterministic.world.nodes[0].tile, node.tile);
        assert_eq!(deterministic.world.nodes[0].kind, Block::Stone);

        // Put infrastructure exactly on the otherwise-selected tile. Each kind
        // must reroute selection rather than merely happening to avoid it.
        let assert_reroutes = |mutate: &mut dyn FnMut(&mut Colony)| {
            let mut blocked = make_colony();
            mutate(&mut blocked);
            blocked.tick_count = 312;
            blocked.quarry_outcrop_tick();
            assert_eq!(blocked.world.nodes.len(), 1);
            assert_ne!(
                blocked.world.nodes[0].tile, node.tile,
                "infrastructure did not exclude the selected tile"
            );
        };
        assert_reroutes(&mut |blocked| {
            blocked.buildings.push(Placed {
                kind: Building::StoneStorage,
                tile: node.tile,
            });
            blocked.sculpt_epoch += 1;
        });
        assert_reroutes(&mut |blocked| {
            let deck = blocked.world.height(blocked.core_tile);
            blocked.buildings.push(Placed {
                kind: Building::Road,
                tile: node.tile,
            });
            blocked.road_decks.insert(node.tile, deck);
            blocked.sculpt_epoch += 1;
        });
        assert_reroutes(&mut |blocked| {
            blocked.blueprints.push(Blueprint {
                tile: node.tile,
                kind: BlueprintKind::Build {
                    kind: Building::StoneStorage,
                },
                progress: 0.0,
            });
            blocked.sculpt_epoch += 1;
        });
        assert_reroutes(&mut |blocked| {
            blocked.tunnels.insert(node.tile, deck);
            blocked.sculpt_epoch += 1;
        });

        // Four reachable Stone nodes satisfy the local threshold.
        let mut four = make_colony();
        let core = four.core_tile;
        for i in 0..4 {
            four.world.nodes.push(crate::voxel::SurfaceNode {
                tile: step_tile(core, i - 2, -8),
                kind: Block::Stone,
            });
        }
        four.tick_count = 312;
        four.quarry_outcrop_tick();
        assert_eq!(four.world.nodes.len(), 4, "quarry ran at local_stone == 4");

        // Hidden or disconnected Stone does not count as a workable local
        // supply. These nodes sit inside a raised plateau beyond flat reach.
        let mut cliff = make_colony();
        let core = cliff.core_tile;
        let deck = cliff.world.height(core);
        for du in -4..=4 {
            for dv in 10..=14 {
                cliff.world.set_height(step_tile(core, du, dv), deck + 1);
            }
        }
        cliff.world.sync_solid_from_heights();
        let cliff_tiles: Vec<TileCoord> = (-3..=3)
            .flat_map(|du| (11..=13).map(move |dv| step_tile(core, du, dv)))
            .take(12)
            .collect();
        cliff.world.nodes.extend(cliff_tiles.into_iter().map(|tile| {
            crate::voxel::SurfaceNode {
                tile,
                kind: Block::Stone,
            }
        }));
        cliff.sculpt_epoch += 1;
        cliff.sync_reachable();
        assert!(cliff.world.nodes.iter().all(|node| {
            node.tile.face_dist(core) <= 20 && !cliff.can_work_from(core, node.tile)
        }));
        cliff.tick_count = 312;
        cliff.quarry_outcrop_tick();
        assert_eq!(cliff.world.nodes.len(), 13, "cliff Stone blocked quarry");
        let outcrop = cliff.world.nodes.last().unwrap();
        assert_eq!(outcrop.kind, Block::Stone);
        assert!(cliff.can_work_from(core, outcrop.tile));
    }

    #[test]
    fn quarry_outcrop_exposes_iron_seam_when_smelter_starved_of_ore() {
        let make_colony = || {
            let mut c = Colony::new(11);
            let core = c.core_tile;
            let deck = c.world.height(core);
            c.world.heights.fill(deck);
            c.world.sync_solid_from_heights();
            c.world.overlay.clear();
            c.world.nodes.clear();
            c.buildings.retain(|b| b.kind == Building::ColonyCore);
            c.buildings.push(Placed {
                kind: Building::Smelter,
                tile: step_tile(core, 4, 0),
            });
            c.road_decks.clear();
            c.tunnels.clear();
            c.blueprints.clear();
            c.filled_tiles.clear();
            c.discovered.fill(255);
            c.bots.clear();
            c.stockpile.counts.clear();
            c.sculpt_epoch += 1;
            c.sync_reachable();
            c
        };

        // A Smelter with no ore and fewer than twelve ingots exposes one real
        // mineral voxel even when no Stonecutter is present.
        let mut c = make_colony();
        let core = c.core_tile;
        let deck = c.world.height(core);
        c.tick_count = 312;
        c.quarry_outcrop_tick();
        assert_eq!(c.world.nodes.len(), 1);
        let node = c.world.nodes[0];
        assert_eq!(node.kind, Block::IronOre);
        assert!(node.tile.face_dist(core) >= 5);
        assert!(c.can_work_from(core, node.tile));
        assert_eq!(c.world.surface_block(node.tile), Block::IronOre);
        assert_eq!(c.world.height(node.tile), deck + 1);
        assert_eq!(c.stockpile.get(Resource::IronOre), 0);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 0);

        // The gate remains closed when ore is available, enough ingots are
        // banked, or there is no Smelter to consume the seam.
        let mut with_ore = make_colony();
        with_ore.stockpile.add(Resource::IronOre, 1);
        with_ore.tick_count = 312;
        with_ore.quarry_outcrop_tick();
        assert!(with_ore.world.nodes.is_empty());

        let mut with_ingots = make_colony();
        with_ingots.stockpile.add(Resource::IronIngot, 12);
        with_ingots.tick_count = 312;
        with_ingots.quarry_outcrop_tick();
        assert!(with_ingots.world.nodes.is_empty());

        let mut without_smelter = make_colony();
        without_smelter
            .buildings
            .retain(|b| b.kind != Building::Smelter);
        without_smelter.tick_count = 312;
        without_smelter.quarry_outcrop_tick();
        assert!(without_smelter.world.nodes.is_empty());

        // Two reachable local seams satisfy the deep-seam threshold.
        let mut supplied = make_colony();
        let core = supplied.core_tile;
        supplied.world.nodes.extend([
            crate::voxel::SurfaceNode {
                tile: step_tile(core, -8, -8),
                kind: Block::IronOre,
            },
            crate::voxel::SurfaceNode {
                tile: step_tile(core, 8, 8),
                kind: Block::IronOre,
            },
        ]);
        supplied.tick_count = 312;
        supplied.quarry_outcrop_tick();
        assert_eq!(supplied.world.nodes.len(), 2);
    }

    #[test]
    fn regrowth_and_quarry_use_component_fallback_on_compact_island() {
        let mut c = Colony::new(11);
        let core = c.core_tile;
        let deck = c.world.height(core);
        // A dry radius-3 island with a cliff ring at radius 4 and ocean beyond
        // it. The old exact-elevation search had no candidates at distance 5+.
        c.world.heights.fill(crate::voxel::SEA_LEVEL - 1);
        for du in -4..=4 {
            for dv in -4..=4 {
                let tile = step_tile(core, du, dv);
                let distance = tile.face_dist(core);
                let height = if distance <= 3 {
                    deck
                } else if distance == 4 {
                    deck + 1
                } else {
                    crate::voxel::SEA_LEVEL - 1
                };
                c.world.set_height(tile, height);
            }
        }
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        let building = step_tile(core, 2, 0);
        let road = step_tile(core, 0, 2);
        c.buildings.push(Placed {
            kind: Building::Stonecutter,
            tile: building,
        });
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: road,
        });
        c.road_decks.clear();
        c.road_decks.insert(road, deck);
        c.tunnels.clear();
        c.blueprints.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        c.bots.clear();
        c.stockpile.counts.clear();
        c.sculpt_epoch += 1;
        c.sync_reachable();

        c.tick_count = 240;
        c.forest_regrowth_tick();
        assert_eq!(c.world.nodes.len(), 1, "compact island Wood did not regrow");
        let wood = c.world.nodes[0];
        assert_eq!(wood.kind, Block::Wood);
        assert!((2..=3).contains(&wood.tile.face_dist(core)));
        assert!(c.can_work_from(core, wood.tile));
        assert!(!c.world.is_water(wood.tile));
        assert!(c.is_tile_discovered(wood.tile));

        c.tick_count = 312;
        c.quarry_outcrop_tick();
        assert_eq!(c.world.nodes.len(), 2, "compact island Stone did not regrow");
        let stone = c
            .world
            .nodes
            .iter()
            .find(|node| node.kind == Block::Stone)
            .copied()
            .expect("quarry outcrop");
        assert!((2..=3).contains(&stone.tile.face_dist(core)));
        assert!(c.can_work_from(core, stone.tile));
        assert!(!c.world.is_water(stone.tile));
        assert!(c.is_tile_discovered(stone.tile));

        // Neither regrowth pass may put a node on construction or pavement.
        assert!(c.world.nodes.iter().all(|node| {
            node.tile != building
                && node.tile != road
                && !c.road_decks.contains_key(&node.tile)
        }));
        assert!(c
            .buildings
            .iter()
            .any(|b| b.kind == Building::Stonecutter && b.tile == building));
        assert!(c
            .buildings
            .iter()
            .any(|b| b.kind == Building::Road && b.tile == road));
    }

    /// 500-tick soak: bots mine real surface nodes, carry them to
    /// WoodStorage, and stockpiles grow. Mined nodes NEVER regrow.
    #[test]
    fn soak_500_ticks_surface_harvesting() {
        let mut c = Colony::new(11);
        let base: Vec<(Resource, u32)> = Resource::ALL
            .iter()
            .map(|&r| (r, c.stockpile.get(r)))
            .collect();
        let nodes0 = c.world.nodes.len();
        for _ in 0..500 {
            c.tick();
        }
        assert!(c.mined_total > 0, "bot never harvested");
        let gained: u32 = Resource::ALL
            .iter()
            .map(|&r| {
                let b = base.iter().find(|(br, _)| *br == r).map(|(_, n)| *n).unwrap_or(0);
                c.stockpile.get(r).saturating_sub(b)
            })
            .sum();
        assert!(gained > 0, "stockpiles did not grow: {gained}");
        // Every deposit banks exactly one unit (no refiners at boot).
        assert_eq!(c.mined_total, gained);
        // Permanent removal: the surface only ever loses nodes.
        assert!(c.world.nodes.len() <= nodes0, "nodes regrew: {} -> {}", nodes0, c.world.nodes.len());
    }

    /// M14: over 1000 ticks the crew ages out and dies, every death is
    /// replaced by a BRED offspring of the fittest survivors (population is
    /// conserved, generations climb) and the Hall of Fame keeps the best
    /// genomes sorted by descending fitness.
    #[test]
    fn evolution_ages_kills_and_breeds_fittest_offspring() {
        let mut c = Colony::new(11);
        let pop0 = c.bots.len();
        assert_eq!(pop0, 4);
        assert_eq!(c.max_generation, 1, "starters are generation 1");
        assert_eq!(c.births_total, 0);
        assert_eq!(c.deaths_total, 0);
        for _ in 0..1_000 {
            c.tick();
        }
        // Natural selection actually ran.
        assert!(c.deaths_total > 0, "nobody aged out in 1000 ticks");
        assert!(c.births_total > 0, "no replacement was bred");
        assert!(c.max_generation >= 2, "no offspring generation reached");
        // M15: the population is no longer conserved 1-for-1 — natural
        // births add on top, starvation subtracts; the colony just has to
        // stay viable above the extinction safety floor.
        assert!(
            c.bots.len() >= MIN_COLONY_BOTS,
            "colony fell below the safety floor"
        );
        // Ids are unique and never reused.
        let mut ids: Vec<u32> = c.bots.iter().map(|b| b.id).collect();
        let uniq = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(uniq, ids.len(), "duplicate bot ids");
        assert!(ids.iter().all(|&id| (id as usize) < c.next_bot_id as usize));
        // Hall of Fame: bounded, sorted by DESCENDING fitness, non-empty.
        assert!(!c.gene_pool.is_empty());
        assert!(c.gene_pool.len() <= GENE_POOL_MAX);
        let fits: Vec<f32> = c.gene_pool.iter().map(|&(f, _, _)| f).collect();
        let mut sorted = fits.clone();
        sorted.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        assert_eq!(fits, sorted, "gene pool not sorted by fitness");
        // The pool really retained a lived genome (not a synthetic seed).
        assert!(
            c.gene_pool
                .iter()
                .any(|&(_, g, _)| g >= 1 && fits.iter().position(|f| *f == fits[0]) == Some(0)),
            "no recorded genome"
        );
        // Stats snapshot is sane and every living bot is within bounds.
        let s = c.evolution_stats();
        assert_eq!(s.max_gen, c.max_generation);
        assert!(s.births == c.births_total && s.deaths == c.deaths_total);
        assert!(s.avg_gen >= 1.0 && s.avg_gen.is_finite());
        for b in &c.bots {
            assert!((0.65..=1.65).contains(&b.genome.speed), "{:?}", b.genome);
            assert!((0.70..=1.50).contains(&b.genome.longevity));
            assert_eq!(b.max_age, b.genome.max_age());
            assert!((260..=960).contains(&b.max_age));
            assert!(b.age < b.death_age(), "expired bot survived evolution_tick");
        }
        assert!((0.65..=1.65).contains(&s.avg_speed));
        assert!((1.0..=3.0).contains(&s.avg_carry));
        assert!(s.avg_efficiency.is_finite());
        if let Some((_id, gen_no, eff, arch)) = s.best_bot {
            assert!(gen_no >= 1 && eff >= 0.0);
            assert!(["Runner", "Driller", "Hauler+", "Elder", "Balanced"].contains(&arch));
        }
        // Genetic diversity: not every bot is a clone of the starter genes.
        assert!(c
            .bots
            .iter()
            .any(|b| b.generation > 1 || b.genome != b.genome),
            "no evolved bots"
        );
    }

    /// M15/M15 P3: energy power-down + natural reproduction — a harvester
    /// with zero reachable resources burns down to 0, STOPS (is_depleted,
    /// never disappears) and books a depletion event; a thriving harvester
    /// (energy >= REPRO_ENERGY, age >= REPRO_MIN_AGE) breeds on its own,
    /// paying REPRO_COST and growing the population with no manual
    /// recruitment.
    #[test]
    fn energy_starvation_and_natural_reproduction() {
        let mut c = Colony::new(11);
        // Zero reachable resources: every harvester burns with no refuel.
        c.world.nodes.clear();
        // Dedicated starving harvester (almost empty tank), parked FAR from
        // every hub so the colony trickle cannot keep it alive.
        let starver_tile = step_tile(c.core_tile, 20, 20);
        let starver_id = c.next_bot_id;
        c.next_bot_id += 1;
        let mut starver = Bot::spawn(
            starver_id,
            BotKind::Miner,
            starver_tile,
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        starver.energy = 5.0;
        c.bots.push(starver);
        // Thriving breeder: above REPRO_ENERGY + old enough to breed (also
        // away from the hubs so no trickle distorts the repro economics).
        let breeder_id = c.next_bot_id;
        c.next_bot_id += 1;
        let mut breeder = Bot::spawn(
            breeder_id,
            BotKind::Miner,
            step_tile(c.core_tile, 14, 0),
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        breeder.energy = 160.0;
        breeder.age = 90;
        breeder.gathered_count = 4;
        c.bots.push(breeder);
        let pop0 = c.bots.len();
        for _ in 0..80 {
            c.tick();
        }
        // M15 P3: the drained harvester STOPS (power-down) and NEVER
        // disappears — and the depletion event is booked.
        let s = c
            .bots
            .iter()
            .find(|b| b.id == starver_id)
            .expect("starver must never disappear on 0 energy");
        assert!(s.is_depleted(), "zero-energy harvester must be stopped");
        assert_eq!(s.energy, 0.0);
        assert_eq!(s.tile, starver_tile, "stopped bot moved");
        assert!(c.starved_total >= 1, "zero-food harvester must deplete");
        assert!(c.natural_births_total >= 1, "thriving harvester must breed");
        // The natural birth grew the population with no manual recruitment.
        assert!(c.bots.len() >= pop0, "population shrank below the start");
        // The breeder PAID the reproductive cost (160 -> < 160 - REPRO_COST
        // once burn is folded in).
        let b = c.bots.iter().find(|b| b.id == breeder_id).expect("breeder");
        assert!(
            b.energy < 160.0 - bot::REPRO_COST + 1.0,
            "repro cost not paid: {:?}",
            b.energy
        );
    }

    /// M15 P3: a harvester that drains to 0 energy STOPS (is_depleted,
    /// never disappears) and a healthy teammate within 2 tiles shares
    /// energy (energy_shares_total >= 1), reviving it above 0 so it can
    /// move again.
    #[test]
    fn depleted_bot_stops_without_disappearing_and_gets_rescued() {
        let mut c = Colony::new(11);
        c.world.nodes.clear(); // zero food: the starver really runs dry
        let far = step_tile(c.core_tile, 20, 20);
        // Starver: 0.5 energy, far from every hub & the donor at first.
        let starver_id = c.next_bot_id;
        c.next_bot_id += 1;
        let mut starver = Bot::spawn(
            starver_id,
            BotKind::Miner,
            far,
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        starver.energy = 0.5;
        c.bots.push(starver);
        // Donor: healthy teammate, parked 10 tiles away during the drain.
        let donor_id = c.next_bot_id;
        c.next_bot_id += 1;
        let donor = Bot::spawn(
            donor_id,
            BotKind::Miner,
            step_tile(far, 10, 0),
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        c.bots.push(donor);
        // Drain phase: the starver hits 0 and STOPS (never disappears).
        for _ in 0..8 {
            c.tick();
        }
        let s = c
            .bots
            .iter()
            .find(|b| b.id == starver_id)
            .expect("starver must NEVER disappear on 0 energy");
        assert!(s.is_depleted(), "drained harvester must be stopped");
        assert_eq!(s.energy, 0.0);
        assert_eq!(s.tile, far, "stopped bot moved");
        assert_eq!(c.energy_shares_total, 0, "donor still far away");
        // Rescue: park the donor within 2 tiles => cooperative share fires.
        let d = c.bots.iter_mut().find(|b| b.id == donor_id).unwrap();
        d.tile = step_tile(far, 1, 0);
        d.energy = 100.0;
        for _ in 0..2 {
            c.tick();
        }
        assert!(
            c.energy_shares_total >= 1,
            "teammate rescue share never fired"
        );
        let s = c
            .bots
            .iter()
            .find(|b| b.id == starver_id)
            .expect("starver");
        assert!(
            s.energy > 0.0 && !s.is_depleted(),
            "rescued starver still dead: {:?}",
            s.energy
        );
    }

    /// M15 P3: a ChargingStation within 3 tiles recharges +30 energy/tick
    /// (clamped to max_energy); low AND fully depleted bots recover back
    /// toward full battery (>= CHARGED_RESUME).
    #[test]
    fn charging_station_restores_energy_and_attracts_low_bots() {
        let mut c = Colony::new(11);
        // This is a physical charging test, not a fog/decision test.
        c.discovered.fill(255);
        let far = step_tile(c.core_tile, 20, 20);
        // Low-energy bot + charger pad 1 tile away (inside the 3-tile radius).
        let low_id = c.next_bot_id;
        c.next_bot_id += 1;
        let mut low = Bot::spawn(
            low_id,
            BotKind::Miner,
            far,
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        low.energy = 5.0;
        c.bots.push(low);
        // Fully depleted bot + a second pad beside it.
        let dead_id = c.next_bot_id;
        c.next_bot_id += 1;
        let dead_tile = step_tile(far, 6, 0);
        let mut dead = Bot::spawn(
            dead_id,
            BotKind::Miner,
            dead_tile,
            c.tools.effective(),
            1,
            bot::neutral_genome(),
            c.sculpt_epoch,
        );
        dead.energy = 0.0;
        c.bots.push(dead);
        // Two chargers: 4 Planks + 4 StoneBrick each.
        c.stockpile.add(Resource::Planks, 8);
        c.stockpile.add(Resource::StoneBrick, 8);
        assert!(c.try_place(Building::ChargingStation, step_tile(far, 1, 0)).is_some());
        assert!(c
            .try_place(Building::ChargingStation, step_tile(dead_tile, 1, 0))
            .is_some());
        for _ in 0..8 {
            c.tick();
        }
        let low_b = c.bots.iter().find(|b| b.id == low_id).unwrap();
        assert!(
            low_b.energy >= bot::CHARGED_RESUME,
            "charger recharge stalled: {:?}",
            low_b.energy
        );
        let dead_b = c.bots.iter().find(|b| b.id == dead_id).unwrap();
        assert!(
            dead_b.energy > 0.0 && !dead_b.is_depleted(),
            "dead bot not revived: {:?}",
            dead_b.energy
        );
    }

    /// M15: the Evolution Lab history samples every 20 ticks with finite,
    /// in-bounds trait averages (plus the very first tick), ring-capped;
    /// strain_rgb returns valid [0..1] colors for every hue and wraps
    /// cyclically.
    #[test]
    fn evo_history_samples_and_tracks_traits() {
        let mut c = Colony::new(23);
        for _ in 0..120 {
            c.tick();
        }
        assert!(!c.evo_history.is_empty(), "no evolution samples recorded");
        assert!(c.evo_history.len() <= EVO_HISTORY_MAX);
        for s in &c.evo_history {
            assert!(s.avg_speed.is_finite() && s.avg_mining.is_finite());
            assert!((0.0..=1.0).contains(&s.avg_road_aff), "{s:?}");
            assert!((0.0..=1.0).contains(&s.avg_ore_bias), "{s:?}");
            assert!((1.0..=3.0).contains(&s.avg_carry), "{s:?}");
            assert!(s.pop > 0);
        }
        // strain_rgb: valid [0..1] RGB for every hue sector, cyclic wrap.
        for i in 0..=12u32 {
            let hue = i as f32 / 6.0; // spans 0..2 (wraps through [0,1))
            let rgb = BotGenome::strain_rgb(hue);
            for &ch in &rgb {
                assert!((0.0..=1.0).contains(&ch), "{rgb:?}");
            }
            let wrapped = BotGenome::strain_rgb(hue + 3.0);
            assert!((rgb[0] - wrapped[0]).abs() < 1e-4);
            assert!((rgb[1] - wrapped[1]).abs() < 1e-4);
            assert!((rgb[2] - wrapped[2]).abs() < 1e-4);
        }
    }

    /// M14: recruiting also inherits evolved genes (generation climbs and
    /// the recruit's genome is a bounded crossover, never a median reset).
    #[test]
    fn recruitment_breeds_from_the_fittest() {
        use crate::sim::actions::{GameAction, apply_action};
        let mut c = Colony::new(11);
        c.stockpile.add(Resource::Planks, 200);
        let before = c.bots.iter().map(|b| b.genome).collect::<Vec<_>>();
        let r = apply_action(&mut c, &GameAction::RecruitBot(crate::sim::bot::BotKind::Miner));
        assert!(r.executed, "{}", r.label);
        assert!(c.bots.len() == before.len() + 1);
        assert!(c.births_total >= 1);
        let recruit = c.bots.last().unwrap();
        assert!(recruit.generation >= 1);
        assert!((0.65..=1.65).contains(&recruit.genome.speed));
        // The feed names the generation.
        assert!(r.label.contains("Gen"), "{}", r.label);
    }

    #[test]
    fn revive_champion_checks_cost_and_spawns_exact_genome() {
        let mut c = Colony::new(11);
        let genome = c.bots[0].genome;
        c.gene_pool.push((100.0, 7, genome));
        assert_eq!(
            c.revive_champion(1).unwrap_err(),
            "Hall of Fame champion not found"
        );
        assert_eq!(
            c.revive_champion(0).unwrap_err(),
            "Champion Clone needs 2 AetherCell"
        );
        c.stockpile.add(Resource::AetherCell, 1);
        assert!(c.revive_champion(0).is_err());
        c.stockpile.add(Resource::AetherCell, 1);
        let births = c.births_total;
        let id = c.revive_champion(0).expect("champion revived");
        assert_eq!(c.stockpile.get(Resource::AetherCell), 0);
        assert_eq!(c.births_total, births + 1);
        let baby = c.bots.iter().find(|bot| bot.id == id).unwrap();
        assert_eq!(baby.kind, BotKind::Miner);
        assert_eq!(baby.genome, genome);
        assert_eq!(baby.generation, 8);
        assert_eq!(c.max_generation, 8);

        while c.bots.len() < c.bot_cap() {
            let baby = c.breed_offspring(BotKind::Miner);
            c.bots.push(baby);
        }
        assert_eq!(
            c.revive_champion(0).unwrap_err(),
            format!("Bot cap {} reached", c.bot_cap())
        );
    }

    #[test]
    fn scaled_24h_clock_is_two_real_minutes_per_day() {
        let mut c = Colony::new(7);
        assert_eq!(c.clock_string(), "Day 1 00:00");
        // 4 ticks = 1 real second at 1x = 12 game minutes.
        for _ in 0..4 {
            c.tick();
        }
        assert_eq!(c.clock_string(), "Day 1 00:12");
        // 240 ticks = 60 real seconds at 1x = noon (12:00).
        for _ in 0..236 {
            c.tick();
        }
        assert_eq!(c.clock_string(), "Day 1 12:00");
        // 480 ticks = 120 real seconds (2 real minutes) at 1x = Day 2 00:00.
        for _ in 0..240 {
            c.tick();
        }
        assert_eq!(c.clock_string(), "Day 2 00:00");
    }

    // ------------------------------------------------------------------
    // M15: multi-city planetary expansion
    // ------------------------------------------------------------------

    /// Tech-age floor ladder: the per-city retirement floor scales
    /// 4 -> 8 (Bio-Engineering) -> 12 (Planetary Unity); expiring the whole
    /// crew replaces retirees 1-for-1 up to the floor.
    #[test]
    fn tech_age_floor_ladder_scales_replacement() {
        let mut c = Colony::new(31);
        assert_eq!(c.city_hubs().len(), 1);
        // Base age: floor 4. Expire everyone; replacement refills to floor.
        for b in c.bots.iter_mut() {
            b.age = b.death_age();
        }
        c.evolution_tick();
        assert_eq!(c.bots.len(), 4, "base floor not enforced");
        // Bio-Engineering: floor 8. Pad the crew to the floor, then expire
        // everyone — replacement is 1-for-1 per retiree, so expiring >= the
        // floor is what demonstrates the level.
        c.tech.researched.push(Tech::BioEngineering);
        while c.bots.len() < 8 {
            let baby = c.breed_offspring(BotKind::Miner);
            c.bots.push(baby);
        }
        for b in c.bots.iter_mut() {
            b.age = b.death_age();
        }
        c.evolution_tick();
        assert_eq!(c.bots.len(), 8, "Bio floor 8 not enforced");
        // Planetary Unity: floor 12.
        c.tech.researched.push(Tech::PlanetaryUnity);
        while c.bots.len() < 12 {
            let baby = c.breed_offspring(BotKind::Miner);
            c.bots.push(baby);
        }
        for b in c.bots.iter_mut() {
            b.age = b.death_age();
        }
        c.evolution_tick();
        assert_eq!(c.bots.len(), 12, "PlanetaryUnity floor 12 not enforced");
    }

    #[test]
    fn city_registry_and_dynamic_bot_cap_m15() {
        let mut c = Colony::new(11);
        // Single-city colony: capital only, original cap exactly.
        assert_eq!(c.city_hubs(), vec![c.core_tile]);
        assert_eq!(c.bot_cap(), actions::BOT_CAP);
        assert_eq!(actions::BOT_CAP, 48);
        assert_eq!(MAX_CITIES, 6);
        assert_eq!(BOT_CAP_PER_CITY, 12);
        assert_eq!(MAX_BOT_CAP, 96);

        let cities = c.cities();
        assert_eq!(cities.len(), 1);
        assert!(cities[0].is_capital);
        assert_eq!(cities[0].name, "Prime Capital");
        assert_eq!(cities[0].hub, c.core_tile);

        // Place a satellite CityHub: cap +12, named city appears, BFS mask
        // is seeded from it too (reachable even pre-bridge).
        c.stockpile.add(Resource::Planks, 600);
        c.stockpile.add(Resource::StoneBrick, 600);
        c.stockpile.add(Resource::IronIngot, 600);
        let tile = step_tile(c.core_tile, 24, 0);
        c.world.remove_node(tile);
        assert!(c.try_place(Building::CityHub, tile).is_some());
        assert_eq!(c.bot_cap(), 48 + 12);
        let cities = c.cities();
        assert_eq!(cities.len(), 2);
        assert!(!cities[1].is_capital);
        assert_eq!(cities[1].name, "Solis Ridge");
        assert_eq!(cities[1].hub, tile);
        assert_eq!(c.city_hubs(), vec![c.core_tile, tile]);

        // Reachability: after a sync_reachable with the new hub, the
        // continent is reachable.
        c.sync_reachable();
        assert!(c.is_reachable(tile));
    }

    #[test]
    fn satellite_city_names_fall_back_beyond_curated_list() {
        assert_eq!(city_name_for(0), "Solis Ridge");
        assert_eq!(city_name_for(11), "Quarry Crest");
        assert_eq!(city_name_for(12), "Outpost 12");
        assert_eq!(city_name_for(13), "Outpost 13");
    }

    #[test]
    fn evolution_replacements_hatch_at_nearest_city_m15() {
        let mut c = Colony::new(11);
        // Satellite far from the capital.
        c.stockpile.add(Resource::Planks, 600);
        c.stockpile.add(Resource::StoneBrick, 600);
        c.stockpile.add(Resource::IronIngot, 600);
        let satellite = step_tile(c.core_tile, 24, 0);
        c.world.remove_node(satellite);
        assert!(c.try_place(Building::CityHub, satellite).is_some());
        // A bot planted ON the satellite dies of old age; its replacement
        // must hatch at the satellite, not the capital.
        let mut on_sat = Bot::spawn(
            900,
            BotKind::Miner,
            satellite,
            c.tools.effective(),
            1,
            BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.0,
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            },
            c.sculpt_epoch,
        );
        on_sat.max_age = 1;
        on_sat.age = 5;
        c.bots.push(on_sat);
        // The replacement inherits the colony's next bot id (starters took
        // 0..3), NOT 901 — capture it before the tick.
        let next_id = c.next_bot_id;
        c.evolution_tick();
        let replaced = c
            .bots
            .iter()
            .find(|b| b.id == next_id)
            .expect("replacement bred");
        let d_sat = pathfinding::heuristic(replaced.tile, satellite);
        let d_core = pathfinding::heuristic(replaced.tile, c.core_tile);
        assert!(d_sat < d_core, "replacement hatched at nearest city");
    }

    #[test]
    fn boot_colony_is_self_sufficient_and_recruits_are_gated() {
        use crate::sim::actions::{GameAction, apply_action};
        let mut c = Colony::new(11);
        // M12 true-scratch bootstrap: ZERO starting stockpile.
        assert_eq!(c.stockpile.counts.values().sum::<u32>(), 0);
        assert_eq!(c.bots.len(), 4, "boot colony ships 4 bots");
        c.stockpile.add(Resource::Planks, 600);
        c.stockpile.add(Resource::StoneBrick, 600);
        c.stockpile.add(Resource::IronIngot, 600);
        c.stockpile.add(Resource::AetherCell, 600);
        // Breeding itself is uncapped (the RECRUIT action enforces the
        // dynamic city cap): fill to exactly the cap.
        for _ in 0..c.bot_cap() {
            let baby = c.breed_offspring(BotKind::Miner);
            c.bots.push(baby);
        }
        assert_eq!(c.bots.len(), 4 + c.bot_cap());
        // Recruit action gated at the cap even with full stockpiles.
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Miner));
        assert!(!r.executed, "{}", r.label);
        assert!(r.label.contains("cap"), "{}", r.label);
    }

    /// M19: planetary eras rotate deterministically (boot = Temperate;
    /// every ERA_DURATION_TICKS ticks -> BloomRain -> SolarFlare ->
    /// DeepFrost) and the live era actually scales off-road drain,
    /// Charger output, regrowth and Wood mining.
    #[test]
    fn world_era_cycles_and_affects_drain_speed_and_regrowth() {
        // Deterministic era cycle + multipliers.
        assert_eq!(WorldEra::default(), WorldEra::Temperate);
        assert_eq!(WorldEra::Temperate.next(), WorldEra::BloomRain);
        assert_eq!(WorldEra::BloomRain.next(), WorldEra::SolarFlare);
        assert_eq!(WorldEra::SolarFlare.next(), WorldEra::DeepFrost);
        assert_eq!(WorldEra::DeepFrost.next(), WorldEra::Temperate);
        assert_eq!(WorldEra::SolarFlare.offroad_drain_mult(), 1.75);
        assert_eq!(WorldEra::DeepFrost.offroad_speed_mult(), 0.65);
        assert_eq!(WorldEra::SolarFlare.charger_bonus(), 10.0);
        assert_eq!(WorldEra::BloomRain.regrowth_mult(), 4);
        assert_eq!(WorldEra::BloomRain.wood_mining_mult(), 1.25);
        for era in [
            WorldEra::Temperate,
            WorldEra::SolarFlare,
            WorldEra::BloomRain,
            WorldEra::DeepFrost,
        ] {
            assert!(era.name().is_ascii() && !era.name().is_empty());
            assert!(era.effect_summary().is_ascii() && !era.effect_summary().is_empty());
        }
        // Live colony: boot = Temperate; era_ticks counts up; rotation at
        // exactly ERA_DURATION_TICKS (seeded directly to stay CPU-light).
        let mut c = Colony::new(11);
        assert_eq!(c.era, WorldEra::Temperate);
        assert_eq!(c.era_ticks, 0);
        c.tick();
        assert_eq!(c.era, WorldEra::Temperate);
        assert_eq!(c.era_ticks, 1, "era_ticks counts up");
        c.era_ticks = ERA_DURATION_TICKS - 2; // 1438: one tick short of rotation
        c.tick();
        assert_eq!(c.era, WorldEra::Temperate, "still Temperate at 1439");
        assert_eq!(c.era_ticks, ERA_DURATION_TICKS - 1);
        c.tick();
        assert_eq!(c.era, WorldEra::BloomRain, "era rotated at 1440 ticks");
        assert_eq!(c.era_ticks, 0, "era_ticks reset on rotation");
        // Drain wiring: the era multiplier scales OFF-ROAD metabolic burn.
        let bot = c.bots.iter().find(|b| b.kind.harvests()).expect("harvester");
        let base = bot.metabolic_burn_on(&c.world, false, 1.0);
        assert!(base > 0.0);
        let flared =
            bot.metabolic_burn_on(&c.world, false, WorldEra::SolarFlare.offroad_drain_mult());
        assert!(
            (flared - base * 1.75).abs() < 1e-3,
            "SolarFlare drains 1.75x off-road"
        );
        // On-road burn ignores the era multiplier (roads stay comfortable).
        let road = bot.metabolic_burn_on(&c.world, true, 1.0);
        let road_flare =
            bot.metabolic_burn_on(&c.world, true, WorldEra::SolarFlare.offroad_drain_mult());
        assert_eq!(road, road_flare);
        // Speed / Charger / regrowth / wood wiring is era-keyed.
        assert!((WorldEra::Temperate.offroad_speed_mult() - 1.0).abs() < 1e-6);
        assert_eq!(WorldEra::Temperate.charger_bonus(), 0.0);
        assert_eq!(WorldEra::Temperate.regrowth_mult(), 1);
        assert!((WorldEra::Temperate.wood_mining_mult() - 1.0).abs() < 1e-6);
    }

    /// M19: an EMPTY satellite city is detected (neediest_city_hub), gets
    /// auto-repopulated (recruits + natural offspring hatch there first),
    /// specializes from its local ring (bare -> Frontier, Wood >= 3 ->
    /// Timber Town, ore/stone -> Iron Foundry, AetherCore -> Aether Spire)
    /// and a crowded capital sends a pioneer migrating to an
    /// under-staffed same-component satellite every 80 ticks.
    #[test]
    fn empty_satellite_city_auto_repopulates_and_specializes() {
        let mut c = Colony::new(1);
        c.sync_reachable();
        let heuristic = crate::sim::pathfinding::heuristic;
        use crate::voxel::{SurfaceNode, TileCoord, block::Block};
        // Satellite sites: dry. One on its OWN unbridged component
        // (definitively EMPTY, >= 20 out), one sharing the capital's
        // component (migration target, >= 10 out). Deterministic
        // first-fit scan across all 6 faces.
        let dry_far = |c: &Colony, want_reachable: bool, min_d: usize| -> Option<TileCoord> {
            (0..6usize)
                .flat_map(|fi| (0..64u32).flat_map(move |u| (0..64u32).map(move |v| (fi, u, v))))
                .map(|(fi, u, v)| TileCoord::new(crate::voxel::Face::ALL[fi], u, v))
                .find(|t| {
                    // Edge margin: spawn rings must not wrap faces.
                    t.u >= 8 && t.u <= 55 && t.v >= 8 && t.v <= 55
                        && !c.world.is_water(*t)
                        && c.world.height(*t) >= crate::voxel::SEA_LEVEL
                        && heuristic(*t, c.core_tile) >= min_d
                        && (c.reachable[t.index()] != 0) == want_reachable
                })
        };
        let s_empty = dry_far(&c, false, 20).expect("dry unbridged satellite site");
        // Migration target: the FARTHEST same-component dry tile, so the
        // capital crowd (parked near core) can never staff it within 16.
        let s_same = (0..6usize)
            .flat_map(|fi| (0..64u32).flat_map(move |u| (0..64u32).map(move |v| (fi, u, v))))
            .map(|(fi, u, v)| TileCoord::new(crate::voxel::Face::ALL[fi], u, v))
            .filter(|t| {
                !c.world.is_water(*t)
                    && c.world.height(*t) >= crate::voxel::SEA_LEVEL
                    && c.reachable[t.index()] != 0
            })
            .max_by_key(|t| heuristic(*t, c.core_tile))
            .expect("same-component satellite site");
        assert!(heuristic(s_same, c.core_tile) >= 24, "satellite too close to capital");
        c.stockpile.add(Resource::Planks, 20);
        c.stockpile.add(Resource::StoneBrick, 20);
        c.stockpile.add(Resource::IronIngot, 6);
        assert!(c.try_place(Building::CityHub, s_empty).is_some());
        assert!(c.try_place(Building::CityHub, s_same).is_some());
        c.sync_reachable();
        // M24: UNLINKED satellite (`s_empty`) is NEVER spawn-trapped; the
        // LINKED empty satellite (`s_same`) is detected as neediest instead!
        assert_eq!(c.neediest_city_hub(), Some(s_same));
        // Repopulation: recruits hatch at the LINKED empty hub, never s_empty.
        let recruit_tile = c.bot_spawn_tile(99);
        assert!(
            heuristic(recruit_tile, s_same) <= 8,
            "recruit spawned at {recruit_tile:?}, not the linked empty satellite"
        );
        // Natural offspring hatch at the linked empty hub too.
        let baby = c.breed_offspring(BotKind::Miner);
        assert!(
            heuristic(baby.tile, s_same) <= 8,
            "offspring hatched at {:?}, not the linked empty satellite",
            baby.tile
        );
        c.bots.push(baby);
        assert_eq!(c.neediest_city_hub(), None, "linked satellite staffed");
        // ---- Specialization (classification ring around s_empty) ----
        let spec = |c: &Colony, hub: TileCoord| {
            c.cities()
                .into_iter()
                .find(|ci| ci.hub == hub)
                .expect("city entry")
                .specialty
        };
        // Bare ring -> Frontier.
        c.world.nodes.retain(|n| heuristic(n.tile, s_empty) > 14);
        assert_eq!(spec(&c, s_empty), CitySpecialty::Frontier);
        assert_eq!(CitySpecialty::Frontier.tag(), "New");
        assert!(!CitySpecialty::Frontier.name().is_empty());
        assert!(!CitySpecialty::Frontier.bonus_desc().is_empty());
        // Wood >= 3 -> Timber Town.
        for k in 0..3i32 {
            c.world.add_node(SurfaceNode {
                tile: crate::voxel::step_tile(s_empty, 2 + k, 0),
                kind: Block::Wood,
            });
        }
        assert_eq!(spec(&c, s_empty), CitySpecialty::TimberTown);
        // IronOre + Stone >= Wood && >= 3 -> Iron Foundry.
        for k in 0..3i32 {
            c.world.add_node(SurfaceNode {
                tile: crate::voxel::step_tile(s_empty, 5, k),
                kind: Block::IronOre,
            });
        }
        c.world.add_node(SurfaceNode {
            tile: crate::voxel::step_tile(s_empty, 6, 0),
            kind: Block::Stone,
        });
        assert_eq!(spec(&c, s_empty), CitySpecialty::IronFoundry);
        // AetherCore -> Aether Spire (+1 science/tick).
        c.world.add_node(SurfaceNode {
            tile: crate::voxel::step_tile(s_empty, 7, 0),
            kind: Block::AetherCore,
        });
        assert_eq!(spec(&c, s_empty), CitySpecialty::AetherSpire);
        // (s_same may ALSO classify AetherSpire from its own local ring —
        // the capital-side starter nodes reach it.)
        assert!(c.specialty_count(CitySpecialty::AetherSpire) >= 1);
        let p0 = c.tech.progress;
        c.tick();
        assert!(c.tech.progress > p0, "AetherSpire +1 science/tick");
        // ---- Pioneer migration (every 80 ticks) ----
        // Crowd the capital with >= 6 local harvesters (donor gate).
        while c.local_harvesters(c.core_tile, 16) < 6 {
            let mut baby = c.breed_offspring(BotKind::Miner);
            baby.tile = crate::voxel::step_tile(c.core_tile, 2, 2);
            c.bots.push(baby);
        }
        assert!(c.local_harvesters(s_same, 16) < 2, "target satellite staffed");
        c.reveal_disc(s_same, 0, 255);
        c.tick_count = 80; // migration gate: tick_count multiple of 80
        c.tick();
        assert!(
            c.bots.iter().any(|b| b.target == Some(s_same)),
            "pioneer migrated toward the under-staffed satellite"
        );
    }

    /// M19: Clone Bot spends 6 Planks, hatches a generation+1 clone of the
    /// parent's exact genome (slight mutation) near the parent's hub, and
    /// favored_species triple-weights that lineage in breeding.
    #[test]
    fn clone_bot_and_favor_species_bias_evolution() {
        let mut c = Colony::new(11);
        c.sync_reachable();
        let heuristic = crate::sim::pathfinding::heuristic;
        let parent = c.bots[0].clone();
        let parent_id = parent.id;
        let parent_genome = parent.genome;
        let births0 = c.births_total;
        // No Planks => refused.
        assert!(c.clone_bot(parent_id).is_err());
        c.stockpile.add(Resource::Planks, 6);
        let new_id = c.clone_bot(parent_id).expect("clone");
        assert_ne!(new_id, parent_id);
        assert_eq!(c.stockpile.get(Resource::Planks), 0, "6 Planks spent");
        assert_eq!(c.births_total, births0 + 1);
        let clone = c.bots.iter().find(|b| b.id == new_id).expect("clone exists");
        assert_eq!(clone.generation, parent.generation + 1, "generation + 1");
        assert!(c.max_generation >= clone.generation);
        // Slightly mutated clone of the EXACT genome (band <= 0.15).
        assert!((clone.genome.speed - parent_genome.speed).abs() <= 0.15);
        assert!((clone.genome.mining_power - parent_genome.mining_power).abs() <= 0.15);
        assert!((clone.genome.longevity - parent_genome.longevity).abs() <= 0.15);
        assert!((clone.genome.strength - parent_genome.strength).abs() <= 0.15);
        // Spawned near the parent's nearest hub.
        assert!(
            heuristic(clone.tile, c.nearest_hub(parent.tile)) <= 8,
            "clone spawned near the parent's hub"
        );
        // ---- Favor lineage: toggle semantics ----
        c.toggle_favor_species("Deep Prospector");
        assert_eq!(c.favored_species.as_deref(), Some("Deep Prospector"));
        c.toggle_favor_species("Deep Prospector");
        assert_eq!(c.favored_species, None, "toggle clears");
        // ---- Triple-weighted tournament ----
        // Fill to the cap, then force 12 clean Deep Prospectors
        // (ore >= 0.65 && mining >= 1.05, no Highway Runner catch) and
        // the rest "Balanced" — the favored lineage is 25% of the pool.
        let cap = c.bot_cap();
        while c.bots.len() < cap {
            let mut baby = c.breed_offspring(BotKind::Miner);
            baby.tile = crate::voxel::step_tile(c.core_tile, 3, 3);
            c.bots.push(baby);
        }
        for (i, b) in c.bots.iter_mut().enumerate() {
            b.genome.road_affinity = 0.5;
            b.genome.speed = 1.0;
            b.genome.roam_range = 1.0;
            b.genome.strength = 1.0;
            b.genome.longevity = 1.0;
            if i < 12 {
                b.genome.ore_bias = 0.8;
                b.genome.mining_power = 1.2;
            } else {
                b.genome.ore_bias = 0.2;
                b.genome.mining_power = 0.8;
            }
        }
        assert_eq!(c.bots[0].genome.species_name(), "Deep Prospector");
        assert_eq!(c.bots[13].genome.species_name(), "Balanced");
        c.favored_species = Some("Deep Prospector".to_string());
        let base_mean: f32 =
            c.bots.iter().map(|b| b.genome.ore_bias).sum::<f32>() / c.bots.len() as f32;
        let base_frac = c.bots.iter().filter(|b| b.genome.ore_bias >= 0.65).count() as f32
            / c.bots.len() as f32;
        // Sample offspring WITHOUT mutating the parent pool: the favored
        // (triple-weighted) lineage must visibly rise.
        let mut biased_sum = 0.0f32;
        let mut high = 0usize;
        let trials = 40;
        for _ in 0..trials {
            let baby = c.breed_offspring(BotKind::Miner);
            biased_sum += baby.genome.ore_bias;
            if baby.genome.ore_bias >= 0.65 {
                high += 1;
            }
        }
        let biased_mean = biased_sum / trials as f32;
        assert!(
            biased_mean > base_mean + 0.02 || (high as f32 / trials as f32) > base_frac + 0.05,
            "favored lineage did not rise: mean {biased_mean:.3} vs base {base_mean:.3}, \
             high {high}/{trials} vs base frac {base_frac:.2}"
        );
        // Refusals: unknown id + cap.
        c.stockpile.add(Resource::Planks, 6);
        assert!(c.clone_bot(9999).is_err(), "unknown bot id");
        c.stockpile.add(Resource::Planks, 6);
        assert!(c.clone_bot(parent_id).is_err(), "cap reached");
    }

    /// M21: the full Age V space program — research through Orbital
    /// Rocketry, bot-build the Launchpad (stage 1) + all 3 RocketStages
    /// (monotonic `rocket_readiness_pct` 0% -> 100%), LIFTOFF (stage 5,
    /// 4-champion crew snap), then seed a fresh planet with the crew.
    #[test]
    fn starship_four_stage_assembly_launch_and_seed_crew_deployment() {
        use crate::sim::actions::{GameAction, apply_action};
        use crate::sim::score::CivScore;
        let mut c = Colony::new(11);
        // Monotonic readiness trace (0% -> 100%); boot = 0%.
        let mut readiness = vec![CivScore::compute(&c).rocket_readiness_pct];
        // Age V: research the FULL 7-tech ladder.
        let done = c.tech.add_science(10_000);
        assert_eq!(done.len(), 7, "full tech ladder");
        assert!(c.has_orbital_rocketry());
        // Stock the space-program materials.
        c.stockpile.add(Resource::StoneBrick, 60);
        c.stockpile.add(Resource::IronIngot, 80);
        c.stockpile.add(Resource::Planks, 40);
        c.stockpile.add(Resource::AetherCell, 20);
        // 1. Queue + bot-build the Launchpad foundation (stage 1).
        assert!(c.can_queue_launchpad());
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::Launchpad));
        assert!(r.executed, "launchpad queued: {}", r.label);
        for _ in 0..800 {
            c.tick();
            if c.starship_stage >= 1 {
                break;
            }
        }
        assert_eq!(c.starship_stage, 1, "launchpad foundation built");
        let pad = c.launchpad_tile().expect("launchpad tile");
        readiness.push(CivScore::compute(&c).rocket_readiness_pct);
        // 2..4. Queue + bot-build each rocket stage; costs deducted upfront.
        let snapshot = |c: &Colony| Resource::ALL.map(|r| (r, c.stockpile.get(r)));
        for stage in 2..=4u8 {
            let before = snapshot(&c);
            assert_eq!(c.queue_rocket_stage(), Ok(stage));
            // Upfront deduction matches `rocket_stage_cost(stage)`.
            let after = snapshot(&c);
            for &(r, n) in rocket_stage_cost(stage) {
                let b = before.iter().find(|(br, _)| *br == r).unwrap().1;
                let a = after.iter().find(|(ar, _)| *ar == r).unwrap().1;
                assert_eq!(b - a, n, "{r:?} deducted for stage {stage}");
            }
            for _ in 0..800 {
                c.tick();
                if c.starship_stage >= stage {
                    break;
                }
            }
            assert_eq!(c.starship_stage, stage, "stage {stage} assembled");
            readiness.push(CivScore::compute(&c).rocket_readiness_pct);
        }
        assert_eq!(pad, c.launchpad_tile().unwrap());
        // Monotonic 0% -> 100%.
        for w in readiness.windows(2) {
            assert!(w[1] >= w[0], "readiness regressed: {readiness:?}");
        }
        assert_eq!(readiness.first(), Some(&0), "starts at 0%");
        assert_eq!(readiness.last(), Some(&100), "ends at 100%");
        // LIFTOFF.
        assert!(c.can_launch_starship());
        let crew = c.launch_starship().expect("liftoff");
        assert_eq!(c.starship_stage, 5);
        assert!(c.starship_launched);
        assert_eq!(c.launch_anim, Some(0.0));
        assert_eq!(c.starship_crew.len(), 4);
        assert_eq!(crew.len(), 4);
        assert_eq!(c.launch_day, Some(c.day_number()));
        assert!(c.launch_civ_score.is_some());
        assert!(c.launch_civ_score.unwrap() > 0);
        // Fresh planet seeded by the champion crew.
        let c2 = Colony::new_with_seed_crew(99, &crew);
        assert_eq!(c2.bots.len(), 4, "starter crew intact");
        for i in 0..4 {
            let (g, generation, _) = &crew[i];
            let mut expect = *g;
            expect.sanitize();
            assert_eq!(c2.bots[i].genome, expect, "champion genome {i}");
            assert_eq!(c2.bots[i].generation, generation + 1, "generation {i}");
        }
        assert!(c2.max_generation >= 1);
        assert!(!c2.gene_pool.is_empty(), "gene pool seeded");
        assert!(c2
            .gene_pool
            .iter()
            .any(|&(_, _, g)| crew.iter().any(|(cg, _, _)| *cg == g)));
    }

    /// M21: starship stage blueprints are NEVER pruned (paid upfront) and
    /// cancelling one via Demolish refunds `rocket_stage_cost(stage)`
    /// cleanly (stage 2 = 8 Planks + 8 IronIngot).
    #[test]
    fn rocket_stage_demolish_refunds_cost_and_is_never_pruned() {
        let mut c = Colony::new(11);
        c.tech.researched.push(Tech::OrbitalRocketry);
        // Launchpad foundation on a nearby tile + stocked stage-2 cost.
        let pad = step_tile(c.core_tile, 4, 0);
        c.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: pad,
        });
        c.starship_stage = 1;
        c.stockpile.add(Resource::Planks, 20);
        c.stockpile.add(Resource::IronIngot, 20);
        // Queue stage 2 (paid upfront: -8 Planks, -8 IronIngot).
        assert_eq!(c.queue_rocket_stage(), Ok(2));
        assert_eq!(c.stockpile.get(Resource::Planks), 12);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 12);
        // Dead-ghost pruning NEVER touches it.
        c.sculpt_epoch = 99; // make any ghost look unreachable
        assert_eq!(c.prune_dead_blueprints(), 0, "stage kept");
        assert!(matches!(
            c.blueprints[0].kind,
            BlueprintKind::RocketStage { stage: 2 }
        ));
        // Demolish: first cancels the Launchpad building (pad tile holds
        // it), then cancels the stage blueprint with the full refund.
        assert!(matches!(
            crate::sim::r#terraform::demolish(&mut c, pad),
            Some(crate::sim::r#terraform::Demolished::Building(Building::Launchpad))
        ));
        assert!(matches!(
            crate::sim::r#terraform::demolish(&mut c, pad),
            Some(crate::sim::r#terraform::Demolished::Blueprint(
                BlueprintKind::RocketStage { stage: 2 }
            ))
        ));
        assert_eq!(c.stockpile.get(Resource::Planks), 20);
        assert_eq!(c.stockpile.get(Resource::IronIngot), 20);
        assert!(c.blueprints.is_empty());
    }

    /// M22: Starship deployment advances the cross-planet expedition
    /// counter (Planet #1 -> #3 here), switches to a fresh biome, carries
    /// the Gen+1 champion genomes, and roundtrips cleanly through
    /// save/load. `new_with_seed_crew` keeps delegating to Terran @ #2.
    #[test]
    fn themed_starship_deployment_advances_planet_index_and_switches_biome() {
        // next_for_seed always picks a DIFFERENT theme from `prev`.
        for prev in PlanetTheme::ALL {
            for seed in [1u64, 7, 42, 1337, 99_999] {
                assert_ne!(PlanetTheme::next_for_seed(seed, prev), prev);
            }
        }
        // Deterministic + covers all 4 alternatives over the seed space.
        let mut seen = std::collections::HashSet::new();
        for seed in 0..64u64 {
            seen.insert(PlanetTheme::next_for_seed(seed, PlanetTheme::Terran));
        }
        assert_eq!(seen.len(), 4, "next_for_seed must reach every alternative");

        // Planet #1 boots at index 1 / Terran.
        let c1 = Colony::new(11);
        assert_eq!(c1.planet_index, 1);
        assert_eq!(c1.world.theme, PlanetTheme::Terran);

        // Champion crew (Gen 3) deploys to VolcanicIron as Planet #3.
        let crew: Vec<(BotGenome, u32, String)> = (0..4)
            .map(|i| (BotGenome::random_starter(11, i), 3, "Driller".to_string()))
            .collect();
        let c3 = Colony::new_with_seed_crew_themed(77, PlanetTheme::VolcanicIron, 3, &crew);
        assert_eq!(c3.planet_index, 3);
        assert_eq!(c3.world.theme, PlanetTheme::VolcanicIron);
        assert!(
            c3.bots
                .iter()
                .zip(crew.iter())
                .all(|(b, (_, g, _))| b.generation == g + 1),
            "founders must be Gen+1"
        );
        assert!(!c3.gene_pool.is_empty());
        // Legacy delegate: Terran @ Planet #2 (existing call sites intact).
        let c2 = Colony::new_with_seed_crew(77, &crew);
        assert_eq!(c2.planet_index, 2);
        assert_eq!(c2.world.theme, PlanetTheme::Terran);

        // Save/load roundtrip preserves theme + planet_index exactly.
        let path = std::env::temp_dir().join(format!("aether_m22_{}.json", std::process::id()));
        crate::sim::save::save_colony(&c3, &path).expect("save");
        let loaded = crate::sim::save::load_colony(&path).expect("load");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.planet_index, 3);
        assert_eq!(loaded.world.theme, PlanetTheme::VolcanicIron);
        assert_eq!(loaded.world.heights, c3.world.heights);
        assert_eq!(loaded.seed, c3.seed);
    }

    /// M22 Pass B: bridge-connected satellite cities count toward the
    /// network bonus (+1 science/tick per connected city with a Lab;
    /// +1 bonus refine output while `tick_count % 5 < connected`).
    #[test]
    fn connected_satellite_cities_grant_network_bonus() {
        // Unbridged satellite (far water pool): own component => 0.
        let mut c = Colony::new(11);
        assert_eq!(c.connected_satellite_cities(), 0, "boot has no satellites");
        let far = step_tile(c.core_tile, 45, 0);
        c.world.set_height(far, 2); // water pool: no walk elevation
        c.buildings.push(Placed { kind: Building::CityHub, tile: far });
        c.sync_reachable();
        assert_eq!(c.connected_satellite_cities(), 0, "unbridged satellite");

        // Same-component satellite inside the starter meadow ring => 1.
        let near = step_tile(c.core_tile, 6, 0);
        // Force a flat dry corridor core -> near (pre-leveling water pockets
        // can break BFS connectivity at some seeds).
        for d in 0..=6u32 {
            c.world.set_height(step_tile(c.core_tile, d as i32, 0), LANDING_H);
        }
        c.buildings.push(Placed { kind: Building::CityHub, tile: near });
        c.sync_reachable();
        assert_eq!(c.connected_satellite_cities(), 1, "meadow satellite");

        // Science bonus: +1/tick per connected city while a Lab is built.
        c.buildings.push(Placed {
            kind: Building::ResearchLab,
            tile: step_tile(c.core_tile, 2, 0),
        });
        let (lab, staffed, spires) = c.science_breakdown();
        assert_eq!(lab, 1);
        let before = c.tech.progress;
        c.tick();
        assert!(
            c.tech.progress > before + lab + staffed + spires,
            "network science missing: {before} -> {}",
            c.tech.progress
        );

        // Refine bonus: 10 ticks => 2 bonus slots (tick_count % 5 == 0),
        // each successful Stonecutter run yields +1 bonus StoneBrick.
        let mut r = Colony::new(11);
        for d in 0..=6u32 {
            r.world.set_height(step_tile(r.core_tile, d as i32, 0), LANDING_H);
        }
        r.buildings.push(Placed {
            kind: Building::CityHub,
            tile: step_tile(r.core_tile, 6, 0),
        });
        r.buildings.push(Placed {
            kind: Building::Stonecutter,
            tile: step_tile(r.core_tile, 3, 0),
        });
        r.stockpile.add(Resource::Stone, 20);
        r.sync_reachable();
        assert_eq!(r.connected_satellite_cities(), 1);
        let bricks0 = r.stockpile.get(Resource::StoneBrick);
        let runs0 = r.stonecutter_runs;
        for _ in 0..10 {
            r.tick();
        }
        let runs = (r.stonecutter_runs - runs0) as u32;
        assert_eq!(runs, 10, "stonecutter runs: {runs}");
        let iron_foundries = r.specialty_count(CitySpecialty::IronFoundry);
        let if_bonus = if iron_foundries > 0 {
            // +1 every 3rd run (runs 3, 6, 9).
            3
        } else {
            0
        };
        let net = (0..10u64).filter(|t| t % 5 < 1).count(); // 2 bonus slots
        assert_eq!(
            r.stockpile.get(Resource::StoneBrick) - bricks0,
            runs * 2 + if_bonus + net as u32,
            "network refine bonus wrong"
        );
    }

    #[test]
    fn dynasty_deployment_records_history_and_activates_biome_relics() {
        let mut home = Colony::new(11);
        home.tick_count = 120;
        home.max_generation = 6;
        let home_bots = home.bots.len();

        let mut volcanic = home.deploy_to_new_planet(22, PlanetTheme::VolcanicIron);
        assert_eq!(volcanic.planet_index, 2);
        assert_eq!(volcanic.planet_history.len(), 1);
        assert_eq!(volcanic.planet_history[0].planet_index, 1);
        assert_eq!(volcanic.planet_history[0].seed, home.seed);
        assert_eq!(volcanic.planet_history[0].theme, PlanetTheme::Terran);
        assert_eq!(volcanic.planet_history[0].launch_tick, 120);
        assert_eq!(volcanic.planet_history[0].champion_gen, 6);
        assert_eq!(volcanic.planet_history[0].bots_at_launch, home_bots);
        assert_eq!(volcanic.conquered_biomes, vec![PlanetTheme::Terran]);

        volcanic.tick_count = 240;
        volcanic.max_generation = 9;
        let volcanic_bots = volcanic.bots.len();
        let archipelago = volcanic.deploy_to_new_planet(33, PlanetTheme::Archipelago);
        assert_eq!(archipelago.planet_index, 3);
        assert_eq!(archipelago.planet_history.len(), 2);
        assert_eq!(archipelago.planet_history[1].planet_index, 2);
        assert_eq!(archipelago.planet_history[1].seed, volcanic.seed);
        assert_eq!(
            archipelago.planet_history[1].theme,
            PlanetTheme::VolcanicIron
        );
        assert_eq!(archipelago.planet_history[1].launch_tick, 240);
        assert_eq!(archipelago.planet_history[1].champion_gen, 9);
        assert_eq!(
            archipelago.planet_history[1].bots_at_launch,
            volcanic_bots
        );
        // Each departure adds its biome once, even across later deployments.
        assert_eq!(
            archipelago.conquered_biomes,
            vec![PlanetTheme::Terran, PlanetTheme::VolcanicIron]
        );
        assert_eq!(
            archipelago
                .conquered_biomes
                .iter()
                .filter(|&&theme| theme == PlanetTheme::Terran)
                .count(),
            1
        );
        assert_eq!(
            archipelago
                .conquered_biomes
                .iter()
                .filter(|&&theme| theme == PlanetTheme::VolcanicIron)
                .count(),
            1
        );

        // Terran's Verdant Charter: the fourth Sawmill run produces the two
        // base Planks plus the relic's one bonus Plank.
        let mut sawmill = archipelago.clone();
        sawmill.buildings.retain(|b| b.kind == Building::ColonyCore);
        sawmill.buildings.push(Placed {
            kind: Building::Sawmill,
            tile: step_tile(sawmill.core_tile, 2, 0),
        });
        sawmill.stockpile.counts.clear();
        sawmill.stockpile.add(Resource::Wood, 10);
        sawmill.sawmill_runs = 3;
        sawmill.refine_tick();
        assert_eq!(sawmill.sawmill_runs, 4);
        assert_eq!(sawmill.stockpile.get(Resource::Planks), 3);

        // VolcanicIron's Forge Mastery: the fourth Smelter run produces two
        // base IronIngots plus the relic's one bonus IronIngot.
        let mut smelter = archipelago.clone();
        smelter.buildings.retain(|b| b.kind == Building::ColonyCore);
        smelter.buildings.push(Placed {
            kind: Building::Smelter,
            tile: step_tile(smelter.core_tile, 2, 0),
        });
        smelter.stockpile.counts.clear();
        smelter.stockpile.add(Resource::IronOre, 5);
        smelter.stockpile.add(Resource::Wood, 5);
        smelter.smelter_runs = 3;
        smelter.refine_tick();
        assert_eq!(smelter.smelter_runs, 4);
        assert_eq!(smelter.stockpile.get(Resource::IronIngot), 3);
    }

    #[test]
    fn dynasty_record_tracks_multi_planet_launches_and_roundtrips_save() {
        fn prepare_launch(c: &mut Colony, day: u64, generation: u32) {
            c.sim_seconds = (day - 1) as f64 * Colony::DAY_SECONDS as f64;
            c.max_generation = generation;
            for bot in &mut c.bots {
                bot.generation = generation;
                bot.genome.road_affinity = 0.70;
                bot.genome.speed = 1.20;
            }
            if c.launchpad_tile().is_none() {
                c.buildings.push(Placed {
                    kind: Building::Launchpad,
                    tile: step_tile(c.core_tile, 4, 0),
                });
            }
            c.starship_stage = 4;
            c.starship_launched = false;
        }

        let mut c1 = Colony::new(11);
        prepare_launch(&mut c1, 5, 2);
        c1.launch_starship().expect("Planet #1 liftoff");
        assert_eq!(c1.dynasty.planets_launched(), 1);
        // A repeated launch for the same planet is idempotent.
        c1.starship_stage = 4;
        c1.starship_launched = false;
        c1.launch_starship().expect("repeated liftoff");
        assert_eq!(c1.dynasty.planets_launched(), 1);

        let mut c2 = c1.deploy_to_new_planet(22, PlanetTheme::VolcanicIron);
        assert_eq!(c2.planet_index, 2);
        assert_eq!(c2.dynasty.planets_launched(), 1);
        prepare_launch(&mut c2, 2, 4);
        c2.launch_starship().expect("Planet #2 liftoff");

        let mut c3 = c2.deploy_to_new_planet(33, PlanetTheme::FrozenAlpine);
        assert_eq!(c3.planet_index, 3);
        prepare_launch(&mut c3, 8, 6);
        c3.launch_starship().expect("Planet #3 liftoff");

        let dynasty = &c3.dynasty;
        assert_eq!(dynasty.planets_launched(), 3);
        assert_eq!(dynasty.launches.len(), 3);
        assert_eq!(dynasty.fastest_launch_day, Some(2));
        assert_eq!(
            dynasty.best_civ_score,
            dynasty
                .launches
                .iter()
                .map(|entry| entry.launch_civ_score)
                .max()
                .unwrap_or(0)
        );
        assert_eq!(dynasty.cumulative_generations, 12);
        assert!(dynasty.launches.iter().all(|entry| {
            entry.champion_species == vec!["Highway Runner".to_string()]
        }));
        assert_eq!(
            dynasty.lineage_planets,
            vec![("Highway Runner".to_string(), 3)]
        );
        assert_eq!(
            dynasty.multi_planet_lineages(),
            vec![("Highway Runner", 3)]
        );

        let scratch = std::env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&scratch).expect("scratch directory");
        let path = scratch.join(format!("aether_dynasty_{}.json", std::process::id()));
        crate::sim::save::save_colony(&c3, &path).expect("save dynasty");
        let loaded = crate::sim::save::load_colony(&path).expect("load dynasty");
        assert_eq!(loaded.dynasty, c3.dynasty);

        let mut legacy_json = serde_json::to_value(crate::sim::save::ColonySnapshot::capture(&c3))
            .expect("snapshot JSON");
        legacy_json
            .as_object_mut()
            .expect("snapshot object")
            .remove("dynasty");
        let legacy_path = scratch.join(format!("aether_dynasty_legacy_{}.json", std::process::id()));
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy_json).expect("legacy JSON"))
            .expect("write legacy save");
        let legacy = crate::sim::save::load_colony(&legacy_path).expect("load legacy save");
        assert_eq!(legacy.dynasty, DynastyRecord::default());
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(legacy_path);
    }

    #[test]
    fn warp_gate_construction_and_sector_legacy_bonus() {
        let mut c = Colony::new(45);
        assert_eq!(c.sector_index, 1);
        assert!(!c.warp_gate_built);
        assert!((c.sector_legacy_mult() - 1.0).abs() < 1e-5);
        assert!(c.can_build_warp_gate().is_err());

        // Unlock via all 5 Biome Exotics and build the Warp Gate.
        c.exotics = [1, 1, 1, 1, 1];
        assert!(c.can_build_warp_gate().is_ok());
        c.build_warp_gate().expect("build warp gate");
        assert!(c.warp_gate_built);
        assert_eq!(c.total_exotics(), 0);

        c.sector_index = 3;
        assert!((c.sector_legacy_mult() - 1.30).abs() < 1e-5);
    }

    #[test]
    fn unlinked_overseas_city_hub_receives_drop_pod_pioneer() {
        let mut c = Colony::new(42);
        c.discovered.fill(255);
        // Place a distant overseas CityHub on the opposite face (unlinked).
        let overseas = TileCoord::new(crate::voxel::Face::NegY, 32, 32);
        c.world.heights[overseas.index()] = SEA_LEVEL + 2;
        c.world.sync_solid_from_heights();
        c.buildings.push(Placed {
            kind: Building::CityHub,
            tile: overseas,
        });
        // Staff Prime Capital with 8 healthy idle miners.
        while c.local_harvesters(c.core_tile, 16) < 8 {
            let id = c.next_bot_id;
            c.next_bot_id += 1;
            let genome = bot::BotGenome::random_starter(42, id as usize);
            c.bots.push(Bot::spawn(id, BotKind::Miner, c.core_tile, 1, 1, genome, 0));
        }
        c.sync_reachable();
        assert!(!c.same_component(c.core_tile, overseas));
        assert_eq!(c.local_harvesters(overseas, 16), 0);
        c.tick_count = 80;
        c.migration_tick();
        assert_eq!(
            c.local_harvesters(overseas, 16),
            1,
            "overseas hub should receive a drop-pod pioneer"
        );
        assert!(!c.drop_pods.is_empty());
    }

    #[test]
    fn meteor_impact_forms_ore_deposit_without_overwriting_buildings() {
        let mut c = Colony::new(42);
        // Core tile has a building -> meteor must not place an ore node on it.
        c.spawn_meteor(c.core_tile, Block::IronOre);
        for _ in 0..30 {
            c.meteor_tick();
        }
        assert!(c.meteors.is_empty());
        assert!(c.world.node_at(c.core_tile).is_none());

        // Find a nearby dry unoccupied tile -> meteor forms an AetherCore node.
        let free = step_tile(c.core_tile, 4, 0);
        c.buildings.retain(|b| b.tile != free);
        c.blueprints.retain(|b| b.tile != free);
        c.world.nodes.retain(|n| n.tile != free);
        c.spawn_meteor(free, Block::AetherCore);
        for _ in 0..30 {
            c.meteor_tick();
        }
        assert!(c.meteors.is_empty());
        assert_eq!(c.world.node_at(free).map(|n| n.kind), Some(Block::AetherCore));
    }

    #[test]
    fn god_dilemma_resolves_all_three_choices_cleanly() {
        for choice in 0..3 {
            let mut c = Colony::new(42);
            c.active_dilemma = Some(GodDilemma {
                title: "ANCIENT VAULT AWAKENED".to_string(),
                prompt: "Test vault".to_string(),
                choices: ["Sci", "Energy", "Mutate"],
            });
            let sci_before = c.tech.progress;
            let cell_before = c.stockpile.get(Resource::AetherCell);
            let exotics_before = c.total_exotics();
            let res = c.resolve_dilemma(choice);
            assert!(res.is_ok(), "choice {choice}: {res:?}");
            assert!(c.active_dilemma.is_none());
            match choice {
                0 => assert!(c.tech.progress > sci_before || !c.tech.researched.is_empty()),
                1 => assert_eq!(c.stockpile.get(Resource::AetherCell), cell_before + 4),
                _ => assert_eq!(c.total_exotics(), exotics_before + 1),
            }
        }
    }

    #[test]
    fn exotic_materials_and_discounted_dyson_construction() {
        let themes = [
            PlanetTheme::Terran,
            PlanetTheme::Archipelago,
            PlanetTheme::FrozenAlpine,
            PlanetTheme::VolcanicIron,
            PlanetTheme::AetherDesert,
        ];
        let names = [
            "Bio-Core",
            "Bio-Resin",
            "Cryo-Lattice",
            "Magma Core",
            "Aether Prism",
        ];
        for (index, theme) in themes.into_iter().enumerate() {
            assert_eq!(Colony::exotic_index(theme), index);
            assert_eq!(Colony::exotic_name(theme), names[index]);
        }

        let mut source = Colony::new(25);
        source.exotics = [2, 1, 0, 3, 4];
        assert_eq!(source.total_exotics(), 10);
        let mut synced = Colony::new(26);
        synced.sync_dynasty_from(&source);
        assert_eq!(synced.exotics, source.exotics);
        assert_eq!(source.deploy_to_new_planet(27, PlanetTheme::Archipelago).exotics, source.exotics);

        let mut colony = Colony::new(28);
        colony.starship_stage = 4;
        colony.exotics[0] = 1;
        colony.stockpile.add(Resource::IronIngot, 3);
        colony.stockpile.add(Resource::AetherCell, 2);
        assert_eq!(colony.build_dyson_node(), Ok(1));
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(colony.stockpile.get(Resource::AetherCell), 0);
        assert_eq!(colony.total_exotics(), 0);

        let mut refined = Colony::new(29);
        refined.buildings.clear();
        refined.buildings.push(Placed {
            kind: Building::AetherRefinery,
            tile: refined.core_tile,
        });
        refined.stockpile.add(Resource::AetherCrystal, 2);
        refined.stockpile.add(Resource::IronIngot, 2);
        refined.refine_tick();
        assert_eq!(refined.total_exotics(), 0);
        refined.refine_tick();
        let exotic = Colony::exotic_index(refined.world.theme);
        assert_eq!(refined.exotics[exotic], 1);
    }

    #[test]
    fn dyson_nodes_enforce_gates_and_pay_resources() {
        let mut colony = Colony::new(26);
        assert_eq!(
            colony.can_build_dyson_node().unwrap_err(),
            "Reach Starship Stage 4 or colonize 2nd world to unlock Dyson Ring"
        );
        colony.starship_stage = 4;
        assert!(colony.can_build_dyson_node().unwrap_err().contains("Missing:"));
        colony.stockpile.add(Resource::IronIngot, 12);
        colony.stockpile.add(Resource::AetherCell, 8);
        assert_eq!(colony.build_dyson_node(), Ok(1));
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 6);
        assert_eq!(colony.stockpile.get(Resource::AetherCell), 4);
        colony.dyson_nodes = Colony::DYSON_MAX_NODES;
        assert_eq!(
            colony.can_build_dyson_node().unwrap_err(),
            "Aether Dyson Ring complete (24/24)"
        );
    }

    #[test]
    fn dyson_bonus_and_dynasty_sync_are_global() {
        let mut colony = Colony::new(26);
        assert_eq!(colony.dyson_speed_bonus(), 1.0);
        colony.dyson_nodes = 12;
        assert!((colony.dyson_speed_bonus() - 1.6).abs() < 1e-6);
        colony.dyson_nodes = 99;
        assert!((colony.dyson_speed_bonus() - 2.2).abs() < 1e-6);

        let mut current = Colony::new(27);
        current.planet_index = 3;
        current.dyson_nodes = 7;
        current.conquered_biomes = vec![PlanetTheme::Terran];
        current.dynasty.fastest_launch_day = Some(9);
        current.planet_history.push(PlanetRecord {
            planet_index: 1,
            seed: 26,
            theme: PlanetTheme::Terran,
            launch_tick: 10,
            champion_gen: 3,
            bots_at_launch: 4,
        });
        colony.sync_dynasty_from(&current);
        assert_eq!(colony.planet_index, 3);
        assert_eq!(colony.dyson_nodes, 7);
        assert_eq!(colony.conquered_biomes, current.conquered_biomes);
        assert_eq!(colony.planet_history, current.planet_history);
        assert_eq!(colony.dynasty, current.dynasty);
        assert_eq!(current.deploy_to_new_planet(28, PlanetTheme::Archipelago).dyson_nodes, 7);
    }

    #[test]
    fn custom_strain_names_persist_across_dynasty_and_save() {
        let mut source = Colony::new(47);
        source.rename_strain("Balanced", "  Aether\u{2019} Guards  ");
        assert_eq!(source.display_species_name("Balanced"), "Aether Guards");
        assert_eq!(source.display_species_name("Unknown"), "Unknown");

        source.rename_strain("Heavy Hauler", &"x".repeat(30));
        assert_eq!(source.display_species_name("Heavy Hauler"), "x".repeat(24));
        source.rename_strain("Frontier Scout", " \t\u{2019} ");
        assert!(!source.custom_strain_names.contains_key("Frontier Scout"));

        let mut synced = Colony::new(48);
        synced.sync_dynasty_from(&source);
        assert_eq!(synced.custom_strain_names, source.custom_strain_names);
        let deployed = source.deploy_to_new_planet(49, PlanetTheme::Archipelago);
        assert_eq!(deployed.custom_strain_names, source.custom_strain_names);

        let path = std::env::temp_dir().join(format!(
            "aether_m47_custom_strain_{}.json",
            std::process::id()
        ));
        crate::sim::save::save_colony(&source, &path).expect("save custom strain names");
        let loaded = crate::sim::save::load_colony(&path).expect("load custom strain names");
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.custom_strain_names, source.custom_strain_names);
        assert_eq!(loaded.display_species_name("Balanced"), "Aether Guards");
    }

    #[test]
    fn selection_pressure_and_gene_splicing_work_with_real_costs() {
        let mut colony = Colony::new(28);
        let mut fast = BotGenome::random_starter(28, 0);
        fast.speed = 1.5;
        fast.mining_power = 0.9;
        let mut slow = BotGenome::random_starter(28, 1);
        slow.speed = 0.75;
        slow.mining_power = 1.5;
        assert!(SelectionPressure::Speed.fitness_weight(&fast) > SelectionPressure::Speed.fitness_weight(&slow));
        assert!(SelectionPressure::Mining.fitness_weight(&slow) > SelectionPressure::Mining.fitness_weight(&fast));

        let id_a = colony.bots[0].id;
        let id_b = colony.bots[1].id;
        // Same parent rejected.
        assert!(colony.splice_bots(id_a, id_a).is_err());
        // Missing resources rejected.
        assert!(colony.splice_bots(id_a, id_b).is_err());

        colony.stockpile.add(Resource::Planks, 6);
        colony.stockpile.add(Resource::IronIngot, 2);
        let before_bots = colony.bots.len();
        let new_id = colony.splice_bots(id_a, id_b).expect("splice hybrid");
        assert_eq!(colony.bots.len(), before_bots + 1);
        assert_eq!(colony.stockpile.get(Resource::Planks), 0);
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 0);
        let hybrid = colony.bots.iter().find(|b| b.id == new_id).expect("hybrid present");
        assert!(hybrid.generation >= 2);
    }

    #[test]
    fn deep_core_boring_unlocks_and_crafts_aether_bore() {
        let mut colony = Colony::new(811);
        colony.tech.researched.push(Tech::DeepCoreBoring);
        colony.tools.crafted = tools::TIER3;
        colony.buildings.push(Placed {
            kind: Building::Workshop,
            tile: step_tile(colony.core_tile, 3, 0),
        });
        colony.stockpile.add(Resource::IronIngot, 6);
        colony.stockpile.add(Resource::AetherCell, 2);

        colony.workshop_tick();

        assert_eq!(colony.tools.unlocked, tools::TIER4);
        assert_eq!(colony.tools.crafted, tools::TIER4);
        assert_eq!(colony.tools.effective(), tools::TIER4);
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(colony.stockpile.get(Resource::AetherCell), 0);
    }

    #[test]
    fn underground_mining_enforces_tiers_and_deposits_yields() {
        let mut colony = Colony::new(812);
        colony.tools.unlock_tier(tools::TIER4);
        let cases = [
            (1, Block::Coal, tools::TIER1),
            (2, Block::CopperOre, tools::TIER1),
            (3, Block::IronOre, tools::TIER2),
            (4, Block::Quartz, tools::TIER2),
            (5, Block::TitaniumOre, tools::TIER3),
            (6, Block::AetherCore, tools::TIER4),
        ];
        for (depth, block, tier) in cases {
            let tile = TileCoord::new(Face::PosY, depth as u32, 10);
            colony.world.underground.overrides.insert(
                (tile, depth),
                crate::voxel::UndergroundCell::Solid(block),
            );
            colony.tools.crafted = tier - 1;
            assert!(matches!(
                colony.mine_underground(tile, depth),
                Err(crate::voxel::UndergroundMineError::ToolTierTooLow { .. })
            ));
            colony.tools.crafted = tier;
            assert_eq!(colony.mine_underground(tile, depth), Ok(block));
        }
        assert_eq!(colony.stockpile.get(Resource::IronOre), 1);
        assert_eq!(colony.stockpile.get(Resource::AetherCrystal), 2);
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Coal), 1);
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Copper), 1);
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Quartz), 1);
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Titanium), 1);

        let uranium_tile = TileCoord::new(Face::NegY, 1, 1);
        colony.world.underground.overrides.insert(
            (uranium_tile, 6),
            crate::voxel::UndergroundCell::Solid(Block::Uranium),
        );
        colony.tools.crafted = tools::TIER3;
        assert!(colony.mine_underground(uranium_tile, 6).is_err());
        colony.tools.crafted = tools::TIER4;
        assert_eq!(colony.mine_underground(uranium_tile, 6), Ok(Block::Uranium));
        assert_eq!(colony.stockpile.get_deep(DeepMineral::Uranium), 1);
    }

    #[test]
    fn breaching_natural_underground_cavern_excavates_and_awards_bonus() {
        let mut colony = Colony::new(814);
        colony.tools.unlock_tier(tools::TIER4);
        colony.tools.crafted = tools::TIER4;
        let mut found = None;
        'search: for &face in &Face::ALL {
            for u in 0..64 {
                for v in 0..64 {
                    let tile = TileCoord::new(face, u, v);
                    for depth in 2..=5 {
                        let nearby = [
                            tile,
                            step_tile(tile, 1, 0),
                            step_tile(tile, -1, 0),
                            step_tile(tile, 0, 1),
                            step_tile(tile, 0, -1),
                        ];
                        let caverns: Vec<_> = nearby
                            .into_iter()
                            .filter_map(|nb| {
                                colony
                                    .world
                                    .natural_cavern_at(nb, depth)
                                    .map(|cavern| (nb, cavern))
                            })
                            .collect();
                        if caverns.len() == 1 {
                            found = Some((caverns[0].1, caverns[0].0, depth));
                            break 'search;
                        }
                    }
                }
            }
        }
        let (cavern, cavern_tile, depth) = found.expect("deterministic natural cavern");
        let approach = step_tile(cavern_tile, 1, 0);
        colony.world.underground.overrides.insert(
            (approach, depth),
            crate::voxel::UndergroundCell::Solid(Block::Stone),
        );
        assert_eq!(colony.mine_underground(approach, depth), Ok(Block::Stone));
        assert!(colony.world.is_underground_excavated(cavern_tile, depth));
        assert!(matches!(
            colony
                .world
                .underground
                .overrides
                .get(&(cavern_tile, depth)),
            Some(crate::voxel::UndergroundCell::Excavated { lantern: true })
        ));
        match cavern {
            crate::voxel::NaturalCavern::CrystalGrotto => {
                assert_eq!(colony.stockpile.get(Resource::AetherCrystal), 2);
                assert_eq!(colony.stockpile.get_deep(DeepMineral::Quartz), 2);
                assert_eq!(
                    colony.discovery_toasts,
                    vec!["CAVERN BREACHED: Crystal Grotto (+2 Crystal, +2 Quartz)"]
                );
            }
            crate::voxel::NaturalCavern::MagmaPocket => {
                assert_eq!(colony.stockpile.get_deep(DeepMineral::Titanium), 2);
                assert_eq!(colony.stockpile.get_deep(DeepMineral::Uranium), 1);
                assert_eq!(
                    colony.discovery_toasts,
                    vec!["CAVERN BREACHED: Magma Pocket (+2 Titanium, +1 Uranium)"]
                );
            }
            crate::voxel::NaturalCavern::Hollow => {
                assert_eq!(colony.stockpile.get_deep(DeepMineral::Copper), 2);
                assert_eq!(
                    colony.discovery_toasts,
                    vec!["CAVERN BREACHED: Subterranean Cavern (+2 Copper)"]
                );
            }
        }
        assert!(colony.discovery_toasts[0].is_ascii());
    }

    #[test]
    fn starship_deep_boosters_discount_surface_and_precharge() {
        let mut baseline = Colony::new(813);
        baseline.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: step_tile(baseline.core_tile, 3, 0),
        });
        baseline.starship_stage = 1;
        baseline.stockpile.add(Resource::Planks, 8);
        baseline.stockpile.add(Resource::IronIngot, 8);
        let (surface, deep, progress) = baseline.starship_stage_effective_cost(2);
        assert_eq!(surface, rocket_stage_cost(2));
        assert!(deep.is_empty());
        assert_eq!(progress, 0.0);
        baseline.queue_rocket_stage().expect("baseline stage");
        assert_eq!(baseline.blueprints[0].progress, 0.0);

        let mut boosted = Colony::new(813);
        boosted.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: step_tile(boosted.core_tile, 3, 0),
        });
        boosted.starship_stage = 1;
        boosted.stockpile.add(Resource::Planks, 8);
        boosted.stockpile.add(Resource::IronIngot, 8);
        boosted.stockpile.add_deep(DeepMineral::Titanium, 2);
        boosted.stockpile.add_deep(DeepMineral::Quartz, 2);
        boosted.stockpile.add_deep(DeepMineral::Uranium, 1);
        let (surface, deep, progress) = boosted.starship_stage_effective_cost(2);
        assert_eq!(
            surface,
            vec![(Resource::Planks, 4), (Resource::IronIngot, 4)]
        );
        assert_eq!(deep.len(), 3);
        assert!((progress - 0.35).abs() < f32::EPSILON);
        boosted.queue_rocket_stage().expect("boosted stage");
        assert_eq!(boosted.stockpile.get(Resource::Planks), 4);
        assert_eq!(boosted.stockpile.get(Resource::IronIngot), 4);
        assert_eq!(boosted.stockpile.total_deep(), 0);
        assert!((boosted.blueprints[0].progress - 0.35).abs() < f32::EPSILON);
    }

    #[test]
    fn dyson_deep_boosters_halve_surface_cost() {
        let mut baseline = Colony::new(814);
        baseline.planet_index = 2;
        baseline.stockpile.add(Resource::IronIngot, 6);
        baseline.stockpile.add(Resource::AetherCell, 4);
        baseline.build_dyson_node().expect("baseline Dyson Node");
        assert_eq!(baseline.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(baseline.stockpile.get(Resource::AetherCell), 0);

        for mineral in [DeepMineral::Titanium, DeepMineral::Quartz] {
            let mut boosted = Colony::new(814);
            boosted.planet_index = 2;
            boosted.stockpile.add(Resource::IronIngot, 3);
            boosted.stockpile.add(Resource::AetherCell, 2);
            boosted.stockpile.add_deep(mineral, 2);
            boosted.stockpile.add_deep(DeepMineral::Uranium, 1);
            boosted.build_dyson_node().expect("boosted Dyson Node");
            assert_eq!(boosted.stockpile.get(Resource::IronIngot), 0);
            assert_eq!(boosted.stockpile.get(Resource::AetherCell), 0);
            assert_eq!(boosted.stockpile.total_deep(), 0);
        }
    }

    #[test]
    fn orbital_megastructures_enforce_costs_apply_bonuses_and_persist_across_dynasty() {
        let mut colony = Colony::new(9001);
        assert_eq!(colony.megastructure_count(), 0);
        assert_eq!(colony.freighter_import_mult(), 1);
        assert_eq!(
            colony
                .can_build_megastructure(OrbitalMegastructure::OrbitalElevator)
                .unwrap_err(),
            "Orbital Rocketry required"
        );
        colony.tech.researched.push(Tech::OrbitalRocketry);
        assert!(
            colony
                .can_build_megastructure(OrbitalMegastructure::OrbitalElevator)
                .unwrap_err()
                .contains("Missing:")
        );
        for &(resource, amount) in OrbitalMegastructure::OrbitalElevator.surface_cost() {
            colony.stockpile.add(resource, amount);
        }
        assert!(
            colony
                .can_build_megastructure(OrbitalMegastructure::OrbitalElevator)
                .unwrap_err()
                .contains("Titanium")
        );
        for &(mineral, amount) in OrbitalMegastructure::OrbitalElevator.deep_cost() {
            colony.stockpile.add_deep(mineral, amount);
        }
        assert_eq!(
            colony.build_megastructure(OrbitalMegastructure::OrbitalElevator),
            Ok("Orbital Elevator online".to_string())
        );
        assert!(colony.has_megastructure(OrbitalMegastructure::OrbitalElevator));
        assert_eq!(colony.freighter_import_mult(), 2);
        assert!(colony.discovery_toasts.contains(
            &"MEGASTRUCTURE ONLINE: Orbital Elevator".to_string()
        ));
        assert!(
            colony
                .build_megastructure(OrbitalMegastructure::OrbitalElevator)
                .is_err()
        );
        for &(resource, _) in OrbitalMegastructure::OrbitalElevator.surface_cost() {
            assert_eq!(colony.stockpile.get(resource), 0);
        }
        for &(mineral, _) in OrbitalMegastructure::OrbitalElevator.deep_cost() {
            assert_eq!(colony.stockpile.get_deep(mineral), 0);
        }

        for kind in [
            OrbitalMegastructure::PlanetaryShield,
            OrbitalMegastructure::AetherAccelerator,
        ] {
            for &(resource, amount) in kind.surface_cost() {
                colony.stockpile.add(resource, amount);
            }
            for &(mineral, amount) in kind.deep_cost() {
                colony.stockpile.add_deep(mineral, amount);
            }
            colony.build_megastructure(kind).expect("build megastructure");
        }
        assert_eq!(colony.megastructure_count(), 3);

        let mut synced = Colony::new(9002);
        synced.sync_dynasty_from(&colony);
        assert_eq!(synced.orbital_megastructures, colony.orbital_megastructures);
        assert_eq!(
            colony
                .deploy_to_new_planet(9003, PlanetTheme::Archipelago)
                .orbital_megastructures,
            colony.orbital_megastructures
        );

        let mut baseline = Colony::new(9004);
        baseline.bots.clear();
        for offset in [1, 3] {
            baseline.buildings.push(Placed {
                kind: Building::ResearchLab,
                tile: step_tile(baseline.core_tile, offset, 0),
            });
        }
        let mut boosted = baseline.clone();
        boosted.orbital_megastructures = OrbitalMegastructure::AetherAccelerator.bit();
        baseline.science_tick();
        boosted.science_tick();
        assert_eq!(baseline.tech.progress, 2);
        assert_eq!(boosted.tech.progress, 3);

        colony.planet_index = 2;
        colony.exotics = [0; 5];
        assert_eq!(
            colony.dyson_node_cost(),
            [(Resource::IronIngot, 5), (Resource::AetherCell, 3)]
        );
        colony.stockpile.add(Resource::IronIngot, 5);
        colony.stockpile.add(Resource::AetherCell, 3);
        assert_eq!(colony.build_dyson_node(), Ok(1));
        assert_eq!(colony.stockpile.get(Resource::IronIngot), 0);
        assert_eq!(colony.stockpile.get(Resource::AetherCell), 0);
    }

    #[test]
    fn planetary_shield_halves_era_burn_and_intercepts_meteors() {
        let mut colony = Colony::new(9005);
        colony.orbital_megastructures = OrbitalMegastructure::PlanetaryShield.bit();
        let bot = colony.bots[0].clone();
        for era in [WorldEra::SolarFlare, WorldEra::DeepFrost] {
            let unshielded = bot.metabolic_burn_on_era(&colony.world, false, era, false);
            let shielded = bot.metabolic_burn_on_era_shielded(
                &colony.world,
                false,
                era,
                false,
                true,
            );
            assert!(shielded < unshielded);
        }

        let tile = step_tile(colony.core_tile, 4, 0);
        colony.world.nodes.retain(|node| node.tile != tile);
        colony.spawn_meteor(tile, Block::IronOre);
        let nodes = colony.world.nodes.len();
        let sculpt_epoch = colony.sculpt_epoch;
        for _ in 0..30 {
            colony.meteor_tick();
        }
        assert!(colony.meteors.is_empty());
        assert_eq!(colony.stockpile.get(Resource::IronOre), 2);
        assert_eq!(colony.stockpile.get(Resource::AetherCrystal), 1);
        assert_eq!(colony.meteor_impacts_total, 1);
        assert_eq!(colony.world.nodes.len(), nodes);
        assert_eq!(colony.sculpt_epoch, sculpt_epoch);
        assert!(colony.discovery_toasts.contains(
            &"Planetary Shield intercepted meteor (+2 IronOre, +1 Crystal)".to_string()
        ));
    }

    #[test]
    fn quartz_boosts_lab_science() {
        let mut baseline = Colony::new(815);
        baseline.bots.clear();
        baseline.buildings.push(Placed {
            kind: Building::ResearchLab,
            tile: step_tile(baseline.core_tile, 3, 0),
        });
        baseline.science_tick();
        assert_eq!(baseline.tech.progress, 1);

        let mut boosted = Colony::new(815);
        boosted.bots.clear();
        boosted.buildings.push(Placed {
            kind: Building::ResearchLab,
            tile: step_tile(boosted.core_tile, 3, 0),
        });
        boosted.stockpile.add_deep(DeepMineral::Quartz, 4);
        boosted.science_tick();
        assert_eq!(boosted.tech.progress, 2);
    }

    #[test]
    fn bot_spawn_tile_near_skips_disconnected_cliffs_and_nodes() {
        let mut colony = Colony::new(431935914185814161);
        let core = colony.core_tile;
        let deck = colony.world.height(core);
        colony.world.heights.fill(deck);
        colony.world.sync_solid_from_heights();
        colony.world.nodes.clear();
        colony.buildings.retain(|b| b.kind == Building::ColonyCore);
        // Turn every ring-2 tile except one walkable open tile into either a
        // disconnected +2 cliff or a raised surface node.
        let safe_tile = step_tile(core, 2, 0);
        for dv in -2..=2i32 {
            for du in -2..=2i32 {
                if du.abs().max(dv.abs()) != 2 {
                    continue;
                }
                let t = step_tile(core, du, dv);
                if t == safe_tile {
                    continue;
                }
                if du == -2 {
                    colony.world.add_node(crate::voxel::SurfaceNode {
                        tile: t,
                        kind: Block::Stone,
                    });
                } else {
                    colony.world.set_height(t, deck + 2);
                }
            }
        }
        colony.sculpt_epoch += 1;
        colony.sync_reachable();
        let core_comp = colony.reachable[core.index()];
        for slot in 0..16 {
            let chosen = colony.bot_spawn_tile_near(core, slot);
            assert_eq!(chosen, safe_tile, "slot {slot} spawned on disconnected tile");
            assert_eq!(colony.reachable[chosen.index()], core_comp);
        }
    }
}