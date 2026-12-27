//! M12 Optimal Heuristic Strategy: a goal-driven colony manager that plays
//! the game through the SAME unified `GameAction` API as human play (zero cheating). SURFACE-ONLY zero-to-hero loop:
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
    GameAction, has_paved_near_node, pavement_tiles_with_knowledge, recruit_cost,
    space_cost_amount, space_program_cost,
};
use crate::sim::actions::BOT_CAP;
use crate::sim::bot::{
    BotKind, PlanningKnowledge, blueprint_workable_with_knowledge, harvest_node_ready,
};
use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::tech::Tech;
use crate::sim::buildings::Placed;
use crate::sim::{BOT_CAP_PER_CITY, Colony, MAX_BOT_CAP};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptimalDecision {
    pub action: GameAction,
    pub reason: String,
}

pub struct OptimalAgent;

fn count(colony: &Colony, kind: Building) -> usize {
    colony
        .buildings
        .iter()
        .filter(|building| {
            building.kind == kind && colony.is_tile_discovered(building.tile)
        })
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

fn recruit_afford(
    colony: &Colony,
    kind: BotKind,
    known_bot_count: usize,
    work_cap: usize,
) -> bool {
    known_bot_count < work_cap
        && recruit_cost(kind)
            .iter()
            .all(|&(r, n)| colony.stockpile.has(r, n))
}

fn has_tech(colony: &Colony, t: Tech) -> bool {
    colony.tech.researched.contains(&t)
}

/// Whether any known node of `block` can be mined and deposited by at least
/// one living, known harvester. This is the brick-saving alternative to
/// pavement proximity: an already-workable off-road node must not trigger a
/// paid convenience road while refined materials are being reserved.
fn has_harvestable_node(
    colony: &Colony,
    knowledge: &PlanningKnowledge,
    tier: u8,
    block: crate::voxel::block::Block,
) -> bool {
    colony.known_nodes().any(|node| {
        node.kind == block
            && knowledge.known_bots(&colony.bots).any(|bot| {
                bot.kind.harvests()
                    && !bot.is_depleted()
                    && harvest_node_ready(colony, knowledge, bot.tile, tier, node)
            })
    })
}

/// The zero-to-hero building progression (strict order, affordability
/// gated). Planks are never overspent: Workshop/StoneStorage go up BEFORE
/// early-harvester recruiting starts eating Planks. M15: the district caps
/// SCALE with the founded city count (see `district_targets`) — same order,
/// dynamic caps. Once research is complete, labs and researchers are retired.
fn district_targets(
    cities: usize,
    research_complete: bool,
    known_bot_count: usize,
) -> [(Building, usize); 12] {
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
        (
            Building::ChargingStation,
            cities.max(usize::from(known_bot_count >= 12) * 2).min(5),
        ),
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
    let knowledge = PlanningKnowledge::new(colony);
    let bots = knowledge.known_bots(&colony.bots).count();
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

pub use crate::sim::quests::{all_quests, current_quest};

impl OptimalAgent {
    /// Decide the next action from the live colony state (all autonomy on).
    pub fn decide(colony: &Colony) -> GameAction {
        Self::decide_with_reason(colony).action
    }

    /// Decide with all autonomy on and include the planner's explanation.
    pub fn decide_with_reason(colony: &Colony) -> OptimalDecision {
        Self::decide_filtered_with_reason(colony, true, true, true)
    }

    /// M20: modular autonomy — each flag gates its own action family:
    /// `auto_build` (PlaceBuilding), `auto_roads` (PlaceRoad),
    /// `auto_recruit` (RecruitBot). A disabled family simply falls through
    /// to the next priority; `Wait` when nothing enabled is actionable.
    #[allow(dead_code)] // Reason-free API retained for existing callers and tests.
    pub fn decide_filtered(
        colony: &Colony,
        auto_build: bool,
        auto_roads: bool,
        auto_recruit: bool,
    ) -> GameAction {
        Self::decide_filtered_with_reason(colony, auto_build, auto_roads, auto_recruit).action
    }

    /// M20 decision with a concise, player-readable explanation.
    pub fn decide_filtered_with_reason(
        colony: &Colony,
        auto_build: bool,
        auto_roads: bool,
        auto_recruit: bool,
    ) -> OptimalDecision {
        let knowledge = PlanningKnowledge::new(colony);
        let known_bot_count = knowledge.known_bots(&colony.bots).count();
        let known_city_count = colony
            .city_hubs()
            .into_iter()
            .filter(|&tile| knowledge.is_known(tile))
            .count();
        // ---- 0. M21 SPACE PROGRAM (Age V): once Orbital Rocketry is
        //      researched the ONE Launchpad + the 4 physical starship
        //      stages are the TOP priority. Bank the active purchase's full
        //      cost instead of spending its materials on optional districts. ----
        let space_cost = space_program_cost(colony);
        let space_program_active = colony.has_orbital_rocketry() && colony.starship_stage < 5;
        let research_complete = colony.tech.next().is_none();
        let sci_to_orbital: u32 = if colony.has_orbital_rocketry() {
            0
        } else {
            let mut rem = 0u32;
            for tech in [
                Tech::Metallurgy,
                Tech::Logistics,
                Tech::BioEngineering,
                Tech::AetherPower,
                Tech::PlanetaryUnity,
                Tech::OrbitalRocketry,
            ] {
                if !colony.tech.researched.contains(&tech) {
                    rem = rem.saturating_add(tech.cost());
                }
            }
            rem.saturating_sub(colony.tech.progress)
        };
        let prebanking_launchpad = !colony.has_orbital_rocketry()
            && sci_to_orbital <= 260
            && count(colony, Building::ResearchLab) >= 2;
        let pause_research_for_space =
            research_complete || (space_program_active && !space_cost.is_empty());
        let stonecutter_started =
            colony.count_or_planned(Building::Stonecutter) >= 1;
        let core_industry_ready = stonecutter_started
            && colony.count_or_planned(Building::ChargingStation) >= 1
            && (research_complete
                || colony.count_or_planned(Building::ResearchLab) >= 1)
            && colony.count_or_planned(Building::OreStorage) >= 1
            && colony.count_or_planned(Building::Smelter) >= 1;
        // Road-only modes may bootstrap before the Stonecutter because no
        // building purchase can compete. With building autonomy enabled, wait
        // for core industry; emergency resource rescue remains below.
        let proactive_roads_allowed = !space_program_active
            && (core_industry_ready || (!stonecutter_started && !auto_build));
        if auto_build {
            if colony.can_queue_launchpad() && afford(colony, Building::Launchpad) {
                return OptimalDecision {
                    action: GameAction::PlaceBuilding(Building::Launchpad),
                    reason: "Launching pad: Orbital Rocketry ready".to_string(),
                };
            }
            if let Some(stage) = colony.next_rocket_stage()
                && colony.can_afford_rocket_stage(stage)
            {
                return OptimalDecision {
                    action: GameAction::BuildRocketStage,
                    reason: format!("Building Starship Stage {stage}: materials banked"),
                };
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
                return OptimalDecision {
                    action: GameAction::PlaceBuilding(kind),
                    reason: format!("Bootstrap: building {}", kind.name()),
                };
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
            ]
            .iter()
            .any(|&kind| colony.count_or_planned(kind) == 0);
        if auto_build && space_supply_pending {
            for kind in [
                Building::OreStorage,
                Building::Smelter,
            ] {
                if colony.count_or_planned(kind) == 0 && afford(colony, kind) {
                    return OptimalDecision {
                        action: GameAction::PlaceBuilding(kind),
                        reason: format!("Space supply: building {} for Starship", kind.name()),
                    };
                }
            }
        }

        // M15 P2: first-satellite bookkeeping — allow quick ramp up to 6
        // starter bots, then while the FIRST CityHub is pending, gate extra
        // recruits (6 Planks/bot) on a 12-Plank buffer so surplus Planks bank
        // toward OreStorage/Smelter and CityHub (6/8/2).
        let cities = known_city_count;
        let can_found_city = count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
            && !space_supply_pending
            && (cities < 2 || space_cost.is_empty())
            && crate::sim::actions::has_city_site(colony);
        // ---- 1b. M15 MULTI-CITY EXPANSION: if a new CityHub is affordable
        //      and a discovered distant site exists, found it IMMEDIATELY
        //      before recruits/roads eat its 6 Planks + 8 Bricks! ----
        if auto_build && can_found_city && afford(colony, Building::CityHub) {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::CityHub),
                reason: format!("Expanding empire: founding CityHub #{}", cities + 1),
            };
        }
        let saving_city_hub =
            can_found_city && colony.stockpile.get(Resource::IronIngot) >= 2;
        // The second lab is an immediate science-throughput investment once
        // core industry is ready. Only the third lab waits for a second city
        // or a larger brick buffer; in particular, do not block lab #2 behind
        // a CityHub reserve.
        let research_lab_count = colony.count_or_planned(Building::ResearchLab);
        let research_lab_ready = if prebanking_launchpad {
            false
        } else {
            match research_lab_count {
                0 | 1 => true,
                2 => {
                    cities >= 2
                        || (!saving_city_hub && known_bot_count >= 10)
                        || colony.stockpile.get(Resource::StoneBrick) >= 12
                }
                3 => {
                    cities >= 2
                        && !saving_city_hub
                        && sci_to_orbital > 550
                        && known_bot_count >= 16
                        && colony.stockpile.get(Resource::StoneBrick) >= 14
                        && colony.stockpile.get(Resource::Planks) >= 14
                }
                _ => false,
            }
        };
        if auto_build
            && core_industry_ready
            && !pause_research_for_space
            && research_lab_ready
            && afford(colony, Building::ResearchLab)
        {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::ResearchLab),
                reason: format!(
                    "Scaling research: building ResearchLab #{}",
                    research_lab_count + 1
                ),
            };
        }
        let needed_planks = space_cost
            .iter()
            .find(|(resource, _)| *resource == Resource::Planks)
            .map(|(_, amount)| *amount)
            .unwrap_or(0);
        let needed_bricks = space_cost
            .iter()
            .find(|(resource, _)| *resource == Resource::StoneBrick)
            .map(|(_, amount)| *amount)
            .unwrap_or(0);
        // Keep a full workforce while the space program needs Planks, but
        // once eight bots exist do not spend the next 6 Planks on recruits
        // until the stage's reserve plus that recruiting buffer is banked.
        let space_recruit_gate = needed_planks == 0
            || known_bot_count < 8
            || colony.stockpile.get(Resource::Planks) >= needed_planks + 6;
        let recruit_gate = space_recruit_gate
            && (if core_industry_ready {
                known_bot_count < 6
                    || (known_bot_count < 8 && !saving_city_hub)
                    || (!saving_city_hub
                        && (cities >= 2 || colony.stockpile.get(Resource::Planks) >= 12))
            } else {
                // Grow to 6 bots right after Stonecutter, and up to 8 bots while
                // keeping a 10-Plank buffer for Lab / OreStorage / Smelter.
                (known_bot_count < 8
                    && colony.stockpile.get(Resource::Planks) >= 10)
                    || (known_bot_count < 6
                        && count(colony, Building::Stonecutter) >= 1)
            });

        let work_cap = (BOT_CAP
            + known_city_count.saturating_sub(1) * BOT_CAP_PER_CITY)
            .min(MAX_BOT_CAP)
            .min(72);
        let lab_count = count(colony, Building::ResearchLab);
        let res_count = knowledge
            .known_bots(&colony.bots)
            .filter(|b| b.kind == BotKind::Researcher)
            .count();
        let researcher_needed = auto_recruit
            && known_bot_count < work_cap
            && recruit_gate
            && core_industry_ready
            && known_bot_count >= 6
            && lab_count >= 1
            && !pause_research_for_space
            && !prebanking_launchpad
            && (needed_bricks == 0
                || colony.stockpile.get(Resource::StoneBrick) >= needed_bricks + 4)
            && res_count < lab_count * 2;
        if researcher_needed
            && recruit_afford(colony, BotKind::Researcher, known_bot_count, work_cap)
        {
            return OptimalDecision {
                action: GameAction::RecruitBot(BotKind::Researcher),
                reason: "Recruiting Researcher: Lab understaffed".to_string(),
            };
        }
        // When a Researcher is nearly affordable, do not let a generic recruit
        // consume the last Planks/Bricks needed for that hire. The six-bot and
        // core-industry gates above keep the early workforce growing normally.
        let researcher_cost = recruit_cost(BotKind::Researcher);
        let researcher_nearly_affordable = researcher_needed
            && researcher_cost.iter().all(|&(r, needed)| {
                colony.stockpile.get(r) >= needed.saturating_sub(2)
            });
        let generic_preserves_researcher = |kind: BotKind| {
            if !researcher_nearly_affordable {
                return true;
            }
            recruit_cost(kind).iter().all(|&(r, amount)| {
                let after = colony.stockpile.get(r).saturating_sub(amount);
                researcher_cost
                    .iter()
                    .find(|(resource, _)| *resource == r)
                    .is_none_or(|(_, needed)| after >= *needed)
            })
        };

        // ---- 2. Early harvesters (up to 12) once Sawmill + Workshop +
        //      StoneStorage are online (don't starve Stonecutter if Stone is
        //      ready). ----
        if auto_recruit
            && count(colony, Building::Sawmill) >= 1
            && count(colony, Building::Workshop) >= 1
            && count(colony, Building::StoneStorage) >= 1
            && known_bot_count < 12
            && recruit_gate
        {
            let early_work_cap = (BOT_CAP
                + known_city_count.saturating_sub(1) * BOT_CAP_PER_CITY)
                .min(MAX_BOT_CAP)
                .min(72);
            for kind in [BotKind::Miner, BotKind::Hauler] {
                if generic_preserves_researcher(kind)
                    && recruit_afford(colony, kind, known_bot_count, early_work_cap)
                {
                    return OptimalDecision {
                        action: GameAction::RecruitBot(kind),
                        reason: format!(
                            "Recruiting {}: scaling workforce ({known_bot_count}/{work_cap})",
                            kind.name()
                        ),
                    };
                }
            }
        }

        // ---- 2a. M17 CIVIL ENGINEERING FIRST: whenever NO reachable
        //      workable harvestable node remains (e.g. Stone/Iron perched
        //      on a hill that flat-only movement cannot climb), queue
        //      earthworks — PlaceRoad lays Cut/Fill (0 StoneBricks) or
        //      Road/Ramp/Tunnel blueprints toward the targets. ----
        let tier = colony.tools.effective();
        let smelter_bootstrap = count(colony, Building::Stonecutter) >= 1
            && colony.count_or_planned(Building::Smelter) == 0;
        let stone_harvestable =
            has_harvestable_node(colony, &knowledge, tier, crate::voxel::block::Block::Stone);
        let bank_smelter_stone = smelter_bootstrap && stone_harvestable;
        let reachable_need = colony.known_nodes().any(|n| {
            crate::sim::tools::ToolInventory::can_mine(tier, n.kind)
                && knowledge.is_work_reachable(n.tile)
                && n.kind.yields().is_some_and(|r| {
                    knowledge.has_storage_for(colony, n.tile, r)
                })
        });
        // Multi-city fairness: if the Capital's own component has harvesters
        // sitting idle with ZERO reachable nodes AND ZERO workable blueprints
        // on the Capital's continent, trigger PlaceRoad even if a distant
        // 1-bot satellite still has reachable ore!
        let core = colony.core_tile;
        let core_starved = knowledge
            .known_bots(&colony.bots)
            .any(|b| {
                b.kind.harvests()
                    && !b.is_depleted()
                    && knowledge.same_component(b.tile, core)
            })
            && !colony
                .blueprints
                .iter()
                .filter(|bp| knowledge.is_known(bp.tile))
                .any(|bp| {
                    blueprint_workable_with_knowledge(colony, &knowledge, bp)
                        && knowledge.can_work_from(core, bp.tile)
                })
            && !colony.known_nodes().any(|n| {
                harvest_node_ready(colony, &knowledge, core, tier, n)
            });
        // M18 DEADLOCK DETECTOR: when every queued blueprint is a dead ghost
        // (unreachable / unaffordable), `PlaceRoad` must be allowed to fire
        // again so `place_road` can prune them and re-plan a valid corridor.
        let any_workable_bp = colony
            .blueprints
            .iter()
            .filter(|bp| knowledge.is_known(bp.tile))
            .any(|bp| blueprint_workable_with_knowledge(colony, &knowledge, bp));
        let known_blueprint_count = colony
            .blueprints
            .iter()
            .filter(|bp| knowledge.is_known(bp.tile))
            .count();
        let bp_room = known_blueprint_count < 18 || !any_workable_bp;
        let space_brick_cost = space_cost_amount(&space_cost, Resource::StoneBrick);
        let bricks_needed = (if colony.can_queue_launchpad() { 16 } else { 8 })
            .max(space_brick_cost);
        let ingots_needed = (if colony.has_orbital_rocketry() { 12 } else { 4 })
            .max(space_cost_amount(&space_cost, Resource::IronIngot));
        let cells_needed = (if colony.has_orbital_rocketry() { 8 } else { 2 })
            .max(space_cost_amount(&space_cost, Resource::AetherCell));
        let planks_needed = 8.max(space_cost_amount(&space_cost, Resource::Planks));
        let stone_bricks = colony.stockpile.get(Resource::StoneBrick);
        let launchpad_reserve = colony.can_queue_launchpad() && stone_bricks < 20;
        let surplus_dirt = colony.stockpile.get(Resource::Dirt) >= 2 && known_bot_count >= 6;
        let prerequisite_bricks_needed = count(colony, Building::Stonecutter) >= 1
            && (colony.count_or_planned(Building::OreStorage) == 0
                || colony.count_or_planned(Building::Smelter) == 0
                || colony.count_or_planned(Building::ResearchLab) == 0);
        let brick_saving_mode = (space_program_active
            && space_brick_cost > 0
            && stone_bricks < space_brick_cost)
            || (!research_complete
                && colony.count_or_planned(Building::ResearchLab) < 2)
            || prerequisite_bricks_needed;
        // While bricks are reserved, only Stone gets the harvestable-node and
        // Stone-specific off-road-stall guards. Wood, ore, and crystal starvation
        // must not be suppressed by mining activity for another resource.
        let pavement = pavement_tiles_with_knowledge(colony, &knowledge);
        let resource_needs_road = |block: crate::voxel::block::Block| {
            let paved_near =
                has_paved_near_node(colony, &knowledge, block, 6, &pavement);
            if brick_saving_mode && block == crate::voxel::block::Block::Stone {
                let stone_offroad_stall =
                    colony.tick_count.saturating_sub(colony.last_stone_mine_tick) >= 48;
                !has_harvestable_node(colony, &knowledge, tier, block)
                    || (!paved_near && stone_offroad_stall)
            } else {
                !paved_near
            }
        };
        let smelter_needs_wood = count(colony, Building::Smelter) >= 1
            && colony.stockpile.get(Resource::IronOre) > 0
            && colony.stockpile.get(Resource::IronIngot) < ingots_needed;
        let wood_starved = colony.stockpile.get(Resource::Wood) == 0
            && (colony.stockpile.get(Resource::Planks) < planks_needed
                || smelter_needs_wood)
            && resource_needs_road(crate::voxel::block::Block::Wood);
        let stone_starved = count(colony, Building::StoneStorage) >= 1
            && colony.stockpile.get(Resource::Stone) == 0
            && colony.stockpile.get(Resource::StoneBrick) < bricks_needed
            && resource_needs_road(crate::voxel::block::Block::Stone);
        let iron_starved = count(colony, Building::OreStorage) >= 1
            && colony.stockpile.get(Resource::IronOre) == 0
            && colony.stockpile.get(Resource::IronIngot) < ingots_needed
            && resource_needs_road(crate::voxel::block::Block::IronOre);
        let crystal_starved = count(colony, Building::CrystalStorage) >= 1
            && colony.stockpile.get(Resource::AetherCrystal) == 0
            && colony.stockpile.get(Resource::AetherCell) < cells_needed
            && resource_needs_road(crate::voxel::block::Block::AetherCore);
        // In the pre-Smelter bootstrap window, reachable Stone is more
        // valuable than a convenience corridor to Wood or IronOre. Remove
        // those two flags (and their mining-stall road rescue) so the colony
        // can bank Stone for Smelter instead of spending its reserve on roads.
        let bootstrap_wood_or_iron_starved =
            bank_smelter_stone && (wood_starved || iron_starved);
        let wood_starved = wood_starved && !bootstrap_wood_or_iron_starved;
        let iron_starved = iron_starved && !bootstrap_wood_or_iron_starved;
        // While saving for a Launchpad, even a partial brick stock must go
        // toward reaching the quarry: 1-2 bricks can be the only way to get
        // from 1..=15 bricks to the 16-brick Launchpad requirement.
        let launchpad_stone_rescue = stone_starved
            && colony.can_queue_launchpad()
            && stone_bricks < bricks_needed;
        let mining_stalled =
            colony.tick_count.saturating_sub(colony.last_mine_tick) >= 120;
        let resource_rescue = core_starved
            || launchpad_stone_rescue
            || wood_starved
            || stone_starved
            || iron_starved
            || crystal_starved;
        let starvation_rescue = !reachable_need
            || resource_rescue
            || (mining_stalled && !bootstrap_wood_or_iron_starved);
        if auto_build && count(colony, Building::Stonecutter) >= 1 {
            for kind in [
                Building::ChargingStation,
                Building::ResearchLab,
                Building::OreStorage,
                Building::Smelter,
            ] {
                if kind == Building::ResearchLab && pause_research_for_space {
                    continue;
                }
                if colony.count_or_planned(kind) == 0 {
                    if afford(colony, kind) {
                        return OptimalDecision {
                            action: GameAction::PlaceBuilding(kind),
                            reason: format!("Industry: building {} for core supply chain", kind.name()),
                        };
                    }
                    // Reserve Bricks for Charger #1 and Lab #1 so Smelter (8B+4P)
                    // never steals Lab #1's Bricks while waiting 1-2 Planks.
                    if matches!(kind, Building::ChargingStation | Building::ResearchLab)
                        && colony.stockpile.get(Resource::StoneBrick) >= 6
                    {
                        break;
                    }
                }
            }
        }
        if auto_roads
            && bp_room
            && starvation_rescue
            && (!space_program_active
                || !mining_stalled
                || !space_cost.is_empty()
                || resource_rescue
                || !reachable_need)
        {
            let reason = if !reachable_need {
                "Rescue road: no reachable harvestable nodes".to_string()
            } else if wood_starved {
                if smelter_needs_wood {
                    "Rescue road -> Wood: Smelter needs Wood fuel".to_string()
                } else {
                    format!(
                        "Rescue road -> Wood: Planks {}/{}",
                        colony.stockpile.get(Resource::Planks),
                        planks_needed
                    )
                }
            } else if stone_starved {
                format!(
                    "Rescue road -> Stone: saving Bricks {stone_bricks}/{bricks_needed}"
                )
            } else if iron_starved {
                format!(
                    "Rescue road -> IronOre: ingots {}/{}",
                    colony.stockpile.get(Resource::IronIngot),
                    ingots_needed
                )
            } else if crystal_starved {
                format!(
                    "Rescue road -> AetherCore: cells {}/{}",
                    colony.stockpile.get(Resource::AetherCell),
                    cells_needed
                )
            } else if core_starved {
                "Rescue road: core harvesters need reachable work".to_string()
            } else if mining_stalled {
                "Rescue road: mining stalled for 120 ticks".to_string()
            } else {
                "Rescue road: restoring reachable harvest work".to_string()
            };
            return OptimalDecision {
                action: GameAction::PlaceRoad,
                reason,
            };
        }

        // ---- 2a0. Build the 1st ChargingStation immediately after the
        //      initial Stonecutter, before road highways drain StoneBricks.
        //      Do not wait for six bots: a small off-road workforce can
        //      otherwise stall on ColonyCore's trickle charge alone. ----
        let any_low = knowledge
            .known_bots(&colony.bots)
            .any(|b| b.is_depleted());
        if auto_build
            && count(colony, Building::Stonecutter) >= 1
            && colony.count_or_planned(Building::ChargingStation) == 0
            && afford(colony, Building::ChargingStation)
        {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::ChargingStation),
                reason: "Power: building ChargingStation for workforce".to_string(),
            };
        }
        // Long highway networks need more charging coverage than the city
        // count alone provides; keep the workforce charged while roads grow,
        // without cannibalizing active Launchpad/Starship Brick reserves for
        // Chargers #3..#6.
        let planned_chargers = colony.count_or_planned(Building::ChargingStation);
        if auto_build
            && any_low
            && planned_chargers < 6
            && (planned_chargers < 2
                || needed_bricks == 0
                || stone_bricks >= needed_bricks + 4)
            && afford(colony, Building::ChargingStation)
        {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::ChargingStation),
                reason: "Power: restoring low-energy workforce coverage".to_string(),
            };
        }

        // ---- 2b. Early road highways IMMEDIATELY once Stonecutter is online:
        //      off-road terrain penalties are brutal (0.04x-0.18x speed +
        //      1.8x-3.6x battery drain vs 3.00x speed & 0.45x drain on Road),
        //      so pave starter highways toward forests/quarries/ores right away!
        //      Reserve 4 Bricks for the 1st ChargingStation until it is built. ----
        let roads = count(colony, Building::Road);
        let proactive_road_capacity = roads < 120;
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
            && proactive_roads_allowed
            && count(colony, Building::Stonecutter) >= 1
            && bp_room
            && proactive_road_capacity
            && (roads < 28 || (any_low && cities >= 2))
            && (stone_bricks >= min_bricks_early || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return OptimalDecision {
                action: GameAction::PlaceRoad,
                reason: "Proactive road: expanding network".to_string(),
            };
        }

        // ---- 2c. M15 MULTI-CITY EXPANSION: once heavy industry + the
        //      research network are online, found satellite cities
        //      progressively (each raises the bot cap +12, anchors local
        //      districts and gets highway-prioritized by PlaceRoad). ----
        if auto_build && can_found_city && afford(colony, Building::CityHub) {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::CityHub),
                reason: format!("Expanding empire: founding CityHub #{}", cities + 1),
            };
        }

        // ---- 2d. Mid-game Deep Mining (1 MineShaft + 1 DeepMiner + dig zone)
        //      once a thriving multi-city research economy has surplus Bricks
        //      and Ingots: harvests Quartz (+15% science, 50% Brick discount),
        //      Titanium (50% Ingot discount), and Uranium (35% stage precharge)
        //      while staying weather-proof underground. ----
        let shafts_built = count(colony, Building::MineShaft);
        let shafts_planned = colony.count_or_planned(Building::MineShaft);
        let deep_miners = knowledge
            .known_bots(&colony.bots)
            .filter(|b| b.kind == BotKind::DeepMiner)
            .count();
        // If a MineShaft + DeepMiner already exist, queueing subterranean dig
        // orders is completely free (0 resources) and feeds Quartz/Titanium/
        // Uranium Starship discounts even during prebanking or Starship stages.
        if auto_build
            && shafts_built >= 1
            && deep_miners >= 1
            && colony.tools.effective() >= crate::sim::tools::TIER1
            && colony.dig_orders.len() < 4
            && colony.core_tunnels.iter().all(|ct| ct.complete)
        {
            return OptimalDecision {
                action: GameAction::QueueDeepDig,
                reason: "Deep mining: queueing subterranean excavation".to_string(),
            };
        }
        let midgame_deep_ready = space_cost.is_empty()
            && !space_supply_pending
            && !prebanking_launchpad
            && !saving_city_hub
            && !colony.has_deep_core_boring()
            && core_industry_ready
            && cities >= 2
            && lab_count >= 3
            && known_bot_count >= 20
            && colony.tools.effective() >= crate::sim::tools::TIER2;
        if midgame_deep_ready {
            if auto_build
                && shafts_planned == 0
                && stone_bricks >= 10
                && colony.stockpile.get(Resource::IronIngot) >= 4
                && colony.stockpile.get(Resource::Planks) >= 8
                && afford(colony, Building::MineShaft)
            {
                return OptimalDecision {
                    action: GameAction::PlaceBuilding(Building::MineShaft),
                    reason: "Deep mining: sinking MineShaft #1 for deep boosters".to_string(),
                };
            }
            if auto_recruit
                && shafts_built >= 1
                && deep_miners == 0
                && recruit_afford(colony, BotKind::DeepMiner, known_bot_count, work_cap)
            {
                return OptimalDecision {
                    action: GameAction::RecruitBot(BotKind::DeepMiner),
                    reason: "Deep mining: recruiting DeepMiner #1".to_string(),
                };
            }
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
        for &(kind, cap) in &district_targets(
            cities,
            research_complete,
            known_bot_count,
        ) {
            // Keep the district targets stable for the city ladder while
            // preventing optional duplicates from consuming launch materials.
            let cap = match kind {
                Building::WoodStorage => cap.min(2),
                Building::StoneStorage => cap.min(cities.min(3)),
                Building::OreStorage => cap.min(cities.min(2)),
                Building::CrystalStorage => cap.min(1),
                Building::Sawmill
                | Building::Stonecutter
                | Building::AetherRefinery => cap.min(1),
                Building::Smelter => cap.min(2),
                Building::ChargingStation => {
                    cap.max(cities.max(1 + roads / 60).min(6))
                }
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
                return OptimalDecision {
                    action: GameAction::PlaceBuilding(kind),
                    reason: format!(
                        "Building {}: district target {}/{}",
                        kind.name(),
                        colony.count_or_planned(kind),
                        cap
                    ),
                };
            }
        }

        // ---- 5. Phase 5 deep mining, after core industry and only when the
        //      space program is not reserving materials. ----
        let deep_mining_ready = space_cost.is_empty()
            && !space_supply_pending
            && core_industry_ready
            && count(colony, Building::Smelter) >= 1
            && (colony.has_deep_core_boring() || count(colony, Building::AetherRefinery) >= 1);

        // A. Link distant shafts through the planet core first.
        if auto_build
            && deep_mining_ready
            && colony.has_deep_core_boring()
            && colony.tools.effective() >= crate::sim::tools::TIER4
            && crate::sim::actions::best_core_tunnel_pair(colony).is_some()
        {
            return OptimalDecision {
                action: GameAction::QueueCoreTunnel,
                reason: "Core Express: boring inter-city tunnel through planet core".to_string(),
            };
        }

        // B. Spread MineShafts across the capital and a distant satellite.
        if auto_build
            && deep_mining_ready
            && shafts_planned < cities.clamp(1, 2)
            && colony.stockpile.get(Resource::IronIngot) >= 4
            && colony.stockpile.get(Resource::StoneBrick) >= 8
            && afford(colony, Building::MineShaft)
        {
            return OptimalDecision {
                action: GameAction::PlaceBuilding(Building::MineShaft),
                reason: format!(
                    "Deep mining: building MineShaft #{}/{}",
                    shafts_planned + 1,
                    cities.clamp(1, 2)
                ),
            };
        }

        // C. Staff each built shaft with one DeepMiner.
        if auto_recruit
            && deep_mining_ready
            && shafts_built >= 1
            && deep_miners < shafts_built.min(2)
            && recruit_afford(colony, BotKind::DeepMiner, known_bot_count, work_cap)
        {
            return OptimalDecision {
                action: GameAction::RecruitBot(BotKind::DeepMiner),
                reason: "Deep mining: recruiting DeepMiner for subterranean strata".to_string(),
            };
        }

        // D. Queue underground excavation once a miner is ready.
        if auto_build
            && deep_mining_ready
            && shafts_built >= 1
            && deep_miners >= 1
            && colony.tools.effective() >= crate::sim::tools::TIER1
            && colony.dig_orders.len() < 4
            && colony.core_tunnels.iter().all(|ct| ct.complete)
        {
            return OptimalDecision {
                action: GameAction::QueueDeepDig,
                reason: "Deep mining: queueing underground excavation zone".to_string(),
            };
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
            && proactive_roads_allowed
            && bp_room
            && wood_nodes < 4
            && wood_starved
            && count(colony, Building::Road) < 24
            && (surplus_dirt || stone_bricks >= 3)
        {
            return OptimalDecision {
                action: GameAction::PlaceRoad,
                reason: "Proactive road: expanding network".to_string(),
            };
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
            && proactive_roads_allowed
            && count(colony, Building::ResearchLab) >= 1
            && bp_room
            && proactive_road_capacity
            && (surplus_bricks || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return OptimalDecision {
                action: GameAction::PlaceRoad,
                reason: "Proactive road: expanding network".to_string(),
            };
        }

        // ---- 5. Workforce scaling up to the dynamic city cap (<= 72).
        //      Researcher staffing was prioritized above; generic recruits
        //      must not consume its nearly-affordable material reserve. ----
        if auto_recruit && known_bot_count < work_cap && recruit_gate {
            for kind in [BotKind::Miner, BotKind::Hauler] {
                if generic_preserves_researcher(kind)
                    && recruit_afford(colony, kind, known_bot_count, work_cap)
                {
                    return OptimalDecision {
                        action: GameAction::RecruitBot(kind),
                        reason: format!(
                            "Recruiting {}: scaling workforce ({known_bot_count}/{work_cap})",
                            kind.name()
                        ),
                    };
                }
            }
        }

        // ---- 6. Keep extending planetary highways whenever bricks allow
        //      (capped like section 5, using the same reserve as section 4 so
        //      a small brick stock can still reach a starved resource). ----
        if auto_roads
            && proactive_roads_allowed
            && bp_room
            && proactive_road_capacity
            && (stone_bricks >= brick_floor || surplus_dirt)
            && (!launchpad_reserve || surplus_dirt)
        {
            return OptimalDecision {
                action: GameAction::PlaceRoad,
                reason: "Proactive road: expanding network".to_string(),
            };
        }

        let reason = if !auto_build && !auto_roads && !auto_recruit {
            "Waiting: autonomy toggles disabled".to_string()
        } else {
            format!("Waiting: {}", Self::current_goal(colony))
        };
        OptimalDecision {
            action: GameAction::Wait,
            reason,
        }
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
        let knowledge = PlanningKnowledge::new(colony);
        let known_bot_count = knowledge.known_bots(&colony.bots).count();
        let cities = colony
            .city_hubs()
            .into_iter()
            .filter(|&tile| knowledge.is_known(tile))
            .count();
        let research_complete = colony.tech.next().is_none();
        if count(colony, Building::Smelter) >= 1
            && count(colony, Building::ResearchLab) >= 1
            && cities < desired_cities(colony)
        {
            return "Founding satellite CityHub!".to_string();
        }
        // Next affordable building in the chain.
        for &(kind, cap) in &district_targets(
            cities,
            research_complete,
            known_bot_count,
        ) {
            if count(colony, kind) < cap && afford(colony, kind) {
                return format!("Building {}!", kind.name());
            }
        }
        // Saving progress toward the next chain building.
        for &(kind, cap) in &district_targets(
            cities,
            research_complete,
            known_bot_count,
        ) {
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
        let work_cap = (BOT_CAP
            + cities.saturating_sub(1) * BOT_CAP_PER_CITY)
            .min(MAX_BOT_CAP);
        if known_bot_count < work_cap {
            return format!(
                "Recruiting bots ({known_bot_count}/{work_cap})"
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
        let knowledge = PlanningKnowledge::new(colony);
        let cities = colony
            .city_hubs()
            .into_iter()
            .filter(|&tile| knowledge.is_known(tile))
            .count();
        if cities >= 2 {
            out.push(format!("{cities} Cities founded"));
        }
        if has_tech(colony, Tech::PlanetaryUnity) {
            out.push("Planetary Unity mastered".into());
        }
        if knowledge.known_bots(&colony.bots).count() >= 16 {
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
    use crate::voxel::block::Block;
    use crate::voxel::TileCoord;

    fn boot() -> Colony {
        Colony::new(11)
    }

    #[test]
    fn optimal_agent_adopts_deep_mining_and_core_express_when_unlocked() {
        let mut c = boot();
        c.discovered.fill(255);
        c.blueprints.clear();
        c.buildings.clear();
        c.dig_orders.clear();
        c.core_tunnels.clear();
        c.stockpile.counts.clear();
        for resource in Resource::ALL {
            c.stockpile.add(resource, 100);
        }
        c.tech.researched.push(Tech::DeepCoreBoring);
        c.tools.unlock_tier(crate::sim::tools::TIER4);
        c.tools.crafted = crate::sim::tools::TIER4;
        let satellite = TileCoord::new(crate::voxel::Face::NegY, 30, 30);
        c.buildings.push(Placed {
            kind: Building::ColonyCore,
            tile: c.core_tile,
        });
        c.buildings.push(Placed {
            kind: Building::CityHub,
            tile: satellite,
        });
        for (kind, amount) in [
            (Building::Sawmill, 2),
            (Building::Workshop, 1),
            (Building::StoneStorage, 2),
            (Building::Stonecutter, 3),
            (Building::ChargingStation, 2),
            (Building::ResearchLab, 9),
            (Building::OreStorage, 2),
            (Building::Smelter, 3),
            (Building::CrystalStorage, 2),
            (Building::AetherRefinery, 2),
            (Building::WoodStorage, 3),
        ] {
            for index in 0..amount {
                c.buildings.push(Placed {
                    kind,
                    tile: crate::voxel::step_tile(c.core_tile, index + 1, 0),
                });
            }
        }
        while c.bots.len() < 20 {
            let bot = c.bots[0].clone();
            c.bots.push(bot);
        }
        for bot in &mut c.bots {
            bot.kind = BotKind::Researcher;
        }

        assert_eq!(
            OptimalAgent::decide_filtered_with_reason(&c, true, false, true).action,
            GameAction::PlaceBuilding(Building::MineShaft)
        );

        let mut one_shaft = c.clone();
        let shaft = crate::voxel::step_tile(one_shaft.core_tile, 20, 0);
        one_shaft.buildings.push(Placed {
            kind: Building::MineShaft,
            tile: shaft,
        });
        one_shaft.blueprints.push(crate::sim::buildings::Blueprint {
            tile: satellite,
            kind: crate::sim::buildings::BlueprintKind::Build {
                kind: Building::MineShaft,
            },
            progress: 0.0,
        });
        assert_eq!(
            OptimalAgent::decide_filtered_with_reason(&one_shaft, true, false, true).action,
            GameAction::RecruitBot(BotKind::DeepMiner)
        );

        let mut ready_to_dig = one_shaft.clone();
        ready_to_dig.bots[0].kind = BotKind::DeepMiner;
        assert_eq!(
            OptimalAgent::decide_filtered_with_reason(&ready_to_dig, true, false, true).action,
            GameAction::QueueDeepDig
        );

        let mut two_shafts = c.clone();
        for tile in [crate::voxel::step_tile(two_shafts.core_tile, 20, 0), satellite] {
            two_shafts.buildings.push(Placed {
                kind: Building::MineShaft,
                tile,
            });
        }
        assert_eq!(
            OptimalAgent::decide_filtered_with_reason(&two_shafts, true, false, true).action,
            GameAction::QueueCoreTunnel
        );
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
    fn decision_reason_explains_active_bootstrap_build() {
        let mut c = boot();
        c.stockpile.counts.clear();
        for (resource, amount) in Building::Sawmill.cost() {
            c.stockpile.add(resource, amount);
        }

        let decision = OptimalAgent::decide_filtered_with_reason(&c, true, false, false);
        assert_eq!(decision.action, GameAction::PlaceBuilding(Building::Sawmill));
        assert_eq!(decision.reason, "Bootstrap: building Sawmill");
        assert!(!decision.reason.is_empty() && decision.reason.is_ascii());
    }

    #[test]
    fn decision_reason_explains_banking_wait() {
        let mut c = boot();
        for tech in Tech::ORDER {
            c.tech.researched.push(tech);
        }
        c.stockpile.counts.clear();

        let decision = OptimalAgent::decide_filtered_with_reason(&c, true, true, true);
        assert_eq!(decision.action, GameAction::Wait);
        assert!(decision.reason.starts_with("Waiting: Saving for Launchpad"), "{}", decision.reason);
        assert!(decision.reason.contains("Bricks"), "{}", decision.reason);
        assert!(!decision.reason.is_empty() && decision.reason.is_ascii());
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
                let reachable_need = c.known_nodes().any(|n| {
                    crate::sim::tools::ToolInventory::can_mine(c.tools.effective(), n.kind)
                        && n.kind.yields().is_some_and(|r| c.has_storage_for(r))
                        && c.is_work_reachable(n.tile)
                });
                if !c.blueprints.is_empty() && !c.has_any_workable_blueprint() && !reachable_need {
                    stalls += 1;
                }
            }
            let reachable_end = c.known_nodes().any(|n| {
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
        let d1 = district_targets(1, false, 4);
        let d3 = district_targets(3, false, 4);
        assert!(d1.iter().all(|&(kind, cap)| kind != Building::ResearchLab || cap <= 1));
        assert!(d3.contains(&(Building::ResearchLab, 9)));
        assert!(d3.contains(&(Building::WoodStorage, 4)));
        assert!(d1.contains(&(Building::WoodStorage, 2)));
        assert!(d1.contains(&(Building::Workshop, 1)));
        assert!(d3.contains(&(Building::Workshop, 1)));
        // M15 P3: Chargers scale with the founded city count. A large
        // one-city workforce also gets a second charger before expansion.
        assert!(d1.contains(&(Building::ChargingStation, 1)));
        assert!(d3.contains(&(Building::ChargingStation, 3)));
        let d1_large = district_targets(1, false, 12);
        assert!(d1_large.contains(&(Building::ChargingStation, 2)));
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
    fn quest_progress_does_not_regress_when_a_structure_is_removed() {
        let mut c = boot();
        c.buildings.push(Placed {
            kind: Building::Sawmill,
            tile: crate::voxel::step_tile(c.core_tile, 4, 0),
        });
        c.tick();
        assert_eq!(current_quest(&c).step, 2);
        c.buildings.retain(|b| b.kind != Building::Sawmill);
        assert_eq!(
            current_quest(&c).step,
            2,
            "an earned quest must stay earned after demolition"
        );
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

    #[test]
    fn orbital_rocketry_does_not_mandate_aether_districts() {
        let mut c = boot();
        for tech in Tech::ORDER {
            c.tech.researched.push(tech);
        }
        c.starship_stage = 1;
        let near = |du: i32, dv: i32| crate::voxel::step_tile(c.core_tile, du, dv);
        for (kind, du, dv) in [
            (Building::Launchpad, 3, 0),
            (Building::Stonecutter, 2, 0),
            (Building::ChargingStation, -2, 0),
            (Building::ResearchLab, 0, 2),
            (Building::OreStorage, 3, 0),
            (Building::Smelter, -3, 0),
        ] {
            c.buildings.push(Placed {
                kind,
                tile: near(du, dv),
            });
        }
        // The remaining stage needs Planks, while the Aether district happens
        // to be affordable. It must not become a mandatory space-program step.
        c.stockpile.add(Resource::StoneBrick, 6);
        c.stockpile.add(Resource::IronIngot, 6);
        let action = OptimalAgent::decide_filtered(&c, true, false, false);
        assert!(
            !matches!(
                action,
                GameAction::PlaceBuilding(Building::CrystalStorage)
                    | GameAction::PlaceBuilding(Building::AetherRefinery)
            ),
            "Aether industry is no longer required for Starship assembly: {action:?}"
        );
    }

    #[test]
    fn space_program_mining_stall_rescues_only_with_pending_purchase() {
        let mut c = boot();
        for tech in Tech::ORDER {
            c.tech.researched.push(tech);
        }
        c.starship_stage = 1;
        c.tick_count = 1_000;
        c.last_mine_tick = 0;
        let near = |du: i32, dv: i32| crate::voxel::step_tile(c.core_tile, du, dv);
        for (kind, du, dv) in [
            (Building::Launchpad, 3, 0),
            (Building::Stonecutter, 2, 0),
            (Building::ChargingStation, -2, 0),
            (Building::ResearchLab, 0, 2),
            (Building::OreStorage, 3, 0),
            (Building::Smelter, -3, 0),
        ] {
            c.buildings.push(Placed {
                kind,
                tile: near(du, dv),
            });
        }
        c.stockpile.counts.clear();
        for (resource, amount) in [
            (Resource::Wood, 20),
            (Resource::Planks, 8),
            (Resource::Stone, 20),
            (Resource::StoneBrick, 20),
            (Resource::IronOre, 20),
        ] {
            c.stockpile.add(resource, amount);
        }
        let action = OptimalAgent::decide_filtered(&c, false, true, false);
        assert_eq!(
            action,
            GameAction::PlaceRoad,
            "a pending purchase must allow mining-stall road rescue: {action:?}"
        );

        // Once the final stage is paid, there is no pending purchase cost;
        // optional roads stay suppressed during the same mining stall.
        c.starship_stage = 4;
        let action = OptimalAgent::decide_filtered(&c, false, true, false);
        assert!(
            !matches!(action, GameAction::PlaceRoad),
            "a colony with no pending purchase should not build optional roads: {action:?}"
        );
    }

    #[test]
    fn full_autonomy_waits_for_stonecutter_before_optional_roads() {
        let mut c = boot();
        c.buildings.clear();
        for (idx, kind) in Building::ALL
            .into_iter()
            .filter(|kind| {
                !matches!(
                    kind,
                    Building::Stonecutter
                        | Building::Road
                        | Building::Ramp
                        | Building::Launchpad
                )
            })
            .enumerate()
        {
            c.buildings.push(Placed {
                kind,
                tile: crate::voxel::step_tile(c.core_tile, idx as i32, 0),
            });
        }
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::Wood, 1);
        c.stockpile.add(Resource::Stone, 1);
        c.stockpile.add(Resource::IronOre, 1);
        c.stockpile.add(Resource::AetherCrystal, 1);
        c.stockpile.add(Resource::StoneBrick, 20);

        let action = OptimalAgent::decide_filtered(&c, true, true, false);
        assert!(
            !matches!(action, GameAction::PlaceRoad),
            "full autonomy should prioritize the missing Stonecutter over bootstrap roads: {action:?}"
        );
    }

    #[test]
    fn proactive_roads_wait_for_core_industry() {
        let mut c = boot();
        c.buildings.push(Placed {
            kind: Building::Stonecutter,
            tile: c.core_tile,
        });
        c.stockpile.add(Resource::StoneBrick, 20);
        c.stockpile.add(Resource::Planks, 20);

        let action = OptimalAgent::decide_filtered(&c, false, true, false);
        assert!(
            !matches!(action, GameAction::PlaceRoad),
            "optional roads must not preempt the missing core industry: {action:?}"
        );
    }

    /// M21 science throughput: the sim staffs researchers up to TWO per lab
    /// (`science_breakdown` counts `min(researchers, labs*2)`), but the agent
    /// capped recruiting at `min(lab_count, 3)` — starving the pipeline that
    /// feeds all 4,000 science toward Orbital Rocketry. With 4 labs and 3
    /// researchers already on staff, the 4th must be recruitable.
    #[test]
    fn researcher_staffing_scales_with_lab_capacity() {
        let mut c = boot();
        let near = |du: i32, dv: i32| crate::voxel::step_tile(c.core_tile, du, dv);
        // Core industry + 4 labs (all discovered near the capital).
        for (kind, du, dv) in [
            (Building::Stonecutter, 2, 0),
            (Building::ChargingStation, -2, 0),
            (Building::ResearchLab, 0, 2),
            (Building::ResearchLab, 0, -2),
            (Building::ResearchLab, 2, 2),
            (Building::ResearchLab, -2, -2),
            (Building::OreStorage, 3, 0),
            (Building::Smelter, -3, 0),
        ] {
            c.buildings.push(Placed {
                kind,
                tile: near(du, dv),
            });
        }
        // Workforce: 4 harvesters + 3 researchers (>= 6 bots, < work cap).
        c.stockpile.add(Resource::Planks, 100);
        c.stockpile.add(Resource::StoneBrick, 100);
        for _ in 0..4 {
            crate::sim::actions::apply_action(&mut c, &GameAction::RecruitBot(BotKind::Miner));
        }
        for _ in 0..3 {
            crate::sim::actions::apply_action(&mut c, &GameAction::RecruitBot(BotKind::Researcher));
        }
        // Researcher price = 4 Planks + 4 Brick; keep >= 12 Planks so the
        // recruit gate stays open with a single known city.
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::Planks, 20);
        c.stockpile.add(Resource::StoneBrick, 20);
        // auto_build/auto_roads off: only the workforce ladder can answer.
        let a = OptimalAgent::decide_filtered(&c, false, false, true);
        assert_eq!(
            a,
            GameAction::RecruitBot(BotKind::Researcher),
            "4 labs staff 8 researchers in the sim; the agent must hire the 4th"
        );
    }

    #[test]
    fn hidden_buildings_and_blueprints_do_not_count_as_known_duplicates() {
        let mut c = boot();
        c.discovered.fill(0);
        let tile = crate::voxel::step_tile(c.core_tile, 3, 0);
        c.reveal_disc(c.core_tile, 1, 255);
        c.buildings.clear();
        c.blueprints.clear();
        assert_eq!(c.count_or_planned(Building::ChargingStation), 0);
        c.buildings.push(Placed {
            kind: Building::ChargingStation,
            tile,
        });
        assert_eq!(
            c.count_or_planned(Building::ChargingStation),
            0,
            "hidden built charger must not become planner knowledge"
        );
        c.buildings.clear();
        c.blueprints.push(crate::sim::buildings::Blueprint {
            tile,
            kind: crate::sim::buildings::BlueprintKind::Build {
                kind: Building::ChargingStation,
            },
            progress: 0.0,
        });
        assert_eq!(
            c.count_or_planned(Building::ChargingStation),
            0,
            "hidden charger blueprint must not become planner knowledge"
        );
    }

    #[test]
    fn optimal_reachability_does_not_use_hidden_nodes() {
        let mut c = boot();
        let core = c.core_tile;
        let goal = crate::voxel::step_tile(core, 4, 0);
        c.discovered.fill(0);
        c.reveal_disc(core, 1, 255);
        c.reveal_disc(goal, 0, 255);
        let h = c.world.height(core);
        for d in 0..=4 {
            c.world.set_height(crate::voxel::step_tile(core, d, 0), h);
        }
        c.world.nodes.clear();
        c.world.add_node(crate::voxel::SurfaceNode {
            tile: goal,
            kind: crate::voxel::block::Block::Stone,
        });
        c.buildings.push(Placed {
            kind: Building::StoneStorage,
            tile: core,
        });
        c.buildings.push(Placed {
            kind: Building::Stonecutter,
            tile: core,
        });
        c.tools.crafted = 2;
        c.bots.clear();
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::Wood, 1);
        c.stockpile.add(Resource::Stone, 1);
        c.sync_reachable();
        assert!(c.has_storage_for(Resource::Stone));
        assert!(
            c.is_work_reachable(goal),
            "fixture must make the physical fog leak observable"
        );

        assert_eq!(
            OptimalAgent::decide_filtered(&c, true, true, false),
            GameAction::PlaceRoad,
            "a known node behind fog must not be treated as reachable"
        );
    }

    #[test]
    fn disconnected_storage_does_not_make_node_harvestable() {
        let mut c = boot();
        let core = c.core_tile;
        let island = crate::voxel::step_tile(core, 20, 20);
        c.world.heights.fill(1);
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.clear();
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        for du in -2..=2 {
            for dv in -2..=2 {
                c.world
                    .set_height(crate::voxel::step_tile(core, du, dv), 7);
                c.world
                    .set_height(crate::voxel::step_tile(island, du, dv), 7);
            }
        }
        c.buildings.push(Placed {
            kind: Building::ColonyCore,
            tile: core,
        });
        c.buildings.push(Placed {
            kind: Building::WoodStorage,
            tile: island,
        });
        let node_tile = crate::voxel::step_tile(core, 1, 0);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: node_tile,
            kind: Block::Wood,
        });
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.bots[0].energy = c.bots[0].max_energy;
        c.stockpile.counts.clear();
        c.sculpt_epoch += 1;
        c.sync_reachable();

        let knowledge = PlanningKnowledge::new(&c);
        assert!(c.has_storage_for(Resource::Wood));
        assert!(!knowledge.same_component(core, island));
        assert!(knowledge.can_work_from(core, node_tile));
        let node = c.world.node_at(node_tile).unwrap();
        assert!(!harvest_node_ready(
            &c,
            &knowledge,
            core,
            c.tools.effective(),
            node
        ));
        let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
        assert!(!has_paved_near_node(
            &c, &knowledge, Block::Wood, 3, &pavement
        ));
        assert_eq!(
            OptimalAgent::decide_filtered(&c, false, true, false),
            GameAction::PlaceRoad,
            "disconnected storage must trigger recovery, not harvest eligibility"
        );
    }

    #[test]
    fn space_program_starvation_targets_starved_raw_resource() {
        for (stage, node_kind, storage, raw) in [
            (0, Block::Stone, Building::StoneStorage, Resource::Stone),
            (1, Block::Wood, Building::WoodStorage, Resource::Wood),
        ] {
            let mut c = boot();
            let core = c.core_tile;
            let deck = c.world.height(core);
            let node_tile = crate::voxel::step_tile(core, 6, 0);
            c.world.nodes.clear();
            c.world.overlay.clear();
            c.buildings.retain(|b| b.kind == Building::ColonyCore);
            c.buildings.push(Placed {
                kind: storage,
                tile: core,
            });
            c.blueprints.clear();
            c.road_decks.clear();
            c.tunnels.clear();
            c.filled_tiles.clear();
            c.discovered.fill(255);
            for du in -10..=10 {
                for dv in -10..=10 {
                    let tile = crate::voxel::step_tile(core, du, dv);
                    c.world.set_height(tile, deck);
                    c.world.overlay.remove(&tile);
                }
            }
            // Make the resource genuinely cut off: the node and its four
            // cardinal work positions form a raised island. A flat off-road
            // node would be harvestable already and must not trigger this
            // rescue while bricks are being saved.
            for (du, dv) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                c.world.set_height(
                    crate::voxel::step_tile(node_tile, du, dv),
                    deck + 2,
                );
            }
            c.world.nodes.push(crate::voxel::SurfaceNode {
                tile: node_tile,
                kind: node_kind,
            });
            c.tools.crafted = 3;
            c.bots.truncate(1);
            c.bots[0].tile = core;
            c.bots[0].energy = c.bots[0].max_energy;
            c.stockpile.counts.clear();
            c.stockpile.add(
                Resource::Wood,
                if raw == Resource::Wood { 0 } else { 1 },
            );
            c.stockpile.add(
                Resource::Stone,
                if raw == Resource::Stone { 0 } else { 1 },
            );
            c.stockpile.add(
                Resource::Planks,
                if raw == Resource::Wood { 0 } else { 8 },
            );
            c.stockpile.add(Resource::StoneBrick, 0);
            c.stockpile.add(Resource::IronIngot, 99);
            // Flat roads may use Dirt on dry ground, allowing this fixture to
            // exercise target selection without a terrain barrier.
            c.stockpile.add(Resource::Dirt, 3);
            c.tech.researched.push(Tech::OrbitalRocketry);
            c.starship_stage = stage;
            if stage == 1 {
                c.buildings.push(Placed {
                    kind: Building::Launchpad,
                    tile: core,
                });
            }
            c.sculpt_epoch += 1;
            c.sync_reachable();

            let knowledge = PlanningKnowledge::new(&c);
            assert!(
                !knowledge.can_work_from(core, node_tile),
                "stage {stage}: rescue fixture must be genuinely cut off"
            );
            assert!(knowledge.has_storage_for(&c, core, raw));
            let node = c.world.node_at(node_tile).unwrap();
            assert!(!harvest_node_ready(
                &c,
                &knowledge,
                core,
                c.tools.effective(),
                node
            ));
            let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
            assert!(!has_paved_near_node(
                &c, &knowledge, node_kind, 3, &pavement
            ));
            let action = OptimalAgent::decide_filtered(&c, false, true, false);
            assert_eq!(action, GameAction::PlaceRoad, "stage {stage}: {action:?}");
            let result = crate::sim::actions::apply_action(&mut c, &action);
            assert!(result.executed, "stage {stage}: {}", result.label);
            assert_eq!(
                result.tile,
                Some(node_tile),
                "stage {stage} rescue did not target the starved raw node"
            );
        }
    }

    #[test]
    fn brick_saving_offroad_rescue_waits_for_stall_and_restores_flat_roads() {
        let mut c = boot();
        let core = c.core_tile;
        let deck = c.world.height(core);
        let node_tile = crate::voxel::step_tile(core, 6, 0);
        // Keep the whole fixture flat and dry. The Stone node is therefore
        // already harvestable off-road, with no disconnect that could justify
        // engineering while Stage 3 is saving for twelve StoneBricks.
        c.world.heights.fill(deck);
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        c.buildings.push(Placed {
            kind: Building::StoneStorage,
            tile: core,
        });
        c.buildings.push(Placed {
            kind: Building::Launchpad,
            tile: core,
        });
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: node_tile,
            kind: Block::Stone,
        });
        c.tools.crafted = 3;
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.bots[0].energy = c.bots[0].max_energy;
        c.stockpile.counts.clear();
        for (resource, amount) in [
            (Resource::Wood, 1),
            (Resource::Planks, 8),
            (Resource::StoneBrick, 4),
            (Resource::IronIngot, 99),
            (Resource::Dirt, 3),
        ] {
            c.stockpile.add(resource, amount);
        }
        c.tech.researched.push(Tech::OrbitalRocketry);
        c.starship_stage = 2; // next_rocket_stage() is Stage 3
        c.tick_count = 0;
        c.last_mine_tick = 0;
        c.last_stone_mine_tick = 0;
        c.sculpt_epoch += 1;
        c.sync_reachable();

        let knowledge = PlanningKnowledge::new(&c);
        assert!(has_harvestable_node(
            &c,
            &knowledge,
            c.tools.effective(),
            Block::Stone
        ));
        let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
        assert!(has_paved_near_node(
            &c, &knowledge, Block::Stone, 6, &pavement
        ));
        assert!(!has_paved_near_node(
            &c, &knowledge, Block::Stone, 3, &pavement
        ));
        assert_eq!(
            space_cost_amount(&space_program_cost(&c), Resource::StoneBrick),
            12
        );
        // A direct road request still paves flat ground during the space
        // program; the strategy's starvation gate prevents unnecessary spam.
        let result = crate::sim::actions::apply_action(&mut c, &GameAction::PlaceRoad);
        assert!(result.executed, "flat road was locked out: {}", result.label);
        assert!(
            c.blueprints.iter().any(|bp| matches!(
                bp.kind,
                crate::sim::buildings::BlueprintKind::Road { .. }
            )),
            "expected a flat Road blueprint: {:?}",
            c.blueprints
        );
        assert_eq!(c.stockpile.get(Resource::StoneBrick), 4);

        // Move beyond the six-tile radius while Stone mining is still recent:
        // active Stone delivery must not trigger a brick-burning rescue.
        c.blueprints.clear();
        c.world.nodes[0].tile = crate::voxel::step_tile(core, 8, 0);
        c.tick_count = 48;
        c.last_mine_tick = 47;
        c.last_stone_mine_tick = 47;
        c.sculpt_epoch += 1;
        c.sync_reachable();
        let knowledge = PlanningKnowledge::new(&c);
        let pavement = pavement_tiles_with_knowledge(&c, &knowledge);
        assert!(!has_paved_near_node(
            &c, &knowledge, Block::Stone, 6, &pavement
        ));
        assert_eq!(
            OptimalAgent::decide_filtered(&c, false, true, false),
            GameAction::Wait,
            "recent Stone mining must not trigger an off-road rescue"
        );

        // A recent Wood deposit refreshes only the global timestamp. Once 48
        // ticks have passed without Stone, the same node is a rescue target
        // again even though last_mine_tick is still recent.
        c.last_stone_mine_tick = 0;
        assert_eq!(
            OptimalAgent::decide_filtered(&c, false, true, false),
            GameAction::PlaceRoad,
            "a 48-tick Stone off-road stall must trigger road rescue despite recent Wood mining"
        );
    }

    #[test]
    fn pre_smelter_bootstrap_banks_harvestable_stone_instead_of_roads() {
        let mut c = boot();
        let core = c.core_tile;
        let deck = c.world.height(core);
        c.world.heights.fill(deck);
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        for (idx, kind) in [
            Building::WoodStorage,
            Building::StoneStorage,
            Building::OreStorage,
            Building::Stonecutter,
        ]
        .into_iter()
        .enumerate()
        {
            c.buildings.push(Placed {
                kind,
                tile: crate::voxel::step_tile(core, idx as i32, 0),
            });
        }
        let stone = crate::voxel::step_tile(core, 6, 0);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: stone,
            kind: Block::Stone,
        });
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        c.tools.crafted = 3;
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.bots[0].energy = c.bots[0].max_energy;
        c.stockpile.counts.clear();
        c.stockpile.add(Resource::Stone, 1);
        c.stockpile.add(Resource::StoneBrick, 4);
        c.tick_count = 1_000;
        c.last_mine_tick = 0;
        c.sculpt_epoch += 1;
        c.sync_reachable();

        let knowledge = PlanningKnowledge::new(&c);
        assert!(has_harvestable_node(
            &c,
            &knowledge,
            c.tools.effective(),
            Block::Stone
        ));
        assert_eq!(
            OptimalAgent::decide_filtered(&c, false, true, false),
            GameAction::Wait,
            "Wood/Iron starvation must not pave roads while Stone can fund Smelter"
        );
    }

    #[test]
    fn smelter_wood_starvation_bypasses_global_offroad_stall() {
        let mut c = boot();
        let core = c.core_tile;
        let deck = c.world.height(core);
        c.world.heights.fill(deck);
        c.world.sync_solid_from_heights();
        c.world.overlay.clear();
        c.world.nodes.clear();
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        for kind in [
            Building::WoodStorage,
            Building::StoneStorage,
            Building::OreStorage,
            Building::Smelter,
        ] {
            c.buildings.push(Placed { kind, tile: core });
        }
        c.blueprints.clear();
        c.road_decks.clear();
        c.tunnels.clear();
        c.filled_tiles.clear();
        c.discovered.fill(255);
        let wood = crate::voxel::step_tile(core, 8, 0);
        let stone = crate::voxel::step_tile(core, 1, 0);
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: wood,
            kind: Block::Wood,
        });
        c.world.nodes.push(crate::voxel::SurfaceNode {
            tile: stone,
            kind: Block::Stone,
        });
        c.tools.crafted = 3;
        c.bots.truncate(1);
        c.bots[0].tile = core;
        c.bots[0].energy = c.bots[0].max_energy;
        c.stockpile.counts.clear();
        for (resource, amount) in [
            (Resource::Planks, 8),
            (Resource::IronOre, 10),
            (Resource::Stone, 1),
            (Resource::StoneBrick, 20),
            (Resource::Dirt, 3),
        ] {
            c.stockpile.add(resource, amount);
        }
        // Recent Stone mining must not hide the Smelter's Wood starvation.
        c.tick_count = 100;
        c.last_mine_tick = 99;
        c.sculpt_epoch += 1;
        c.sync_reachable();

        let action = OptimalAgent::decide_filtered(&c, false, true, false);
        assert_eq!(
            action,
            GameAction::PlaceRoad,
            "smelter fuel rescue must ignore another resource's recent mining: {action:?}"
        );
        let result = crate::sim::actions::apply_action(&mut c, &action);
        assert!(result.executed, "{}", result.label);
        assert_eq!(result.tile, Some(wood), "road must reach Wood fuel");
    }

    #[test]
    fn second_research_lab_is_immediate_after_core_industry() {
        let mut c = boot();
        let core = c.core_tile;
        let near = |du: i32, dv: i32| crate::voxel::step_tile(core, du, dv);
        c.buildings.retain(|b| b.kind == Building::ColonyCore);
        c.blueprints.clear();
        c.discovered.fill(255);
        for (kind, du, dv) in [
            (Building::Sawmill, 1, 2),
            (Building::Workshop, -1, 2),
            (Building::StoneStorage, 1, -2),
            (Building::Stonecutter, 2, 0),
            (Building::ChargingStation, -2, 0),
            (Building::ResearchLab, 0, 2),
            (Building::OreStorage, 3, 0),
            (Building::Smelter, -3, 0),
        ] {
            c.buildings.push(Placed {
                kind,
                tile: near(du, dv),
            });
        }
        c.stockpile.counts.clear();
        // Lab #2 costs exactly 6 Planks + 6 Bricks. CityHub is deliberately
        // unaffordable (it needs 8 Bricks), while IronIngot keeps the
        // saving_city_hub reserve active with one city.
        c.stockpile.add(Resource::Planks, 6);
        c.stockpile.add(Resource::StoneBrick, 6);
        c.stockpile.add(Resource::IronIngot, 2);
        c.sync_reachable();

        assert_eq!(c.city_hubs().len(), 1);
        assert_eq!(
            OptimalAgent::decide_filtered(&c, true, false, false),
            GameAction::PlaceBuilding(Building::ResearchLab),
            "lab #2 must not wait for a second city, 12 bricks, or the CityHub reserve"
        );
    }
}