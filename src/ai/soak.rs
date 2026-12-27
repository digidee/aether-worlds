//! Fast CPU-only space-program soak runner.
//!
//! This module deliberately uses only the simulation and AI modules. It is
//! called from `main` before an event loop, window, or GPU is created.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use crate::ai::strategy::{OptimalAgent, current_quest};
use crate::sim::actions::{self, GameAction};
use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::score::CivScore;
use crate::sim::tools;
use crate::sim::Colony;
use crate::voxel::PlanetTheme;

const AI_CADENCE: u64 = 8;
const DEFAULT_MAX_TICKS: u64 = 15_000;
const EXTRA_SEED_STATE: u64 = 0xA37E_5041_4E45_5343;

pub const DEFAULT_TERRAN_SEEDS: [u64; 12] = [
    1,
    7,
    11,
    42,
    99,
    1_337,
    2_026,
    4_096,
    7_777,
    12_221,
    590_278_744_785_759_813,
    7_797_926_479_904_853_473,
];

const OTHER_BIOME_CASES: [(PlanetTheme, u64); 4] = [
    (PlanetTheme::Archipelago, 101),
    (PlanetTheme::FrozenAlpine, 202),
    (PlanetTheme::VolcanicIron, 303),
    (PlanetTheme::AetherDesert, 404),
];

#[derive(Clone, Debug)]
struct SoakConfig {
    seeds: usize,
    max_ticks: u64,
    threads: usize,
    seed: Option<u64>,
    theme: Option<PlanetTheme>,
}

impl Default for SoakConfig {
    fn default() -> Self {
        Self {
            seeds: DEFAULT_TERRAN_SEEDS.len(),
            max_ticks: DEFAULT_MAX_TICKS,
            threads: default_threads(),
            seed: None,
            theme: None,
        }
    }
}

fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(16)
}

fn next_value<'a>(args: &'a [String], index: &mut usize, flag: &str) -> Result<&'a str, String> {
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn parse_theme(value: &str) -> Option<PlanetTheme> {
    match value {
        "terran" => Some(PlanetTheme::Terran),
        "oceanic" => Some(PlanetTheme::Archipelago),
        "frozen" => Some(PlanetTheme::FrozenAlpine),
        "volcanic" => Some(PlanetTheme::VolcanicIron),
        "aether" => Some(PlanetTheme::AetherDesert),
        _ => None,
    }
}

/// Parse arguments after the executable name. `--soak-space` itself is
/// accepted here as well so the main entry point can pass its original args.
fn parse_args(args: &[String]) -> Result<SoakConfig, String> {
    let mut config = SoakConfig::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--soak-space" | "--soak-deep" => {}
            "--seeds" => {
                let value = next_value(args, &mut i, arg)?;
                config.seeds = value
                    .parse()
                    .map_err(|_| format!("invalid --seeds value '{value}'"))?;
            }
            "--max-ticks" => {
                let value = next_value(args, &mut i, arg)?;
                config.max_ticks = value
                    .parse()
                    .map_err(|_| format!("invalid --max-ticks value '{value}'"))?;
            }
            "--threads" => {
                let value = next_value(args, &mut i, arg)?;
                config.threads = value
                    .parse()
                    .map_err(|_| format!("invalid --threads value '{value}'"))?;
            }
            "--seed" => {
                let value = next_value(args, &mut i, arg)?;
                config.seed = Some(
                    value
                        .parse()
                        .map_err(|_| format!("invalid --seed value '{value}'"))?,
                );
            }
            "--theme" => {
                let value = next_value(args, &mut i, arg)?;
                config.theme = Some(
                    parse_theme(value)
                        .ok_or_else(|| format!("invalid --theme value '{value}'"))?,
                );
            }
            _ => return Err(format!("unknown --soak-space argument '{arg}'")),
        }
        i += 1;
    }
    if config.seeds == 0 {
        return Err("--seeds must be at least 1".to_string());
    }
    if config.threads == 0 {
        return Err("--threads must be at least 1".to_string());
    }
    if config.theme.is_some() && config.seed.is_none() {
        return Err("--theme requires --seed in single-seed debug mode".to_string());
    }
    Ok(config)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SoakCase {
    theme: PlanetTheme,
    seed: u64,
}

/// SplitMix64 is used only to extend the fixed Terran seed list. The state is
/// domain-separated so adding seeds never changes the original twelve cases.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn make_cases(config: &SoakConfig) -> Vec<SoakCase> {
    if let Some(seed) = config.seed {
        return vec![SoakCase {
            theme: config.theme.unwrap_or(PlanetTheme::Terran),
            seed,
        }];
    }

    let mut cases = Vec::with_capacity(config.seeds + OTHER_BIOME_CASES.len());
    let mut extra_state = EXTRA_SEED_STATE;
    for &seed in DEFAULT_TERRAN_SEEDS.iter().take(config.seeds) {
        cases.push(SoakCase {
            theme: PlanetTheme::Terran,
            seed,
        });
    }
    for _ in DEFAULT_TERRAN_SEEDS.len()..config.seeds {
        let seed = splitmix64(&mut extra_state);
        cases.push(SoakCase {
            theme: PlanetTheme::Terran,
            seed,
        });
    }
    cases.extend(OTHER_BIOME_CASES.into_iter().map(|(theme, seed)| SoakCase {
        theme,
        seed,
    }));
    cases
}

