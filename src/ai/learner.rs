//! M12 Self-Learning Neural Policy AI: a genuine pure-Rust 2-layer MLP
//! (24 -> 32 tanh -> 17) trained with Cross-Entropy Method / parallel
//! Evolution Strategies across all CPU cores (`std::thread::scope`).
//!
//! - `observe()` builds the 26-dim normalized observation vector.
//! - `legal_mask()` masks illegal/unaffordable macros before sampling, so the
//!   network always chooses among valid legal moves (Wait — always legal —
//!   lets it bank resources for expensive buildings instead of burning them).
//! - `train()` runs generations x population full headless episodes in
//!   parallel. Every candidate of a generation is evaluated with the
//!   deterministic `greedy()` policy on the SAME two Common Random Numbers
//!   seeds (zero seed-luck noise); the all-time best parameter vector is
//!   re-injected as candidate 0 (Hall-of-Fame elitism) and sigma decays
//!   0.35 -> 0.03. The best weights are saved to `./models/aether_ai.json`
//!   (auto-loaded by `[Sim: Learned AI]`; M15: stale dimension models are
//!   rejected with an Err -> re-init).
//!
//! OBS layout (24): 4 raw stockpiles, 4 refined stockpiles, 8 building
//! counts (4 storage + Sawmill/Workshop/Smelter/AetherRefinery), carrying
//! bots / bots-vs-DYNAMIC-cap / tool tier / techs /5 / mined voxels / roads,
//! plus CityHub count (normalized by 5), plus ChargingStation count
//! (normalized by 5) — each normalized to 0..1.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rand::rngs::SmallRng;
use rand::{RngExt, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::sim::actions::{self, GameAction};
use crate::sim::bot::BotKind;
use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::score::{CivScore, ScoreHistory};
use crate::sim::Colony;

pub const OBS_DIM: usize = 24;
pub const ACT_DIM: usize = 17;
pub const HIDDEN: usize = 32;
pub const MODEL_PATH: &str = "models/aether_ai.json";

// ------------------------------------------------------------- macro space

/// Discrete macro actions (ACT_DIM = 19), each mapped 1:1 onto a
/// `GameAction` — the learned AI plays through the exact same interface as
/// humans and the Optimal Strategy. SURFACE-ONLY: zero dig macros, zero
/// MineLifts (M12 true 360° sphere colony; M15 satellite CityHubs;
/// M15 P3 ChargingStations).
/// Discrete macro actions (ACT_DIM = 17), each mapped 1:1 onto a
/// `GameAction` (same order as `GameAction::ALL`) — the learned AI plays
/// through the exact same interface as humans and the Optimal Strategy.
/// SURFACE-ONLY: zero dig macros, zero MineLifts (M12 true 360° sphere
/// colony; M15 satellite CityHubs; M15 P3 ChargingStations).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MacroAction {
    /// Always-legal no-op: lets the network SAVE resources for expensive
    /// high-value buildings (Smelter / AetherRefinery / CityHub) instead
    /// of forced dumps.
    Wait,
    BuildWoodStorage,
    BuildSawmill,
    BuildWorkshop,
    BuildStoneStorage,
    BuildStonecutter,
    BuildOreStorage,
    BuildSmelter,
    BuildCrystalStorage,
    BuildAetherRefinery,
    BuildLab,
    /// M15: found a satellite city on a distant continent.
    BuildCityHub,
    /// M15 P3: bot recharge pad (Charger).
    BuildChargingStation,
    BuildRoad,
    RecruitMiner,
    RecruitHauler,
    RecruitResearcher,
}

