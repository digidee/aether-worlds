//! M18 PLANETARY SURVIVAL INSIGHTS: a pure data engine that reads the LIVE
//! colony (terrain, buildings, bots, genomes, evolution history) and
//! explains the most interesting facts about the strongest bot abilities
//! for survival on THIS planet right now.
//!
//! Three layers:
//!
//! 1. [`WorldTerrainStats`] — the expensive 24,576-tile planet scan
//!    (ocean / flat grass / harsh terrain / rugged steps / connected land).
//!    The HUD caches it keyed by `(seed, sculpt_epoch, network size)` so the
//!    per-frame egui cost stays near zero.
//! 2. [`PlanetProfile`] — archetype classification + metric percentages.
//! 3. [`AbilityRank`] — all 7 functional bot genes scored 0..100 by
//!    (a) planet environmental demand, (b) elite selection advantage
//!    (Hall of Fame + top-quartile survivors vs the population average) and
//!    (c) observed evolutionary drift since Gen 1, then sorted descending so
//!    `#1` is always the strongest survival ability on this planet.
//!
//! Plus [`InsightFact`] — 6 concrete live facts (Apex Survivor, Dominant
//! Strain, Strongest Genetic Shift, Energy & Altruism, Terrain & Civil
//! Engineering, Live Survival Advice). ASCII-only strings everywhere.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::sim::bot::{BotGenome, LOW_ENERGY_SEEK};
use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::pathfinding::{KnowledgeNav, KnowledgeWorld, Surface, can_step};
use crate::sim::{Colony, WorldEra, ERA_DURATION_TICKS};
use crate::voxel::block::Block;
use crate::voxel::{Face, FACE_N, FACE_TILES, PlanetTheme, SEA_LEVEL, TileCoord, World, step_tile};

/// Total surface tiles of the 360° cube-sphere planet (6 x 64 x 64).
pub const PLANET_TILES: usize = 6 * FACE_TILES;

/// One cached heavy planet scan of known terrain. Discovery changes must be
/// included by the caller's cache invalidation (see [`WorldTerrainStats::key`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldTerrainStats {
    pub seed: u64,
    pub sculpt_epoch: u64,
    /// Known `road_decks.len() + tunnels.len()` — network reachability input.
    pub network_sig: usize,
    /// Number of tiles known to the colony (discovery >= 128).
    pub total_tiles: usize,
    pub land_tiles: usize,
    pub ocean_tiles: usize,
    pub flat_grass_tiles: usize,
    pub harsh_tiles: usize,
    /// Land tiles whose height differs from at least one land neighbour.
    pub rugged_tiles: usize,
    /// Known land tiles reachable from a known city hub (flat-only nav mask).
    pub connected_tiles: usize,
}

impl WorldTerrainStats {
    /// Cache key for seed, sculpt, and known-network revisions. Discovery
    /// invalidation must also be handled by the caller.
    pub fn key(&self) -> (u64, u64, usize) {
        (self.seed, self.sculpt_epoch, self.network_sig)
    }

    fn pct(&self, n: usize) -> f32 {
        if self.total_tiles == 0 {
            return 0.0;
        }
        (n as f32 / self.total_tiles as f32) * 100.0
    }

    fn land_pct(&self, n: usize) -> f32 {
        if self.land_tiles == 0 {
            return 0.0;
        }
        (n as f32 / self.land_tiles as f32) * 100.0
    }
}

/// Harsh (slow + high-drain + hard-mining) surface materials.
fn harsh_block(b: Block) -> bool {
    matches!(
        b,
        Block::Sand | Block::Stone | Block::Snow | Block::Ice | Block::Obsidian | Block::Lava
    )
}

/// The ONE heavy planet scan (24,576 tiles). Only known tiles contribute;
/// unknown terrain is never read or counted.
pub fn compute_world_terrain_stats(world: &World, colony: &Colony) -> WorldTerrainStats {
    let mut ocean = 0usize;
    let mut grass = 0usize;
    let mut harsh = 0usize;
    let mut rugged = 0usize;
    let mut land = 0usize;
    let mut known_tiles = 0usize;
    for &face in &Face::ALL {
        for u in 0..FACE_N {
            for v in 0..FACE_N {
                let t = TileCoord::new(face, u, v);
                if !colony.is_tile_discovered(t) {
                    continue;
                }
                known_tiles += 1;
                let h = world.height(t);
                if h < SEA_LEVEL {
                    ocean += 1;
                    continue;
                }
                land += 1;
                if world.surface_block(t) == Block::Grass {
                    grass += 1;
                }
                if harsh_block(world.surface_block(t)) {
                    harsh += 1;
                }
                // Rugged: a step up or down to a known 4-connected land tile.
                let rugged_tile = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|&(du, dv)| {
                        let n = step_tile(t, du, dv);
                        colony.is_tile_discovered(n)
                            && world.height(n) >= SEA_LEVEL
                            && world.height(n) != h
                    });
                if rugged_tile {
                    rugged += 1;
                }
            }
        }
    }
    WorldTerrainStats {
        seed: colony.seed,
        sculpt_epoch: colony.sculpt_epoch,
        network_sig: known_network_sig(colony),
        total_tiles: known_tiles,
        land_tiles: land,
        ocean_tiles: ocean,
        flat_grass_tiles: grass,
        harsh_tiles: harsh,
        rugged_tiles: rugged,
        connected_tiles: connected_land_tiles(world, colony),
    }
}

