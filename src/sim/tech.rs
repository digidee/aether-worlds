//! Tech tree: 6 crisp single-planet mastery technologies — Metallurgy →
//! Logistics → BioEngineering → AetherPower → PlanetaryUnity → M21 Age V
//! capstone OrbitalRocketry (Launchpad & 4-stage Colony Starship program).
//! ResearchLabs generate Science; research is sequential (each node
//! requires its predecessor).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::sim::Colony;
use crate::sim::buildings::Building;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tech {
    Metallurgy,
    Logistics,
    BioEngineering,
    AetherPower,
    PlanetaryUnity,
    /// M21 Age V capstone: unlocks the Launchpad + the 4-stage Colony
    /// Starship assembly (stages are physical `BlueprintKind::RocketStage`
    /// builds stacked on the completed launchpad tile).
    OrbitalRocketry,
}

impl Tech {
    pub const ORDER: [Tech; 6] = [
        Tech::Metallurgy,
        Tech::Logistics,
        Tech::BioEngineering,
        Tech::AetherPower,
        Tech::PlanetaryUnity,
        Tech::OrbitalRocketry,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tech::Metallurgy => "Metallurgy",
            Tech::Logistics => "Logistics",
            Tech::BioEngineering => "Bio-Engineering",
            Tech::AetherPower => "Aether Power",
            Tech::PlanetaryUnity => "Planetary Unity",
            Tech::OrbitalRocketry => "Orbital Rocketry",
        }
    }

    /// Science cost to research (paced so Ages II-V each span distinct
    /// chapters and recruiting Researchers + building multiple Labs matters).
    pub fn cost(self) -> u32 {
        match self {
            Tech::Metallurgy => 60,
            Tech::Logistics => 180,
            Tech::BioEngineering => 360,
            Tech::AetherPower => 650,
            Tech::PlanetaryUnity => 1_100,
            Tech::OrbitalRocketry => 1_650,
        }
    }

    pub fn prereq(self) -> Option<Tech> {
        match self {
            Tech::Metallurgy => None,
            Tech::Logistics => Some(Tech::Metallurgy),
            Tech::BioEngineering => Some(Tech::Logistics),
            Tech::AetherPower => Some(Tech::BioEngineering),
            Tech::PlanetaryUnity => Some(Tech::AetherPower),
            Tech::OrbitalRocketry => Some(Tech::PlanetaryUnity),
        }
    }

    /// One-line ASCII description (HUD tech cards / Colony Overview).
    pub fn description(self) -> &'static str {
        match self {
            Tech::Metallurgy => "Advanced smelting & alloy mastery",
            Tech::Logistics => "Planetary highways, bridges & logistics",
            Tech::BioEngineering => "Enhanced bot evolution & energy resilience",
            Tech::AetherPower => "High-density Aether Cell energy systems",
            Tech::PlanetaryUnity => "Multi-city planetary civilization mastery",
            Tech::OrbitalRocketry => "Launchpad & 4-stage Colony Starship assembly",
        }
    }

    /// Other unlocks (buildings / recipes / boosts). The pick progression
    /// is Workshop-gated (no tech catch-22); tech drives mastery + score.
    pub fn unlocks(self) -> &'static [&'static str] {
        match self {
            Tech::Metallurgy => &["Workshop", "StoneBrick"],
            Tech::Logistics => &["Roads", "Bridges"],
            Tech::BioEngineering => &["Bot energy resilience"],
            Tech::AetherPower => &["AetherCell", "CrystalStorage"],
            Tech::PlanetaryUnity => &["Multi-city mastery"],
            Tech::OrbitalRocketry => &["Launchpad", "Colony Starship"],
        }
    }

    /// M21: the planetary AGE this technology belongs to (1 = boot,
    /// 2 = Stone & Highways, 3 = Iron & Satellites, 4 = Aether & Orbital
    /// Tech, 5 = Starship Program).
    #[allow(dead_code)] // Per-tech age mapping; `current_age` is the HUD surface.
    pub fn age(self) -> u8 {
        match self {
            Tech::Metallurgy => 2,
            Tech::Logistics | Tech::BioEngineering => 3,
            Tech::AetherPower | Tech::PlanetaryUnity => 4,
            Tech::OrbitalRocketry => 5,
        }
    }
}

