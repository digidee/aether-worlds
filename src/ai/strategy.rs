//! M12 Optimal Heuristic Strategy: a goal-driven colony manager that plays
//! the game through the SAME unified `GameAction` API as humans and the
//! Learned AI (zero cheating). SURFACE-ONLY zero-to-hero loop:
//!
//!   Sawmill -> Workshop -> StoneStorage -> recruit early harvesters ->
//!   Stonecutter -> ResearchLab -> OreStorage -> Smelter -> CrystalStorage
//!   -> AetherRefinery -> extra WoodStorage; M15 MULTI-CITY EXPANSION: once
//!   Smelter + ResearchLab are online, satellite CityHubs are founded
//!   progressively (2 -> 6 cities as bots/roads scale), each raising the
//!   bot cap +12 and anchoring local storage/refiner districts that grow
//!   with the city count; workforce scales to the dynamic cap (<= 72);
//!   M13 early Roads once the Stonecutter is online (StoneBrick >= 6,
//!   up to 12 tiles) + more while bricks are abundant. The 10-step quest
//!   ladder ends at the M21 Age V Starship Program: Orbital Rocketry +
//!   the ONE Launchpad + the 4-stage Colony Starship launch.
//!
//! `current_goal` / `colony_milestones` feed the HUD "Civilization Score &
//! AI Strategy" panel (Goal line + Colony Milestones); M13 `current_quest`
//! drives the guided 10-step quest ladder block.

use crate::sim::actions::{
    GameAction, has_paved_near_node, pavement_tiles, recruit_cost,
};
use crate::sim::bot::BotKind;
use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::tech::Tech;
use crate::sim::buildings::Placed;
use crate::sim::Colony;

pub struct OptimalAgent;

fn count(colony: &Colony, kind: Building) -> usize {
    colony
        .buildings
        .iter()
        .filter(|b| b.kind == kind)
        .count()
}

fn afford(colony: &Colony, kind: Building) -> bool {
    if let Some(g) = kind.tech_gate()
        && !colony.tech.researched.contains(&g)
    {
        return false;
    }
    kind.cost()
        .iter()
        .all(|&(r, n)| colony.stockpile.has(r, n))
}

fn recruit_afford(colony: &Colony, kind: BotKind) -> bool {
    colony.bots.len() < colony.bot_cap()
        && recruit_cost(kind)
            .iter()
            .all(|&(r, n)| colony.stockpile.has(r, n))
}

fn has_tech(colony: &Colony, t: Tech) -> bool {
    colony.tech.researched.contains(&t)
}

