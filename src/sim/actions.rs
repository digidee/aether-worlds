//! M12 Complete Playable Action API: ONE unified `GameAction` interface used
//! identically by human HUD clicks and the Optimal Strategy —
//! every action strictly checks real game rules + resource costs (zero
//! cheating, zero free resources). Surface-only (no digging):
//!
//! - `RecruitBot(kind)` — spawns a bot at one of the colony's city hubs
//!   (6 Planks for early Miner/Hauler; 4 Planks + 4 StoneBrick for
//!   Researcher); colony grows from 4 bots up to the dynamic cap.
//! - `PlaceBuilding(kind)` — auto-finds the best clear flat land tile near
//!   the colony / resource nodes (clears a node if needed, no free loot),
//!   deducts real cost & tech gate. M15: `CityHub` claims a distant
//!   continent (>= 20 tiles from every hub, resource-rich sweet spot);
//!   storage/refiner/lab pads cluster around the least-built city hub.
//! - `PlaceRoad` — M13/M17: queues up to 3 connected PHYSICAL earthworks
//!   blueprints per action (Cut / Fill / Road viaduct / Ramp / Tunnel,
//!   classified against the corridor deck elevation), extending outward
//!   from the existing road network / ColonyCore toward the nearest
//!   building / resource node (bridges ocean, bores mountains). Bots
//!   physically build them tile-by-tile (1 StoneBrick per paved tile;
//!   Cut/Fill are free earthwork).
//! - `Wait` — no-op.
//!
//! Every action returns `ActionResult { executed, label, tile, feed }`: the
//! tile + feed kind drive the pulsing 3D action beacons and the color-coded
//! AI strategy feed in the HUD.

use crate::sim::bot::{BotKind, PlanningKnowledge, harvest_node_ready};
use crate::sim::buildings::{Blueprint, BlueprintKind, Building};
use crate::sim::economy::Resource;
use crate::sim::r#terraform;
use crate::sim::score;
use crate::sim::Colony;
use crate::voxel::TileCoord;

/// One playable macro action (human / Optimal share this exact
/// interface — no side channels).
///
/// M21: `BuildRocketStage` is a NON-macro action (NOT in `GameAction::ALL`) —
/// the OptimalAgent / player use it to physically assemble the 4-stage
/// Colony Starship on the Launchpad tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameAction {
    Wait,
    PlaceBuilding(Building),
    PlaceRoad,
    RecruitBot(BotKind),
    /// M21: queue the next Colony Starship stage (paid upfront) on the
    /// built Launchpad tile.
    BuildRocketStage,
    /// Phase 5: queue underground dig orders around a built MineShaft at a mineable depth.
    QueueDeepDig,
    /// Phase 5: queue a Planetary Core Express Tunnel linking two distant MineShafts.
    QueueCoreTunnel,
}

impl GameAction {
    #[allow(dead_code)] // Shared action API surface; exercised by unit tests.
    pub const ALL_BUILDINGS: [Building; 12] = [
        Building::WoodStorage,
        Building::Sawmill,
        Building::Workshop,
        Building::StoneStorage,
        Building::Stonecutter,
        Building::OreStorage,
        Building::Smelter,
        Building::CrystalStorage,
        Building::CityHub,
        Building::AetherRefinery,
        Building::ResearchLab,
        Building::ChargingStation,
    ];

    #[allow(dead_code)] // Shared action API surface; exercised by unit tests.
    pub const ALL: [GameAction; 17] = [
        GameAction::Wait,
        GameAction::PlaceBuilding(Building::WoodStorage),
        GameAction::PlaceBuilding(Building::Sawmill),
        GameAction::PlaceBuilding(Building::Workshop),
        GameAction::PlaceBuilding(Building::StoneStorage),
        GameAction::PlaceBuilding(Building::Stonecutter),
        GameAction::PlaceBuilding(Building::OreStorage),
        GameAction::PlaceBuilding(Building::Smelter),
        GameAction::PlaceBuilding(Building::CrystalStorage),
        GameAction::PlaceBuilding(Building::CityHub),
        GameAction::PlaceBuilding(Building::AetherRefinery),
        GameAction::PlaceBuilding(Building::ResearchLab),
        GameAction::PlaceBuilding(Building::ChargingStation),
        GameAction::PlaceRoad,
        GameAction::RecruitBot(BotKind::Miner),
        GameAction::RecruitBot(BotKind::Hauler),
        GameAction::RecruitBot(BotKind::Researcher),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DistrictStamp {
    MiningOutpost,
    RefineryHub,
}

impl DistrictStamp {
    pub const ALL: [Self; 2] = [Self::MiningOutpost, Self::RefineryHub];

    pub fn name(self) -> &'static str {
        match self {
            Self::MiningOutpost => "Outpost",
            Self::RefineryHub => "Refinery Hub",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::MiningOutpost => "Stamp StoneStorage + ChargingStation at the clicked district.",
            Self::RefineryHub => "Stamp Smelter + Workshop + ChargingStation at the clicked district.",
        }
    }
}

/// Queue a complete district at exact tile offsets, paying each real build cost.
pub fn place_district_stamp(
    colony: &mut Colony,
    stamp: DistrictStamp,
    center: TileCoord,
) -> ActionResult {
    let layout: &[(i32, i32, Building)] = match stamp {
        DistrictStamp::MiningOutpost => &[
            (0, 0, Building::StoneStorage),
            (2, 0, Building::ChargingStation),
        ],
        DistrictStamp::RefineryHub => &[
            (0, 0, Building::Smelter),
            (2, 0, Building::Workshop),
            (0, 2, Building::ChargingStation),
        ],
    };
    let mut placed = 0;
    for &(du, dv, kind) in layout {
        let tile = crate::voxel::step_tile(center, du, 0);
        let tile = crate::voxel::step_tile(tile, 0, dv);
        if colony.is_tile_discovered(tile) && colony.queue_building_site(kind, tile).is_some() {
            placed += 1;
        }
    }
    let label = format!(
        "Stamped {} ({placed}/{} structures)",
        stamp.name(),
        layout.len()
    );
    if placed == 0 {
        fail(format!("{label}: no valid, affordable tiles"))
    } else {
        ok(label, Some(center), FeedKind::Build)
    }
}

/// Color-coded feed category (HUD AI strategy timeline):
/// `[BUILD]` gold · `[BOT]` cyan · `[ROAD]` slate-blue · `[TECH]` violet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FeedKind {
    Build,
    Bot,
    Road,
    Tech,
}

impl FeedKind {
    pub fn tag(self) -> &'static str {
        match self {
            FeedKind::Build => "[BUILD]",
            FeedKind::Bot => "[BOT]",
            FeedKind::Road => "[ROAD]",
            FeedKind::Tech => "[TECH]",
        }
    }
}

/// Result of one action: whether it executed + a human-readable label for the
/// HUD action feed + the tile for the 3D beacon / camera fly-to.
#[derive(Clone, Debug)]
pub struct ActionResult {
    pub executed: bool,
    pub label: String,
    /// Tile the action happened at (beacon + feed click jump target).
    pub tile: Option<TileCoord>,
    /// Feed color category (None for Wait / failures).
    pub feed: Option<FeedKind>,
}

fn ok(label: String, tile: Option<TileCoord>, feed: FeedKind) -> ActionResult {
    ActionResult {
        executed: true,
        label,
        tile,
        feed: Some(feed),
    }
}

fn fail(label: String) -> ActionResult {
    ActionResult {
        executed: false,
        label,
        tile: None,
        feed: None,
    }
}

/// Hard bot cap so the colony scales 4 -> 48 without pathfinding blowups.
pub const BOT_CAP: usize = 48;

/// A pulsing 3D action beacon on the sphere (ring + light beam at `tile`,
/// color-coded by `kind`, fading over BEACON_LIFE seconds).
#[derive(Clone, Copy, Debug)]
pub struct ActionBeacon {
    pub tile: TileCoord,
    pub kind: FeedKind,
    /// Colony tick the beacon spawned at (age = tick - born).
    pub born_tick: u64,
}

/// Beacon fade lifetime in ticks (4.0 s at 1x speed ≈ 60 sim ticks @15tps).
pub const BEACON_LIFE_TICKS: u64 = 60;

/// One entry of the color-coded AI action timeline (HUD feed).
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct FeedEntry {
    pub tick: u64,
    pub kind: FeedKind,
    pub label: String,
    pub tile: Option<TileCoord>,
}

/// Recruitment cost per bot kind (real stockpile deduction, no cheating).
pub fn recruit_cost(kind: BotKind) -> Vec<(Resource, u32)> {
    match kind {
        // Early workers: cheap planks.
        BotKind::Miner | BotKind::Hauler => vec![(Resource::Planks, 6)],
        // Trained workers: planks + cut stone.
        BotKind::Researcher => {
            vec![(Resource::Planks, 4), (Resource::StoneBrick, 4)]
        }
        BotKind::DeepMiner => vec![
            (Resource::Planks, 4),
            (Resource::StoneBrick, 4),
            (Resource::IronIngot, 2),
        ],
    }
}

/// Resources that must remain in the stockpile for the next space-program
/// purchase. A paid construction site has already consumed its cost, so there
/// is nothing to bank while that site is being built.
pub(crate) fn space_program_cost(colony: &Colony) -> Vec<(Resource, u32)> {
    if !(colony.has_orbital_rocketry() && colony.starship_stage < 4) {
        return Vec::new();
    }
    if colony.can_queue_launchpad() {
        Building::Launchpad.cost()
    } else if let Some(stage) = colony.next_rocket_stage() {
        crate::sim::buildings::rocket_stage_cost(stage).to_vec()
    } else {
        Vec::new()
    }
}

/// Exact refined amount required by the active purchase. Costs normally have
/// one entry per resource; `max` keeps this correct if a recipe gains another.
pub(crate) fn space_cost_amount(cost: &[(Resource, u32)], resource: Resource) -> u32 {
    cost.iter()
        .filter(|(r, _)| *r == resource)
        .map(|(_, amount)| *amount)
        .max()
        .unwrap_or(0)
}

/// Whether a partially banked brick reserve must be protected from optional
/// road/bridge spending. Before a Smelter is planned, preserve its construction
/// cost; afterwards preserve the active space-program purchase. Protection
/// lifts after 180 ticks without a Stone deposit so roads can break a stalled
/// Stone battery even while other resources are actively being mined.
fn preserve_space_bricks(colony: &Colony, knowledge: &PlanningKnowledge) -> bool {
    let needed = if colony.count_or_planned(Building::Stonecutter) >= 1
        && colony.count_or_planned(Building::Smelter) == 0
    {
        space_cost_amount(&Building::Smelter.cost(), Resource::StoneBrick)
    } else {
        let space_cost = space_program_cost(colony);
        space_cost_amount(&space_cost, Resource::StoneBrick)
    };
    let bricks = colony.stockpile.get(Resource::StoneBrick);
    if needed == 0
        || bricks < 1
        || bricks >= needed
        || colony.tick_count.saturating_sub(colony.last_stone_mine_tick) >= 180
    {
        return false;
    }
    let tier = colony.tools.effective();
    colony.known_nodes().any(|node| {
        node.kind == crate::voxel::block::Block::Stone
            && knowledge.known_bots(&colony.bots).any(|bot| {
                bot.kind.harvests()
                    && !bot.is_depleted()
                    && harvest_node_ready(colony, knowledge, bot.tile, tier, node)
            })
    })
}

fn cost_str(cost: &[(Resource, u32)]) -> String {
    cost.iter()
        .map(|(r, n)| format!("{n} {}", r.name()))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Exact resource shortfall for a construction or recruitment button tooltip.
pub fn resource_shortfall(colony: &Colony, cost: &[(Resource, u32)]) -> Option<String> {
    let missing = cost
        .iter()
        .filter_map(|&(resource, needed)| {
            let have = colony.stockpile.get(resource);
            (have < needed).then(|| {
                format!(
                    "{} more {} (have {})",
                    needed - have,
                    resource.name(),
                    have
                )
            })
        })
        .collect::<Vec<_>>()
        .join(", ");
    (!missing.is_empty()).then_some(format!("Missing: {missing}"))
}

/// Why a building button cannot start construction, if it cannot.
pub fn building_block_reason(colony: &Colony, kind: Building) -> Option<String> {
    if let Some(tech) = kind.tech_gate()
        && !colony.tech.researched.contains(&tech)
    {
        return Some(format!("{} needs {}", kind.name(), tech.name()));
    }
    if kind == Building::Launchpad {
        if !colony.has_orbital_rocketry() {
            return Some("Launchpad needs Orbital Rocketry".to_string());
        }
        if colony.count_or_planned(Building::Launchpad) > 0 {
            return Some("Max 1 Launchpad per planet".to_string());
        }
    }
    if kind == Building::CityHub
        && colony.buildings.iter().filter(|b| b.kind == Building::CityHub).count()
            >= crate::sim::MAX_CITIES
    {
        return Some(format!("Max {} cities", crate::sim::MAX_CITIES));
    }
    resource_shortfall(colony, &kind.cost())
}

/// Why a recruitment button cannot spend its cost or exceed the bot cap.
pub fn recruit_block_reason(colony: &Colony, kind: BotKind) -> Option<String> {
    if colony.bots.len() >= colony.bot_cap() {
        return Some(format!("Bot capacity reached ({})", colony.bots.len()));
    }
    resource_shortfall(colony, &recruit_cost(kind))
}

/// Apply one action to the live colony.
pub fn apply_action(colony: &mut Colony, action: &GameAction) -> ActionResult {
    match action {
        GameAction::Wait => ok("Waited".into(), None, FeedKind::Build),
        GameAction::RecruitBot(kind) => recruit_bot(colony, *kind),
        GameAction::PlaceBuilding(kind) => place_building(colony, *kind),
        GameAction::PlaceRoad => place_road(colony),
        GameAction::BuildRocketStage => build_rocket_stage(colony),
        GameAction::QueueDeepDig => queue_deep_dig(colony),
        GameAction::QueueCoreTunnel => queue_core_tunnel_action(colony),
    }
}

// ------------------------------------------------------------- recruit bot

fn recruit_bot(colony: &mut Colony, kind: BotKind) -> ActionResult {
    if colony.bots.len() >= colony.bot_cap() {
        return fail(format!("Bot capacity reached ({})", colony.bots.len()));
    }
    let cost = recruit_cost(kind);
    if !cost.iter().all(|&(r, n)| colony.stockpile.has(r, n)) {
        return fail(format!(
            "Recruit {} needs {}",
            kind.name(),
            cost_str(&cost)
        ));
    }
    for &(r, n) in &cost {
        colony.stockpile.remove(r, n);
    }
    // M14: recruited bots are BRED from the colony's fittest survivors +
    // Hall of Fame, so recruitment accelerates evolution instead of
    // resetting it to median genes.
    let baby = colony.breed_offspring(kind);
    let tile = baby.tile;
    let gen_no = baby.generation;
    colony.bots.push(baby);
    ok(
        format!(
            "Recruited {} Gen {gen_no} ({})",
            kind.name(),
            cost_str(&cost)
        ),
        Some(tile),
        FeedKind::Bot,
    )
}

// ------------------------------------------------------- place building

/// M15 minimum separation between city hubs (tile-distance metric of
/// `pathfinding::heuristic`: Manhattan on a face, great-circle elsewhere).
pub const MIN_CITY_SEP: usize = 20;

/// M15: buildings that anchor LOCAL DISTRICTS around a city hub (they
/// cluster near the least-built hub instead of the capital).
fn district_kind(kind: Building) -> bool {
    matches!(
        kind,
        Building::WoodStorage
            | Building::StoneStorage
            | Building::OreStorage
            | Building::CrystalStorage
            | Building::Sawmill
            | Building::Stonecutter
            | Building::Smelter
            | Building::AetherRefinery
            | Building::ResearchLab
            | Building::ChargingStation
    )
}

/// Raw resource node kinds that make a hub a good district anchor for
/// `kind` (storage/refiner matches; Workshop/ResearchLab => None).
fn district_node_kind(kind: Building) -> Option<crate::voxel::block::Block> {
    use crate::voxel::block::Block;
    match kind {
        Building::WoodStorage | Building::Sawmill => Some(Block::Wood),
        Building::StoneStorage | Building::Stonecutter => Some(Block::Stone),
        Building::OreStorage | Building::Smelter => Some(Block::IronOre),
        Building::CrystalStorage | Building::AetherRefinery => Some(Block::AetherCore),
        _ => None,
    }
}

/// Chebyshev ring scan from `origin`: first dry, building-free, work-reachable
/// tile wins (node cleared on the pad — real removal, no free loot).
fn find_pad_from(
    colony: &mut Colony,
    origin: TileCoord,
    radii: std::ops::RangeInclusive<i32>,
) -> Option<TileCoord> {
    let anchor_has_harvesters = colony.bots.iter().any(|b| {
        b.kind.harvests() && !b.is_depleted() && colony.same_component(b.tile, origin)
    });
    for radius in radii {
        for dv in -radius..=radius {
            for du in -radius..=radius {
                if du.abs().max(dv.abs()) != radius {
                    continue;
                }
                let tile = crate::voxel::step_tile(origin, du, dv);
                if !colony.is_tile_discovered(tile)
                    || colony.world.is_water(tile)
                    || r#terraform::building_at(colony, tile).is_some()
                    || !colony.is_work_reachable(tile)
                    || (anchor_has_harvesters && !colony.can_work_from(origin, tile))
                {
                    continue;
                }
                // Clear a tree / node on the pad (real removal, no free loot).
                colony.world.remove_node(tile);
                return Some(tile);
            }
        }
    }
    None
}

/// Best building pad: M15 multi-city aware.
///
/// - District buildings (storages / refiners / labs) with > 1 city cluster
///   around the hub with the FEWEST of `kind` already within 14 tiles
///   (ties: matching raw resource nodes nearby; else newest hub first),
///   searching rings 2..=12 around it, falling back to the capital rings
///   2..=16.
/// - Workshop (and any overflow) keeps searching around `core_tile`
///   (or the least crowded hub if core is full).
fn find_pad(colony: &mut Colony, kind: Building) -> Option<TileCoord> {
    let core = colony.core_tile;
    let all_hubs: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&hub| colony.is_tile_discovered(hub))
        .collect();
    let multi_city = all_hubs.len() > 1;
    // A district site on an empty satellite component can never be built by
    // its harvesters.  Anchor only to hubs with a living local workforce;
    // if there is no such hub, the capital is the safe fallback.
    let mut hubs: Vec<TileCoord> = all_hubs
        .into_iter()
        .filter(|&hub| {
            colony.bots.iter().any(|b| {
                b.kind.harvests() && !b.is_depleted() && colony.same_component(b.tile, hub)
            })
        })
        .collect();
    if hubs.is_empty() {
        hubs.push(core);
    }
    let heuristic = crate::sim::pathfinding::heuristic;
    if multi_city && district_kind(kind) {
        // Score each hub: fewest existing buildings of this kind wins (spread
        // the district across cities); ties -> matching raw nodes nearby wins,
        // else NEWEST hub first.
        let match_kind = district_node_kind(kind);
        let mut scored: Vec<(usize, std::cmp::Reverse<usize>, std::cmp::Reverse<usize>)> = hubs
            .iter()
            .enumerate()
            .map(|(i, hub)| {
                let same = colony
                    .buildings
                    .iter()
                    .filter(|b| {
                        b.kind == kind
                            && colony.is_tile_discovered(b.tile)
                            && heuristic(b.tile, *hub) <= 14
                    })
                    .count();
                let nodes = match_kind
                    .map(|bk| {
                        colony
                            .known_nodes()
                            .filter(|n| n.kind == bk && heuristic(n.tile, *hub) <= 14)
                            .count()
                    })
                    .unwrap_or(0);
                (same, std::cmp::Reverse(nodes), std::cmp::Reverse(i))
            })
            .collect();
        scored.sort();
        let chosen = hubs[scored[0].2 .0];
        if let Some(t) = find_pad_from(colony, chosen, 2..=12) {
            return Some(t);
        }
    }
    // Capital rings first (Workshop + district overflow), unless a multi-city
    // district's only active anchor is a satellite and the capital is empty.
    if (!multi_city || !district_kind(kind) || hubs.contains(&core))
        && let Some(t) = find_pad_from(colony, core, 2..=16)
    {
        return Some(t);
    }
    // Last resort: least crowded active satellite hub.
    if multi_city {
        let mut best: Option<(usize, TileCoord)> = None;
        for hub in hubs.iter().filter(|&&hub| hub != core) {
            let crowd = colony
                .buildings
                .iter()
                .filter(|b| {
                    colony.is_tile_discovered(b.tile) && heuristic(b.tile, *hub) <= 14
                })
                .count();
            if best.as_ref().is_none_or(|(c, _)| crowd < *c) {
                best = Some((crowd, *hub));
            }
        }
        if let Some((_, hub)) = best
            && let Some(t) = find_pad_from(colony, hub, 2..=12)
        {
            return Some(t);
        }
    }
    None
}