fn known_buildings<'a>(
    colony: &'a Colony,
) -> impl Iterator<Item = &'a crate::sim::buildings::Placed> {
    colony
        .buildings
        .iter()
        .filter(|b| colony.is_tile_discovered(b.tile))
}

fn known_city_hubs(colony: &Colony) -> Vec<TileCoord> {
    colony
        .city_hubs()
        .into_iter()
        .filter(|&tile| colony.is_tile_discovered(tile))
        .collect()
}

fn known_network_sig(colony: &Colony) -> usize {
    colony
        .road_decks
        .keys()
        .chain(colony.tunnels.keys())
        .filter(|tile| colony.is_tile_discovered(**tile))
        .count()
}

/// Land tiles inside a known city hub's flat-connected component. Both the
/// terrain and navigation layers are discovery-filtered, so hidden roads,
/// tunnels, ramps, and hubs cannot change the result through the physical
/// reachability cache.
fn connected_land_tiles(world: &World, colony: &Colony) -> usize {
    let known_world = KnowledgeWorld::new(world, &colony.discovered);
    let ramps: HashSet<TileCoord> = known_buildings(colony)
        .filter(|b| b.kind == Building::Ramp)
        .map(|b| b.tile)
        .collect();
    let nav = KnowledgeNav::new(
        &known_world,
        &colony.road_decks,
        &ramps,
        &colony.tunnels,
    );
    let mut reachable = vec![false; PLANET_TILES];
    let mut queue = VecDeque::new();
    for start in known_city_hubs(colony) {
        let start_idx = start.index();
        if start_idx >= reachable.len() || reachable[start_idx] {
            continue;
        }
        reachable[start_idx] = true;
        queue.push_back(start);
        while let Some(cur) = queue.pop_front() {
            for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nb = step_tile(cur, du, dv);
                let idx = nb.index();
                if idx >= reachable.len()
                    || reachable[idx]
                    || !known_world.is_known(nb)
                    || !can_step(&known_world, cur, nb, &nav)
                {
                    continue;
                }
                reachable[idx] = true;
                queue.push_back(nb);
            }
        }
    }

    let mut n = 0usize;
    for &face in &Face::ALL {
        for u in 0..FACE_N {
            for v in 0..FACE_N {
                let t = TileCoord::new(face, u, v);
                if known_world.is_known(t)
                    && reachable[t.index()]
                    && known_world.height(t) >= SEA_LEVEL
                {
                    n += 1;
                }
            }
        }
    }
    n
}

/// Planet Survival Profile: archetype + 5 metric percentages + the civil
/// engineering footprint + one ASCII summary sentence.
#[derive(Clone, Debug)]
pub struct PlanetProfile {
    pub archetype: &'static str,
    /// M22: the planet class (theme) this profile describes.
    pub theme: PlanetTheme,
    pub ocean_pct: f32,
    pub flat_grass_pct: f32,
    pub harsh_terrain_pct: f32,
    pub rugged_pct: f32,
    /// Roads + Ramps + Tunnels currently standing.
    pub paved_tiles: usize,
    /// % of the planet's LAND tiles reachable from a city hub.
    pub connected_pct: f32,
    pub cities: usize,
    /// M19: the live planetary era (drives environmental demand + notes).
    pub era: WorldEra,
    pub summary: String,
}

impl PlanetProfile {
    /// Classify from the ACTUAL world stats (never from the seed).
    pub fn classify(stats: &WorldTerrainStats, colony: &Colony) -> Self {
        let ocean_pct = stats.pct(stats.ocean_tiles);
        let flat_grass_pct = stats.pct(stats.flat_grass_tiles);
        let harsh_terrain_pct = stats.pct(stats.harsh_tiles);
        let rugged_pct = stats.land_pct(stats.rugged_tiles);
        let sand_pct = stats.pct(count_surface(
            &colony.world,
            colony,
            |b| b == Block::Sand,
        ));
        let paved_tiles = known_buildings(colony)
            .filter(|b| {
                b.kind == Building::Road
                    || b.kind == Building::Ramp
                    || colony.tunnels.contains_key(&b.tile)
            })
            .count();
        let cities = known_city_hubs(colony).len();
        let connected_pct = stats.land_pct(stats.connected_tiles);
        let archetype = if ocean_pct >= 42.0 {
            "Oceanic Archipelago"
        } else if rugged_pct >= 32.0 || harsh_terrain_pct >= 22.0 {
            "Alpine Ridge World"
        } else if sand_pct >= 32.0 {
            "Arid Frontier"
        } else if flat_grass_pct >= 35.0 && rugged_pct < 20.0 {
            "Verdant Steppe"
        } else {
            "Balanced Terran Cradle"
        };
        let summary = format!(
            "{} [{}]: {ocean_pct:.0}% ocean, {rugged_pct:.0}% rugged steps, \
             {harsh_terrain_pct:.0}% harsh ground -> {paved_tiles} paved tiles unlock \
             {connected_pct:.0}% of the land. | Era: {} ({}/{} ticks): {}",
            colony.world.theme.name(),
            archetype,
            colony.era.name(),
            colony.era_ticks,
            ERA_DURATION_TICKS,
            colony.era.effect_summary()
        );
        Self {
            archetype,
            theme: colony.world.theme,
            ocean_pct,
            flat_grass_pct,
            harsh_terrain_pct,
            rugged_pct,
            paved_tiles,
            connected_pct,
            cities,
            era: colony.era,
            summary,
        }
    }
}