impl MacroAction {
    pub const ALL: [MacroAction; ACT_DIM] = [
        MacroAction::Wait,
        MacroAction::BuildWoodStorage,
        MacroAction::BuildSawmill,
        MacroAction::BuildWorkshop,
        MacroAction::BuildStoneStorage,
        MacroAction::BuildStonecutter,
        MacroAction::BuildOreStorage,
        MacroAction::BuildSmelter,
        MacroAction::BuildCrystalStorage,
        MacroAction::BuildAetherRefinery,
        MacroAction::BuildLab,
        MacroAction::BuildCityHub,
        MacroAction::BuildChargingStation,
        MacroAction::BuildRoad,
        MacroAction::RecruitMiner,
        MacroAction::RecruitHauler,
        MacroAction::RecruitResearcher,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MacroAction::Wait => "Wait",
            MacroAction::BuildWoodStorage => "BuildWoodStorage",
            MacroAction::BuildSawmill => "BuildSawmill",
            MacroAction::BuildWorkshop => "BuildWorkshop",
            MacroAction::BuildStoneStorage => "BuildStoneStorage",
            MacroAction::BuildStonecutter => "BuildStonecutter",
            MacroAction::BuildOreStorage => "BuildOreStorage",
            MacroAction::BuildSmelter => "BuildSmelter",
            MacroAction::BuildCrystalStorage => "BuildCrystalStorage",
            MacroAction::BuildAetherRefinery => "BuildAetherRefinery",
            MacroAction::BuildLab => "BuildLab",
            MacroAction::BuildCityHub => "BuildCityHub",
            MacroAction::BuildChargingStation => "BuildChargingStation",
            MacroAction::BuildRoad => "BuildRoad",
            MacroAction::RecruitMiner => "RecruitMiner",
            MacroAction::RecruitHauler => "RecruitHauler",
            MacroAction::RecruitResearcher => "RecruitResearcher",
        }
    }

    pub fn to_game_action(self) -> GameAction {
        match self {
            MacroAction::Wait => GameAction::Wait,
            MacroAction::BuildWoodStorage => GameAction::PlaceBuilding(Building::WoodStorage),
            MacroAction::BuildSawmill => GameAction::PlaceBuilding(Building::Sawmill),
            MacroAction::BuildWorkshop => GameAction::PlaceBuilding(Building::Workshop),
            MacroAction::BuildStoneStorage => GameAction::PlaceBuilding(Building::StoneStorage),
            MacroAction::BuildStonecutter => GameAction::PlaceBuilding(Building::Stonecutter),
            MacroAction::BuildOreStorage => GameAction::PlaceBuilding(Building::OreStorage),
            MacroAction::BuildSmelter => GameAction::PlaceBuilding(Building::Smelter),
            MacroAction::BuildCrystalStorage => GameAction::PlaceBuilding(Building::CrystalStorage),
            MacroAction::BuildAetherRefinery => GameAction::PlaceBuilding(Building::AetherRefinery),
            MacroAction::BuildLab => GameAction::PlaceBuilding(Building::ResearchLab),
            MacroAction::BuildCityHub => GameAction::PlaceBuilding(Building::CityHub),
            MacroAction::BuildChargingStation => {
                GameAction::PlaceBuilding(Building::ChargingStation)
            }
            MacroAction::BuildRoad => GameAction::PlaceRoad,
            MacroAction::RecruitMiner => GameAction::RecruitBot(BotKind::Miner),
            MacroAction::RecruitHauler => GameAction::RecruitBot(BotKind::Hauler),
            MacroAction::RecruitResearcher => GameAction::RecruitBot(BotKind::Researcher),
        }
    }
}

// ---------------------------------------------------------- observation

fn norm(v: u32, cap: f32) -> f32 {
   (v as f32 / cap).min(1.0)
}

fn count(colony: &Colony, kind: Building) -> u32 {
   colony
       .buildings
       .iter()
       .filter(|b| b.kind == kind)
       .count() as u32
}

/// 24-dim normalized observation vector (see module docs for the layout).
pub fn observe(colony: &Colony) -> [f32; OBS_DIM] {
   let sp = &colony.stockpile;
   let mut o = [0.0f32; OBS_DIM];
   // Raw stockpiles (4).
   o[0] = norm(sp.get(Resource::Wood), 300.0);
   o[1] = norm(sp.get(Resource::Stone), 300.0);
   o[2] = norm(sp.get(Resource::IronOre), 300.0);
   o[3] = norm(sp.get(Resource::AetherCrystal), 300.0);
   // Refined stockpiles (4).
   o[4] = norm(sp.get(Resource::Planks), 100.0);
   o[5] = norm(sp.get(Resource::StoneBrick), 100.0);
   o[6] = norm(sp.get(Resource::IronIngot), 100.0);
   o[7] = norm(sp.get(Resource::AetherCell), 100.0);
   // Building counts (8).
   o[8] = norm(count(colony, Building::WoodStorage), 10.0);
   o[9] = norm(count(colony, Building::StoneStorage), 10.0);
   o[10] = norm(count(colony, Building::OreStorage), 10.0);
   o[11] = norm(count(colony, Building::CrystalStorage), 10.0);
   o[12] = norm(count(colony, Building::Sawmill), 10.0);
   o[13] = norm(count(colony, Building::Workshop), 10.0);
   o[14] = norm(count(colony, Building::Smelter), 10.0);
   o[15] = norm(count(colony, Building::AetherRefinery), 10.0);
   // Scalars (8).
   let carrying = colony
       .bots
       .iter()
       .filter(|b| b.carrying.is_some())
       .count() as u32;
   o[16] = norm(carrying, 8.0);
   // M15: bots vs the DYNAMIC city cap (48 + 12/satellite, max 96).
   o[17] = norm(colony.bots.len() as u32, colony.bot_cap() as f32);
   o[18] = colony.tools.effective() as f32 / 3.0;
   o[19] = colony.tech.researched.len() as f32 / 5.0;
   o[20] = norm(colony.mined_total, 2000.0);
   o[21] = norm(count(colony, Building::Road), 40.0);
   // M15: satellite cities founded (normalized by 5 = MAX_CITIES - 1).
   o[22] = norm(count(colony, Building::CityHub), 5.0);
   // M15 P3: Chargers built (normalized by 5).
   o[23] = norm(count(colony, Building::ChargingStation), 5.0);
   o
}

// ------------------------------------------------------------ action mask

fn building_afford(colony: &Colony, kind: Building) -> bool {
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
       && actions::recruit_cost(kind)
           .iter()
           .all(|&(r, n)| colony.stockpile.has(r, n))
}