/// Exact read-only check matching `find_city_site`: returns `true` iff at least
/// one discovered dry tile qualifies for a new `CityHub` without mutating state.
pub(crate) fn has_city_site(colony: &Colony) -> bool {
    let hubs: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&hub| colony.is_tile_discovered(hub))
        .collect();
    if hubs.len() >= crate::sim::MAX_CITIES {
        return false;
    }
    let heuristic = crate::sim::pathfinding::heuristic;
    let cardinals = [(1i32, 0i32), (-1i32, 0), (0, 1), (0, -1)];
    if let Some(rally) = colony.rally_tile
        && colony.is_tile_discovered(rally)
        && hubs.iter().all(|h| heuristic(rally, *h) >= 12)
    {
        let offset = |t: TileCoord, du: i32, dv: i32| -> TileCoord {
            let mut cur = t;
            for _ in 0..du.unsigned_abs() {
                cur = crate::voxel::step_tile(cur, du.signum(), 0);
            }
            for _ in 0..dv.unsigned_abs() {
                cur = crate::voxel::step_tile(cur, 0, dv.signum());
            }
            cur
        };
        for du in -10i32..=10 {
            for dv in -10i32..=10 {
                let cand = offset(rally, du, dv);
                if heuristic(cand, rally) <= 10
                    && colony.is_tile_discovered(cand)
                    && !colony.world.is_water(cand)
                    && r#terraform::building_at(colony, cand).is_none()
                    && hubs.iter().all(|h| heuristic(cand, *h) >= 12)
                {
                    return true;
                }
            }
        }
    }
    let valid = |tile: TileCoord| -> bool {
        colony.is_tile_discovered(tile)
            && !colony.world.is_water(tile)
            && r#terraform::building_at(colony, tile).is_none()
            && hubs.iter().all(|h| heuristic(tile, *h) >= MIN_CITY_SEP)
    };
    let step = (colony.known_nodes().count() / 400).max(1);
    for n in colony.known_nodes().step_by(step) {
        for &(du, dv) in &cardinals {
            if valid(crate::voxel::step_tile(n.tile, du, dv)) {
                return true;
            }
        }
    }
    for face in crate::voxel::Face::ALL {
        for u in [4u32, 12, 20, 28, 36, 44, 52, 60] {
            for v in [4u32, 12, 20, 28, 36, 44, 52, 60] {
                if valid(TileCoord::new(face, u, v)) {
                    return true;
                }
            }
        }
    }
    false
}

/// M15 satellite city site selection: dry, unoccupied tile >= MIN_CITY_SEP
/// from EVERY existing hub, scoring resource richness (Wood +2 / Stone +3 /
/// IronOre +5 / AetherCore +7 within 10 tiles), the 22..=50 sweet-spot
/// distance from the nearest hub (+15; -10 past 65 so highways stay
/// practical) and dry-cardinal plaza bonuses (+4). Candidates: tiles
/// adjacent to sampled surface nodes (~400 spread) + a deterministic
/// stride-8 grid across all 6 faces. The winning tile's node is cleared.
fn find_city_site(colony: &mut Colony) -> Option<TileCoord> {
    let hubs: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&hub| colony.is_tile_discovered(hub))
        .collect();
    if hubs.len() >= crate::sim::MAX_CITIES {
        return None;
    }
    let heuristic = crate::sim::pathfinding::heuristic;
    let cardinals = [(1i32, 0i32), (-1i32, 0), (0, 1), (0, -1)];
    // M19 Rally / Expand banner: when the player planted a banner >= 12
    // tiles from every existing hub, claim the CLOSEST valid dry tile
    // within 10 tiles of the banner FIRST (before the standard distant
    // continent search).
    if let Some(rally) = colony.rally_tile
        && colony.is_tile_discovered(rally)
        && hubs.iter().all(|h| heuristic(rally, *h) >= 12)
    {
        // Axis-by-axis edge-table stepping (handles face crossings).
        let offset = |t: TileCoord, du: i32, dv: i32| -> TileCoord {
            let mut cur = t;
            for _ in 0..du.unsigned_abs() {
                cur = crate::voxel::step_tile(cur, du.signum(), 0);
            }
            for _ in 0..dv.unsigned_abs() {
                cur = crate::voxel::step_tile(cur, 0, dv.signum());
            }
            cur
        };
        let mut best: Option<(usize, TileCoord)> = None;
        for du in -10i32..=10 {
            for dv in -10i32..=10 {
                let cand = offset(rally, du, dv);
                let d = heuristic(cand, rally);
                if d > 10 {
                    continue;
                }
                if !colony.is_tile_discovered(cand)
                    || colony.world.is_water(cand)
                    || r#terraform::building_at(colony, cand).is_some()
                    || hubs.iter().any(|h| heuristic(cand, *h) < 12)
                {
                    continue;
                }
                if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best = Some((d, cand));
                }
            }
        }
        if let Some((_, tile)) = best {
            colony.world.remove_node(tile);
            return Some(tile);
        }
    }
    let valid = |colony: &Colony, tile: TileCoord| -> bool {
        colony.is_tile_discovered(tile)
            && !colony.world.is_water(tile)
            && r#terraform::building_at(colony, tile).is_none()
            && hubs.iter().all(|h| heuristic(tile, *h) >= MIN_CITY_SEP)
    };
    let score_candidate = |colony: &Colony, tile: TileCoord| -> i32 {
        let mut s = 0i32;
        for n in &colony.world.nodes {
            if !colony.is_tile_discovered(n.tile) {
                continue;
            }
            if heuristic(n.tile, tile) <= 10 {
                s += match n.kind {
                    crate::voxel::block::Block::Wood => 2,
                    crate::voxel::block::Block::Stone => 3,
                    crate::voxel::block::Block::IronOre => 5,
                    crate::voxel::block::Block::AetherCore => 7,
                    _ => 0,
                };
            }
        }
        let nearest = hubs
            .iter()
            .map(|h| heuristic(tile, *h))
            .min()
            .unwrap_or(usize::MAX);
        if (22..=50).contains(&nearest) {
            s += 15; // highway sweet spot
        }
        if (MIN_CITY_SEP..=34).contains(&nearest) {
            s += 12; // compact inter-city highway connects faster
        }
        if nearest > 65 {
            s -= 10; // too far: highways would be impractical
        }
        if colony.same_component(tile, colony.core_tile) {
            s += 12; // land-linked city gets faster workforce & network bonus
        }
        if cardinals
            .iter()
            .all(|&(du, dv)| !colony.world.is_water(crate::voxel::step_tile(tile, du, dv)))
        {
            s += 4; // good city plaza
        }
        let h = colony.world.height(tile);
        if !crate::sim::tools::ToolInventory::can_mine(
            colony.tools.effective(),
            colony.world.surface_block(tile),
        ) {
            s -= 30; // a barehands road crew cannot cut into this crag
        }
        for &(du, dv) in &cardinals {
            if colony.world.height(crate::voxel::step_tile(tile, du, dv)) == h {
                s += 3; // open, flat local pad rather than a steep crag
            }
        }
        s
    };
    let mut best: Option<(i32, TileCoord)> = None;
    let mut consider = |colony: &mut Colony, tile: TileCoord| {
        if valid(colony, tile) {
            let s = score_candidate(colony, tile);
            if best.as_ref().is_none_or(|(bs, _)| s > *bs) {
                best = Some((s, tile));
            }
        }
    };
    // Candidates 1: tiles adjacent to surface resource nodes (~400 spread).
    let node_tiles: Vec<TileCoord> = colony
        .known_nodes()
        .map(|n| n.tile)
        .step_by((colony.known_nodes().count() / 400).max(1))
        .collect();
    for ntile in &node_tiles {
        for &(du, dv) in &cardinals {
            let cand = crate::voxel::step_tile(*ntile, du, dv);
            consider(colony, cand);
        }
    }
    // Candidates 2: deterministic coarse stride-8 grid across all 6 faces.
    for face in crate::voxel::Face::ALL {
        for u in [4u32, 12, 20, 28, 36, 44, 52, 60] {
            for v in [4u32, 12, 20, 28, 36, 44, 52, 60] {
                consider(colony, TileCoord::new(face, u, v));
            }
        }
    }
    let (_, tile) = best?;
    colony.world.remove_node(tile);
    Some(tile)
}

fn queue_deep_dig(colony: &mut Colony) -> ActionResult {
    let shafts: Vec<TileCoord> = colony
        .mine_shafts()
        .into_iter()
        .filter(|&tile| colony.is_tile_discovered(tile))
        .collect();
    if shafts.is_empty() {
        return fail("QueueDeepDig needs a built MineShaft".into());
    }
    let tier = colony.tools.effective();
    let depths: &[u8] = match tier {
        0 => return fail("QueueDeepDig needs WoodPick (Tier 1+)".into()),
        1 => &[1, 2],
        2 => &[3, 4],
        3 => &[5, 6],
        _ => &[6, 5, 4, 3, 2, 1],
    };
    for shaft in shafts {
        for &depth in depths {
            let before = colony.dig_orders.len();
            let added = colony.add_dig_zone(shaft, 1, depth);
            let mineable = colony.dig_orders[before..].iter().any(|order| {
                crate::sim::tools::ToolInventory::can_mine_at_depth(
                    tier,
                    colony.world.underground_block(order.tile, order.depth),
                    order.depth,
                )
            });
            if mineable {
                return ok(
                    format!("Queued {added} deep dig order(s) at depth {depth}"),
                    Some(shaft),
                    FeedKind::Build,
                );
            }
            colony.dig_orders.truncate(before);
        }
    }
    fail("No mineable deep dig orders around a MineShaft".into())
}

pub fn best_core_tunnel_pair(colony: &Colony) -> Option<(TileCoord, TileCoord)> {
    let shafts: Vec<TileCoord> = colony
        .mine_shafts()
        .into_iter()
        .filter(|&tile| colony.is_tile_discovered(tile))
        .collect();
    let mut best = None;
    for (index, &a) in shafts.iter().enumerate() {
        for &b in &shafts[index + 1..] {
            if colony.can_queue_core_tunnel(a, b).is_err() {
                continue;
            }
            let same = colony.same_component(a, b);
            let distance = crate::sim::pathfinding::heuristic(a, b);
            let better = best.is_none_or(|(old_a, old_b): (TileCoord, TileCoord)| {
                let old_same = colony.same_component(old_a, old_b);
                (!same && old_same)
                    || (same == old_same
                        && distance > crate::sim::pathfinding::heuristic(old_a, old_b))
            });
            if better {
                best = Some((a, b));
            }
        }
    }
    best
}

fn queue_core_tunnel_action(colony: &mut Colony) -> ActionResult {
    let Some((a, b)) = best_core_tunnel_pair(colony) else {
        return fail("QueueCoreTunnel needs two valid built MineShafts".into());
    };
    match colony.queue_core_tunnel(a, b) {
        Ok(_) => ok(
            format!(
                "Core Express bore started: {} <-> {}",
                a.face.name(),
                b.face.name()
            ),
            Some(a),
            FeedKind::Tech,
        ),
        Err(label) => fail(label),
    }
}

fn place_building(colony: &mut Colony, kind: Building) -> ActionResult {
    // Tech gate + cost first (never search for a pad when unaffordable).
    if let Some(g) = kind.tech_gate()
        && !colony.tech.researched.contains(&g)
    {
        return fail(format!("{} needs {}", kind.name(), g.name()));
    }
    let cost = kind.cost();
    if !cost.iter().all(|&(r, n)| colony.stockpile.has(r, n)) {
        return fail(format!("{} needs {}", kind.name(), cost_str(&cost)));
    }
    // M21: the orbital Launchpad needs Age V Orbital Rocketry and is
    // capped at ONE per planet (built or queued).
    if kind == Building::Launchpad {
        if !colony.has_orbital_rocketry() {
            return fail("Launchpad needs Orbital Rocketry".into());
        }
        if colony.count_or_planned(Building::Launchpad) > 0 {
            return fail("Max 1 Launchpad".into());
        }
    }
    // M15 CityHub: claim a distant continent (>= MIN_CITY_SEP from every hub).
    if kind == Building::CityHub {
        let Some(tile) = find_city_site(colony) else {
            return fail(format!(
                "No city site (max {} cities / too close)",
                crate::sim::MAX_CITIES
            ));
        };
        // M17: flatten the 5x5 pad to its modal dry local elevation. Using
        // the nearest hub's deck here excavated walled-in craters on high
        // satellite plateaus. Ascending iteration + strict `>` resolves modal
        // ties to the lower dry height, deterministically.
        let mut height_counts = [0usize; crate::voxel::MAX_H as usize + 1];
        for pad_tile in r#terraform::footprint(tile, 2) {
            let h = colony.world.height(pad_tile);
            if h >= crate::voxel::SEA_LEVEL {
                height_counts[h as usize] += 1;
            }
        }
        let mut pad_h = colony.world.height(tile).max(crate::voxel::SEA_LEVEL);
        let mut best_count = 0usize;
        for (h, &count) in height_counts
            .iter()
            .enumerate()
            .skip(crate::voxel::SEA_LEVEL as usize)
        {
            if count > best_count {
                best_count = count;
                pad_h = h as u8;
            }
        }
        r#terraform::flatten(colony, tile, pad_h, r#terraform::Brush::B5);
        match colony.try_place(kind, tile) {
            Some(p) => {
                let sats = colony
                    .buildings
                    .iter()
                    .filter(|b| b.kind == Building::CityHub)
                    .count();
                let city_name = crate::sim::city_name_for(sats.saturating_sub(1));
                // M19: a CityHub founded at the Rally banner clears it.
                if let Some(rally) = colony.rally_tile
                    && crate::sim::pathfinding::heuristic(tile, rally) <= 2
                {
                    colony.rally_tile = None;
                }
                ok(
                    format!(
                        "Founded {} at {} ({},{}) (+{} score)",
                        city_name,
                        p.tile.face.name(),
                        p.tile.u,
                        p.tile.v,
                        score::placed_score_delta(&p)
                    ),
                    Some(tile),
                    FeedKind::Build,
                )
            }
            None => fail(format!("No valid site for {}", kind.name())),
        }
    } else {
        // M21: the Launchpad site goes near the CAPITAL (rings 2..=12,
        // flat dry tile); every other building keeps the standard pad
        // search.
        let tile = if kind == Building::MineShaft {
            let has_shaft_near = |colony: &Colony, hub: TileCoord| {
                colony.buildings.iter().any(|building| {
                    building.kind == Building::MineShaft
                        && colony.is_tile_discovered(building.tile)
                        && crate::sim::pathfinding::heuristic(building.tile, hub) <= 12
                }) || colony.blueprints.iter().any(|blueprint| {
                    colony.is_tile_discovered(blueprint.tile)
                        && matches!(blueprint.kind, BlueprintKind::Build { kind: Building::MineShaft })
                        && crate::sim::pathfinding::heuristic(blueprint.tile, hub) <= 12
                })
            };
            let hub = std::iter::once(colony.core_tile)
                .chain(colony.city_hubs())
                .find(|&hub| colony.is_tile_discovered(hub) && !has_shaft_near(colony, hub));
            match hub
                .and_then(|hub| find_pad_from(colony, hub, 2..=10))
                .or_else(|| find_pad(colony, kind))
            {
                Some(t) => t,
                None => return fail(format!("No valid pad for {}", kind.name())),
            }
        } else if kind == Building::Launchpad {
            match find_pad_from(colony, colony.core_tile, 2..=12) {
                Some(t) => t,
                None => return fail(format!("No clear land near capital for {}", kind.name())),
            }
        } else {
            match find_pad(colony, kind) {
                Some(t) => t,
                None => return fail(format!("No valid pad for {}", kind.name())),
            }
        };
        // M17: auto-flatten the pad to the NEAREST HUB's deck elevation so
        // every new building is reachable on flat ground (Cut/Fill/Ramp/
        // Tunnel corridors connect it to the network). Compact 3x3 pad:
        // wide 5x5 pads churn bot paths too much during long AI episodes.
        let deck_h = colony.road_deck_h(colony.nearest_hub(tile));
        r#terraform::flatten(colony, tile, deck_h, r#terraform::Brush::B3);
        // M20: normal buildings obey the SAME "Planner designs -> Bots
        // physically construct" rule as roads & earthworks: queue a
        // PAID-UPFRONT construction site (cost already checked above) and
        // let the civil engineers hammer it into existence.
        match colony.queue_building_site(kind, tile) {
            Some(t) => ok(
                format!(
                    "Queued {} site at {} ({},{})",
                    kind.name(),
                    t.face.name(),
                    t.u,
                    t.v
                ),
                Some(t),
                FeedKind::Build,
            ),
            None => fail(format!("No valid pad for {}", kind.name())),
        }
    }
}

/// M21: queue the next Colony Starship stage on the built Launchpad tile
/// (paid upfront via `Colony::queue_rocket_stage`). `FeedKind::Build` —
/// the same family as paid building sites.
fn build_rocket_stage(colony: &mut Colony) -> ActionResult {
    let pad = colony.launchpad_tile().unwrap_or(colony.core_tile);
    match colony.queue_rocket_stage() {
        Ok(stage) => ok(
            format!(
                "Queued Starship Stage {stage}: {}",
                crate::sim::buildings::rocket_stage_name(stage)
            ),
            Some(pad),
            FeedKind::Build,
        ),
        Err(label) => fail(label),
    }
}

// ------------------------------------------------------------- place road

