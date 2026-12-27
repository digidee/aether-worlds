//! M19 SAVE / LOAD: full-fidelity JSON snapshots of the planet + colony.
//!
//! [`ColonySnapshot`] captures the COMPLETE live state — exact terrain
//! heights (24,576 bytes, 100% exact), player overlay, surface nodes,
//! stockpile / tools / tech, buildings, bots + genomes, evolution state,
//! road decks, tunnel floors, blueprints, the live planetary era, the
//! Rally banner and the favored lineage. [`save_colony`] writes pretty
//! JSON atomically (tmp + rename); [`load_colony`] reconstructs the
//! `World` + `Colony`, syncs the reachable mask and marks every chunk
//! dirty so the renderer re-meshes cleanly.

// M19 Pass A: the save API + snapshot are consumed by the roundtrip test
// now and by the god-game HUD / autosave wiring in Pass B.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sim::bot::Bot;
use crate::sim::buildings::{Blueprint, Placed};
use crate::sim::economy::Stockpile;
use crate::sim::tools::ToolInventory;
use crate::sim::{Colony, HoverDrone, EvoSample, PlanetRecord, SelectionPressure, WorldEra};
use crate::sim::tech::TechTree;
use crate::voxel::{BiomeLandmark, FACE_TILES, PlanetTheme, TileCoord, World, block::Block};

/// Snapshot schema version (bump on breaking layout changes).
pub const SNAPSHOT_VERSION: u32 = 1;

/// Default save location (relative to the process working directory).
pub fn default_save_path() -> PathBuf {
    PathBuf::from("saves/colony_save.json")
}

#[derive(Clone, Debug)]
pub struct SaveSlotSummary {
    pub slot: u8,
    pub planet_index: u32,
    pub theme: PlanetTheme,
    pub day: u32,
    pub bots: usize,
    pub dyson_nodes: u32,
    pub seed: u64,
}

pub fn slot_save_path(slot: u8) -> PathBuf {
    default_save_path()
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(format!("slot_{slot}.json"))
}

pub fn inspect_save_slot_path(path: &Path, slot: u8) -> Option<SaveSlotSummary> {
    let json = std::fs::read_to_string(path).ok()?;
    let snap: ColonySnapshot = serde_json::from_str(&json).ok()?;
    Some(SaveSlotSummary {
        slot,
        planet_index: snap.planet_index,
        theme: snap.theme,
        day: (snap.sim_seconds as u64 / Colony::DAY_SECONDS + 1) as u32,
        bots: snap.bots.len(),
        dyson_nodes: snap.dyson_nodes,
        seed: snap.seed,
    })
}

pub fn inspect_save_slot(slot: u8) -> Option<SaveSlotSummary> {
    inspect_save_slot_path(&slot_save_path(slot), slot)
}

pub fn dynasty_planet_save_path(planet_id: usize) -> PathBuf {
    default_save_path()
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join("dynasty")
        .join(format!("planet_{planet_id}.json"))
}

pub fn save_dynasty_planet(colony: &Colony, planet_id: usize) -> Result<PathBuf, String> {
    let path = dynasty_planet_save_path(planet_id);
    save_colony(colony, &path)?;
    Ok(path)
}

pub fn load_dynasty_planet(planet_id: usize) -> Result<Colony, String> {
    load_colony(&dynasty_planet_save_path(planet_id))
}

/// FULL live colony + planet state (see module docs). Terrain is stored
/// EXACTLY (heights / overlay / nodes) — no regeneration drift.
#[derive(Serialize, Deserialize)]
pub struct ColonySnapshot {
    pub version: u32,
    pub seed: u64,
    /// Exact per-tile terrain heights (6 x 64 x 64 = 24,576 bytes).
    pub heights: Vec<u8>,
    /// Fog-of-war visibility; missing in legacy snapshots means fully revealed.
    #[serde(default)]
    pub discovered: Vec<u8>,
    #[serde(default)]
    pub explored_faces_rewarded: u8,
    #[serde(default)]
    pub discovered_landmarks_mask: u32,
    #[serde(default)]
    pub landmarks: Vec<BiomeLandmark>,
    #[serde(default)]
    pub explored_milestones_rewarded: u8,
    /// Player-painted surface overlay (Add tool causeways etc.).
    pub overlay: Vec<(TileCoord, Block)>,
    /// Surface resource nodes (trees / boulders / seams / crystals).
    pub nodes: Vec<crate::voxel::SurfaceNode>,
    #[serde(default)]
    pub underground_overrides: Vec<((TileCoord, u8), crate::voxel::UndergroundCell)>,
    pub stockpile: Stockpile,
    pub tools: ToolInventory,
    pub tech: TechTree,
    pub buildings: Vec<Placed>,
    pub bots: Vec<Bot>,
    #[serde(default)]
    pub hover_drones: Vec<HoverDrone>,
    pub sculpt_epoch: u64,
    pub mined_total: u32,
    #[serde(default)]
    pub last_stone_mine_tick: u64,
    #[serde(default)]
    pub last_iron_mine_tick: u64,
    #[serde(default)]
    pub quest_step: usize,
    pub tick_count: u64,
    pub sim_seconds: f64,
    pub core_tile: TileCoord,
    // ---- evolution state ----
    pub next_bot_id: u32,
    pub births_total: u32,
    pub deaths_total: u32,
    pub max_generation: u32,
    pub gene_pool: Vec<(f32, u32, crate::sim::bot::BotGenome)>,
    pub starved_total: u32,
    pub natural_births_total: u32,
    pub energy_shares_total: u32,
    pub evo_history: Vec<EvoSample>,
    // ---- civil engineering ----
    pub road_decks: Vec<(TileCoord, u8)>,
    pub tunnels: Vec<(TileCoord, u8)>,
    pub blueprints: Vec<Blueprint>,
    #[serde(default)]
    pub dig_orders: Vec<crate::sim::buildings::DigOrder>,
    #[serde(default)]
    pub core_tunnels: Vec<crate::sim::buildings::CoreTunnel>,
    // ---- M19 planetary eras + god-game controls ----
    pub era: WorldEra,
    pub era_ticks: u64,
    pub rally_tile: Option<TileCoord>,
    pub favored_species: Option<String>,
    #[serde(default)]
    pub custom_strain_names: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub city_names: Vec<(TileCoord, String)>,
    #[serde(default)]
    pub selection_pressure: SelectionPressure,
    // ---- M21 space program (Age V) ----
    #[serde(default)]
    pub starship_stage: u8,
    #[serde(default)]
    pub recon_satellites: u8,
    #[serde(default)]
    pub starship_launched: bool,
    #[serde(default)]
    pub starship_crew: Vec<(crate::sim::bot::BotGenome, u32, String)>,
    #[serde(default)]
    pub launch_day: Option<u64>,
    #[serde(default)]
    pub launch_civ_score: Option<u64>,
    // ---- M22 cross-planet expedition ----
    #[serde(default)]
    pub theme: PlanetTheme,
    #[serde(default = "default_planet_index")]
    pub planet_index: u32,
    #[serde(default)]
    pub dynasty: crate::sim::DynastyRecord,
    #[serde(default)]
    pub conquered_biomes: Vec<PlanetTheme>,
    #[serde(default)]
    pub planet_history: Vec<PlanetRecord>,
    #[serde(default)]
    pub dyson_nodes: u32,
    #[serde(default)]
    pub orbital_megastructures: u8,
    #[serde(default)]
    pub exotics: [u32; 5],
    #[serde(default = "default_sector_index")]
    pub sector_index: u32,
    #[serde(default)]
    pub warp_gate_built: bool,
    #[serde(default)]
    pub achievements_mask: u32,
}