fn count_surface(world: &World, colony: &Colony, pred: impl Fn(Block) -> bool) -> usize {
    let mut n = 0usize;
    for &face in &Face::ALL {
        for u in 0..FACE_N {
            for v in 0..FACE_N {
                let t = TileCoord::new(face, u, v);
                if colony.is_tile_discovered(t)
                    && world.height(t) >= SEA_LEVEL
                    && pred(world.surface_block(t))
                {
                    n += 1;
                }
            }
        }
    }
    n
}

/// One ranked survival ability (#1 = strongest on this planet right now).
#[derive(Clone, Debug)]
pub struct AbilityRank {
    pub rank: usize,
    /// "Road Affinity", "Mining Power", ...
    pub name: &'static str,
    /// "ROAD", "MINE", ... (HUD badges / teaser line).
    pub short_tag: &'static str,
    /// 0.0..=100.0 survival impact score.
    pub score: f32,
    /// Numeric population average (labels are the HUD-friendly form).
    #[allow(dead_code)]
    pub pop_avg: f32,
    #[allow(dead_code)]
    pub elite_avg: f32,
    pub pop_avg_label: String,
    pub elite_avg_label: String,
    pub drift_label: String,
    /// Crisp 1-line planet-specific explanation.
    pub verdict: String,
}

/// One live interesting fact (category badge + headline + detail).
#[derive(Clone, Debug)]
pub struct InsightFact {
    pub category: &'static str,
    pub headline: String,
    pub detail: String,
}

/// Full Survival Insights snapshot (Insights tab + CIV SCORE teaser).
#[derive(Clone, Debug)]
pub struct SurvivalInsights {
    pub planet: PlanetProfile,
    pub abilities: Vec<AbilityRank>,
    pub facts: Vec<InsightFact>,
}

/// Every functional gene the engine scores, in ranked-display order.
const GENE_TABLE: [(&str, &str); 7] = [
    ("Speed", "SPD"),
    ("Mining Power", "MINE"),
    ("Carry Strength", "STR"),
    ("Longevity", "LONG"),
    ("Road Affinity", "ROAD"),
    ("Roam Range", "ROAM"),
    ("Ore Bias", "ORE"),
];

/// Raw gene value of one ability (`0 = Speed .. 6 = Ore Bias`).
fn gene_value(g: &BotGenome, idx: usize) -> f32 {
    match idx {
        0 => g.speed,
        1 => g.mining_power,
        2 => g.strength,
        3 => g.longevity,
        4 => g.road_affinity,
        5 => g.roam_range,
        _ => g.ore_bias,
    }
}

/// Gen-1 baseline per gene (the starter crew is seeded around these).
fn baseline(idx: usize) -> f32 {
    match idx {
        4 => 0.5, // road affinity
        6 => 0.5, // ore bias
        _ => 1.0,
    }
}

fn mean(xs: &[f32]) -> f32 {
    if xs.is_empty() {
        return 0.0;
    }
    xs.iter().sum::<f32>() / xs.len() as f32
}

/// Living-bot gene averages + the elite (Hall of Fame + top-quartile
/// survivors) averages for every scored gene.
struct GeneCensus {
    pop: Vec<f32>,
    elite: Vec<f32>,
}

fn gene_census(colony: &Colony) -> GeneCensus {
    let pop: Vec<Vec<f32>> = (0..7)
        .map(|i| colony.bots.iter().map(|b| gene_value(&b.genome, i)).collect())
        .collect();
    // Elite = Hall of Fame genomes + the top 25% living bots by fitness.
    let mut elite_pool: Vec<BotGenome> = colony.gene_pool.iter().map(|&(_, _, g)| g).collect();
    let mut ranked: Vec<(f32, BotGenome)> = colony
        .bots
        .iter()
        .map(|b| (b.fitness(), b.genome))
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let top_n = (ranked.len() as f32 * 0.25).ceil() as usize;
    elite_pool.extend(ranked.into_iter().take(top_n).map(|(_, g)| g));
    let elite: Vec<Vec<f32>> = (0..7)
        .map(|i| elite_pool.iter().map(|g| gene_value(g, i)).collect())
        .collect();
    GeneCensus {
        pop: pop.iter().map(|v| mean(v)).collect(),
        elite: elite.iter().map(|v| mean(v)).collect(),
    }
}

/// Observed drift vs Gen 1 per gene, from the Evolution Lab history when
/// the gene is tracked there, else against the Gen-1 baseline.
fn drift_labels(colony: &Colony, census: &GeneCensus) -> (Vec<f32>, Vec<String>) {
    let hist = &colony.evo_history;
    let (h_speed, h_mining, h_road, h_ore) = match (hist.first(), hist.last()) {
        (Some(a), Some(b)) if hist.len() >= 2 => (
            Some((a.avg_speed, b.avg_speed)),
            Some((a.avg_mining, b.avg_mining)),
            Some((a.avg_road_aff, b.avg_road_aff)),
            Some((a.avg_ore_bias, b.avg_ore_bias)),
        ),
        _ => (None, None, None, None),
    };
    let pct = |cur: f32, base: f32| -> (f32, String) {
        if base.abs() < 1e-3 {
            return (0.0, "stable".to_string());
        }
        let d = (cur - base) / base * 100.0;
        let label = if d.abs() < 1.0 {
            "stable".to_string()
        } else {
            format!("{:+.0}%", d)
        };
        (d, label)
    };
    let mut values = Vec::with_capacity(7);
    let mut labels = Vec::with_capacity(7);
    for (i, &cur) in census.pop.iter().enumerate() {
        let (d, label) = match i {
            0 => h_speed.map(|(a, _b)| pct(cur, a)).unwrap_or_else(|| pct(cur, baseline(0))),
            1 => h_mining.map(|(a, _b)| pct(cur, a)).unwrap_or_else(|| pct(cur, baseline(1))),
            2 => pct(cur, baseline(2)),
            3 => pct(cur, baseline(3)),
            4 => h_road.map(|(a, _)| pct(cur, a)).unwrap_or_else(|| pct(cur, baseline(4))),
            5 => pct(cur, baseline(5)),
            _ => h_ore.map(|(a, _)| pct(cur, a)).unwrap_or_else(|| pct(cur, baseline(6))),
        };
        values.push(d);
        labels.push(label);
    }
    (values, labels)
}