/// Shortest tile path from the road network to `target` IGNORING passability
/// (roads may bridge ocean). When `include_all_hubs` is true, every founded
/// `CityHub` also seeds the BFS so satellite cities immediately build local
/// streets out to their own resource clusters even while inter-city bridges
/// are still under construction! When `include_all_hubs` is false (connecting
/// an unconnected `CityHub` to the capital highway), BFS seeds only from
/// `core_tile` + existing `Road` tiles.
/// Shortest civil-engineering corridor from the road network to `target`.
/// Prefers flat ground and existing infrastructure (cost 1), dry dips (cost 2),
/// new water bridges/fills (cost 16), 1-step ramps (cost 3), and
/// cuttable/tunnelable hills (cost 5), while routing AROUND un-minable
/// mountain peaks (cost 50) when the colony does not yet have a pickaxe!
fn road_line_from(
    colony: &Colony,
    knowledge: &crate::sim::bot::PlanningKnowledge,
    target: TileCoord,
    include_all_hubs: bool,
    saving_launchpad_bricks: bool,
    preserve_bricks: bool,
    max_pops: usize,
) -> Vec<TileCoord> {
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, HashMap};
    if !colony.is_tile_discovered(colony.core_tile) || !colony.is_tile_discovered(target) {
        return Vec::new();
    }
    let deck_h = colony.road_deck_h(colony.core_tile);
    let tier = colony.tools.effective();
    // M18: MATERIAL AWARENESS. A dip/step is only crossable when the colony
    // can actually pay for it: bricks for Road/Ramp viaducts, Dirt/Stone for
    // Fill. With `Bricks == 0 && Dirt == 0 && Stone == 0` (the depleted
    // starter-meadow deadlock) an `h < deck_h` dip is UNBUILDABLE, so the
    // corridor must prefer free `Cut`table hills (cost 5) over a valley it
    // can never cross (cost 90 = effectively impassable).
    let pending_brick_bps = colony
        .blueprints
        .iter()
        .filter(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Road { .. } | BlueprintKind::Ramp
            )
        })
        .count() as u32;
    let pending_fill_bps = colony
        .blueprints
        .iter()
        .filter(|bp| matches!(bp.kind, BlueprintKind::Fill { .. }))
        .count() as u32;
    let bricks_avail = colony.stockpile.get(Resource::StoneBrick) > pending_brick_bps;
    let total_fill = colony.stockpile.get(Resource::Dirt) + colony.stockpile.get(Resource::Stone);
    let stalled = colony.tick_count.saturating_sub(colony.last_stone_mine_tick) >= 240;
    let bricks_avail = if preserve_bricks {
        false
    } else {
        bricks_avail && !(saving_launchpad_bricks && (total_fill >= 1 || !stalled))
    };
    let fill_avail = colony.stockpile.get(Resource::Dirt) + colony.stockpile.get(Resource::Stone)
        > pending_fill_bps;
    let mut heap: BinaryHeap<Reverse<(u32, TileCoord)>> = BinaryHeap::new();
    let mut best: HashMap<TileCoord, u32> = HashMap::new();
    let mut came: HashMap<TileCoord, TileCoord> = HashMap::new();
    best.insert(colony.core_tile, 0);
    heap.push(Reverse((0, colony.core_tile)));
    // Only built infrastructure connected to a live network may become a
    // zero-cost A* seed.  In particular, never route through an orphaned
    // Road/Ramp/Tunnel: doing so recreates the exact unreachable blueprint
    // loop that the reachability guard is meant to prevent.
    let can_seed = |tile: TileCoord| {
        knowledge.is_reachable(tile)
            && if include_all_hubs {
                colony.bots.iter().any(|bot| {
                    colony.is_tile_discovered(bot.tile)
                        && bot.kind.harvests()
                        && !bot.is_depleted()
                        && knowledge.same_component(bot.tile, tile)
                })
            } else {
                knowledge.same_component(colony.core_tile, tile)
            }
    };
    for b in &colony.buildings {
        let seed_hub = include_all_hubs && b.kind == Building::CityHub && can_seed(b.tile);
        let seed_road = (b.kind == Building::Road || b.kind == Building::Ramp) && can_seed(b.tile);
        if (seed_road || seed_hub) && !best.contains_key(&b.tile) {
            best.insert(b.tile, 0);
            heap.push(Reverse((0, b.tile)));
        }
    }
    for &t_tile in colony.tunnels.keys() {
        if can_seed(t_tile) && !best.contains_key(&t_tile) {
            best.insert(t_tile, 0);
            heap.push(Reverse((0, t_tile)));
        }
    }
    let building_tiles: std::collections::HashSet<TileCoord> = colony
        .buildings
        .iter()
        .map(|b| b.tile)
        .collect();
    let mut pops = 0usize;
    while let Some(Reverse((cost, c))) = heap.pop() {
        if pops >= max_pops {
            break;
        }
        pops += 1;
        if c == target {
            break;
        }
        if cost > *best.get(&c).unwrap_or(&u32::MAX) {
            continue;
        }
        for (du, dv) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)] {
            let n = crate::voxel::step_tile(c, du, dv);
            if !colony.is_tile_discovered(n) {
                continue;
            }
            let h = colony.world.height(n);
            let can_cut = crate::sim::tools::ToolInventory::can_mine(tier, colony.world.surface_block(n));
            let existing_deck = colony.road_decks.contains_key(&n) && knowledge.is_reachable(n);
            let existing_infrastructure = existing_deck
                || (knowledge.is_reachable(n)
                    && (colony.tunnels.contains_key(&n) || building_tiles.contains(&n)));
            let mut step_w: u32 = if existing_infrastructure
                || (h == deck_h && !colony.world.is_water(n))
            {
                1 // existing pavement/building or flat ground
            } else if h < deck_h {
                // Fill also reclaims water. A causeway may rise at
                // most six layers, and it must have real Dirt/Stone available.
                if bricks_avail || (deck_h.saturating_sub(h) <= 6 && fill_avail) {
                    if colony.world.is_water(n) {
                        // A new bridge is expensive: strongly prefer any
                        // existing bridge instead of opening a parallel lane.
                        let adjacent_bridge = [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)]
                            .into_iter()
                            .any(|(du, dv)| {
                                let neighbor = crate::voxel::step_tile(n, du, dv);
                                colony.is_tile_discovered(neighbor)
                                    && colony.world.is_water(neighbor)
                                    && colony.road_decks.contains_key(&neighbor)
                            });
                        if !colony.road_decks.contains_key(&n) && adjacent_bridge {
                            36 // new parallel bridge beside an existing water bridge
                        } else {
                            16
                        }
                    } else {
                        2 // bridgeable dry viaduct / fillable dip
                    }
                } else {
                    90 // NO bricks AND no fill material: un-crossable dip!
                }
            } else if h == deck_h + 1 {
                if bricks_avail || can_cut {
                    2 // ramp, or a FREE Cut (yields +1 Dirt / +1 Stone)
                } else {
                    90 // no bricks and nothing to cut here
                }
            } else if (h >= deck_h + 3 && tier >= 1) || can_cut {
                5 // tunnelable peak or cuttable hill
            } else {
                90 // un-minable mountain peak -> route around it!
            };
            if n != target
                && colony.world.node_at(n).is_some_and(|sn| {
                    matches!(
                        sn.kind,
                        crate::voxel::block::Block::AetherCore
                            | crate::voxel::block::Block::IronOre
                    )
                })
            {
                step_w += 6;
            }
            let next_cost = cost.saturating_add(step_w);
            if next_cost < *best.get(&n).unwrap_or(&u32::MAX) {
                best.insert(n, next_cost);
                came.insert(n, c);
                heap.push(Reverse((next_cost, n)));
            }
        }
    }
    if !came.contains_key(&target) && target != colony.core_tile && !best.contains_key(&target) {
        return Vec::new();
    }
    let mut path = vec![target];
    let mut c = target;
    while c != colony.core_tile {
        match came.get(&c) {
            Some(&p) => {
                path.push(p);
                c = p;
            }
            None => break, // reached another network seed
        }
    }
    path.reverse();
    path
}

/// M13: max Road tiles paved per PlaceRoad action (1 StoneBrick each) —
/// super satisfying + effective for humans AND the AI.
pub const MAX_ROAD_TILES_PER_ACTION: usize = 3;

/// M18: StoneStorage count (stone-blocked gate for quarry engineering).
fn count_stone_storage(colony: &Colony) -> usize {
    colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::StoneStorage && colony.is_tile_discovered(b.tile))
        .count()
}

/// Tiles that form the colony's usable pavement network.  Tunnels are kept
/// separately from Roads in `Colony`, so include them explicitly.  Only
/// reachable tiles count: an unlinked satellite hub must not make a distant
/// resource look safe to harvest.
pub(crate) fn pavement_tiles_with_knowledge(
    colony: &Colony,
    knowledge: &crate::sim::bot::PlanningKnowledge,
) -> std::collections::HashSet<TileCoord> {
    colony
        .buildings
        .iter()
        .filter(|b| {
            matches!(
                b.kind,
                Building::ColonyCore | Building::CityHub | Building::Road | Building::Ramp
            ) && knowledge.is_reachable(b.tile)
        })
        .map(|b| b.tile)
        .chain(
            colony
                .tunnels
                .keys()
                .copied()
                .filter(|&tile| knowledge.is_reachable(tile)),
        )
        .collect()
}

/// Whether `tile` is within `max_dist` Manhattan tiles of work-reachable pavement.
pub(crate) fn is_near_pavement(
    knowledge: &PlanningKnowledge,
    tile: TileCoord,
    max_dist: usize,
    pavement: &std::collections::HashSet<TileCoord>,
) -> bool {
    let r = max_dist as i32;
    for dv in -r..=r {
        let rem = r - dv.abs();
        for du in -rem..=rem {
            let nb = crate::voxel::step_tile(tile, du, dv);
            if pavement.contains(&nb) && knowledge.can_work_from(nb, tile) {
                return true;
            }
        }
    }
    false
}

/// True when a known living harvester can mine a work-reachable node of
/// `block`, deposit its yield in that bot's component, and use pavement within
/// `max_dist` without an off-road battery yo-yo.
pub(crate) fn has_paved_near_node(
    colony: &Colony,
    knowledge: &PlanningKnowledge,
    block: crate::voxel::block::Block,
    max_dist: usize,
    pavement: &std::collections::HashSet<TileCoord>,
) -> bool {
    let tier = colony.tools.effective();
    colony.known_nodes().any(|n| {
        n.kind == block
            && is_near_pavement(knowledge, n.tile, max_dist, pavement)
            && knowledge.known_bots(&colony.bots).any(|b| {
                b.kind.harvests()
                    && !b.is_depleted()
                    && harvest_node_ready(colony, knowledge, b.tile, tier, n)
            })
    })
}

fn push_pavement_rescue_targets(
    colony: &Colony,
    knowledge: &PlanningKnowledge,
    targets: &mut Vec<(TileCoord, bool)>,
    block: crate::voxel::block::Block,
    pavement: &std::collections::HashSet<TileCoord>,
    nearest_hub_dist: &dyn Fn(TileCoord) -> i64,
) {
    let tier = colony.tools.effective();
    let mut nodes: Vec<TileCoord> = colony
        .known_nodes()
        .filter(|n| {
            n.kind == block
                && crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                && (!knowledge.is_work_reachable(n.tile)
                    || !is_near_pavement(knowledge, n.tile, 3, pavement)
                    || !knowledge.known_bots(&colony.bots).any(|b| {
                        b.kind.harvests()
                            && !b.is_depleted()
                            && harvest_node_ready(colony, knowledge, b.tile, tier, n)
                    }))
        })
        .map(|n| n.tile)
        .collect();
    nodes.sort_by_key(|t| nearest_hub_dist(*t));
    for tile in nodes.into_iter().take(6) {
        targets.push((tile, true));
    }
}

