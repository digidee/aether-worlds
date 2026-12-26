//! M12 Civilization Score: a clean, transparent, real-time evaluation of
//! the living colony computed from the live `Colony` — four crisp planetary
//! categories (structures / resources / population / technology), each a
//! plain weighted sum, plus a rolling score-history sampler (every
//! 10 ticks, capped at 240 points) for the HUD sparkline/trend.

use crate::sim::buildings::Building;
use crate::sim::economy::Resource;
use crate::sim::{Colony, Placed};

/// Score weights per building kind (structures category): road x10, ramp
/// x12, storage x25, early refiners x40, chargers x50, mid buildings x60,
/// heavy industry x80, AetherRefinery/ColonyCore x100, CityHub x160,
/// M21 orbital Launchpad x300.
pub fn structure_weight(b: Building) -> u64 {
    match b {
        Building::Road => 10,
        Building::Ramp => 12,
        Building::WoodStorage | Building::StoneStorage => 25,
        Building::Sawmill | Building::Stonecutter => 40,
        Building::ChargingStation => 50,
        Building::OreStorage | Building::Workshop | Building::ResearchLab => 60,
        Building::Smelter | Building::CrystalStorage => 80,
        Building::AetherRefinery => 100,
        Building::ColonyCore => 100,
        Building::CityHub => 160,
        Building::Launchpad => 300,
        Building::MineShaft => 90,
    }
}

/// Score weights per stockpiled resource (resources category): raw Wood/
/// Stone/Dirt x1, Planks x2, IronOre/AetherCrystal x3, StoneBrick x4,
/// IronIngot x8, AetherCell x50.
pub fn resource_weight(r: Resource) -> u64 {
    match r {
        Resource::Wood | Resource::Stone | Resource::Dirt => 1,
        Resource::Planks => 2,
        Resource::IronOre | Resource::AetherCrystal => 3,
        Resource::StoneBrick => 4,
        Resource::IronIngot => 8,
        Resource::AetherCell => 50,
    }
}

/// Full civilization score breakdown (all fields `u64`; `total` = sum).
/// M21: `space_program` is the Age V space-program credit (tech progress
/// toward OrbitalRocketry + starship stage milestones) and
/// `rocket_readiness_pct` (0..=100) is the monotonic launch-readiness
/// gauge the HUD/Pass B displays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CivScore {
    pub structures: u64,
    pub resources: u64,
    pub population: u64,
    pub technology: u64,
    pub space_program: u64,
    pub rocket_readiness_pct: u8,
    pub total: u64,
}

/// M21: space-program score + readiness (0..=100). MONOTONIC — every
/// single step toward launching increases both. Tech progress toward
/// `OrbitalRocketry` (`researched.len()` / 6) grants
/// `(tech_frac * 500).round()` pts (0..=500) + 0..=25% readiness. Stage
/// milestones then stack: launchpad site queued +300*frac (25%..35%);
/// stage 1 +1,500 (40%) + 500*stage2 progress; stage 2 +3,500 (60%)
/// plus 800*stage3 progress; stage 3 +6,500 (80%) + 1,200*stage4
/// progress; stage 4 +10,500 (100% READY); launched +18,000 (100%).
fn space_credit(colony: &Colony) -> (u64, u8) {
    let tech_frac = (colony.tech.researched.len() as f32 / 6.0).clamp(0.0, 1.0);
    let mut pts = (tech_frac * 500.0).round() as u64;
    let mut pct = (tech_frac * 25.0).round() as u8;
    match colony.starship_stage {
        0 => {
            // Launchpad site queued: +300 * progress_frac (25%..35%).
            if let Some((_, frac)) = colony.rocket_stage_in_progress() {
                pts += (300.0 * frac).round() as u64;
                pct += (10.0 * frac).round() as u8;
            }
        }
        1 => {
            pts += 1_500;
            pct += 15; // 25 + 15 = 40%
            if let Some((_, frac)) = colony.rocket_stage_in_progress() {
                pts += (500.0 * frac).round() as u64;
                pct += (20.0 * frac).round() as u8;
            }
        }
        2 => {
            pts += 3_500;
            pct += 35; // 25 + 35 = 60% (cumulative: 15 at stage 1 + 20 here)
            if let Some((_, frac)) = colony.rocket_stage_in_progress() {
                pts += (800.0 * frac).round() as u64;
                pct += (20.0 * frac).round() as u8;
            }
        }
        3 => {
            pts += 6_500;
            pct += 55; // 25 + 55 = 80% (cumulative: 15 + 20 + 20)
            if let Some((_, frac)) = colony.rocket_stage_in_progress() {
                pts += (1_200.0 * frac).round() as u64;
                pct += (20.0 * frac).round() as u8;
            }
        }
        4 => {
            pts += 10_500;
            pct += 75; // 25 + 75 = 100% READY (cumulative: 15+20+20+20)
        }
        _ => {
            // LAUNCHED.
            pts += 18_000;
            pct += 75; // 100% (capped).
        }
    }
    (pts, pct.min(100))
}

