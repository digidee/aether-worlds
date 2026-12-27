//! M12 autonomous surface bots: Miner / Hauler / Researcher.
//! The physical harvesting loop: MINE a surface node over multiple ticks
//! (tool tier gates the node AND scales the effort; the node is PERMANENTLY
//! removed), then CARRY the raw resource (`carrying` — NOT stockpiled yet),
//! then WALK back to the matching per-resource storage unit and deposit.
//! Target selection is need-weighted (low stock + freshly unlocked tiers
//! first, distance penalty, per-bot jitter) so the crew balances all
//! resources instead of piling onto one tree.
//!
//! M14 BOT GENETICS: every bot carries a heritable `BotGenome`
//! (speed / mining_power / strength / longevity). Strength sets the MULTI-UNIT
//! carry cap, the three performance genes raise the metabolic load and thus
//! SHORTEN the lifespan unless `longevity` pays for it, and expired bots are
//! replaced by `Colony::breed_offspring` — crossover + mutation of the
//! colony's fittest survivors (Hall of Fame `gene_pool`). Survival of the
//! fittest, with zero population soft-locks.

use rand::rngs::SmallRng;
use rand::{RngExt, SeedableRng};
use std::collections::VecDeque;

use crate::sim::buildings::{BlueprintKind, Building};
use crate::sim::economy::Resource;
use crate::sim::pathfinding::{
    KnowledgeNav, KnowledgeWorld, Navigation, Surface, can_step, find_path_to_reach_nav,
    find_path_3d, find_path_to_reach_3d, greedy_step_toward_nav, in_reach_3d, is_paved,
    nav_passable, neighbors_raw, tile_move_speed,
};
use crate::sim::tools::ToolInventory;
use crate::voxel::TileCoord;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum BotKind {
    Miner,
    Hauler,
    Researcher,
    DeepMiner,
}

impl BotKind {
    pub fn name(self) -> &'static str {
        match self {
            BotKind::Miner => "Miner",
            BotKind::Hauler => "Hauler",
            BotKind::Researcher => "Researcher",
            BotKind::DeepMiner => "DeepMiner",
        }
    }

    /// Kinds that harvest surface nodes.
    pub fn harvests(self) -> bool {
        matches!(self, BotKind::Miner | BotKind::Hauler | BotKind::DeepMiner)
    }
}

/// Tier-weighted score of ONE delivered resource unit (bot fitness).
pub fn resource_gather_value(res: Resource) -> u32 {
    match res {
        Resource::Wood => 1,
        Resource::Stone => 2,
        Resource::IronOre => 4,
        Resource::AetherCrystal => 8,
        _ => 1, // refined goods are never carried by bots
    }
}

// ------------------------------------------------------------- M14 genome

/// Trait bounds (inclusive): the three performance genes share one band,
/// longevity gets its own.
pub const GENE_LO: f32 = 0.65;
pub const GENE_HI: f32 = 1.65;
pub const LONGEVITY_LO: f32 = 0.70;
pub const LONGEVITY_HI: f32 = 1.50;

// ---- M15 energy / starvation / natural reproduction ----
/// Energy a freshly spawned bot starts with.
pub const START_ENERGY: f32 = 100.0;
/// Energy ceiling (deposits refuel up to here, never beyond).
pub const MAX_ENERGY: f32 = 160.0;
/// Thriving threshold: harvesters at/above this energy (and old enough +
/// productive + off cooldown) naturally reproduce via surplus harvest energy.
pub const REPRO_ENERGY: f32 = 140.0;
/// Energy a parent pays to breed one offspring.
pub const REPRO_COST: f32 = 65.0;
/// Minimum age (ticks) before a harvester may breed.
pub const REPRO_MIN_AGE: u32 = 80;
/// Cooldown (ticks) between natural births per parent so population grows
/// organically instead of exploding into an instant cap swarm. 150 keeps a
/// ~560-tick lifetime at >=3 breeding windows ((max_age-80)/150), so an
/// energy-satisfied colony compounds toward the cap instead of replacing
/// itself 1-for-1.
pub const REPRO_COOLDOWN: u32 = 150;
/// Minimum delivered resource units before a bot may breed (only genuinely
/// productive harvesters pass on their genes).
pub const REPRO_MIN_GATHERED: u32 = 3;
/// Ceiling for Charger / city-hub battery charging. At/above `REPRO_ENERGY`
/// a charged bot can breed, so Chargers are a growth channel (not just
/// rescue): the old 138 < 140 knife-edge made births purely
/// deposit-throughput-driven and pinned late-game colonies at ~8-16.
/// Still bounded by `REPRO_COOLDOWN` + `REPRO_COST` drain per birth.
pub const CHARGER_CAP: f32 = 148.0;
// ---- M15 P3 energy power-down / sharing / charging ----
/// Awake harvester below this energy seeks a `ChargingStation` early enough
/// to make it back across rough off-road terrain before hitting 0%.
pub const LOW_ENERGY_SEEK: f32 = 48.0;
/// Resume normal harvesting once recharged above this (charger pause ends).
pub const CHARGED_RESUME: f32 = 135.0;
/// Minimum energy for a bot to donate to a teammate (cooperative share).
pub const SHARE_DONOR_MIN: f32 = 65.0;
/// Teammates below this energy receive shared energy.
pub const SHARE_NEED_MAX: f32 = 25.0;
/// Energy transferred per cooperative share.
pub const SHARE_AMOUNT: f32 = 35.0;

/// Mutually exclusive ecological roles derived from the existing genome.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum EvoNiche {
    BridgeRunner,
    TunnelDriller,
    AltruistMedic,
    Generalist,
}

impl EvoNiche {
    pub fn name(self) -> &'static str {
        match self {
            EvoNiche::BridgeRunner => "Bridge Runner",
            EvoNiche::TunnelDriller => "Tunnel Driller",
            EvoNiche::AltruistMedic => "Altruist Medic",
            EvoNiche::Generalist => "Generalist",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            EvoNiche::BridgeRunner => "BRG",
            EvoNiche::TunnelDriller => "TUN",
            EvoNiche::AltruistMedic => "MED",
            EvoNiche::Generalist => "GEN",
        }
    }

    pub fn payoff_desc(self) -> &'static str {
        match self {
            EvoNiche::BridgeRunner => "Paved roads: +30% speed and -35% energy burn",
            EvoNiche::TunnelDriller => "Rock and tunnels: +35% mining/builds, +25% speed",
            EvoNiche::AltruistMedic => "Range 3 rescue: efficient shares and revival boost",
            EvoNiche::Generalist => "Balanced genome: no ecological specialty bonus",
        }
    }
}

/// M14 heritable genome: 4 physical traits + 4 M15 behavior/strain traits,
/// serializable, bounded, and traded off against each other through the
/// metabolic lifespan formula. The M15 genes shape PATHFINDING (road
/// affinity), TARGET SCORING (roam range + ore bias) and the bot's visual
/// strain pigment (cyclic hue).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BotGenome {
    /// Movement speed multiplier on all terrain (0.65..=1.65).
    pub speed: f32,
    /// Mining power multiplier — faster voxel breaking (0.65..=1.65).
    pub mining_power: f32,
    /// Carrying strength (0.65..=1.65) -> carry_cap = 1 (<1.08), 2 (<1.40),
    /// 3 (>=1.40).
    pub strength: f32,
    /// Lifespan multiplier (0.70..=1.50).
    pub longevity: f32,
    /// M15: how strongly this bot prefers paved Roads & Bridges when
    /// pathfinding (0.0..=1.0). High = hug the pavement, low = cut country.
    pub road_affinity: f32,
    /// M15: scales target distance tolerance — low roamers stay near the
    /// home city, high roamers pioneer distant veins (0.50..=2.00).
    pub roam_range: f32,
    /// M15: shifts target scoring toward higher-tier minerals
    /// (Stone/IronOre/AetherCrystal) vs fast local Wood (0.0..=1.0).
    pub ore_bias: f32,
    /// M15: heritable visual pigment hue (0.0..=1.0, CYCLIC via
    /// `rem_euclid(1.0)`) so distinct lineages/strains stand out on the
    /// 3D globe; breeds inherit one parent's hue + tiny drift.
    pub strain_hue: f32,
}

impl BotGenome {
    /// Carry capacity in units per trip (M14 multi-carry).
    pub fn carry_cap(self) -> u32 {
        if self.strength >= 1.40 {
            3
        } else if self.strength >= 1.08 {
            2
        } else {
            1
        }
    }

    /// Clear, mutually exclusive ecological niche classification. The order
    /// is deliberate: highway specialists win ties before drilling/medics.
    pub fn niche(self) -> EvoNiche {
        if self.road_affinity >= 0.62 && self.speed >= 1.05 {
            EvoNiche::BridgeRunner
        } else if self.ore_bias >= 0.62 && self.mining_power >= 1.05 {
            EvoNiche::TunnelDriller
        } else if self.longevity >= 1.08
            && self.road_affinity < 0.62
            && self.ore_bias < 0.62
        {
            EvoNiche::AltruistMedic
        } else {
            EvoNiche::Generalist
        }
    }

    /// Metabolic lifespan in ticks: base 560 scaled by `longevity` and
    /// divided by the metabolic load of the three performance genes. Fast,
    /// strong, hard-working bots BURN OUT unless they also evolve longevity.
    pub fn max_age(self) -> u32 {
        let load = 0.55 + 0.45 * ((self.speed + self.mining_power + self.strength) / 3.0);
        ((560.0 * self.longevity / load).round() as u32).clamp(260, 960)
    }

    /// Starter diversity: the 4 boot bots get slight natural genetic
    /// variation around 1.0 (+/- 0.18) so selection has real variation to
    /// act on from tick 0. M15 behavior genes vary too, and every starter
    /// gets a WELL-SEPARATED strain hue (0.08 + idx * 0.23, cyclic).
    /// Deterministic on (seed, idx).
    pub fn random_starter(seed: u64, idx: usize) -> Self {
        let mut rng = SmallRng::seed_from_u64(seed ^ (0x600D_E000_0000_0000 | idx as u64));
        let mut g = Self {
            speed: rng.random_range(0.82f32..=1.18),
            mining_power: rng.random_range(0.82..=1.18),
            strength: rng.random_range(0.82..=1.18),
            longevity: rng.random_range(0.82..=1.18),
            road_affinity: rng.random_range(0.25f32..=0.75),
            roam_range: rng.random_range(0.80f32..=1.25),
            ore_bias: rng.random_range(0.25..=0.75),
            strain_hue: (0.08 + idx as f32 * 0.23).rem_euclid(1.0),
        };
        g.sanitize();
        g
    }

    /// Crossover + mutation: each physical trait comes from parent A, parent
    /// B or their average, then takes a deterministic mutation (performance
    /// genes +/- 0.14, road_affinity/ore_bias +/- 0.10, roam_range +/- 0.15)
    /// and is clamped back into the trait bounds. M15: the STRAIN HUE comes
    /// from ONE parent plus a small cyclic drift (+/- 0.035, wrapped) so
    /// strains stay recognizable over generations.
    pub fn breed(a: BotGenome, b: BotGenome, rng_seed: u64) -> Self {
        let mut rng = SmallRng::seed_from_u64(rng_seed);
        let mut cross = |pa: f32, pb: f32, band: f32| {
            let base = match rng.random_range(0..3u8) {
                0 => pa,
                1 => pb,
                _ => (pa + pb) * 0.5,
            };
            base + rng.random_range(-band..band)
        };
        let mut g = Self {
            speed: cross(a.speed, b.speed, 0.14),
            mining_power: cross(a.mining_power, b.mining_power, 0.14),
            strength: cross(a.strength, b.strength, 0.14),
            longevity: cross(a.longevity, b.longevity, 0.14),
            road_affinity: cross(a.road_affinity, b.road_affinity, 0.10),
            ore_bias: cross(a.ore_bias, b.ore_bias, 0.10),
            roam_range: cross(a.roam_range, b.roam_range, 0.15),
            strain_hue: {
                let base = if rng.random_range(0..2u8) == 0 {
                    a.strain_hue
                } else {
                    b.strain_hue
                };
                (base + rng.random_range(-0.035f32..0.035f32)).rem_euclid(1.0)
            },
        };
        g.sanitize();
        g
    }

    /// Clamp every trait into its inclusive bound (defense in depth: every
    /// constructor funnels through here). The strain hue WRAPS cyclically.
    pub fn sanitize(&mut self) {
        self.speed = self.speed.clamp(GENE_LO, GENE_HI);
        self.mining_power = self.mining_power.clamp(GENE_LO, GENE_HI);
        self.strength = self.strength.clamp(GENE_LO, GENE_HI);
        self.longevity = self.longevity.clamp(LONGEVITY_LO, LONGEVITY_HI);
        self.road_affinity = self.road_affinity.clamp(0.0, 1.0);
        self.roam_range = self.roam_range.clamp(0.50, 2.00);
        self.ore_bias = self.ore_bias.clamp(0.0, 1.0);
        self.strain_hue = self.strain_hue.rem_euclid(1.0);
    }

    /// Dominant trait tag (HUD + 3D tint): the highest gene wins, or
    /// "Balanced" when no gene leads the others by >= 0.05.
    pub fn archetype(self) -> &'static str {
        let traits: [(&'static str, f32); 4] = [
            ("Runner", self.speed),
            ("Driller", self.mining_power),
            ("Hauler+", self.strength),
            ("Elder", self.longevity),
        ];
        let hi = traits.iter().map(|&(_, v)| v).fold(f32::MIN, f32::max);
        let lo = traits.iter().map(|&(_, v)| v).fold(f32::MAX, f32::min);
        if hi - lo < 0.05 {
            return "Balanced";
        }
        traits
            .iter()
            .find(|&&(_, v)| v == hi)
            .map(|&(name, _)| name)
            .unwrap_or("Balanced")
    }

    /// M15: ASCII-only SPECIES tag combining physical + behavior traits —
    /// the readable lineage identity shown in the Bot Inspector and the
    /// Evolution Lab's Active Strains list. First matching rule wins.
    pub fn species_name(self) -> &'static str {
        if self.road_affinity >= 0.68 && self.speed >= 1.10 {
            "Highway Runner"
        } else if self.ore_bias >= 0.65 && self.mining_power >= 1.05 {
            "Deep Prospector"
        } else if self.roam_range >= 1.38 {
            "Frontier Scout"
        } else if self.carry_cap() >= 3 {
            "Heavy Hauler"
        } else if self.ore_bias <= 0.35 && self.mining_power >= 1.05 {
            "Timber Cutter"
        } else if self.longevity >= 1.25 {
            "Iron Elder"
        } else {
            "Balanced"
        }
    }

    /// M15: clean HSV -> sRGB strain pigment (s = 0.78, v = 0.92): vivid,
    /// clearly distinct lineage colors for the 3D globe crests and the HUD
    /// swatches. `hue` wraps cyclically into [0, 1).
    pub fn strain_rgb(hue: f32) -> [f32; 3] {
        let h = hue.rem_euclid(1.0) * 6.0;
        let s = 0.78f32;
        let v = 0.92f32;
        let sector = h.floor() as usize % 6;
        let f = h - h.floor();
        let p = v * (1.0 - s);
        let q = v * (1.0 - s * f);
        let t = v * (1.0 - s * (1.0 - f));
        match sector {
            0 => [v, t, p],
            1 => [q, v, p],
            2 => [p, v, t],
            3 => [p, q, v],
            4 => [t, p, v],
            _ => [v, p, q],
        }
    }
}

// ------------------------------------------------------------------ bot

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Bot {
    /// Stable colony-wide id (HUD inspector key).
    pub id: u32,
    pub kind: BotKind,
    /// Current surface tile (360° cube-sphere frame).
    pub tile: TileCoord,
    /// Tool tier the bot currently carries (auto-equipped = Colony effective).
    pub tier: u8,
    /// Remaining path steps (exclusive of current tile).
    pub path: Vec<TileCoord>,
    /// Surface node tile designated for harvesting.
    pub target: Option<TileCoord>,
    /// Raw resource in hand (mined, NOT yet stockpiled): deposit at the
    /// matching storage unit. The amount is capped by `genome.carry_cap()`.
    pub carrying: Option<(Resource, u32)>,
    #[serde(default)]
    pub depth: u8,
    #[serde(default)]
    pub path_3d: Vec<(TileCoord, u8)>,
    #[serde(default)]
    pub target_depth: Option<u8>,
    #[serde(default)]
    pub carrying_deep: Option<(crate::sim::economy::DeepMineral, u32)>,
    #[serde(skip, default)]
    pub prev_depth: u8,
    /// M14: mining progress as a FLOAT accumulator (mining spark FX anchor);
    /// each tick adds `genome.mining_power`, so strong-arming genes mine
    /// faster. Breaks at `ToolInventory::mining_duration`.
    pub mining_accum: f32,
    /// FrozenAlpine mineral-yield remainder in percentage points. Every five
    /// Stone/IronOre nodes therefore produce one deterministic bonus unit.
    /// Runtime only; saves intentionally omit this fractional bookkeeping.
    #[serde(skip, default)]
    mineral_yield_accum: u32,
    /// M13 movement accumulator: + `tile_move_speed * genome.speed` per tick
    /// (Road 2.50, grass/dirt 0.40, sand 0.25, rock 0.20, snow/ice 0.15);
    /// whole units pop path steps.
    pub move_accum: f32,
    /// Sculpt epoch this bot's path/target was planned against: player
    /// terraform bumps invalidate stale routes and the bot re-picks.
    pub path_epoch: u64,
    /// M14 lineage: starter bots = 1, offspring = max(parent gens) + 1.
    pub generation: u32,
    /// M14 heritable traits.
    pub genome: BotGenome,
    /// M14 ticks alive (increments every colony tick).
    pub age: u32,
    /// M14 metabolic lifespan (`genome.max_age()`).
    pub max_age: u32,
    /// M14 total resource units this bot delivered to storage.
    pub gathered_count: u32,
    /// M14 tier-weighted value of everything this bot delivered.
    pub gathered_value: u32,
    /// M15 energy reserves: harvesters burn `metabolic_burn()` per tick and
    /// refuel on deposits; hitting 0 STARVES the bot (old-age death otherwise).
    pub energy: f32,
    /// M15 energy ceiling (deposits never push past it).
    pub max_energy: f32,
    /// Cooldown ticks remaining before this bot may naturally reproduce again.
    pub repro_cooldown: u32,
    // ---- M22 Pass B: smooth tile-to-tile gliding (visual only) ----
    /// Tile the bot stepped FROM when it advanced mid-tick (render-only
    /// interpolation anchor; serde-skipped so the save stays compact).
    #[serde(skip, default = "default_prev_tile")]
    pub prev_tile: TileCoord,
    /// 0..1 progress of the current visual glide step (`1.0` = settled on
    /// `tile`; the app advances it every render frame with real `dt`).
    #[serde(skip, default = "default_step_t")]
    pub step_t: f32,
}

/// Serde default for [`Bot::prev_tile`] (landing plateau; loaded bots never
/// slide across the planet — `save::load_colony` re-syncs it to `tile`).
fn default_prev_tile() -> TileCoord {
    crate::voxel::r#gen::LANDING
}

/// Serde default for [`Bot::step_t`]: `1.0` = settled (no glide in flight).
fn default_step_t() -> f32 {
    1.0
}

impl Bot {
    /// The ONE clean construction site for a bot (colony boot, recruitment
    /// and evolution all funnel through here).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        id: u32,
        kind: BotKind,
        tile: TileCoord,
        tier: u8,
        generation: u32,
        genome: BotGenome,
        path_epoch: u64,
    ) -> Self {
        Self {
            id,
            kind,
            tile,
            tier,
            path: Vec::new(),
            target: None,
            carrying: None,
            depth: 0,
            path_3d: Vec::new(),
            target_depth: None,
            carrying_deep: None,
            prev_depth: 0,
            mining_accum: 0.0,
            mineral_yield_accum: 0,
            move_accum: 0.0,
            path_epoch,
            generation,
            genome,
            age: 0,
            max_age: genome.max_age(),
            gathered_count: 0,
            gathered_value: 0,
            energy: START_ENERGY,
            max_energy: MAX_ENERGY,
            repro_cooldown: 0,
            prev_tile: tile,
            step_t: 1.0,
        }
    }

    pub fn has_cargo(&self) -> bool {
        self.carrying.is_some() || self.carrying_deep.is_some()
    }

    #[allow(dead_code)]
    pub fn is_underground(&self) -> bool {
        self.depth >= 1
    }

    /// Base metabolic energy burn per tick before terrain scaling.
    pub fn metabolic_burn(&self) -> f32 {
        if self.kind.harvests() {
            0.10 + 0.10
                * ((self.genome.speed + self.genome.mining_power + self.genome.strength) / 3.0)
        } else {
            0.0
        }
    }

    /// Terrain-aware energy burn per tick: cruising on a paved Road/Bridge
    /// costs only 0.45x base burn, while trudging OFF-ROAD through Grass,
    /// Sand, Rock or Snow burns 1.8x-3.6x energy — punishing off-road travel
    /// and strongly rewarding paved highways & high `road_affinity` genes!
    /// M19: `offroad_drain_mult` is the live planetary era's off-road drain
    /// multiplier (SolarFlare bakes bots at 1.75x).
    pub fn metabolic_burn_on(
        &self,
        world: &crate::voxel::World,
        on_road: bool,
        offroad_drain_mult: f32,
    ) -> f32 {
        let base = self.metabolic_burn();
        if base <= 0.0 {
            return 0.0;
        }
        let mult = if self.depth >= 1 || on_road {
            0.45
        } else {
            world.surface_block(self.tile).energy_drain_mult()
                * offroad_drain_mult
                * world.theme.offroad_drain_mult()
        };
        let burn = base * mult;
        if self.depth == 0 && on_road && self.genome.niche() == EvoNiche::BridgeRunner {
            burn * 0.65
        } else {
            burn
        }
    }

    /// M28 era hazards: flare adds 20% to its existing off-road penalty;
    /// DeepFrost adds a 30% cold penalty, halved by roads or vent shelter.
    #[allow(dead_code)]
    pub fn metabolic_burn_on_era(
        &self,
        world: &crate::voxel::World,
        on_road: bool,
        era: crate::sim::WorldEra,
        geothermal_shelter: bool,
    ) -> f32 {
        self.metabolic_burn_on_era_shielded(world, on_road, era, geothermal_shelter, false)
    }

    pub fn metabolic_burn_on_era_shielded(
        &self,
        world: &crate::voxel::World,
        on_road: bool,
        era: crate::sim::WorldEra,
        geothermal_shelter: bool,
        shielded: bool,
    ) -> f32 {
        if self.depth >= 1 {
            return self.metabolic_burn_on(world, false, 1.0);
        }
        let offroad_drain_mult = match era {
            crate::sim::WorldEra::SolarFlare => {
                1.0 + (era.offroad_drain_mult() - 1.0) * 1.20
            }
            crate::sim::WorldEra::DeepFrost => {
                if on_road || geothermal_shelter {
                    1.15
                } else {
                    1.30
                }
            }
            _ => 1.0,
        };
        let offroad_drain_mult = if shielded {
            1.0 + (offroad_drain_mult - 1.0) * 0.5
        } else {
            offroad_drain_mult
        };
        self.metabolic_burn_on(world, on_road, offroad_drain_mult)
    }

    /// M14 delivered value per tick alive (age floored at 25 so a freshly
    /// spawned bot is not rewarded for one lucky deposit).
    pub fn efficiency(&self) -> f32 {
        (self.gathered_value as f32 / self.age.max(25) as f32) * 100.0
    }

    /// M14 selection fitness: rewards BOTH total throughput and the rate per
    /// tick (Hall of Fame + parent selection key).
    pub fn fitness(&self) -> f32 {
        self.gathered_value as f32 * 4.0 + self.efficiency() * 3.0
    }

    /// M14: true when this bot is old enough to hurry home and bank its loot.
    pub fn aging(&self) -> bool {
        self.age.saturating_add(45) >= self.max_age
    }

    /// M15 P3: a depleted (zero-energy) harvester is POWERED DOWN — it stops
    /// in place (never walks or mines) and NEVER disappears; a teammate's
    /// energy share or a `ChargingStation` recharge brings it back to life.
    pub fn is_depleted(&self) -> bool {
        self.kind.harvests() && self.energy <= 0.0
    }

    /// Energy-modulated retirement age: a well-fed harvester (energy at
    /// `MAX_ENERGY`) retires at 1.25x `max_age`; a depleted one (0 energy)
    /// at 0.75x. Couples the old-age death rate to the colony's energy
    /// economy — thriving colonies keep their breeders alive longer instead
    /// of bleeding them on a fixed clock while the birth rate collapses.
    pub fn death_age(&self) -> u32 {
        let fed = (self.energy / self.max_energy).clamp(0.0, 1.0);
        ((self.max_age as f32) * (0.75 + 0.5 * fed)).round() as u32
    }
}