fn place_road(colony: &mut Colony) -> ActionResult {
    colony.sync_reachable();
    let mining_stalled = colony.tick_count.saturating_sub(colony.last_mine_tick);
    let stone_mining_stalled =
        colony.tick_count.saturating_sub(colony.last_stone_mine_tick);
    // M18 SELF-HEAL: when EVERY queued blueprint is a dead ghost (no living
    // harvester can reach or pay for it — the "18 disconnected Cut tiles
    // beyond an unfillable valley" wedge), clear them so this action can
    // immediately re-plan a valid corridor instead of stalling forever.
    if !colony.blueprints.is_empty() && !colony.has_any_workable_blueprint() {
        colony.prune_dead_blueprints();
    }
    // When mining has stalled, drop distant unstarted earthworks that can
    // never make progress near the active city hubs. Paid Build and
    // RocketStage blueprints are deliberately excluded.
    let prune_distant_earthworks = mining_stalled >= 360
        || (mining_stalled >= 240 && colony.blueprints.len() >= 8);
    if prune_distant_earthworks {
        let mut anchors = colony.city_hubs();
        anchors.extend(
            colony
                .buildings
                .iter()
                .filter(|b| b.kind == Building::ChargingStation)
                .map(|b| b.tile),
        );
        let min_anchor_distance = if mining_stalled >= 360 { 22 } else { 24 };
        colony.blueprints.retain(|bp| {
            let stale_distant_earthwork = matches!(
                bp.kind,
                BlueprintKind::Cut { .. }
                    | BlueprintKind::Fill { .. }
                    | BlueprintKind::Road { .. }
                    | BlueprintKind::Ramp
                    | BlueprintKind::Tunnel { .. }
            ) && bp.progress == 0.0
                && anchors.iter().all(|&anchor| {
                    crate::sim::pathfinding::heuristic(bp.tile, anchor) > min_anchor_distance
                });
            !stale_distant_earthwork
        });
    }
    let core = colony.core_tile;
    let knowledge = crate::sim::bot::PlanningKnowledge::new(colony);
    let preserve_bricks = preserve_space_bricks(colony, &knowledge);
    let hubs: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&hub| colony.is_tile_discovered(hub))
        .collect();
    let dist2 = |a: TileCoord, b: TileCoord| crate::sim::pathfinding::heuristic(a, b) as i64;
    // Measure resource priority distance from hubs where harvester bots
    // ACTUALLY live (not empty 0-bot satellite hubs across the planet).
    let mut active_hubs: Vec<TileCoord> = hubs
        .iter()
        .copied()
        .filter(|&h| {
            colony
                .bots
                .iter()
                .filter(|b| colony.is_tile_discovered(b.tile))
                .any(|b| b.kind.harvests() && !b.is_depleted() && knowledge.same_component(b.tile, h))
        })
        .collect();
    if active_hubs.is_empty() {
        active_hubs.push(core);
    }
    let nearest_hub_dist = |t: TileCoord| {
        active_hubs
            .iter()
            .map(|&h| dist2(t, h))
            .min()
            .unwrap_or_else(|| dist2(t, core))
    };
    // M19: a built Road / CityHub within 2 tiles of the Rally banner =>
    // the corridor ARRIVED — auto-clear the banner.
    if let Some(rally) = colony.rally_tile
        && colony.is_tile_discovered(rally)
        && colony.buildings.iter().any(|b| {
            colony.is_tile_discovered(b.tile)
                && (b.kind == Building::Road || b.kind == Building::CityHub)
                && dist2(b.tile, rally) <= 2
        })
    {
        colony.rally_tile = None;
    }
    let tier = colony.tools.effective();
    let space_cost = space_program_cost(colony);
    let needed_bricks = (if colony.can_queue_launchpad() { 16 } else { 8 })
        .max(space_cost_amount(&space_cost, Resource::StoneBrick));
    let needed_ingots = (if colony.has_orbital_rocketry() { 12 } else { 4 })
        .max(space_cost_amount(&space_cost, Resource::IronIngot));
    let needed_cells = (if colony.has_orbital_rocketry() { 8 } else { 2 })
        .max(space_cost_amount(&space_cost, Resource::AetherCell));
    let needed_planks = 8.max(space_cost_amount(&space_cost, Resource::Planks));
    let pavement: std::collections::HashSet<TileCoord> = pavement_tiles_with_knowledge(colony, &knowledge)
        .into_iter()
        .filter(|&tile| colony.is_tile_discovered(tile))
        .collect();
    // A node that is technically reachable but sits far from pavement still
    // causes the off-road battery yo-yo. Treat those nodes as starved so the
    // corridor planner extends pavement toward them instead of idling.
    let smelter_needs_wood = colony
        .buildings
        .iter()
        .any(|b| b.kind == Building::Smelter)
        && colony.stockpile.get(Resource::IronOre) > 0
        && colony.stockpile.get(Resource::IronIngot) < needed_ingots;
    let wood_starved = colony.stockpile.get(Resource::Wood) == 0
        && (colony.stockpile.get(Resource::Planks) < needed_planks
            || smelter_needs_wood)
        && !has_paved_near_node(
            colony,
            &knowledge,
            crate::voxel::block::Block::Wood,
            3,
            &pavement,
        );
    let stone_starved = count_stone_storage(colony) >= 1
        && colony.stockpile.get(Resource::Stone) == 0
        && colony.stockpile.get(Resource::StoneBrick) < needed_bricks
        && !has_paved_near_node(
            colony,
            &knowledge,
            crate::voxel::block::Block::Stone,
            3,
            &pavement,
        );
    let iron_starved = colony.has_storage_for(Resource::IronOre)
        && colony.stockpile.get(Resource::IronOre) == 0
        && colony.stockpile.get(Resource::IronIngot) < needed_ingots
        && !has_paved_near_node(
            colony,
            &knowledge,
            crate::voxel::block::Block::IronOre,
            3,
            &pavement,
        );
    let crystal_starved = colony.has_storage_for(Resource::AetherCrystal)
        && colony.stockpile.get(Resource::AetherCrystal) == 0
        && colony.stockpile.get(Resource::AetherCell) < needed_cells
        && !has_paved_near_node(
            colony,
            &knowledge,
            crate::voxel::block::Block::AetherCore,
            3,
            &pavement,
        );
    // 1. Local starter streets for any satellite city that has < 6 nearby road
    //    tiles (so Solis Ridge / Timberfall immediately pave local avenues to
    //    their own quarries/forests/ores without waiting for an ocean bridge!).
    // 2. Unconnected satellite CityHubs (inter-city highway / ocean bridges).
    // 3. Distant buildings + active harvestable resource nodes around ALL hubs.
    let mut targets: Vec<(TileCoord, bool)> = Vec::new();
    // A raw resource needed by the active Launchpad/stage gets first choice
    // of corridor slots. Other starved resources follow below, so abundant
    // or irrelevant nodes cannot displace the active space-program deficit.
    let mut space_prioritized_blocks = Vec::new();
    // A smelter with ore but no fuel is an immediate Wood rescue, even when
    // the active space purchase names another raw resource first.
    if smelter_needs_wood && wood_starved {
        push_pavement_rescue_targets(
            colony,
            &knowledge,
            &mut targets,
            crate::voxel::block::Block::Wood,
            &pavement,
            &nearest_hub_dist,
        );
        space_prioritized_blocks.push(crate::voxel::block::Block::Wood);
    }
    for &(resource, _) in &space_cost {
        let candidate = match resource {
            Resource::Planks => Some((crate::voxel::block::Block::Wood, wood_starved)),
            Resource::StoneBrick => Some((crate::voxel::block::Block::Stone, stone_starved)),
            Resource::IronIngot => Some((crate::voxel::block::Block::IronOre, iron_starved)),
            Resource::AetherCell => {
                Some((crate::voxel::block::Block::AetherCore, crystal_starved))
            }
            _ => None,
        };
        if let Some((block, true)) = candidate
            && !space_prioritized_blocks.contains(&block)
        {
            push_pavement_rescue_targets(
                colony,
                &knowledge,
                &mut targets,
                block,
                &pavement,
                &nearest_hub_dist,
            );
            space_prioritized_blocks.push(block);
        }
    }
    // 0. IDLE-CAPITAL RESCUE: if the Capital's connected component has living
    //    harvesters, ZERO reachable harvestable nodes, and ZERO workable
    //    blueprints (e.g. 13 bots sitting Idle on +Y while a 1-bot satellite
    //    on -X hogs the queue!), put the Capital's nearest unreached resource
    //    nodes FIRST so the main workforce never stalls!
    let core_has_bots = colony
        .bots
        .iter()
        .filter(|b| colony.is_tile_discovered(b.tile))
        .any(|b| b.kind.harvests() && !b.is_depleted() && knowledge.same_component(b.tile, core));
    let core_has_workable_bp = colony.blueprints.iter().any(|bp| {
        crate::sim::bot::blueprint_workable(colony, bp) && knowledge.can_work_from(core, bp.tile)
    });
    let core_has_node = colony
        .known_nodes()
        .any(|n| harvest_node_ready(colony, &knowledge, core, tier, n));
    if core_has_bots && !core_has_workable_bp && !core_has_node {
        let need_wood = colony.stockpile.get(Resource::Wood) == 0
            && colony.stockpile.get(Resource::Planks) < 12;
        let mut core_nodes: Vec<(i64, TileCoord)> = colony
            .known_nodes()
            .filter(|n| {
                crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                    && n.kind.yields().is_some_and(|r| colony.has_storage_for(r))
                    && !harvest_node_ready(colony, &knowledge, core, tier, n)
            })
            .map(|n| {
                let bonus = if need_wood && n.kind == crate::voxel::block::Block::Wood {
                    -10
                } else {
                    0
                };
                (dist2(n.tile, core) + bonus, n.tile)
            })
            .collect();
        core_nodes.sort_by_key(|&(s, _)| s);
        for (_, t) in core_nodes.into_iter().take(4) {
            targets.push((t, false));
        }
    }
    // Remaining starvation rescues follow the capital/active-space targets,
    // before satellite streets, unconnected hubs, or generic road targets.
    for (block, starved) in [
        (crate::voxel::block::Block::Wood, wood_starved),
        (crate::voxel::block::Block::Stone, stone_starved),
        (crate::voxel::block::Block::IronOre, iron_starved),
        (crate::voxel::block::Block::AetherCore, crystal_starved),
    ] {
        if starved && !space_prioritized_blocks.contains(&block) {
            push_pavement_rescue_targets(
                colony,
                &knowledge,
                &mut targets,
                block,
                &pavement,
                &nearest_hub_dist,
            );
        }
    }
    for &hub in hubs.iter().skip(1) {
        // Only queue local satellite streets if a harvester bot actually lives
        // on that continent AND this satellite doesn't already have >= 3
        // blueprints queued (prevents a 1-bot outpost from monopolizing all 18
        // blueprint slots and starving the Capital!).
        let has_local_bot = colony
            .bots
            .iter()
            .filter(|b| colony.is_tile_discovered(b.tile))
            .any(|b| b.kind.harvests() && !b.is_depleted() && knowledge.same_component(b.tile, hub));
        if !has_local_bot {
            continue;
        }
        let local_pending = colony
            .blueprints
            .iter()
            .filter(|bp| dist2(bp.tile, hub) <= 16)
            .count();
        if local_pending >= 3 {
            continue;
        }
        let local_roads = colony
            .buildings
            .iter()
            .filter(|b| {
                b.kind == Building::Road
                    && colony.is_tile_discovered(b.tile)
                    && dist2(b.tile, hub) <= 10
            })
            .count();
        if local_roads < 6 {
            let mut local_nodes: Vec<TileCoord> = colony
                .known_nodes()
                .filter(|n| {
                    dist2(n.tile, hub) <= 14
                        && crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                        && n.kind.yields().is_some_and(|r| colony.has_storage_for(r))
                })
                .map(|n| n.tile)
                .collect();
            local_nodes.sort_by_key(|t| dist2(*t, hub));
            for t in local_nodes.into_iter().take(4) {
                targets.push((t, true));
            }
        }
    }
    // M19 Rally / Expand banner: right after the local starter streets,
    // engineer the highway/bridge corridor straight toward the banner
    // (BFS seeded from the capital network only — `false`).
    if let Some(rally) = colony.rally_tile
        && colony.is_tile_discovered(rally)
    {
        targets.push((rally, false));
    }
    let mut unconnected_hubs: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::CityHub && colony.is_tile_discovered(b.tile))
        .filter(|b| {
            ![(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|&(du, dv)| {
                let nb = crate::voxel::step_tile(b.tile, du, dv);
                colony.buildings.iter().any(|r| {
                    r.kind == Building::Road
                        && r.tile == nb
                        && colony.is_tile_discovered(r.tile)
                })
            })
        })
        .map(|b| b.tile)
        .collect();
    unconnected_hubs.sort_by_key(|t| dist2(*t, core));
    for h in unconnected_hubs {
        targets.push((h, false));
    }
    let mut far_buildings: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| {
            b.kind != Building::Road
                && b.kind != Building::ColonyCore
                && b.kind != Building::CityHub
                && colony.is_tile_discovered(b.tile)
        })
        .filter(|b| dist2(b.tile, core) >= 5)
        .map(|b| b.tile)
        .collect();
    far_buildings.sort_by_key(|t| nearest_hub_dist(*t));
    let mut active_nodes: Vec<TileCoord> = colony
        .known_nodes()
        .filter(|n| {
            crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                && n.kind.yields().is_some_and(|r| colony.has_storage_for(r))
        })
        .map(|n| n.tile)
        .collect();
    active_nodes.sort_by_key(|t| nearest_hub_dist(*t));
    let mut other_buildings: Vec<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| {
            b.kind != Building::Road
                && b.kind != Building::ColonyCore
                && b.kind != Building::CityHub
                && colony.is_tile_discovered(b.tile)
        })
        .filter(|b| dist2(b.tile, core) < 5)
        .map(|b| b.tile)
        .collect();
    other_buildings.sort_by_key(|t| dist2(*t, core));
    let mut all_nodes: Vec<TileCoord> = colony.known_nodes().map(|n| n.tile).collect();
    all_nodes.sort_by_key(|t| nearest_hub_dist(*t));
    for t in far_buildings.into_iter().take(4) {
        targets.push((t, true));
    }
    for t in active_nodes.into_iter().take(6) {
        targets.push((t, true));
    }
    for t in other_buildings.into_iter().take(2) {
        targets.push((t, true));
    }
    for t in all_nodes.into_iter().take(4) {
        targets.push((t, true));
    }
    let Some(&(target, _)) = targets.first() else {
        return fail("Nothing to connect with a road".into());
    };
    // M17: anti-spam — the AI must not queue 1,000 blueprints before bots
    // build them. M18: prune dead ghosts first so a queue full of unreachable
    // earthworks can never wedge the colony (>= 14 => start pruning).
    if colony.blueprints.len() >= 14 {
        colony.prune_dead_blueprints();
    }
    if colony.blueprints.len() >= 18 {
        return fail("Engineering queue busy".into());
    }
    // M17: the corridor deck is the capital hub's deck elevation (flat
    // ground level); every corridor tile is classified against it.
    // Don't over-commit more brick-costing Road/Ramp blueprints than bricks
    // actually on hand (otherwise 18 unpaid Road ghosts clog the queue when
    // StoneBricks hit 0, blocking free Cut earthworks to new forests/quarries!).
    let deck_h = colony.road_deck_h(core);
    let mut pending_brick_bps = colony
        .blueprints
        .iter()
        .filter(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Road { .. } | BlueprintKind::Ramp
            )
        })
        .count() as u32;
    let mut pending_fill_bps = colony
        .blueprints
        .iter()
        .filter(|bp| matches!(bp.kind, BlueprintKind::Fill { .. }))
        .count() as u32;
    let total_bricks = colony.stockpile.get(Resource::StoneBrick);
    let total_dirt = colony.stockpile.get(Resource::Dirt);
    let total_fill = total_dirt + colony.stockpile.get(Resource::Stone);
    let saving_launchpad_bricks = colony.can_queue_launchpad() && total_bricks < 16;
    let mut queued = 0usize;
    let mut chosen = target;
    let mut primary_engineering_blocked = false;
    let mut corridor_tiles = std::collections::HashSet::new();
    'pave: for (target_index, &(t, include_all_hubs)) in targets.iter().take(8).enumerate() {
        let max_pops = if target_index == 0 { 25_000 } else { 4_000 };
        let line = road_line_from(
            colony,
            &knowledge,
            t,
            include_all_hubs,
            saving_launchpad_bricks,
            preserve_bricks,
            max_pops,
        );
        // Only the primary corridor may blacklist borrow tiles. Blacklisting
        // every target's line isolates small islands and blocks all earthworks.
        if target_index == 0 {
            for &lt in &line {
                corridor_tiles.insert(lt);
            }
        }
        if line.is_empty() {
            continue;
        }
        let seed_tile = line[0];
        let mut cur_h = colony.walk_elevation(seed_tile).unwrap_or(deck_h);
        // Roads queued during this action are not in colony.road_decks yet.
        // Remember their decks so the next tile can attach to them without
        // mistaking an unbuilt elevated Road for walkable ground.
        let mut planned_roads = std::collections::HashMap::new();
        for (line_index, tile) in line.iter().enumerate().skip(1) {
            let tile = *tile;
            let previous_tile = line[line_index - 1];
            if tile == t && colony.world.node_at(tile).is_some() {
                break;
            }
            if queued >= MAX_ROAD_TILES_PER_ACTION {
                break 'pave; // M13: max 3 tiles per action.
            }
            let existing_blueprint = colony
                .blueprints
                .iter()
                .find(|b| b.tile == tile)
                .map(|b| b.kind);
            let occupied = colony.buildings.iter().any(|b| b.tile == tile)
                || existing_blueprint.is_some();
            if occupied {
                if let Some(kind) = existing_blueprint {
                    let existing_blueprint_workable = colony.blueprints.iter().any(|bp| {
                        bp.tile == tile && colony.blueprint_is_workable(bp)
                    });
                    match kind {
                        // An elevation change is a barrier until it is built.
                        // In particular, never continue into a Road at the new
                        // deck height on the far side of an unbuilt Ramp/Cut/
                        // Fill/Tunnel.
                        BlueprintKind::Cut { .. }
                        | BlueprintKind::Fill { .. }
                        | BlueprintKind::Ramp
                        | BlueprintKind::Tunnel { .. } => {
                            if target_index == 0 && existing_blueprint_workable {
                                primary_engineering_blocked = true;
                                break 'pave;
                            }
                            break;
                        }
                        BlueprintKind::Road { deck_h } => {
                            // A Road on already-flat, reachable ground does
                            // not change navigation, so a short chain of flat
                            // Road jobs is safe.  Elevated Roads are barriers
                            // until their deck physically exists.
                            if colony.is_reachable(tile)
                                && colony.walk_elevation(tile) == Some(deck_h)
                            {
                                cur_h = deck_h;
                                continue;
                            }
                            if target_index == 0 && existing_blueprint_workable {
                                primary_engineering_blocked = true;
                                break 'pave;
                            }
                            break;
                        }
                        BlueprintKind::Build { .. } | BlueprintKind::RocketStage { .. } => {}
                    }
                }
                if colony.is_reachable(tile)
                    && (include_all_hubs || colony.same_component(core, tile))
                    && let Some(wh) = colony.walk_elevation(tile)
                {
                    cur_h = wh;
                    continue;
                }
                break;
            }
            let mut bricks_avail = total_bricks > pending_brick_bps;
            let mut flat_bricks = if colony.stockpile.get(Resource::Stone) == 0
                && stone_mining_stalled < 120
            {
                total_bricks > pending_brick_bps + 2
            } else {
                bricks_avail
            };
            if preserve_bricks {
                flat_bricks = false;
                bricks_avail = false;
            } else if saving_launchpad_bricks {
                flat_bricks = false;
                if total_fill >= 1 || stone_mining_stalled < 240 {
                    bricks_avail = false;
                }
            }
            let fill_avail = total_fill > pending_fill_bps;
            // Keep 2 Dirt reserved for Fill earthworks so dirt_borrow -> Fill
            // bridges across valleys are never hijacked by flat dirt paving.
            let flat_road_dirt = total_dirt > pending_fill_bps + 2;
            let blueprint = corridor_blueprint(
                colony,
                tile,
                cur_h,
                bricks_avail,
                flat_bricks,
                fill_avail,
                flat_road_dirt,
            );
            if let Some(kind) = blueprint {
                if matches!(kind, BlueprintKind::Cut { .. } | BlueprintKind::Fill { .. })
                    && colony.same_component(seed_tile, tile)
                {
                    match colony.walk_elevation(tile) {
                        Some(wh) if wh == cur_h => {
                            cur_h = wh;
                            continue;
                        }
                        Some(wh) => {
                            let ramp_connects = wh.abs_diff(cur_h) <= 1
                                && colony.buildings.iter().any(|b| {
                                    b.kind == Building::Ramp
                                        && (b.tile == previous_tile || b.tile == tile)
                                });
                            if !ramp_connects {
                                break;
                            }
                            cur_h = wh;
                            continue;
                        }
                        None => break,
                    }
                }
                // Every new earthwork must touch the live network.  Roads have
                // the stronger deck-height rule below; the other kinds only
                // need a reachable work position adjacent to them.
                let adjacent_to_network = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|&(du, dv)| {
                        let nb = crate::voxel::step_tile(tile, du, dv);
                        colony.is_reachable(nb)
                            || planned_roads.contains_key(&nb)
                    });
                let road_attached = match kind {
                    BlueprintKind::Road { deck_h } => {
                        [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
                            .iter()
                            .any(|&(du, dv)| {
                                let nb = crate::voxel::step_tile(tile, du, dv);
                                if planned_roads.get(&nb) == Some(&deck_h) {
                                    return true;
                                }
                                if !colony.is_reachable(nb) {
                                    return false;
                                }
                                match colony.walk_elevation(nb) {
                                    Some(h) if h == deck_h => true,
                                    Some(h) => {
                                        h.abs_diff(deck_h) <= 1
                                            && colony.buildings.iter().any(|b| {
                                                b.tile == nb && b.kind == Building::Ramp
                                            })
                                    }
                                    None => false,
                                }
                            })
                    }
                    _ => adjacent_to_network,
                };
                if !road_attached {
                    break;
                }
                if colony.queue_blueprint(tile, kind) {
                    if matches!(kind, BlueprintKind::Fill { .. }) {
                        colony.filled_tiles.insert(tile);
                    }
                    if matches!(kind, BlueprintKind::Ramp)
                        || matches!(kind, BlueprintKind::Road { .. }) && bricks_avail
                    {
                        pending_brick_bps += 1;
                    } else if matches!(kind, BlueprintKind::Fill { .. } | BlueprintKind::Road { .. }) {
                        pending_fill_bps += 1;
                    }
                    if let BlueprintKind::Road { deck_h } = kind {
                        planned_roads.insert(tile, deck_h);
                    }
                    queued += 1;
                    chosen = t;
                    // Stop at the transition.  The next action will re-plan
                    // from the physically completed network, not from a ghost.
                    if matches!(
                        kind,
                        BlueprintKind::Ramp
                            | BlueprintKind::Cut { .. }
                            | BlueprintKind::Fill { .. }
                            | BlueprintKind::Tunnel { .. }
                    ) {
                        break;
                    }
                    continue;
                }
                break;
            }
            // Already-flat ground in a reachable component needs no
            // earthworks, including a satellite's own flat ground.
            if colony.is_reachable(tile)
                && (include_all_hubs || colony.same_component(core, tile))
                && let Some(wh) = colony.walk_elevation(tile)
            {
                cur_h = wh;
                continue;
            }
            break;
        }
    }
    // Do not route around a live engineering job on the primary corridor:
    // doing so starves the very Ramp/Cut/Fill the bots need to finish.
    if queued == 0 && primary_engineering_blocked && !colony.blueprints.is_empty() {
        colony.prune_dead_blueprints();
        return fail("Engineering queue busy".into());
    }
    // queue_blueprint records work_reach at insertion time.  If the new
    // jobs did not produce a workable blueprint, remove those ghosts before
    // the fallback earthworks instead of returning success with nothing to do.
    if queued > 0 && !colony.has_any_workable_blueprint() {
        colony.prune_dead_blueprints();
        queued = 0;
    }
    if queued == 0 && colony.blueprints.len() < 4 {
        let mut bricks_avail = total_bricks > pending_brick_bps;
        if preserve_bricks
            || (saving_launchpad_bricks && (total_fill >= 1 || stone_mining_stalled < 240))
        {
            bricks_avail = false;
        }
        let fill_avail = total_fill > pending_fill_bps;
        if let Some(tile) =
            frontier_expand_fallback(colony, targets[0].0, bricks_avail, fill_avail)
        {
            queued = 1;
            chosen = tile;
        }
    }
    if queued == 0
        && !colony
            .blueprints
            .iter()
            .any(|bp| matches!(bp.kind, BlueprintKind::Cut { .. }))
    {
        queued = free_hill_cut(colony);
        chosen = targets[0].0;
    }
    if queued == 0
        && colony.stockpile.get(Resource::StoneBrick) == 0
        && colony.stockpile.get(Resource::Dirt) + colony.stockpile.get(Resource::Stone) < 4
        && !colony
            .blueprints
            .iter()
            .any(|bp| matches!(bp.kind, BlueprintKind::Cut { .. }))
    {
        // M18/M21 FALLBACK 2: island plateau ringed 360 degrees by lower
        // valleys/beaches with too little fill material -> dig ONE grass
        // voxel off the plateau edge AWAY from the planned road corridor for
        // +1 Dirt. A causeway can need six layers, so borrow while the colony
        // has fewer than four units rather than stranding at two.
        if let Some(tile) = dirt_borrow_tile(colony, targets[0].0, &corridor_tiles) {
            let target_h = colony.world.height(tile).saturating_sub(1);
            if colony.queue_blueprint(tile, BlueprintKind::Cut { target_h }) {
                queued = 1;
                chosen = tile;
            }
        }
    }
    if !colony.has_any_workable_blueprint() {
        // Do not report a successful engineering action when every newly
        // queued job was unreachable and has just been pruned.
        colony.prune_dead_blueprints();
        if queued > 0 {
            queued = 0;
        }
    }
    if queued == 0 {
        return fail("No valid engineering tiles toward target".into());
    }
    ok(
        format!(
            "Queued {queued} engineering blueprints -> {} ({},{})",
            chosen.face.name(),
            chosen.u,
            chosen.v
        ),
        Some(chosen),
        FeedKind::Road,
    )
}