/// Remove progress annotations from HUD goals. This makes, for example,
/// `Researching Metallurgy (12/60)` and `(59/60)` share one bucket.
fn normalize_goal(goal: &str) -> String {
    let mut normalized = String::with_capacity(goal.len());
    let mut parentheses = 0usize;
    for ch in goal.chars() {
        match ch {
            '(' => parentheses += 1,
            ')' if parentheses > 0 => parentheses -= 1,
            _ if parentheses == 0 => normalized.push(ch),
            _ => {}
        }
    }
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
struct GoalBuckets {
    counts: BTreeMap<String, u64>,
    current: Option<String>,
    last_sample: u64,
}

impl GoalBuckets {
    fn sample(&mut self, goal: String, tick: u64) {
        if let Some(previous) = self.current.take() {
            let elapsed = tick.saturating_sub(self.last_sample);
            *self.counts.entry(previous).or_insert(0) += elapsed;
        }
        self.current = Some(goal);
        self.last_sample = tick;
    }

    fn finish(&mut self, tick: u64) {
        if let Some(previous) = self.current.take() {
            let elapsed = tick.saturating_sub(self.last_sample);
            *self.counts.entry(previous).or_insert(0) += elapsed;
        }
    }

    fn top(&self, limit: usize) -> Vec<(String, u64)> {
        let mut values: Vec<(String, u64)> = self
            .counts
            .iter()
            .map(|(goal, ticks)| (goal.clone(), *ticks))
            .collect();
        values.sort_by(|(goal_a, ticks_a), (goal_b, ticks_b)| {
            ticks_b.cmp(ticks_a).then_with(|| goal_a.cmp(goal_b))
        });
        values.truncate(limit);
        values
    }
}

#[derive(Default)]
struct Milestones {
    sawmill: Option<u64>,
    stonecutter: Option<u64>,
    smelter: Option<u64>,
    lab: Option<u64>,
    city2: Option<u64>,
    orbital: Option<u64>,
    launchpad: Option<u64>,
    stage2: Option<u64>,
    stage3: Option<u64>,
    stage4: Option<u64>,
}

fn count_building(colony: &Colony, kind: Building) -> usize {
    colony.buildings.iter().filter(|b| b.kind == kind).count()
}

fn has_building(colony: &Colony, kind: Building) -> bool {
    count_building(colony, kind) > 0
}

fn set_milestone(
    slot: &mut Option<u64>,
    reached: bool,
    tick: u64,
    name: &str,
    verbose: bool,
    events: &mut Vec<String>,
) {
    if reached && slot.is_none() {
        *slot = Some(tick);
        if verbose {
            events.push(format!("tick {tick}: milestone {name}"));
        }
    }
}

impl Milestones {
    fn update(
        &mut self,
        colony: &Colony,
        tick: u64,
        verbose: bool,
        events: &mut Vec<String>,
    ) {
        set_milestone(
            &mut self.sawmill,
            has_building(colony, Building::Sawmill),
            tick,
            "sawmill",
            verbose,
            events,
        );
        set_milestone(
            &mut self.stonecutter,
            has_building(colony, Building::Stonecutter),
            tick,
            "stonecutter",
            verbose,
            events,
        );
        set_milestone(
            &mut self.smelter,
            has_building(colony, Building::Smelter),
            tick,
            "smelter",
            verbose,
            events,
        );
        set_milestone(
            &mut self.lab,
            has_building(colony, Building::ResearchLab),
            tick,
            "lab",
            verbose,
            events,
        );
        set_milestone(
            &mut self.city2,
            1 + count_building(colony, Building::CityHub) >= 2,
            tick,
            "city2",
            verbose,
            events,
        );
        set_milestone(
            &mut self.orbital,
            colony.has_orbital_rocketry(),
            tick,
            "orbital",
            verbose,
            events,
        );
        // Stage 1 is the physical Launchpad foundation in the colony model.
        set_milestone(
            &mut self.launchpad,
            colony.starship_stage >= 1,
            tick,
            "launchpad",
            verbose,
            events,
        );
        set_milestone(
            &mut self.stage2,
            colony.starship_stage >= 2,
            tick,
            "stage2",
            verbose,
            events,
        );
        set_milestone(
            &mut self.stage3,
            colony.starship_stage >= 3,
            tick,
            "stage3",
            verbose,
            events,
        );
        set_milestone(
            &mut self.stage4,
            colony.starship_stage >= 4,
            tick,
            "stage4",
            verbose,
            events,
        );
    }
}

struct SoakResult {
    case: SoakCase,
    launched: bool,
    launch_error: Option<String>,
    ticks: u64,
    ticks_to_launch: Option<u64>,
    stage: u8,
    cities: usize,
    bots: usize,
    roads: usize,
    score: u64,
    labs: usize,
    orbital: bool,
    launchpads: usize,
    top_bottleneck: String,
    diagnostic: Option<String>,
}

impl SoakResult {
    fn status(&self) -> &'static str {
        if self.launched {
            "LAUNCHED"
        } else if self.launch_error.is_some() {
            "LAUNCH_ERR"
        } else {
            "TIMEOUT"
        }
    }
}