pub fn move_speed_for_bot(
    colony: &crate::sim::Colony,
    bot: &Bot,
    paved: bool,
) -> f32 {
    if bot.depth >= 1 {
        let mut base_speed = crate::sim::pathfinding::UNDERGROUND_SPEED;
        if bot.genome.niche() == EvoNiche::TunnelDriller {
            base_speed *= 1.25;
        }
        return base_speed * bot.genome.speed * colony.landmark_speed_mult();
    }
    let mut base_speed = tile_move_speed(&colony.world, bot.tile, paved);
    if paved && bot.genome.niche() == EvoNiche::BridgeRunner {
        base_speed *= 1.30;
    }
    let surface = colony.world.surface_block(bot.tile);
    let rocky = matches!(
        surface,
        crate::voxel::block::Block::Stone
            | crate::voxel::block::Block::Snow
            | crate::voxel::block::Block::Ice
    ) || colony.tunnels.contains_key(&bot.tile);
    if rocky && bot.genome.niche() == EvoNiche::TunnelDriller {
        base_speed *= 1.25;
    }
    if paved {
        base_speed *= colony.world.theme.paved_speed_mult();
    } else {
        base_speed *= colony.era.offroad_speed_mult()
            * colony.world.theme.offroad_speed_mult();
    }
    base_speed * bot.genome.speed * colony.landmark_speed_mult()
}

/// Discovery-only planning state. The snapshot owns its data, so it can be
/// reused during a tick without borrowing the mutable physical colony.
pub struct PlanningKnowledge {
    world: KnowledgeWorld,
    nav: KnowledgeNav,
    hubs: Vec<TileCoord>,
    components: Vec<u16>,
}

impl PlanningKnowledge {
    pub fn new(colony: &crate::sim::Colony) -> Self {
        let world = KnowledgeWorld::new(&colony.world, &colony.discovered);
        let ramps = colony.ramp_tiles();
        let nav = KnowledgeNav::new(
            &world,
            &colony.road_decks,
            &ramps,
            &colony.tunnels,
        )
        .with_mine_shafts(&world, &colony.mine_shaft_tiles())
        .with_core_tunnels(&world, &colony.completed_core_tunnel_pairs());
        let hubs = colony
            .city_hubs()
            .into_iter()
            .filter(|&tile| world.is_known(tile))
            .collect();
        let tile_count = colony.world.heights.len();
        let mut components = vec![0u16; tile_count];
        let mut next_component = 1u16;
        let mut queue = VecDeque::new();
        let mut portals = Vec::new();
        let has_core_tunnels = !nav.core_tunnel_pairs().is_empty();
        for face in crate::voxel::Face::ALL {
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    let start = TileCoord::new(face, u, v);
                    let start_idx = start.index();
                    if components[start_idx] != 0
                        || !world.is_known(start)
                        || !nav_passable(&world, start, &nav)
                    {
                        continue;
                    }
                    let component = next_component;
                    next_component = next_component.saturating_add(1);
                    components[start_idx] = component;
                    queue.push_back(start);
                    while let Some(cur) = queue.pop_front() {
                        for nb in neighbors_raw(cur) {
                            let idx = nb.index();
                            if idx >= tile_count
                                || components[idx] != 0
                                || !can_step(&world, cur, nb, &nav)
                            {
                                continue;
                            }
                            components[idx] = component;
                            queue.push_back(nb);
                        }
                        if has_core_tunnels {
                            portals.clear();
                            nav.core_tunnel_targets(cur, &mut portals);
                            for &partner in &portals {
                                let idx = partner.index();
                                if world.is_known(partner)
                                    && components[idx] == 0
                                    && nav_passable(&world, partner, &nav)
                                {
                                    components[idx] = component;
                                    queue.push_back(partner);
                                }
                            }
                        }
                    }
                }
            }
        }
        Self {
            world,
            nav,
            hubs,
            components,
        }
    }

    pub fn is_known(&self, tile: TileCoord) -> bool {
        self.world.is_known(tile)
    }

    /// Known bots only: hidden workforce must not influence automatic decisions.
    pub fn known_bots<'a>(
        &self,
        bots: &'a [crate::sim::bot::Bot],
    ) -> impl Iterator<Item = &'a crate::sim::bot::Bot> {
        bots.iter().filter(|bot| self.is_known(bot.tile))
    }

    fn knowledge_reaches(&self, start: TileCoord, goal: TileCoord) -> bool {
        if !self.world.is_known(start)
            || !self.world.is_known(goal)
            || !nav_passable(&self.world, start, &self.nav)
            || !nav_passable(&self.world, goal, &self.nav)
        {
            return false;
        }
        let start_component = self.components[start.index()];
        start_component != 0 && start_component == self.components[goal.index()]
    }

    /// Knowledge-only equivalent of `Colony::same_component`.
    pub fn same_component(&self, a: TileCoord, b: TileCoord) -> bool {
        if !self.world.is_known(a) || !self.world.is_known(b) {
            return false;
        }
        if nav_passable(&self.world, a, &self.nav) {
            self.knowledge_reaches(a, b)
        } else {
            // Match the physical work-reachability rule for a bot standing on
            // a non-walkable tile: an adjacent walkable component can work.
            neighbors_raw(a)
                .into_iter()
                .any(|nb| self.knowledge_reaches(nb, b))
        }
    }

    /// True when a discovered storage for `res` is work-reachable from `from`.
    /// Deposit execution can work from a storage tile or any cardinal neighbour,
    /// so an adjacent lower storage tile is valid even when it is in a different
    /// flat-walk component.  Mining eligibility must use that same rule rather
    /// than requiring the storage tile itself to share the bot's component.
    pub fn has_storage_for(
        &self,
        colony: &crate::sim::Colony,
        from: TileCoord,
        res: Resource,
    ) -> bool {
        colony.buildings.iter().any(|b| {
            b.kind.storage_resource() == Some(res)
                && self.is_known(b.tile)
                && self.can_work_from(from, b.tile)
        })
    }

    /// Knowledge-only equivalent of `Colony::can_work_from`.
    pub fn can_work_from(&self, from: TileCoord, work: TileCoord) -> bool {
        self.same_component(from, work)
            || [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(du, dv)| self.same_component(from, crate::voxel::step_tile(work, du, dv)))
    }

    /// Knowledge-only equivalent of `Colony::is_reachable`: the tile itself,
    /// not an adjacent work tile, must connect to a known city hub.
    pub fn is_reachable(&self, tile: TileCoord) -> bool {
        self.world.is_known(tile)
            && self.hubs.iter().any(|&hub| self.knowledge_reaches(hub, tile))
    }

    /// Knowledge-only equivalent of `Colony::is_work_reachable`.
    pub fn is_work_reachable(&self, tile: TileCoord) -> bool {
        self.world.is_known(tile)
            && self.hubs.iter().any(|&hub| self.can_work_from(hub, tile))
    }

    pub fn path_to_reach(
        &self,
        start: TileCoord,
        goal: TileCoord,
        road_affinity: f32,
        max_nodes: usize,
    ) -> Option<Vec<TileCoord>> {
        if !self.world.is_known(start) || !self.world.is_known(goal) {
            return None;
        }
        find_path_to_reach_nav(
            &self.world,
            start,
            goal,
            &self.nav,
            road_affinity,
            max_nodes,
        )
    }

    pub fn path_3d(
        &self,
        start: (TileCoord, u8),
        goal: (TileCoord, u8),
        road_affinity: f32,
        max_nodes: usize,
    ) -> Option<Vec<(TileCoord, u8)>> {
        if !self.world.is_known(start.0) || !self.world.is_known(goal.0) {
            return None;
        }
        find_path_3d(&self.world, start, goal, &self.nav, road_affinity, max_nodes)
    }

    pub fn path_to_reach_3d(
        &self,
        start: (TileCoord, u8),
        goal: (TileCoord, u8),
        road_affinity: f32,
        max_nodes: usize,
    ) -> Option<Vec<(TileCoord, u8)>> {
        if !self.world.is_known(start.0) || !self.world.is_known(goal.0) {
            return None;
        }
        find_path_to_reach_3d(&self.world, start, goal, &self.nav, road_affinity, max_nodes)
    }

    pub fn greedy_step(&self, from: TileCoord, goal: TileCoord) -> Option<TileCoord> {
        if !self.world.is_known(from) || !self.world.is_known(goal) {
            return None;
        }
        greedy_step_toward_nav(&self.world, from, goal, &self.nav)
    }
}

/// Whether one harvesting bot at `from` can mine `node` and deposit its yield
/// in reachable matching storage. All reachability is discovery-aware and
/// component-local; a storage building elsewhere on the planet is insufficient.
pub(crate) fn harvest_node_ready(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    from: TileCoord,
    tier: u8,
    node: &crate::voxel::SurfaceNode,
) -> bool {
    ToolInventory::can_mine(tier, node.kind)
        && knowledge.can_work_from(from, node.tile)
        && node.kind.yields().is_some_and(|res| {
            knowledge.has_storage_for(colony, from, res)
        })
}

/// Harvest reach: standing on the node tile or a 4-connected neighbor
/// (uses cross-face `heuristic` so deposits right across cube seams work).
fn in_reach(a: TileCoord, b: TileCoord) -> bool {
    crate::sim::pathfinding::heuristic(a, b) <= 1
}

/// A discovered tile on the knowledge boundary: at least one cardinal
/// neighbour is still unknown to the colony.
fn is_fog_frontier(colony: &crate::sim::Colony, tile: TileCoord) -> bool {
    colony.is_tile_discovered(tile)
        && [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|&(du, dv)| !colony.is_tile_discovered(crate::voxel::step_tile(tile, du, dv)))
}

/// Choose a reachable discovered tile whose arrival reveals unknown terrain.
/// Candidates are scored locally, then routed through the discovery-only nav
/// graph; the final step onto the frontier is included so scouting does not
/// stop one tile short like mineral work-reach routing.
pub fn pick_fog_frontier_target(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot_tile: TileCoord,
    bot_idx: usize,
) -> Option<(TileCoord, Vec<TileCoord>)> {
    // Spread scouts across 6 distinct compass sectors so they fan out across
    // all faces of the globe instead of clumping toward one frontier tile.
    let sector_dirs = [
        glam::Vec3::X,
        -glam::Vec3::X,
        glam::Vec3::Z,
        -glam::Vec3::Z,
        glam::Vec3::new(0.707, -0.35, 0.707).normalize(),
        glam::Vec3::new(-0.707, -0.35, -0.707).normalize(),
    ];
    let sector = sector_dirs[bot_idx % sector_dirs.len()];
    let mut scored = Vec::new();
    let mut consider = |tile| {
        if !colony.is_tile_discovered(tile)
            || !knowledge.same_component(bot_tile, tile)
            || !is_fog_frontier(colony, tile)
        {
            return;
        }
        let distance = crate::sim::pathfinding::heuristic(bot_tile, tile) as i64;
        let new_face_bonus = if tile.face == colony.core_tile.face { 0 } else { 24 };
        let outward_bonus = if crate::sim::pathfinding::heuristic(
            colony.core_tile,
            tile,
        ) > crate::sim::pathfinding::heuristic(colony.core_tile, bot_tile)
        {
            14
        } else {
            0
        };
        let sector_bonus = (crate::voxel::tile_normal(tile).dot(sector) * 18.0) as i64;
        let jitter = ((tile.index().wrapping_add(bot_idx * 17)) % 7) as i64;
        scored.push((
            distance - new_face_bonus - outward_bonus - sector_bonus + jitter,
            tile.index(),
            tile,
        ));
    };
    if colony.fog_frontier_dirty {
        for face in crate::voxel::Face::ALL {
            for u in 0..crate::voxel::FACE_N {
                for v in 0..crate::voxel::FACE_N {
                    consider(TileCoord::new(face, u, v));
                }
            }
        }
    } else {
        for &tile in &colony.fog_frontier_cache {
            consider(tile);
        }
    }
    scored.sort_by_key(|&(score, index, _)| (score, index));
    for &(_, _, tile) in scored.iter().take(10) {
        let Some(mut path) = knowledge.path_to_reach(
            bot_tile,
            tile,
            neutral_genome().road_affinity,
            4_500,
        ) else {
            continue;
        };
        if path.last() != Some(&tile) {
            let last = path.last().copied().unwrap_or(bot_tile);
            if !can_step(&knowledge.world, last, tile, &knowledge.nav) {
                continue;
            }
            path.push(tile);
        }
        return Some((tile, path.into_iter().skip(1).collect()));
    }
    None
}

/// Demand adjustment for harvester target scoring. Negative values prioritize
/// raw resources whose refined products are still needed; positive values
/// deprioritize already-abundant supply.
fn harvest_demand_adjustment(
    colony: &crate::sim::Colony,
    resource: Resource,
    raw_stock: u32,
) -> i64 {
    let (refined, needed) = match resource {
        Resource::Wood => (Resource::Planks, 12),
        Resource::Stone => (Resource::StoneBrick, 16),
        Resource::IronOre => (Resource::IronIngot, 12),
        Resource::AetherCrystal => (Resource::AetherCell, 8),
        _ => return 0,
    };
    let refined_stock = colony.stockpile.get(refined);
    let space_cost = crate::sim::actions::space_program_cost(colony);
    if !space_cost.is_empty() {
        let space_planks = crate::sim::actions::space_cost_amount(
            &space_cost,
            Resource::Planks,
        );
        let space_bricks = crate::sim::actions::space_cost_amount(
            &space_cost,
            Resource::StoneBrick,
        );
        let space_ingots = crate::sim::actions::space_cost_amount(
            &space_cost,
            Resource::IronIngot,
        );
        let space_cells = crate::sim::actions::space_cost_amount(
            &space_cost,
            Resource::AetherCell,
        );
        let planks = colony.stockpile.get(Resource::Planks);
        let bricks = colony.stockpile.get(Resource::StoneBrick);
        let ingots = colony.stockpile.get(Resource::IronIngot);
        let cells = colony.stockpile.get(Resource::AetherCell);
        let ore = colony.stockpile.get(Resource::IronOre);
        let need_wood = planks < space_planks || (ingots < space_ingots && ore > 0);
        let need_stone = bricks < space_bricks;
        let need_ore = ingots < space_ingots && ore < 8;
        let need_crystal = cells < space_cells;
        let blocking = match resource {
            Resource::Wood => need_wood,
            Resource::Stone => need_stone,
            Resource::IronOre => need_ore,
            Resource::AetherCrystal => need_crystal,
            _ => return 0,
        };
        if blocking && raw_stock < 8 {
            return -80;
        }
        let space_needed = crate::sim::actions::space_cost_amount(&space_cost, refined);
        if space_needed == 0 || refined_stock >= space_needed {
            return 24;
        }
    }
    if resource == Resource::Stone
        && colony.count_or_planned(Building::Stonecutter) >= 1
        && colony.count_or_planned(Building::Smelter) == 0
        && refined_stock < 8
        && raw_stock < 4
    {
        return -60;
    }
    let wood_fuel_starved = resource == Resource::Wood
        && raw_stock == 0
        && (refined_stock < 12
            || (colony.stockpile.get(Resource::IronOre) > 0
                && colony.stockpile.get(Resource::IronIngot) < 12));
    let excess_ore = resource == Resource::IronOre
        && raw_stock >= 8
        && refined_stock < 12;
    if wood_fuel_starved {
        -16
    } else if excess_ore {
        8
    } else if raw_stock == 0 && refined_stock < needed {
        -16
    } else if refined_stock >= 24 {
        24
    } else {
        0
    }
}

/// Need-weighted target selection + cached A* path: eligible nodes must be
/// minable by the bot's tier AND have a built storage unit. Uses cross-face
/// spherical `heuristic` (never `face_dist`'s i64::MAX sentinel!) and checks
/// up to 24 candidates with a 3_000-node budget so bots roam across ALL
/// 6 cube-sphere faces once local resources are mined out. If the highest-scoring
/// candidates fail, the remaining attempts are sampled across resource kinds.
///
/// M15 behavior genes shape the search: `roam_range` scales the distance
/// penalty (low = stay near the home city, high = pioneer distant veins),
/// `ore_bias` boosts higher-tier mineral targets vs fast local Wood, and
/// `road_affinity` steers the A* toward paved Roads & Bridges.
fn pick_target_and_path(
    colony: &crate::sim::Colony,
    bot_tile: TileCoord,
    tier: u8,
    bot_idx: usize,
    genome: BotGenome,
) -> Option<(TileCoord, Vec<TileCoord>)> {
    let knowledge = PlanningKnowledge::new(colony);
    pick_target_and_path_with_knowledge(colony, &knowledge, bot_tile, tier, bot_idx, genome)
}

fn pick_target_and_path_with_knowledge(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot_tile: TileCoord,
    tier: u8,
    bot_idx: usize,
    genome: BotGenome,
) -> Option<(TileCoord, Vec<TileCoord>)> {
    let mut scored: Vec<(i64, usize, TileCoord, Resource)> = Vec::new();
    for n in colony.known_nodes() {
        let Some(res) = n.kind.yields() else { continue };
        // Only the discovered planning graph may establish work reachability
        // and a component-local deposit target.
        if !harvest_node_ready(colony, knowledge, bot_tile, tier, n) {
            continue;
        }
        let stock = colony.stockpile.get(res) as i64;
        // M15: ROAM RANGE gene scales the distance weight (1.35x at the
        // neutral 1.0x roam range; >1 pioneers far veins, <1 stays home).
        let dist_score = ((crate::sim::pathfinding::heuristic(bot_tile, n.tile) as f32)
            * (1.35 / genome.roam_range.clamp(0.5, 2.0)))
            .round() as i64;
        // M15: ORE BIAS gene shifts scoring toward higher-tier minerals.
        let tier_bonus = ((n.kind.min_tool_tier() as f32) * (1.5 + genome.ore_bias * 5.5)).round()
            as i64;
        let need_penalty = stock * 2;
        let demand_adjustment =
            harvest_demand_adjustment(colony, res, colony.stockpile.get(res));
        let jitter = ((n.tile.index()).wrapping_add(bot_idx * 17) % 7) as i64;
        scored.push((
            dist_score + need_penalty - tier_bonus + demand_adjustment + jitter,
            n.tile.index(),
            n.tile,
            res,
        ));
    }
    if scored.is_empty() {
        return None;
    }
    const TOP_K: usize = 24;
    const PRIMARY_K: usize = TOP_K / 2;
    let primary_k = scored.len().min(PRIMARY_K);
    if scored.len() > primary_k {
        scored.select_nth_unstable_by_key(primary_k, |&(s, idx, _, _)| (s, idx));
    }
    scored[..primary_k].sort_by_key(|&(s, idx, _, _)| (s, idx));
    // M15: route with the bot's own ROAD AFFINITY gene (high = hug paved
    // roads & bridges, low = cut straight cross-country). M17: strictly
    // flat-only reach routing (decks/ramps/tunnels), using discovered tiles only.
    for &(_, _, tile, _) in &scored[..primary_k] {
        if knowledge.is_known(bot_tile) && in_reach(bot_tile, tile) {
            return Some((tile, Vec::new()));
        }
        if let Some(p) = knowledge.path_to_reach(bot_tile, tile, genome.road_affinity, 3_000) {
            return Some((tile, p.into_iter().skip(1).collect()));
        }
    }
    if primary_k == scored.len() {
        return None;
    }

    // If the highest-scoring candidates all fail, spend the remaining half of
    // the 24-attempt budget on resource-diverse alternatives. This prevents a
    // dense vein or unreachable ledge from hiding a reachable resource elsewhere.
    let fallback_k = TOP_K - primary_k;
    let mut remaining = scored[primary_k..].to_vec();
    remaining.sort_by_key(|&(s, idx, _, _)| (s, idx));
    let mut seen_resources = scored[..primary_k]
        .iter()
        .map(|&(_, _, _, resource)| resource)
        .collect::<std::collections::HashSet<_>>();
    let mut diverse = Vec::with_capacity(fallback_k);
    for &entry @ (_, _, _, resource) in &remaining {
        if seen_resources.insert(resource) {
            diverse.push(entry);
            if diverse.len() == fallback_k {
                break;
            }
        }
    }
    for &entry @ (_, idx, _, _) in &remaining {
        if diverse.len() == fallback_k {
            break;
        }
        if diverse
            .iter()
            .any(|(_, other_idx, _, _)| *other_idx == idx)
        {
            continue;
        }
        diverse.push(entry);
    }
    for &(_, _, tile, _) in &diverse {
        if knowledge.is_known(bot_tile) && in_reach(bot_tile, tile) {
            return Some((tile, Vec::new()));
        }
        if let Some(p) = knowledge.path_to_reach(bot_tile, tile, genome.road_affinity, 3_000) {
            return Some((tile, p.into_iter().skip(1).collect()));
        }
    }
    None
}

/// Nearest/best eligible target tile (public helper + unit tests).
#[allow(dead_code)]
pub fn pick_target(
    colony: &crate::sim::Colony,
    bot_tile: TileCoord,
    tier: u8,
    bot_idx: usize,
) -> Option<TileCoord> {
    pick_target_and_path(colony, bot_tile, tier, bot_idx, neutral_genome()).map(|(t, _)| t)
}