/// M17: classify one corridor tile into the right earthworks blueprint
/// against the corridor `deck_h`:
/// - `terrain_h == deck_h` -> `Road { deck_h }` (1 StoneBrick)
/// - `terrain_h < deck_h` -> `Fill { deck_h }` (1 layer up, Dirt/Stone)
///   when it is a 1-step dip with material, else a level `Road { deck_h }`
///   VIADUCT
/// - `terrain_h == deck_h + 1` -> `Ramp` (bricks) else `Cut { deck_h }`
/// - `terrain_h >= deck_h + 2` -> `Tunnel { floor_h: deck_h }` through the
///   mountain (WoodPick+) when it is a real peak, else `Cut { deck_h }`
fn corridor_blueprint(
    colony: &Colony,
    tile: TileCoord,
    deck_h: u8,
    bricks: bool,
    flat_bricks: bool,
    fill_material: bool,
    flat_road_dirt: bool,
) -> Option<BlueprintKind> {
    let terrain_h = colony.world.height(tile);
    let can_cut = crate::sim::tools::ToolInventory::can_mine(
        colony.tools.effective(),
        colony.world.surface_block(tile),
    );
    if terrain_h == deck_h {
        if flat_bricks || (flat_road_dirt && !bricks) {
            Some(BlueprintKind::Road { deck_h })
        } else {
            None
        }
    } else if terrain_h < deck_h {
        if terrain_h + 1 == deck_h {
            let lands_on_plain = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|&(du, dv)| {
                let nb = crate::voxel::step_tile(tile, du, dv);
                !colony.world.is_water(nb) && colony.world.height(nb) == terrain_h
            });
            if fill_material {
                // Fill works on water too: complete_blueprint raises the
                // voxel and paints Dirt once it reaches the surface.
                Some(BlueprintKind::Fill { target_h: deck_h })
            } else if bricks && !colony.world.is_water(tile) && lands_on_plain {
                Some(BlueprintKind::Ramp)
            } else if bricks {
                Some(BlueprintKind::Road { deck_h })
            } else {
                None
            }
        } else if bricks {
            Some(BlueprintKind::Road { deck_h }) // level viaduct bridge over ocean / deep valley
        } else if fill_material && deck_h.saturating_sub(terrain_h) <= 6 {
            // M21: out of Bricks, use Dirt/Stone to reclaim water and dry
            // coastal dips up to six layers below the deck.
            Some(BlueprintKind::Fill { target_h: deck_h })
        } else {
            None
        }
    } else if terrain_h == deck_h + 1 {
        if bricks {
            Some(BlueprintKind::Ramp)
        } else if can_cut {
            Some(BlueprintKind::Cut { target_h: deck_h })
        } else {
            None
        }
    } else if terrain_h >= deck_h + 3 && colony.tools.effective() >= 1 {
        Some(BlueprintKind::Tunnel { floor_h: deck_h })
    } else if can_cut {
        Some(BlueprintKind::Cut { target_h: deck_h })
    } else {
        None
    }
}

// ------------------------------------------------- M20 manual highway planner

/// M20: max highway corridor tiles queued per manual [`plan_highway_between`]
/// action (the player draws ONE point-to-point highway at a time).
pub const MAX_MANUAL_HIGHWAY_TILES: usize = 24;

/// M20: shortest civil-engineering corridor from `start` to `goal` using the
/// SAME material-aware costs as [`road_line_from`] (flat 1, bridge/fill 2,
/// ramp/cut 2..3, tunnel/hill 5, un-cuttable peak / un-fillable dip 90).
fn highway_line_between(colony: &Colony, start: TileCoord, goal: TileCoord) -> Vec<TileCoord> {
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, HashMap};
    let deck_h = colony.road_deck_h(start);
    let tier = colony.tools.effective();
    let pending_brick_bps = colony
        .blueprints
        .iter()
        .filter(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Road { .. } | BlueprintKind::Ramp
            )
        })
        .count() as u32;
    let pending_fill_bps = colony
        .blueprints
        .iter()
        .filter(|bp| matches!(bp.kind, BlueprintKind::Fill { .. }))
        .count() as u32;
    let bricks_avail = colony.stockpile.get(Resource::StoneBrick) > pending_brick_bps;
    let fill_avail = colony.stockpile.get(Resource::Dirt) + colony.stockpile.get(Resource::Stone)
        > pending_fill_bps;
    let mut heap: BinaryHeap<Reverse<(u32, TileCoord)>> = BinaryHeap::new();
    let mut best: HashMap<TileCoord, u32> = HashMap::new();
    let mut came: HashMap<TileCoord, TileCoord> = HashMap::new();
    best.insert(start, 0);
    heap.push(Reverse((0, start)));
    while let Some(Reverse((cost, c))) = heap.pop() {
        if c == goal {
            break;
        }
        if cost > *best.get(&c).unwrap_or(&u32::MAX) {
            continue;
        }
        for (du, dv) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)] {
            let n = crate::voxel::step_tile(c, du, dv);
            let h = colony.world.height(n);
            let can_cut = crate::sim::tools::ToolInventory::can_mine(tier, colony.world.surface_block(n));
            let step_w: u32 = if n == goal || colony.road_decks.contains_key(&n) || h == deck_h {
                1 // flat ground or an existing deck
            } else if h < deck_h {
                if bricks_avail
                    || (deck_h.saturating_sub(h) <= 2 && !colony.world.is_water(n) && fill_avail)
                {
                    2 // bridgeable viaduct / fillable 1-2 step dip or h=5 beach
                } else {
                    90 // NO bricks AND no fill material: un-crossable dip!
                }
            } else if h == deck_h + 1 {
                if bricks_avail || can_cut {
                    2 // ramp, or a FREE Cut (yields +1 Dirt / +1 Stone)
                } else {
                    90 // no bricks and nothing to cut here
                }
            } else if (h >= deck_h + 3 && tier >= 1) || can_cut {
                5 // tunnelable peak or cuttable hill
            } else {
                90 // un-minable mountain peak -> route around it!
            };
            let next_cost = cost.saturating_add(step_w);
            if next_cost < *best.get(&n).unwrap_or(&u32::MAX) {
                best.insert(n, next_cost);
                came.insert(n, c);
                heap.push(Reverse((next_cost, n)));
            }
        }
    }
    if goal != start && !came.contains_key(&goal) && !best.contains_key(&goal) {
        return Vec::new();
    }
    let mut path = vec![goal];
    let mut c = goal;
    while c != start {
        match came.get(&c) {
            Some(&p) => {
                path.push(p);
                c = p;
            }
            None => break,
        }
    }
    path.reverse();
    path
}

/// M20 manual Build tool: plan a smart point-to-point highway from `start`
/// to `goal` — the SAME material-aware civil-engineering Dijkstra corridor
/// as `PlaceRoad`, seeded from the pinned start tile. Walks the corridor,
/// classifies every unoccupied tile with [`corridor_blueprint`] against the
/// start deck elevation (respecting pending brick/fill blueprints so the
/// colony never over-commits), queues up to `MAX_MANUAL_HIGHWAY_TILES`
/// blueprints and breaks on unwalkable gaps.
pub fn plan_highway_between(
    colony: &mut Colony,
    start: TileCoord,
    goal: TileCoord,
) -> ActionResult {
    colony.sync_reachable();
    let deck_h = colony.road_deck_h(start);
    let corridor = highway_line_between(colony, start, goal);
    let mut pending_brick_bps = colony
        .blueprints
        .iter()
        .filter(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Road { .. } | BlueprintKind::Ramp
            )
        })
        .count() as u32;
    let mut pending_fill_bps = colony
        .blueprints
        .iter()
        .filter(|bp| matches!(bp.kind, BlueprintKind::Fill { .. }))
        .count() as u32;
    let total_bricks = colony.stockpile.get(Resource::StoneBrick);
    let total_dirt = colony.stockpile.get(Resource::Dirt);
    let total_fill = total_dirt + colony.stockpile.get(Resource::Stone);
    let mut queued = 0usize;
    for tile in corridor {
        if queued >= MAX_MANUAL_HIGHWAY_TILES {
            break;
        }
        let occupied = colony.buildings.iter().any(|b| b.tile == tile)
            || colony.blueprints.iter().any(|b| b.tile == tile);
        if occupied {
            continue; // already built / already planned: skip.
        }
        let bricks_avail = total_bricks > pending_brick_bps;
        let fill_avail = total_fill > pending_fill_bps;
        let flat_road_dirt = total_dirt > pending_fill_bps;
        match corridor_blueprint(
            colony,
            tile,
            deck_h,
            bricks_avail,
            bricks_avail,
            fill_avail,
            flat_road_dirt,
        ) {
            Some(kind) => {
                // Direct push: Build/road sites bypass the MAX_BLUEPRINTS
                // earthworks cap (the corridor length caps it instead).
                colony.blueprints.push(Blueprint {
                    tile,
                    kind,
                    progress: 0.0,
                });
                if matches!(kind, BlueprintKind::Road { .. }) && !bricks_avail {
                    pending_fill_bps += 1;
                } else if matches!(kind, BlueprintKind::Road { .. } | BlueprintKind::Ramp) {
                    pending_brick_bps += 1;
                } else if matches!(kind, BlueprintKind::Fill { .. }) {
                    pending_fill_bps += 1;
                }
                queued += 1;
            }
            // M20: unwalkable gap — only continue across already-flat tiles
            // in the same component when Bricks are unavailable (bots walk
            // right over flat ground to reach the far side).
            None => {
                let flat_same_component = colony.world.height(tile) == deck_h
                    && colony.same_component(start, tile);
                if !bricks_avail && flat_same_component {
                    continue;
                }
                break;
            }
        }
    }
    if queued == 0 {
        return fail("No highway tiles could be queued".into());
    }
    ok(
        format!(
            "Planned {queued} highway blueprints -> {} ({},{})",
            goal.face.name(),
            goal.u,
            goal.v
        ),
        Some(goal),
        FeedKind::Road,
    )
}

/// M22 Pass B: pure READ-ONLY highway preview — runs the exact same
/// Dijkstra corridor (`highway_line_between`) + `corridor_blueprint`
/// classification as [`plan_highway_between`] WITHOUT mutating the colony,
/// returning up to `MAX_MANUAL_HIGHWAY_TILES` `(tile, kind)` pairs for the
/// live hover preview (matches the tiles `plan_highway_between` would queue).
pub fn preview_highway_between(
    colony: &Colony,
    start: TileCoord,
    goal: TileCoord,
) -> Vec<(TileCoord, BlueprintKind)> {
    let deck_h = colony.road_deck_h(start);
    let corridor = highway_line_between(colony, start, goal);
    let pending_brick_bps = colony
        .blueprints
        .iter()
        .filter(|bp| {
            matches!(
                bp.kind,
                BlueprintKind::Road { .. } | BlueprintKind::Ramp
            )
        })
        .count() as u32;
    let pending_fill_bps = colony
        .blueprints
        .iter()
        .filter(|bp| matches!(bp.kind, BlueprintKind::Fill { .. }))
        .count() as u32;
    let total_bricks = colony.stockpile.get(Resource::StoneBrick);
    let total_dirt = colony.stockpile.get(Resource::Dirt);
    let total_fill = total_dirt + colony.stockpile.get(Resource::Stone);
    let mut preview: Vec<(TileCoord, BlueprintKind)> = Vec::new();
    let mut pending_brick_bps = pending_brick_bps;
    let mut pending_fill_bps = pending_fill_bps;
    for tile in corridor {
        if preview.len() >= MAX_MANUAL_HIGHWAY_TILES {
            break;
        }
        let occupied = colony.buildings.iter().any(|b| b.tile == tile)
            || colony.blueprints.iter().any(|b| b.tile == tile);
        if occupied {
            continue; // already built / already planned: skip.
        }
        let bricks_avail = total_bricks > pending_brick_bps;
        let fill_avail = total_fill > pending_fill_bps;
        let flat_road_dirt = total_dirt > pending_fill_bps;
        match corridor_blueprint(
            colony,
            tile,
            deck_h,
            bricks_avail,
            bricks_avail,
            fill_avail,
            flat_road_dirt,
        ) {
            Some(kind) => {
                if matches!(kind, BlueprintKind::Road { .. }) && !bricks_avail {
                    pending_fill_bps += 1;
                } else if matches!(kind, BlueprintKind::Road { .. } | BlueprintKind::Ramp) {
                    pending_brick_bps += 1;
                } else if matches!(kind, BlueprintKind::Fill { .. }) {
                    pending_fill_bps += 1;
                }
                preview.push((tile, kind));
            }
            // Same flat-same-component continuation rule as the planner.
            None => {
                let flat_same_component =
                    colony.world.height(tile) == deck_h && colony.same_component(start, tile);
                if !bricks_avail && flat_same_component {
                    continue;
                }
                break;
            }
        }
    }
    preview
}

/// Known, living harvesters are the only bots that may activate an
/// engineering component. Hidden or depleted bots must not create work.
fn active_harvester_origins(
    colony: &Colony,
    knowledge: &PlanningKnowledge,
) -> Vec<TileCoord> {
    knowledge
        .known_bots(&colony.bots)
        .filter(|b| b.kind.harvests() && !b.is_depleted())
        .map(|b| b.tile)
        .collect()
}

/// Terrain edits may never overwrite infrastructure, paid sites, resource
/// nodes, or a bot's current tile. The extra deck/tunnel/filled checks cover
/// state stored outside `buildings`.
fn terrain_edit_protected(
    colony: &Colony,
    knowledge: &PlanningKnowledge,
    tile: TileCoord,
) -> bool {
    r#terraform::building_at(colony, tile).is_some()
        || colony.blueprints.iter().any(|bp| bp.tile == tile)
        || colony.world.node_at(tile).is_some()
        || colony.road_decks.contains_key(&tile)
        || colony.tunnels.contains_key(&tile)
        || colony.filled_tiles.contains(&tile)
        || knowledge
            .known_bots(&colony.bots)
            .any(|b| b.tile == tile)
}

/// Expand any living harvester's reachable frontier into unreached terrain.
/// The fallback considers every face and every physical bridge/earthwork kind,
/// rather than requiring bricks or limiting the search to the capital's core.
fn frontier_expand_fallback(
    colony: &mut Colony,
    target: TileCoord,
    bricks_avail: bool,
    fill_avail: bool,
) -> Option<TileCoord> {
    if !colony.is_tile_discovered(target) {
        return None;
    }
    let knowledge = PlanningKnowledge::new(colony);
    let bricks_avail = bricks_avail && !preserve_space_bricks(colony, &knowledge);
    let active_origins = active_harvester_origins(colony, &knowledge);
    if active_origins.is_empty() {
        return None;
    }

    let mut anchors: Vec<TileCoord> = colony
        .city_hubs()
        .into_iter()
        .filter(|&hub| colony.is_tile_discovered(hub))
        .collect();
    anchors.extend(
        colony
            .buildings
            .iter()
            .filter(|b| {
                b.kind == Building::ChargingStation && colony.is_tile_discovered(b.tile)
            })
            .map(|b| b.tile),
    );

    let tier = colony.tools.effective();
    let mut best_closer: Option<((usize, usize, usize), TileCoord, BlueprintKind)> = None;
    let mut best_sideways: Option<((usize, usize, usize), TileCoord, BlueprintKind)> = None;
    let mut best_resource_cut: Option<((usize, usize, usize), TileCoord)> = None;
    for face in crate::voxel::Face::ALL {
        for v in 0..crate::voxel::FACE_N {
            for u in 0..crate::voxel::FACE_N {
                let tile_u = TileCoord::new(face, u, v);
                if !colony.is_tile_discovered(tile_u) {
                    continue;
                }
                if !active_origins
                    .iter()
                    .any(|&origin| knowledge.same_component(origin, tile_u))
                {
                    continue;
                }
                let Some(uh) = colony.walk_elevation(tile_u) else {
                    continue;
                };
                for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                    let tile_v = crate::voxel::step_tile(tile_u, du, dv);
                    if !colony.is_tile_discovered(tile_v) {
                        continue;
                    }
                    let dist_u = crate::sim::pathfinding::heuristic(tile_u, target);
                    let dist_v = crate::sim::pathfinding::heuristic(tile_v, target);
                    if knowledge.same_component(tile_u, tile_v) {
                        continue;
                    }
                    if !active_origins
                        .iter()
                        .any(|&origin| knowledge.can_work_from(origin, tile_v))
                        || terrain_edit_protected(colony, &knowledge, tile_v)
                    {
                        continue;
                    }
                    let vh = colony.world.height(tile_v);
                    // If no bridge/fill/cut corridor is possible, a single
                    // legal frontier cut still gives the colony real Dirt or
                    // Stone instead of returning a misleading dead end.
                    if !colony.world.is_water(tile_v)
                        && vh > crate::voxel::SEA_LEVEL
                        && crate::sim::tools::ToolInventory::can_mine(
                            tier,
                            colony.world.surface_block(tile_v),
                        )
                    {
                        let key = (dist_v, 0, tile_v.index());
                        let is_better = best_resource_cut
                            .as_ref()
                            .is_none_or(|(best_key, _)| key < *best_key);
                        if is_better {
                            best_resource_cut = Some((key, tile_v));
                        }
                    }
                    if dist_v > dist_u {
                        continue;
                    }
                    let kind = if vh < uh {
                        if fill_avail && uh.saturating_sub(vh) <= 6 {
                            Some(BlueprintKind::Fill { target_h: uh })
                        } else if bricks_avail {
                            Some(BlueprintKind::Road { deck_h: uh })
                        } else {
                            None
                        }
                    } else if vh == uh + 1 {
                        if bricks_avail && !colony.world.is_water(tile_v) {
                            Some(BlueprintKind::Ramp)
                        } else if crate::sim::tools::ToolInventory::can_mine(
                            tier,
                            colony.world.surface_block(tile_v),
                        ) {
                            Some(BlueprintKind::Cut { target_h: uh })
                        } else {
                            None
                        }
                    } else if vh > uh + 1 {
                        if vh >= uh + 3
                            && tier >= 1
                            && crate::sim::tools::ToolInventory::can_mine(
                                tier,
                                colony.world.surface_block(tile_v),
                            )
                        {
                            Some(BlueprintKind::Tunnel { floor_h: uh })
                        } else if vh <= uh + 2
                            && crate::sim::tools::ToolInventory::can_mine(
                                tier,
                                colony.world.surface_block(tile_v),
                            )
                        {
                            Some(BlueprintKind::Cut { target_h: uh })
                        } else {
                            None
                        }
                    } else if !colony.world.is_water(tile_v) && (bricks_avail || fill_avail) {
                        Some(BlueprintKind::Road { deck_h: uh })
                    } else {
                        None
                    };
                    let Some(kind) = kind else {
                        continue;
                    };
                    let min_dist_to_anchor = anchors
                        .iter()
                        .map(|&anchor| crate::sim::pathfinding::heuristic(tile_v, anchor))
                        .min()
                        .unwrap_or(0);
                    let elevation_penalty =
                        if uh == colony.road_deck_h(colony.core_tile) {
                            0
                        } else {
                            2
                        };
                    let cut_penalty = if matches!(kind, BlueprintKind::Cut { .. }) {
                        1
                    } else {
                        0
                    };
                    let key = (
                        dist_v + min_dist_to_anchor / 4,
                        elevation_penalty + cut_penalty,
                        tile_v.index(),
                    );
                    let best = if dist_v < dist_u {
                        &mut best_closer
                    } else {
                        &mut best_sideways
                    };
                    let is_better = match best.as_ref() {
                        Some((best_key, _, _)) => key < *best_key,
                        None => true,
                    };
                    if is_better {
                        *best = Some((key, tile_v, kind));
                    }
                }
            }
        }
    }

    if let Some((_, tile_v, kind)) = best_closer.or(best_sideways) {
        if colony.queue_blueprint(tile_v, kind) {
            if matches!(kind, BlueprintKind::Fill { .. }) {
                colony.filled_tiles.insert(tile_v);
            }
            return Some(tile_v);
        }
        return None;
    }
    let (_, tile_v) = best_resource_cut?;
    let target_h = colony.world.height(tile_v).saturating_sub(1);
    if colony.queue_blueprint(tile_v, BlueprintKind::Cut { target_h }) {
        Some(tile_v)
    } else {
        None
    }
}