/// Legal-action mask: illegal/unaffordable macros are masked out BEFORE
/// argmax/softmax so the policy always picks among valid moves.
pub fn legal_mask(colony: &Colony) -> [bool; ACT_DIM] {
   let mut m = [false; ACT_DIM];
   // Wait is ALWAYS legal: the network can bank resources for expensive
   // buildings instead of being forced into dumps / road spam.
   m[MacroAction::Wait as usize] = true;
   m[MacroAction::BuildWoodStorage as usize] = building_afford(colony, Building::WoodStorage);
   m[MacroAction::BuildSawmill as usize] = building_afford(colony, Building::Sawmill);
   m[MacroAction::BuildWorkshop as usize] = building_afford(colony, Building::Workshop);
   m[MacroAction::BuildStoneStorage as usize] = building_afford(colony, Building::StoneStorage);
   m[MacroAction::BuildStonecutter as usize] = building_afford(colony, Building::Stonecutter);
   m[MacroAction::BuildOreStorage as usize] = building_afford(colony, Building::OreStorage);
   m[MacroAction::BuildSmelter as usize] = building_afford(colony, Building::Smelter);
   m[MacroAction::BuildCrystalStorage as usize] = building_afford(colony, Building::CrystalStorage);
   m[MacroAction::BuildAetherRefinery as usize] = building_afford(colony, Building::AetherRefinery);
   m[MacroAction::BuildLab as usize] = building_afford(colony, Building::ResearchLab);
   // M15: satellite cities legal while below MAX_CITIES + affordable.
   m[MacroAction::BuildCityHub as usize] = colony.city_hubs().len() < crate::sim::MAX_CITIES
       && building_afford(colony, Building::CityHub);
   // M15 P3: Chargers legal whenever affordable (no tech gate).
   m[MacroAction::BuildChargingStation as usize] =
       building_afford(colony, Building::ChargingStation);
   m[MacroAction::RecruitMiner as usize] = recruit_afford(colony, BotKind::Miner);
   m[MacroAction::RecruitHauler as usize] = recruit_afford(colony, BotKind::Hauler);
   m[MacroAction::RecruitResearcher as usize] = recruit_afford(colony, BotKind::Researcher);
   m[MacroAction::BuildRoad as usize] = colony.stockpile.has(Resource::StoneBrick, 1);
   m
}

/// M11 HUD goal line for the Learned AI: describe what the masked policy
/// would do next without sampling (deterministic, cheap).
pub fn learned_goal(colony: &Colony) -> String {
    let m = legal_mask(colony);
    for a in MacroAction::ALL {
        if m[a as usize] {
            match a {
                MacroAction::BuildRoad => return "Paving roads to deposits".into(),
                MacroAction::BuildCityHub => return "Founding satellite city!".into(),
                MacroAction::RecruitMiner | MacroAction::RecruitHauler | MacroAction::RecruitResearcher => {
                    return format!("Recruiting {}", a.name())
                }
                _ => {}
            }
        }
    }
    format!("Expanding ({} bots)", colony.bots.len())
}

// -------------------------------------------------------------- MLP policy

/// 2-layer MLP policy: OBS_DIM -> HIDDEN (tanh) -> ACT_DIM logits.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Policy {
   pub w1: Vec<Vec<f32>>, // [HIDDEN][OBS_DIM]
   pub b1: Vec<f32>,      // [HIDDEN]
   pub w2: Vec<Vec<f32>>, // [ACT_DIM][HIDDEN]
   pub b2: Vec<f32>,      // [ACT_DIM]
}

/// Xavier-ish init scale for a fan-in/fan-out pair.
fn init_scale(fan_in: usize, fan_out: usize) -> f32 {
   (2.0 / (fan_in + fan_out) as f32).sqrt()
}