/// M15: neutral behavior genome (test helper + public convenience paths).
pub fn neutral_genome() -> BotGenome {
    let mut g = BotGenome {
        speed: 1.0,
        mining_power: 1.0,
        strength: 1.0,
        longevity: 1.0,
        road_affinity: 0.5,
        roam_range: 1.0,
        ore_bias: 0.5,
        strain_hue: 0.0,
    };
    g.sanitize();
    g
}

/// M14: another eligible node of the SAME resource within `radius` tiles —
/// the multi-carry "keep stocking up" trigger.
fn same_resource_nearby_with_knowledge(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    from: TileCoord,
    res: Resource,
    tier: u8,
    radius: i64,
) -> Option<TileCoord> {
    let r = radius.max(0) as usize;
    colony
        .known_nodes()
        .filter(|n| {
            n.kind.yields() == Some(res)
                && ToolInventory::can_mine(tier, n.kind)
                && crate::sim::pathfinding::heuristic(from, n.tile) <= r
                && knowledge.can_work_from(from, n.tile)
        })
        .min_by_key(|n| crate::sim::pathfinding::heuristic(from, n.tile))
        .map(|n| n.tile)
}

/// Walk one step (or several, on fast roads) toward `goal`, pathfinding when
/// the route is empty. Returns true when the bot moved this tick.
///
/// M14: 4_000-node budget (long bay detours + cargo runs home) and a
/// `greedy_step_toward` fallback so a bot whose A* exhausts its budget keeps
/// walking instead of freezing forever.
///
/// M15: routes with the bot's ROAD AFFINITY gene (used for BOTH node runs
/// and cargo runs back to storage).
///
/// M17: flat-only reach routing (`find_path_to_reach_nav`: decks/ramps/
/// tunnels, succeeds within 1 tile of the goal) with the legacy permissive
/// greedy fallback kept as the never-freeze safety net.
#[cfg_attr(not(test), allow(dead_code))]
fn walk_toward(
    colony: &crate::sim::Colony,
    bot: &mut Bot,
    goal: TileCoord,
    genome: BotGenome,
) -> bool {
    let knowledge = PlanningKnowledge::new(colony);
    walk_toward_with_knowledge(colony, &knowledge, bot, goal, genome)
}

fn walk_toward_with_knowledge(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    goal: TileCoord,
    genome: BotGenome,
) -> bool {
    if !knowledge.is_known(goal) {
        bot.path.clear();
        bot.target = None;
        return false;
    }
    if !bot.path.is_empty() {
        let valid = knowledge.is_known(bot.tile)
            && bot.path.iter().all(|&next| knowledge.is_known(next));
        if !valid {
            bot.path.clear();
            bot.target = None;
            bot.move_accum = 0.0;
        }
    }
    if bot.path.is_empty() {
        if bot.move_accum < 0.0 {
            bot.move_accum = (bot.move_accum + 1.0).min(0.0);
            return false;
        }
        match knowledge.path_to_reach(bot.tile, goal, genome.road_affinity, 4_000) {
            Some(p) => bot.path = p.into_iter().skip(1).collect(),
            // M17: strictly flat-only greedy step fallback (NEVER climbs cliffs)
            // plus brief backoff if no closer flat step exists so stranded bots
            // never spin A* every tick.
            None => match knowledge.greedy_step(bot.tile, goal) {
                Some(nb)
                    if crate::sim::pathfinding::heuristic(nb, goal)
                        < crate::sim::pathfinding::heuristic(bot.tile, goal) =>
                {
                    bot.path = vec![nb];
                }
                _ => {
                    bot.target = None;
                    bot.move_accum = -6.0;
                    return false;
                }
            },
        }
    }
    if !bot.path.is_empty() {
        // M13/M14: speed = the surface material of the tile the bot is
        // currently traversing (paved Road 2.50, grass 0.40, sand 0.25, rock
        // 0.20, snow 0.15) times the bot's SPEED GENE, accumulated
        // fractionally; whole units pop path steps. M17: Road decks, Ramps
        // and Tunnel floors all count as paved. M19: DeepFrost slows the
        // OFF-ROAD base speed (paved roads keep the full speed).
        let paved = is_paved(bot.tile, &knowledge.nav);
        let mut base_speed = tile_move_speed(&knowledge.world, bot.tile, paved);
        if paved && genome.niche() == EvoNiche::BridgeRunner {
            base_speed *= 1.30;
        }
        let surface = knowledge.world.surface_block(bot.tile);
        let rocky = matches!(
            surface,
            crate::voxel::block::Block::Stone
                | crate::voxel::block::Block::Snow
                | crate::voxel::block::Block::Ice
        ) || knowledge.nav.tunnel_floor(bot.tile).is_some();
        if rocky && genome.niche() == EvoNiche::TunnelDriller {
            base_speed *= 1.25;
        }
        if paved {
            base_speed *= colony.world.theme.paved_speed_mult();
        } else {
            base_speed *= colony.era.offroad_speed_mult()
                * colony.world.theme.offroad_speed_mult();
        }
        // M22 Pass B: remember where the glide STARTED so the renderer can
        // smoothly interpolate this tick's whole-unit path steps.
        let start_tile = bot.tile;
        bot.move_accum += base_speed * bot.genome.speed * colony.landmark_speed_mult();
        while bot.move_accum >= 1.0 {
            match bot.path.first().copied() {
                Some(n) => {
                    bot.tile = n;
                    bot.path.remove(0);
                }
                None => break,
            }
            bot.move_accum -= 1.0;
        }
        if bot.tile != start_tile {
            // The bot advanced at least one tile: anchor the visual glide at
            // the previous tile and reset the interpolation to t=0 (the app
            // advances step_t every render frame with real dt).
            bot.prev_tile = start_tile;
            bot.step_t = 0.0;
        }
    }
    true
}

// ---- M17 2A: physical civil-engineer blueprint construction ------------

/// M17: is blueprint `bp` physically workable right now — reachable (tile
/// or a 4-neighbour) AND affordable with real resources/tools?
pub fn blueprint_workable(colony: &crate::sim::Colony, bp: &crate::sim::buildings::Blueprint) -> bool {
    let knowledge = PlanningKnowledge::new(colony);
    blueprint_workable_with_knowledge(colony, &knowledge, bp)
}

/// Variant used by a tick that already has a discovery snapshot.
pub fn blueprint_workable_with_knowledge(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bp: &crate::sim::buildings::Blueprint,
) -> bool {
    if !knowledge.is_known(bp.tile) || !knowledge.is_work_reachable(bp.tile) {
        return false;
    }
    match bp.kind {
        // Cut: bare hands for Grass/Dirt/Sand, WoodPick for Stone/Snow/Rock.
        BlueprintKind::Cut { .. } => {
            let block = colony.world.surface_block(bp.tile);
            ToolInventory::can_mine(colony.tools.effective(), block)
        }
        // Fill: spends 1 Dirt (or 1 Stone fallback).
        BlueprintKind::Fill { .. } => {
            colony.stockpile.has(Resource::Dirt, 1)
                || colony.stockpile.has(Resource::Stone, 1)
        }
        // Road: 1 StoneBrick (or 1 Dirt on flat dry ground!). Ramp: 1 StoneBrick.
        BlueprintKind::Road { deck_h } => {
            let elevated = colony.world.is_water(bp.tile) || deck_h > colony.world.height(bp.tile);
            colony.stockpile.has(Resource::StoneBrick, 1)
                || (!elevated && colony.stockpile.has(Resource::Dirt, 1))
        }
        BlueprintKind::Ramp => colony.stockpile.has(Resource::StoneBrick, 1),
        // Tunnel: WoodPick or better.
        BlueprintKind::Tunnel { .. } => colony.tools.effective() >= 1,
        // M20: building sites were PAID upfront when queued — always workable.
        BlueprintKind::Build { .. } => true,
        // M21: starship stages were PAID upfront too — always workable.
        BlueprintKind::RocketStage { .. } => true,
    }
}

/// M17: apply a FINISHED blueprint without an engineer reward so both ground
/// crews and hover drones share the exact same world mutation path.
pub(crate) fn apply_blueprint_completion(colony: &mut crate::sim::Colony, bp_idx: usize) {
    let bp = colony.blueprints.remove(bp_idx);
    match bp.kind {
        BlueprintKind::Cut { target_h } => {
            let h = colony.world.height(bp.tile);
            let block = colony.world.surface_block(bp.tile);
            let node_yield = colony.world.node_at(bp.tile).and_then(|n| n.kind.yields());
            colony.world.remove_node(bp.tile);
            colony.world.set_height(bp.tile, h.saturating_sub(1));
            // Excavated material: preserve a harvestable node's real yield
            // when its storage exists, otherwise use the usual excavation yield.
            if let Some(res) = node_yield && colony.has_physical_storage_for(res) {
                colony.stockpile.add(res, 1);
            } else if matches!(
                block,
                crate::voxel::block::Block::Stone
                    | crate::voxel::block::Block::IronOre
                    | crate::voxel::block::Block::AetherCore
            ) {
                colony.stockpile.add(Resource::Stone, 1);
            } else {
                colony.stockpile.add(Resource::Dirt, 1);
            }
            colony.sculpt_epoch += 1;
            // Multi-layer cuts: reset for the next layer until target_h.
            if colony.world.height(bp.tile) > target_h {
                colony.blueprints.push(crate::sim::buildings::Blueprint {
                    tile: bp.tile,
                    kind: bp.kind,
                    progress: 0.0,
                });
            }
        }
        BlueprintKind::Fill { target_h } => {
            if colony.stockpile.has(Resource::Dirt, 1) {
                colony.stockpile.remove(Resource::Dirt, 1);
            } else {
                colony.stockpile.remove(Resource::Stone, 1);
            }
            let h = colony.world.height(bp.tile);
            colony.world.set_height(bp.tile, (h + 1).min(crate::voxel::MAX_H));
            // Rising from water/sand paints excavated Dirt on top.
            if h < crate::voxel::SEA_LEVEL
                || colony.world.surface_block(bp.tile) == crate::voxel::block::Block::Sand
            {
                colony.world.overlay.insert(bp.tile, crate::voxel::block::Block::Dirt);
            }
            colony.sculpt_epoch += 1;
            // Multi-layer fills: reset until target_h is reached.
            if colony.world.height(bp.tile) < target_h {
                colony.blueprints.push(crate::sim::buildings::Blueprint {
                    tile: bp.tile,
                    kind: bp.kind,
                    progress: 0.0,
                });
            }
        }
        BlueprintKind::Road { deck_h } => {
            // Spec: deducts 1 StoneBrick, places the Road record, records
            // the deck elevation, bumps sculpt_epoch.
            colony.place_road_at(bp.tile, deck_h);
        }
        BlueprintKind::Ramp => {
            if colony.stockpile.has(Resource::StoneBrick, 1) {
                colony.stockpile.remove(Resource::StoneBrick, 1);
            }
            colony
                .buildings
                .push(crate::sim::buildings::Placed {
                    kind: crate::sim::buildings::Building::Ramp,
                    tile: bp.tile,
                });
            colony.sculpt_epoch += 1;
        }
        BlueprintKind::Tunnel { floor_h } => {
            let floor_h = floor_h
                .clamp(1, crate::voxel::MAX_H)
                .min(colony.world.height(bp.tile));
            colony.world.carve_tunnel(bp.tile, floor_h);
            colony.tunnels.insert(bp.tile, floor_h);
            colony.stockpile.add(Resource::Stone, 1); // excavated rock!
            colony.sculpt_epoch += 1;
        }
        // M20: the building RISES — clear any surface node on the pad (same
        // as try_place's find_pad) and push the real placed record. The cost
        // was already deducted upfront by `queue_building_site`.
        BlueprintKind::Build { kind } => {
            colony.world.remove_node(bp.tile);
            colony
                .buildings
                .push(crate::sim::buildings::Placed {
                    kind,
                    tile: bp.tile,
                });
            // M21: the completed Launchpad foundation IS starship stage 1.
            if kind == crate::sim::buildings::Building::Launchpad {
                colony.starship_stage = colony.starship_stage.max(1);
            }
            colony.sculpt_epoch += 1;
        }
        // M21: a starship stage RISES on top of the completed Launchpad —
        // no placed record (Pass B renders the physical stages from
        // `starship_stage`); the cost was deducted upfront by
        // `Colony::queue_rocket_stage`.
        BlueprintKind::RocketStage { stage } => {
            colony.starship_stage = colony.starship_stage.max(stage);
            if colony.starship_stage == 4 {
                let tile = colony.launchpad_tile().unwrap_or(colony.core_tile);
                colony.spawn_celebration(tile, [1.0, 0.85, 0.25]);
            }
            colony.sculpt_epoch += 1;
        }
    }
}

fn complete_blueprint(colony: &mut crate::sim::Colony, bp_idx: usize, bot: &mut Bot) {
    apply_blueprint_completion(colony, bp_idx);
    // Reward the civil engineer: fitness credit + refuel + gene pass-on.
    // Strong enough that active engineers can cross REPRO_ENERGY and breed.
    bot.gathered_count += 1;
    bot.gathered_value += 2;
    bot.energy = (bot.energy + 42.0).min(bot.max_energy);
}

#[derive(Clone, Copy, Debug)]
struct EngineeringCrewEntry {
    harvests: bool,
    target: Option<TileCoord>,
    scout_eligible: bool,
    roam_range: f32,
    id: u32,
}
/// A compact workforce snapshot used while `Colony::tick` has temporarily
/// taken `colony.bots` out of the colony.  The current bot is excluded by
/// index, so duplicate ids in tests or externally driven ticks cannot hide
/// another bot's blueprint assignment.
#[derive(Clone, Debug)]
pub struct EngineeringCrew {
    entries: Vec<Option<EngineeringCrewEntry>>,
    aether_scout_needed: bool,
}

impl EngineeringCrew {
    pub fn new(bots: &[Bot]) -> Self {
        Self {
            entries: bots
                .iter()
                .map(|bot| {
                    Some(EngineeringCrewEntry {
                        harvests: bot.kind.harvests(),
                        target: bot.target,
                        scout_eligible: bot.kind.harvests()
                            && bot.kind != BotKind::DeepMiner
                            && bot.depth == 0
                            && bot.carrying.is_none()
                            && bot.energy >= 80.0,
                        roam_range: bot.genome.roam_range,
                        id: bot.id,
                    })
                })
                .collect(),
            aether_scout_needed: bots.len() >= 6,
        }
    }

    /// Refresh one bot after its tick, making its new target visible to the
    /// remaining bots in this same deterministic pass.
    pub fn update(&mut self, index: usize, bot: &Bot) {
        if self.entries.len() <= index {
            self.entries.resize(index + 1, None);
        }
        self.entries[index] = Some(EngineeringCrewEntry {
            harvests: bot.kind.harvests(),
            target: bot.target,
            scout_eligible: bot.kind.harvests()
                && bot.kind != BotKind::DeepMiner
                && bot.depth == 0
                && bot.carrying.is_none()
                && bot.energy >= 80.0,
            roam_range: bot.genome.roam_range,
            id: bot.id,
        });
    }

    fn living_harvesters(&self) -> usize {
        self.entries
            .iter()
            .flatten()
            .filter(|entry| entry.harvests)
            .count()
    }

    /// The workforce snapshot remains available while `Colony::tick` has
    /// temporarily taken its bots vector out of the colony.
    fn workforce_len(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    fn scout_cap(&self, colony: &crate::sim::Colony) -> usize {
        if self.workforce_len() < 10
            && (self.aether_scout_needed
                || colony.tech.researched.contains(&crate::sim::Tech::Metallurgy))
            && !colony
                .known_nodes()
                .any(|node| node.kind == crate::voxel::block::Block::AetherCore)
        {
            return 2;
        }
        match self.workforce_len() {
            0..=9 => 0,
            10..=19 => 3,
            20..=34 => 5,
            _ => 7,
        }
    }

    fn active_fog_frontiers(&self, current_idx: usize, colony: &crate::sim::Colony) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != current_idx)
            .filter_map(|(_, entry)| entry.as_ref())
            .filter(|entry| {
                entry.harvests
                    && entry.target.is_some_and(|target| is_fog_frontier(colony, target))
            })
            .count()
    }

    /// Reserve scout slots for the most exploration-minded idle harvesters.
    /// Existing frontier assignments keep their slots; new assignments are
    /// ranked globally so low-roam bots processed early cannot take them all.
    fn should_scout(&self, current_idx: usize, colony: &crate::sim::Colony) -> bool {
        let cap = self.scout_cap(colony);
        if cap == 0 {
            return false;
        }
        let slots = cap.saturating_sub(self.active_fog_frontiers(current_idx, colony));
        if slots == 0 {
            return false;
        }
        let mut candidates = Vec::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            let Some(entry) = entry else { continue };
            if entry.scout_eligible && entry.target.is_none() {
                candidates.push((idx, entry));
            }
        }
        candidates.sort_by(|(a_idx, a), (b_idx, b)| {
            (b.roam_range >= 1.05)
                .cmp(&(a.roam_range >= 1.05))
                .then_with(|| b.roam_range.total_cmp(&a.roam_range))
                .then_with(|| (b.id % 7 == 0).cmp(&(a.id % 7 == 0)))
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a_idx.cmp(b_idx))
        });
        candidates
            .iter()
            .take(slots)
            .any(|(idx, _)| *idx == current_idx)
    }

    fn assigned_to(&self, tile: TileCoord, current_idx: usize) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != current_idx)
            .filter_map(|(_, entry)| entry.as_ref())
            .filter(|entry| entry.harvests && entry.target == Some(tile))
            .count()
    }

    fn engineering_count(&self, current_idx: usize, blueprint_tiles: &[TileCoord]) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != current_idx)
            .filter_map(|(_, entry)| entry.as_ref())
            .filter(|entry| {
                entry.harvests
                    && entry
                        .target
                        .is_some_and(|target| blueprint_tiles.contains(&target))
            })
            .count()
    }
}

/// M17: civil-engineer tick — an awake, empty-handed harvester walks to the
/// nearest workable blueprint and accumulates construction progress until
/// it completes.  When resources are harvestable, blueprint crews are capped
/// deterministically; a bot with no harvestable node in its component remains
/// free to engineer for recovery. Returns true when the bot walked/worked.
#[cfg_attr(not(test), allow(dead_code))]
fn engineering_tick(colony: &mut crate::sim::Colony, bot: &mut Bot, bot_idx: usize) -> bool {
    let mut crew = EngineeringCrew::new(&colony.bots);
    crew.update(bot_idx, bot);
    engineering_tick_with_crew(colony, bot, bot_idx, &crew)
}

fn engineering_tick_with_crew(
    colony: &mut crate::sim::Colony,
    bot: &mut Bot,
    bot_idx: usize,
    crew: &EngineeringCrew,
) -> bool {
    let knowledge = PlanningKnowledge::new(colony);
    engineering_tick_with_crew_and_knowledge(colony, &knowledge, bot, bot_idx, crew)
}

fn engineering_tick_with_crew_and_knowledge(
    colony: &mut crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    bot_idx: usize,
    crew: &EngineeringCrew,
) -> bool {
    if colony.blueprints.is_empty() {
        return false;
    }
    if bot.carrying.is_some() || bot.energy < LOW_ENERGY_SEEK {
        return false;
    }
    let tier = colony.tools.effective();
    let has_harvestable_node = colony.known_nodes().any(|n| {
        harvest_node_ready(colony, knowledge, bot.tile, tier, n)
    });
    // M20/M21: a PAID building site or starship stage outranks civil work.
    let build_site = |bp: &crate::sim::buildings::Blueprint| {
        matches!(
            bp.kind,
            BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. }
        )
    };
    // Try the nearest/high-priority workable blueprints instead of wedging
    // a bot on one blueprint whose route is temporarily unavailable.
    let mut candidates: Vec<(usize, TileCoord)> = colony
        .blueprints
        .iter()
        .enumerate()
        .filter(|(_, bp)| {
            blueprint_workable_with_knowledge(colony, knowledge, bp)
                && knowledge.can_work_from(bot.tile, bp.tile)
        })
        .map(|(idx, bp)| (idx, bp.tile))
        .collect();
    if candidates.is_empty() {
        return false;
    }

    let site_bps = candidates
        .iter()
        .filter(|(bp_idx, _)| build_site(&colony.blueprints[*bp_idx]))
        .count();
    let civil_bps = candidates.len() - site_bps;
    let living_harvesters = crew.living_harvesters().max(1);
    let civil_only = site_bps == 0;
    // Civil-only work may divert at most half of a six-or-larger workforce
    // when harvesting is possible. Paid sites retain their per-site crews.
    let max_eng_fraction = if has_harvestable_node && living_harvesters >= 6 && civil_only {
        (living_harvesters / 2).max(2)
    } else {
        living_harvesters
    };
    let eng_cap = site_bps
        .saturating_mul(6)
        .saturating_add(civil_bps.saturating_mul(2))
        .min(max_eng_fraction);
    let blueprint_tiles: Vec<TileCoord> = colony.blueprints.iter().map(|bp| bp.tile).collect();
    let engineers_already = crew.engineering_count(bot_idx, &blueprint_tiles);

    // Keep an existing valid assignment ahead of new candidates, then use
    // build priority and distance for deterministic tie-breaking.
    candidates.sort_by_key(|&(bp_idx, bp_tile)| {
        let bp = &colony.blueprints[bp_idx];
        (
            bot.target != Some(bp_tile),
            if build_site(bp) { 0 } else { 1 },
            crate::sim::pathfinding::heuristic(bot.tile, bp_tile),
        )
    });
    let mut available = Vec::new();
    for (bp_idx, bp_tile) in candidates {
        if has_harvestable_node {
            let crew_limit = if build_site(&colony.blueprints[bp_idx]) { 6 } else { 2 };
            if crew.assigned_to(bp_tile, bot_idx) >= crew_limit
                || engineers_already >= eng_cap
            {
                continue;
            }
        }
        available.push((bp_idx, bp_tile));
        if available.len() == 6 {
            break;
        }
    }

    let genome = bot.genome;
    for (bp_idx, bp_tile) in available {
        if knowledge.is_known(bot.tile) && in_reach(bot.tile, bp_tile) {
            // In reach: claim the assignment even when no path was needed,
            // so later bots in this tick see the crew slot is occupied.
            bot.target = Some(bp_tile);
            bot.path.clear();
            let bridgewrights = colony.has_relic(crate::voxel::PlanetTheme::Archipelago);
            let bp = &mut colony.blueprints[bp_idx];
            let mut power = bot.genome.mining_power;
            if bot.genome.niche() == EvoNiche::TunnelDriller
                && matches!(bp.kind, BlueprintKind::Cut { .. } | BlueprintKind::Tunnel { .. })
            {
                power *= 1.35;
            }
            if bridgewrights {
                power *= 1.15;
            }
            bp.progress += power;
            colony.hammer_taps_total = colony.hammer_taps_total.saturating_add(1);
            colony.blueprint_idle_ticks.insert(bp_tile, 0);
            colony.last_harvest = Some(bp_tile);
            if bp.progress < bp.kind.work_required() {
                return true; // handled: engineer working (claim the tick!)
            }
            complete_blueprint(colony, bp_idx, bot);
            return true;
        }

        if bot.target == Some(bp_tile) && !bot.path.is_empty() {
            walk_toward_with_knowledge(colony, knowledge, bot, bp_tile, genome);
            return true; // handled: engineer en route (claim the tick!)
        }

        if let Some(path) = knowledge.path_to_reach(
            bot.tile,
            bp_tile,
            genome.road_affinity,
            4_000,
        ) {
            bot.target = Some(bp_tile);
            bot.path = path.into_iter().skip(1).collect();
            walk_toward_with_knowledge(colony, knowledge, bot, bp_tile, genome);
            return true; // handled: engineer en route (claim the tick!)
        }
    }
    false
}