impl CivScore {
    pub fn compute(colony: &Colony) -> Self {
        let structures: u64 = colony
            .buildings
            .iter()
            .map(|b| structure_weight(b.kind))
            .sum();
        let stock: u64 = Resource::ALL
            .iter()
            .map(|&r| colony.stockpile.get(r) as u64 * resource_weight(r))
            .sum();
        let resources = stock + colony.mined_total as u64;
        let population =
            colony.bots.len() as u64 * 35 + colony.tools.effective() as u64 * 120;
        let technology =
            colony.tech.researched.len() as u64 * 250 + colony.tech.progress as u64 * 2;
        let (space_program, rocket_readiness_pct) = space_credit(colony);
        let dyson_score = colony.dyson_nodes as u64 * 150;
        let total = structures + resources + population + technology + space_program + dyson_score;
        Self {
            structures,
            resources,
            population,
            technology,
            space_program,
            rocket_readiness_pct,
            total,
        }
    }
}

/// Rolling civilization-score history: sampled every 10 sim ticks, capped at
/// 240 points (oldest dropped) — the HUD sparkline/trend buffer.
#[derive(Clone, Debug)]
pub struct ScoreHistory {
    pub history: Vec<u64>,
    pub population_history: Vec<u32>,
    pub explored_history: Vec<f32>,
    pub technology_history: Vec<u64>,
    pub industry_history: Vec<u32>,
    last_sample: u64,
}

impl Default for ScoreHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl ScoreHistory {
    pub fn new() -> Self {
        Self {
            history: Vec::new(),
            population_history: Vec::new(),
            explored_history: Vec::new(),
            technology_history: Vec::new(),
            industry_history: Vec::new(),
            last_sample: u64::MAX,
        }
    }

    /// Sample `score` at `tick` when >= 10 ticks elapsed since the last
    /// sample (the first call always samples). Returns true when sampled.
    pub fn sample(&mut self, score: u64, tick: u64) -> bool {
        if self.last_sample != u64::MAX && tick.saturating_sub(self.last_sample) < 10 {
            return false;
        }
        self.last_sample = tick;
        self.history.push(score);
        if self.history.len() > 240 {
            let excess = self.history.len() - 240;
            self.history.drain(..excess);
        }
        true
    }

    /// Latest sampled score (0 when nothing sampled yet).
    pub fn latest(&self) -> u64 {
        self.history.last().copied().unwrap_or(0)
    }

    /// Sample civilization and colony telemetry together on the score cadence.
    pub fn sample_colony(&mut self, score: &CivScore, colony: &Colony) -> bool {
        if !self.sample(score.total, colony.tick_count) {
            return false;
        }
        let industry = colony.stockpile.get(Resource::Planks)
            + colony.stockpile.get(Resource::StoneBrick)
            + colony.stockpile.get(Resource::IronIngot)
            + colony.stockpile.get(Resource::AetherCell) * 4;
        self.population_history.push(colony.bots.len() as u32);
        self.explored_history.push(colony.discovered_pct());
        self.technology_history.push(score.technology);
        self.industry_history.push(industry);
        let excess = self.population_history.len().saturating_sub(240);
        self.population_history.drain(..excess);
        let excess = self.explored_history.len().saturating_sub(240);
        self.explored_history.drain(..excess);
        let excess = self.technology_history.len().saturating_sub(240);
        self.technology_history.drain(..excess);
        let excess = self.industry_history.len().saturating_sub(240);
        self.industry_history.drain(..excess);
        true
    }
}

/// Convenience for HUD/app callers: compute + sample in one step.
pub fn score_and_sample(history: &mut ScoreHistory, colony: &Colony) -> CivScore {
    let s = CivScore::compute(colony);
    history.sample_colony(&s, colony);
    s
}