fn count_marooned(colony: &Colony) -> usize {
    colony
        .bots
        .iter()
        .filter(|bot| {
            if colony.same_component(bot.tile, colony.core_tile) {
                return false;
            }
            !colony.buildings.iter().any(|building| {
                matches!(
                    building.kind,
                    Building::WoodStorage
                        | Building::StoneStorage
                        | Building::OreStorage
                        | Building::CrystalStorage
                        | Building::ChargingStation
                        | Building::CityHub
                        | Building::ColonyCore
                ) && colony.same_component(bot.tile, building.tile)
            })
        })
        .count()
}

fn milestone_text(value: Option<u64>) -> String {
    value.map_or_else(|| "-".to_string(), |tick| tick.to_string())
}

#[allow(clippy::too_many_arguments)]
fn format_diagnostics(
    colony: &Colony,
    milestones: &Milestones,
    goals: &GoalBuckets,
    dead_bp_ticks: u64,
    max_mine_dry_spell: u64,
    marooned: usize,
    workable_blueprints: usize,
    events: &[String],
    launch_error: Option<&str>,
) -> String {
    let mut out = String::new();
    if !events.is_empty() {
        out.push_str("Verbose trace:\n");
        for event in events {
            out.push_str(event);
            out.push('\n');
        }
    }
    if let Some(error) = launch_error {
        out.push_str(&format!("Launch error: {error}\n"));
    }
    out.push_str(&format!(
        "Final goal: {}\n",
        OptimalAgent::current_goal(colony)
    ));
    let quest = current_quest(colony);
    out.push_str(&format!(
        "Quest: {}/{} {} [done={}] progress={}\n",
        quest.step, quest.total, quest.title, quest.done, quest.progress
    ));

    let researched = if colony.tech.researched.is_empty() {
        "none".to_string()
    } else {
        colony
            .tech
            .researched
            .iter()
            .map(|tech| tech.name())
            .collect::<Vec<_>>()
            .join(", ")
    };
    out.push_str(&format!(
        "Tech researched ({}/6): {}\n",
        colony.tech.researched.len(), researched
    ));
    if let Some(next) = colony.tech.next() {
        out.push_str(&format!(
            "Tech progress: {} {}/{}\n",
            next.name(),
            colony.tech.progress,
            next.cost()
        ));
    } else {
        out.push_str(&format!(
            "Tech progress: complete; banked science={}\n",
            colony.tech.progress
        ));
    }

    let mut building_summary = Vec::new();
    for kind in Building::ALL {
        let count = count_building(colony, kind);
        if count > 0 {
            building_summary.push(format!("{}={count}", kind.name()));
        }
    }
    if building_summary.is_empty() {
        building_summary.push("none".to_string());
    }
    out.push_str(&format!(
        "Buildings: {}\n",
        building_summary.join(", ")
    ));

    let depleted = colony.bots.iter().filter(|bot| bot.is_depleted()).count();
    out.push_str(&format!(
        "Bots: {} total, {depleted} depleted, {marooned} marooned\n",
        colony.bots.len()
    ));
    out.push_str(&format!(
        "Blueprints: {} total, {workable_blueprints} workable\n",
        colony.blueprints.len()
    ));
    for bp in &colony.blueprints {
        out.push_str(&format!(
            "  bp {:?} at {:?} h={} blk={:?} water={} reach={} work_reach={} workable={}\n",
            bp.kind, bp.tile, colony.world.height(bp.tile), colony.world.surface_block(bp.tile),
            colony.world.is_water(bp.tile), colony.is_reachable(bp.tile),
            colony.is_work_reachable(bp.tile), colony.blueprint_is_workable(bp),
        ));
    }
    out.push_str(&format!(
        "Tool tier: {} (effective={}, crafted={}, unlocked={})\n",
        tools::tier_name(colony.tools.effective()),
        colony.tools.effective(),
        colony.tools.crafted,
        colony.tools.unlocked
    ));

    let stockpile = [
        ("W", Resource::Wood),
        ("P", Resource::Planks),
        ("S", Resource::Stone),
        ("B", Resource::StoneBrick),
        ("O", Resource::IronOre),
        ("I", Resource::IronIngot),
        ("C", Resource::AetherCrystal),
        ("A", Resource::AetherCell),
        ("D", Resource::Dirt),
    ]
    .into_iter()
    .map(|(label, resource)| format!("{label}={}", colony.stockpile.get(resource)))
    .collect::<Vec<_>>()
    .join(" ");
    out.push_str(&format!("Stockpile (W P S B O I C A D): {stockpile}\n"));
    for bot in &colony.bots {
        out.push_str(&format!(
            "  bot {} {:?} tile={:?} energy={:.1} target={:?} carrying={:?} path={} move={:.2} age={} gathered={}\n",
            bot.id,
            bot.kind,
            bot.tile,
            bot.energy,
            bot.target,
            bot.carrying,
            bot.path.len(),
            bot.move_accum,
            bot.age,
            bot.gathered_count,
        ));
    }
    out.push_str(&format!("mined_total: {}\n", colony.mined_total));
    let mut nearest_nodes: Vec<_> = colony
        .world
        .nodes
        .iter()
        .filter(|node| {
            node.kind.yields().is_some()
                && tools::ToolInventory::can_mine(colony.tools.effective(), node.kind)
        })
        .map(|node| {
            (
                crate::sim::pathfinding::heuristic(colony.core_tile, node.tile),
                node.tile,
                node.kind,
            )
        })
        .collect();
    nearest_nodes.sort_by_key(|&(dist, tile, _)| (dist, tile.index()));
    let reachable_nodes = nearest_nodes
        .iter()
        .filter(|(_, tile, _)| colony.is_work_reachable(*tile))
        .count();
    out.push_str(&format!(
        "  nodes: total={} work_reachable_from_core={} nearest={:?}\n",
        nearest_nodes.len(),
        reachable_nodes,
        nearest_nodes.iter().take(12).collect::<Vec<_>>(),
    ));
    if let (Some(bot), Some(bp)) = (colony.bots.first(), colony.blueprints.first()) {
        let ramps = colony.ramp_tiles();
        let nav = colony.nav_layers_with(&ramps);
        let route = crate::sim::pathfinding::find_path_to_reach_nav(
            &colony.world,
            bot.tile,
            bp.tile,
            &nav,
            bot.genome.road_affinity,
            4_000,
        );
        let work_neighbours: Vec<_> = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .map(|&(du, dv)| crate::voxel::step_tile(bp.tile, du, dv))
            .filter(|&tile| colony.is_reachable(tile))
            .map(|tile| (tile, colony.same_component(bot.tile, tile)))
            .collect();
        out.push_str(&format!(
            "  route_check bot={} bp={:?} same_bot_bp={} route={:?} work_neighbours={:?}\n",
            bot.id,
            bp.tile,
            colony.same_component(bot.tile, bp.tile),
            route.as_ref().map(Vec::len),
            work_neighbours,
        ));
    }
    out.push_str(&format!("dead_bp_ticks: {dead_bp_ticks}\n"));
    out.push_str(&format!("max_mine_dry_spell: {max_mine_dry_spell}\n"));
    out.push_str(&format!(
        "Milestones: sawmill={} stonecutter={} smelter={} lab={} city2={} orbital={} launchpad={} stage2={} stage3={} stage4={}\n",
        milestone_text(milestones.sawmill),
        milestone_text(milestones.stonecutter),
        milestone_text(milestones.smelter),
        milestone_text(milestones.lab),
        milestone_text(milestones.city2),
        milestone_text(milestones.orbital),
        milestone_text(milestones.launchpad),
        milestone_text(milestones.stage2),
        milestone_text(milestones.stage3),
        milestone_text(milestones.stage4),
    ));

    let top = goals.top(3);
    if top.is_empty() {
        out.push_str("Top bottlenecks: none\n");
    } else {
        out.push_str("Top bottlenecks:\n");
        for (index, (goal, ticks)) in top.into_iter().enumerate() {
            out.push_str(&format!("  {}. {} ({ticks} ticks)\n", index + 1, goal));
        }
    }
    out
}