/// Planet environmental demand per ability (0..1): how much THIS seed's
/// terrain / ocean / pavement / city footprint actually pays for a gene.
fn demand_scores(profile: &PlanetProfile, stats: &WorldTerrainStats) -> [f32; 7] {
    let harsh = profile.harsh_terrain_pct / 100.0;
    let rugged = profile.rugged_pct / 100.0;
    let ocean = profile.ocean_pct / 100.0;
    let unconnected = 1.0 - (profile.connected_pct / 100.0).clamp(0.0, 1.0);
    // Paved-network maturity: highways already pay for speed themselves.
    let paved = ((profile.paved_tiles as f32) / 120.0).clamp(0.0, 1.0);
    let cities = (profile.cities as f32 / 6.0).clamp(0.0, 1.0);
    let _ = stats;
    // M19: the live planetary era shifts environmental demand — harsh eras
    // raise drain/speed/road pressure, BloomRain raises mining pressure.
    let era_drain = match profile.era {
        WorldEra::SolarFlare => 0.25,
        WorldEra::DeepFrost => 0.15,
        _ => 0.0,
    };
    let era_speed = match profile.era {
        WorldEra::SolarFlare | WorldEra::DeepFrost => 0.15,
        _ => 0.0,
    };
    let era_mine = if profile.era == WorldEra::BloomRain {
        0.20
    } else {
        0.0
    };
    let era_road = if profile.era == WorldEra::DeepFrost {
        0.20
    } else {
        0.0
    };
    // M22: planet-class environmental demand bonuses
    // ([Speed, Mining, Carry, Longevity, Road, Roam, Ore]):
    // VolcanicIron Ore/Speed/Road, AetherDesert Road/Speed/Ore,
    // FrozenAlpine Mining/Road/Longevity, Archipelago Road/Roam.
    let theme_bonus: [f32; 7] = match profile.theme {
        PlanetTheme::VolcanicIron => [0.06, 0.0, 0.0, 0.0, 0.06, 0.0, 0.08],
        PlanetTheme::AetherDesert => [0.06, 0.0, 0.0, 0.0, 0.08, 0.0, 0.05],
        PlanetTheme::FrozenAlpine => [0.0, 0.08, 0.0, 0.06, 0.05, 0.0, 0.0],
        PlanetTheme::Archipelago => [0.0, 0.0, 0.0, 0.0, 0.06, 0.07, 0.0],
        PlanetTheme::Terran => [0.0; 7],
    };
    [
        // Speed: brutal off-road crawl + long trips.
        (0.35 + 0.45 * rugged + 0.20 * harsh + 0.15 * ocean + era_speed) * (1.0 - 0.35 * paved)
            + theme_bonus[0],
        // Mining Power: hard ground + scarce reachable ore.
        0.30 + 0.40 * harsh + 0.30 * unconnected + era_mine + theme_bonus[1],
        // Carry Strength: trip count over broken ground.
        (0.25 + 0.40 * rugged + 0.20 * ocean + 0.15 * harsh) + theme_bonus[2],
        // Longevity: off-road metabolic drain (harsh/snow/rock).
        0.25 + 0.45 * harsh + 0.20 * rugged + 0.10 * ocean + era_drain + theme_bonus[3],
        // Road Affinity: rugged ground demands highways; pavement still
        // growing means the gene pays enormously.
        (0.30 + 0.45 * rugged + 0.25 * ocean + era_road) * (1.0 - 0.30 * paved) + theme_bonus[4],
        // Roam Range: spread, unbridged land to pioneer.
        (0.25 + 0.40 * unconnected + 0.20 * ocean + 0.15 * rugged) + theme_bonus[5],
        // Ore Bias: deep-ore hunting across harsh highlands.
        (0.20 + 0.40 * harsh + 0.20 * rugged + 0.20 * cities) + theme_bonus[6],
    ]
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Rank all 7 abilities (descending score, #1 strongest).
fn rank_abilities(colony: &Colony, profile: &PlanetProfile, stats: &WorldTerrainStats) -> Vec<AbilityRank> {
    let census = gene_census(colony);
    let (drift_values, drift_labels) = drift_labels(colony, &census);
    let demand = demand_scores(profile, stats);
    let mut out: Vec<AbilityRank> = Vec::with_capacity(7);
    for (i, &(name, short)) in GENE_TABLE.iter().enumerate() {
        let pop = census.pop[i];
        let elite = census.elite[i];
        // Elite selection advantage: relative edge of the survivors over the
        // population average (clamped into 0..1 for the score blend).
        let adv = if pop.abs() < 1e-3 {
            0.0
        } else {
            clamp01((elite - pop) / pop)
        };
        let drift = clamp01(drift_values[i].abs() / 40.0);
        let score = (100.0
            * (0.45 * demand[i].clamp(0.0, 1.0) + 0.35 * adv + 0.20 * drift))
            .round()
            .clamp(0.0, 100.0);
        let pop_label = if i == 4 || i == 6 {
            format!("{:.0}%", pop * 100.0)
        } else {
            format!("{:.2}x", pop)
        };
        let elite_label = if i == 4 || i == 6 {
            format!("{:.0}%", elite * 100.0)
        } else {
            format!("{:.2}x", elite)
        };
        let verdict = verdict_for(i, name, short, pop, elite, profile);
        out.push(AbilityRank {
            rank: i + 1,
            name,
            short_tag: short,
            score,
            pop_avg: pop,
            elite_avg: elite,
            pop_avg_label: pop_label,
            elite_avg_label: elite_label,
            drift_label: drift_labels[i].clone(),
            verdict,
        });
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.name.cmp(b.name))
    });
    for (i, a) in out.iter_mut().enumerate() {
        a.rank = i + 1;
    }
    out
}