/// M22: legacy snapshots (pre-expedition) boot at Planet #1.
fn default_planet_index() -> u32 {
    1
}

/// M45: legacy snapshots boot in the original star sector.
fn default_sector_index() -> u32 {
    1
}

impl ColonySnapshot {
    /// Capture the complete live state.
    pub fn capture(colony: &Colony) -> Self {
        Self {
            version: SNAPSHOT_VERSION,
            seed: colony.seed,
            heights: colony.world.heights.clone(),
            discovered: colony.discovered.clone(),
            explored_faces_rewarded: colony.explored_faces_rewarded,
            discovered_landmarks_mask: colony.discovered_landmarks_mask,
            landmarks: colony.world.landmarks.clone(),
            explored_milestones_rewarded: colony.explored_milestones_rewarded,
            overlay: colony.world.overlay.iter().map(|(&t, &b)| (t, b)).collect(),
            nodes: colony.world.nodes.clone(),
            underground_overrides: {
                let mut overrides: Vec<_> = colony
                    .world
                    .underground
                    .overrides
                    .iter()
                    .map(|(&key, &cell)| (key, cell))
                    .collect();
                overrides.sort_by_key(|&((tile, depth), _)| (tile, depth));
                overrides
            },
            stockpile: colony.stockpile.clone(),
            tools: colony.tools.clone(),
            tech: colony.tech.clone(),
            buildings: colony.buildings.clone(),
            bots: colony.bots.clone(),
            hover_drones: colony.hover_drones.clone(),
            sculpt_epoch: colony.sculpt_epoch,
            mined_total: colony.mined_total,
            last_stone_mine_tick: colony.last_stone_mine_tick,
            last_iron_mine_tick: colony.last_iron_mine_tick,
            quest_step: colony.quest_step,
            tick_count: colony.tick_count,
            sim_seconds: colony.sim_seconds,
            core_tile: colony.core_tile,
            next_bot_id: colony.next_bot_id,
            births_total: colony.births_total,
            deaths_total: colony.deaths_total,
            max_generation: colony.max_generation,
            gene_pool: colony.gene_pool.clone(),
            starved_total: colony.starved_total,
            natural_births_total: colony.natural_births_total,
            energy_shares_total: colony.energy_shares_total,
            evo_history: colony.evo_history.clone(),
            road_decks: colony
                .road_decks
                .iter()
                .map(|(&t, &h)| (t, h))
                .collect(),
            tunnels: colony.tunnels.iter().map(|(&t, &h)| (t, h)).collect(),
            blueprints: colony.blueprints.clone(),
            dig_orders: colony.dig_orders.clone(),
            core_tunnels: colony.core_tunnels.clone(),
            era: colony.era,
            era_ticks: colony.era_ticks,
            rally_tile: colony.rally_tile,
            favored_species: colony.favored_species.clone(),
            custom_strain_names: colony.custom_strain_names.clone(),
            city_names: colony
                .city_names
                .iter()
                .map(|(&hub, name)| (hub, name.clone()))
                .collect(),
            selection_pressure: colony.selection_pressure,
            starship_stage: colony.starship_stage,
            recon_satellites: colony.recon_satellites,
            starship_launched: colony.starship_launched,
            starship_crew: colony.starship_crew.clone(),
            launch_day: colony.launch_day,
            launch_civ_score: colony.launch_civ_score,
            theme: colony.world.theme,
            planet_index: colony.planet_index,
            dynasty: colony.dynasty.clone(),
            conquered_biomes: colony.conquered_biomes.clone(),
            planet_history: colony.planet_history.clone(),
            dyson_nodes: colony.dyson_nodes,
            orbital_megastructures: colony.orbital_megastructures,
            exotics: colony.exotics,
            sector_index: colony.sector_index,
            warp_gate_built: colony.warp_gate_built,
            achievements_mask: colony.achievements_mask,
        }
    }
}