fn randn(rng: &mut SmallRng) -> f32 {
   // Box-Muller.
   let u1 = rng.random::<f32>().max(1e-9);
   let u2 = rng.random::<f32>();
   (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
}

impl Policy {
   pub fn random(rng: &mut SmallRng) -> Self {
       let s1 = init_scale(OBS_DIM, HIDDEN);
       let s2 = init_scale(HIDDEN, ACT_DIM);
       Self {
           w1: (0..HIDDEN)
               .map(|_| (0..OBS_DIM).map(|_| randn(rng) * s1).collect())
               .collect(),
           b1: (0..HIDDEN).map(|_| randn(rng) * s1).collect(),
           w2: (0..ACT_DIM)
               .map(|_| (0..HIDDEN).map(|_| randn(rng) * s2).collect())
               .collect(),
           b2: (0..ACT_DIM).map(|_| randn(rng) * s2).collect(),
       }
   }

   pub fn zeros() -> Self {
       Self {
           w1: vec![vec![0.0; OBS_DIM]; HIDDEN],
           b1: vec![0.0; HIDDEN],
           w2: vec![vec![0.0; HIDDEN]; ACT_DIM],
           b2: vec![0.0; ACT_DIM],
       }
   }

   /// Forward pass: tanh hidden layer -> linear logits.
   pub fn forward(&self, obs: &[f32]) -> Vec<f32> {
       debug_assert_eq!(obs.len(), OBS_DIM);
       let mut hidden = [0.0f32; HIDDEN];
       for (h, row) in self.w1.iter().enumerate() {
           let mut acc = self.b1[h];
           for (o, &x) in row.iter().zip(obs.iter()) {
               acc += o * x;
           }
           hidden[h] = acc.tanh();
       }
       let mut logits = vec![0.0f32; ACT_DIM];
       for (a, row) in self.w2.iter().enumerate() {
           let mut acc = self.b2[a];
           for (h, &x) in row.iter().zip(hidden.iter()) {
               acc += h * x;
           }
           logits[a] = acc;
       }
       logits
   }

   /// Greedy (argmax over unmasked logits); Wait when nothing is legal.
   pub fn greedy(&self, obs: &[f32], mask: &[bool; ACT_DIM]) -> GameAction {
       let logits = self.forward(obs);
       let mut best: Option<(f32, usize)> = None;
       for i in 0..ACT_DIM {
           if mask[i] && best.as_ref().is_none_or(|(bv, _)| logits[i] > *bv) {
               best = Some((logits[i], i));
           }
       }
       match best {
           Some((_, i)) => MacroAction::ALL[i].to_game_action(),
           None => GameAction::Wait,
       }
   }

   // ---- CEM param packing ----

   pub fn to_params(&self) -> Vec<f32> {
       let mut p = Vec::with_capacity(HIDDEN * OBS_DIM + HIDDEN + ACT_DIM * HIDDEN + ACT_DIM);
       for row in &self.w1 {
           p.extend_from_slice(row);
       }
       p.extend_from_slice(&self.b1);
       for row in &self.w2 {
           p.extend_from_slice(row);
       }
       p.extend_from_slice(&self.b2);
       p
   }

   pub fn from_params(p: &[f32]) -> Self {
       let mut i = 0usize;
       let take = |n: usize, p: &[f32], i: &mut usize| -> Vec<f32> {
           let out = p[*i..*i + n].to_vec();
           *i += n;
           out
       };
       let w1 = (0..HIDDEN)
           .map(|_| take(OBS_DIM, p, &mut i))
           .collect();
       let b1 = take(HIDDEN, p, &mut i);
       let w2 = (0..ACT_DIM)
           .map(|_| take(HIDDEN, p, &mut i))
           .collect();
       let b2 = take(ACT_DIM, p, &mut i);
       Self { w1, b1, w2, b2 }
   }

   pub fn save(&self, path: &str) -> std::io::Result<()> {
       if let Some(parent) = std::path::Path::new(path).parent() {
           std::fs::create_dir_all(parent)?;
       }
       std::fs::write(path, serde_json::to_string_pretty(self).expect("json"))
   }

   pub fn load(path: &str) -> Result<Self, String> {
       let text = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
       let p: Policy =
           serde_json::from_str(&text).map_err(|e| format!("parse {path}: {e}"))?;
       // M15: dimension validation — stale models trained against a
       // different macro space (pre-M11 24x32x15, pre-M15 24x32x17) are
       // rejected with an Err so the caller re-inits instead of panicking
       // at runtime.
       let ok = p.w1.len() == HIDDEN
           && p.w1.iter().all(|r| r.len() == OBS_DIM)
           && p.b1.len() == HIDDEN
           && p.w2.len() == ACT_DIM
           && p.w2.iter().all(|r| r.len() == HIDDEN)
           && p.b2.len() == ACT_DIM;
       if ok {
           Ok(p)
       } else {
           Err(format!(
               "stale model {path}: expected {}x{}x{} weights",
               OBS_DIM, HIDDEN, ACT_DIM
           ))
       }
   }

   /// Dimension-checked load: stale models trained against a different
   /// macro space are rejected -> caller re-inits.
   pub fn load_checked(path: &str) -> Option<Self> {
       Self::load(path).ok()
   }
}

// --------------------------------------------------------- episode runner

/// One headless episode on a pre-built colony: the agent decides every
/// 8 ticks, the sim ticks in between. Returns the final civilization
/// score + breakdown. Callers that evaluate many policies on the SAME world
/// should build the `Colony` once and clone it per episode (see `train()`).
pub fn run_episode_from<F>(mut colony: Colony, ticks: u64, mut decide: F) -> (u64, CivScore)
where
   F: FnMut(&mut Colony, u64) -> GameAction,
{
   let mut hist = ScoreHistory::new();
   for t in 0..ticks {
       if t.is_multiple_of(8) {
           let action = decide(&mut colony, t);
           actions::apply_action(&mut colony, &action);
       }
       colony.tick();
       hist.sample(CivScore::compute(&colony).total, colony.tick_count);
   }
   let score = CivScore::compute(&colony);
   (score.total, score)
}

/// One headless episode: colony booted on `seed`, the agent decides every
/// 8 ticks, the sim ticks in between. Returns the final civilization
/// score + breakdown.
pub fn run_episode<F>(seed: u64, ticks: u64, decide: F) -> (u64, CivScore)
where
   F: FnMut(&mut Colony, u64) -> GameAction,
{
   run_episode_from(Colony::new(seed), ticks, decide)
}

/// Learned-AI episode decider (deterministic greedy = the exact policy used
/// by `[Sim: Learned AI]` and `--benchmark-ai`; no temperature noise).
pub fn greedy_decider(policy: &Policy) -> impl FnMut(&mut Colony, u64) -> GameAction {
   move |colony: &mut Colony, _t: u64| {
       let obs = observe(colony);
       let mask = legal_mask(colony);
       policy.greedy(&obs, &mask)
   }
}

// -------------------------------------------------------------- CEM train

#[derive(Clone, Copy, Debug)]
pub struct GenStat {
   pub generation: usize,
   pub mean: u64,
   pub best: u64,
}

#[derive(Clone, Debug)]
pub struct TrainReport {
   pub gens: Vec<GenStat>,
   pub best: Policy,
   pub best_score: u64,
   pub initial_mean: u64,
}

/// Cross-Entropy Method training: each generation samples `population`
/// candidate policies around the elite mean (Gaussian sigma), evaluates each
/// with the DETERMINISTIC greedy policy on the SAME two Common-Random-Number
/// seeds (zero seed-luck noise), keeps the top-K elites, re-injects the
/// all-time best parameter vector as candidate 0 (Hall-of-Fame elitism), and
/// decays sigma 0.35 -> 0.03. Runs across `threads` OS threads.
pub fn train(
   seed: u64,
   generations: usize,
   population: usize,
   elite: usize,
   threads: usize,
   episode_ticks: u64,
) -> TrainReport {
   let mut mean_rng = SmallRng::seed_from_u64(seed ^ 0xC0FF_EE00_0000_0001);
   let mut mean = Policy::random(&mut mean_rng).to_params();
   let mut sigma = vec![0.55f32; mean.len()];
   let mut gens = Vec::with_capacity(generations);
   let mut best_score = 0u64;
   // Hall of Fame: reigning champion parameter vector, re-injected as
   // candidate 0 of every generation and replaced ONLY when a challenger
   // beats candidate 0 head-to-head on the exact same CRN seeds.
   let mut hof_params = mean.clone();

   for gi in 0..generations {
       // CRN: the two episode seeds shared by EVERY candidate this
       // generation (candidate-to-candidate comparisons are noise-free).
       // The worlds are built ONCE per generation and cloned into each
       // worker â 4M-voxel terrain gen would otherwise run 2x per
       // candidate (96x per generation for pop=48).
       let crn1 = seed ^ 0x1111;
       let crn2 = seed ^ 0x2222;
       let base_c1 = Colony::new(crn1);
       let base_c2 = Colony::new(crn2);

       // Sample candidate parameter vectors around the mean.
       let mut cands: Vec<Vec<f32>> = Vec::with_capacity(population);
       cands.push(hof_params.clone()); // candidate 0 = Hall of Fame.
       for j in 1..population {
           let mut rng = SmallRng::seed_from_u64(seed ^ (gi as u64) ^ ((j as u64) << 32) ^ 0x5EED_0000_0000_0002);
           let p: Vec<f32> = mean
               .iter()
               .zip(sigma.iter())
               .map(|(&m, &s)| m + randn(&mut rng) * s)
               .collect();
           cands.push(p);
       }

       // Parallel evaluation: every candidate on the SAME 2 CRN seeds with
       // the deterministic greedy policy; score = mean of the two episodes.
       let scores: Vec<u64> = {
           let next = AtomicUsize::new(0);
           let out: Arc<Mutex<Vec<(usize, u64)>>> = Arc::new(Mutex::new(Vec::new()));
           std::thread::scope(|s| {
               for _ in 0..threads.min(population) {
                   let next = &next;
                   let out = &out;
                   let cands = &cands;
                   let base_c1 = &base_c1;
                   let base_c2 = &base_c2;
                   s.spawn(move || {
                       loop {
                           let j = next.fetch_add(1, Ordering::Relaxed);
                           if j >= cands.len() {
                               break;
                           }
                           let policy = Policy::from_params(&cands[j]);
                           let (a, _) =
                               run_episode_from(base_c1.clone(), episode_ticks, greedy_decider(&policy));
                           let (b, _) =
                               run_episode_from(base_c2.clone(), episode_ticks, greedy_decider(&policy));
                           out.lock().unwrap().push((j, (a + b) / 2));
                       }
                   });
               }
           });
           let mut v = out.lock().unwrap().clone();
           v.sort();
           v.into_iter().map(|(_, s)| s).collect()
       };
       assert_eq!(scores.len(), population);

       // Elite top-K -> new mean + smooth sigma decay (0.35 -> 0.03).
       let mut order: Vec<usize> = (0..population).collect();
       order.sort_by_key(|&j| std::cmp::Reverse(scores[j]));
       let k = elite.min(population);
       let mut new_mean = vec![0.0f32; mean.len()];
       for &j in &order[..k] {
           for (dst, src) in new_mean.iter_mut().zip(cands[j].iter()) {
               *dst += *src / k as f32;
           }
       }
       mean = new_mean;
       for s in sigma.iter_mut() {
           *s = (*s * 0.91).max(0.05);
       }

       let gen_mean = scores.iter().sum::<u64>() / population as u64;
       let gen_best = scores[order[0]];
       // Head-to-head Hall of Fame: replace reigning champion (cand 0)
       // whenever a challenger beats it on the SAME CRN seeds (or on gen 0).
       if gi == 0 || gen_best > scores[0] {
           hof_params = cands[order[0]].clone();
       }
       if gen_best > best_score {
           best_score = gen_best;
       }
       gens.push(GenStat {
           generation: gi,
           mean: gen_mean,
           best: gen_best,
       });
       // Live progress line (flushed) so `--train` is observable in real time.
       println!(
           "[train] gen {:02}: mean={} best={} (hof={})",
           gi,
           crate::sim::score::commas(gen_mean),
           crate::sim::score::commas(gen_best),
           crate::sim::score::commas(scores[0]),
       );
       use std::io::Write;
       std::io::stdout().flush().ok();
   }

   let initial_mean = gens.first().map(|g| g.mean).unwrap_or(0);
   TrainReport {
       gens,
       best: Policy::from_params(&hof_params),
       best_score,
       initial_mean,
   }
}

// ------------------------------------------------------------- benchmark

#[derive(Clone, Debug)]
pub struct BenchRow {
   pub policy: &'static str,
   /// Per-seed total scores (one entry per seed).
   pub scores: Vec<u64>,
   /// Mean breakdown: EVERY field averaged over all seeds, so the four
   /// columns sum EXACTLY to `avg()` (the benchmark table's `Avg`).
   pub breakdown: CivScore,
}

impl BenchRow {
   /// Average score = sum of the four averaged breakdown columns (exact).
   pub fn avg(&self) -> u64 {
       self.breakdown.structures
           + self.breakdown.resources
           + self.breakdown.population
           + self.breakdown.technology
   }
}

/// Accumulates per-seed CivScore fields across all benchmark seeds and
/// produces the mean `BenchRow` (integer division per field).
struct BenchAcc {
   n: u64,
   sums: [u64; 4], // structures, resources, population, technology
}

impl BenchAcc {
   fn new(n: usize) -> Self {
       Self {
           n: n as u64,
           sums: [0; 4],
       }
   }
   fn push(&mut self, s: &CivScore) {
       self.sums[0] += s.structures;
       self.sums[1] += s.resources;
       self.sums[2] += s.population;
       self.sums[3] += s.technology;
   }
   fn row(self, policy: &'static str, scores: Vec<u64>) -> BenchRow {
       let [a, b, c, d] = self.sums;
       let n = self.n.max(1);
       // `total` = sum of the four per-field averages, so the breakdown
       // always sums EXACTLY to BenchRow::avg().
       BenchRow {
           policy,
           scores,
           breakdown: CivScore {
               structures: a / n,
               resources: b / n,
               population: c / n,
               technology: d / n,
               // M21: the 200-tick benchmark episodes never score the Age V
               // space program; keep the four tracked columns consistent.
               space_program: 0,
               rocket_readiness_pct: 0,
               total: a / n + b / n + c / n + d / n,
           },
       }
   }
}

/// Random legal policy: uniform pick among unmasked macros (seeded rng).
pub struct RandomAgent {
   rng: SmallRng,
}

impl RandomAgent {
   pub fn new(seed: u64) -> Self {
       Self {
           rng: SmallRng::seed_from_u64(seed ^ 0xA1D0_0000_0000_0001),
       }
   }
   pub fn decide(&mut self, colony: &mut Colony, _t: u64) -> GameAction {
       let mask = legal_mask(colony);
       let legal: Vec<usize> = (0..ACT_DIM).filter(|&i| mask[i]).collect();
       if legal.is_empty() {
           return GameAction::Wait;
       }
       MacroAction::ALL[legal[self.rng.random_range(0..legal.len())]].to_game_action()
   }
}

/// 5 seeds x 1,200 ticks: Random Legal vs Optimal Strategy vs Learned AI.
/// Every CivScore field is averaged over ALL seeds (not just the last), so
/// the printed breakdown columns sum exactly to each row's `Avg`.
pub fn benchmark(seeds: &[u64], ticks: u64, learned: &Policy) -> Vec<BenchRow> {
   // Random legal policy.
   let mut random_scores = Vec::new();
   let mut random_acc = BenchAcc::new(seeds.len());
   for &seed in seeds {
       let mut agent = RandomAgent::new(seed);
       let (score, bd) = run_episode(seed, ticks, |c, t| agent.decide(c, t));
       random_scores.push(score);
       random_acc.push(&bd);
   }
   // Optimal strategy.
   let mut opt_scores = Vec::new();
   let mut opt_acc = BenchAcc::new(seeds.len());
   for &seed in seeds {
       let (score, bd) = run_episode(seed, ticks, |c, _t| {
           crate::ai::strategy::OptimalAgent::decide(c)
       });
       opt_scores.push(score);
       opt_acc.push(&bd);
   }
   // Learned AI (greedy under the mask â the exact live Sim policy).
   let mut ai_scores = Vec::new();
   let mut ai_acc = BenchAcc::new(seeds.len());
   for &seed in seeds {
       let (score, bd) = run_episode(seed, ticks, greedy_decider(learned));
       ai_scores.push(score);
       ai_acc.push(&bd);
   }
   vec![
       random_acc.row("Random Legal", random_scores),
       opt_acc.row("Optimal Strategy", opt_scores),
       ai_acc.row("Learned AI", ai_scores),
   ]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn mlp_forward_shapes_and_finiteness() {
       let mut rng = SmallRng::seed_from_u64(7);
       let p = Policy::random(&mut rng);
       assert_eq!(p.w1.len(), HIDDEN);
       assert_eq!(p.w1[0].len(), OBS_DIM);
       assert_eq!(p.w2.len(), ACT_DIM);
       assert_eq!(p.w2[0].len(), HIDDEN);
       let obs = observe(&Colony::new(11));
       assert_eq!(obs.len(), OBS_DIM);
       assert!(obs.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
       let logits = p.forward(&obs);
       assert_eq!(logits.len(), ACT_DIM);
       assert!(logits.iter().all(|v| v.is_finite()));
       // Param round-trip.
       let q = Policy::from_params(&p.to_params());
       assert_eq!(q.forward(&obs), logits);
   }

   #[test]
   fn legal_mask_boot_state() {
       let c = Colony::new(11);
       let m = legal_mask(&c);
       // Zero-scratch boot: ONLY Wait is legal (bots must mine first).
       assert!(m[MacroAction::Wait as usize]);
       assert!(!m[MacroAction::RecruitMiner as usize]); // no Planks
       assert!(!m[MacroAction::BuildSawmill as usize]); // no Wood
       // Wood flows in => Sawmill (4 Wood) becomes legal.
       let mut c2 = Colony::new(11);
       c2.stockpile.add(Resource::Wood, 4);
       assert!(legal_mask(&c2)[MacroAction::BuildSawmill as usize]);
       // Planks flow in => Workshop + early recruits become legal.
       c2.stockpile.add(Resource::Planks, 6);
       let m2 = legal_mask(&c2);
       assert!(m2[MacroAction::BuildWorkshop as usize]);
       assert!(m2[MacroAction::RecruitMiner as usize]);
       assert!(!m2[MacroAction::RecruitResearcher as usize]); // no StoneBrick
   }

   #[test]
   fn surface_macro_gating() {
       let mut c = Colony::new(11);
       // Road gated purely on 1 StoneBrick.
       assert!(!legal_mask(&c)[MacroAction::BuildRoad as usize]);
       c.stockpile.add(Resource::StoneBrick, 1);
       assert!(legal_mask(&c)[MacroAction::BuildRoad as usize]);
       // M15 P3: Charger gated by its 4 Planks + 4 StoneBrick cost.
       assert_eq!(
           Building::ChargingStation.cost(),
           vec![(Resource::Planks, 4), (Resource::StoneBrick, 4)]
       );
       assert!(!legal_mask(&c)[MacroAction::BuildChargingStation as usize]);
       c.stockpile.remove(Resource::StoneBrick, 999);
       c.stockpile.add(Resource::Planks, 4);
       c.stockpile.add(Resource::StoneBrick, 4);
       assert!(legal_mask(&c)[MacroAction::BuildChargingStation as usize]);
   }

   #[test]
   fn macro_actions_map_to_game_actions() {
       assert_eq!(MacroAction::Wait.to_game_action(), GameAction::Wait);
       assert_eq!(ACT_DIM, MacroAction::ALL.len());
       // M16 single-planet macro space: 24 obs / 17 actions.
       assert_eq!(OBS_DIM, 24);
       assert_eq!(ACT_DIM, 17);
       assert_eq!(
           MacroAction::BuildChargingStation.to_game_action(),
           GameAction::PlaceBuilding(Building::ChargingStation)
       );
       assert_eq!(
           MacroAction::BuildCityHub.to_game_action(),
           GameAction::PlaceBuilding(Building::CityHub)
       );
       assert_eq!(
           MacroAction::BuildRoad.to_game_action(),
           GameAction::PlaceRoad
       );
       assert_eq!(
           MacroAction::RecruitMiner.to_game_action(),
           GameAction::RecruitBot(BotKind::Miner)
       );
   }

   /// M15: BuildCityHub legality = below MAX_CITIES + affordable; the
   /// observation tracks CityHub count; stale-dimension models Err.
   #[test]
   fn city_hub_macro_and_stale_model_rejection() {
       let mut c = Colony::new(11);
       // Unaffordable at boot => masked.
       assert!(!legal_mask(&c)[MacroAction::BuildCityHub as usize]);
       c.stockpile.add(Resource::Planks, 10);
       c.stockpile.add(Resource::StoneBrick, 10);
       c.stockpile.add(Resource::IronIngot, 4);
       assert!(legal_mask(&c)[MacroAction::BuildCityHub as usize]);
       // Observation: CityHub count normalized by 5.
       let o = observe(&c);
       assert_eq!(o[22], 0.0);
       assert_eq!(o[23], 0.0);
       c.buildings.push(crate::sim::buildings::Placed {
           kind: Building::CityHub,
           tile: crate::voxel::TileCoord::new(crate::voxel::Face::PosY, 40, 40),
       });
       assert_eq!(observe(&c)[22], 1.0 / 5.0);
       // M15 P3: Charger count normalized by 5.
       c.buildings.push(crate::sim::buildings::Placed {
           kind: Building::ChargingStation,
           tile: crate::voxel::TileCoord::new(crate::voxel::Face::PosY, 41, 40),
       });
       assert_eq!(observe(&c)[23], 1.0 / 5.0);
       // Stale model (pre-M16 26x32x19 dims) => Err, never a panic.
       let stale = Policy {
           w1: vec![vec![0.0f32; 26]; HIDDEN],
           b1: vec![0.0; HIDDEN],
           w2: vec![vec![0.0f32; HIDDEN]; 19],
           b2: vec![0.0; 19],
       };
       let path = std::env::temp_dir().join("aether_ai_stale_test.json");
       stale.save(path.to_str().unwrap()).unwrap();
       assert!(Policy::load(path.to_str().unwrap()).is_err());
       assert!(Policy::load_checked(path.to_str().unwrap()).is_none());
       std::fs::remove_file(&path).ok();
   }

   #[test]
   fn episode_runs_and_scores_grow() {
       // Optimal strategy on the boot colony: score climbs over 200 ticks.
       let (s0, _) = run_episode(11, 1, |c, _t| {
           crate::ai::strategy::OptimalAgent::decide(c)
       });
       let (s200, bd) = run_episode(11, 200, |c, _t| {
           crate::ai::strategy::OptimalAgent::decide(c)
       });
       assert!(s200 > s0, "score did not grow: {s0} -> {s200}");
       assert!(bd.total == s200);
   }

   #[test]
   fn mini_training_converges_upward() {
       // 4 generations x 8 candidates x 2 threads x 150-tick episodes:
       // the best score must beat the first-generation mean.
       let report = train(1337, 4, 8, 3, 2, 150);
       assert_eq!(report.gens.len(), 4);
       let first_mean = report.gens[0].mean;
       for g in &report.gens {
           eprintln!(
               "gen {}: mean={} best={}",
               g.generation,
               crate::sim::score::commas(g.mean),
               crate::sim::score::commas(g.best)
           );
       }
       assert!(
           report.best_score > first_mean,
           "no learning: best {} <= gen0 mean {first_mean}",
           report.best_score
       );
       // Hall-of-Fame elitism: the all-time best is never below the
       // generation-0 mean, and later-generation elites trend at least
       // as high as generation 0's best on the SAME (CRN) evaluation.
       assert!(report.best_score >= report.gens[3].best);
       assert!(report.best_score >= first_mean);
   }

   #[test]
   fn macro_names_and_zeros_roundtrip() {
       for (i, m) in MacroAction::ALL.iter().enumerate() {
           assert!(!m.name().is_empty());
           assert_eq!(i, *m as usize);
       }
       let z = Policy::zeros();
       let q = Policy::from_params(&z.to_params());
       assert_eq!(q.b2, vec![0.0; ACT_DIM]);
       assert!(z.forward(&[0.0; OBS_DIM]).iter().all(|v| *v == 0.0));
   }

   #[test]
   fn policy_json_roundtrip() {
       let mut rng = SmallRng::seed_from_u64(3);
       let p = Policy::random(&mut rng);
       let path = std::env::temp_dir().join("aether_ai_test.json");
       p.save(path.to_str().unwrap()).unwrap();
       let q = Policy::load(path.to_str().unwrap()).expect("load");
       assert_eq!(q.w1, p.w1);
       assert_eq!(q.b2, p.b2);
       std::fs::remove_file(&path).ok();
   }

   #[test]
   fn benchmark_breakdown_columns_sum_to_avg() {
       // Every field of the averaged breakdown must sum EXACTLY to Avg.
       let seeds = [5u64, 6, 7];
       let rows = benchmark(&seeds, 200, &Policy::zeros());
       assert_eq!(rows.len(), 3);
       for row in &rows {
           assert_eq!(row.scores.len(), seeds.len());
           let bd = &row.breakdown;
           assert_eq!(
               row.avg(),
               bd.structures + bd.resources + bd.population + bd.technology,
               "{}: breakdown sum != Avg",
               row.policy
           );
           assert_eq!(bd.total, row.avg(), "{}: total != Avg", row.policy);
       }
       // Sanity: the Optimal strategy is at least as good as a zero-weight policy.
       let opt = rows.iter().find(|r| r.policy == "Optimal Strategy").unwrap();
       let zero = rows.iter().find(|r| r.policy == "Learned AI").unwrap();
       assert!(opt.avg() >= zero.avg());
   }
}