/// M15 P3: energy support tick — runs after bot movement and before
/// `evolution_tick`. (1) `recharge_tick`: ChargingStation pads give +30
/// energy/tick within 3 tiles; ColonyCore/CityHub hubs give a gentle
/// +5 trickle within 1 tile. (2) `share_energy_tick`: healthy bots
/// (>= SHARE_DONOR_MIN) within 2 tiles of a needy harvester
/// (< SHARE_NEED_MAX) transfer SHARE_AMOUNT (Researcher drones share
/// +25 once every 8 ticks); the donor earns an altruism fitness credit
/// so cooperative strains are rewarded by evolution.
pub fn energy_support_tick(colony: &mut crate::sim::Colony) {
    // M19: live energy-transfer beams are per-tick FX state (Pass B renders
    // them as glowing 3D beams).
    colony.energy_arcs.clear();
    recharge_tick(colony);

    // Underground bots recharge near discovered shafts or breached magma pockets.
    let shafts: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| {
            b.kind == Building::MineShaft && colony.is_tile_discovered(b.tile)
        })
        .map(|b| b.tile)
        .collect();
    for bot in &mut colony.bots {
        if bot.depth < 1 || bot.energy >= CHARGER_CAP {
            continue;
        }
        let near_shaft = shafts
            .iter()
            .any(|&shaft| crate::sim::pathfinding::heuristic(bot.tile, shaft) <= 2);
        let at_magma = [
            bot.tile,
            crate::voxel::step_tile(bot.tile, 1, 0),
            crate::voxel::step_tile(bot.tile, -1, 0),
            crate::voxel::step_tile(bot.tile, 0, 1),
            crate::voxel::step_tile(bot.tile, 0, -1),
        ]
            .into_iter()
            .any(|tile| {
                colony.world.natural_cavern_at(tile, bot.depth)
                    == Some(crate::voxel::NaturalCavern::MagmaPocket)
                    && colony.world.is_underground_excavated(tile, bot.depth)
            });
        if near_shaft || at_magma {
            bot.energy = (bot.energy + 18.0).min(CHARGER_CAP);
        }
    }

    // Phase 5: discovered signature landmarks provide a passive local recharge.
    // Snapshot the known sources first so the mutable bot loop can apply the
    // gains without borrowing the world through the colony.
    let landmark_gains: Vec<(TileCoord, f32)> = colony
        .world
        .landmarks
        .iter()
        .filter_map(|landmark| {
            if !colony.is_tile_discovered(landmark.tile) {
                return None;
            }
            let gain = match landmark.kind {
                crate::voxel::LandmarkKind::GeothermalVent => 14.0,
                crate::voxel::LandmarkKind::HeartwoodGrove => 6.0,
                _ => return None,
            };
            Some((landmark.tile, gain))
        })
        .collect();
    for bot in &mut colony.bots {
        let gain = landmark_gains
            .iter()
            .filter(|(tile, _)| bot.tile.face_dist(*tile) <= 4)
            .map(|(_, gain)| *gain)
            .sum::<f32>();
        if gain > 0.0 {
            bot.energy = (bot.energy + gain).min(bot.max_energy);
        }
    }

    share_energy_tick(colony);
}

/// M15 P3: ChargingStation recharge (+30/tick within 3 tiles, clamped to
/// `max_energy`) + city-hub trickle charge (+5/tick within 1 tile).
/// M19: SolarFlare boosts every Charger to +40/tick, and each applied
/// charge pushes a live energy-beam arc (charger beams always; hub
/// trickle beams only while the bot is genuinely low, < 95 energy).
fn recharge_tick(colony: &mut crate::sim::Colony) {
    let chargers: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| {
            b.kind == crate::sim::buildings::Building::ChargingStation
                && colony.is_tile_discovered(b.tile)
        })
        .map(|b| b.tile)
        .collect();
    let hubs: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&tile| colony.is_tile_discovered(tile))
        .collect();
    if chargers.is_empty() && hubs.is_empty() {
        return;
    }
    // M28: the complete solar-surge output, also used by Dyson collectors.
    let charger_rate = (30.0 + colony.era.charger_bonus()) * colony.era.charger_surge_mult();
    for bot in &mut colony.bots {
        if bot.depth > 0 {
            continue;
        }
        let mut charge = 0.0f32;
        let mut arc_src: Option<(TileCoord, bool)> = None; // (source, from_charger)
        for &st in &chargers {
            if crate::sim::pathfinding::heuristic(bot.tile, st) <= 5 {
                charge += charger_rate;
                arc_src = Some((st, true));
                break; // one pad is enough — no stacking
            }
        }
        if charge == 0.0 {
            for &hub in &hubs {
                if crate::sim::pathfinding::heuristic(bot.tile, hub) <= 4 {
                    charge += 8.0;
                    arc_src = Some((hub, false));
                    break;
                }
            }
        }
        if charge > 0.0 && bot.energy < CHARGER_CAP {
            // M19 beam FX: hubs only beam while the bot is low (< 95).
            let wants_beam = match arc_src {
                Some((_, true)) => true,
                Some((_, false)) => bot.energy < 95.0,
                None => false,
            };
            bot.energy = (bot.energy + charge).min(CHARGER_CAP);
            if let Some((src, _)) = arc_src
                && wants_beam
                && colony.energy_arcs.len() < 24
            {
                colony.energy_arcs.push((src, bot.tile, true));
            }
        }
    }
}

/// M15 P3: cooperative energy sharing (teammate rescue). Any donor with
/// energy >= SHARE_DONOR_MIN within 2 tiles of a harvester receiver with
/// energy < SHARE_NEED_MAX transfers SHARE_AMOUNT; the donor gains a small
/// altruism credit (`gathered_value += 1`) so cooperative strains evolve.
fn share_energy_tick(colony: &mut crate::sim::Colony) {
    // Snapshot donor/receiver pairs (indices + tiles) to satisfy the borrow
    // checker, then apply the transfers.
    let mut plan: Vec<(usize, usize, f32)> = Vec::new();
    for di in 0..colony.bots.len() {
        let donor_ok = colony.bots[di].energy >= SHARE_DONOR_MIN;
        if !donor_ok {
            continue;
        }
        let donor_researcher = !colony.bots[di].kind.harvests();
        let medic = colony.bots[di].genome.niche() == EvoNiche::AltruistMedic;
        // Researcher field-support drones share +25 once every 8 ticks.
        if donor_researcher && !medic && !colony.tick_count.is_multiple_of(8) {
            continue;
        }
        let amount = if medic {
            45.0
        } else if donor_researcher {
            25.0
        } else {
            SHARE_AMOUNT
        };
        let range = if medic { 3 } else { 2 };
        for ri in 0..colony.bots.len() {
            if ri == di
                || colony.bots[di].depth != colony.bots[ri].depth
                || !colony.bots[ri].kind.harvests()
            {
                continue;
            }
            if colony.bots[ri].energy >= SHARE_NEED_MAX {
                continue;
            }
            if crate::sim::pathfinding::heuristic(colony.bots[di].tile, colony.bots[ri].tile) <= range {
                plan.push((di, ri, amount));
                break; // one share per donor per tick
            }
        }
    }
    for (di, ri, amount) in plan {
        let medic = colony.bots[di].genome.niche() == EvoNiche::AltruistMedic;
        let rescue = colony.bots[ri].energy <= 1.0;
        let donor_cost = if medic {
            25.0
        } else if colony.bots[di].kind.harvests() {
            amount
        } else {
            0.0
        };
        colony.bots[di].energy -= donor_cost;
        colony.bots[ri].energy = (colony.bots[ri].energy + amount).min(colony.bots[ri].max_energy);
        if medic && rescue {
            // Field-capacitor reward for reviving a depleted teammate.
            colony.bots[di].energy = (colony.bots[di].energy + 10.0).min(colony.bots[di].max_energy);
        }
        // Altruism fitness credit: medics receive a larger rescue credit.
        colony.bots[di].gathered_value += if medic { 4 } else { 1 };
        colony.energy_shares_total += 1;
        colony.last_energy_share = Some(colony.bots[ri].tile);
        // M19: teammate share beam FX (capped at 24 arcs/tick).
        if colony.energy_arcs.len() < 24 {
            colony.energy_arcs.push((colony.bots[di].tile, colony.bots[ri].tile, false));
        }
    }
}

/// One harvesting tick (Miner / Hauler) with precomputed road set.
/// `stranded` = tiles of the colony's depleted (stopped) bots for the M15
/// P3 rescue detour (snapshot taken before the movement loop — depleted
/// bots never move, so it stays valid for the whole tick).
pub fn harvest_tick_with_roads(
    colony: &mut crate::sim::Colony,
    bot: &mut Bot,
    bot_idx: usize,
    stranded: &[TileCoord],
) -> bool {
    let mut crew = EngineeringCrew::new(&colony.bots);
    crew.update(bot_idx, bot);
    harvest_tick_with_roads_and_crew(colony, bot, bot_idx, stranded, &crew)
}

/// Variant used by `Colony::tick`, which owns a workforce snapshot while the
/// bots vector is temporarily taken out of the colony.
pub fn harvest_tick_with_roads_and_crew(
    colony: &mut crate::sim::Colony,
    bot: &mut Bot,
    bot_idx: usize,
    stranded: &[TileCoord],
    crew: &EngineeringCrew,
) -> bool {
    let knowledge = PlanningKnowledge::new(colony);
    harvest_tick_with_roads_crew_and_knowledge(
        colony, &knowledge, bot, bot_idx, stranded, crew,
    )
}

pub fn harvest_tick_with_roads_crew_and_knowledge(
    colony: &mut crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    bot_idx: usize,
    stranded: &[TileCoord],
    crew: &EngineeringCrew,
) -> bool {
    // Auto-equip best available tool every tick.
    bot.tier = colony.tools.effective();

    // Sculpt since planning => stale routes drop and the bot re-picks.
    if bot.path_epoch != colony.sculpt_epoch {
        bot.path_epoch = colony.sculpt_epoch;
        bot.path.clear();
        bot.target = None;
        bot.mining_accum = 0.0;
    }

    // ---- M15 P3: ZERO ENERGY = POWERED DOWN (stopped, NOT gone) ----
    // A depleted harvester stops in place: no walking, no mining — it waits
    // until a teammate shares energy or a ChargingStation recharges it.
    if bot.is_depleted() {
        bot.mining_accum = 0.0;
        return false;
    }
    // Select one rescue destination for this tick. Medics can leave from the
    // normal donor threshold and cover a 12-tile field-rescue radius; other
    // harvesters retain their existing 95-energy / 14-tile detour behavior.
    let medic = bot.genome.niche() == EvoNiche::AltruistMedic;
    let rescue_threshold = if medic { SHARE_DONOR_MIN } else { 95.0 };
    let rescue_range = if medic { 12 } else { 14 };
    let rescue_target = if bot.carrying.is_none() && bot.energy >= rescue_threshold {
        stranded
            .iter()
            .filter(|&&t| {
                t != bot.tile && knowledge.can_work_from(bot.tile, t)
            })
            .filter(|&&t| crate::sim::pathfinding::heuristic(bot.tile, t) <= rescue_range)
            .min_by_key(|&&t| crate::sim::pathfinding::heuristic(bot.tile, t))
            .copied()
    } else {
        None
    };

    // ---- M15 P3: low-energy recharge seek (before running dry!) ----
    // An awake, empty-handed harvester below LOW_ENERGY_SEEK walks toward the
    // nearest ChargingStation (+30/tick, radius 5) — or a nearby CityHub/Core
    // (+8/tick, radius 4, within 20 tiles) when no Charger is closer — so
    // early bots never stall permanently next to the capital while NEVER
    // interrupting starter bots (energy = 100) or bots depositing loot!
    if bot.carrying.is_none()
        && !(medic && rescue_target.is_some())
        && bot.energy < CHARGED_RESUME
    {
        let mut best_pad: Option<(usize, TileCoord, usize, bool)> = None;
        for b in &colony.buildings {
            if b.kind == crate::sim::buildings::Building::ChargingStation
                && knowledge.is_known(b.tile)
                && knowledge.same_component(bot.tile, b.tile)
            {
                let d = crate::sim::pathfinding::heuristic(bot.tile, b.tile);
                let score = d.saturating_sub(12);
                if best_pad.is_none_or(|(bs, _, _, _)| score < bs) {
                    best_pad = Some((score, b.tile, 2, true));
                }
            }
        }
        for hub in colony.city_hubs() {
            if !knowledge.is_known(hub) || !knowledge.same_component(bot.tile, hub) {
                continue;
            }
            let d = crate::sim::pathfinding::heuristic(bot.tile, hub);
            if d <= 14 && best_pad.is_none_or(|(bs, _, _, _)| d < bs) {
                best_pad = Some((d, hub, 3, false));
            }
        }
        if let Some((_, pad, hold_r, is_charger)) = best_pad {
            let d = crate::sim::pathfinding::heuristic(bot.tile, pad);
            let seek_thresh = if is_charger { LOW_ENERGY_SEEK } else { 32.0 };
            let hold_thresh = if is_charger { CHARGED_RESUME } else { 68.0 };
            if bot.energy < seek_thresh || (d <= hold_r && bot.energy < hold_thresh) {
                bot.mining_accum = 0.0;
                if d > hold_r {
                    if bot.target != Some(pad) {
                        bot.target = Some(pad);
                        bot.path.clear();
                    }
                    let genome = bot.genome;
                    walk_toward_with_knowledge(colony, knowledge, bot, pad, genome);
                }
                return false; // charging toward resume threshold
            }
        }
    }

    // ---- M15 P3: cooperative rescue detour (smart, optional) ----
    // Walk toward the selected stranded teammate so the proximity energy
    // share jumps them back to life. Medics use their efficient field
    // capacitor; `energy_support_tick` performs the actual transfer.
    if let Some(stranded_tile) = rescue_target {
        bot.mining_accum = 0.0;
        if bot.target != Some(stranded_tile) {
            bot.target = Some(stranded_tile);
            bot.path.clear();
        }
        let genome = bot.genome;
        walk_toward_with_knowledge(colony, knowledge, bot, stranded_tile, genome);
        return false;
    }

    // ---- M17 2A: civil-engineer blueprint construction ----
    // Awake, empty-handed harvesters physically walk to queued blueprints
    // and dig/fill/pave them tile-by-tile (real Dirt/Stone/StoneBrick).
    if engineering_tick_with_crew_and_knowledge(colony, knowledge, bot, bot_idx, crew) {
        return true;
    }

    // ---- Phase 1: carrying loot => top up, else return to storage ----
    if let Some((res, amt)) = bot.carrying {
        let cap = bot.genome.carry_cap();
        // M14 multi-carry: a strong bot keeps stocking the SAME resource
        // while its pack has room and it is not yet aging.
        let top_up = amt < cap
            && !bot.aging()
            && same_resource_nearby_with_knowledge(
                colony,
                knowledge,
                bot.tile,
                res,
                bot.tier,
                6,
            )
            .is_some();
        if !top_up {
            let Some(storage) = colony
                .buildings
                .iter()
                .filter(|b| {
                    b.kind.storage_resource() == Some(res)
                        && knowledge.is_known(b.tile)
                        && knowledge.can_work_from(bot.tile, b.tile)
                })
                .min_by_key(|b| crate::sim::pathfinding::heuristic(bot.tile, b.tile))
                .map(|b| b.tile)
            else {
                return false; // no reachable storage for this resource yet: wait
            };
            if knowledge.is_known(bot.tile) && in_reach(bot.tile, storage) {
                // Deposit ALL carried units at once.
                colony.stockpile.add(res, amt);
                colony.mined_total += amt;
                colony.last_mine_tick = colony.tick_count;
                if res == Resource::Stone {
                    colony.last_stone_mine_tick = colony.tick_count;
                } else if res == Resource::IronOre {
                    colony.last_iron_mine_tick = colony.tick_count;
                }
                bot.gathered_count += amt;
                bot.gathered_value += amt * resource_gather_value(res);
                // M15: refuel on delivery — richer loot & multi-carry surge energy
                // so thriving harvesters reproduce naturally while long slow
                // off-road crawls still starve out.
                let gain = amt as f32 * (28.0 + resource_gather_value(res) as f32 * 8.0);
                bot.energy = (bot.energy + gain).min(bot.max_energy);
                bot.carrying = None;
                bot.path.clear();
                bot.target = None;
                return true; // deposited!
            }
            let genome = bot.genome;
            walk_toward_with_knowledge(colony, knowledge, bot, storage, genome);
            return false;
        }
        // Keep harvesting: pin the target to the nearest same-resource node
        // (walk to it if out of reach, mine it right away if in reach).
        if let Some(n) = same_resource_nearby_with_knowledge(
            colony,
            knowledge,
            bot.tile,
            res,
            bot.tier,
            6,
        )
            && bot.target != Some(n)
        {
            bot.target = Some(n);
            bot.path.clear();
        }
    }

    // ---- Phase 2: pick a target node (tier + storage gated) ----
    // Idle, high-energy harvesters may scout only after engineering and cargo
    // handling have had priority. Existing targets are never replaced here.
    if bot.target.is_none()
        && crew.should_scout(bot_idx, colony)
        && let Some((t, path)) = pick_fog_frontier_target(colony, knowledge, bot.tile, bot_idx)
    {
        bot.target = Some(t);
        bot.path = path;
        bot.mining_accum = 0.0;
    }
    // M19: a CityHub target is a VALID migration destination (pioneer
    // walks reinforce empty satellite cities) — keep it, don't re-pick.
    let need_new_target = bot.target.is_none_or(|t| {
        if !colony.is_tile_discovered(t) {
            return true;
        }
        let cityhub = colony.buildings.iter().any(|b| {
            knowledge.is_known(b.tile)
                && b.kind == crate::sim::buildings::Building::CityHub
                && b.tile == t
        });
        let harvestable = colony.world.node_at(t).is_some_and(|n| {
            ToolInventory::can_mine(bot.tier, n.kind)
                && n.kind.yields().is_some_and(|r| {
                    knowledge.has_storage_for(colony, bot.tile, r)
                })
        });
        !cityhub && !harvestable && !is_fog_frontier(colony, t)
    });
    if need_new_target {
        // Backoff ONLY after a failed search (encoded as negative move_accum)
        // so normal post-deposit retargeting is instant while marooned bots
        // never spin A* every tick.
        if bot.move_accum < 0.0 {
            bot.move_accum = (bot.move_accum + 1.0).min(0.0);
            return false;
        }
        bot.mining_accum = 0.0;
        let genome = bot.genome;
        if let Some((t, path)) = pick_target_and_path_with_knowledge(
            colony,
            knowledge,
            bot.tile,
            bot.tier,
            bot_idx,
            genome,
        ) {
            bot.target = Some(t);
            bot.path = path;
        } else {
            bot.target = None;
            bot.path.clear();
            bot.move_accum = -12.0;
            return false;
        }
    }
    let Some(target) = bot.target else { return false };

    // A frontier assignment is a walk-to-reveal order, not a mining order.
    // Valid resource and paid construction targets keep their normal priority.
    let paid_construction = colony.blueprints.iter().any(|bp| {
        bp.tile == target
            && matches!(
                bp.kind,
                BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. }
            )
    });
    let cityhub = colony.buildings.iter().any(|b| {
        knowledge.is_known(b.tile)
            && b.kind == crate::sim::buildings::Building::CityHub
            && b.tile == target
    });
    let harvestable = colony.world.node_at(target).is_some_and(|n| {
        ToolInventory::can_mine(bot.tier, n.kind)
            && n.kind.yields().is_some_and(|r| {
                knowledge.has_storage_for(colony, bot.tile, r)
            })
    });
    if is_fog_frontier(colony, target) && !paid_construction && !cityhub && !harvestable {
        bot.mining_accum = 0.0;
        if bot.tile == target {
            bot.target = None;
            bot.path.clear();
            return false;
        }
        let genome = bot.genome;
        walk_toward_with_knowledge(colony, knowledge, bot, target, genome);
        return false;
    }

    // ---- Phase 3: walk & multi-tick mining ----
    if !knowledge.is_known(bot.tile) || !in_reach(bot.tile, target) {
        bot.mining_accum = 0.0;
        let genome = bot.genome;
        walk_toward_with_knowledge(colony, knowledge, bot, target, genome);
        return false;
    }

    // In reach: mine the node over `mining_duration` ticks (scaled by the
    // bot's MINING POWER gene).
    // A target may have been assigned before discovery changed; never mine a
    // resource that the colony has not surveyed yet.
    if !colony.is_tile_discovered(target) {
        bot.target = None;
        bot.path.clear();
        return false;
    }
    let Some(node) = colony.world.node_at(target) else {
        bot.target = None;
        return false;
    };
    let needed = ToolInventory::mining_duration(bot.tier, node.kind) as f32;
    // M19: BloomRain softens Wood (1.25x mining accumulator gain).
    let mut power = bot.genome.mining_power;
    if bot.genome.niche() == EvoNiche::TunnelDriller
        && matches!(
            node.kind,
            crate::voxel::block::Block::Stone
                | crate::voxel::block::Block::IronOre
                | crate::voxel::block::Block::AetherCore
        )
    {
        power *= 1.35;
    }
    if node.kind == crate::voxel::block::Block::Wood {
        power *= colony.era.wood_mining_mult();
    }
    power *= colony.landmark_speed_mult();
    bot.mining_accum += power;
    colony.last_harvest = Some(target); // drives live mining spark FX
    if bot.mining_accum >= needed
        && let Some(n) = colony.world.remove_node(target)
    {
        colony.sculpt_epoch = colony.sculpt_epoch.wrapping_add(1);
        // PERMANENT removal: the voxel is gone for good. Loot rides in the
        // bot's hands (stacking up to `carry_cap` of the SAME resource) until
        // a matching storage unit accepts it.
        match n.kind {
            crate::voxel::block::Block::Wood => {
                colony.wood_chopped_total = colony.wood_chopped_total.saturating_add(1);
            }
            crate::voxel::block::Block::Stone
            | crate::voxel::block::Block::IronOre
            | crate::voxel::block::Block::AetherCore => {
                colony.mineral_mined_total = colony.mineral_mined_total.saturating_add(1);
            }
            _ => {}
        }
        let cap = bot.genome.carry_cap();
        let yield_amount = if matches!(
            n.kind,
            crate::voxel::block::Block::Stone | crate::voxel::block::Block::IronOre
        ) {
            let bonus_percent =
                ((colony.world.theme.mineral_mining_mult() - 1.0) * 100.0).round() as u32;
            bot.mineral_yield_accum += bonus_percent;
            let bonus = bot.mineral_yield_accum / 100;
            bot.mineral_yield_accum %= 100;
            1 + bonus
        } else {
            1
        };
        bot.carrying = match (bot.carrying, n.kind.yields()) {
            (Some((r, a)), Some(nr)) if r == nr => {
                Some((r, (a + yield_amount).min(cap)))
            }
            (_, Some(r)) => Some((r, yield_amount.min(cap))),
            _ => None,
        };
        bot.mining_accum = 0.0;
        bot.target = None;
        bot.path.clear();
        return true;
    }
    false
}