fn run_case(case: SoakCase, max_ticks: u64, verbose: bool) -> SoakResult {
    let colony = Colony::new_themed(case.seed, case.theme);
    run_case_with_colony(case, max_ticks, verbose, colony)
}

fn run_case_with_colony(
    case: SoakCase,
    max_ticks: u64,
    verbose: bool,
    mut colony: Colony,
) -> SoakResult {
    let mut goals = GoalBuckets::default();
    let mut milestones = Milestones::default();
    let mut events = Vec::new();
    let mut dead_bp_ticks = 0u64;
    let mut max_mine_dry_spell = 0u64;
    let mut dry_spell = 0u64;
    let mut last_mined = colony.mined_total;
    let mut launched = false;
    let mut launch_error = None;
    let mut ticks_to_launch = None;

    // Sample the boot goal so the first eight ticks are attributed too.
    goals.sample(normalize_goal(&OptimalAgent::current_goal(&colony)), 0);

    // `t` is the number of completed ticks at the top of each iteration.
    // Match main.rs: tick first, then decide/apply when tick_count is a
    // multiple of eight. The launch check between iterations stops immediately
    // after the tick or action that makes the starship ready.
    for t in 0..=max_ticks {
        if colony.can_launch_starship() {
            let _ = colony.launch_starship();
            goals.finish(t);
            if colony.starship_launched {
                launched = true;
                ticks_to_launch = Some(t);
                if verbose {
                    events.push(format!("tick {t}: liftoff verified"));
                }
            } else {
                launch_error = Some(
                    "launch_starship returned without setting starship_launched".to_string(),
                );
            }
            break;
        }
        if t == max_ticks {
            goals.finish(t);
            break;
        }

        colony.tick();
        let completed = t + 1;
        if colony.tick_count.is_multiple_of(AI_CADENCE) {
            let action = OptimalAgent::decide(&colony);
            let result = actions::apply_action(&mut colony, &action);
            if verbose && !matches!(action, GameAction::Wait) {
                events.push(format!(
                    "tick {completed}: action {action:?} => {} ({})",
                    if result.executed { "OK" } else { "FAIL" },
                    result.label
                ));
            }
            goals.sample(
                normalize_goal(&OptimalAgent::current_goal(&colony)),
                completed,
            );
        }
        milestones.update(&colony, completed, verbose, &mut events);
        if !colony.blueprints.is_empty() && !colony.has_any_workable_blueprint() {
            dead_bp_ticks += 1;
        }
        if colony.mined_total > last_mined {
            last_mined = colony.mined_total;
            dry_spell = 0;
        } else {
            dry_spell += 1;
            max_mine_dry_spell = max_mine_dry_spell.max(dry_spell);
        }
    }

    let marooned = count_marooned(&colony);
    let workable_blueprints = colony
        .blueprints
        .iter()
        .filter(|blueprint| colony.blueprint_is_workable(blueprint))
        .count();
    let score = CivScore::compute(&colony).total;
    let top_bottleneck = goals
        .top(1)
        .into_iter()
        .next()
        .map(|(goal, _)| goal)
        .unwrap_or_else(|| "n/a".to_string());
    let diagnostic = if verbose || !launched {
        Some(format_diagnostics(
            &colony,
            &milestones,
            &goals,
            dead_bp_ticks,
            max_mine_dry_spell,
            marooned,
            workable_blueprints,
            &events,
            launch_error.as_deref(),
        ))
    } else {
        None
    };

    SoakResult {
        case,
        launched,
        launch_error,
        ticks: colony.tick_count,
        ticks_to_launch,
        stage: colony.starship_stage,
        cities: colony.city_hubs().len(),
        bots: colony.bots.len(),
        roads: count_building(&colony, Building::Road),
        score,
        labs: count_building(&colony, Building::ResearchLab),
        orbital: colony.has_orbital_rocketry(),
        launchpads: count_building(&colony, Building::Launchpad),
        top_bottleneck,
        diagnostic,
    }
}