/// M21: current planetary age of `colony` — (age, "N - Title"). Age 2+
/// requires the era tech RESEARCHED or its signature building BUILT;
/// Age V requires `OrbitalRocketry` researched.
pub fn current_age(colony: &Colony) -> (u8, &'static str) {
    let researched = |t: Tech| colony.tech.researched.contains(&t);
    let built = |k: Building| colony.buildings.iter().any(|b| b.kind == k);
    if researched(Tech::OrbitalRocketry) {
        return (5, "V - Starship Program");
    }
    if researched(Tech::AetherPower)
        || researched(Tech::PlanetaryUnity)
        || built(Building::AetherRefinery)
    {
        return (4, "IV - Aether & Orbital Tech");
    }
    if researched(Tech::Logistics) || researched(Tech::BioEngineering) || built(Building::Smelter)
    {
        return (3, "III - Iron & Satellites");
    }
    if researched(Tech::Metallurgy) || built(Building::Stonecutter) {
        return (2, "II - Stone & Highways");
    }
    (1, "I - Timber & Earthworks")
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TechTree {
    pub researched: Vec<Tech>,
    pub progress: u32, // science banked toward the next node
}

impl TechTree {
    /// Next researchable node: first non-researched whose prereq is done.
    pub fn next(&self) -> Option<Tech> {
        Tech::ORDER
            .iter()
            .copied()
            .find(|t| !self.researched.contains(t) && self.prereq_done(*t))
    }

    fn prereq_done(&self, t: Tech) -> bool {
        t.prereq().is_none_or(|p| self.researched.contains(&p))
    }

    /// Bank science; auto-researches while affordable (sequential order).
    /// Returns nodes completed this call.
    pub fn add_science(&mut self, n: u32) -> Vec<Tech> {
        self.progress += n;
        let mut done = Vec::new();
        while let Some(t) = self.next() {
            if self.progress >= t.cost() {
                self.progress -= t.cost();
                self.researched.push(t);
                done.push(t);
            } else {
                break;
            }
        }
        done
    }

    pub fn has_unlock(&self, needle: &str) -> bool {
        self.researched.iter().any(|&t| t.unlocks().contains(&needle))
    }

    /// Research-order integrity test helper.
    #[allow(dead_code)]
    pub fn map(&self) -> HashMap<Tech, bool> {
        Tech::ORDER
            .iter()
            .map(|&t| (t, self.researched.contains(&t)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_progression() {
        let mut tt = TechTree::default();
        assert_eq!(tt.next(), Some(Tech::Metallurgy));
        // Not enough science for anything.
        assert!(tt.add_science(Tech::Metallurgy.cost() - 1).is_empty());
        assert_eq!(tt.next(), Some(Tech::Metallurgy));
        let done = tt.add_science(1); // Metallurgy
        assert_eq!(done, vec![Tech::Metallurgy]);
        assert_eq!(tt.next(), Some(Tech::Logistics));
        // Logistics + BioEngineering overflow in one batch.
        let done = tt.add_science(Tech::Logistics.cost() + Tech::BioEngineering.cost());
        assert_eq!(done, vec![Tech::Logistics, Tech::BioEngineering]);
        assert_eq!(tt.next(), Some(Tech::AetherPower));
        tt.add_science(Tech::AetherPower.cost() + Tech::PlanetaryUnity.cost());
        assert_eq!(tt.researched.len(), 5);
        // M21: Age V capstone OrbitalRocketry completes the 6-tech ladder.
        assert_eq!(tt.next(), Some(Tech::OrbitalRocketry));
        let done = tt.add_science(Tech::OrbitalRocketry.cost());
        assert_eq!(done, vec![Tech::OrbitalRocketry]);
        assert_eq!(tt.researched.len(), 6);
        assert_eq!(tt.next(), None);
        assert!(tt.has_unlock("StoneBrick"));
        assert!(tt.has_unlock("AetherCell"));
        assert!(tt.has_unlock("Launchpad"));
        assert!(tt.has_unlock("Colony Starship"));
        // M21 age helper.
        assert_eq!(Tech::Metallurgy.age(), 2);
        assert_eq!(Tech::OrbitalRocketry.age(), 5);
    }

    #[test]
    fn prereq_gating() {
        let tt = TechTree::default();
        assert_eq!(tt.next(), Some(Tech::Metallurgy));
        let mut tt = TechTree::default();
        tt.researched.push(Tech::Metallurgy);
        assert_eq!(tt.next(), Some(Tech::Logistics));
        // Logistics blocked until Metallurgy.
        assert_eq!(Tech::Logistics.prereq(), Some(Tech::Metallurgy));
    }
}