/// M18 FALLBACK 1: free hill-cut on the frontier of ANY known, living
/// harvester component. Cutting an adjacent `h > deck_h` hill costs ZERO
/// bricks, widens the local plateau AND yields real Dirt / Stone, so bots can
/// afterwards `Fill` the valley dips that trapped every corridor. Queue ONE
/// shallow hill, closest to the nearest unreached Wood/Stone node, and remove
/// only one layer per action. Returns how many blueprints were queued.
fn free_hill_cut(colony: &mut Colony) -> usize {
    let knowledge = PlanningKnowledge::new(colony);
    let active_origins = active_harvester_origins(colony, &knowledge);
    if active_origins.is_empty() {
        return 0;
    }
    let tier = colony.tools.effective();
    let heuristic = crate::sim::pathfinding::heuristic;
    let unreached: Vec<TileCoord> = colony
        .known_nodes()
        .filter(|n| {
            matches!(
                n.kind,
                crate::voxel::block::Block::Wood | crate::voxel::block::Block::Stone
            ) && !active_origins
                .iter()
                .any(|&origin| knowledge.can_work_from(origin, n.tile))
        })
        .map(|n| n.tile)
        .collect();
    let mut cands: Vec<(usize, usize, TileCoord)> = Vec::new();
    // Scan the whole known cube-sphere, not a capital-centred radius. Each
    // candidate must be workable from an active component and use that
    // component's own deck elevation.
    for face in crate::voxel::Face::ALL {
        for v in 0..crate::voxel::FACE_N {
            for u in 0..crate::voxel::FACE_N {
                let t = TileCoord::new(face, u, v);
                if !colony.is_tile_discovered(t)
                    || terrain_edit_protected(colony, &knowledge, t)
                {
                    continue;
                }
                let Some((origin, deck_h)) = active_origins.iter().find_map(|&origin| {
                    knowledge
                        .can_work_from(origin, t)
                        .then_some((origin, colony.road_deck_h(origin)))
                }) else {
                    continue;
                };
                let height = colony.world.height(t);
                if colony.world.is_water(t)
                    || height <= deck_h
                    || height > deck_h + 2
                    || !crate::sim::tools::ToolInventory::can_mine(
                        tier,
                        colony.world.surface_block(t),
                    )
                {
                    continue;
                }
                let d = unreached
                    .iter()
                    .map(|&n| heuristic(n, t))
                    .min()
                    .unwrap_or_else(|| heuristic(origin, t));
                cands.push((d, heuristic(origin, t), t));
            }
        }
    }
    cands.sort_by_key(|&(d_unreached, d_origin, t)| {
        (d_unreached + d_origin, d_origin, t.index())
    });
    if let Some(&(_, _, t)) = cands.first() {
        let target_h = colony.world.height(t).saturating_sub(1);
        return usize::from(colony.queue_blueprint(t, BlueprintKind::Cut { target_h }));
    }
    0
}