fn run_cases(cases: &[SoakCase], max_ticks: u64, verbose: bool, threads: usize) -> Vec<SoakResult> {
    let worker_count = threads.min(cases.len());
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    let mut slots: Vec<Option<SoakResult>> =
        std::iter::repeat_with(|| None).take(cases.len()).collect();

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let sender = sender.clone();
            let next = &next;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(&case) = cases.get(index) else {
                    break;
                };
                let result = run_case(case, max_ticks, verbose);
                if sender.send((index, result)).is_err() {
                    break;
                }
            });
        }
        drop(sender);
        let mut done = 0usize;
        for _ in 0..cases.len() {
            let (index, result) = receiver
                .recv()
                .expect("soak worker disconnected before returning a result");
            // Incremental reporting: a long pole must not hide the finished
            // cases when an outer timeout kills the whole run.
            done += 1;
            println!(
                "[soak] {}/{} {} seed {} => ticks_to_launch={} stage={}",
                done,
                cases.len(),
                result.status(),
                result.case.seed,
                result.ticks_to_launch.map_or_else(|| "-".to_string(), |t| t.to_string()),
                result.stage,
            );
            slots[index] = Some(result);
        }
    });

    slots
        .into_iter()
        .map(|slot| slot.expect("missing soak result"))
        .collect()
}

fn print_table(results: &[SoakResult]) {
    println!(
        "{:<13} {:>20} {:<10} {:>5} {:>5} {:>6} {:>4} {:>5} {:>7} {:<11} Top Bottleneck",
        "Theme",
        "Seed",
        "Status",
        "Ticks",
        "Stage",
        "Cities",
        "Bots",
        "Roads",
        "Score",
        "Lab/Orb/Pad"
    );
    for result in results {
        let theme = match result.case.theme {
            PlanetTheme::Terran => "Terran",
            PlanetTheme::Archipelago => "Archipelago",
            PlanetTheme::FrozenAlpine => "FrozenAlpine",
            PlanetTheme::VolcanicIron => "VolcanicIron",
            PlanetTheme::AetherDesert => "AetherDesert",
        };
        println!(
            "{:<13} {:>20} {:<10} {:>5} {:>5} {:>6} {:>4} {:>5} {:>7} {:<11} {}",
            theme,
            result.case.seed,
            result.status(),
            result.ticks,
            result.stage,
            result.cities,
            result.bots,
            result.roads,
            result.score,
            format!(
                "{}/{}/{}",
                result.labs, u8::from(result.orbital), result.launchpads
            ),
            result.top_bottleneck
        );
    }
}

fn print_aggregate(results: &[SoakResult], elapsed: f64) {
    let launched = results.iter().filter(|result| result.launched).count();
    let terran: Vec<&SoakResult> = results
        .iter()
        .filter(|result| result.case.theme == PlanetTheme::Terran)
        .collect();
    let terran_launched = terran.iter().filter(|result| result.launched).count();
    let terran_rate = if terran.is_empty() {
        "n/a".to_string()
    } else {
        format!(
            "{}/{} ({:.1}%)",
            terran_launched,
            terran.len(),
            100.0 * terran_launched as f64 / terran.len() as f64
        )
    };
    let biome_count = PlanetTheme::ALL
        .into_iter()
        .filter(|theme| results.iter().any(|result| result.case.theme == *theme))
        .count();

    println!("\nAggregate:");
    println!("  Launched: {launched}/{}", results.len());
    println!("  Terran pass rate: {terran_rate}");
    println!("  Biome coverage: {biome_count}/5");

    let mut launch_ticks: Vec<u64> = results
        .iter()
        .filter_map(|result| result.ticks_to_launch)
        .collect();
    if launch_ticks.is_empty() {
        println!("  Launch ticks: n/a");
    } else {
        launch_ticks.sort_unstable();
        let len = launch_ticks.len();
        let median = if len.is_multiple_of(2) {
            (launch_ticks[len / 2 - 1] as f64 + launch_ticks[len / 2] as f64) / 2.0
        } else {
            launch_ticks[len / 2] as f64
        };
        let mean = launch_ticks.iter().map(|tick| *tick as f64).sum::<f64>() / len as f64;
        let p90_rank = ((len as f64 * 0.90).ceil() as usize).max(1);
        println!(
            "  Launch ticks: min={} median={median:.1} mean={mean:.1} p90={} max={}",
            launch_ticks[0],
            launch_ticks[p90_rank - 1],
            launch_ticks[len - 1]
        );
    }
    println!("  Wall-clock elapsed: {elapsed:.2}s");
}