/// Thousands-separated formatting ("12,345") — rustc format strings have no
/// numeric grouping flag.
pub fn commas(n: u64) -> String {
    let s = n.to_string();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    for (i, &c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c as char);
    }
    out
}

/// Score delta from placing `kind` (used by action-feed labels/tests).
pub fn placed_score_delta(placed: &Placed) -> u64 {
    structure_weight(placed.kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::bot::{Bot, BotKind};
    use crate::sim::tech::Tech;
    use crate::voxel::TileCoord;

    fn boot() -> Colony {
        Colony::new(11)
    }

    #[test]
    fn every_category_increases_score_monotonically() {
        let mut c = boot();
        let base = CivScore::compute(&c);
        assert_eq!(
            base.total,
            base.structures
                + base.resources
                + base.population
                + base.technology
                + base.space_program
        );
        assert_eq!(base.space_program, 0);
        assert_eq!(base.rocket_readiness_pct, 0);

        // structures: placing a Smelter (+80).
        c.stockpile.add(Resource::StoneBrick, 8);
        c.stockpile.add(Resource::Planks, 4);
        let spot = crate::voxel::step_tile(c.core_tile, 2, 0);
        c.try_place(Building::Smelter, spot).unwrap();
        let s1 = CivScore::compute(&c);
        assert_eq!(s1.structures, base.structures + 80);
        // Net resources: +8 StoneBrick (+32) +4 Planks (+8) -8 StoneBrick
        // (-32) -4 Planks (-8) = 0 on top of the +80 structure score.
        assert_eq!(s1.total, base.total + 80);

        // resources: stockpiles + harvested nodes.
        c.stockpile.add(Resource::IronIngot, 3); // +24
        c.stockpile.add(Resource::AetherCell, 1); // +50
        c.mined_total += 7; // +7
        let s2 = CivScore::compute(&c);
        assert_eq!(s2.resources, s1.resources + 24 + 50 + 7);
        assert_eq!(s2.total, s1.total + 81);

        // population: a new bot (+35) + tool tier 2 from bare hands (+240).
        c.bots.push(Bot::spawn(
            c.next_bot_id,
            BotKind::Miner,
            c.core_tile,
            1,
            1,
            crate::sim::bot::BotGenome {
                speed: 1.0,
                mining_power: 1.0,
                strength: 1.0,
                longevity: 1.0,
                road_affinity: 0.5,
                roam_range: 1.0,
                ore_bias: 0.5,
                strain_hue: 0.0,
            },
            0,
        ));
        let s3 = CivScore::compute(&c);
        assert_eq!(s3.population, s2.population + 35);
        c.tools.crafted = 2;
        c.tools.unlocked = 2;
        let s4 = CivScore::compute(&c);
        assert_eq!(s4.population, s3.population + 240);
        // The bot was already counted in s3; s4 -> s3 is the tier hop only.
        assert_eq!(s4.total, s3.total + 240);

        // technology: Metallurgy researched (+250) + banked progress (+2/pt).
        // M21: researching a tech also raises the space-program tech
        // credit (+83 pts / +4% readiness at 1/6 techs).
        c.tech.add_science(Tech::Metallurgy.cost() + 10);
        let s5 = CivScore::compute(&c);
        assert_eq!(s5.technology, s4.technology + 250 + 20);
        let space_delta = s5.space_program - s4.space_program;
        assert!(space_delta > 0, "tech credit grew");
        assert_eq!(s5.total, s4.total + 270 + space_delta);

        // A CityHub (+160) closes out the monotonic growth check.
        c.stockpile.add(Resource::Planks, 6);
        c.stockpile.add(Resource::StoneBrick, 8);
        c.stockpile.add(Resource::IronIngot, 2);
        let spot = crate::voxel::step_tile(c.core_tile, 4, 0);
        c.try_place(Building::CityHub, spot).unwrap();
        let s7 = CivScore::compute(&c);
        assert_eq!(s7.structures, s5.structures + 160);
        assert_eq!(
            s7.total,
            s7.structures
                + s7.resources
                + s7.population
                + s7.technology
                + s7.space_program
        );
        assert!(s7.total > base.total);
    }

    #[test]
    fn score_history_samples_every_10_ticks_and_caps() {
        let c = boot();
        let mut h = ScoreHistory::new();
        // First call samples unconditionally.
        assert!(h.sample(CivScore::compute(&c).total, 0));
        assert_eq!(h.history.len(), 1);
        // Ticks 1..9 are too soon.
        for t in 1..10 {
            assert!(!h.sample(999, t), "sampled too early at {t}");
        }
        assert_eq!(h.history.len(), 1);
        // Tick 10 samples again.
        assert!(h.sample(1234, 10));
        assert_eq!(h.latest(), 1234);
        // Cap at 240 points (oldest dropped).
        for t in (11..3000).step_by(10) {
            h.sample(t, t);
        }
        assert_eq!(h.history.len(), 240);
        assert_eq!(h.latest(), 2991);
    }

    #[test]
    fn colony_history_samples_all_vectors_in_lockstep_and_caps() {
        let mut c = boot();
        let mut h = ScoreHistory::new();
        for t in (0..3000).step_by(10) {
            c.tick_count = t;
            c.stockpile.add(Resource::Planks, 1);
            c.stockpile.add(Resource::StoneBrick, 2);
            c.stockpile.add(Resource::IronIngot, 3);
            c.stockpile.add(Resource::AetherCell, 4);
            let s = score_and_sample(&mut h, &c);
            assert_eq!(h.history.len(), h.population_history.len());
            assert_eq!(h.history.len(), h.explored_history.len());
            assert_eq!(h.history.len(), h.technology_history.len());
            assert_eq!(h.history.len(), h.industry_history.len());
            assert_eq!(h.history.last(), Some(&s.total));
            assert_eq!(h.technology_history.last(), Some(&s.technology));
        }
        assert_eq!(h.history.len(), 240);
        assert_eq!(h.population_history.len(), 240);
        assert_eq!(h.explored_history.len(), 240);
        assert_eq!(h.technology_history.len(), 240);
        assert_eq!(h.industry_history.len(), 240);
        assert_eq!(h.industry_history.last(), Some(&(300 * 22)));
    }

    #[test]
    fn weights_match_spec() {
        assert_eq!(structure_weight(Building::Road), 10);
        assert_eq!(structure_weight(Building::Ramp), 12);
        assert_eq!(structure_weight(Building::WoodStorage), 25);
        assert_eq!(structure_weight(Building::StoneStorage), 25);
        assert_eq!(structure_weight(Building::Sawmill), 40);
        assert_eq!(structure_weight(Building::Stonecutter), 40);
        assert_eq!(structure_weight(Building::ChargingStation), 50);
        assert_eq!(structure_weight(Building::OreStorage), 60);
        assert_eq!(structure_weight(Building::Workshop), 60);
        assert_eq!(structure_weight(Building::ResearchLab), 60);
        assert_eq!(structure_weight(Building::Smelter), 80);
        assert_eq!(structure_weight(Building::CrystalStorage), 80);
        assert_eq!(structure_weight(Building::AetherRefinery), 100);
        assert_eq!(structure_weight(Building::ColonyCore), 100);
        assert_eq!(structure_weight(Building::CityHub), 160);
        assert_eq!(structure_weight(Building::Launchpad), 300);
        assert_eq!(resource_weight(Resource::Wood), 1);
        assert_eq!(resource_weight(Resource::Stone), 1);
        assert_eq!(resource_weight(Resource::Dirt), 1);
        assert_eq!(resource_weight(Resource::Planks), 2);
        assert_eq!(resource_weight(Resource::IronOre), 3);
        assert_eq!(resource_weight(Resource::AetherCrystal), 3);
        assert_eq!(resource_weight(Resource::StoneBrick), 4);
        assert_eq!(resource_weight(Resource::IronIngot), 8);
        assert_eq!(resource_weight(Resource::AetherCell), 50);
    }

    #[test]
    fn history_latest_and_placed_delta() {
        let mut h = ScoreHistory::new();
        assert_eq!(h.latest(), 0);
        for t in (0..250).step_by(10) {
            h.sample(100 + t, t);
        }
        assert_eq!(h.latest(), 100 + 240); // last sample at tick 240
        assert!(h.history.len() <= 240);
        let p = Placed {
            kind: Building::CityHub,
            tile: TileCoord::new(crate::voxel::Face::PosX, 1, 2),
        };
        assert_eq!(placed_score_delta(&p), 160);
    }
}