/// Resources that must remain in the stockpile for the next space-program
/// purchase. A paid construction site has already consumed its cost, so there
/// is nothing to bank while that site is being built.
fn space_program_cost(colony: &Colony) -> Vec<(Resource, u32)> {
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

/// The zero-to-hero building progression (strict order, affordability
/// gated). Planks are never overspent: Workshop/StoneStorage go up BEFORE
/// early-harvester recruiting starts eating Planks. M15: the district caps
/// SCALE with the founded city count (see `district_targets`) — same order,
/// dynamic caps. Once research is complete, labs and researchers are retired.
fn district_targets(cities: usize, research_complete: bool) -> [(Building, usize); 12] {
    let lab_cap = if research_complete { 0 } else { 1 };
    let extra_lab_cap = if research_complete || cities < 2 {
        0
    } else {
        (6 + cities).min(10)
    };
    [
        (Building::Sawmill, cities.min(4)),
        (Building::Workshop, 1),
        (Building::StoneStorage, cities.min(5)),
        (Building::Stonecutter, (cities + 1).min(6)),
        // M15 P3: build a Charger per city EARLY so off-road energy drain
        // never stalls the workforce before highways reach every ridge.
        (Building::ChargingStation, cities.min(5)),
        // 1st ResearchLab starts tech early without draining 42 Bricks before
        // OreStorage & Smelter come online!
        (Building::ResearchLab, lab_cap),
        (Building::OreStorage, cities.min(5)),
        (Building::Smelter, (cities + 1).min(5)),
        (Building::CrystalStorage, cities.min(3)),
        (Building::AetherRefinery, cities.min(3)),
        (Building::WoodStorage, (cities + 1).min(6)), // +1 beyond boot units
        (Building::ResearchLab, extra_lab_cap),
    ]
}

/// M15: how many cities the agent should have founded right now —
/// 2 once Smelter + ResearchLab are online, then 3..6 as the workforce and
/// highway network scale up.
fn desired_cities(colony: &Colony) -> usize {
    let bots = colony.bots.len();
    let roads = count(colony, Building::Road);
    let mut desired = 1;
    if count(colony, Building::ResearchLab) >= 1 && count(colony, Building::Smelter) >= 1 {
        desired = 2;
    }
    if bots >= 20 && roads >= 40 {
        desired = 3;
    }
    if bots >= 32 && roads >= 80 {
        desired = 4;
    }
    if bots >= 46 && roads >= 120 {
        desired = 5;
    }
    if bots >= 58 && roads >= 160 {
        desired = 6;
    }
    desired.min(crate::sim::MAX_CITIES)
}

// ------------------------------------------------------------- M13 quest line

/// One rung of the guided 10-step colony ladder (HUD "NEXT QUEST" block).
pub struct QuestInfo {
    pub step: usize,
    pub total: usize,
    pub title: String,
    pub unlocks: String,
    pub progress: String,
    pub done: bool,
}

impl QuestInfo {
    fn step(step: usize, title: &str, unlocks: &str, progress: String, done: bool) -> Self {
        Self {
            step,
            total: 10,
            title: title.to_string(),
            unlocks: unlocks.to_string(),
            progress,
            done,
        }
    }
}

/// Every rung of the 10-step ladder (Colony Overview dialog).
pub fn all_quests(colony: &Colony) -> Vec<QuestInfo> {
    quest_ladder(colony).into_iter().collect()
}

fn quest_ladder(colony: &Colony) -> [QuestInfo; 10] {
    let n = |k: Building| count(colony, k);
    let res = |r: Resource| colony.stockpile.get(r);
    let tool = colony.tools.effective();
    let flag = |ok: bool| if ok { "[x]" } else { "[ ]" };
    [
        QuestInfo::step(
            1,
            "Build a Sawmill",
            "Planks for Workshop & Storage",
            format!(
                "Sawmill {}/1 | Wood {}/4",
                n(Building::Sawmill),
                res(Resource::Wood)
            ),
            n(Building::Sawmill) >= 1,
        ),
        QuestInfo::step(
            2,
            "Build a Workshop",
            "Tool crafting (WoodPick -> IronPick)",
            format!(
                "Workshop {}/1 | Planks {}/6",
                n(Building::Workshop),
                res(Resource::Planks)
            ),
            n(Building::Workshop) >= 1,
        ),
        QuestInfo::step(
            3,
            "Craft WoodPick & Build StoneStorage",
            "Stone voxel mining",
            format!(
                "WoodPick {} | StoneStorage {}/1",
                flag(tool >= 1),
                n(Building::StoneStorage)
            ),
            tool >= 1 && n(Building::StoneStorage) >= 1,
        ),
        QuestInfo::step(
            4,
            "Build a Stonecutter",
            "Stone Bricks for Roads & StonePick",
            format!(
                "Stonecutter {}/1 | Planks {}/4 | Stone {}/4",
                n(Building::Stonecutter),
                res(Resource::Planks),
                res(Resource::Stone)
            ),
            n(Building::Stonecutter) >= 1,
        ),
        QuestInfo::step(
            5,
            "Pave Roads & Craft StonePick",
            "Fast bot logistics & Iron mining",
            format!(
                "Road {}/2 | StonePick {}",
                n(Building::Road),
                flag(tool >= 2)
            ),
            n(Building::Road) >= 2 && tool >= 2,
        ),
        QuestInfo::step(
            6,
            "Build OreStorage & Smelter",
            "Iron Ore hauling & Iron Ingots",
            format!(
                "OreStorage {}/1 | Smelter {}/1",
                n(Building::OreStorage),
                n(Building::Smelter)
            ),
            n(Building::OreStorage) >= 1 && n(Building::Smelter) >= 1,
        ),
        QuestInfo::step(
            7,
            "Build a ResearchLab",
            "Science & Tech Tree",
            format!(
                "ResearchLab {}/1 | Planks {}/6 | Bricks {}/6",
                n(Building::ResearchLab),
                res(Resource::Planks),
                res(Resource::StoneBrick)
            ),
            n(Building::ResearchLab) >= 1,
        ),
        QuestInfo::step(
            8,
            "Craft IronPick & Build CrystalStorage",
            "Aether Crystal mining",
            format!(
                "IronPick {} | CrystalStorage {}/1",
                flag(tool >= 3),
                n(Building::CrystalStorage)
            ),
            tool >= 3 && n(Building::CrystalStorage) >= 1,
        ),
        QuestInfo::step(
            9,
            "Research Orbital Rocketry & Build Launchpad",
            "Launchpad & 4-Stage Colony Starship",
            format!(
                "OrbitalRocketry {} | Launchpad {}/1",
                flag(has_tech(colony, Tech::OrbitalRocketry)),
                n(Building::Launchpad),
            ),
            has_tech(colony, Tech::OrbitalRocketry) && n(Building::Launchpad) >= 1,
        ),
        QuestInfo::step(
            10,
            "Assemble & Launch the Colony Starship",
            "Age V Starship Program — deploy to a new planet!",
            format!(
                "Stage {}/4 | Launched {}",
                colony.starship_stage.min(4),
                flag(colony.starship_launched),
            ),
            colony.starship_launched,
        ),
    ]
}

/// The player's CURRENT quest: first incomplete rung of the ladder, with
/// live ASCII progress. All 10 done => "Colony Mastery Complete!".
pub fn current_quest(colony: &Colony) -> QuestInfo {
    quest_ladder(colony)
        .into_iter()
        .find(|q| !q.done)
        .unwrap_or_else(|| {
            QuestInfo::step(
                10,
                "Colony Mastery Complete!",
                "The whole 360° world is yours",
                "[x] All 10 quests complete".to_string(),
                true,
            )
        })
}

impl OptimalAgent {
    /// Decide the next action from the live colony state (all autonomy on).
    pub fn decide(colony: &Colony) -> GameAction {
        Self::decide_filtered(colony, true, true, true)
    }

    /// M20: modular autonomy — each flag gates its own action family:
    /// `auto_build` (PlaceBuilding), `auto_roads` (PlaceRoad),
    /// `auto_recruit` (RecruitBot). A disabled family simply falls through
    /// to the next priority; `Wait` when nothing enabled is actionable.
    pub fn decide_filtered(
        colony: &Colony,
        auto_build: bool,
        auto_roads: bool,
        auto_recruit: bool,
    ) -> GameAction {
        // ---- 0. M21 SPACE PROGRAM (Age V): once Orbital Rocketry is
        //      researched the ONE Launchpad + the 4 physical starship
        //      stages are the TOP priority. Bank the active purchase's full
        //      cost instead of spending its materials on optional districts. ----
        let space_cost = space_program_cost(colony);
        let research_complete = colony.tech.next().is_none();
        let core_industry_ready = colony.count_or_planned(Building::Stonecutter) >= 1
            && colony.count_or_planned(Building::ChargingStation) >= 1
            && (research_complete
                || colony.count_or_planned(Building::ResearchLab) >= 1)
            && colony.count_or_planned(Building::OreStorage) >= 1
            && colony.count_or_planned(Building::Smelter) >= 1;
        if auto_build {
            if colony.can_queue_launchpad() && afford(colony, Building::Launchpad) {
                return GameAction::PlaceBuilding(Building::Launchpad);
            }
            if let Some(stage) = colony.next_rocket_stage()
                && colony.can_afford_rocket_stage(stage)
            {
                return GameAction::BuildRocketStage;
            }
        }

        // ---- 1. Bootstrap prerequisites: Sawmill -> Workshop -> StoneStorage
        //      -> Stonecutter -> OreStorage -> Smelter -> CrystalStorage ->
        //      AetherRefinery, with early workforce scaling right after
        //      Wood/Stone refining comes online so resource flow surges. ----
        for kind in [
            Building::Sawmill,
            Building::Workshop,
            Building::StoneStorage,
            Building::Stonecutter,
        ] {
            // M20: duplicate prevention counts PAID construction sites too —
            // never queue a 2nd Sawmill while site #1 is still being hammered.
            if auto_build && colony.count_or_planned(kind) == 0 && afford(colony, kind) {
                return GameAction::PlaceBuilding(kind);
            }
        }

        // Once Orbital Rocketry is known, finish the first heavy-industry
        // supply chain before spending Planks on more labs or satellite
        // cities.  Paid construction sites count as planned, so this never
        // queues duplicates.
        let space_supply_pending = colony.has_orbital_rocketry()
            && colony.starship_stage < 4
            && [
                Building::OreStorage,
                Building::Smelter,
                Building::CrystalStorage,
                Building::AetherRefinery,
            ]
            .iter()
            .any(|&kind| colony.count_or_planned(kind) == 0);
        if auto_build && space_supply_pending {
            for kind in [
                Building::OreStorage,
                Building::Smelter,
                Building::CrystalStorage,
                Building::AetherRefinery,
            ] {
                if colony.count_or_planned(kind) == 0 && afford(colony, kind) {
                    return GameAction::PlaceBuilding(kind);
                }
            }
        }

        // M15 P2: first-satellite bookkeeping — allow quick ramp up to 6
        // starter bots, then while the FIRST CityHub is pending, gate extra
        // recruits (6 Planks/bot) on a 12-Plank buffer so surplus Planks bank
        // toward OreStorage/Smelter and CityHub (6/8/2).
        let cities = colony.city_hubs().len();
        // ---- 1b. M15 MULTI-CITY EXPANSION: if a new CityHub is affordable
        //      and desired, found it IMMEDIATELY before recruits/roads eat
        //      its 6 Planks + 8 Bricks! ----
        if auto_build
            && count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
            && !space_supply_pending
            && (cities < 2 || space_cost.is_empty())
            && afford(colony, Building::CityHub)
        {
            return GameAction::PlaceBuilding(Building::CityHub);
        }
        let saving_city_hub = !space_supply_pending
            && (cities < 2 || space_cost.is_empty())
            && count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
            && colony.stockpile.get(Resource::IronIngot) >= 2;
        // Staff the research network early without delaying the second
        // CityHub: the saving_city_hub guard keeps its materials reserved.
        if auto_build
            && core_industry_ready
            && !research_complete
            && !saving_city_hub
            && colony.count_or_planned(Building::ResearchLab) < 3
            && (cities >= 2 || colony.stockpile.get(Resource::StoneBrick) >= 12)
            && afford(colony, Building::ResearchLab)
        {
            return GameAction::PlaceBuilding(Building::ResearchLab);
        }
        let needed_planks = space_cost
            .iter()
            .find(|(resource, _)| *resource == Resource::Planks)
            .map(|(_, amount)| *amount)
            .unwrap_or(0);
        // Keep a full workforce while the space program needs Planks, but
        // once eight bots exist do not spend the next 6 Planks on recruits
        // until the stage's reserve plus that recruiting buffer is banked.
        let space_recruit_gate = needed_planks == 0
            || colony.bots.len() < 8
            || colony.stockpile.get(Resource::Planks) >= needed_planks + 6;
        let recruit_gate = space_recruit_gate
            && (if core_industry_ready {
                colony.bots.len() < 6
                    || (colony.bots.len() < 8 && !saving_city_hub)
                    || (!saving_city_hub
                        && (cities >= 2 || colony.stockpile.get(Resource::Planks) >= 12))
            } else {
                // Grow to 6 bots right after Stonecutter, and up to 8 bots while
                // keeping a 10-Plank buffer for Lab / OreStorage / Smelter.
                (colony.bots.len() < 8
                    && colony.stockpile.get(Resource::Planks) >= 10)
                    || (colony.bots.len() < 6
                        && count(colony, Building::Stonecutter) >= 1)
            });

        // ---- 2. Early harvesters (up to 12) once Sawmill + Workshop +
        //      StoneStorage are online (don't starve Stonecutter if Stone is
        //      ready). ----
        if auto_recruit
            && count(colony, Building::Sawmill) >= 1
            && count(colony, Building::Workshop) >= 1
            && count(colony, Building::StoneStorage) >= 1
            && colony.bots.len() < 12
            && recruit_gate
        {
            for kind in [BotKind::Miner, BotKind::Hauler] {
                if recruit_afford(colony, kind) {
                    return GameAction::RecruitBot(kind);
                }
            }
        }

        // ---- 2a. M17 CIVIL ENGINEERING FIRST: whenever NO reachable
        //      workable harvestable node remains (e.g. Stone/Iron perched
        //      on a hill that flat-only movement cannot climb), queue
        //      earthworks — PlaceRoad lays Cut/Fill (0 StoneBricks) or
        //      Road/Ramp/Tunnel blueprints toward the targets. ----
        let tier = colony.tools.effective();
        let reachable_need = colony.world.nodes.iter().any(|n| {
            crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                && n.kind.yields().is_some_and(|r| colony.has_storage_for(r))
                && colony.is_work_reachable(n.tile)
        });
        // Multi-city fairness: if the Capital's own component has harvesters
        // sitting idle with ZERO reachable nodes AND ZERO workable blueprints
        // on the Capital's continent, trigger PlaceRoad even if a distant
        // 1-bot satellite still has reachable ore!
        let core = colony.core_tile;
        let core_starved = colony
            .bots
            .iter()
            .any(|b| b.kind.harvests() && !b.is_depleted() && colony.same_component(b.tile, core))
            && !colony.blueprints.iter().any(|bp| {
                crate::sim::bot::blueprint_workable(colony, bp)
                    && colony.can_work_from(core, bp.tile)
            })
            && !colony.world.nodes.iter().any(|n| {
                crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                    && n.kind.yields().is_some_and(|r| colony.has_storage_for(r))
                    && colony.can_work_from(core, n.tile)
            });
        // M18 DEADLOCK DETECTOR: when every queued blueprint is a dead ghost
        // (unreachable / unaffordable), `PlaceRoad` must be allowed to fire
        // again so `place_road` can prune them and re-plan a valid corridor.
        let any_workable_bp = colony.has_any_workable_blueprint();
        let bp_room = colony.blueprints.len() < 18 || !any_workable_bp;
        let bricks_needed = if colony.can_queue_launchpad() {
            16
        } else {
            8
        };
        let ingots_needed = if colony.has_orbital_rocketry() { 12 } else { 4 };
        let cells_needed = if colony.has_orbital_rocketry() { 8 } else { 2 };
        let stone_bricks = colony.stockpile.get(Resource::StoneBrick);
        let launchpad_reserve = colony.can_queue_launchpad() && stone_bricks < 20;
        let surplus_dirt = colony.stockpile.get(Resource::Dirt) >= 2 && colony.bots.len() >= 6;
        let prerequisite_bricks_needed = count(colony, Building::Stonecutter) >= 1
            && (colony.count_or_planned(Building::OreStorage) == 0
                || colony.count_or_planned(Building::Smelter) == 0
                || colony.count_or_planned(Building::ResearchLab) == 0);
        // A node can be technically work-reachable yet still be too far from
        // pavement: bots then burn their battery walking off-road and return
        // to a charger forever.  Treat those nodes as starved as well.
        let pavement = pavement_tiles(colony);
        let wood_starved = colony.stockpile.get(Resource::Wood) == 0
            && colony.stockpile.get(Resource::Planks) < 8
            && !has_paved_near_node(
                colony,
                crate::voxel::block::Block::Wood,
                3,
                &pavement,
            );
        let stone_starved = count(colony, Building::StoneStorage) >= 1
            && colony.stockpile.get(Resource::Stone) == 0
            && colony.stockpile.get(Resource::StoneBrick) < bricks_needed
            && !has_paved_near_node(
                colony,
                crate::voxel::block::Block::Stone,
                3,
                &pavement,
            );
        let iron_starved = count(colony, Building::OreStorage) >= 1
            && colony.stockpile.get(Resource::IronOre) == 0
            && colony.stockpile.get(Resource::IronIngot) < ingots_needed
            && !has_paved_near_node(
                colony,
                crate::voxel::block::Block::IronOre,
                3,
                &pavement,
            );
        let crystal_starved = count(colony, Building::CrystalStorage) >= 1
            && colony.stockpile.get(Resource::AetherCrystal) == 0
            && colony.stockpile.get(Resource::AetherCell) < cells_needed
            && !has_paved_near_node(
                colony,
                crate::voxel::block::Block::AetherCore,
                3,
                &pavement,
            );
        // While saving for a Launchpad, even a partial brick stock must go
        // toward reaching the quarry: 1-2 bricks can be the only way to get
        // from 1..=15 bricks to the 16-brick Launchpad requirement.
        let launchpad_stone_rescue = stone_starved
            && colony.can_queue_launchpad()
            && colony.stockpile.get(Resource::StoneBrick) < 16;
        let mining_stalled =
            colony.tick_count.saturating_sub(colony.last_mine_tick) >= 120;
        let starvation_rescue = !reachable_need
            || core_starved
            || launchpad_stone_rescue
            || wood_starved
            || stone_starved
            || iron_starved
            || crystal_starved
            || mining_stalled;
        if auto_build && count(colony, Building::Stonecutter) >= 1 {
            for kind in [
                Building::ChargingStation,
                Building::ResearchLab,
                Building::OreStorage,
                Building::Smelter,
                Building::CrystalStorage,
                Building::AetherRefinery,
            ] {
                if kind == Building::ResearchLab && research_complete {
                    continue;
                }
                if colony.count_or_planned(kind) == 0 && afford(colony, kind) {
                    return GameAction::PlaceBuilding(kind);
                }
            }
        }
        if auto_roads && bp_room && starvation_rescue {
            return GameAction::PlaceRoad;
        }

        // ---- 2a0. Build the 1st ChargingStation immediately after the
        //      initial Stonecutter, before road highways drain StoneBricks.
        //      Do not wait for six bots: a small off-road workforce can
        //      otherwise stall on ColonyCore's trickle charge alone. ----
        let any_low = colony.bots.iter().any(|b| b.is_depleted());
        if auto_build
            && count(colony, Building::Stonecutter) >= 1
            && colony.count_or_planned(Building::ChargingStation) == 0
            && afford(colony, Building::ChargingStation)
        {
            return GameAction::PlaceBuilding(Building::ChargingStation);
        }
        // Long highway networks need more charging coverage than the city
        // count alone provides; keep the workforce charged while roads grow.
        if auto_build
            && any_low
            && colony.count_or_planned(Building::ChargingStation) < 6
            && afford(colony, Building::ChargingStation)
        {
            return GameAction::PlaceBuilding(Building::ChargingStation);
        }

        // ---- 2b. Early road highways IMMEDIATELY once Stonecutter is online:
        //      off-road terrain penalties are brutal (0.04x-0.18x speed +
        //      1.8x-3.6x battery drain vs 3.00x speed & 0.45x drain on Road),
        //      so pave starter highways toward forests/quarries/ores right away!
        //      Reserve 4 Bricks for the 1st ChargingStation until it is built. ----
        let roads = count(colony, Building::Road);
        // M18: `bp_room` (defined in 2a) also opens when the queue is full of
        // dead ghosts, so highways resume instead of wedging.
        let min_bricks_early = if !core_industry_ready {
            10
        } else if count(colony, Building::ChargingStation) >= 1 {
            3
        } else {
            7
        };
        if auto_roads
            && count(colony, Building::Stonecutter) >= 1
            && bp_room
            && (roads < 28 || (any_low && cities >= 2 && roads < 140))
            && (stone_bricks >= min_bricks_early || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return GameAction::PlaceRoad;
        }

        // ---- 2c. M15 MULTI-CITY EXPANSION: once heavy industry + the
        //      research network are online, found satellite cities
        //      progressively (each raises the bot cap +12, anchors local
        //      districts and gets highway-prioritized by PlaceRoad). ----
        if auto_build
            && count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
            && !space_supply_pending
            && (cities < 2 || space_cost.is_empty())
            && afford(colony, Building::CityHub)
        {
            return GameAction::PlaceBuilding(Building::CityHub);
        }

        // ---- 3. Full progression chain (labs, ore/crystal storages,
        //      smelters, refineries, extra wood storage) — district caps
        //      SCALE with the founded city count (M15).
        //      M15 P2: while the FIRST satellite is still pending, the iron
        //      industry (OreStorage + Smelter) is gated until the city
        //      materials are in the pipe (8 Planks + 8 Bricks): the Smelter
        //      burns Wood for ingots and would otherwise starve the Sawmill
        //      (and with it the plank supply) exactly when the local resource
        //      ring depletes and hauling ranges grow. ----
        for &(kind, cap) in &district_targets(cities, research_complete) {
            // Keep the district targets stable for the city ladder while
            // preventing optional duplicates from consuming launch materials.
            let cap = match kind {
                Building::WoodStorage => cap.min(2),
                Building::StoneStorage
                | Building::OreStorage
                | Building::CrystalStorage => cap.min(1),
                Building::Sawmill
                | Building::Stonecutter
                | Building::AetherRefinery => cap.min(1),
                Building::Smelter => cap.min(2),
                Building::ChargingStation => cities.max(1 + roads / 60).min(6),
                _ => cap,
            };
            // The first-supply pass above has priority over every optional
            // district.  Do not let a lab, wood store, or another industry
            // consume the resources needed by a missing supply-chain piece.
            if space_supply_pending {
                continue;
            }
            // The starter WoodStorage is already online. Keep its Plank cost
            // out of the budget until every core-industry piece is planned.
            if kind == Building::WoodStorage && !core_industry_ready {
                continue;
            }
            if saving_city_hub
                && matches!(
                    kind,
                    Building::ResearchLab
                        | Building::WoodStorage
                        | Building::CrystalStorage
                        | Building::AetherRefinery
                        | Building::Smelter
                )
            {
                continue;
            }
            // M21: reserve every resource in the active space-program
            // purchase (Launchpad or rocket stage), not just iron/cells.
            // Missing supply-chain pieces remain allowed; duplicate or
            // optional districts may not cannibalize the reserve.
            let essential_missing = colony.count_or_planned(kind) == 0
                && matches!(
                    kind,
                    Building::OreStorage
                        | Building::Smelter
                        | Building::CrystalStorage
                        | Building::AetherRefinery
                        | Building::ChargingStation
                        | Building::Sawmill
                        | Building::Stonecutter
                        | Building::Workshop
                );
            let spends_space_resource = kind.cost().iter().any(|&(resource, _)| {
                space_cost
                    .iter()
                    .any(|(needed, _)| *needed == resource)
            });
            if !space_cost.is_empty()
                && !essential_missing
                && colony.count_or_planned(kind) >= 1
                && spends_space_resource
            {
                continue;
            }
            if auto_build && colony.count_or_planned(kind) < cap && afford(colony, kind) {
                return GameAction::PlaceBuilding(kind);
            }
        }

        // ---- 3b. WOOD-FIRST CORRIDOR: starter Wood is the early energy +
        //      plank backbone; once fewer than 4 Wood nodes remain AND wood
        //      is genuinely scarce, pave toward the nearest forest NOW
        //      (before depletion) instead of waiting for a Lab — early
        //      on-road hauling is the boom kick. Gated on `wood_starved` so
        //      a healthy colony never diverts harvesters into a corridor.
        let wood_nodes = colony
            .world
            .nodes
            .iter()
            .filter(|n| n.kind == crate::voxel::block::Block::Wood)
            .count();
        if auto_roads
            && bp_room
            && wood_nodes < 4
            && wood_starved
            && count(colony, Building::Road) < 24
            && (surplus_dirt || stone_bricks >= 3)
        {
            return GameAction::PlaceRoad;
        }

        // ---- 4. Proactive planetary highway & bridge expansion right from
        //      Age II (Stonecutter online, or surplus Dirt from earthworks!):
        //      roads are cheap (1 Dirt on flat land or 1 Brick) and pay back
        //      3.0x speed + 0.45x energy drain + Bridge Runner bonuses.
        //      While saving for CityHub #1, keep an 8-brick reserve for the hub
        //      while still paving flat Dirt roads freely. ----
        let brick_floor = if saving_city_hub && colony.stockpile.get(Resource::Planks) >= 4 {
            10
        } else {
            3
        };
        let brick_floor = if prerequisite_bricks_needed {
            brick_floor.max(6)
        } else {
            brick_floor
        };
        let surplus_bricks = stone_bricks >= brick_floor;
        if auto_roads
            && count(colony, Building::ResearchLab) >= 1
            && bp_room
            && (if colony.has_orbital_rocketry() {
                roads < 300
            } else {
                roads < 480
            })
            && (surplus_bricks || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return GameAction::PlaceRoad;
        }

        // ---- 5. Workforce scaling up to the dynamic city cap (<= 72)
        //      Staff up to three ResearchLabs with Researchers once the core
        //      industry is ready; researchers also recharge depleted teammates. ----
        let work_cap = colony.bot_cap().min(72);
        let lab_count = count(colony, Building::ResearchLab);
        let res_count = colony
            .bots
            .iter()
            .filter(|b| b.kind == BotKind::Researcher)
            .count();
        if auto_recruit
            && colony.bots.len() < work_cap
            && recruit_gate
            && core_industry_ready
            && colony.bots.len() >= 6
            && lab_count >= 1
            && !research_complete
            && res_count < lab_count.min(3)
            && recruit_afford(colony, BotKind::Researcher)
        {
            return GameAction::RecruitBot(BotKind::Researcher);
        }
        if auto_recruit && colony.bots.len() < work_cap && recruit_gate {
            for kind in [BotKind::Miner, BotKind::Hauler] {
                if recruit_afford(colony, kind) {
                    return GameAction::RecruitBot(kind);
                }
            }
        }
        if auto_recruit
            && colony.bots.len() < work_cap
            && recruit_gate
            && core_industry_ready
            && colony.bots.len() >= 6
            && lab_count >= 1
            && !research_complete
            && res_count < lab_count.min(3)
            && recruit_afford(colony, BotKind::Researcher)
        {
            return GameAction::RecruitBot(BotKind::Researcher);
        }

        // ---- 6. Keep extending planetary highways whenever bricks allow
        //      (capped like section 5, using the same reserve as section 4 so
        //      a small brick stock can still reach a starved resource). ----
        if auto_roads
            && bp_room
            && (if colony.has_orbital_rocketry() {
                roads < 300
            } else {
                roads < 600
            })
            && (stone_bricks >= brick_floor || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return GameAction::PlaceRoad;
        }

        GameAction::Wait
    }

    /// Current goal for the HUD strategy panel (e.g. "Saving for Sawmill
    /// (Wood 2/4)", "Researching Metallurgy (15/20)").
    pub fn current_goal(colony: &Colony) -> String {
        // ---- M21 space program goals (outrank everything). ----
        if colony.starship_launched {
            return "Colony Starship Launched! Deploy to a New Planet".to_string();
        }
        if colony.can_launch_starship() {
            return "STARSHIP READY! Press [LAUNCH STARSHIP!]".to_string();
        }
        if let Some((stage, frac)) = colony.rocket_stage_in_progress() {
            return format!(
                "Assembling Starship Stage {stage} ({:.0}%)",
                frac * 100.0
            );
        }
        if colony.can_queue_launchpad() {
            if afford(colony, Building::Launchpad) {
                return "Building Orbital Launchpad".to_string();
            }
            let missing: Vec<String> = Building::Launchpad
                .cost()
                .iter()
                .filter(|(r, n)| colony.stockpile.get(*r) < *n)
                .map(|(r, n)| format!("{} {}/{}", r.name(), colony.stockpile.get(*r), n))
                .collect();
            if !missing.is_empty() {
                return format!("Saving for Launchpad ({})", missing.join(", "));
            }
            return "Building Orbital Launchpad".to_string();
        }
        if let Some(stage) = colony.next_rocket_stage() {
            return format!(
                "Saving for Starship Stage {stage}: {}",
                crate::sim::buildings::rocket_stage_name(stage)
            );
        }
        // Research in flight.
        if let Some(next) = colony.tech.next() {
            return format!(
                "Researching {} ({}/{})",
                next.name(),
                colony.tech.progress,
                next.cost()
            );
        }
        // M15: satellite city founding in flight (saving / building).
        let cities = colony.city_hubs().len();
        let research_complete = colony.tech.next().is_none();
        if count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
        {
            return "Founding satellite CityHub!".to_string();
        }
        // Next affordable building in the chain.
        for &(kind, cap) in &district_targets(cities, research_complete) {
            if count(colony, kind) < cap && afford(colony, kind) {
                return format!("Building {}!", kind.name());
            }
        }
        // Saving progress toward the next chain building.
        for &(kind, cap) in &district_targets(cities, research_complete) {
            if count(colony, kind) >= cap {
                continue;
            }
            if let Some(g) = kind.tech_gate() && !has_tech(colony, g) {
                continue;
            }
            let missing: Vec<String> = kind
                .cost()
                .iter()
                .filter(|(r, n)| colony.stockpile.get(*r) < *n)
                .map(|(r, n)| format!("{} {}/{}", r.name(), colony.stockpile.get(*r), n))
                .collect();
            if !missing.is_empty() {
                return format!(
                    "Saving for {} ({})",
                    kind.name(),
                    missing.join(", ")
                );
            }
        }
        // Workforce goals.
        if colony.bots.len() < colony.bot_cap() {
            return format!(
                "Recruiting bots ({}/{})",
                colony.bots.len(),
                colony.bot_cap()
            );
        }
        "Mastering the planet".to_string()
    }

    /// Colony milestones reached so far (HUD milestone list).
    pub fn colony_milestones(colony: &Colony) -> Vec<String> {
        let mut out = Vec::new();
        let has = |k: Building| count(colony, k) > 0;
        if has(Building::Sawmill) {
            out.push("Sawmill online".into());
        }
        if colony.tools.crafted >= 1 {
            out.push("WoodPick crafted".into());
        }
        if has(Building::Stonecutter) {
            out.push("Stonecutter online".into());
        }
        if colony.tools.crafted >= 2 {
            out.push("StonePick crafted".into());
        }
        if has(Building::Smelter) {
            out.push("Smelter online".into());
        }
        if colony.tools.crafted >= 3 {
            out.push("IronPick crafted".into());
        }
        if has(Building::ResearchLab) {
            out.push("Research network running".into());
        }
        if has(Building::AetherRefinery) {
            out.push("AetherRefinery online".into());
        }
        let cities = colony.city_hubs().len();
        if cities >= 2 {
            out.push(format!("{cities} Cities founded"));
        }
        if has_tech(colony, Tech::PlanetaryUnity) {
            out.push("Planetary Unity mastered".into());
        }
        if colony.bots.len() >= 16 {
            out.push("16+ bot workforce".into());
        }
        out
    }

    /// The building the AI is SAVING for right now (feed label helper):
    /// first chain building not yet placed beyond cap, or none.
    #[allow(dead_code)]
    pub fn next_target_building(_colony: &Colony) -> Option<Placed> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::TileCoord;

    fn boot() -> Colony {
        Colony::new(11)
    }

    #[test]
    fn surface_only_loop_has_no_dig_macros() {
        let c = boot();
        let a = OptimalAgent::decide(&c);
        // Zero DigShaft/DigDeeper/BuildLift macros in the space.
        assert!(matches!(a, GameAction::Wait | GameAction::PlaceBuilding(_) | GameAction::RecruitBot(_) | GameAction::PlaceRoad));
    }

    /// M20: modular autonomy toggles gate each action family independently;
    /// (false, false, false) always returns Wait.
    #[test]
    fn decide_filtered_respects_modular_autonomy_toggles() {
        let mut c = boot();
        // Stock the pantry so every family WOULD fire if enabled.
        for (r, n) in [
            (Resource::Wood, 20),
            (Resource::Planks, 20),
            (Resource::StoneBrick, 20),
            (Resource::Stone, 20),
            (Resource::IronIngot, 10),
        ] {
            c.stockpile.add(r, n);
        }
        // Sanity: with everything on, the agent does something.
        assert!(!matches!(OptimalAgent::decide(&c), GameAction::Wait));
        // auto_build off => never PlaceBuilding.
        let a = OptimalAgent::decide_filtered(&c, false, true, true);
        assert!(!matches!(a, GameAction::PlaceBuilding(_)), "{a:?}");
        // auto_roads off => never PlaceRoad.
        let a = OptimalAgent::decide_filtered(&c, true, false, true);
        assert!(!matches!(a, GameAction::PlaceRoad), "{a:?}");
        // auto_recruit off => never RecruitBot.
        let a = OptimalAgent::decide_filtered(&c, true, true, false);
        assert!(!matches!(a, GameAction::RecruitBot(_)), "{a:?}");
        // All off => Wait (nothing enabled is actionable).
        let a = OptimalAgent::decide_filtered(&c, false, false, false);
        assert!(matches!(a, GameAction::Wait), "{a:?}");
        // Each family alone fires its own action when affordable.
        assert!(matches!(
            OptimalAgent::decide_filtered(&c, true, false, false),
            GameAction::PlaceBuilding(_)
        ));
        assert!(matches!(
            OptimalAgent::decide_filtered(&c, false, true, false),
            GameAction::PlaceRoad
        ));
        assert!(matches!(
            OptimalAgent::decide_filtered(&c, false, false, true),
            GameAction::RecruitBot(_)
        ));
    }

    #[test]
    fn bootstrap_recruits_and_builds() {
        let mut c = boot();
        // Zero scratch: bots must MINE first; the agent builds/recruits the
        // moment resources allow (colony ticks interleaved). M13 pacing:
        // grass slogs at 0.40 tiles/tick, so the full ladder needs a longer
        // runway than the M12 1.0 tiles/tick baseline.
        let mut recruited = 0;
        let mut built = 0;
        for _ in 0..800 {
            let a = OptimalAgent::decide(&c);
            match a {
                GameAction::RecruitBot(_) => {
                    crate::sim::actions::apply_action(&mut c, &a);
                    recruited += 1;
                }
                GameAction::PlaceBuilding(_) => {
                    crate::sim::actions::apply_action(&mut c, &a);
                    built += 1;
                }
                _ => {}
            }
            c.tick();
        }
        assert!(built > 0, "chain built nothing");
        assert!(recruited > 0 || c.bots.len() > 4, "no early harvesters recruited");
    }

    #[test]
    fn full_episode_grows_score_and_places_surface_things() {
        let mut c = boot();
        let s0 = crate::sim::score::CivScore::compute(&c).total;
        // M13 pacing: 0.40 tiles/tick grass slogging slows the whole chain
        // ~2.5x vs the M12 baseline (first ResearchLab lands ~t=970).
        for t in 0..1600u64 {
            if t.is_multiple_of(8) {
                let a = OptimalAgent::decide(&c);
                crate::sim::actions::apply_action(&mut c, &a);
            }
            c.tick();
        }
        let s1 = crate::sim::score::CivScore::compute(&c).total;
        assert!(s1 > s0, "score grew: {s0} -> {s1}");
        assert!(c.bots.len() > 4, "workforce grew: {}", c.bots.len());
        // Real surface buildings were placed.
        assert!(c.buildings.iter().any(|b| b.kind == Building::Sawmill));
        assert!(c.buildings.iter().any(|b| b.kind == Building::ResearchLab));
        // Surface nodes were harvested + deposited.
        assert!(c.mined_total > 0);
    }

    /// M15: the Optimal agent founds at least one satellite city on a
    /// long episode (Smelter + ResearchLab online => progressive CityHub
    /// founding), raising the bot cap and registering a named city.
    /// M15 P2 runway: 2200 -> 3000 ticks — the petri-dish economy (energy
    /// burn + depleted local resource rings + banked city materials) slows
    /// the first satellite to ~t=2600.
    #[test]
    fn optimal_agent_expands_to_multiple_cities() {
        let mut c = boot();
        // M17 pacing: flat-only movement + physical blueprint construction
        // slow the early chain (roads/viaducts are bot-built), so the
        // multi-city episode gets a generous budget.
        for t in 0..6000u64 {
            if t.is_multiple_of(8) {
                let a = OptimalAgent::decide(&c);
                crate::sim::actions::apply_action(&mut c, &a);
            }
            c.tick();
            // Early exit once the satellite city EXISTS (the test's goal —
            // keeps the suite well inside the 10s CPU-only budget).
            if t >= 64 && c.cities().len() >= 2 {
                break;
            }
        }
        let cities = c.cities();
        assert!(
            cities.len() >= 2,
            "no satellite city founded: {} cities | bots={} low={} roads={} saw={} cut={} smelt={} lab={} chg={} tool={} P={} B={} I={} W={} S={}",
            cities.len(),
            c.bots.len(),
            c.bots.iter().filter(|b| b.is_depleted()).count(),
            count(&c, Building::Road),
            count(&c, Building::Sawmill),
            count(&c, Building::Stonecutter),
            count(&c, Building::Smelter),
            count(&c, Building::ResearchLab),
            count(&c, Building::ChargingStation),
            c.tools.effective(),
            c.stockpile.get(Resource::Planks),
            c.stockpile.get(Resource::StoneBrick),
            c.stockpile.get(Resource::IronIngot),
            c.stockpile.get(Resource::Wood),
            c.stockpile.get(Resource::Stone),
        );
        assert!(cities.iter().any(|ci| ci.is_capital));
        assert!(cities.iter().any(|ci| !ci.is_capital));
        // The satellite city raised the dynamic bot cap (clamped at MAX_BOT_CAP).
        assert_eq!(
            c.bot_cap(),
            (crate::sim::actions::BOT_CAP + (cities.len() - 1) * 12).min(crate::sim::MAX_BOT_CAP)
        );
        // Milestone feed reports the multi-city empire.
        let m = OptimalAgent::colony_milestones(&c);
        assert!(
            m.iter().any(|s| s.contains("Cities founded")),
            "{m:?}"
        );
    }

    /// M18: the flat-only engineering fixes (material-aware corridor costs,
    /// break-on-unbuildable-gap, dead-blueprint pruning, free hill-cut /
    /// dirt-borrow fallbacks) must keep the Optimal agent growing on DIVERSE
    /// seeds: no depleted-starter-meadow stalls, real mining + engineering.
    #[test]
    fn optimal_agent_never_stalls_across_diverse_seeds() {
        for seed in [1u64, 7, 11, 42, 99, 7_797_926_479_904_853_473, 590_278_744_785_759_813] {
            let mut c = Colony::new(seed);
            let mut sawmill = false;
            let mut stonecutter = false;
            let mut roads_seen = 0usize;
            let mut blueprints_seen = 0usize;
            let mut stalls = 0usize;
            for t in 0..1000u64 {
                if t.is_multiple_of(8) {
                    let a = OptimalAgent::decide(&c);
                    crate::sim::actions::apply_action(&mut c, &a);
                }
                c.tick();
                sawmill |= c.buildings.iter().any(|b| b.kind == Building::Sawmill);
                stonecutter |= c.buildings.iter().any(|b| b.kind == Building::Stonecutter);
                roads_seen = roads_seen.max(c.buildings.iter().filter(|b| b.kind == Building::Road).count());
                blueprints_seen = blueprints_seen.max(c.blueprints.len());
                // Anti-stall probe: a non-empty queue of DEAD blueprints with
                // zero reachable resources is exactly the old deadlock.
                let reachable_need = c.world.nodes.iter().any(|n| {
                    crate::sim::tools::ToolInventory::can_mine(c.tools.effective(), n.kind)
                        && n.kind.yields().is_some_and(|r| c.has_storage_for(r))
                        && c.is_work_reachable(n.tile)
                });
                if !c.blueprints.is_empty() && !c.has_any_workable_blueprint() && !reachable_need {
                    stalls += 1;
                }
            }
            let reachable_end = c.world.nodes.iter().any(|n| {
                crate::sim::tools::ToolInventory::can_mine(c.tools.effective(), n.kind)
                    && n.kind.yields().is_some_and(|r| c.has_storage_for(r))
                    && c.is_work_reachable(n.tile)
            });
            assert!(
                c.mined_total >= 15,
                "seed {seed}: mining stalled at {} | bots {} roads {roads_seen} bp {blueprints_seen} stalls {stalls}",
                c.mined_total,
                c.bots.len()
            );
            assert!(sawmill && stonecutter, "seed {seed}: no Sawmill/Stonecutter");
            assert!(
                roads_seen > 0 || blueprints_seen > 0,
                "seed {seed}: no roads or earthworks ever built"
            );
            assert!(
                c.has_any_workable_blueprint() || reachable_end,
                "seed {seed}: ended with dead blueprints and no reachable resources"
            );
            assert!(
                stalls < 400,
                "seed {seed}: wedged in the deadlock for {stalls}/1000 ticks"
            );
        }
    }

    /// M15: desired-city ladder + dynamic district caps.
    #[test]
    fn city_expansion_ladder_and_district_scaling() {
        let c = boot();
        assert_eq!(desired_cities(&c), 1, "boot: capital only");
        // Smelter + ResearchLab online => 2 cities desired.
        let mut c2 = Colony::new(11);
        for kind in [Building::Smelter, Building::ResearchLab] {
            c2.buildings.push(Placed {
                kind,
                tile: TileCoord::new(crate::voxel::Face::PosY, 30, 30),
            });
        }
        assert_eq!(desired_cities(&c2), 2);
        // District caps scale with cities.
        let d1 = district_targets(1, false);
        let d3 = district_targets(3, false);
        assert!(d1.iter().all(|&(kind, cap)| kind != Building::ResearchLab || cap <= 1));
        assert!(d3.contains(&(Building::ResearchLab, 9)));
        assert!(d3.contains(&(Building::WoodStorage, 4)));
        assert!(d1.contains(&(Building::WoodStorage, 2)));
        assert!(d1.contains(&(Building::Workshop, 1)));
        assert!(d3.contains(&(Building::Workshop, 1)));
        // M15 P3: Chargers scale with the founded city count.
        assert!(d1.contains(&(Building::ChargingStation, 1)));
        assert!(d3.contains(&(Building::ChargingStation, 3)));
    }

    #[test]
    fn goals_and_milestones_are_human_readable() {
        let mut c = boot();
        let g = OptimalAgent::current_goal(&c);
        assert!(!g.is_empty() && !g.contains("GameAction"), "{g}");
        assert!(g.contains("Recruiting") || g.contains("Building") || g.contains("Saving") || g.contains("Researching"), "{g}");
        // Researching goal appears once labs exist.
        c.buildings.push(Placed {
            kind: Building::ResearchLab,
            tile: TileCoord::new(crate::voxel::Face::PosY, 30, 30),
        });
        for _ in 0..50 {
            c.tick();
        }
        let g = OptimalAgent::current_goal(&c);
        assert!(g.contains("Researching") || g.contains("Building") || g.contains("Saving"), "{g}");
        // Milestones: nothing at boot except maybe nothing; after research,
        // the research-network milestone appears.
        c.tech.add_science(60);
        let m = OptimalAgent::colony_milestones(&c);
        assert!(m.iter().any(|s| s.contains("Research network")), "{m:?}");
    }

    #[test]
    fn quest_ladder_advances_step_by_step() {
        let mut c = boot();
        let q = current_quest(&c);
        assert_eq!((q.step, q.total), (1, 10));
        assert_eq!(q.title, "Build a Sawmill");
        assert!(q.progress.contains("Sawmill 0/1"), "{}", q.progress);
        assert!(!q.done);
        // Place the ladder's buildings + max tools => quest 10.
        for kind in [
            Building::Sawmill,
            Building::Workshop,
            Building::StoneStorage,
            Building::Stonecutter,
            Building::OreStorage,
            Building::Smelter,
            Building::ResearchLab,
            Building::CrystalStorage,
            Building::AetherRefinery,
        ] {
            c.buildings.push(Placed {
                kind,
                tile: TileCoord::new(crate::voxel::Face::PosY, 30, 30),
            });
        }
        // Quest 5 needs 2 paved Road tiles.
        for du in 1..=2i32 {
            c.buildings.push(Placed {
                kind: Building::Road,
                tile: crate::voxel::step_tile(
                    TileCoord::new(crate::voxel::Face::PosY, 30, 30),
                    du,
                    0,
                ),
            });
        }
        c.tools.crafted = 3;
        // Quest 10: 3 cities (ColonyCore capital + 2 CityHubs) + PlanetaryUnity.
        for _ in 0..2 {
            c.buildings.push(Placed {
                kind: Building::CityHub,
                tile: TileCoord::new(crate::voxel::Face::PosY, 40, 40),
            });
        }
        assert_eq!(c.cities().len(), 3);
        // M21 quest 9: OrbitalRocketry researched + the ONE Launchpad built.
        c.tech.researched.push(Tech::OrbitalRocketry);
        c.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: TileCoord::new(crate::voxel::Face::PosY, 30, 30),
        });
        let q = current_quest(&c);
        assert_eq!(q.step, 10, "{}", q.progress);
        assert!(!q.done, "starship not launched yet");
        assert!(q.progress.contains("Stage 0/4"), "{}", q.progress);
        // M21 quest 10: LIFTOFF completes the ladder.
        c.starship_stage = 5;
        c.starship_launched = true;
        let q = current_quest(&c);
        assert!(q.done);
        assert_eq!(q.title, "Colony Mastery Complete!");
        assert_eq!(q.unlocks, "The whole 360° world is yours");
        // all_quests helper: 10 rungs, step numbers 1..=10.
        let all = all_quests(&c);
        assert_eq!(all.len(), 10);
        assert!(all.iter().zip(1..).all(|(q, i)| q.step == i));
    }

    /// M21: the Optimal agent drives the full Age V space program —
    /// `PlaceBuilding(Launchpad)` first, then `BuildRocketStage` for
    /// Stages 2, 3 and 4 (bot-built, paid upfront), stopping at Stage 4
    /// (READY TO LAUNCH) so the player gets the final launch click.
    #[test]
    fn optimal_agent_prioritizes_launchpad_and_rocket_stages() {
        let mut c = boot();
        // Age V capstone + fully stocked space-program materials.
        for t in Tech::ORDER {
            c.tech.researched.push(t);
        }
        for (r, n) in [
            (Resource::Planks, 40),
            (Resource::StoneBrick, 40),
            (Resource::IronIngot, 40),
            (Resource::AetherCell, 20),
        ] {
            c.stockpile.add(r, n);
        }
        // 1. Launchpad first.
        let a = OptimalAgent::decide(&c);
        assert_eq!(a, GameAction::PlaceBuilding(Building::Launchpad), "{a:?}");
        crate::sim::actions::apply_action(&mut c, &a);
        // Bots build the foundation (starship stage 1).
        for _ in 0..400 {
            c.tick();
        }
        assert_eq!(c.starship_stage, 1, "launchpad not built");
        assert!(c.launchpad_tile().is_some());
        // 2-4. Each stage queues via BuildRocketStage, then bots assemble it.
        for stage in 2..=4u8 {
            let a = OptimalAgent::decide(&c);
            assert_eq!(a, GameAction::BuildRocketStage, "stage {stage}: {a:?}");
            crate::sim::actions::apply_action(&mut c, &a);
            assert!(c.next_rocket_stage().is_none(), "stage {stage} queued");
            for _ in 0..400 {
                c.tick();
            }
            assert_eq!(c.starship_stage, stage, "stage {stage} not assembled");
        }
        // Stage 4 = READY TO LAUNCH; the agent STOPS (player launches).
        assert!(c.can_launch_starship());
        let a = OptimalAgent::decide(&c);
        assert!(!matches!(a, GameAction::BuildRocketStage), "{a:?}");
    }
}