/// Run the CPU-only soak and return true only when every case launched.
/// Argument errors are returned to `main`, which uses exit code 2.
pub fn run_space_soak(args: &[String]) -> Result<bool, String> {
    let config = parse_args(args)?;
    let cases = make_cases(&config);
    let verbose = config.seed.is_some();
    let started = Instant::now();
    println!(
        "[soak-space] CPU-only: {} case(s), max_ticks={}, threads={}, AI cadence={} ticks",
        cases.len(), config.max_ticks, config.threads, AI_CADENCE
    );
    if verbose {
        println!("[soak-space] single-seed debug mode: verbose trace enabled");
    }

    let results = run_cases(&cases, config.max_ticks, verbose, config.threads);
    print_table(&results);
    for result in &results {
        if let Some(diagnostic) = &result.diagnostic {
            println!(
                "\n--- Diagnostics: {} seed {} ---",
                result.case.theme.name(),
                result.case.seed
            );
            print!("{diagnostic}");
        }
    }
    print_aggregate(&results, started.elapsed().as_secs_f64());
    Ok(results.iter().all(|result| result.launched))
}

fn parse_deep_args(args: &[String]) -> Result<SoakConfig, String> {
    let mut config = parse_args(args)?;
    if config.seed.is_none() && !args.iter().any(|arg| arg == "--seeds") {
        config.seeds = 2;
    }
    Ok(config)
}

fn make_deep_cases(config: &SoakConfig) -> Vec<SoakCase> {
    if let Some(seed) = config.seed {
        return vec![SoakCase {
            theme: config.theme.unwrap_or(PlanetTheme::Terran),
            seed,
        }];
    }

    let mut cases = Vec::with_capacity(config.seeds * PlanetTheme::ALL.len());
    let mut extra_state = EXTRA_SEED_STATE;
    for theme in PlanetTheme::ALL {
        for index in 0..config.seeds {
            let seed = DEFAULT_TERRAN_SEEDS
                .get(index)
                .copied()
                .unwrap_or_else(|| splitmix64(&mut extra_state));
            cases.push(SoakCase { theme, seed });
        }
    }
    cases
}

struct DeepSoakResult {
    case: SoakCase,
    launched: bool,
    ticks: u64,
    ticks_to_launch: Option<u64>,
    cities: usize,
    bots: usize,
    mine_shafts: usize,
    deep_miners: usize,
    excavated: usize,
    core_tunnels: usize,
    deep_minerals: u32,
    score: u64,
}

impl DeepSoakResult {
    fn status(&self) -> &'static str {
        if self.launched { "LAUNCHED" } else { "TIMEOUT" }
    }
}

fn run_deep_case(case: SoakCase, max_ticks: u64) -> DeepSoakResult {
    let mut colony = Colony::new_themed(case.seed, case.theme);
    let mut launched = false;
    let mut ticks_to_launch = None;

    for t in 0..=max_ticks {
        if colony.can_launch_starship() {
            let _ = colony.launch_starship();
            launched = colony.starship_launched;
            ticks_to_launch = Some(t);
            break;
        }
        if t == max_ticks {
            break;
        }

        colony.tick();
        if colony.tick_count.is_multiple_of(AI_CADENCE) {
            let action = OptimalAgent::decide_with_reason(&colony).action;
            let _ = actions::apply_action(&mut colony, &action);
        }
    }

    DeepSoakResult {
        case,
        launched,
        ticks: colony.tick_count,
        ticks_to_launch,
        cities: colony.city_hubs().len(),
        bots: colony.bots.len(),
        mine_shafts: count_building(&colony, Building::MineShaft),
        deep_miners: colony
            .bots
            .iter()
            .filter(|bot| bot.kind == crate::sim::bot::BotKind::DeepMiner)
            .count(),
        excavated: colony.world.underground_excavated_count(),
        core_tunnels: colony.core_tunnels.iter().filter(|tunnel| tunnel.complete).count(),
        deep_minerals: crate::sim::economy::DeepMineral::ALL
            .into_iter()
            .map(|mineral| colony.stockpile.get_deep(mineral))
            .sum(),
        score: CivScore::compute(&colony).total,
    }
}

fn run_deep_cases(
    cases: &[SoakCase],
    max_ticks: u64,
    threads: usize,
) -> Vec<DeepSoakResult> {
    let worker_count = threads.min(cases.len());
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    let mut slots: Vec<Option<DeepSoakResult>> =
        std::iter::repeat_with(|| None).take(cases.len()).collect();

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let sender = sender.clone();
            let next = &next;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(&case) = cases.get(index) else {
                    break;
                };
                let result = run_deep_case(case, max_ticks);
                if sender.send((index, result)).is_err() {
                    break;
                }
            });
        }
        drop(sender);
        let mut done = 0usize;
        for _ in 0..cases.len() {
            let (index, result) = receiver
                .recv()
                .expect("deep soak worker disconnected before returning a result");
            done += 1;
            println!(
                "[soak-deep] {}/{} {} seed {} => ticks_to_launch={} cities={}",
                done,
                cases.len(),
                result.status(),
                result.case.seed,
                result.ticks_to_launch.map_or_else(|| "-".to_string(), |t| t.to_string()),
                result.cities,
            );
            slots[index] = Some(result);
        }
    });

    slots
        .into_iter()
        .map(|slot| slot.expect("missing deep soak result"))
        .collect()
}