fn walk_toward_3d(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    goal: (TileCoord, u8),
    reach: bool,
) -> bool {
    if !knowledge.is_known(goal.0) {
        bot.path_3d.clear();
        bot.target = None;
        bot.target_depth = None;
        return false;
    }
    if bot.path_3d.is_empty() {
        let path = if reach {
            knowledge.path_to_reach_3d(
                (bot.tile, bot.depth),
                goal,
                bot.genome.road_affinity,
                4_000,
            )
        } else {
            knowledge.path_3d(
                (bot.tile, bot.depth),
                goal,
                bot.genome.road_affinity,
                4_000,
            )
        };
        match path {
            Some(p) => bot.path_3d = p.into_iter().skip(1).collect(),
            None => {
                bot.target = None;
                bot.target_depth = None;
                return false;
            }
        }
    }
    let paved = bot.depth == 0 && is_paved(bot.tile, &knowledge.nav);
    let speed = move_speed_for_bot(colony, bot, paved);
    let start_tile = bot.tile;
    let start_depth = bot.depth;
    bot.move_accum += speed;
    while bot.move_accum >= 1.0 {
        let Some(next @ (nt, nd)) = bot.path_3d.first().copied() else {
            break;
        };
        if !crate::sim::pathfinding::can_step_3d(
            &knowledge.world,
            (bot.tile, bot.depth),
            next,
            &knowledge.nav,
        ) {
            bot.path_3d.clear();
            break;
        }
        bot.tile = nt;
        bot.depth = nd;
        bot.path_3d.remove(0);
        bot.move_accum -= 1.0;
    }
    if bot.tile != start_tile || bot.depth != start_depth {
        bot.prev_tile = start_tile;
        bot.prev_depth = start_depth;
        bot.step_t = 0.0;
    }
    true
}

#[allow(dead_code)]
pub fn deep_miner_tick(
    colony: &mut crate::sim::Colony,
    bot: &mut Bot,
    bot_idx: usize,
) -> bool {
    let knowledge = PlanningKnowledge::new(colony);
    deep_miner_tick_with_knowledge(colony, &knowledge, bot, bot_idx)
}

pub fn deep_miner_tick_with_knowledge(
    colony: &mut crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    bot_idx: usize,
) -> bool {
    bot.tier = colony.tools.effective();
    if bot.path_epoch != colony.sculpt_epoch {
        bot.path_epoch = colony.sculpt_epoch;
        bot.path.clear();
        if bot.depth == 0 {
            bot.path_3d.clear();
        }
    }
    if bot.is_depleted() {
        bot.mining_accum = 0.0;
        return false;
    }
    if !bot.has_cargo() && bot.energy < CHARGED_RESUME {
        let mut pad = colony
            .buildings
            .iter()
            .filter(|b| {
                b.kind == Building::ChargingStation && knowledge.is_known(b.tile)
            })
            .map(|b| b.tile)
            .min_by_key(|&tile| crate::sim::pathfinding::heuristic(bot.tile, tile));
        if pad.is_none() {
            pad = colony
                .city_hubs()
                .into_iter()
                .filter(|&tile| knowledge.is_known(tile))
                .min_by_key(|&tile| crate::sim::pathfinding::heuristic(bot.tile, tile));
        }
        if let Some(pad) = pad {
            let distance = crate::sim::pathfinding::heuristic(bot.tile, pad);
            if bot.energy < LOW_ENERGY_SEEK
                || (bot.depth == 0 && distance <= 2 && bot.energy < CHARGED_RESUME)
            {
                bot.mining_accum = 0.0;
                if bot.depth > 0 || distance > 2 {
                    if bot.target != Some(pad) || bot.target_depth != Some(0) {
                        bot.target = Some(pad);
                        bot.target_depth = Some(0);
                        bot.path_3d.clear();
                    }
                    walk_toward_3d(colony, knowledge, bot, (pad, 0), true);
                }
                return false;
            }
        }
    }

    if !bot.has_cargo() && colony.has_deep_core_boring() && bot.tier >= crate::sim::tools::TIER4 {
        let bore = colony.core_tunnels.iter().enumerate().find_map(|(idx, ct)| {
            if ct.complete {
                return None;
            }
            let a_known = knowledge.is_known(ct.shaft_a);
            let b_known = knowledge.is_known(ct.shaft_b);
            if !a_known && !b_known {
                return None;
            }
            let entry_shaft = match (a_known, b_known) {
                (true, false) => ct.shaft_a,
                (false, true) => ct.shaft_b,
                _ if crate::sim::pathfinding::heuristic(bot.tile, ct.shaft_a)
                    <= crate::sim::pathfinding::heuristic(bot.tile, ct.shaft_b) =>
                {
                    ct.shaft_a
                }
                _ => ct.shaft_b,
            };
            Some((idx, (entry_shaft, crate::voxel::MAX_UNDERGROUND_DEPTH)))
        });
        if let Some((ct_idx, bore_pos)) = bore {
            if (bot.tile, bot.depth) != bore_pos {
                walk_toward_3d(colony, knowledge, bot, bore_pos, false);
                return false;
            }
            let delta = 0.025
                * bot.genome.mining_power
                * if bot.genome.niche() == EvoNiche::TunnelDriller {
                    1.35
                } else {
                    1.0
                }
                * colony.landmark_speed_mult();
            let (aether_gained, uranium_gained, completed) =
                colony.advance_core_tunnel(ct_idx, delta);
            colony.last_harvest = Some(bore_pos.0);
            bot.mining_accum = (bot.mining_accum + 1.0) % 4.0;
            if aether_gained > 0 || uranium_gained > 0 || completed {
                bot.gathered_count += aether_gained + uranium_gained;
                bot.gathered_value += aether_gained * 8 + uranium_gained * 10;
                bot.energy = (bot.energy + 36.0).min(bot.max_energy);
            }
            if completed {
                bot.mining_accum = 0.0;
                bot.target = None;
                bot.target_depth = None;
                bot.path_3d.clear();
            }
            return true;
        }
    }

    if bot.has_cargo() {
        let dropoff = if let Some((res, _)) = bot.carrying {
            colony
                .buildings
                .iter()
                .filter(|b| {
                    b.kind.storage_resource() == Some(res) && knowledge.is_known(b.tile)
                })
                .map(|b| b.tile)
                .min_by_key(|&tile| crate::sim::pathfinding::heuristic(bot.tile, tile))
                .or_else(|| {
                    colony
                        .city_hubs()
                        .into_iter()
                        .filter(|&tile| knowledge.is_known(tile))
                        .min_by_key(|&tile| {
                            crate::sim::pathfinding::heuristic(bot.tile, tile)
                        })
                })
        } else {
            colony
                .buildings
                .iter()
                .filter(|b| {
                    matches!(
                        b.kind,
                        Building::OreStorage
                            | Building::CrystalStorage
                            | Building::CityHub
                            | Building::ColonyCore
                    ) && knowledge.is_known(b.tile)
                })
                .map(|b| b.tile)
                .min_by_key(|&tile| crate::sim::pathfinding::heuristic(bot.tile, tile))
        }
        .unwrap_or(colony.core_tile);

        if bot.depth == 0 && in_reach(bot.tile, dropoff) {
            if let Some((res, amt)) = bot.carrying {
                colony.stockpile.add(res, amt);
                colony.mined_total += amt;
                colony.mineral_mined_total += amt;
                colony.last_mine_tick = colony.tick_count;
                if res == Resource::Stone {
                    colony.last_stone_mine_tick = colony.tick_count;
                } else if res == Resource::IronOre {
                    colony.last_iron_mine_tick = colony.tick_count;
                }
                bot.gathered_count += amt;
                bot.gathered_value += amt * resource_gather_value(res);
                let gain = amt as f32 * (28.0 + resource_gather_value(res) as f32 * 8.0);
                bot.energy = (bot.energy + gain).min(bot.max_energy);
            }
            if let Some((dm, amt)) = bot.carrying_deep {
                colony.stockpile.add_deep(dm, amt);
                colony.mined_total += amt;
                colony.mineral_mined_total += amt;
                colony.last_mine_tick = colony.tick_count;
                bot.gathered_count += amt;
                bot.gathered_value += amt * (dm.tier() as u32 * 2).max(2);
                let gain = amt as f32 * (28.0 + dm.tier() as f32 * 10.0);
                bot.energy = (bot.energy + gain).min(bot.max_energy);
            }
            bot.carrying = None;
            bot.carrying_deep = None;
            bot.target = None;
            bot.target_depth = None;
            bot.path_3d.clear();
            bot.path.clear();
            return true;
        }

        if bot.target != Some(dropoff) || bot.target_depth != Some(0) {
            bot.target = Some(dropoff);
            bot.target_depth = Some(0);
            bot.path_3d.clear();
        }
        walk_toward_3d(colony, knowledge, bot, (dropoff, 0), true);
        return false;
    }

    colony
        .dig_orders
        .retain(|o| !colony.world.is_underground_excavated(o.tile, o.depth));
    let current_valid = match (bot.target, bot.target_depth) {
        (Some(tile), Some(depth)) => {
            colony.dig_orders.iter().any(|o| o.tile == tile && o.depth == depth)
                && matches!(
                    colony.world.underground_cell(tile, depth),
                    crate::voxel::UndergroundCell::Solid(_)
                )
                && ToolInventory::can_mine_at_depth(
                    bot.tier,
                    colony.world.underground_block(tile, depth),
                    depth,
                )
        }
        _ => false,
    };
    if !current_valid {
        bot.target = None;
        bot.target_depth = None;
        bot.path_3d.clear();
        bot.mining_accum = 0.0;
    }

    if bot.target.is_none() || bot.target_depth.is_none() {
        let mut candidates: Vec<crate::sim::buildings::DigOrder> = colony
            .dig_orders
            .iter()
            .copied()
            .filter(|o| {
                knowledge.is_known(o.tile)
                    && !colony.world.is_underground_excavated(o.tile, o.depth)
                    && ToolInventory::can_mine_at_depth(
                        bot.tier,
                        colony.world.underground_block(o.tile, o.depth),
                        o.depth,
                    )
            })
            .collect();
        candidates.sort_by_key(|o| {
            (
                crate::sim::pathfinding::heuristic_3d(
                    (bot.tile, bot.depth),
                    (o.tile, o.depth),
                ),
                o.depth,
                o.tile.index().wrapping_add(bot_idx * 17),
            )
        });
        for o in candidates.into_iter().take(16) {
            if in_reach_3d((bot.tile, bot.depth), (o.tile, o.depth)) {
                bot.target = Some(o.tile);
                bot.target_depth = Some(o.depth);
                bot.path_3d.clear();
                break;
            }
            if let Some(p) = knowledge.path_to_reach_3d(
                (bot.tile, bot.depth),
                (o.tile, o.depth),
                bot.genome.road_affinity,
                4_000,
            ) {
                bot.target = Some(o.tile);
                bot.target_depth = Some(o.depth);
                bot.path_3d = p.into_iter().skip(1).collect();
                break;
            }
        }
    }

    if bot.target.is_none() || bot.target_depth.is_none() {
        if bot.depth > 0 {
            walk_toward_3d(colony, knowledge, bot, (colony.core_tile, 0), true);
        }
        return false;
    }

    let (Some(target_tile), Some(target_depth)) = (bot.target, bot.target_depth) else {
        return false;
    };
    if !in_reach_3d((bot.tile, bot.depth), (target_tile, target_depth)) {
        bot.mining_accum = 0.0;
        walk_toward_3d(colony, knowledge, bot, (target_tile, target_depth), true);
        return false;
    }
    let block = colony.world.underground_block(target_tile, target_depth);
    if colony.world.is_underground_excavated(target_tile, target_depth)
        || !ToolInventory::can_mine_at_depth(bot.tier, block, target_depth)
    {
        bot.target = None;
        bot.target_depth = None;
        bot.path_3d.clear();
        bot.mining_accum = 0.0;
        return false;
    }
    bot.mining_accum += bot.genome.mining_power
        * (if bot.genome.niche() == EvoNiche::TunnelDriller {
            1.35
        } else {
            1.0
        })
        * colony.landmark_speed_mult();
    colony.last_harvest = Some(target_tile);
    let needed = ToolInventory::mining_duration_at_depth(bot.tier, block, target_depth) as f32;
    if bot.mining_accum >= needed {
        match colony.mine_underground_for_haul(target_tile, target_depth, bot.tier) {
            Ok((_block, res_yield, deep_yield)) => {
                colony.remove_dig_order(target_tile, target_depth);
                let cap = bot.genome.carry_cap();
                if let Some((res, amt)) = res_yield {
                    bot.carrying = match bot.carrying {
                        Some((r, a)) if r == res => Some((r, (a + amt).min(cap))),
                        _ => Some((res, amt.min(cap))),
                    };
                }
                if let Some((dm, amt)) = deep_yield {
                    bot.carrying_deep = match bot.carrying_deep {
                        Some((m, a)) if m == dm => Some((m, (a + amt).min(cap))),
                        _ => Some((dm, amt.min(cap))),
                    };
                }
                bot.mining_accum = 0.0;
                bot.target = None;
                bot.target_depth = None;
                bot.path_3d.clear();
                return true;
            }
            Err(_) => {
                bot.mining_accum = 0.0;
                bot.target = None;
                bot.target_depth = None;
                bot.path_3d.clear();
                return false;
            }
        }
    }
    false
}

/// Gentle patrol for non-harvesting bots (Researchers / Builders) so they
/// visibly walk between ResearchLabs and the plateau perimeter instead of
/// standing motionless inside ColonyCore.
#[allow(dead_code)]
pub fn patrol_tick(colony: &crate::sim::Colony, bot: &mut Bot, bot_idx: usize) {
    let knowledge = PlanningKnowledge::new(colony);
    patrol_tick_with_knowledge(colony, &knowledge, bot, bot_idx);
}

pub fn patrol_tick_with_knowledge(
    colony: &crate::sim::Colony,
    knowledge: &PlanningKnowledge,
    bot: &mut Bot,
    bot_idx: usize,
) {
    let local_labs: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| {
            b.kind == crate::sim::buildings::Building::ResearchLab
                && knowledge.is_known(b.tile)
                && knowledge.same_component(bot.tile, b.tile)
        })
        .map(|b| b.tile)
        .collect();
    let anchor = if !local_labs.is_empty() {
        local_labs[bot_idx % local_labs.len()]
    } else {
        colony
            .city_hubs()
            .into_iter()
            .find(|&h| knowledge.is_known(h) && knowledge.same_component(bot.tile, h))
            .unwrap_or(colony.core_tile)
    };
    let phase = ((colony.tick_count / 24) + bot_idx as u64) % 4;
    let (du, dv) = match phase {
        0 => (2, 1),
        1 => (-2, 1),
        2 => (-2, -2),
        _ => (2, -2),
    };
    let goal = crate::voxel::step_tile(anchor, du, dv);
    if !knowledge.same_component(bot.tile, goal) {
        return;
    }
    if !knowledge.is_known(bot.tile) || !in_reach(bot.tile, goal) {
        if bot.target != Some(goal) {
            bot.target = Some(goal);
            bot.path.clear();
        }
        let genome = bot.genome;
        walk_toward_with_knowledge(colony, knowledge, bot, goal, genome);
    }
}

/// Convenience wrapper (builds the stranded snapshot on demand — used by
/// unit tests).
#[allow(dead_code)]
pub fn harvest_tick(colony: &mut crate::sim::Colony, bot: &mut Bot, bot_idx: usize) -> bool {
    let stranded: Vec<TileCoord> = colony
        .bots
        .iter()
        .filter(|b| b.is_depleted())
        .map(|b| b.tile)
        .collect();
    harvest_tick_with_roads(colony, bot, bot_idx, &stranded)
}

#[cfg(test)]
mod tests {
    use crate::sim::buildings::Building;
    use crate::sim::economy::Resource;
    use crate::voxel::block::Block;
    use crate::voxel::step_tile;

    use super::*;

    /// Neutral 1.0x genome (no genetic distortion in behavioural tests).
    fn g1() -> BotGenome {
        BotGenome {
            speed: 1.0,
            mining_power: 1.0,
            strength: 1.0,
            longevity: 1.0,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        }
    }

    fn mk_bot(
        col: &crate::sim::Colony,
        tile: TileCoord,
        tier: u8,
        target: Option<TileCoord>,
    ) -> Bot {
        let mut b = Bot::spawn(
            col.next_bot_id,
            BotKind::Miner,
            tile,
            tier,
            1,
            g1(),
            col.sculpt_epoch,
        );
        b.target = target;
        b
    }