/// M18 FALLBACK 2 (ultimate): the flat plateau is ringed 360 degrees by lower
/// valleys/beaches AND `Dirt == Stone == Bricks == 0`. Dig ONE grass voxel off
/// a plateau-edge tile AWAY from the planned road corridor (and farthest from
/// `target`) that touches a lower tile: +1 Dirt to fill/bridge the valley
/// without ever cutting and refilling the same corridor tile in a loop.
fn dirt_borrow_tile(
    colony: &Colony,
    target: TileCoord,
    corridor: &std::collections::HashSet<TileCoord>,
) -> Option<TileCoord> {
    let knowledge = PlanningKnowledge::new(colony);
    let active_origins = active_harvester_origins(colony, &knowledge);
    if !colony.is_tile_discovered(target) || active_origins.is_empty() {
        return None;
    }
    let tier = colony.tools.effective();
    let heuristic = crate::sim::pathfinding::heuristic;
    let neighbours = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)];
    let mut best: Option<(usize, usize, TileCoord)> = None;

    // Quarry only a leaf/plateau-edge tile on a known active component. A
    // tile with multiple deck neighbours may be a bridge or junction, so it
    // is not safe to remove. No buildings, paid sites, nodes, roads, tunnels,
    // fills, bots, or active causeway neighbours are touched.
    for face in crate::voxel::Face::ALL {
        for v in 0..crate::voxel::FACE_N {
            for u in 0..crate::voxel::FACE_N {
                let t = TileCoord::new(face, u, v);
                if !colony.is_tile_discovered(t)
                    || corridor.contains(&t)
                    || terrain_edit_protected(colony, &knowledge, t)
                {
                    continue;
                }
                let block = colony.world.surface_block(t);
                if !matches!(
                    block,
                    crate::voxel::block::Block::Grass
                        | crate::voxel::block::Block::Dirt
                        | crate::voxel::block::Block::Sand
                ) || !crate::sim::tools::ToolInventory::can_mine(tier, block)
                {
                    continue;
                }
                let height = colony.world.height(t);
                if colony.world.is_water(t) || height <= crate::voxel::SEA_LEVEL {
                    continue;
                }
                let Some((origin, deck_h)) = active_origins.iter().find_map(|&origin| {
                    if knowledge.same_component(origin, t)
                        && colony.walk_elevation(t) == Some(colony.road_deck_h(origin))
                    {
                        Some((origin, colony.road_deck_h(origin)))
                    } else {
                        None
                    }
                }) else {
                    continue;
                };
                let mut deck_neighbours = 0usize;
                let mut active_causeway = false;
                let mut touches_lower = false;
                for &(du, dv) in &neighbours {
                    let nb = crate::voxel::step_tile(t, du, dv);
                    if !colony.is_tile_discovered(nb) {
                        continue;
                    }
                    if knowledge.same_component(origin, nb)
                        && colony.walk_elevation(nb) == Some(deck_h)
                    {
                        deck_neighbours += 1;
                    }
                    if colony.world.height(nb) < deck_h {
                        touches_lower = true;
                    }
                    if colony.blueprints.iter().any(|bp| {
                        bp.tile == nb
                            && matches!(
                                bp.kind,
                                BlueprintKind::Fill { .. }
                                    | BlueprintKind::Road { .. }
                                    | BlueprintKind::Ramp
                            )
                    }) {
                        active_causeway = true;
                    }
                }
                if deck_neighbours > 1 || active_causeway || !touches_lower {
                    continue;
                }
                // Prefer the side opposite the destination, then the closest
                // active component, without ever selecting the road corridor.
                let dist_target = heuristic(t, target);
                let dist_origin = heuristic(origin, t);
                let better = match best {
                    None => true,
                    Some((best_target, best_origin, _)) => {
                        dist_target > best_target
                            || (dist_target == best_target && dist_origin < best_origin)
                    }
                };
                if better {
                    best = Some((dist_target, dist_origin, t));
                }
            }
        }
    }
    best.map(|(_, _, tile)| tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot() -> Colony {
        Colony::new(11)
    }

    #[test]
    fn phase5_deep_dig_and_core_tunnel_actions_execute() {
        let mut c = boot();
        c.discovered.fill(255);
        c.dig_orders.clear();
        c.tools.unlock_tier(crate::sim::tools::TIER4);
        c.tools.crafted = crate::sim::tools::TIER4;
        c.tech.researched.push(crate::sim::tech::Tech::DeepCoreBoring);
        c.stockpile.add(Resource::IronIngot, 20);
        c.stockpile.add(Resource::AetherCell, 4);
        let shaft_a = crate::voxel::step_tile(c.core_tile, 2, 0);
        let shaft_b = TileCoord::new(crate::voxel::Face::NegY, 30, 30);
        for shaft in [shaft_a, shaft_b] {
            c.buildings.push(crate::sim::buildings::Placed {
                kind: Building::MineShaft,
                tile: shaft,
            });
        }
        c.world.underground.overrides.insert(
            (shaft_a, 6),
            crate::voxel::UndergroundCell::Solid(crate::voxel::block::Block::Uranium),
        );

        let dig = apply_action(&mut c, &GameAction::QueueDeepDig);
        assert!(dig.executed, "{}", dig.label);
        assert!(c.dig_orders.iter().any(|order| order.depth == 6));
        let tunnel = apply_action(&mut c, &GameAction::QueueCoreTunnel);
        assert!(tunnel.executed, "{}", tunnel.label);
        assert_eq!(c.core_tunnels.len(), 1);
    }

    #[test]
    fn district_stamp_places_real_buildings_and_handles_invalid_tiles() {
        let mut c = boot();
        c.discovered.fill(255);
        c.blueprints.clear();
        c.buildings.clear();
        for resource in Resource::ALL {
            c.stockpile.add(resource, 999);
        }
        let center = crate::voxel::step_tile(c.core_tile, 6, 4);
        for du in -1..=3 {
            for dv in -1..=3 {
                c.world
                    .set_height(crate::voxel::step_tile(center, du, dv), 9);
            }
        }
        let result = place_district_stamp(&mut c, DistrictStamp::MiningOutpost, center);
        assert!(result.executed, "{}", result.label);
        assert_eq!(result.tile, Some(center));
        assert_eq!(result.feed, Some(FeedKind::Build));
        assert!(result.label.contains("(2/2 structures)"));
        for (kind, du, dv) in [
            (Building::StoneStorage, 0, 0),
            (Building::ChargingStation, 2, 0),
        ] {
            let tile = crate::voxel::step_tile(center, du, dv);
            assert!(c.blueprints.iter().any(|bp| {
                bp.tile == tile && matches!(bp.kind, BlueprintKind::Build { kind: k } if k == kind)
            }));
        }
        let invalid = place_district_stamp(&mut c, DistrictStamp::MiningOutpost, center);
        assert!(!invalid.executed);
        assert!(invalid.label.contains("(0/2 structures)"));

        let water = crate::voxel::step_tile(c.core_tile, 10, 4);
        for du in 0..=2 {
            for dv in 0..=2 {
                c.world
                    .set_height(crate::voxel::step_tile(water, du, dv), 0);
            }
        }
        let dry = place_district_stamp(&mut c, DistrictStamp::RefineryHub, water);
        assert!(!dry.executed, "{}", dry.label);
        assert!(dry.label.contains("(0/3 structures)"));
    }

    #[test]
    fn button_reasons_report_exact_shortfalls() {
        let mut c = boot();
        let reason = building_block_reason(&c, Building::Sawmill).unwrap();
        assert!(reason.contains("4 more Wood"), "{reason}");
        assert!(reason.contains("have 0"), "{reason}");
        c.stockpile.add(Resource::Wood, 3);
        let reason = building_block_reason(&c, Building::Sawmill).unwrap();
        assert!(reason.contains("1 more Wood"), "{reason}");
        assert!(reason.contains("have 3"), "{reason}");
        c.stockpile.add(Resource::Wood, 1);
        assert_eq!(building_block_reason(&c, Building::Sawmill), None);
        let reason = recruit_block_reason(&c, BotKind::Miner).unwrap();
        assert!(reason.contains("6 more Planks"), "{reason}");
    }

    #[test]
    fn recruit_bot_costs_and_growth_to_cap() {
        let mut c = boot();
        assert_eq!(c.bots.len(), 4);
        // Zero scratch stock: Miner (6 Planks) unaffordable at boot.
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Miner));
        assert!(!r.executed, "{}", r.label);
        c.stockpile.add(Resource::Planks, 6);
        let p0 = c.stockpile.get(Resource::Planks);
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Miner));
        assert!(r.executed, "{}", r.label);
        assert_eq!(r.feed, Some(FeedKind::Bot));
        assert!(r.tile.is_some());
        assert_eq!(c.bots.len(), 5);
        assert_eq!(c.stockpile.get(Resource::Planks), p0 - 6);
        // Trained Researcher: 4 Planks + 4 StoneBrick (not affordable yet).
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Researcher));
        assert!(!r.executed);
        c.stockpile.add(Resource::Planks, 4);
        c.stockpile.add(Resource::StoneBrick, 4);
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Researcher));
        assert!(r.executed, "{}", r.label);
        assert_eq!(c.bots.len(), 6);
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 0);
        // Cap: fill to BOT_CAP, then refuse.
        for _ in 0..BOT_CAP {
            c.stockpile.add(Resource::Planks, 6);
            apply_action(&mut c, &GameAction::RecruitBot(BotKind::Hauler));
        }
        assert_eq!(c.bots.len(), BOT_CAP);
        let r = apply_action(&mut c, &GameAction::RecruitBot(BotKind::Hauler));
        assert!(!r.executed && r.label.contains("capacity"));
    }

    #[test]
    fn place_building_deducts_real_costs() {
        let mut c = boot();
        let smelter0 = c
            .buildings
            .iter()
            .filter(|b| b.kind == Building::Smelter)
            .count();
        // Zero scratch stock: Smelter (8 StoneBrick + 4 Planks) unaffordable.
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::Smelter));
        assert!(!r.executed, "{}", r.label);
        c.stockpile.add(Resource::StoneBrick, 8);
        c.stockpile.add(Resource::Planks, 4);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::Smelter));
        assert!(r.executed, "{}", r.label);
        assert_eq!(r.feed, Some(FeedKind::Build));
        let tile = r.tile.expect("beacon tile");
        // M20: the site was QUEUED (cost deducted upfront) — not placed yet.
        assert!(
            c.blueprints.iter().any(|b| {
                b.tile == tile
                    && matches!(b.kind, BlueprintKind::Build { kind } if kind == Building::Smelter)
            }),
            "Smelter construction site not queued: {:?}",
            c.blueprints
        );
        assert_eq!(c.count_or_planned(Building::Smelter), smelter0 + 1);
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 0);
        // M20: tick until a civil-engineer bot physically finishes it.
        for _ in 0..400 {
            c.tick();
        }
        assert!(
            c.buildings.iter().any(|b| b.kind == Building::Smelter && b.tile == tile),
            "Smelter site never completed"
        );
        // No tech gates: unaffordable until the real costs are stocked.
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::ResearchLab));
        assert!(!r.executed && r.label.contains("needs"));
        c.stockpile.add(Resource::Planks, 6);
        c.stockpile.add(Resource::StoneBrick, 6);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::ResearchLab));
        assert!(r.executed, "{}", r.label);
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 0);
    }

    /// M20: the manual point-to-point highway planner queues valid
    /// corridor blueprints (flat Road decks / Ramp / Cut / Fill) from the
    /// pinned start tile to the goal across hilly terrain.
    #[test]
    fn plan_highway_between_queues_corridor_blueprints() {
        let mut c = boot();
        c.stockpile.add(Resource::StoneBrick, 60);
        c.stockpile.add(Resource::Dirt, 10);
        let start = c.core_tile;
        let goal = crate::voxel::step_tile(c.core_tile, 8, 0);
        let r = plan_highway_between(&mut c, start, goal);
        assert!(r.executed, "{}", r.label);
        assert_eq!(r.feed, Some(FeedKind::Road));
        assert_eq!(r.tile, Some(goal));
        assert!(!c.blueprints.is_empty());
        assert!(c.blueprints.len() <= MAX_MANUAL_HIGHWAY_TILES);
        // Every queued tile is an unoccupied corridor tile (never on top of
        // an existing building) and carries a real earthworks blueprint.
        for bp in &c.blueprints {
            assert!(
                c.buildings.iter().all(|b| b.tile != bp.tile),
                "blueprint on an occupied tile"
            );
            assert!(matches!(
                bp.kind,
                BlueprintKind::Cut { .. }
                    | BlueprintKind::Fill { .. }
                    | BlueprintKind::Road { .. }
                    | BlueprintKind::Ramp
                    | BlueprintKind::Tunnel { .. }
            ));
        }
        // Re-planning the same corridor: every tile is already planned, so
        // nothing new queues (and nothing is lost).
        let n0 = c.blueprints.len();
        let _ = plan_highway_between(&mut c, start, goal);
        assert!(c.blueprints.len() >= n0);
        // Zero bricks: flat tiles queue nothing => descriptive failure.
        let mut c2 = boot();
        c2.stockpile.add(Resource::StoneBrick, 0);
        // Deterministic flat corridor: strip mineral mounds (raised +1
        // voxels) from the first 8 tiles so only flat grass remains.
        c2.world.nodes.retain(|n| {
            crate::sim::pathfinding::heuristic(n.tile, c2.core_tile) > 8
                || !matches!(
                    n.kind,
                    crate::voxel::block::Block::Stone
                        | crate::voxel::block::Block::IronOre
                        | crate::voxel::block::Block::AetherCore
                )
        });
        let r3 = plan_highway_between(&mut c2, start, goal);
        assert!(!r3.executed, "{}", r3.label);
    }

    #[test]
    fn place_road_paves_toward_nearest_building() {
        let mut c = boot();
        // Deterministic flat corridor: keep mineral raises (h+1) off the
        // first tiles around the capital.
        c.world.nodes.retain(|n| {
            crate::sim::pathfinding::heuristic(n.tile, c.core_tile) > 4
                || !matches!(
                    n.kind,
                    crate::voxel::block::Block::Stone
                        | crate::voxel::block::Block::IronOre
                        | crate::voxel::block::Block::AetherCore
                )
        });
        let roads0 = c
            .buildings
            .iter()
            .filter(|b| b.kind == Building::Road)
            .count();
        // Zero scratch stock: flat corridor tiles need bricks for Road
        // decks — but mineral-raised tiles still queue FREE Cut earthworks.
        let r0 = apply_action(&mut c, &GameAction::PlaceRoad);
        if r0.executed {
            assert!(
                c.blueprints
                    .iter()
                    .all(|b| matches!(
                        b.kind,
                        BlueprintKind::Cut { .. } | BlueprintKind::Fill { .. }
                    )),
                "0-brick action queues only free earthworks"
            );
        }
        c.stockpile.add(Resource::StoneBrick, 40);
        c.blueprints.clear(); // drop the 0-brick free-earthworks probes
        let s0 = c.stockpile.get(Resource::StoneBrick);
        let r = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(r.executed, "{}", r.label);
        assert_eq!(r.feed, Some(FeedKind::Road));
        // M17: up to MAX_ROAD_TILES_PER_ACTION blueprints queued immediately.
        assert!(!c.blueprints.is_empty() && c.blueprints.len() <= MAX_ROAD_TILES_PER_ACTION);
        // M17: bots physically build the queued blueprints tile-by-tile.
        for _ in 0..240 {
            c.tick();
        }
        let roads1 = c
            .buildings
            .iter()
            .filter(|b| b.kind == Building::Road)
            .count();
        assert!(roads1 > roads0, "road tiles paved");
        // Every paved tile costs exactly 1 StoneBrick.
        assert!(c.stockpile.get(Resource::StoneBrick) < s0);
    }

    #[test]
    fn preserve_space_bricks_protects_banked_bricks_when_stone_harvestable() {
        let make_colony = |bricks: u32, with_stone: bool| {
            let mut c = boot();
            let core = c.core_tile;
            let deck = c.world.height(core);
            c.world.heights.fill(deck);
            c.world.sync_solid_from_heights();
            c.world.overlay.clear();
            c.world.nodes.clear();
            c.buildings.retain(|b| b.kind == Building::ColonyCore);
            c.buildings.extend([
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
                    tile: crate::voxel::step_tile(core, 0, 5),
                },
            ]);
            c.tech
                .researched
                .push(crate::sim::tech::Tech::OrbitalRocketry);
            c.starship_stage = 2; // Stage 3 needs 12 StoneBrick.
            c.discovered.fill(255);
            c.tools.crafted = 3;
            c.stockpile.counts.clear();
            c.stockpile.add(Resource::Wood, 1);
            c.stockpile.add(Resource::StoneBrick, bricks);
            c.bots.truncate(1);
            c.bots[0].tile = core;
            c.bots[0].energy = c.bots[0].max_energy;
            c.blueprints.clear();
            c.road_decks.clear();
            c.tunnels.clear();
            c.filled_tiles.clear();
            let stone = crate::voxel::step_tile(core, 8, 0);
            if with_stone {
                c.world.nodes.push(crate::voxel::SurfaceNode {
                    tile: stone,
                    kind: crate::voxel::block::Block::Stone,
                });
            }
            c.rally_tile = Some(stone);
            c.sculpt_epoch += 1;
            c.sync_reachable();
            c
        };
        let has_brick_blueprint = |c: &Colony| {
            c.blueprints.iter().any(|bp| {
                matches!(bp.kind, BlueprintKind::Road { .. } | BlueprintKind::Ramp)
            })
        };

        // One banked brick is enough to protect the reserve while mining is
        // active; even a single Stonecutter output must not be road-spent.
        let mut protected = make_colony(1, true);
        assert!(preserve_space_bricks(
            &protected,
            &PlanningKnowledge::new(&protected)
        ));
        let _ = apply_action(&mut protected, &GameAction::PlaceRoad);
        assert!(
            !has_brick_blueprint(&protected),
            "one protected brick queued a brick Road/Ramp: {:?}",
            protected.blueprints
        );
        assert_eq!(protected.stockpile.get(Resource::StoneBrick), 1);

        // A full active purchase reserve is protected too.
        let mut banked = make_colony(4, true);
        assert!(preserve_space_bricks(
            &banked,
            &PlanningKnowledge::new(&banked)
        ));
        let _ = apply_action(&mut banked, &GameAction::PlaceRoad);
        assert!(
            !has_brick_blueprint(&banked),
            "protected bank queued a brick Road/Ramp: {:?}",
            banked.blueprints
        );
        assert_eq!(banked.stockpile.get(Resource::StoneBrick), 4);

        // Protection lifts after 180 ticks without Stone, even when recent
        // Wood deposits keep the global mining timestamp active.
        let mut stalled = make_colony(4, true);
        stalled.tick_count = 179;
        stalled.last_mine_tick = 178;
        stalled.last_stone_mine_tick = 0;
        assert!(preserve_space_bricks(
            &stalled,
            &PlanningKnowledge::new(&stalled)
        ));
        stalled.tick_count = 180;
        stalled.last_mine_tick = 179;
        assert!(!preserve_space_bricks(
            &stalled,
            &PlanningKnowledge::new(&stalled)
        ));
        let _ = apply_action(&mut stalled, &GameAction::PlaceRoad);
        assert!(
            has_brick_blueprint(&stalled),
            "stalled Stone mining could not spend the reserve: {:?}",
            stalled.blueprints
        );

        let mut no_stone = make_colony(4, false);
        assert!(!preserve_space_bricks(
            &no_stone,
            &PlanningKnowledge::new(&no_stone)
        ));
        let _ = apply_action(&mut no_stone, &GameAction::PlaceRoad);
        assert!(
            has_brick_blueprint(&no_stone),
            "without harvestable Stone the bank must remain spendable: {:?}",
            no_stone.blueprints
        );

        // Before a Smelter is built, a Stonecutter reserve protects its own
        // eight-brick construction cost even when no space purchase is active.
        let mut smelter_reserve = make_colony(1, true);
        smelter_reserve.tech.researched.clear();
        smelter_reserve.starship_stage = 0;
        smelter_reserve
            .buildings
            .retain(|b| b.kind != Building::Launchpad);
        smelter_reserve.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Stonecutter,
            tile: smelter_reserve.core_tile,
        });
        assert!(preserve_space_bricks(
            &smelter_reserve,
            &PlanningKnowledge::new(&smelter_reserve)
        ));

        let enough = make_colony(12, true);
        assert!(!preserve_space_bricks(
            &enough,
            &PlanningKnowledge::new(&enough)
        ));
    }

    #[test]
    fn automatic_dirt_borrow_ignores_undiscovered_tiles() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(0);
        c.discovered[c.core_tile.index()] = 255;
        let core = c.core_tile;
        let target = crate::voxel::step_tile(core, 10, 0);
        c.discovered[target.index()] = 255;
        let tile = dirt_borrow_tile(&c, target, &std::collections::HashSet::new());
        assert!(
            tile.is_none_or(|tile| c.is_tile_discovered(tile)),
            "dirt borrow selected undiscovered tile {:?}",
            tile
        );
    }

    #[test]
    fn automatic_frontier_fallback_ignores_undiscovered_tiles() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(0);
        c.discovered[c.core_tile.index()] = 255;
        let target = crate::voxel::step_tile(c.core_tile, 10, 0);
        c.discovered[target.index()] = 255;
        let tile = frontier_expand_fallback(&mut c, target, true, true);
        assert!(
            tile.is_none_or(|tile| c.is_tile_discovered(tile)),
            "frontier fallback queued undiscovered tile {:?}",
            tile
        );
    }

    #[test]
    fn depleted_plateau_frontier_fallback_queues_cut() {
        let mut c = boot();
        let core = c.core_tile;
        let target = crate::voxel::step_tile(core, -8, 0);
        let hill = crate::voxel::step_tile(core, 1, 0);
        c.world.heights.fill(1);
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        c.world.set_height(core, 7);
        c.world.set_height(hill, 8);
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.bots[0].energy = c.bots[0].max_energy;
        c.stockpile.counts.clear();
        c.rally_tile = Some(target);
        c.sculpt_epoch += 1;
        c.sync_reachable();

        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(
            result.executed,
            "depleted plateau fallback failed: {}",
            result.label
        );
        assert!(
            c.blueprints
                .iter()
                .any(|bp| matches!(bp.kind, BlueprintKind::Cut { .. })),
            "fallback did not queue a recovery Cut: {:?}",
            c.blueprints
        );
        assert!(!result.label.contains("No valid engineering tiles toward target"));
    }

    #[test]
    fn automatic_free_hill_cut_ignores_undiscovered_tiles() {
        let mut c = boot();
        c.discovered.fill(0);
        let queued = free_hill_cut(&mut c);
        assert_eq!(queued, 0, "queued a cut in fog: {:?}", c.blueprints);
    }

    #[test]
    fn automatic_road_corridor_ignores_undiscovered_tiles() {
        let mut c = boot();
        let core = c.core_tile;
        let target = crate::voxel::step_tile(core, 5, 0);
        c.discovered.fill(0);
        c.discovered[core.index()] = 255;
        c.discovered[target.index()] = 255;
        let path = road_line_from(
            &c,
            &crate::sim::bot::PlanningKnowledge::new(&c),
            target,
            false,
            false,
            false,
            10_000,
        );
        assert!(
            path.iter().all(|&tile| c.is_tile_discovered(tile)),
            "road corridor used undiscovered tiles: {:?}",
            path
        );
    }

    #[test]
    fn road_line_reuses_existing_water_bridge_instead_of_parallel_lane() {
        use crate::voxel::step_tile;

        let mut c = boot();
        let core = c.core_tile;
        let deck = c.world.height(core);
        // Make a four-tile ocean channel with dry shores on either side.
        c.world.heights.fill(crate::voxel::SEA_LEVEL - 1);
        for du in -1..=0 {
            for dv in -4..=4 {
                c.world.set_height(step_tile(core, du, dv), deck);
            }
        }
        for du in 5..=6 {
            for dv in -4..=4 {
                c.world.set_height(step_tile(core, du, dv), deck);
            }
        }
        for du in 1..=4 {
            for dv in -4..=4 {
                c.world.set_height(step_tile(core, du, dv), crate::voxel::SEA_LEVEL - 1);
            }
        }
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.bots.clear();
        c.discovered.fill(255);

        // The existing bridge is two tiles sideways from the target's landing
        // point. With no living harvesters, satellite-road seeding is disabled,
        // so this exercises the water-step cost rather than a zero-cost seed.
        let bridge: Vec<TileCoord> = (1..=4)
            .map(|du| step_tile(core, du, -2))
            .collect();
        for &tile in &bridge {
            c.buildings.push(crate::sim::buildings::Placed {
                kind: Building::Road,
                tile,
            });
            c.road_decks.insert(tile, deck);
        }
        c.stockpile.add(Resource::StoneBrick, 100);
        c.sculpt_epoch += 1;
        c.sync_reachable();
        let target = step_tile(core, 5, 0);
        assert_eq!(target.face_dist(step_tile(core, 5, -2)), 2);

        let path = road_line_from(
            &c,
            &crate::sim::bot::PlanningKnowledge::new(&c),
            target,
            true,
            false,
            false,
            10_000,
        );
        assert!(!path.is_empty(), "no corridor to the far shore");
        assert!(
            bridge.iter().all(|tile| path.contains(tile)),
            "route did not reuse the existing bridge: {path:?}"
        );
        let new_water: Vec<TileCoord> = path
            .iter()
            .copied()
            .filter(|&tile| {
                c.world.is_water(tile) && !c.road_decks.contains_key(&tile)
            })
            .collect();
        assert!(
            new_water.is_empty(),
            "route laid a parallel water bridge: {new_water:?}"
        );
    }

    #[test]
    fn automatic_city_site_ignores_hidden_hub_distance() {
        let mut c = boot();
        let core = c.core_tile;
        let rally = crate::voxel::step_tile(core, 20, 0);
        let hidden_hub = crate::voxel::step_tile(rally, 5, 0);
        c.world.nodes.clear();
        c.discovered.fill(255);
        c.discovered[hidden_hub.index()] = 0;
        c.buildings.retain(|b| b.tile == core);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::CityHub,
            tile: hidden_hub,
        });
        c.rally_tile = Some(rally);
        for du in -2i32..=2 {
            for dv in -2i32..=2 {
                c.world
                    .set_height(crate::voxel::step_tile(rally, du, dv), 9);
            }
        }
        let site = find_city_site(&mut c);
        assert_eq!(site, Some(rally), "hidden hub changed the city-site choice");
    }

    #[test]
    fn automatic_city_site_rally_ignores_undiscovered_tiles() {
        let mut c = boot();
        let core = c.core_tile;
        let rally = crate::voxel::step_tile(core, 20, 0);
        c.world.nodes.clear();
        c.discovered.fill(0);
        c.discovered[core.index()] = 255;
        c.discovered[rally.index()] = 255;
        c.rally_tile = Some(rally);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::ResearchLab,
            tile: rally,
        });
        let site = find_city_site(&mut c);
        assert!(
            site.is_none_or(|tile| c.is_tile_discovered(tile)),
            "rally city site selected undiscovered tile {:?}",
            site
        );
    }

    #[test]
    fn automatic_city_site_ignores_undiscovered_tiles() {
        let mut c = boot();
        c.discovered.fill(0);
        let site = find_city_site(&mut c);
        assert!(
            site.is_none(),
            "city site selected undiscovered tile {:?}",
            site
        );
    }

    #[test]
    fn automatic_building_pad_ignores_hidden_resource_score() {
        let mut c = boot();
        let core = c.core_tile;
        let satellite = crate::voxel::step_tile(core, 20, 0);
        let known_wood = crate::voxel::step_tile(core, 3, 0);
        let hidden_wood = crate::voxel::step_tile(satellite, 5, 0);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == core);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::CityHub,
            tile: satellite,
        });
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: known_wood,
            kind: crate::voxel::block::Block::Wood,
        });
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: hidden_wood,
            kind: crate::voxel::block::Block::Wood,
        });
        c.discovered.fill(255);
        c.discovered[hidden_wood.index()] = 0;
        c.reachable.fill(1);
        c.bots.truncate(1);
        c.bots[0].tile = satellite;
        let tile = find_pad(&mut c, Building::WoodStorage);
        assert!(
            tile.is_some_and(|tile| crate::sim::pathfinding::heuristic(tile, core) <= 16),
            "hidden resource changed the building hub score: {:?}",
            tile
        );
    }

    #[test]
    fn automatic_stone_starvation_ignores_hidden_storage() {
        let mut c = boot();
        let core = c.core_tile;
        let hidden_storage = crate::voxel::step_tile(core, 2, 0);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::StoneStorage,
            tile: hidden_storage,
        });
        c.discovered.fill(255);
        c.discovered[hidden_storage.index()] = 0;
        assert_eq!(count_stone_storage(&c), 0);
    }

    #[test]
    fn automatic_iron_starvation_ignores_hidden_storage() {
        let mut c = boot();
        let core = c.core_tile;
        c.buildings.retain(|b| b.tile == core);
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.world.nodes.clear();
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        let deck_h = c.road_deck_h(core);
        for du in -12..=12 {
            for dv in -12..=12 {
                let tile = crate::voxel::step_tile(core, du, dv);
                c.world.set_height(tile, deck_h);
                c.world.overlay.remove(&tile);
            }
        }
        // Keep wood out of the starvation branch so target order is determined
        // by the hidden ore storage, not by the starter economy.
        c.stockpile.add(Resource::Wood, 1);
        c.stockpile.add(Resource::StoneBrick, 99);
        c.stockpile.add(Resource::Dirt, 99);
        c.stockpile.add(Resource::Stone, 99);
        let wood = crate::voxel::step_tile(core, 4, 0);
        let iron = crate::voxel::step_tile(core, 8, 0);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: wood,
            kind: crate::voxel::block::Block::Wood,
        });
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: iron,
            kind: crate::voxel::block::Block::IronOre,
        });
        let hidden_storage = crate::voxel::step_tile(core, 20, 20);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::OreStorage,
            tile: hidden_storage,
        });
        c.discovered[hidden_storage.index()] = 0;
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_eq!(
            result.tile,
            Some(wood),
            "hidden OreStorage triggered an iron rescue: {}",
            result.label
        );
    }

    #[test]
    fn automatic_building_pad_ignores_hidden_hub_anchor() {
        let mut c = boot();
        let core = c.core_tile;
        let hidden_hub = crate::voxel::step_tile(core, 20, 0);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == core);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::CityHub,
            tile: hidden_hub,
        });
        c.discovered.fill(255);
        c.discovered[hidden_hub.index()] = 0;
        c.reachable.fill(1);
        c.bots.truncate(1);
        c.bots[0].tile = hidden_hub;
        let tile = find_pad(&mut c, Building::WoodStorage);
        assert!(
            tile.is_some_and(|tile| crate::sim::pathfinding::heuristic(tile, core) <= 16),
            "hidden hub captured the building pad: {:?}",
            tile
        );
    }

    #[test]
    fn automatic_building_pad_ignores_undiscovered_tiles() {
        let mut c = boot();
        c.discovered.fill(0);
        let core = c.core_tile;
        let tile = find_pad_from(&mut c, core, 2..=2);
        assert!(
            tile.is_none(),
            "building pad selected undiscovered tile {:?}",
            tile
        );
    }

    #[test]
    fn automatic_road_does_not_choose_hidden_building() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(255);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == c.core_tile);
        let hidden = crate::voxel::step_tile(c.core_tile, 8, 0);
        c.discovered[hidden.index()] = 0;
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::ResearchLab,
            tile: hidden,
        });
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_ne!(
            result.tile,
            Some(hidden),
            "road action targeted an undiscovered building: {}",
            result.label
        );
    }

    #[test]
    fn automatic_road_ignores_hidden_road_for_hub_connection() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(255);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == c.core_tile);
        let hub = crate::voxel::step_tile(c.core_tile, 8, 0);
        let hidden_road = crate::voxel::step_tile(hub, -1, 0);
        c.discovered[hidden_road.index()] = 0;
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::CityHub,
            tile: hub,
        });
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Road,
            tile: hidden_road,
        });
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(
            result.executed,
            "hidden road suppressed the known hub target: {}",
            result.label
        );
        assert!(
            c.blueprints.iter().all(|bp| c.is_tile_discovered(bp.tile)),
            "road action queued fog: {:?}",
            c.blueprints
        );
    }

    #[test]
    fn automatic_road_does_not_choose_hidden_rally() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(255);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == c.core_tile);
        let hidden = crate::voxel::step_tile(c.core_tile, 8, 0);
        c.discovered[hidden.index()] = 0;
        c.rally_tile = Some(hidden);
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_ne!(
            result.tile,
            Some(hidden),
            "road action targeted an undiscovered rally: {}",
            result.label
        );
    }

    #[test]
    fn automatic_road_does_not_choose_hidden_nearby_building() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(255);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == c.core_tile);
        let hidden = crate::voxel::step_tile(c.core_tile, 2, 0);
        c.discovered[hidden.index()] = 0;
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::ResearchLab,
            tile: hidden,
        });
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_ne!(
            result.tile,
            Some(hidden),
            "road action targeted an undiscovered nearby building: {}",
            result.label
        );
    }

    #[test]
    fn automatic_road_does_not_choose_hidden_city_hub() {
        let mut c = boot();
        c.sync_reachable();
        c.discovered.fill(255);
        c.world.nodes.clear();
        c.buildings.retain(|b| b.tile == c.core_tile);
        let hidden = crate::voxel::step_tile(c.core_tile, 8, 0);
        c.discovered[hidden.index()] = 0;
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::CityHub,
            tile: hidden,
        });
        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_ne!(
            result.tile,
            Some(hidden),
            "road action targeted an undiscovered city hub: {}",
            result.label
        );
        assert!(
            c.blueprints.iter().all(|bp| c.is_tile_discovered(bp.tile)),
            "road action queued fog: {:?}",
            c.blueprints
        );
    }

    /// M13: PlaceRoad paves at most 3 tiles per action (1 brick each) and
    /// keeps extending outward from the network on subsequent actions.
    #[test]
    fn automatic_road_planning_ignores_undiscovered_resources_and_infrastructure() {
        let mut c = boot();
        c.discovered.fill(255);
        c.world.nodes.clear();
        let hidden_node = crate::voxel::step_tile(c.core_tile, 5, 0);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: hidden_node,
            kind: crate::voxel::block::Block::Wood,
        });
        let hidden_road = crate::voxel::step_tile(c.core_tile, 3, 0);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Road,
            tile: hidden_road,
        });
        c.road_decks.insert(hidden_road, c.world.height(hidden_road));
        c.discovered[hidden_node.index()] = 0;
        c.discovered[hidden_road.index()] = 0;
        c.stockpile.add(Resource::StoneBrick, 40);
        c.stockpile.add(Resource::Dirt, 10);
        c.blueprints.clear();
        c.sync_reachable();

        let result = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(
            !result.executed || result.tile.is_none_or(|tile| c.is_tile_discovered(tile)),
            "action selected hidden tile {:?}: {}",
            result.tile.unwrap_or(c.core_tile),
            result.label
        );
        assert!(
            c.blueprints.iter().all(|bp| c.is_tile_discovered(bp.tile)),
            "queued blueprint behind fog: {:?}",
            c.blueprints
        );
    }

    #[test]
    fn pavement_knowledge_ignores_hidden_roads_and_tunnels() {
        let mut c = boot();
        c.discovered.fill(255);
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        let h = c.world.height(c.core_tile);
        for d in 0..=3i32 {
            c.world.set_height(crate::voxel::step_tile(c.core_tile, d, 0), h);
        }
        let known_road = crate::voxel::step_tile(c.core_tile, 1, 0);
        let hidden_road = crate::voxel::step_tile(c.core_tile, 2, 0);
        let hidden_tunnel = crate::voxel::step_tile(c.core_tile, 3, 0);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Road,
            tile: known_road,
        });
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Road,
            tile: hidden_road,
        });
        c.road_decks.insert(known_road, h);
        c.road_decks.insert(hidden_road, h);
        c.tunnels.insert(hidden_tunnel, h);
        c.sync_reachable();
        assert!(c.is_reachable(known_road));
        assert!(c.is_reachable(hidden_road));
        assert!(c.is_reachable(hidden_tunnel));
        c.discovered[hidden_road.index()] = 0;
        c.discovered[hidden_tunnel.index()] = 0;

        let knowledge = PlanningKnowledge::new(&c);
        let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
        assert!(pavement.contains(&known_road));
        assert!(!pavement.contains(&hidden_road));
        assert!(!pavement.contains(&hidden_tunnel));
    }

    #[test]
    fn pavement_knowledge_reachability_ignores_hidden_bridge() {
        let mut c = boot();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        let h = c.world.height(c.core_tile);
        for d in 0..=2i32 {
            c.world.set_height(crate::voxel::step_tile(c.core_tile, d, 0), h);
        }
        let hidden_bridge = crate::voxel::step_tile(c.core_tile, 1, 0);
        let known_far_road = crate::voxel::step_tile(c.core_tile, 2, 0);
        for tile in [hidden_bridge, known_far_road] {
            c.buildings.push(crate::sim::buildings::Placed {
                kind: Building::Road,
                tile,
            });
            c.road_decks.insert(tile, h);
        }
        c.sync_reachable();
        assert!(c.is_reachable(known_far_road));
        c.discovered.fill(0);
        c.discovered[c.core_tile.index()] = 255;
        c.discovered[known_far_road.index()] = 255;

        let knowledge = PlanningKnowledge::new(&c);
        let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
        assert!(pavement.contains(&c.core_tile));
        assert!(
            !pavement.contains(&known_far_road),
            "a hidden bridge must not make known infrastructure reachable"
        );
    }

    #[test]
    fn place_road_caps_at_3_tiles_and_charges_per_tile() {
        let mut c = boot();
        // Long clear corridor: drop the boot storage so the far lab is
        // the target (6-tile obstacle-free line).
        c.buildings.retain(|b| b.kind != Building::WoodStorage);
        let far = crate::voxel::step_tile(c.core_tile, 0, 6);
        c.buildings.push(crate::sim::buildings::Placed {
            kind: Building::ResearchLab,
            tile: far,
        });
        c.stockpile.add(Resource::StoneBrick, 40);
        let roads0 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        let s0 = c.stockpile.get(Resource::StoneBrick);
        let r = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(r.executed, "{}", r.label);
        // M17: max 3 engineering blueprints queued per action.
        assert_eq!(c.blueprints.len(), MAX_ROAD_TILES_PER_ACTION, "cap 3 per action");
        // M17: bots physically build them (2.0 work each, 1 brick per
        // paved tile; free Cut/Fill earthworks cost nothing).
        for _ in 0..240 {
            c.tick();
            c.stockpile.remove(Resource::Dirt, u32::MAX);
        }
        let roads1 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        let built = roads1 - roads0;
        assert!(
            (1..=MAX_ROAD_TILES_PER_ACTION).contains(&built),
            "built {built}"
        );
        assert_eq!(
            s0 - c.stockpile.get(Resource::StoneBrick),
            built as u32,
            "1 brick per paved tile"
        );
        // M17: busy gate — a full engineering queue refuses new actions.
        // (Workable meadow-ring Cut tiles: DRY, grass, tier-0 diggable.)
        let mut queued = 0usize;
        'ring: for du in -8i32..=8 {
            for dv in -8i32..=8 {
                let d = du.unsigned_abs() as i32 + dv.unsigned_abs() as i32;
                if !matches!(d, 5..=8) {
                    continue;
                }
                let t = crate::voxel::step_tile(c.core_tile, du, dv);
                if c.world.height(t) >= crate::voxel::SEA_LEVEL && !c.world.is_water(t) {
                    c.queue_blueprint(t, BlueprintKind::Cut { target_h: 7 });
                    queued += 1;
                    if queued >= 24 {
                        break 'ring;
                    }
                }
            }
        }
        assert!(queued >= 18, "busy gate needs >= 18 queued: {queued}");
        let r = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(
            !r.executed && r.label.contains("Engineering queue busy"),
            "{}",
            r.label
        );
        // Second action (after the queue drains): extends outward from the
        // paved network.
        for _ in 0..240 {
            c.tick();
            c.stockpile.remove(Resource::Dirt, u32::MAX);
        }
        let s1 = c.stockpile.get(Resource::StoneBrick);
        let roads1b = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        let r = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(r.executed, "{}", r.label);
        for _ in 0..240 {
            c.tick();
            c.stockpile.remove(Resource::Dirt, u32::MAX);
        }
        let roads2 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        assert!(roads2 >= roads1b, "network keeps extending");
        assert_eq!(
            s1 - c.stockpile.get(Resource::StoneBrick),
            (roads2 - roads1b) as u32,
            "1 brick per paved tile"
        );
    }

    #[test]
    fn wait_is_legal_and_free() {
        let mut c = boot();
        let s0 = crate::sim::score::CivScore::compute(&c).total;
        let r = apply_action(&mut c, &GameAction::Wait);
        assert!(r.executed);
        assert!(r.tile.is_none());
        assert_eq!(crate::sim::score::CivScore::compute(&c).total, s0);
    }

    /// M15: CityHub founding — distant site (>= MIN_CITY_SEP from the core),
    /// +12 bot cap, named city entry, feed label names the city.
    #[test]
    fn city_hub_founds_distant_city_and_raises_bot_cap() {
        let mut c = boot();
        c.stockpile.add(Resource::Planks, 10);
        c.stockpile.add(Resource::StoneBrick, 10);
        c.stockpile.add(Resource::IronIngot, 4);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
        assert!(r.executed, "{}", r.label);
        let tile = r.tile.expect("beacon tile");
        // Distant continent: >= 20 tiles from the capital hub.
        assert!(
            crate::sim::pathfinding::heuristic(tile, c.core_tile) >= MIN_CITY_SEP,
            "city too close: {}",
            crate::sim::pathfinding::heuristic(tile, c.core_tile)
        );
        assert!(!c.world.is_water(tile));
        // Cap raised +12, city registered with a curated name.
        assert_eq!(c.bot_cap(), BOT_CAP + 12);
        let cities = c.cities();
        assert_eq!(cities.len(), 2);
        assert_eq!(cities[1].name, "Solis Ridge");
        assert_eq!(cities[1].hub, tile);
        // Feed label names the founded city.
        assert!(r.label.contains("Founded Solis Ridge"), "{}", r.label);
        // That continent is reachable after the next sync_reachable.
        c.sync_reachable();
        assert!(c.is_reachable(tile));
        // Max 6 cities enforced.
        c.stockpile.add(Resource::Planks, 600);
        c.stockpile.add(Resource::StoneBrick, 600);
        c.stockpile.add(Resource::IronIngot, 600);
        for _ in 0..(crate::sim::MAX_CITIES - 2) {
            let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
            assert!(r.executed, "{}", r.label);
        }
        assert_eq!(c.cities().len(), crate::sim::MAX_CITIES);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
        assert!(!r.executed && r.label.contains("city site"), "{}", r.label);
    }

    #[test]
    fn city_hub_flattens_to_local_elevation_not_sunken_crater() {
        use crate::voxel::{Face, TileCoord};

        let mut c = boot();
        c.discovered.fill(255);
        c.world.nodes.clear();
        // Make every coarse city-site candidate steep except one distant,
        // flat 5x5 plateau. This forces the deterministic site search onto the
        // plateau without relying on generated resource placement.
        for face in Face::ALL {
            for u in [4u32, 12, 20, 28, 36, 44, 52, 60] {
                for v in [4u32, 12, 20, 28, 36, 44, 52, 60] {
                    let candidate = TileCoord::new(face, u, v);
                    let h = if (face as usize + u as usize + v as usize).is_multiple_of(2) {
                        7
                    } else {
                        8
                    };
                    c.world.set_height(candidate, h);
                    for (du, dv) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                        c.world.set_height(
                            crate::voxel::step_tile(candidate, du, dv),
                            if h == 7 { 8 } else { 7 },
                        );
                    }
                }
            }
        }
        let site = TileCoord::new(Face::PosY, 60, 28);
        assert_eq!(
            crate::sim::pathfinding::heuristic(site, c.core_tile),
            32,
            "test plateau must be in the highway sweet spot"
        );
        for du in -2i32..=2 {
            for dv in -2i32..=2 {
                c.world
                    .set_height(crate::voxel::step_tile(site, du, dv), 9);
            }
        }
        c.world.set_height(c.core_tile, 7);
        c.road_decks.insert(c.core_tile, 7);
        c.stockpile.add(Resource::Planks, 10);
        c.stockpile.add(Resource::StoneBrick, 10);
        c.stockpile.add(Resource::IronIngot, 4);

        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
        assert!(r.executed, "{}", r.label);
        assert_eq!(r.tile, Some(site));
        for du in -2i32..=2 {
            for dv in -2i32..=2 {
                let pad = crate::voxel::step_tile(site, du, dv);
                assert_eq!(c.world.height(pad), 9, "pad excavated to capital height");
            }
        }
    }

    /// M15: satellite cities attract local storage districts and connecting
    /// highways (unconnected CityHub = top PlaceRoad priority).
    #[test]
    fn satellite_city_attracts_local_storage_and_connecting_roads() {
        let mut c = boot();
        // Found a satellite city first.
        c.stockpile.add(Resource::Planks, 10);
        c.stockpile.add(Resource::StoneBrick, 10);
        c.stockpile.add(Resource::IronIngot, 4);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
        assert!(r.executed, "{}", r.label);
        let hub = r.tile.expect("hub tile");
        // Local district: WoodStorage clusters near the satellite hub
        // (rings 2..=12), not at the capital. M20: it is a QUEUED
        // construction site (paid upfront), not an instant placement.
        c.stockpile.add(Resource::Planks, 6);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::WoodStorage));
        assert!(r.executed, "{}", r.label);
        let store = r.tile.expect("storage tile");
        assert!(
            crate::sim::pathfinding::heuristic(store, hub) <= 14,
            "storage not near the satellite city: {}",
            crate::sim::pathfinding::heuristic(store, hub)
        );
        assert!(
            c.blueprints.iter().any(|b| b.tile == store
                && matches!(
                    b.kind,
                    BlueprintKind::Build { kind } if kind == Building::WoodStorage
                )),
            "WoodStorage site not queued near satellite"
        );
        // Highway: PlaceRoad targets the unconnected CityHub first and
        // keeps queueing viaduct/earthworks blueprints toward it until a
        // built Road tile touches the hub (M17: bots build them).
        c.stockpile.add(Resource::StoneBrick, 400);
        let roads0 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        let mut connected = false;
        for _ in 0..240 {
            // M17: busy gate keeps the queue short — bots drain it between
            // actions.
            let _ = apply_action(&mut c, &GameAction::PlaceRoad);
            for _ in 0..4 {
                c.tick();
            }
            connected = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|&(du, dv)| {
                let nb = crate::voxel::step_tile(hub, du, dv);
                c.buildings
                    .iter()
                    .any(|b| b.kind == Building::Road && b.tile == nb)
            });
            if connected {
                break;
            }
        }
        let roads1 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        assert!(roads1 > roads0);
        assert!(connected, "highway never reached the satellite city");
    }

    #[test]
    fn macro_space_is_surface_only() {
        // Zero dig macros: 17 actions, 12 building kinds, no MineLift.
        assert_eq!(GameAction::ALL.len(), 17);
        assert_eq!(GameAction::ALL_BUILDINGS.len(), 12);
        assert!(GameAction::ALL.contains(&GameAction::PlaceBuilding(Building::CityHub)));
        assert!(GameAction::ALL.contains(&GameAction::PlaceBuilding(Building::ChargingStation)));
        assert!(!GameAction::ALL
            .iter()
            .any(|a| matches!(a, GameAction::PlaceBuilding(Building::ColonyCore))));
        assert!(GameAction::ALL.contains(&GameAction::Wait));
        // Beacon + feed plumbing: every non-Wait success carries a tile.
        let mut c = boot();
        for a in GameAction::ALL.iter() {
            if let GameAction::Wait = a {
                continue;
            }
            let r = apply_action(&mut c, a);
            if r.executed {
                assert!(r.tile.is_some() && r.feed.is_some(), "{a:?}");
            }
        }
    }

    /// M19 Rally / Expand banner: the planted banner steers road planning
    /// (the corridor is seeded right after the local starter streets), and
    /// a built Road / CityHub within heuristic distance 2 of the banner
    /// auto-clears it on the next planning pass.
    #[test]
    fn rally_banner_steers_road_planning_and_clears_on_arrival() {
        let mut c = boot();
        let heuristic = crate::sim::pathfinding::heuristic;
        // Banner: any tile >= 12 from the capital on the capital's
        // component (the BFS corridor can actually reach it).
        c.sync_reachable();
        let face = c.core_tile.face;
        let banner = (0..64u32)
            .flat_map(|u| (0..64u32).map(move |v| (u, v)))
            .map(|(u, v)| crate::voxel::TileCoord::new(face, u, v))
            .find(|t| heuristic(*t, c.core_tile) >= 12 && c.reachable[t.index()] != 0)
            .expect("reachable tile >= 12 from the capital");
        c.set_rally(Some(banner));
        assert_eq!(c.rally_tile, Some(banner));
        // Fund the corridor (bricks for Road viaducts).
        c.stockpile.add(Resource::StoneBrick, 400);
        // Plan + build until the corridor ARRIVES: each PlaceRoad call
        // steers toward the banner (top-priority target); once a built
        // Road lands within 2 of it, the NEXT call auto-clears the banner.
        let roads0 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        let mut cleared = false;
        for _ in 0..60 {
            let _ = apply_action(&mut c, &GameAction::PlaceRoad);
            for _ in 0..4 {
                c.tick();
            }
            cleared = c.rally_tile.is_none();
            if cleared {
                break;
            }
        }
        assert!(cleared, "banner never cleared on arrival");
        let roads1 = c.buildings.iter().filter(|b| b.kind == Building::Road).count();
        assert!(roads1 > roads0, "road corridor was paved toward the banner");
        assert!(
            c.buildings
                .iter()
                .any(|b| b.kind == Building::Road && heuristic(b.tile, banner) <= 2),
            "no built road within 2 of the banner"
        );
        // A cleared banner stays cleared (no re-plant).
        let _ = apply_action(&mut c, &GameAction::PlaceRoad);
        assert_eq!(c.rally_tile, None);
    }

    #[test]
    fn satellite_local_blueprints_never_starve_idle_capital_workforce() {
        let mut c = boot();
        c.stockpile.add(Resource::Planks, 20);
        c.stockpile.add(Resource::StoneBrick, 100);
        c.stockpile.add(Resource::IronIngot, 6);
        let r = apply_action(&mut c, &GameAction::PlaceBuilding(Building::CityHub));
        assert!(r.executed, "{}", r.label);
        let sat = r.tile.expect("satellite hub");
        c.sync_reachable();
        // Put 1 bot on the satellite and clear every resource reachable on
        // the Capital's flat meadow so the Capital bots are idle.
        let mut sat_bot = c.bots[0].clone();
        sat_bot.id = 999;
        sat_bot.tile = sat;
        c.bots.push(sat_bot);
        let keep: Vec<_> = c
            .world
            .nodes
            .iter()
            .filter(|n| !c.can_work_from(c.core_tile, n.tile))
            .copied()
            .collect();
        c.world.nodes = keep;
        let r2 = apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(r2.executed, "{}", r2.label);
        let capital_workable = c
            .blueprints
            .iter()
            .any(|bp| crate::sim::bot::blueprint_workable(&c, bp) && c.can_work_from(c.core_tile, bp.tile));
        assert!(
            capital_workable,
            "Capital bots starved while satellite hogged blueprints: {:?}",
            c.blueprints
        );
    }

    /// M22 Pass B: the read-only highway preview returns non-empty
    /// `(tile, kind)` pairs, leaves `colony.blueprints` untouched, and
    /// matches exactly the tiles `plan_highway_between` queues.
    #[test]
    fn preview_highway_between_matches_plan_without_mutating() {
        let mut c = boot();
        c.stockpile.add(Resource::StoneBrick, 64);
        c.stockpile.add(Resource::Dirt, 32);
        c.sync_reachable();
        let start = c.core_tile;
        let goal = crate::voxel::step_tile(c.core_tile, 7, 0);
        let bp_before: Vec<(TileCoord, BlueprintKind)> =
            c.blueprints.iter().map(|b| (b.tile, b.kind)).collect();
        let preview = preview_highway_between(&c, start, goal);
        assert!(!preview.is_empty(), "preview empty");
        assert!(preview.len() <= MAX_MANUAL_HIGHWAY_TILES);
        // Read-only: blueprints untouched by the preview itself.
        let bp_after: Vec<(TileCoord, BlueprintKind)> =
            c.blueprints.iter().map(|b| (b.tile, b.kind)).collect();
        assert_eq!(bp_before, bp_after, "preview mutated blueprints");
        // Plan queues exactly the previewed tiles (same order).
        let before: Vec<TileCoord> = c.blueprints.iter().map(|b| b.tile).collect();
        let res = plan_highway_between(&mut c, start, goal);
        assert!(res.executed, "{}", res.label);
        let queued: Vec<TileCoord> = c
            .blueprints
            .iter()
            .map(|b| b.tile)
            .filter(|t| !before.contains(t))
            .collect();
        assert_eq!(
            queued,
            preview.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            "preview tiles must match plan tiles"
        );
    }
}