fn print_deep_table(results: &[DeepSoakResult]) {
    println!(
        "{:<13} {:>20} {:<10} {:>5} {:>5} {:>6} {:>7} {:>5} {:>6} {:>7} {:>7}",
        "Theme", "Seed", "Status", "Ticks", "Bots", "Shafts", "DMiners",
        "Excav", "CoreT", "DeepOre", "Score"
    );
    for result in results {
        let theme = match result.case.theme {
            PlanetTheme::Terran => "Terran",
            PlanetTheme::Archipelago => "Archipelago",
            PlanetTheme::FrozenAlpine => "FrozenAlpine",
            PlanetTheme::VolcanicIron => "VolcanicIron",
            PlanetTheme::AetherDesert => "AetherDesert",
        };
        println!(
            "{:<13} {:>20} {:<10} {:>5} {:>5} {:>6} {:>7} {:>5} {:>6} {:>7} {:>7}",
            theme,
            result.case.seed,
            result.status(),
            result.ticks,
            result.bots,
            result.mine_shafts,
            result.deep_miners,
            result.excavated,
            result.core_tunnels,
            result.deep_minerals,
            result.score,
        );
    }
}

fn print_deep_aggregate(results: &[DeepSoakResult], elapsed: f64) {
    let launched = results.iter().filter(|result| result.launched).count();
    let biome_count = PlanetTheme::ALL
        .into_iter()
        .filter(|theme| results.iter().any(|result| result.case.theme == *theme))
        .count();

    println!("\nAggregate:");
    println!("  Launched: {launched}/{}", results.len());
    println!("  Biome coverage: {biome_count}/5");

    let mut launch_ticks: Vec<u64> = results
        .iter()
        .filter_map(|result| result.ticks_to_launch)
        .collect();
    if launch_ticks.is_empty() {
        println!("  Launch ticks: n/a");
    } else {
        launch_ticks.sort_unstable();
        let len = launch_ticks.len();
        let median = if len.is_multiple_of(2) {
            (launch_ticks[len / 2 - 1] as f64 + launch_ticks[len / 2] as f64) / 2.0
        } else {
            launch_ticks[len / 2] as f64
        };
        let mean = launch_ticks.iter().map(|tick| *tick as f64).sum::<f64>() / len as f64;
        println!("  Launch ticks: median={median:.1} mean={mean:.1}");
    }
    println!("  Wall-clock elapsed: {elapsed:.2}s");
}