    /// Energy-modulated retirement + charger breeding headroom: well-fed
    /// bots outlive their genome max_age (1.25x), depleted ones die early
    /// (0.75x), and CHARGER_CAP now clears REPRO_ENERGY so charger-fed bots
    /// can breed (the old 138 < 140 knife-edge made births deposit-only).
    #[test]
    fn death_age_scales_with_energy_and_charger_can_breed() {
        let col = crate::sim::Colony::new(5);
        let genome = BotGenome {
            speed: 1.0,
            mining_power: 1.0,
            strength: 1.0,
            longevity: 1.0,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        let mut bot = Bot::spawn(
            col.next_bot_id,
            BotKind::Miner,
            col.core_tile,
            1,
            1,
            genome,
            col.sculpt_epoch,
        );
        // Balanced 1.0 genes: load = 1.0 => max_age = 560 exactly.
        assert_eq!(bot.max_age, 560);
        bot.energy = 0.0;
        assert_eq!(bot.death_age(), 420, "depleted: 0.75x");
        bot.energy = crate::sim::bot::START_ENERGY;
        assert_eq!(bot.death_age(), 595, "starter energy: 1.0625x");
        bot.energy = bot.max_energy;
        assert_eq!(bot.death_age(), 700, "well-fed: 1.25x");
        assert!(420 < bot.max_age && bot.max_age < 595 && 595 < 700);
        // Chargers now breed: cap clears the thriving threshold (and the
        // resume threshold), so a parked bot cycles breed -> recharge.
        const {
            assert!(crate::sim::bot::CHARGER_CAP >= crate::sim::bot::REPRO_ENERGY);
            assert!(crate::sim::bot::CHARGER_CAP > crate::sim::bot::CHARGED_RESUME);
        };
    }

    #[test]
    fn pick_target_respects_tiers_and_storage() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        let wood_near = step_tile(core, 1, 0);
        let stone_near = step_tile(core, -1, 0);
        let h = col.world.height(core);
        col.world.nodes.clear();
        for tile in [core, wood_near, stone_near, step_tile(core, 2, 0), step_tile(core, 3, 0)] {
            col.world.set_height(tile, h);
        }
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: wood_near,
            kind: Block::Wood,
        });
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: stone_near,
            kind: Block::Stone,
        });
        col.reveal_disc(core, 4, 255);

        // Boot places WoodStorage only: Wood nodes are the ONLY eligible
        // targets at any tier until more storage units exist.
        let picked = pick_target(&col, core, 0, 0).expect("a Wood node");
        assert_eq!(
            col.world.node_at(picked).map(|n| n.kind),
            Some(Block::Wood),
            "storage gate: Wood only at boot"
        );

        // Build StoneStorage => Stone nodes become eligible at tier >= 1.
        col.stockpile.add(Resource::Planks, 6);
        assert!(col.try_place(Building::StoneStorage, step_tile(core, 3, 0)).is_some());
        col.sync_reachable();
        let picked2 = pick_target(&col, core, 1, 0).expect("stone eligible");
        assert_eq!(col.world.node_at(picked2).map(|n| n.kind), Some(Block::Stone));
        // Tier 0 still cannot mine Stone: pick_target must return a Wood node.
        let picked3 = pick_target(&col, core, 0, 0).expect("wood eligible");
        assert_eq!(col.world.node_at(picked3).map(|n| n.kind), Some(Block::Wood));
    }

    #[test]
    fn target_selection_demand_priority_is_bounded() {
        for (kind, storage) in [
            (Block::Stone, Building::StoneStorage),
            (Block::Wood, Building::WoodStorage),
        ] {
            let mut col = crate::sim::Colony::new(3);
            let core = col.core_tile;
            let needed_tile = step_tile(core, 8, 0);
            let iron_tile = step_tile(core, 1, 0);
            let deck = col.world.height(core);
            col.world.heights.fill(deck);
            col.world.sync_solid_from_heights();
            col.world.overlay.clear();
            col.world.nodes.clear();
            col.world.nodes.push(crate::voxel::SurfaceNode {
                tile: needed_tile,
                kind,
            });
            col.world.nodes.push(crate::voxel::SurfaceNode {
                tile: iron_tile,
                kind: Block::IronOre,
            });
            col.buildings.retain(|b| b.kind == Building::ColonyCore);
            col.buildings.push(crate::sim::buildings::Placed {
                kind: storage,
                tile: core,
            });
            col.buildings.push(crate::sim::buildings::Placed {
                kind: Building::OreStorage,
                tile: core,
            });
            col.discovered.fill(255);
            col.tools.crafted = 3;
            col.stockpile.counts.clear();
            // Iron is nearby and already abundant; the other raw resource is
            // empty while its refined product is still needed.
            col.stockpile.add(Resource::IronOre, 4);
            col.stockpile.add(Resource::IronIngot, 20);
            col.sync_reachable();

            let picked = pick_target(&col, core, 3, 0).expect("eligible nodes");
            assert_eq!(
                col.world.node_at(picked).map(|n| n.kind),
                Some(kind),
                "needed {:?} must beat abundant nearby IronOre",
                kind
            );

            // The demand bonus is worth only about sixteen tiles: a remote
            // needed node must not pull miners across the planet.
            col.world.nodes[0].tile = step_tile(core, 24, 0);
            let picked = pick_target(&col, core, 3, 0).expect("eligible nodes");
            assert_eq!(
                col.world.node_at(picked).map(|n| n.kind),
                Some(Block::IronOre),
                "distant {:?} must remain bounded by distance",
                kind
            );
        }
    }

    #[test]
    fn smelter_fuel_demand_adjusts_wood_and_excess_ore() {
        let mut col = crate::sim::Colony::new(3);
        col.stockpile.counts.clear();
        col.stockpile.add(Resource::IronOre, 8);
        col.stockpile.add(Resource::Planks, 12);

        // With ore waiting for fuel, Wood is prioritized even when Planks are
        // adequate, while the piled-up ore is deprioritized.
        assert_eq!(
            harvest_demand_adjustment(&col, Resource::Wood, 0),
            -16
        );
        assert_eq!(
            harvest_demand_adjustment(&col, Resource::IronOre, 8),
            8
        );

        // Once enough ingots exist, the fuel-specific adjustments end.
        col.stockpile.add(Resource::IronIngot, 12);
        assert_eq!(harvest_demand_adjustment(&col, Resource::Wood, 0), 0);
        assert_eq!(harvest_demand_adjustment(&col, Resource::IronOre, 8), 0);

        // Refiners can drain raw stock to zero, so refined surplus alone must
        // still suppress harvesting.
        col.stockpile.add(Resource::Planks, 12);
        assert_eq!(harvest_demand_adjustment(&col, Resource::Wood, 0), 24);
        col.stockpile.add(Resource::IronIngot, 12);
        assert_eq!(harvest_demand_adjustment(&col, Resource::IronOre, 8), 24);
    }

    #[test]
    fn pre_smelter_stone_demand_prioritizes_smelter_bootstrap() {
        let mut col = crate::sim::Colony::new(3);
        col.discovered.fill(255);
        col.stockpile.counts.clear();
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Stonecutter,
            tile: col.core_tile,
        });

        assert_eq!(
            harvest_demand_adjustment(&col, Resource::Stone, 0),
            -60
        );

        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Smelter,
            tile: col.core_tile,
        });
        assert_eq!(
            harvest_demand_adjustment(&col, Resource::Stone, 0),
            -16
        );
    }

    #[test]
    fn space_stage_demand_prioritizes_blocking_wood_over_closer_stone() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        let wood_tile = step_tile(core, 27, 0);
        let stone_tile = step_tile(core, 24, 0);
        let deck = col.world.height(core);
        col.world.heights.fill(deck);
        col.world.sync_solid_from_heights();
        col.world.overlay.clear();
        col.world.nodes.clear();
        col.world.nodes.push(crate::voxel::SurfaceNode {
            tile: wood_tile,
            kind: Block::Wood,
        });
        col.world.nodes.push(crate::voxel::SurfaceNode {
            tile: stone_tile,
            kind: Block::Stone,
        });
        col.buildings.retain(|b| b.kind == Building::ColonyCore);
        col.buildings.extend([
            crate::sim::buildings::Placed {
                kind: Building::WoodStorage,
                tile: core,
            },
            crate::sim::buildings::Placed {
                kind: Building::StoneStorage,
                tile: core,
            },
            crate::sim::buildings::Placed {
                kind: Building::Launchpad,
                tile: core,
            },
        ]);
        col.tech
            .researched
            .push(crate::sim::tech::Tech::OrbitalRocketry);
        col.starship_stage = 1;
        col.discovered.fill(255);
        col.tools.crafted = 3;
        col.stockpile.counts.clear();
        col.stockpile.add(Resource::Planks, 3);
        col.stockpile.add(Resource::IronIngot, 16);
        col.stockpile.add(Resource::StoneBrick, 9);
        col.sync_reachable();

        assert_eq!(
            harvest_demand_adjustment(&col, Resource::Wood, 0),
            -80
        );
        assert_eq!(
            harvest_demand_adjustment(&col, Resource::Stone, 0),
            24
        );
        let picked = pick_target(&col, core, 3, 0).expect("eligible space-stage resources");
        assert_eq!(
            col.world.node_at(picked).map(|n| n.kind),
            Some(Block::Wood),
            "the Stage 2 Planks shortfall must outrank closer Stone"
        );
    }

    #[test]
    fn target_selection_requires_discovered_tiles() {
        let mut col = crate::sim::Colony::new(3);
        let bot_tile = col.core_tile;
        let near = step_tile(bot_tile, 1, 0);
        col.world.nodes.clear();
        col.discovered.fill(0);
        // Keep the bot and boot storage known; only the node starts hidden.
        col.reveal_disc(bot_tile, 0, 255);
        col.reveal_disc(step_tile(col.core_tile, 2, 0), 0, 255);
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: near,
            kind: Block::Wood,
        });

        assert_eq!(pick_target(&col, bot_tile, 0, 0), None);
        col.reveal_disc(near, 1, 255);
        assert_eq!(pick_target(&col, bot_tile, 0, 0), Some(near));
    }

    #[test]
    fn target_selection_requires_storage_in_bot_component() {
        let mut col = crate::sim::Colony::new(3);
        let bot_tile = col.core_tile;
        let node = step_tile(bot_tile, 2, 0);
        let remote_storage = step_tile(bot_tile, 20, 20);
        let h = col.world.height(bot_tile);

        // A known, flat corridor makes the node work-reachable from the bot.
        for d in 0..=2 {
            let tile = step_tile(bot_tile, d, 0);
            col.world.set_height(tile, h);
            col.discovered[tile.index()] = 255;
        }
        // The only known WoodStorage is isolated by unknown tiles.
        col.world.set_height(remote_storage, h);
        col.discovered[remote_storage.index()] = 255;
        col.buildings.retain(|b| b.kind != Building::WoodStorage);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::WoodStorage,
            tile: remote_storage,
        });
        col.world.nodes.clear();
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: node,
            kind: Block::Wood,
        });

        let knowledge = PlanningKnowledge::new(&col);
        assert!(col.has_storage_for(Resource::Wood));
        assert!(knowledge.can_work_from(bot_tile, node));
        assert!(!knowledge.same_component(bot_tile, remote_storage));
        assert_eq!(
            pick_target(&col, bot_tile, 0, 0),
            None,
            "a bot must not mine when no discovered storage is in its component"
        );
    }

    #[test]
    fn planning_route_cannot_use_undiscovered_terrain() {
        let mut col = crate::sim::Colony::new(3);
        let start = col.core_tile;
        let goal = step_tile(start, 4, 0);
        col.discovered.fill(0);
        col.reveal_disc(start, 0, 255);
        col.reveal_disc(goal, 0, 255);
        let h = col.world.height(start);
        for d in 0..=4 {
            col.world.set_height(step_tile(start, d, 0), h);
        }
        let mut bot = mk_bot(&col, start, 0, Some(goal));
        walk_toward(&col, &mut bot, goal, g1());
        assert!(
            bot.path.is_empty(),
            "hidden corridor must not produce a planning route: {:?}",
            bot.path
        );
    }

    #[test]
    fn cached_route_cannot_use_undiscovered_terrain() {
        let mut col = crate::sim::Colony::new(3);
        let start = col.core_tile;
        let hidden = step_tile(start, 1, 0);
        let goal = step_tile(start, 2, 0);
        col.discovered.fill(0);
        col.reveal_disc(start, 0, 255);
        col.reveal_disc(goal, 0, 255);
        let h = col.world.height(start);
        for tile in [start, hidden, goal] {
            col.world.set_height(tile, h);
        }
        let mut bot = mk_bot(&col, start, 0, Some(goal));
        bot.path = vec![hidden, goal];
        bot.move_accum = 1.0;

        walk_toward(&col, &mut bot, goal, g1());
        assert_eq!(bot.tile, start, "a cached path entered hidden terrain");
        assert!(
            bot.path.is_empty(),
            "a cached path survived discovery validation: {:?}",
            bot.path
        );
    }

    #[test]
    fn blueprint_planning_reachability_cannot_use_undiscovered_terrain() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        let goal = step_tile(core, 4, 0);
        col.discovered.fill(0);
        col.reveal_disc(core, 0, 255);
        col.reveal_disc(goal, 0, 255);
        let h = col.world.height(core);
        for d in 0..=4 {
            col.world.set_height(step_tile(core, d, 0), h);
        }
        col.blueprints.push(crate::sim::buildings::Blueprint {
            tile: goal,
            kind: crate::sim::buildings::BlueprintKind::Build {
                kind: Building::ChargingStation,
            },
            progress: 0.0,
        });
        col.sync_reachable();
        assert!(
            !blueprint_workable(&col, &col.blueprints[0]),
            "physical reachability through fog must not make a blueprint workable"
        );
    }

    #[test]
    fn mining_is_multitick_permanent_and_not_stockpiled() {
        let mut col = crate::sim::Colony::new(3);
        let bot_tile = col.bots[0].tile;
        let near = step_tile(bot_tile, 1, 0);
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: near,
            kind: Block::Wood,
        });
        let wood0 = col.stockpile.get(Resource::Wood);
        let mined0 = col.mined_total;
        let mut bot = mk_bot(&col, bot_tile, 0, Some(near));
        // Bare hands: Wood takes 2 ticks; progress accumulates, node stays.
        harvest_tick(&mut col, &mut bot, 0);
        assert!((bot.mining_accum - 1.0).abs() < 1e-6);
        assert!(col.world.node_at(near).is_some(), "node still standing");
        assert_eq!(col.stockpile.get(Resource::Wood), wood0);
        // Second tick: node removed PERMANENTLY, loot in hand (not banked).
        assert!(harvest_tick(&mut col, &mut bot, 0), "loot in hand");
        assert!(col.world.node_at(near).is_none(), "node consumed");
        assert_eq!(bot.carrying, Some((Resource::Wood, 1)));
        assert_eq!(col.stockpile.get(Resource::Wood), wood0, "not stockpiled yet");
        assert_eq!(col.mined_total, mined0, "mined_total waits for deposit");
        assert_eq!(col.last_harvest, Some(near));
    }

    #[test]
    fn carrying_deposits_at_matching_storage() {
        let mut col = crate::sim::Colony::new(3);
        let storage = col
            .buildings
            .iter()
            .find(|b| b.kind == Building::WoodStorage)
            .map(|b| b.tile)
            .expect("boot WoodStorage");
        let mined0 = col.mined_total;
        let wood0 = col.stockpile.get(Resource::Wood);
        col.tick_count = 12;
        col.last_mine_tick = 11;
        col.last_stone_mine_tick = 7;
        // Stand adjacent to the storage with 3 Wood in hand.
        let mut bot = mk_bot(&col, step_tile(storage, 1, 0), 0, None);
        bot.carrying = Some((Resource::Wood, 3));
        assert!(harvest_tick(&mut col, &mut bot, 0), "deposited");
        assert_eq!(bot.carrying, None);
        assert_eq!(col.stockpile.get(Resource::Wood), wood0 + 3);
        assert_eq!(col.mined_total, mined0 + 3);
        assert_eq!(col.last_mine_tick, 12);
        assert_eq!(col.last_stone_mine_tick, 7, "Wood must not refresh Stone");
        // M14: the deposit is also booked to the bot's own ledger.
        assert_eq!(bot.gathered_count, 3);
        assert_eq!(bot.gathered_value, 3 * resource_gather_value(Resource::Wood));
        // Wrong storage: Ore-carrying bot waits (no OreStorage at boot).
        let mut bot2 = mk_bot(&col, step_tile(storage, 1, 0), 0, None);
        bot2.carrying = Some((Resource::IronOre, 2));
        assert!(!harvest_tick(&mut col, &mut bot2, 0), "no OreStorage: wait");
        assert_eq!(bot2.carrying, Some((Resource::IronOre, 2)));
    }

    #[test]
    fn stone_deposit_refreshes_stone_mine_tick() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        col.buildings
            .retain(|b| b.kind != Building::WoodStorage);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::StoneStorage,
            tile: core,
        });
        col.discovered.fill(255);
        col.sync_reachable();
        let mut bot = mk_bot(&col, core, 0, None);
        bot.carrying = Some((Resource::Stone, 2));
        col.tick_count = 30;
        col.last_mine_tick = 29;
        col.last_stone_mine_tick = 10;

        assert!(harvest_tick(&mut col, &mut bot, 0), "Stone deposited");
        assert_eq!(col.last_mine_tick, 30);
        assert_eq!(col.last_stone_mine_tick, 30);
    }

    #[test]
    fn bot_deposits_to_adjacent_lower_storage() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        let stand = step_tile(core, 1, 0);
        let storage = step_tile(core, 2, 0);
        let h = col.world.height(core);
        for tile in [core, stand] {
            col.world.set_height(tile, h);
        }
        col.world.set_height(storage, h - 1);
        col.world.sync_solid_from_heights();
        col.buildings.retain(|b| b.kind != Building::WoodStorage);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::WoodStorage,
            tile: storage,
        });
        col.discovered.fill(255);
        col.sync_reachable();

        let knowledge = PlanningKnowledge::new(&col);
        assert!(!knowledge.same_component(core, storage));
        assert!(knowledge.can_work_from(core, storage));

        let mut bot = mk_bot(&col, core, 0, None);
        bot.carrying = Some((Resource::Wood, 1));
        let wood0 = col.stockpile.get(Resource::Wood);
        let mined0 = col.mined_total;
        let mut deposited = false;
        for _ in 0..32 {
            if harvest_tick(&mut col, &mut bot, 0) && bot.carrying.is_none() {
                deposited = true;
                break;
            }
        }
        assert!(deposited, "bot did not reach the adjacent lower storage");
        assert!(in_reach(bot.tile, storage));
        assert_eq!(col.stockpile.get(Resource::Wood), wood0 + 1);
        assert_eq!(col.mined_total, mined0 + 1);
    }

    #[test]
    fn storage_work_reachability_allows_adjacent_lower_tile() {
        let mut col = crate::sim::Colony::new(3);
        let core = col.core_tile;
        let stand = step_tile(core, 1, 0);
        let storage = step_tile(core, 2, 0);
        let node_tile = step_tile(stand, 0, 1);
        let h = col.world.height(core);
        for tile in [core, stand, node_tile] {
            col.world.set_height(tile, h);
        }
        col.world.set_height(storage, h - 1);
        col.buildings.retain(|b| b.kind != Building::WoodStorage);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::WoodStorage,
            tile: storage,
        });
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: node_tile,
            kind: Block::Wood,
        });
        col.reveal_disc(core, 10, 255);
        col.sync_reachable();
        let knowledge = PlanningKnowledge::new(&col);
        assert!(!knowledge.same_component(stand, storage));
        assert!(knowledge.can_work_from(stand, storage));
        assert!(knowledge.can_work_from(stand, node_tile));
        let node = col.world.node_at(node_tile).expect("test wood node");
        assert!(
            harvest_node_ready(&col, &knowledge, stand, 0, node),
            "a bot may mine and deposit at work-reachable adjacent storage"
        );
    }

    #[test]
    fn road_speed_bonus_2_5x() {
        let mut col = crate::sim::Colony::new(3);
        let start = col.bots[0].tile;
        col.reveal_disc(start, 12, 255);
        // Far minable target (dx >= 2 > reach 1) => walk branch.
        let mut target = None;
        'find: for du in 2..10i32 {
            for dv in -3..=3i32 {
                let t = step_tile(start, du, dv);
                if let Some(n) = col.world.node_at(t)
                    && ToolInventory::can_mine(0, n.kind)
                {
                    target = Some(t);
                    break 'find;
                }
            }
        }
        // Guarantee a Wood node 5 tiles east regardless of scatter.
        let target = target.unwrap_or_else(|| step_tile(start, 5, 0));
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: target,
            kind: Block::Wood,
        });
        let mk_path = || (1..=10i32).map(|k| step_tile(start, k, 0)).collect();
        // Off-road (grass plateau, 0.18 tiles/tick): NO step on tick 1; one
        // step after 6 ticks (accum 1.08).
        let mut bot = mk_bot(&col, start, 0, Some(target));
        bot.path = mk_path();
        harvest_tick(&mut col, &mut bot, 0);
        assert_eq!(bot.tile, start, "off-road 0 steps on tick 1");
        assert!((bot.move_accum - 0.18).abs() < 1e-6);
        for _ in 0..5 {
            harvest_tick(&mut col, &mut bot, 0);
        }
        assert_eq!(bot.tile, step_tile(start, 1, 0), "off-road 1 step after 6 ticks");
        // On-road (Road on the bot's tile): 3.00 accum => 3 steps.
        col.stockpile.add(Resource::StoneBrick, 1);
        assert!(col
            .try_place(Building::Road, start)
            .is_some());
        let mut bot2 = mk_bot(&col, start, 0, Some(target));
        bot2.path = mk_path();
        harvest_tick(&mut col, &mut bot2, 0);
        assert_eq!(bot2.tile, step_tile(start, 3, 0), "road 3 steps");
        assert!((bot2.move_accum - 0.0).abs() < 1e-6);
    }

    /// Drastic per-material off-road penalties — sand 0.18, rock 0.12,
    /// snow 0.08, grass 0.30 vs Road 3.00 tiles/tick.
    #[test]
    fn material_speed_penalties_apply() {
        let mut col = crate::sim::Colony::new(3);
        let start = col.bots[0].tile;
        col.reveal_disc(start, 12, 255);
        let target = step_tile(start, 5, 0);
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: target,
            kind: Block::Wood,
        });
        let mk_path = || (1..=10i32).map(|k| step_tile(start, k, 0)).collect();
        for (block, expect) in [
            (Block::Grass, 0.18f32),
            (Block::Sand, 0.10),
            (Block::Stone, 0.06),
            (Block::Snow, 0.04),
        ] {
            col.world.overlay.insert(start, block);
            let mut bot = mk_bot(&col, start, 0, Some(target));
            bot.path = mk_path();
            harvest_tick(&mut col, &mut bot, 0);
            assert_eq!(bot.tile, start, "{block:?}: no step at {expect}");
            assert!(
                (bot.move_accum - expect).abs() < 1e-6,
                "{block:?}: accum {} != {expect}",
                bot.move_accum
            );
        }
    }

    // ------------------------------------------------ M14 genome + carry

    /// M14: the SPEED GENE multiplies movement on BOTH terrain and roads.
    #[test]
    fn speed_gene_scales_movement() {
        let mut col = crate::sim::Colony::new(3);
        let start = col.bots[0].tile;
        col.reveal_disc(start, 12, 255);
        let target = step_tile(start, 5, 0);
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: target,
            kind: Block::Wood,
        });
        let mk_path = || (1..=10i32).map(|k| step_tile(start, k, 0)).collect();
        // A 1.5x Runner on grass moves 0.27/tick => a whole step in 4 ticks.
        let mut fast = mk_bot(&col, start, 0, Some(target));
        fast.genome.speed = 1.5;
        fast.path = mk_path();
        harvest_tick(&mut col, &mut fast, 0);
        assert!((fast.move_accum - 0.27).abs() < 1e-6, "{}", fast.move_accum);
        for _ in 0..3 {
            harvest_tick(&mut col, &mut fast, 0);
        }
        assert_eq!(fast.tile, step_tile(start, 1, 0), "Runner moved in 4 ticks");
        // A 0.7x slogger (0.126/tick) needs 8 ticks for the same single step.
        let mut slow = mk_bot(&col, start, 0, Some(target));
        slow.genome.speed = 0.7;
        slow.path = mk_path();
        for _ in 0..7 {
            harvest_tick(&mut col, &mut slow, 0);
        }
        assert_eq!(slow.tile, start, "slogger still parked");
        harvest_tick(&mut col, &mut slow, 0);
        assert_eq!(slow.tile, step_tile(start, 1, 0), "slogger moved on tick 5");
    }

    /// M14: a high-strength Hauler+ stacks MULTIPLE Wood nodes into one trip
    /// and banks them all at the WoodStorage in a single deposit.
    #[test]
    fn multi_carry_cap_harvests_and_deposits_multiple() {
        let mut col = crate::sim::Colony::new(3);
        let storage = col
            .buildings
            .iter()
            .find(|b| b.kind == Building::WoodStorage)
            .map(|b| b.tile)
            .expect("boot WoodStorage");
        let stand = step_tile(storage, 1, 0);
        // Three Wood nodes huddled next to the hauler (all within reach 6).
        let spots: Vec<TileCoord> = [1i32, -1, 2]
            .iter()
            .map(|&d| step_tile(stand, d, 0))
            .collect();
        for s in &spots {
            col.world.add_node(crate::voxel::SurfaceNode {
                tile: *s,
                kind: Block::Wood,
            });
        }
        let wood0 = col.stockpile.get(Resource::Wood);
        let mined0 = col.mined_total;
        let mut bot = Bot::spawn(
            col.next_bot_id,
            BotKind::Hauler,
            stand,
            3, // IronPick: every node breaks fast
            1,
            BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.5, // carry_cap = 3
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            },
            col.sculpt_epoch,
        );
        assert_eq!(bot.genome.carry_cap(), 3);
        // Pack up to the cap WITHOUT ever depositing early.
        let mut ticks = 0;
        while bot.carrying.map(|(_, a)| a).unwrap_or(0) < 3 && ticks < 200 {
            harvest_tick(&mut col, &mut bot, 0);
            ticks += 1;
        }
        assert_eq!(bot.carrying.map(|(_, a)| a), Some(3), "never stacked 3");
        assert_eq!(bot.gathered_count, 0, "deposited before the pack was full");
        assert_eq!(col.stockpile.get(Resource::Wood), wood0);
        // Walk home: ONE deposit books every unit at once.
        let mut guard = 0;
        while bot.carrying.is_some() && guard < 400 {
            harvest_tick(&mut col, &mut bot, 0);
            guard += 1;
        }
        assert_eq!(bot.carrying, None, "never walked home");
        assert_eq!(bot.gathered_count, 3, "ledger");
        assert_eq!(
            bot.gathered_value,
            3 * resource_gather_value(Resource::Wood)
        );
        assert_eq!(col.stockpile.get(Resource::Wood) - wood0, 3, "stockpile");
        assert_eq!(col.mined_total - mined0, 3, "mined_total");
    }

    /// M14: a bot with pack room keeps stocking up, but an AGING bot stops
    /// and hurries home to bank its loot before it dies.
    #[test]
    fn aging_bot_hurries_home_to_deposit() {
        let mk = |strength: f32| {
            let mut col = crate::sim::Colony::new(3);
            let storage = col
                .buildings
                .iter()
                .find(|b| b.kind == Building::WoodStorage)
                .map(|b| b.tile)
                .expect("boot WoodStorage");
            let stand = step_tile(storage, 1, 0);
            // A fresh Wood node right next to the bot (top-up candidate).
            col.world.add_node(crate::voxel::SurfaceNode {
                tile: step_tile(stand, 1, 0),
                kind: Block::Wood,
            });
            let mut bot = Bot::spawn(
                col.next_bot_id,
                BotKind::Hauler,
                stand,
                3,
                1,
                BotGenome {
                    speed: 1.0,
                    mining_power: 1.0,
                    strength,
                    longevity: 1.0,
                    road_affinity: 0.5,
                    roam_range: 1.0,
                    ore_bias: 0.5,
                    strain_hue: 0.0,
                },
                col.sculpt_epoch,
            );
            bot.carrying = Some((Resource::Wood, 2)); // cap 3 => room for more
            (col, bot)
        };
        // Young + room => keep mining, do NOT deposit.
        let (mut col, mut bot) = mk(1.5);
        assert!(!bot.aging());
        // Bare hands need 2 ticks to break a Wood node.
        harvest_tick(&mut col, &mut bot, 0);
        harvest_tick(&mut col, &mut bot, 0);
        assert_eq!(bot.carrying.map(|(_, a)| a), Some(3), "young bot stocked up");
        assert_eq!(bot.gathered_count, 0, "young bot deposited early");
        // Aging + room => bank the loot instead of topping up.
        let (mut col, mut bot) = mk(1.5);
        bot.age = bot.max_age - 20; // age + 45 >= max_age
        assert!(bot.aging());
        let wood0 = col.stockpile.get(Resource::Wood);
        assert!(harvest_tick(&mut col, &mut bot, 0), "elder deposited");
        assert_eq!(bot.carrying, None);
        assert_eq!(bot.gathered_count, 2);
        assert_eq!(col.stockpile.get(Resource::Wood), wood0 + 2);
    }

    /// M14: crossover + mutation stay inside the trait bounds, advance the
    /// generation, and the metabolic trade-off really shortens fast lives.
    #[test]
    fn genome_crossover_mutation_and_metabolic_tradeoff() {
        let a = BotGenome {
            speed: 1.60,
            mining_power: 1.55,
            strength: 1.50,
            longevity: 1.00,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        let b = BotGenome {
            speed: 0.70,
            mining_power: 0.75,
            strength: 0.80,
            longevity: 1.45,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        // Bounds hold for many random breed seeds (and are deterministic).
        for seed in 0..64u64 {
            let child = BotGenome::breed(a, b, seed);
            assert!((GENE_LO..=GENE_HI).contains(&child.speed), "{child:?}");
            assert!((GENE_LO..=GENE_HI).contains(&child.mining_power));
            assert!((GENE_LO..=GENE_HI).contains(&child.strength));
            assert!((LONGEVITY_LO..=LONGEVITY_HI).contains(&child.longevity));
            assert_eq!(child, BotGenome::breed(a, b, seed), "breed not deterministic");
        }
        // Children are genuinely intermediate/mutated, not clones.
        let distinct = (0..16u64)
            .filter(|&s| BotGenome::breed(a, b, s) != a && BotGenome::breed(a, b, s) != b)
            .count();
        assert!(distinct >= 8, "crossover collapsed: {distinct}");
        // Metabolic trade-off: a maxed-out worker outlives itself unless it
        // ALSO evolves longevity.
        let sprinter = BotGenome {
            speed: 1.65,
            mining_power: 1.65,
            strength: 1.65,
            longevity: 1.0,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        let tortoise = BotGenome {
            speed: 0.65,
            mining_power: 0.65,
            strength: 0.65,
            longevity: 1.0,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        assert!(sprinter.max_age() < tortoise.max_age(), "no metabolic cost");
        assert!(sprinter.max_age() >= 260 && sprinter.max_age() <= 960);
        let elder = BotGenome {
            longevity: 1.5,
            road_affinity: 0.5,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
            ..sprinter
        };
        assert!(elder.max_age() > sprinter.max_age(), "longevity did not pay off");
        assert!((260..=960).contains(&elder.max_age()));
        // Starter diversity: bounded, varied around 1.0, deterministic.
        let s0 = BotGenome::random_starter(11, 0);
        let s1 = BotGenome::random_starter(11, 1);
        assert_eq!(s0, BotGenome::random_starter(11, 0));
        assert_ne!(s0, s1, "starters are genetically identical");
        for g in [s0, s1] {
            assert!((0.82..=1.18).contains(&g.speed), "{g:?}");
            assert!((LONGEVITY_LO..=LONGEVITY_HI).contains(&g.longevity));
        }
        // Archetype tags.
        assert_eq!(
            BotGenome {
                speed: 1.6,
                mining_power: 0.7,
                strength: 0.7,
                longevity: 0.7,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            }
            .archetype(),
            "Runner"
        );
        assert_eq!(g1().archetype(), "Balanced");
    }

    /// M14: fitness rewards throughput AND rate; efficiency floors age at 25.
    #[test]
    fn fitness_rewards_throughput_and_rate() {
        let col = crate::sim::Colony::new(3);
        let mut idle = Bot::spawn(col.next_bot_id, BotKind::Miner, col.core_tile, 0, 1, g1(), 0);
        assert_eq!(idle.fitness(), 0.0);
        let mut worker = Bot::spawn(col.next_bot_id, BotKind::Miner, col.core_tile, 0, 1, g1(), 0);
        worker.age = 200;
        worker.gathered_count = 40;
        worker.gathered_value = 80;
        assert!((worker.efficiency() - 40.0).abs() < 1e-3, "{}", worker.efficiency());
        assert!(worker.fitness() > idle.fitness());
        // Same throughput, faster => strictly better fitness.
        let mut fast = worker.clone();
        fast.age = 50;
        assert!(fast.fitness() > worker.fitness());
        // Age floor: a brand-new bot with one deposit is not over-rewarded.
        idle.gathered_value = 8;
        assert!((idle.efficiency() - 32.0).abs() < 1e-3, "{}", idle.efficiency());
    }

    /// M14 CRITICAL: a carrying bot 25+ tiles from storage around a water bay
    /// must path ALL THE WAY around it and deposit — the old
    /// `face_dist * 4` heuristic froze it forever.
    #[test]
    fn long_bay_detour_never_freezes_carrying_bot() {
        let mut col = crate::sim::Colony::new(5);
        // Carve a C-shaped bay: a dry land ring around a big water lagoon on
        // +Y, with the ONLY route being the long way around.
        let c = TileCoord::new(crate::voxel::Face::PosY, 32, 32);
        for du in -18i32..=18 {
            for dv in -18..=18 {
                let t = step_tile(c, du, dv);
                if t.face != crate::voxel::Face::PosY {
                    continue;
                }
                let inside = (du.abs() <= 9) && (dv.abs() <= 11) && dv >= -11;
                col.world.set_height(t, if inside { 2 } else { 8 });
            }
        }
        // Storage on the NORTH rim, the carrying bot on the SOUTH rim.
        let storage = step_tile(c, 0, -14);
        col.buildings.retain(|b| b.kind != Building::WoodStorage);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::WoodStorage,
            tile: storage,
        });
        let bot_tile = step_tile(c, 0, 14);
        // The straight line between them is ~28 tiles of open WATER.
        assert!(col.world.is_water(step_tile(c, 0, 0)));
        let mut bot = Bot::spawn(
            col.next_bot_id,
            BotKind::Hauler,
            bot_tile,
            0,
            1,
            g1(),
            col.sculpt_epoch,
        );
        bot.carrying = Some((Resource::Wood, 1));
        let wood0 = col.stockpile.get(Resource::Wood);
        // Walk it home: the detour is ~40+ tiles at 0.40 tiles/tick.
        let mut ticks = 0;
        while bot.carrying.is_some() && ticks < 4_000 {
            harvest_tick(&mut col, &mut bot, 0);
            ticks += 1;
        }
        assert_eq!(bot.carrying, None, "frozen around the bay ({ticks} ticks)");
        assert_eq!(col.stockpile.get(Resource::Wood), wood0 + 1);
        assert_eq!(bot.gathered_count, 1);
        assert!(ticks > 40, "detour was too easy: {ticks} ticks");
        // It really walked a long way around (never teleported).
        assert!(bot.tile.face_dist(storage) <= 1);
    }

    /// M15: behavior genes stay in bounds through breed(), the species
    /// tags fire per rule, strain_rgb is valid + cyclic — and
    /// find_path_with_affinity makes a HIGH road_affinity bot hug the paved
    /// detour while a LOW road_affinity bot cuts the shorter direct route.
    #[test]
    fn behavior_genes_breed_and_affect_pathing() {
        use crate::sim::pathfinding::{Pathfinder, find_path, find_path_with_affinity};
        use crate::voxel::{Face, World};

        // ---- inheritance stays in bounds through breed() ----
        let a = BotGenome::random_starter(7, 0);
        let b = BotGenome::random_starter(7, 1);
        for seed in 0..8u64 {
            let child = BotGenome::breed(a, b, 1234 ^ seed);
            assert!((0.0..=1.0).contains(&child.road_affinity), "{child:?}");
            assert!((0.50..=2.00).contains(&child.roam_range), "{child:?}");
            assert!((0.0..=1.0).contains(&child.ore_bias), "{child:?}");
            assert!((0.0..1.0).contains(&child.strain_hue), "{child:?}");
        }
        // Strain hue is inherited from ONE parent's lineage (drift <= 0.035,
        // cyclic) — strains stay recognizable across generations.
        let child = BotGenome::breed(a, b, 99);
        let cyc = |x: f32, y: f32| {
            let d = (x - y).rem_euclid(1.0);
            d.min(1.0 - d)
        };
        assert!(
            cyc(child.strain_hue, a.strain_hue).min(cyc(child.strain_hue, b.strain_hue)) <= 0.036,
            "strain hue drifted off its lineage: {child:?}"
        );

        // ---- species tag rules ----
        let mk = |road: f32,
                  roam: f32,
                  ore: f32,
                  speed: f32,
                  mine: f32,
                  strg: f32,
                  long: f32| {
            let mut g = neutral_genome();
            g.road_affinity = road;
            g.roam_range = roam;
            g.ore_bias = ore;
            g.speed = speed;
            g.mining_power = mine;
            g.strength = strg;
            g.longevity = long;
            g.sanitize();
            g
        };
        assert_eq!(
            mk(0.80, 1.0, 0.50, 1.20, 1.0, 1.0, 1.0).species_name(),
            "Highway Runner"
        );
        assert_eq!(
            mk(0.50, 1.0, 0.80, 1.0, 1.10, 1.0, 1.0).species_name(),
            "Deep Prospector"
        );
        assert_eq!(
            mk(0.50, 1.50, 0.50, 1.0, 1.0, 1.0, 1.0).species_name(),
            "Frontier Scout"
        );
        assert_eq!(
            mk(0.50, 1.0, 0.50, 1.0, 1.0, 1.45, 1.0).species_name(),
            "Heavy Hauler"
        );
        assert_eq!(
            mk(0.50, 1.0, 0.20, 1.0, 1.10, 1.0, 1.0).species_name(),
            "Timber Cutter"
        );
        assert_eq!(
            mk(0.50, 1.0, 0.50, 1.0, 1.0, 1.0, 1.30).species_name(),
            "Iron Elder"
        );
        assert_eq!(
            mk(0.50, 1.0, 0.50, 1.0, 1.0, 1.0, 1.0).species_name(),
            "Balanced"
        );

        // ---- strain_rgb: valid [0..1] for every hue sector ----
        for i in 0..=12u32 {
            let rgb = BotGenome::strain_rgb(i as f32 / 6.0);
            for &ch in &rgb {
                assert!((0.0..=1.0).contains(&ch), "{rgb:?}");
            }
        }

        // ---- pathfinding: high road_affinity hugs a 2-row paved detour ----
        let mut w = World::new(91);
        // Land corridor u 9..15 x v 9..14 (h = 8 >= SEA_LEVEL).
        for u in 9..15 {
            for v in 9..14 {
                w.set_height(TileCoord::new(Face::PosY, u, v), 8);
            }
        }
        // Paved strip along v = 12 plus connector ramps at u=10 and u=12
        // (6 paved steps = cost 60; direct grass = 2 steps: 168 at aff 1.0,
        // 78 at aff 0.0 -> wait: with 1 grass step + 1 goal step, make the
        // paved loop 2 rows out without ramps so low-aff cuts straight across!).
        let mut roads = std::collections::HashSet::new();
        for u in 10..=12 {
            roads.insert(TileCoord::new(Face::PosY, u, 12));
        }
        roads.insert(TileCoord::new(Face::PosY, 10, 11));
        roads.insert(TileCoord::new(Face::PosY, 12, 11));
        // Add an extra road loop along v = 13 (longer 8-step road detour = 80;
        // direct 2 grass steps = 78 at aff 0.0 vs 168 at aff 1.0!).
        roads.clear();
        for v in 11..=13 {
            roads.insert(TileCoord::new(Face::PosY, 10, v));
            roads.insert(TileCoord::new(Face::PosY, 12, v));
        }
        roads.insert(TileCoord::new(Face::PosY, 11, 13));
        let start = TileCoord::new(Face::PosY, 10, 10);
        let goal = TileCoord::new(Face::PosY, 12, 10);
        let direct = TileCoord::new(Face::PosY, 11, 10);
        let paved = TileCoord::new(Face::PosY, 11, 13);

        let hugger = find_path_with_affinity(&w, start, goal, &roads, 1.0).expect("paved route");
        assert!(
            hugger.contains(&paved),
            "high road_affinity must hug the road: {hugger:?}"
        );
        assert!(!hugger.contains(&direct), "{hugger:?}");

        let cutter = find_path_with_affinity(&w, start, goal, &roads, 0.0).expect("direct route");
        assert!(
            cutter.contains(&direct),
            "low road_affinity must cut cross-country: {cutter:?}"
        );
        assert!(!cutter.contains(&paved), "{cutter:?}");

        // find_path delegates at the neutral 0.5 affinity — route exists.
        let pf = Pathfinder {
            world: &w,
            roads: &roads,
            max_nodes: 8_000,
        };
        assert!(find_path(&pf, start, goal).is_some());
    }

    #[test]
    fn frontier_scout_pushes_into_fog_edge_when_workforce_ready() {
        let mut col = crate::sim::Colony::new(5);
        let core = col.core_tile;
        let h = col.world.height(core);

        // Make a flat, paved local corridor so the selected scout can reach
        // the fog edge before the first fog pulse. Keep the rest of the world
        // as mist: values below the known threshold are still undiscovered.
        for du in -8..=8 {
            for dv in -8..=8 {
                let tile = step_tile(core, du, dv);
                col.world.set_height(tile, h);
                col.road_decks.insert(tile, h);
            }
        }
        col.world.sync_solid_from_heights();
        col.world.overlay.clear();
        col.world.nodes.clear();
        col.blueprints.clear();
        col.discovered.fill(100);
        col.reveal_disc(core, 2, 255);

        // Ten eligible harvesters unlock the scout slots. The first tick has
        // no fog pulse, so it isolates target selection and movement.
        col.bots = (0..10)
            .map(|i| {
                let mut bot = mk_bot(&col, core, 0, None);
                bot.id = i;
                bot.genome.roam_range = 0.5;
                bot
            })
            .collect();
        col.next_bot_id = 10;
        col.sync_reachable();
        let known_count = |colony: &crate::sim::Colony| {
            colony
                .discovered
                .iter()
                .filter(|&&value| value >= crate::sim::DISCOVERED_KNOWN_THRESHOLD)
                .count()
        };
        let before = known_count(&col);

        col.tick();
        let (scout_idx, scout_tile) = col
            .bots
            .iter()
            .enumerate()
            .find(|(_, bot)| {
                bot.tile != core
                    && bot.target.is_some_and(|target| is_fog_frontier(&col, target))
            })
            .map(|(idx, bot)| (idx, bot.tile))
            .expect("a workforce-ready scout must leave the core for a fog frontier");
        let target = col.bots[scout_idx]
            .target
            .expect("scout retains its frontier assignment");
        assert!(is_fog_frontier(&col, target));

        // The next tick runs fog discovery. The scout is now at the frontier,
        // and the discovered (known) tile count grows as the fog is revealed.
        col.tick();
        assert!(known_count(&col) > before, "fog did not expand discovery");
        assert!(
            col.discovered[scout_tile.index()] >= crate::sim::DISCOVERED_KNOWN_THRESHOLD,
            "the scout's frontier tile must remain discovered"
        );
    }

    /// A single civil blueprint must not pull the whole workforce away from
    /// harvesting while resources are available.
    #[test]
    fn civil_blueprint_does_not_hijack_entire_workforce() {
        use crate::sim::buildings::{Blueprint, BlueprintKind};

        let mut col = crate::sim::Colony::new(5);
        let core = col.core_tile;
        let bp_tile = step_tile(core, 1, 0);
        let wood_tile = step_tile(core, 0, 1);
        let storage_tile = step_tile(core, 2, 0);
        let h = col.world.height(core);
        for tile in [core, bp_tile, wood_tile, storage_tile] {
            col.world.set_height(tile, h);
        }
        col.world.sync_solid_from_heights();
        col.world.overlay.clear();
        col.world.nodes.clear();
        col.world.add_node(crate::voxel::SurfaceNode {
            tile: wood_tile,
            kind: Block::Wood,
        });
        col.discovered.fill(255);
        col.blueprints.push(Blueprint {
            tile: bp_tile,
            kind: BlueprintKind::Cut { target_h: h - 1 },
            progress: 0.0,
        });

        let bots = (0..10)
            .map(|i| {
                let mut bot = mk_bot(&col, core, 0, None);
                bot.id = i;
                // Two engineers cannot finish the two-tick Cut in this pass,
                // keeping the assignment observable after the full tick.
                bot.genome.mining_power = 0.65;
                bot
            })
            .collect();
        col.bots = bots;
        col.next_bot_id = 10;
        col.sync_reachable();
        col.tick();

        let engineers = col
            .bots
            .iter()
            .filter(|bot| bot.target == Some(bp_tile))
            .count();
        let woodcutters = col
            .bots
            .iter()
            .filter(|bot| bot.target == Some(wood_tile))
            .count();
        assert_eq!(engineers, 2, "one civil blueprint gets at most two engineers");
        assert_eq!(woodcutters, 8, "the rest of the workforce keeps harvesting");
        assert_eq!(col.blueprints.len(), 1, "the test Cut is still queued");
    }

    /// M17 2A: awake harvesters physically execute queued blueprints —
    /// Cut digs to target_h yielding Dirt, Fill spends Dirt raising the
    /// tile, Road spends a StoneBrick building a level viaduct deck, and a
    /// WoodPick Tunnel bores through the mountain yielding Stone.
    #[test]
    fn bots_physically_execute_cut_fill_road_ramp_tunnel_blueprints() {
        use crate::sim::buildings::BlueprintKind;
        use crate::sim::tools::TIER1;
        use crate::sim::{Colony, pathfinding::can_step};
        use crate::voxel::r#gen::{LANDING, LANDING_H};
        use crate::voxel::step_tile;

        let mut col = Colony::new(5);
        let mut bot = mk_bot(&col, step_tile(LANDING, 8, 0), 0, None);
        // Run harvest ticks until `cond` holds (budget generous).
        let run = |col: &mut Colony,
                   bot: &mut Bot,
                   ticks: u32,
                   cond: &dyn Fn(&Colony) -> bool| {
            for _ in 0..ticks {
                if cond(col) {
                    break;
                }
                harvest_tick(col, bot, 0);
            }
        };

        // ---- Cut: h=8 grass bump -> bot digs it to h=7, yields +1 Dirt ----
        let cut_tile = step_tile(LANDING, 6, 0);
        col.world.set_height(cut_tile, 8);
        assert!(col.queue_blueprint(cut_tile, BlueprintKind::Cut { target_h: 7 }));
        let dirt0 = col.stockpile.get(Resource::Dirt);
        bot.tile = step_tile(LANDING, 7, 0); // adjacent => in_reach
        run(
            &mut col,
            &mut bot,
            8,
            &|c| c.world.height(cut_tile) <= 7 && c.blueprints.is_empty(),
        );
        assert_eq!(col.world.height(cut_tile), 7);
        assert_eq!(col.stockpile.get(Resource::Dirt), dirt0 + 1);
        assert!(col.blueprints.is_empty());

        // ---- Fill: h=6 dip -> spends 1 Dirt, raises it to h=7 ----
        let fill_tile = step_tile(LANDING, 6, 1);
        col.world.set_height(fill_tile, 6);
        col.stockpile.add(Resource::Dirt, 1);
        assert!(col.queue_blueprint(fill_tile, BlueprintKind::Fill { target_h: 7 }));
        let dirt1 = col.stockpile.get(Resource::Dirt);
        bot.tile = step_tile(LANDING, 7, 1);
        run(
            &mut col,
            &mut bot,
            8,
            &|c| c.world.height(fill_tile) >= 7 && c.blueprints.is_empty(),
        );
        assert_eq!(col.world.height(fill_tile), 7);
        assert_eq!(col.stockpile.get(Resource::Dirt), dirt1 - 1);

        // ---- Road { deck_h: 7 } over a h=4 valley -> spends 1 StoneBrick,
        //      builds the level viaduct deck ----
        let road_tile = step_tile(LANDING, 6, 2);
        col.world.set_height(road_tile, 4);
        col.stockpile.add(Resource::StoneBrick, 1);
        assert!(col.queue_blueprint(
            road_tile,
            BlueprintKind::Road { deck_h: 7 }
        ));
        let bricks0 = col.stockpile.get(Resource::StoneBrick);
        bot.tile = step_tile(LANDING, 7, 2);
        run(
            &mut col,
            &mut bot,
            8,
            &|c| c.road_decks.contains_key(&road_tile) && c.blueprints.is_empty(),
        );
        assert_eq!(col.road_decks.get(&road_tile), Some(&7));
        assert_eq!(col.stockpile.get(Resource::StoneBrick), bricks0 - 1);
        assert!(col
            .buildings
            .iter()
            .any(|b| b.kind == Building::Road && b.tile == road_tile));

        // ---- Tunnel { floor_h: 7 } through a h=11 mountain (WoodPick) ->
        //      excavates, adds +1 Stone, mountain becomes passable ----
        col.tools.crafted = TIER1; // WoodPick
        let tun_tile = step_tile(LANDING, 6, 3);
        col.world.set_height(tun_tile, 11);
        assert!(col.queue_blueprint(
            tun_tile,
            BlueprintKind::Tunnel { floor_h: 7 }
        ));
        let stone0 = col.stockpile.get(Resource::Stone);
        bot.tile = step_tile(LANDING, 7, 3);
        run(
            &mut col,
            &mut bot,
            12,
            &|c| c.tunnels.contains_key(&tun_tile) && c.blueprints.is_empty(),
        );
        assert_eq!(col.tunnels.get(&tun_tile), Some(&7));
        assert_eq!(col.stockpile.get(Resource::Stone), stone0 + 1);
        let ramps = col.ramp_tiles();
        let nav = col.nav_layers_with(&ramps);
        // The bored floor steps on at exactly the flat meadow elevation
        // (a recorded Road deck at deck_h = 7 counts too).
        let stand = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .map(|&(du, dv)| step_tile(tun_tile, du, dv))
            .find(|t| col.walk_elevation(*t) == Some(LANDING_H))
            .expect("flat neighbour of the tunnel");
        assert!(can_step(&col.world, stand, tun_tile, &nav));
    }

    /// M20: buildings are physically constructed — queue a Sawmill site
    /// (upfront cost deducted), cancel-refund it via Demolish, re-queue and
    /// tick until a bot physically finishes it into colony.buildings.
    #[test]
    fn bots_physically_construct_building_sites_and_demolish_refunds() {
        use crate::sim::buildings::BlueprintKind;
        use crate::sim::terraform::{Demolished, demolish};
        use crate::sim::Colony;
        use crate::voxel::r#gen::LANDING;
        use crate::voxel::step_tile;

        let mut col = Colony::new(5);
        let site = step_tile(LANDING, 6, 0);
        // ---- Upfront deduction: queueing the site spends 4 Wood ----
        col.stockpile.add(Resource::Wood, 8);
        let wood0 = col.stockpile.get(Resource::Wood);
        assert_eq!(col.queue_building_site(Building::Sawmill, site), Some(site));
        assert_eq!(col.stockpile.get(Resource::Wood), wood0 - 4);
        let bp = col
            .blueprints
            .iter()
            .find(|b| b.tile == site)
            .expect("site queued");
        assert!(matches!(
            bp.kind,
            BlueprintKind::Build { kind } if kind == Building::Sawmill
        ));
        assert_eq!(bp.progress, 0.0);
        // Paid sites are NEVER pruned as unreachable ghosts.
        col.prune_dead_blueprints();
        assert!(col.blueprints.iter().any(|b| b.tile == site));

        // ---- Demolish cancel: the full upfront cost refunds ----
        let wood1 = col.stockpile.get(Resource::Wood);
        assert!(matches!(
            demolish(&mut col, site),
            Some(Demolished::Blueprint(BlueprintKind::Build { kind }))
                if kind == Building::Sawmill
        ));
        assert_eq!(col.stockpile.get(Resource::Wood), wood1 + 4);
        assert!(!col.blueprints.iter().any(|b| b.tile == site));

        // ---- Re-queue: a bot physically constructs the Sawmill ----
        let wood2 = col.stockpile.get(Resource::Wood);
        assert!(col.queue_building_site(Building::Sawmill, site).is_some());
        assert_eq!(col.stockpile.get(Resource::Wood), wood2 - 4);
        // Bot adjacent to the pad (in reach from tick 1).
        let mut bot = mk_bot(&col, step_tile(LANDING, 7, 0), 0, None);
        for _ in 0..60 {
            if col
                .buildings
                .iter()
                .any(|b| b.kind == Building::Sawmill && b.tile == site)
            {
                break;
            }
            harvest_tick(&mut col, &mut bot, 0);
        }
        assert!(
            col.buildings
                .iter()
                .any(|b| b.kind == Building::Sawmill && b.tile == site),
            "Sawmill never finished construction"
        );
    }

    #[test]
    fn evolutionary_niches_classify_and_grant_distinct_payoffs() {
        use crate::sim::buildings::{Blueprint, BlueprintKind, Placed};

        let close = |a: f32, b: f32| (a - b).abs() < 0.0001;
        let mut bridge = g1();
        bridge.road_affinity = 0.62;
        bridge.speed = 1.05;
        assert_eq!(bridge.niche(), EvoNiche::BridgeRunner);
        assert_eq!(bridge.niche().short_tag(), "BRG");
        let mut drill = g1();
        drill.ore_bias = 0.62;
        drill.mining_power = 1.05;
        assert_eq!(drill.niche(), EvoNiche::TunnelDriller);
        assert_eq!(drill.niche().short_tag(), "TUN");
        let mut medic = g1();
        medic.longevity = 1.08;
        assert_eq!(medic.niche(), EvoNiche::AltruistMedic);
        assert_eq!(medic.niche().short_tag(), "MED");
        assert_eq!(g1().niche(), EvoNiche::Generalist);
        assert!(EvoNiche::Generalist.payoff_desc().is_ascii());

        // Bridge Runner: paved movement and metabolic burn bonuses.
        let mut col = crate::sim::Colony::new(71);
        let start = col.core_tile;
        col.reveal_disc(start, 22, 255);
        col.road_decks.insert(start, 7);
        let mut bot = mk_bot(&col, start, 3, None);
        bot.genome = bridge;
        let base_burn = bot.metabolic_burn();
        assert!(close(
            bot.metabolic_burn_on(&col.world, true, 1.0),
            base_burn * 0.45 * 0.65
        ));
        bot.path = (1..=20).map(|d| step_tile(start, d, 0)).collect();
        walk_toward(&col, &mut bot, step_tile(start, 20, 0), bridge);
        let expected = crate::sim::pathfinding::ROAD_SPEED * 1.30 * bridge.speed;
        let whole = expected.floor() as i32;
        assert_eq!(bot.tile, step_tile(start, whole, 0));
        assert!(close(bot.move_accum, expected - whole as f32));

        // Tunnel Driller: rocky movement and mineral mining bonuses.
        let mut rocky_col = crate::sim::Colony::new(72);
        let rocky_start = rocky_col.core_tile;
        rocky_col.reveal_disc(rocky_start, 22, 255);
        rocky_col.world.overlay.insert(rocky_start, Block::Stone);
        let mut rocky_bot = mk_bot(&rocky_col, rocky_start, 3, None);
        rocky_bot.genome = drill;
        rocky_bot.path = (1..=20).map(|d| step_tile(rocky_start, d, 0)).collect();
        walk_toward(
            &rocky_col,
            &mut rocky_bot,
            step_tile(rocky_start, 20, 0),
            drill,
        );
        let rocky_expected =
            Block::Stone.move_speed() * 1.25 * drill.speed * rocky_col.era.offroad_speed_mult();
        assert!(close(rocky_bot.move_accum, rocky_expected));

        let mut mine_col = crate::sim::Colony::new(73);
        let mine_start = mine_col.core_tile;
        mine_col.tools.crafted = 3;
        mine_col.buildings.push(Placed {
            kind: Building::StoneStorage,
            tile: step_tile(mine_start, 2, 0),
        });
        let stone_tile = step_tile(mine_start, 1, 0);
        mine_col.world.nodes.retain(|n| n.tile != stone_tile);
        mine_col.world.add_node(crate::voxel::SurfaceNode {
            tile: stone_tile,
            kind: Block::Stone,
        });
        let mut miner = mk_bot(&mine_col, mine_start, 3, Some(stone_tile));
        miner.genome = drill;
        miner.energy = 160.0;
        harvest_tick(&mut mine_col, &mut miner, 0);
        assert!(close(miner.mining_accum, drill.mining_power * 1.35));
        harvest_tick(&mut mine_col, &mut miner, 0);
        assert!(mine_col.world.node_at(stone_tile).is_none());
        assert_eq!(mine_col.mineral_mined_total, 1);

        let wood_tile = step_tile(mine_start, 1, 0);
        mine_col.world.nodes.retain(|n| n.tile != wood_tile);
        mine_col.world.add_node(crate::voxel::SurfaceNode {
            tile: wood_tile,
            kind: Block::Wood,
        });
        let mut woodcutter = mk_bot(&mine_col, mine_start, 3, Some(wood_tile));
        woodcutter.energy = 160.0;
        harvest_tick(&mut mine_col, &mut woodcutter, 0);
        harvest_tick(&mut mine_col, &mut woodcutter, 0);
        assert_eq!(mine_col.wood_chopped_total, 1);

        // Tunnel Driller also accelerates both excavation blueprint kinds.
        let mut build_col = crate::sim::Colony::new(74);
        let build_start = build_col.core_tile;
        let bp_tile = step_tile(build_start, 1, 0);
        build_col.tools.crafted = 3;
        let deck_h = build_col.world.height(build_start);
        build_col.world.set_height(bp_tile, deck_h + 1);
        build_col.world.nodes.retain(|n| n.tile != bp_tile);
        build_col.sync_reachable();
        build_col.blueprints.push(Blueprint {
            tile: bp_tile,
            kind: BlueprintKind::Cut { target_h: deck_h },
            progress: 0.0,
        });
        let mut engineer = mk_bot(&build_col, build_start, 3, None);
        engineer.genome = drill;
        engineer.energy = 160.0;
        engineering_tick(&mut build_col, &mut engineer, 0);
        assert!(close(
            build_col.blueprints[0].progress,
            drill.mining_power * 1.35
        ));
        assert_eq!(build_col.hammer_taps_total, 1);
        build_col.blueprints[0].kind = BlueprintKind::Tunnel { floor_h: deck_h };
        build_col.blueprints[0].progress = 0.0;
        engineering_tick(&mut build_col, &mut engineer, 0);
        assert!(close(
            build_col.blueprints[0].progress,
            drill.mining_power * 1.35
        ));

        // Altruist Medic: range 3, 45 delivered for 25 spent, +4 credit,
        // and a +10 donor boost when reviving a depleted teammate.
        let mut share_col = crate::sim::Colony::new(75);
        let share_start = share_col.core_tile;
        let mut donor = mk_bot(&share_col, share_start, 3, None);
        donor.genome = medic;
        donor.energy = 80.0;
        donor.max_energy = 160.0;
        donor.gathered_value = 0;
        let mut receiver = mk_bot(&share_col, step_tile(share_start, 3, 0), 3, None);
        receiver.energy = 0.0;
        receiver.max_energy = 160.0;
        share_col.bots = vec![donor, receiver];
        share_energy_tick(&mut share_col);
        assert!(close(share_col.bots[0].energy, 65.0));
        assert!(close(share_col.bots[1].energy, 45.0));
        assert_eq!(share_col.bots[0].gathered_value, 4);
        assert_eq!(share_col.energy_shares_total, 1);
        let counts = share_col.evolution_stats().niche_counts;
        assert_eq!(counts[EvoNiche::AltruistMedic as usize], 1);
        assert_eq!(counts[EvoNiche::Generalist as usize], 1);

        // Non-medics retain the original range/cost/credit behavior.
        let mut normal_col = crate::sim::Colony::new(76);
        let normal_start = normal_col.core_tile;
        let mut normal_donor = mk_bot(&normal_col, normal_start, 3, None);
        normal_donor.energy = 80.0;
        normal_donor.gathered_value = 0;
        let mut normal_receiver = mk_bot(&normal_col, step_tile(normal_start, 2, 0), 3, None);
        normal_receiver.energy = 0.0;
        normal_col.bots = vec![normal_donor, normal_receiver];
        share_energy_tick(&mut normal_col);
        assert!(close(normal_col.bots[0].energy, 45.0));
        assert!(close(normal_col.bots[1].energy, 35.0));
        assert_eq!(normal_col.bots[0].gathered_value, 1);
    }

    #[test]
    fn altruist_medic_detours_up_to_12_tiles_to_rescue_stranded_bot() {
        let mut col = crate::sim::Colony::new(91);
        let start = step_tile(col.core_tile, 1, 1);
        let stranded_tile = step_tile(start, 12, 0);
        let landing_h = col.world.height(col.core_tile);
        assert_eq!(crate::sim::pathfinding::heuristic(start, stranded_tile), 12);

        // Make a flat, node-free corridor so this test measures the rescue
        // detour rather than terrain or resource-target selection.
        for du in -2..=14 {
            for dv in -2..=2 {
                let tile = step_tile(start, du, dv);
                col.world.set_height(tile, landing_h);
                col.world.nodes.retain(|n| n.tile != tile);
            }
        }
        col.sculpt_epoch = col.sculpt_epoch.wrapping_add(1);
        col.sync_reachable();

        let mut genome = g1();
        genome.longevity = 1.08;
        let mut medic = mk_bot(&col, start, 3, None);
        medic.genome = genome;
        medic.energy = 80.0;
        medic.max_energy = 160.0;
        assert_eq!(medic.genome.niche(), EvoNiche::AltruistMedic);
        let mut stranded = mk_bot(&col, stranded_tile, 3, None);
        stranded.energy = 0.0;
        stranded.max_energy = 160.0;
        col.bots = vec![stranded.clone()];

        for _ in 0..100 {
            harvest_tick(&mut col, &mut medic, 0);
            if crate::sim::pathfinding::heuristic(medic.tile, stranded_tile) <= 2 {
                break;
            }
        }
        assert!(
            crate::sim::pathfinding::heuristic(medic.tile, stranded_tile) <= 2,
            "medic did not detour to the stranded teammate"
        );

        col.bots = vec![medic, stranded];
        let close = |a: f32, b: f32| (a - b).abs() < 0.0001;
        share_energy_tick(&mut col);
        assert!(close(col.bots[1].energy, 45.0));
        assert!(close(col.bots[0].energy, 65.0));
        assert_eq!(col.energy_shares_total, 1);
    }

    #[test]
    fn underground_weather_immunity_bypasses_solar_flare_and_deep_frost() {
        let mut col = crate::sim::Colony::new(1201);
        let eras = [
            crate::sim::WorldEra::Temperate,
            crate::sim::WorldEra::SolarFlare,
            crate::sim::WorldEra::DeepFrost,
        ];
        let surface = Bot::spawn(
            1,
            BotKind::DeepMiner,
            col.core_tile,
            0,
            1,
            g1(),
            col.sculpt_epoch,
        );
        let mut underground = surface.clone();
        underground.depth = 2;
        let mut surface_burn = Vec::new();
        let mut surface_speed = Vec::new();
        let mut underground_burn = Vec::new();
        let mut underground_speed = Vec::new();
        for era in eras {
            col.era = era;
            surface_burn.push(surface.metabolic_burn_on_era(&col.world, false, era, false));
            surface_speed.push(move_speed_for_bot(&col, &surface, false));
            underground_burn.push(underground.metabolic_burn_on_era(&col.world, false, era, false));
            underground_speed.push(move_speed_for_bot(&col, &underground, false));
        }
        assert!(surface_burn.windows(2).any(|pair| pair[0] != pair[1]));
        assert!(surface_speed.windows(2).any(|pair| pair[0] != pair[1]));
        assert!(underground_burn.windows(2).all(|pair| pair[0] == pair[1]));
        assert!(underground_speed.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(
            underground_burn[0],
            underground.metabolic_burn_on(&col.world, false, 1.0)
        );
    }

    #[test]
    fn underground_deep_miners_recharge_at_shafts_and_magma_pockets() {
        use crate::voxel::{Face, NaturalCavern, UndergroundCell};

        let mut col = crate::sim::Colony::new(1201);
        col.discovered.fill(255);
        col.world.landmarks.clear();
        col.buildings.clear();
        let shaft = step_tile(col.core_tile, 1, 0);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });

        let mut magma = None;
        'search: for depth in 4..=5 {
            for face in Face::ALL {
                for u in 0..crate::voxel::FACE_N {
                    for v in 0..crate::voxel::FACE_N {
                        let tile = crate::voxel::TileCoord::new(face, u, v);
                        if col.world.natural_cavern_at(tile, depth)
                            == Some(NaturalCavern::MagmaPocket)
                            && crate::sim::pathfinding::heuristic(tile, shaft) > 2
                        {
                            magma = Some((tile, depth));
                            break 'search;
                        }
                    }
                }
            }
        }
        let (magma_tile, magma_depth) = magma.expect("a breached magma pocket fixture");
        col.world.underground.overrides.insert(
            (magma_tile, magma_depth),
            UndergroundCell::Excavated { lantern: false },
        );

        let mut at_shaft = Bot::spawn(
            col.next_bot_id,
            BotKind::DeepMiner,
            step_tile(shaft, 2, 0),
            4,
            1,
            g1(),
            col.sculpt_epoch,
        );
        at_shaft.depth = 3;
        at_shaft.energy = 20.0;
        let mut at_magma = Bot::spawn(
            col.next_bot_id + 1,
            BotKind::DeepMiner,
            magma_tile,
            4,
            1,
            g1(),
            col.sculpt_epoch,
        );
        at_magma.depth = magma_depth;
        at_magma.energy = 20.0;
        col.bots = vec![at_shaft, at_magma];

        energy_support_tick(&mut col);
        assert_eq!(col.bots[0].energy, 38.0, "shaft aura did not recharge");
        assert_eq!(col.bots[1].energy, 38.0, "magma aura did not recharge");
    }

    #[test]
    fn deep_miner_rides_shaft_enforces_tool_tier_excavates_places_lantern_and_hauls() {
        use crate::sim::economy::DeepMineral;
        use crate::sim::tools::{TIER0, TIER1, TIER4};
        use crate::voxel::UndergroundCell;

        let mut col = crate::sim::Colony::new(1202);
        let core = col.core_tile;
        let shaft = step_tile(core, 1, 0);
        let tiles = [shaft, step_tile(shaft, 1, 0), step_tile(shaft, 0, 1)];
        let height = col.world.height(core);
        for tile in std::iter::once(core).chain(tiles) {
            col.world.set_height(tile, height);
        }
        col.world.sync_solid_from_heights();
        col.world.overlay.clear();
        col.world.nodes.clear();
        col.blueprints.clear();
        col.discovered.fill(255);
        col.buildings.push(crate::sim::buildings::Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });

        let blocks = [Block::Coal, Block::CopperOre, Block::Stone];
        for (&tile, block) in tiles.iter().zip(blocks) {
            col.world
                .underground
                .overrides
                .insert((tile, 1), UndergroundCell::Solid(block));
            assert!(col.add_dig_order(tile, 1));
        }
        col.world
            .underground
            .overrides
            .insert((shaft, 6), UndergroundCell::Solid(Block::Uranium));
        assert!(col.add_dig_order(shaft, 6));

        let mut bot = Bot::spawn(
            col.next_bot_id,
            BotKind::DeepMiner,
            core,
            TIER0,
            1,
            g1(),
            col.sculpt_epoch,
        );
        bot.energy = bot.max_energy;
        bot.repro_cooldown = 1_000_000;
        col.bots = vec![bot];
        col.tools.crafted = TIER0;
        col.tick();
        for (&tile, block) in tiles.iter().zip(blocks) {
            assert_eq!(
                col.world.underground_cell(tile, 1),
                UndergroundCell::Solid(block)
            );
        }
        assert_eq!(
            col.world.underground_cell(shaft, 6),
            UndergroundCell::Solid(Block::Uranium)
        );

        col.tools.crafted = TIER1;
        let coal0 = col.stockpile.get_deep(DeepMineral::Coal);
        let copper0 = col.stockpile.get_deep(DeepMineral::Copper);
        let stone0 = col.stockpile.get(Resource::Stone);
        let mut saw_depth1 = false;
        for _ in 0..400 {
            let delivered = col.stockpile.get_deep(DeepMineral::Coal) == coal0 + 1
                && col.stockpile.get_deep(DeepMineral::Copper) == copper0 + 1
                && col.stockpile.get(Resource::Stone) == stone0 + 1;
            if delivered && col.bots[0].depth == 0 {
                break;
            }
            col.tick();
            saw_depth1 |= col.bots[0].depth == 1;
            if tiles.iter().any(|&tile| col.world.is_underground_excavated(tile, 1))
                && col.bots[0].depth > 0
                && col.bots[0].gathered_count == 0
            {
                assert_eq!(col.stockpile.get_deep(DeepMineral::Coal), coal0);
                assert_eq!(col.stockpile.get_deep(DeepMineral::Copper), copper0);
                assert_eq!(col.stockpile.get(Resource::Stone), stone0);
            }
        }
        assert!(saw_depth1, "DeepMiner never descended the shaft");
        for &tile in &tiles {
            assert!(col.world.is_underground_excavated(tile, 1));
        }
        assert!(col.world.underground.overrides.values().any(|cell| matches!(
            cell,
            UndergroundCell::Excavated { lantern: true }
        )));
        assert_eq!(
            col.world.underground_cell(shaft, 6),
            UndergroundCell::Solid(Block::Uranium)
        );
        assert_eq!(col.bots[0].depth, 0);
        assert!(!col.bots[0].has_cargo());

        col.tools.unlock_tier(TIER4);
        col.tools.crafted = TIER4;
        let uranium0 = col.stockpile.get_deep(DeepMineral::Uranium);
        let mut saw_depth6 = false;
        for _ in 0..400 {
            if col.world.is_underground_excavated(shaft, 6)
                && col.stockpile.get_deep(DeepMineral::Uranium) == uranium0 + 1
                && col.bots[0].depth == 0
            {
                break;
            }
            col.tick();
            saw_depth6 |= col.bots[0].depth == 6;
        }
        assert!(saw_depth6, "DeepMiner never reached depth 6");
        assert!(col.world.is_underground_excavated(shaft, 6));
        assert_eq!(col.stockpile.get_deep(DeepMineral::Uranium), uranium0 + 1);
        assert_eq!(col.bots[0].depth, 0);
        assert!(!col.bots[0].has_cargo());
    }

    #[test]
    fn deep_miner_bores_core_tunnel_yields_aether_uranium_and_links_antipodal_cities() {
        use crate::sim::economy::DeepMineral;
        use crate::sim::tech::Tech;
        use crate::sim::tools::TIER4;
        use crate::voxel::{Face, SEA_LEVEL, TileCoord};

        let mut col = crate::sim::Colony::new(1204);
        col.world.heights.fill(SEA_LEVEL - 1);
        col.world.sync_solid_from_heights();
        col.world.overlay.clear();
        col.world.nodes.clear();
        col.discovered.fill(255);
        col.tech.researched.push(Tech::DeepCoreBoring);
        col.tools.unlock_tier(TIER4);
        col.tools.crafted = TIER4;

        let core = col.core_tile;
        let shaft_a = step_tile(core, 1, 0);
        let south_hub = TileCoord::new(Face::NegY, 32, 32);
        for tile in [core, shaft_a, south_hub] {
            col.world.set_height(tile, 8);
        }
        col.world.sync_solid_from_heights();
        col.buildings.extend([
            crate::sim::buildings::Placed {
                kind: Building::MineShaft,
                tile: shaft_a,
            },
            crate::sim::buildings::Placed {
                kind: Building::CityHub,
                tile: south_hub,
            },
            crate::sim::buildings::Placed {
                kind: Building::MineShaft,
                tile: south_hub,
            },
        ]);
        col.stockpile.add(Resource::IronIngot, 8);
        col.stockpile.add(Resource::AetherCell, 2);
        col.queue_core_tunnel(shaft_a, south_hub).expect("queue Core Express");
        col.sync_reachable();
        assert!(!col.same_component(core, south_hub));

        let bot = Bot::spawn(
            col.next_bot_id,
            BotKind::DeepMiner,
            core,
            TIER4,
            1,
            g1(),
            col.sculpt_epoch,
        );
        col.bots = vec![bot];
        let aether0 = col.stockpile.get(Resource::AetherCrystal);
        let uranium0 = col.stockpile.get_deep(DeepMineral::Uranium);
        for _ in 0..500 {
            if col.core_tunnels[0].complete {
                break;
            }
            col.tick();
        }

        assert_eq!(col.core_tunnels[0].progress, 1.0);
        assert!(col.core_tunnels[0].complete);
        assert!(col.stockpile.get(Resource::AetherCrystal) >= aether0 + 8);
        assert!(col.stockpile.get_deep(DeepMineral::Uranium) >= uranium0 + 4);
        col.sync_reachable();
        assert!(col.same_component(core, south_hub));
    }
}