fn verdict_for(
    idx: usize,
    _name: &'static str,
    short: &'static str,
    pop: f32,
    elite: f32,
    p: &PlanetProfile,
) -> String {
    let harsh = p.harsh_terrain_pct;
    let rugged = p.rugged_pct;
    let ocean = p.ocean_pct;
    let edge = if elite > pop {
        format!("elite edge {:+.0}%", (elite - pop) / pop.max(1e-3) * 100.0)
    } else {
        "no elite edge yet".to_string()
    };
    match idx {
        0 => format!(
            "{rugged:.0}% rugged steps make {short} worth 3.00x road speed vs a \
             0.04x-0.18x off-road crawl | {edge}"
        ),
        1 => format!(
            "{harsh:.0}% harsh ground mines 2-4x slower | {edge}"
        ),
        2 => format!(
            "{ocean:.0}% ocean + {rugged:.0}% rugged ground multiplies round trips | {edge}"
        ),
        3 => format!(
            "off-road drain hits {harsh:.0}% of the land (up to 3.6x) | {edge}"
        ),
        4 => format!(
            "highway hugging pays 3.00x speed & 0.45x drain on {paved} paved tiles | {edge}",
            paved = p.paved_tiles
        ),
        5 => format!(
            "{:.0}% of the land is still unbridged -> roamers find new veins | {edge}",
            100.0 - p.connected_pct
        ),
        _ => format!(
            "{:.0}% cities + {harsh:.0}% highland ore reward deep prospecting | {edge}",
            p.cities as f32
        ),
    }
}

/// Apex Survivor: highest-efficiency living bot (or the all-time Hall of
/// Fame champion when nobody is alive yet).
fn apex_fact(colony: &Colony) -> InsightFact {
    if let Some(bot) = colony
        .bots
        .iter()
        .max_by(|a, b| a.efficiency().partial_cmp(&b.efficiency()).unwrap_or(std::cmp::Ordering::Equal))
    {
        let g = &bot.genome;
        let standout = standout_gene(g);
        return InsightFact {
            category: "APEX",
            headline: format!("Bot #{} is the colony's apex survivor", bot.id),
            detail: format!(
                "{} | Gen {} | efficiency {:.1}/tick | gathered {} | standout {}",
                g.species_name(),
                bot.generation,
                bot.efficiency(),
                bot.gathered_value,
                standout
            ),
        };
    }
    if let Some(&(fit, gen_no, _)) = colony.gene_pool.first() {
        return InsightFact {
            category: "APEX",
            headline: "Hall of Fame champion leads an empty planet".to_string(),
            detail: format!("Gen {gen_no} genome | fitness {fit:.1} | no living bots yet"),
        };
    }
    InsightFact {
        category: "APEX",
        headline: "No survivors recorded yet".to_string(),
        detail: "Bots start at Gen 1 with fresh genomes.".to_string(),
    }
}

/// The genome's single strongest trait (name + value label).
pub fn standout_gene(g: &BotGenome) -> String {
    let mut best = (0usize, f32::MIN);
    for i in 0..7 {
        let v = gene_value(g, i);
        if v > best.1 {
            best = (i, v);
        }
    }
    format!("{} {:.2}", GENE_TABLE[best.0].0, best.1)
}

/// Dominant Strain: the most populous living species.
fn dominant_strain_fact(colony: &Colony) -> InsightFact {
    let mut counts: HashMap<&'static str, (usize, [f32; 7])> = HashMap::new();
    for b in &colony.bots {
        let name = b.genome.species_name();
        let e = counts.entry(name).or_insert((0, [0.0; 7]));
        e.0 += 1;
        for (i, slot) in e.1.iter_mut().enumerate() {
            *slot += gene_value(&b.genome, i);
        }
    }
    let Some((name, (n, sums))) = counts
        .into_iter()
        .max_by_key(|(_, (n, _))| *n)
    else {
        return InsightFact {
            category: "SPECIES",
            headline: "No living strains".to_string(),
            detail: "Colony is empty.".to_string(),
        };
    };
    let pop = colony.bots.len().max(1) as f32;
    let share = n as f32 / pop * 100.0;
    let prof: Vec<String> = (0..7)
        .filter(|&i| {
            let avg = sums[i] / n as f32;
            avg > baseline(i) * 1.05 || avg < baseline(i) * 0.95
        })
        .map(|i| format!("{} {:.2}", GENE_TABLE[i].0, sums[i] / n as f32))
        .collect();
    let profile = if prof.is_empty() {
        "balanced starter genes".to_string()
    } else {
        prof.join(", ")
    };
    InsightFact {
        category: "SPECIES",
        headline: format!("{name} dominates with {n} of {} bots ({share:.0}%)", colony.bots.len()),
        detail: format!("Signature genes: {profile}"),
    }
}