/// Serialize + write the colony snapshot as pretty JSON (atomic: write to
/// `<path>.tmp` then rename). Parent directories are created on demand.
pub fn save_colony(colony: &Colony, path: &Path) -> Result<(), String> {
    let snap = ColonySnapshot::capture(colony);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&snap).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Sidecar save path for the full star-system state paired with a colony.
pub fn galaxy_path_for(colony_path: &Path) -> std::path::PathBuf {
    if colony_path.extension().is_some_and(|extension| extension == "json") {
        colony_path.with_extension("galaxy.json")
    } else {
        let mut path = colony_path.as_os_str().to_os_string();
        path.push(".galaxy.json");
        path.into()
    }
}

/// Atomically persist the complete interstellar system beside a colony save.
pub fn save_galaxy_system(
    system: &crate::render::galaxy::GalaxySystem,
    colony_path: &Path,
) -> Result<(), String> {
    let path = galaxy_path_for(colony_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(system).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("galaxy.json.tmp");
    std::fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_galaxy_system(
    colony_path: &Path,
) -> Result<crate::render::galaxy::GalaxySystem, String> {
    let path = galaxy_path_for(colony_path);
    let json =
        std::fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&json).map_err(|e| format!("parse {}: {e}", path.display()))
}

/// Read a snapshot + reconstruct the `World` and `Colony` EXACTLY:
/// terrain heights / overlay / nodes are restored byte-for-byte, the
/// reachable mask is re-synced and every chunk is marked dirty so the
/// renderer re-meshes the loaded planet cleanly.
pub fn load_colony(path: &Path) -> Result<Colony, String> {
    let json =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let snap: ColonySnapshot =
        serde_json::from_str(&json).map_err(|e| format!("parse {}: {e}", path.display()))?;
    if snap.version != SNAPSHOT_VERSION {
        return Err(format!(
            "snapshot version {} != supported {SNAPSHOT_VERSION}",
            snap.version
        ));
    }
    let discovered = if snap.discovered.len() == 6 * FACE_TILES {
        snap.discovered.clone()
    } else {
        // Pre-fog saves did not track exploration; keep those worlds visible.
        vec![255u8; 6 * FACE_TILES]
    };
    let fog_epoch = discovered.iter().fold(0u64, |hash, &value| {
        hash.wrapping_mul(31).wrapping_add(value as u64)
    });
    let mut world = World::new(snap.seed);
    world.theme = snap.theme;
    if snap.heights.len() != 6 * crate::voxel::FACE_TILES {
        return Err(format!(
            "heights len {} != {}",
            snap.heights.len(),
            6 * crate::voxel::FACE_TILES
        ));
    }
    world.heights = snap.heights;
    world.sync_solid_from_heights();
    world.overlay = snap.overlay.into_iter().collect();
    world.nodes = snap.nodes;
    world.landmarks = snap.landmarks;
    world.underground.overrides = snap.underground_overrides.into_iter().collect();
    // Full remesh on load (renderer re-meshes every chunk).
    world.mark_all_dirty();
    let mut col = Colony {
        world,
        discovered,
        fog_dirty: true,
        fog_frontier_cache: Vec::new(),
        fog_frontier_dirty: true,
        fog_epoch,
        explored_faces_rewarded: snap.explored_faces_rewarded,
        discovered_landmarks_mask: snap.discovered_landmarks_mask,
        explored_milestones_rewarded: snap.explored_milestones_rewarded,
        seed: snap.seed,
        stockpile: snap.stockpile,
        tools: snap.tools,
        tech: snap.tech,
        buildings: snap.buildings,
        bots: snap.bots,
        hover_drones: snap.hover_drones,
        sculpt_epoch: snap.sculpt_epoch,
        mined_total: snap.mined_total,
        last_mine_tick: snap.tick_count,
        last_stone_mine_tick: snap.last_stone_mine_tick,
        last_iron_mine_tick: snap.last_iron_mine_tick,
        wood_chopped_total: 0,
        mineral_mined_total: 0,
        hammer_taps_total: 0,
        blueprint_idle_ticks: std::collections::HashMap::new(),
        last_harvest: None,
        tick_count: snap.tick_count,
        quest_step: snap.quest_step,
        sim_seconds: snap.sim_seconds,
        core_tile: snap.core_tile,
        next_bot_id: snap.next_bot_id,
        births_total: snap.births_total,
        deaths_total: snap.deaths_total,
        max_generation: snap.max_generation,
        gene_pool: snap.gene_pool,
        starved_total: snap.starved_total,
        natural_births_total: snap.natural_births_total,
        energy_shares_total: snap.energy_shares_total,
        last_energy_share: None,
        evo_history: snap.evo_history,
        road_decks: snap.road_decks.into_iter().collect(),
        tunnels: snap.tunnels.into_iter().collect(),
        blueprints: snap.blueprints,
        dig_orders: snap.dig_orders,
        core_tunnels: snap.core_tunnels,
        filled_tiles: std::collections::HashSet::new(),
        era: snap.era,
        era_ticks: snap.era_ticks,
        rally_tile: snap.rally_tile,
        favored_species: snap.favored_species,
        custom_strain_names: snap.custom_strain_names,
        city_names: snap.city_names.into_iter().collect(),
        selection_pressure: snap.selection_pressure,
        // Per-tick FX state + counters start fresh on load.
        energy_arcs: Vec::new(),
        sawmill_runs: 0,
        stonecutter_runs: 0,
        smelter_runs: 0,
        refinery_runs: 0,
        reachable: Vec::new(),
        reachable_sig: (u64::MAX, usize::MAX, usize::MAX, usize::MAX),
        // M21 space program state survives the roundtrip; the Pass B
        // launch animation re-arms from zero on a loaded launched colony.
        starship_stage: snap.starship_stage,
        recon_satellites: snap.recon_satellites,
        starship_launched: snap.starship_launched,
        launch_anim: if snap.starship_launched { Some(0.0) } else { None },
        starship_crew: snap.starship_crew,
        launch_day: snap.launch_day,
        launch_civ_score: snap.launch_civ_score,
        planet_index: snap.planet_index,
        dynasty: snap.dynasty,
        conquered_biomes: snap.conquered_biomes,
        planet_history: snap.planet_history,
        dyson_nodes: snap.dyson_nodes,
        orbital_megastructures: snap.orbital_megastructures,
        exotics: snap.exotics,
        sector_index: snap.sector_index,
        warp_gate_built: snap.warp_gate_built,
        achievements_mask: snap.achievements_mask,
        god_power_ready_tick: [0; 5],
        god_vfx: Vec::new(),
        // M30 orbital deliveries are transient and never serialized.
        drop_pods: Vec::new(),
        meteors: Vec::new(),
        celebrations: Vec::new(),
        active_dilemma: None,
        meteor_impacts_total: 0,
        // M37 discovery banners are transient and never serialized.
        discovery_toasts: Vec::new(),
    };
    if col.has_deep_core_boring() {
        col.tools.unlock_tier(crate::sim::tools::TIER4);
    }
    // Version 1 stores heights and tunnel floors, not occupancy bits. Rebuild
    // the same deterministic 3D cavities without changing the save schema.
    let tunnel_floors: Vec<(crate::voxel::TileCoord, u8)> = col
        .tunnels
        .iter()
        .map(|(&tile, &floor_h)| {
            let floor_h = floor_h
                .clamp(1, crate::voxel::MAX_H)
                .min(col.world.height(tile));
            (tile, floor_h)
        })
        .collect();
    for (tile, floor_h) in tunnel_floors {
        col.world.carve_tunnel(tile, floor_h);
        col.tunnels.insert(tile, floor_h);
    }
    col.sync_reachable();
    crate::sim::quests::advance(&mut col);
    // M22 Pass B: loaded bots are settled — re-anchor the visual glide at
    // their saved tile so nothing slides across the planet on load.
    for b in &mut col.bots {
        b.prev_tile = b.tile;
        b.prev_depth = b.depth;
        b.step_t = 1.0;
    }
    Ok(col)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::buildings::{Blueprint, BlueprintKind, Building};
    use crate::sim::bot::BotGenome;
    use crate::sim::economy::Resource;
    use crate::voxel::Face;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aether_m19_save_{tag}_{}.json", std::process::id()))
    }

    #[test]
    fn galaxy_system_save_load_roundtrip() {
        let mut sys = crate::render::galaxy::GalaxySystem::generate(
            45,
            PlanetTheme::Terran,
            &[PlanetTheme::Terran],
        );
        sys.planets[1].surveyed = true;
        sys.star_name = "Lyra Forge".to_string();
        let scratch = temp_path("m45_gal");
        save_galaxy_system(&sys, &scratch).expect("save galaxy");
        let loaded = load_galaxy_system(&scratch).expect("load galaxy");
        assert_eq!(loaded.star_name, "Lyra Forge");
        assert_eq!(loaded.planets.len(), sys.planets.len());
        assert!(loaded.planets[1].surveyed);
        let _ = std::fs::remove_file(galaxy_path_for(&scratch));
    }

    #[test]
    fn save_and_load_colony_roundtrip_preserves_full_state() {
        let mut c = Colony::new(42);
        c.achievements_mask = 0b101;
        // Exercise the sim so evolution history + counters are non-trivial.
        for _ in 0..200 {
            c.tick();
        }
        c.last_stone_mine_tick = 123;
        // Stockpile + buildings + roads + tunnels + blueprints.
        c.stockpile.add(Resource::Planks, 30);
        c.stockpile.add(Resource::StoneBrick, 30);
        c.stockpile.add(Resource::Wood, 10);
        c.try_place(Building::ChargingStation, crate::voxel::step_tile(c.core_tile, 3, 3));
        let road_tile = crate::voxel::step_tile(c.core_tile, 4, 0);
        c.road_decks.insert(road_tile, 7);
        c.buildings.push(Placed {
            kind: Building::Road,
            tile: road_tile,
        });
        let tunnel_tile = crate::voxel::step_tile(c.core_tile, -4, 0);
        c.world.carve_tunnel(tunnel_tile, 6);
        c.tunnels.insert(tunnel_tile, 6);
        c.blueprints.push(Blueprint {
            tile: crate::voxel::step_tile(c.core_tile, 5, 1),
            kind: BlueprintKind::Road { deck_h: 7 },
            progress: 0.5,
        });
        // M19 state: era, rally banner, favored lineage.
        c.era = WorldEra::BloomRain;
        c.era_ticks = 777;
        let rally = crate::voxel::step_tile(c.core_tile, 9, 9);
        c.set_rally(Some(rally));
        c.toggle_favor_species("Driller");
        // M21 space-program state: stage 3 of 4 + a snapped champion crew.
        c.starship_stage = 3;
        c.starship_crew = vec![(BotGenome::random_starter(5, 7), 7, "Driller".to_string())];
        c.launch_day = Some(3);
        c.launch_civ_score = Some(12_345);
        // Snapshot -> save -> load.
        let path = temp_path("roundtrip");
        save_colony(&c, &path).expect("save");
        let mut loaded = load_colony(&path).expect("load");
        let _ = std::fs::remove_file(&path);

        // Terrain: exact heights + nodes + overlay.
        assert_eq!(loaded.world.heights, c.world.heights, "terrain heights");
        assert_eq!(loaded.world.nodes.len(), c.world.nodes.len(), "nodes");
        for (a, b) in loaded.world.nodes.iter().zip(c.world.nodes.iter()) {
            assert_eq!(a.tile, b.tile);
            assert_eq!(a.kind, b.kind);
        }
        assert_eq!(loaded.world.overlay.len(), c.world.overlay.len(), "overlay");
        // Colony scalars.
        assert_eq!(loaded.seed, c.seed);
        assert_eq!(loaded.achievements_mask, c.achievements_mask);
        assert_eq!(loaded.tick_count, c.tick_count, "tick_count");
        assert_eq!(loaded.sim_seconds, c.sim_seconds);
        assert_eq!(loaded.sculpt_epoch, c.sculpt_epoch);
        assert_eq!(loaded.mined_total, c.mined_total);
        assert_eq!(loaded.last_stone_mine_tick, c.last_stone_mine_tick);
        assert_eq!(loaded.quest_step, c.quest_step);
        assert_eq!(loaded.core_tile, c.core_tile);
        assert_eq!(loaded.next_bot_id, c.next_bot_id);
        assert_eq!(loaded.births_total, c.births_total);
        assert_eq!(loaded.deaths_total, c.deaths_total);
        assert_eq!(loaded.max_generation, c.max_generation);
        assert_eq!(loaded.starved_total, c.starved_total);
        assert_eq!(loaded.natural_births_total, c.natural_births_total);
        assert_eq!(loaded.energy_shares_total, c.energy_shares_total);
        // Economy / tech / tools (compare against the LIVE colony — the
        // 200-tick run + station placement move real numbers).
        assert_eq!(
            loaded.stockpile.get(Resource::Planks),
            c.stockpile.get(Resource::Planks)
        );
        assert_eq!(loaded.stockpile.get(Resource::StoneBrick), c.stockpile.get(Resource::StoneBrick));
        assert_eq!(loaded.tools, c.tools);
        assert_eq!(loaded.tech.researched, c.tech.researched);
        assert_eq!(loaded.tech.progress, c.tech.progress);
        // Bots + genomes (full fidelity).
        assert_eq!(loaded.bots.len(), c.bots.len(), "bot count");
        for (a, b) in loaded.bots.iter().zip(c.bots.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.tile, b.tile);
            assert_eq!(a.generation, b.generation);
            assert_eq!(a.energy, b.energy);
            assert_eq!(a.genome.species_name(), b.genome.species_name());
            assert!((a.genome.speed - b.genome.speed).abs() < 1e-6);
            assert!((a.genome.mining_power - b.genome.mining_power).abs() < 1e-6);
            assert!((a.genome.longevity - b.genome.longevity).abs() < 1e-6);
            assert!((a.genome.strain_hue - b.genome.strain_hue).abs() < 1e-6);
        }
        // Hall of Fame + evolution history.
        assert_eq!(loaded.gene_pool.len(), c.gene_pool.len());
        for (a, b) in loaded.gene_pool.iter().zip(c.gene_pool.iter()) {
            assert!((a.0 - b.0).abs() < 1e-6);
            assert_eq!(a.1, b.1);
            assert_eq!(a.2.species_name(), b.2.species_name());
        }
        assert_eq!(loaded.evo_history.len(), c.evo_history.len());
        // Buildings / roads / tunnels / blueprints.
        assert_eq!(loaded.buildings.len(), c.buildings.len());
        assert!(loaded
            .buildings
            .iter()
            .any(|b| b.kind == Building::ChargingStation));
        assert_eq!(loaded.road_decks.get(&road_tile), Some(&7u8), "road deck");
        assert_eq!(loaded.tunnels.get(&tunnel_tile), Some(&6u8), "tunnel floor");
        assert_eq!(loaded.blueprints.len(), c.blueprints.len());
        assert_eq!(loaded.blueprints[0].kind, BlueprintKind::Road { deck_h: 7 });
        assert!((loaded.blueprints[0].progress - 0.5).abs() < 1e-6);
        // M19 god-game + era state.
        assert_eq!(loaded.era, WorldEra::BloomRain);
        assert_eq!(loaded.era_ticks, 777);
        assert_eq!(loaded.rally_tile, Some(rally));
        assert_eq!(loaded.favored_species.as_deref(), Some("Driller"));
        // M21 space-program state.
        assert_eq!(loaded.starship_stage, 3);
        assert!(!loaded.starship_launched);
        assert_eq!(loaded.launch_anim, None);
        assert_eq!(loaded.starship_crew.len(), 1);
        assert_eq!(loaded.starship_crew[0].1, 7);
        assert_eq!(loaded.starship_crew[0].2, "Driller");
        assert_eq!(loaded.launch_day, Some(3));
        assert_eq!(loaded.launch_civ_score, Some(12_345));
        // Loaded colony is fully functional: reachable mask synced + sim runs.
        assert!(!loaded.reachable.is_empty(), "reachable synced on load");
        loaded.tick();
        assert_eq!(loaded.tick_count, c.tick_count + 1);
        // Version + default path sanity.
        assert_eq!(SNAPSHOT_VERSION, 1);
        assert_eq!(default_save_path(), PathBuf::from("saves/colony_save.json"));
        let _ = Face::PosY;
        let _ = BotGenome::random_starter(1, 0);
    }

    #[test]
    fn deep_mining_state_roundtrips() {
        let mut c = Colony::new(1234);
        let excavated = (c.core_tile, 3);
        let lanterned = (crate::voxel::step_tile(c.core_tile, 1, 0), 6);
        c.world.underground.overrides.insert(
            excavated,
            crate::voxel::UndergroundCell::Excavated { lantern: false },
        );
        c.world.underground.overrides.insert(
            lanterned,
            crate::voxel::UndergroundCell::Excavated { lantern: true },
        );
        c.stockpile
            .add_deep(crate::sim::economy::DeepMineral::Uranium, 17);
        c.tech.researched.push(crate::sim::tech::Tech::DeepCoreBoring);
        c.tools.unlock_tier(crate::sim::tools::TIER4);

        let path = temp_path("deep_mining_roundtrip");
        save_colony(&c, &path).expect("save deep mining state");
        let loaded = load_colony(&path).expect("load deep mining state");
        let _ = std::fs::remove_file(path);

        assert_eq!(loaded.world.underground.overrides, c.world.underground.overrides);
        assert_eq!(loaded.world.underground_cell(excavated.0, excavated.1),
            crate::voxel::UndergroundCell::Excavated { lantern: false });
        assert_eq!(loaded.world.underground_cell(lanterned.0, lanterned.1),
            crate::voxel::UndergroundCell::Excavated { lantern: true });
        assert_eq!(loaded.stockpile.get_deep(crate::sim::economy::DeepMineral::Uranium), 17);
        assert_eq!(loaded.tools.unlocked, crate::sim::tools::TIER4);
        assert!(loaded.tech.researched.contains(&crate::sim::tech::Tech::DeepCoreBoring));
    }

    #[test]
    fn legacy_deep_mining_fields_default_without_changing_strata() {
        let c = Colony::new(5678);
        let expected = World::new(c.seed);
        let mut json = serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        let object = json.as_object_mut().expect("snapshot object");
        object.remove("underground_overrides");
        json["stockpile"]
            .as_object_mut()
            .expect("stockpile object")
            .remove("deep_minerals");

        let path = temp_path("legacy_deep_mining");
        std::fs::write(&path, serde_json::to_vec(&json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let loaded = load_colony(&path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(path);

        assert!(loaded.world.underground.overrides.is_empty());
        assert!(loaded.stockpile.deep_minerals.is_empty());
        for mineral in crate::sim::economy::DeepMineral::ALL {
            assert_eq!(loaded.stockpile.get_deep(mineral), 0);
        }
        for depth in [1, 3, 6] {
            assert_eq!(
                loaded.world.underground_cell(c.core_tile, depth),
                expected.underground_cell(c.core_tile, depth)
            );
        }
    }

    #[test]
    fn inspect_save_slot_path_roundtrip() {
        let mut colony = Colony::new(99);
        colony.planet_index = 7;
        colony.world.theme = PlanetTheme::VolcanicIron;
        colony.sim_seconds = 3.0 * Colony::DAY_SECONDS as f64;
        colony.dyson_nodes = 11;
        let path = temp_path("inspect_slot");
        save_colony(&colony, &path).expect("save slot");
        let summary = inspect_save_slot_path(&path, 4).expect("inspect slot");
        let _ = std::fs::remove_file(path);

        assert_eq!(summary.slot, 4);
        assert_eq!(summary.planet_index, 7);
        assert_eq!(summary.theme, PlanetTheme::VolcanicIron);
        assert_eq!(summary.day, 4);
        assert_eq!(summary.bots, colony.bots.len());
        assert_eq!(summary.dyson_nodes, 11);
        assert_eq!(summary.seed, 99);
        assert_eq!(slot_save_path(4), PathBuf::from("saves/slot_4.json"));
    }

    #[test]
    fn legacy_snapshot_without_stone_mine_tick_defaults_to_zero() {
        let c = Colony::new(42);
        let mut json =
            serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        json.as_object_mut()
            .expect("snapshot object")
            .remove("last_stone_mine_tick");
        json.as_object_mut()
            .expect("snapshot object")
            .remove("achievements_mask");
        let path = temp_path("legacy_stone_mine_tick");
        std::fs::write(&path, serde_json::to_vec(&json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let loaded = load_colony(&path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.last_stone_mine_tick, 0);
        assert_eq!(loaded.achievements_mask, 0);
    }

    #[test]
    fn exploration_reward_cursors_roundtrip_and_legacy_defaults() {
        let mut c = Colony::new(42);
        c.explored_faces_rewarded = 0b101;
        c.discovered_landmarks_mask = 0b101;
        c.explored_milestones_rewarded = 4;

        let path = temp_path("exploration_rewards");
        save_colony(&c, &path).expect("save exploration rewards");
        let loaded = load_colony(&path).expect("load exploration rewards");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.explored_faces_rewarded, c.explored_faces_rewarded);
        assert_eq!(
            loaded.discovered_landmarks_mask,
            c.discovered_landmarks_mask
        );
        assert_eq!(loaded.world.landmarks, c.world.landmarks);
        assert_eq!(
            loaded.explored_milestones_rewarded,
            c.explored_milestones_rewarded
        );

        // Pre-exploration snapshots have neither cursor. Missing keys must
        // deserialize as zero rather than failing or inventing rewards.
        let mut legacy_json =
            serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        let object = legacy_json.as_object_mut().expect("snapshot object");
        object.remove("explored_faces_rewarded");
        object.remove("discovered_landmarks_mask");
        object.remove("landmarks");
        object.remove("explored_milestones_rewarded");
        let legacy_path = temp_path("exploration_legacy");
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy_json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let legacy = load_colony(&legacy_path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(&legacy_path);
        assert_eq!(legacy.explored_faces_rewarded, 0);
        assert_eq!(legacy.discovered_landmarks_mask, 0);
        assert!(legacy.world.landmarks.is_empty());
        assert_eq!(legacy.explored_milestones_rewarded, 0);
    }

    #[test]
    fn dynasty_history_roundtrips_and_legacy_snapshot_defaults() {
        let mut c = Colony::new(42);
        c.conquered_biomes = vec![PlanetTheme::Terran, PlanetTheme::VolcanicIron];
        c.planet_history = vec![PlanetRecord {
            planet_index: 1,
            seed: 42,
            theme: PlanetTheme::Terran,
            launch_tick: 123,
            champion_gen: 4,
            bots_at_launch: 6,
        }];

        let path = temp_path("dynasty_history");
        save_colony(&c, &path).expect("save dynasty history");
        let loaded = load_colony(&path).expect("load dynasty history");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.conquered_biomes, c.conquered_biomes);
        assert_eq!(loaded.planet_history, c.planet_history);

        // A pre-dynasty JSON snapshot has neither field. It must still load,
        // with empty vectors rather than a deserialization failure.
        let mut legacy_json =
            serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        let object = legacy_json.as_object_mut().expect("snapshot object");
        object.remove("conquered_biomes");
        object.remove("planet_history");
        let legacy_path = temp_path("dynasty_legacy");
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy_json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let legacy = load_colony(&legacy_path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(&legacy_path);
        assert!(legacy.conquered_biomes.is_empty());
        assert!(legacy.planet_history.is_empty());
    }

    #[test]
    fn quest_progress_survives_load_and_demolition() {
        let mut c = Colony::new(42);
        c.buildings.push(Placed {
            kind: Building::Sawmill,
            tile: crate::voxel::step_tile(c.core_tile, 4, 0),
        });
        crate::sim::quests::advance(&mut c);
        assert_eq!(c.quest_step, 1);
        let path = temp_path("quest_progress");
        save_colony(&c, &path).expect("save quest progress");
        let mut loaded = load_colony(&path).expect("load quest progress");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.quest_step, 1);
        loaded.buildings.retain(|b| b.kind != Building::Sawmill);
        assert_eq!(loaded.current_quest().step, 2);
        loaded.tick();
        assert_eq!(loaded.current_quest().step, 2);
        assert_eq!(loaded.quest_step, 1);
    }

    #[test]
    fn dyson_nodes_and_dynasty_planet_snapshots_roundtrip() {
        let mut colony = Colony::new(42);
        colony.dyson_nodes = 13;
        let path = temp_path("dyson_roundtrip");
        save_colony(&colony, &path).expect("save dyson nodes");
        let loaded = load_colony(&path).expect("load dyson nodes");
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.dyson_nodes, 13);

        let planet_id = std::process::id() as usize;
        let path = save_dynasty_planet(&colony, planet_id).expect("save dynasty planet");
        assert_eq!(path, dynasty_planet_save_path(planet_id));
        let loaded = load_dynasty_planet(planet_id).expect("load dynasty planet");
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.dyson_nodes, 13);

        let mut legacy_json = serde_json::to_value(ColonySnapshot::capture(&colony))
            .expect("snapshot JSON");
        legacy_json
            .as_object_mut()
            .expect("snapshot object")
            .remove("dyson_nodes");
        let legacy_path = temp_path("dyson_legacy");
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy_json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let legacy = load_colony(&legacy_path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(legacy_path);
        assert_eq!(legacy.dyson_nodes, 0);
    }

    #[test]
    fn phase2_mine_shaft_deep_miner_and_dig_orders_roundtrip() {
        use crate::sim::bot::BotKind;
        use crate::sim::economy::DeepMineral;

        let mut c = Colony::new(3301);
        let shaft = crate::voxel::step_tile(c.core_tile, 2, 0);
        c.buildings.push(Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });
        let bot = &mut c.bots[0];
        bot.kind = BotKind::DeepMiner;
        bot.depth = 3;
        bot.carrying_deep = Some((DeepMineral::Titanium, 2));
        bot.path_3d = vec![(shaft, 2), (shaft, 3)];
        bot.target = Some(shaft);
        bot.target_depth = Some(3);
        c.dig_orders = vec![
            crate::sim::buildings::DigOrder { tile: shaft, depth: 3 },
            crate::sim::buildings::DigOrder {
                tile: crate::voxel::step_tile(shaft, 1, 0),
                depth: 6,
            },
        ];

        let path = temp_path("phase2_deep_miner");
        save_colony(&c, &path).expect("save phase2 state");
        let loaded = load_colony(&path).expect("load phase2 state");
        let _ = std::fs::remove_file(path);

        assert!(loaded.buildings.iter().any(|b| {
            b.kind == Building::MineShaft && b.tile == shaft
        }));
        let loaded_bot = &loaded.bots[0];
        assert_eq!(loaded_bot.kind, BotKind::DeepMiner);
        assert_eq!(loaded_bot.depth, 3);
        assert_eq!(loaded_bot.prev_depth, 3);
        assert_eq!(
            loaded_bot.carrying_deep,
            Some((DeepMineral::Titanium, 2))
        );
        assert_eq!(loaded_bot.path_3d, vec![(shaft, 2), (shaft, 3)]);
        assert_eq!(loaded_bot.target_depth, Some(3));
        assert_eq!(loaded.dig_orders, c.dig_orders);
    }

    #[test]
    fn phase4_core_tunnels_roundtrip_and_legacy_default() {
        let mut c = Colony::new(3303);
        let a = TileCoord::new(Face::PosY, 32, 32);
        let b = TileCoord::new(Face::NegY, 32, 32);
        c.core_tunnels = vec![
            crate::sim::buildings::CoreTunnel {
                shaft_a: a,
                shaft_b: b,
                progress: 0.5,
                complete: false,
                yielded_steps: 2,
            },
            crate::sim::buildings::CoreTunnel {
                shaft_a: b,
                shaft_b: a,
                progress: 1.0,
                complete: true,
                yielded_steps: 4,
            },
        ];

        let path = temp_path("phase4_core_tunnels");
        save_colony(&c, &path).expect("save phase4 state");
        let loaded = load_colony(&path).expect("load phase4 state");
        assert_eq!(loaded.core_tunnels, c.core_tunnels);

        let mut legacy_json =
            serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        legacy_json
            .as_object_mut()
            .expect("snapshot object")
            .remove("core_tunnels");
        let legacy_path = temp_path("phase4_core_tunnels_legacy");
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy_json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let legacy = load_colony(&legacy_path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(legacy_path);
        assert!(legacy.core_tunnels.is_empty());
    }

    #[test]
    fn legacy_save_without_bot_depth_or_dig_orders_loads_cleanly() {
        let mut c = Colony::new(3302);
        let bot = &mut c.bots[0];
        bot.depth = 4;
        bot.path_3d = vec![(c.core_tile, 2)];
        bot.target_depth = Some(4);
        bot.carrying_deep = Some((crate::sim::economy::DeepMineral::Uranium, 1));
        c.dig_orders.push(crate::sim::buildings::DigOrder {
            tile: c.core_tile,
            depth: 4,
        });
        let mut json = serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        json.as_object_mut()
            .expect("snapshot object")
            .remove("dig_orders");
        for bot in json["bots"].as_array_mut().expect("bot array") {
            let object = bot.as_object_mut().expect("bot object");
            for field in ["depth", "path_3d", "target_depth", "carrying_deep"] {
                object.remove(field);
            }
        }

        let path = temp_path("legacy_phase2_bot_fields");
        std::fs::write(&path, serde_json::to_vec(&json).expect("legacy JSON"))
            .expect("write legacy snapshot");
        let loaded = load_colony(&path).expect("load legacy snapshot");
        let _ = std::fs::remove_file(path);

        assert!(loaded.dig_orders.is_empty());
        for bot in loaded.bots {
            assert_eq!(bot.depth, 0);
            assert!(bot.path_3d.is_empty());
            assert_eq!(bot.target_depth, None);
            assert_eq!(bot.carrying_deep, None);
        }
    }

    #[test]
    fn orbital_megastructures_roundtrip_and_legacy_default() {
        use crate::sim::OrbitalMegastructure;

        let mut c = Colony::new(3309);
        c.orbital_megastructures =
            OrbitalMegastructure::OrbitalElevator.bit() | OrbitalMegastructure::AetherAccelerator.bit();
        let path = temp_path("orbital_megastructures");
        save_colony(&c, &path).expect("save megastructures");
        let loaded = load_colony(&path).expect("load megastructures");
        assert_eq!(loaded.orbital_megastructures, c.orbital_megastructures);
        assert!(loaded.has_megastructure(OrbitalMegastructure::OrbitalElevator));
        assert!(!loaded.has_megastructure(OrbitalMegastructure::PlanetaryShield));
        assert!(loaded.has_megastructure(OrbitalMegastructure::AetherAccelerator));

        let mut legacy_json =
            serde_json::to_value(ColonySnapshot::capture(&c)).expect("snapshot JSON");
        legacy_json
            .as_object_mut()
            .expect("snapshot object")
            .remove("orbital_megastructures");
        let legacy_path = temp_path("orbital_megastructures_legacy");
        std::fs::write(
            &legacy_path,
            serde_json::to_vec(&legacy_json).expect("legacy JSON"),
        )
        .expect("write legacy");
        let legacy = load_colony(&legacy_path).expect("load legacy");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(legacy_path);
        assert_eq!(legacy.orbital_megastructures, 0);
    }

    #[test]
    fn full_deep_mining_megastructures_and_legacy_fuzz_roundtrip() {
        use crate::sim::OrbitalMegastructure;
        use crate::sim::buildings::{Building, CoreTunnel, DigOrder, Placed};
        use crate::sim::economy::DeepMineral;
        use crate::voxel::{Face, TileCoord, UndergroundCell};

        let mut c = Colony::new(4242);
        c.discovered.fill(255);
        c.orbital_megastructures = OrbitalMegastructure::OrbitalElevator.bit()
            | OrbitalMegastructure::PlanetaryShield.bit()
            | OrbitalMegastructure::AetherAccelerator.bit();
        for (i, m) in DeepMineral::ALL.into_iter().enumerate() {
            c.stockpile.add_deep(m, (i as u32 + 1) * 3);
        }
        let shaft_a = TileCoord::new(Face::PosY, 31, 31);
        let shaft_b = TileCoord::new(Face::NegY, 31, 31);
        c.buildings.push(Placed { kind: Building::MineShaft, tile: shaft_a });
        c.buildings.push(Placed { kind: Building::MineShaft, tile: shaft_b });
        c.dig_orders.push(DigOrder { tile: shaft_a, depth: 3 });
        c.core_tunnels.push(CoreTunnel {
            shaft_a,
            shaft_b,
            progress: 1.0,
            complete: true,
            yielded_steps: 4,
        });
        c.world.underground.overrides.insert(
            (shaft_a, 3),
            UndergroundCell::Excavated { lantern: true },
        );

        let path = temp_path("full_overnight_roundtrip");
        save_colony(&c, &path).expect("save full colony");
        let loaded = load_colony(&path).expect("load full colony");
        assert_eq!(loaded.orbital_megastructures, c.orbital_megastructures);
        for m in DeepMineral::ALL {
            assert_eq!(loaded.stockpile.get_deep(m), c.stockpile.get_deep(m));
        }
        assert_eq!(loaded.core_tunnels, c.core_tunnels);
        assert_eq!(loaded.dig_orders, c.dig_orders);
        assert!(loaded.world.is_underground_excavated(shaft_a, 3));

        // Fuzz stripping every optional new field one by one (legacy save safety).
        let base_json = serde_json::to_value(ColonySnapshot::capture(&c)).expect("json");
        for optional_key in [
            "orbital_megastructures",
            "core_tunnels",
            "dig_orders",
            "underground",
            "deep_counts",
        ] {
            let mut stripped = base_json.clone();
            if let Some(obj) = stripped.as_object_mut() {
                obj.remove(optional_key);
            }
            let p = temp_path(&format!("fuzz_strip_{optional_key}"));
            std::fs::write(&p, serde_json::to_vec(&stripped).expect("bytes")).expect("write");
            let restored = load_colony(&p).unwrap_or_else(|e| {
                panic!("failed loading snapshot without '{optional_key}': {e}")
            });
            let _ = std::fs::remove_file(p);
            assert_eq!(restored.seed, c.seed);
        }
        let _ = std::fs::remove_file(path);
    }
}