/// Run the multi-biome deep-mining and space-program stress harness.
pub fn run_deep_soak(args: &[String]) {
    let config = match parse_deep_args(args) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("[soak-deep] error: {message}");
            std::process::exit(2);
        }
    };
    let cases = make_deep_cases(&config);
    let started = Instant::now();
    println!(
        "[soak-deep] CPU-only: {} case(s), max_ticks={}, threads={}, AI cadence={} ticks",
        cases.len(), config.max_ticks, config.threads, AI_CADENCE
    );
    let results = run_deep_cases(&cases, config.max_ticks, config.threads);
    print_deep_table(&results);
    print_deep_aggregate(&results, started.elapsed().as_secs_f64());
    if results.iter().any(|result| !result.launched) {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn default_cases_include_fixed_terran_seeds_and_all_biomes() {
        let config = SoakConfig::default();
        let cases = make_cases(&config);
        assert_eq!(cases.len(), 16);
        assert_eq!(
            cases[..12]
                .iter()
                .map(|case| case.seed)
                .collect::<Vec<_>>(),
            DEFAULT_TERRAN_SEEDS
        );
        for theme in PlanetTheme::ALL {
            assert!(cases.iter().any(|case| case.theme == theme));
        }
    }

    #[test]
    fn deep_soak_default_cases_cover_all_five_biomes() {
        let config = parse_deep_args(&[]).expect("default deep soak args");
        let cases = make_deep_cases(&config);
        assert_eq!(cases.len(), 10);
        for theme in PlanetTheme::ALL {
            assert_eq!(
                cases.iter().filter(|case| case.theme == theme).count(),
                2,
                "wrong seed count for {}",
                theme.name()
            );
        }
    }

    #[test]
    #[ignore = "15,000-tick diagnostic probe; run with -- --ignored"]
    fn probe_population_trajectory() {
        // TEMP DIAGNOSTIC (not a fix): trace bot population dynamics over a
        // full AI-driven run to explain the ~12-bot plateau in advanced ages.
        let seed: u64 = std::env::var("AW_PROBE_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(7);
        let mut colony = Colony::new_themed(seed, PlanetTheme::Terran);
        println!(
            "t | pop elig depl avgE minE maxE avgMaxAge | births deaths starv | charg roads cities age era"
        );
        for t in 0..15_000u64 {
            colony.tick();
            if colony.tick_count.is_multiple_of(AI_CADENCE) {
                let action = OptimalAgent::decide(&colony);
                let _ = actions::apply_action(&mut colony, &action);
            }
            if t % 500 == 499 {
                let bots = &colony.bots;
                let n = bots.len().max(1);
                let eligible = bots
                    .iter()
                    .filter(|b| {
                        b.kind.harvests()
                            && b.energy >= crate::sim::bot::REPRO_ENERGY
                            && b.age >= crate::sim::bot::REPRO_MIN_AGE
                            && b.repro_cooldown == 0
                            && b.gathered_count >= crate::sim::bot::REPRO_MIN_GATHERED
                    })
                    .count();
                let depleted = bots.iter().filter(|b| b.is_depleted()).count();
                let avg_e: f32 = bots.iter().map(|b| b.energy).sum::<f32>() / n as f32;
                let min_e = bots.iter().map(|b| b.energy).fold(f32::MAX, f32::min);
                let max_e = bots.iter().map(|b| b.energy).fold(0.0f32, f32::max);
                let avg_max_age: f32 =
                    bots.iter().map(|b| b.genome.max_age() as f32).sum::<f32>() / n as f32;
                let (age, _) = crate::sim::tech::current_age(&colony);
                println!(
                    "{t:5} | {:3} {:4} {:4} {:5.0} {:5.0} {:5.0} {:6.0} | {:6} {:6} {:5} | {:5} {:4} {:2} {:2} {:?}",
                    bots.len(),
                    eligible,
                    depleted,
                    avg_e,
                    if bots.is_empty() { 0.0 } else { min_e },
                    max_e,
                    avg_max_age,
                    colony.births_total,
                    colony.deaths_total,
                    colony.starved_total,
                    count_building(&colony, Building::ChargingStation),
                    count_building(&colony, Building::Road),
                    colony.city_hubs().len(),
                    age,
                    colony.era,
                );
            }
        }
    }

    #[test]
    fn extra_seeds_are_deterministic_and_preserve_input_order() {
        let config = SoakConfig {
            seeds: 14,
            ..SoakConfig::default()
        };
        let first = make_cases(&config);
        let second = make_cases(&config);
        assert_eq!(first.len(), 18);
        assert_eq!(first, second);
        assert_eq!(
            first[..12]
                .iter()
                .map(|case| case.seed)
                .collect::<Vec<_>>(),
            DEFAULT_TERRAN_SEEDS
        );
        assert_ne!(first[12].seed, first[13].seed);
    }

    #[test]
    fn single_seed_theme_selects_only_one_case() {
        let config = parse_args(&args(&[
            "--soak-space",
            "--seed",
            "42",
            "--theme",
            "oceanic",
            "--max-ticks",
            "10",
            "--threads",
            "2",
        ]))
        .expect("valid single-seed args");
        let cases = make_cases(&config);
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].seed, 42);
        assert_eq!(cases[0].theme, PlanetTheme::Archipelago);
        assert_eq!(config.max_ticks, 10);
        assert_eq!(config.threads, 2);
    }

    #[test]
    fn goal_normalization_removes_progress_annotations() {
        assert_eq!(
            normalize_goal("Saving for Workshop (Planks 2/6)"),
            "Saving for Workshop"
        );
        assert_eq!(
            normalize_goal("Researching Metallurgy (45/180)"),
            "Researching Metallurgy"
        );
        assert_eq!(
            normalize_goal("Assembling Starship Stage 2 (37%)"),
            "Assembling Starship Stage 2"
        );
    }

    #[test]
    fn goal_buckets_count_elapsed_ticks() {
        let mut goals = GoalBuckets::default();
        goals.sample("Saving for Sawmill".to_string(), 0);
        goals.sample("Researching Metallurgy".to_string(), 8);
        goals.finish(20);
        assert_eq!(
            goals.top(3),
            vec![
                ("Researching Metallurgy".to_string(), 12),
                ("Saving for Sawmill".to_string(), 8),
            ]
        );
    }

    #[test]
    fn zero_tick_case_returns_a_timeout_diagnostic() {
        let result = run_case(
            SoakCase {
                theme: PlanetTheme::Terran,
                seed: 1,
            },
            0,
            false,
        );
        assert!(!result.launched);
        assert_eq!(result.ticks, 0);
        assert!(result.diagnostic.is_some());
    }

    #[test]
    fn ready_starship_is_launched_and_recorded_without_an_extra_tick() {
        let mut colony = Colony::new_themed(42, PlanetTheme::Terran);
        colony.buildings.push(crate::sim::buildings::Placed {
            kind: Building::Launchpad,
            tile: colony.core_tile,
        });
        colony.starship_stage = 4;
        let result = run_case_with_colony(
            SoakCase {
                theme: PlanetTheme::Terran,
                seed: 42,
            },
            0,
            true,
            colony,
        );
        assert!(result.launched);
        assert_eq!(result.ticks_to_launch, Some(0));
        assert_eq!(result.ticks, 0);
        assert_eq!(result.stage, 5);
        assert!(result.diagnostic.is_some());
    }

    #[test]
    fn invalid_single_seed_theme_is_rejected() {
        let error = parse_args(&args(&["--soak-space", "--theme", "frozen"]))
            .expect_err("theme without seed must fail");
        assert!(error.contains("requires --seed"));
    }
}