/// Strongest Genetic Shift across generations & births.
fn drift_fact(colony: &Colony, abilities: &[AbilityRank]) -> InsightFact {
    let gens = colony.max_generation;
    let births = colony.births_total;
    // Largest |drift| ability = the strongest shift (ties -> first listed).
    let mut best: Option<(&'static str, f32)> = None;
    for a in abilities {
        let d = a
            .drift_label
            .trim_start_matches('+')
            .trim_end_matches('%')
            .parse::<f32>()
            .unwrap_or(0.0);
        if best.is_none_or(|(_, m)| d.abs() > m) {
            best = Some((a.name, d));
        }
    }
    match best {
        Some((name, d)) if d.abs() >= 1.0 => InsightFact {
            category: "DRIFT",
            headline: format!("{name} drifted {d:+.0}% since Gen 1"),
            detail: format!(
                "{gens} generations | {births} births | selection is actively reshaping the workforce"
            ),
        },
        _ => InsightFact {
            category: "DRIFT",
            headline: "Genome drift still flat".to_string(),
            detail: format!(
                "{gens} generations | {births} births | no trait has moved 1% yet"
            ),
        },
    }
}

/// Energy & Altruism survival facts.
fn energy_fact(colony: &Colony) -> InsightFact {
    let chargers = known_buildings(colony)
        .filter(|b| b.kind == Building::ChargingStation)
        .count();
    let low = colony
        .bots
        .iter()
        .filter(|b| b.kind.harvests() && b.energy < LOW_ENERGY_SEEK)
        .count();
    let stopped = colony.bots.iter().filter(|b| b.is_depleted()).count();
    InsightFact {
        category: "ENERGY",
        headline: format!(
            "{} energy shares delivered | {} natural births | {chargers} Chargers online",
            colony.energy_shares_total, colony.natural_births_total
        ),
        detail: format!(
            "{low} bots low (< {:.0}) | {stopped} stopped at 0% | starved events {}",
            LOW_ENERGY_SEEK, colony.starved_total
        ),
    }
}

/// Terrain & civil engineering impact.
fn infra_fact(colony: &Colony, stats: &WorldTerrainStats, profile: &PlanetProfile) -> InsightFact {
    let roads = known_buildings(colony)
        .filter(|b| b.kind == Building::Road)
        .count();
    let ramps = known_buildings(colony)
        .filter(|b| b.kind == Building::Ramp)
        .count();
    let tunnels = colony
        .tunnels
        .keys()
        .filter(|tile| colony.is_tile_discovered(**tile))
        .count();
    let blueprints = colony
        .blueprints
        .iter()
        .filter(|bp| colony.is_tile_discovered(bp.tile))
        .count();
    InsightFact {
        category: "INFRA",
        headline: format!(
            "{:.1}% of the land is connected | {} paved tiles | {:.0}% rugged steps",
            profile.connected_pct, profile.paved_tiles, profile.rugged_pct
        ),
        detail: format!(
            "Road {roads} | Ramp {ramps} | Tunnel {tunnels} | blueprint queue {blueprints} | {} land tiles reachable",
            stats.connected_tiles
        ),
    }
}

/// Live Survival Advice: one actionable, state-derived tip.
fn advice_fact(colony: &Colony, profile: &PlanetProfile) -> InsightFact {
    let chargers = known_buildings(colony)
        .filter(|b| b.kind == Building::ChargingStation)
        .count();
    let stopped = colony.bots.iter().filter(|b| b.is_depleted()).count();
    let wood = colony.stockpile.get(Resource::Wood);
    if stopped > 0 && chargers == 0 {
        return InsightFact {
            category: "ADVICE",
            headline: "Build a ChargingStation now".to_string(),
            detail: format!(
                "{stopped} bots stopped at 0% energy | Wood {} | a pad costs 4 Planks + 4 Bricks",
                wood
            ),
        };
    }
    if profile.connected_pct < 55.0 {
        return InsightFact {
            category: "ADVICE",
            headline: format!("Pave highways -> {:.0}% of land is still unreachable", 100.0 - profile.connected_pct),
            detail: format!(
                "{} paved tiles | Cut/Fill earthworks widen the flat plateau for free",
                profile.paved_tiles
            ),
        };
    }
    let cities = profile.cities;
    let bricks = colony.stockpile.get(Resource::StoneBrick);
    let ingots = colony.stockpile.get(Resource::IronIngot);
    if cities < crate::sim::MAX_CITIES && bricks >= 8 && ingots >= 2 {
        return InsightFact {
            category: "ADVICE",
            headline: format!("Found satellite CityHub #{cities} on a distant continent"),
            detail: "6 Planks + 8 Bricks + 2 Ingots ready | +12 bot cap and a local storage district".to_string(),
        };
    }
    InsightFact {
        category: "ADVICE",
        headline: format!("Thriving multi-city adaptation ({cities} cities)"),
        detail: format!(
            "{:.0}% land connected | {} paved | keep banking Bricks for the next hub",
            profile.connected_pct, profile.paved_tiles
        ),
    }
}

/// THE entry point: full live Survival Insights snapshot.
///
/// `stats` must come from [`compute_world_terrain_stats`] (cached by the HUD
/// on `(seed, sculpt_epoch, network_sig)`); the bot/gene/fact layers are
/// O(bots) and cheap enough to run per frame.
pub fn compute_survival_insights(
    colony: &Colony,
    stats: &WorldTerrainStats,
) -> SurvivalInsights {
    let planet = PlanetProfile::classify(stats, colony);
    let abilities = rank_abilities(colony, &planet, stats);
    let mut facts = vec![
        apex_fact(colony),
        dominant_strain_fact(colony),
        drift_fact(colony, &abilities),
        energy_fact(colony),
        infra_fact(colony, stats, &planet),
        advice_fact(colony, &planet),
    ];
    // M19: the live planetary era actively reacts in the ADVICE fact.
    if let Some(advice) = facts.last_mut() {
        advice.detail = format!(
            "{} | Era: {}: {}",
            advice.detail,
            colony.era.name(),
            colony.era.effect_summary()
        );
    }
    SurvivalInsights {
        planet,
        abilities,
        facts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::bot::BotKind;
    use crate::sim::buildings::{Blueprint, BlueprintKind, Placed};

    fn boot(seed: u64) -> Colony {
        Colony::new(seed)
    }

    fn assert_same_insights(before: &SurvivalInsights, after: &SurvivalInsights) {
        assert_eq!(format!("{before:?}"), format!("{after:?}"));
    }

    #[test]
    fn hidden_terrain_cannot_change_stats_or_insights() {
        let mut original = boot(23);
        let hidden = Face::ALL
            .iter()
            .flat_map(|&face| {
                (0..FACE_N).flat_map(move |u| {
                    (0..FACE_N).map(move |v| crate::voxel::TileCoord::new(face, u, v))
                })
            })
            .find(|&tile| {
                !original.is_tile_discovered(tile) && original.world.height(tile) >= SEA_LEVEL
            })
            .expect("test world needs a hidden land tile");
        original.discovered[hidden.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD - 1;
        let known_tiles = original
            .discovered
            .iter()
            .filter(|&&value| value >= crate::sim::DISCOVERED_KNOWN_THRESHOLD)
            .count();
        let before_stats = compute_world_terrain_stats(&original.world, &original);
        let before = compute_survival_insights(&original, &before_stats);

        let mut changed = original.clone();
        changed.world.set_height(hidden, SEA_LEVEL - 1);
        changed.world.overlay.insert(hidden, Block::Sand);
        let after_stats = compute_world_terrain_stats(&changed.world, &changed);
        let after = compute_survival_insights(&changed, &after_stats);

        assert_eq!(before_stats, after_stats);
        assert_same_insights(&before, &after);
        assert_eq!(before_stats.total_tiles, known_tiles);
    }

    #[test]
    fn hidden_buildings_and_infrastructure_cannot_change_stats_or_insights() {
        let original = boot(31);
        let tiles: Vec<_> = (0..6)
            .map(|offset| crate::voxel::step_tile(original.core_tile, 30, offset))
            .collect();
        assert!(tiles.iter().all(|&tile| !original.is_tile_discovered(tile)));
        let before_stats = compute_world_terrain_stats(&original.world, &original);
        let before = compute_survival_insights(&original, &before_stats);

        let mut changed = original.clone();
        for (kind, tile) in [
            (Building::Road, tiles[0]),
            (Building::Ramp, tiles[1]),
            (Building::CityHub, tiles[2]),
            (Building::ChargingStation, tiles[3]),
        ] {
            changed.buildings.push(Placed { kind, tile });
        }
        changed.road_decks.insert(tiles[0], 7);
        changed.tunnels.insert(tiles[4], 5);
        changed.blueprints.push(Blueprint {
            tile: tiles[5],
            kind: BlueprintKind::Build {
                kind: Building::ChargingStation,
            },
            progress: 1.0,
        });
        let after_stats = compute_world_terrain_stats(&changed.world, &changed);
        let after = compute_survival_insights(&changed, &after_stats);

        assert_eq!(before_stats, after_stats);
        assert_same_insights(&before, &after);
    }

    #[test]
    fn hidden_city_hub_cannot_change_known_tile_reachability() {
        let mut original = boot(47);
        original.world.heights.fill(SEA_LEVEL - 1);
        let hidden_hub = crate::voxel::step_tile(original.core_tile, 3, 0);
        let known_beyond = crate::voxel::step_tile(original.core_tile, 4, 0);
        for tile in [original.core_tile, hidden_hub, known_beyond] {
            original.world.set_height(tile, SEA_LEVEL);
        }
        original.discovered.fill(0);
        original.discovered[original.core_tile.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        original.discovered[known_beyond.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        original.sync_reachable();
        let before_stats = compute_world_terrain_stats(&original.world, &original);

        let mut changed = original.clone();
        changed.buildings.push(Placed {
            kind: Building::CityHub,
            tile: hidden_hub,
        });
        changed.sync_reachable();
        let after_stats = compute_world_terrain_stats(&changed.world, &changed);

        assert!(changed.is_reachable(known_beyond));
        assert_eq!(before_stats.connected_tiles, after_stats.connected_tiles);
    }

    #[test]
    fn planet_profile_percentages_are_valid_and_bounded() {
        for seed in [1u64, 7, 42] {
            let c = boot(seed);
            let stats = compute_world_terrain_stats(&c.world, &c);
            let known_tiles = c
                .discovered
                .iter()
                .filter(|&&value| value >= crate::sim::DISCOVERED_KNOWN_THRESHOLD)
                .count();
            assert_eq!(stats.total_tiles, known_tiles);
            assert!(stats.ocean_tiles + stats.land_tiles == stats.total_tiles);
            assert!(stats.flat_grass_tiles <= stats.land_tiles);
            assert!(stats.harsh_tiles <= stats.land_tiles);
            assert!(stats.rugged_tiles <= stats.land_tiles);
            let p = PlanetProfile::classify(&stats, &c);
            for v in [
                p.ocean_pct,
                p.flat_grass_pct,
                p.harsh_terrain_pct,
                p.rugged_pct,
                p.connected_pct,
            ] {
                assert!(v.is_finite() && (0.0..=100.0).contains(&v), "{seed}: {v}");
            }
            assert!(
                [
                    "Oceanic Archipelago",
                    "Alpine Ridge World",
                    "Arid Frontier",
                    "Verdant Steppe",
                    "Balanced Terran Cradle"
                ]
                .contains(&p.archetype)
            );
            assert!(p.summary.is_ascii() && !p.summary.is_empty());
        }
    }

    #[test]
    fn abilities_ranked_descending_with_all_seven_genes() {
        let c = boot(11);
        let stats = compute_world_terrain_stats(&c.world, &c);
        let ins = compute_survival_insights(&c, &stats);
        assert_eq!(ins.abilities.len(), 7);
        let names: Vec<&str> = ins.abilities.iter().map(|a| a.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names.len(), 7);
        for g in GENE_TABLE.iter() {
            assert!(sorted.contains(&g.0), "missing gene {}", g.0);
        }
        assert_eq!(ins.abilities[0].rank, 1);
        assert_eq!(ins.abilities[6].rank, 7);
        for w in ins.abilities.windows(2) {
            assert!(w[0].score >= w[1].score, "{:?}", w);
        }
        for a in &ins.abilities {
            assert!((0.0..=100.0).contains(&a.score), "{a:?}");
            assert!(a.verdict.is_ascii() && !a.verdict.is_empty());
            assert!(!a.pop_avg_label.is_empty() && !a.elite_avg_label.is_empty());
            assert!(!a.drift_label.is_empty());
        }
    }

    #[test]
    fn elite_gene_pressure_boosts_corresponding_ability_rank() {
        let mut c = boot(11);
        // Seed the Hall of Fame + living crew with road-affinity / speed
        // elites: the engine must see the edge and report it.
        let elite_genome = |speed: f32, road: f32| BotGenome {
            speed,
            mining_power: 1.0,
            strength: 1.0,
            longevity: 1.0,
            road_affinity: road,
            roam_range: 1.0,
            ore_bias: 0.5,
            strain_hue: 0.0,
        };
        for i in 0..4 {
            c.gene_pool.push((100.0 + i as f32, 3, elite_genome(1.6, 1.0)));
        }
        let stats = compute_world_terrain_stats(&c.world, &c);
        let ins = compute_survival_insights(&c, &stats);
        let road = ins.abilities.iter().find(|a| a.short_tag == "ROAD").unwrap();
        let spd = ins.abilities.iter().find(|a| a.short_tag == "SPD").unwrap();
        assert!(road.elite_avg > road.pop_avg, "{road:?}");
        assert!(spd.elite_avg > spd.pop_avg, "{spd:?}");
        assert!(road.elite_avg_label.ends_with('%'));
        assert!(spd.elite_avg_label.ends_with('x'));
        // The elite edge must lift them above the neutral baseline ability.
        let ore = ins.abilities.iter().find(|a| a.short_tag == "ORE").unwrap();
        assert!(road.score > ore.score || spd.score > ore.score, "{ins:?}");
    }

    #[test]
    fn facts_populate_cleanly_at_boot_and_midgame() {
        let mut c = boot(7);
        let stats0 = compute_world_terrain_stats(&c.world, &c);
        let ins0 = compute_survival_insights(&c, &stats0);
        assert_eq!(ins0.facts.len(), 6);
        let cats: Vec<&str> = ins0.facts.iter().map(|f| f.category).collect();
        assert_eq!(
            cats,
            vec!["APEX", "SPECIES", "DRIFT", "ENERGY", "INFRA", "ADVICE"]
        );
        for f in &ins0.facts {
            assert!(f.headline.is_ascii() && !f.headline.is_empty(), "{f:?}");
            assert!(f.detail.is_ascii() && !f.detail.is_empty(), "{f:?}");
        }
        assert!(ins0.facts[0].headline.contains("apex survivor"));
        // Mid-game: ticks + a built Charger + a live bot => facts stay clean.
        for _ in 0..400 {
            c.tick();
        }
        let charger_tile = crate::voxel::step_tile(c.core_tile, 3, 3);
        c.stockpile.add(Resource::Planks, 20);
        c.stockpile.add(Resource::StoneBrick, 20);
        c.try_place(Building::ChargingStation, charger_tile);
        let stats1 = compute_world_terrain_stats(&c.world, &c);
        let ins1 = compute_survival_insights(&c, &stats1);
        assert_eq!(ins1.facts.len(), 6);
        for f in &ins1.facts {
            assert!(f.headline.is_ascii() && !f.headline.is_empty());
        }
        assert!(ins1.facts[4].detail.contains("Tunnel"));
        let _ = BotKind::Miner;
    }
}