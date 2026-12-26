//! Tech tree: Metallurgy → Logistics → BioEngineering → AetherPower →
//! PlanetaryUnity → OrbitalRocketry → DeepCoreBoring.
//! ResearchLabs generate Science; `add_science` follows the sequential path,
//! while `try_research` permits any valid node once its prereq is complete.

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
    DeepCoreBoring,
}

impl Tech {
    pub const ORDER: [Tech; 7] = [
        Tech::Metallurgy,
        Tech::Logistics,
        Tech::BioEngineering,
        Tech::AetherPower,
        Tech::PlanetaryUnity,
        Tech::OrbitalRocketry,
        Tech::DeepCoreBoring,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tech::Metallurgy => "Metallurgy",
            Tech::Logistics => "Logistics",
            Tech::BioEngineering => "Bio-Engineering",
            Tech::AetherPower => "Aether Power",
            Tech::PlanetaryUnity => "Planetary Unity",
            Tech::OrbitalRocketry => "Orbital Rocketry",
            Tech::DeepCoreBoring => "Deep Core Boring",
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
            Tech::DeepCoreBoring => 900,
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
            Tech::DeepCoreBoring => Some(Tech::AetherPower),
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
            Tech::DeepCoreBoring => "Tier 4 AetherBore drill & planetary core tunneling",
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
            Tech::DeepCoreBoring => &["AetherBore", "CoreTunnel"],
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
            Tech::DeepCoreBoring => 4,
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
        || researched(Tech::DeepCoreBoring)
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

    /// Research a specific node when it is new, its prereq is complete, and
    /// the science bank covers its cost.
    pub fn try_research(&mut self, tech: Tech) -> bool {
        if self.researched.contains(&tech) || !self.prereq_done(tech) {
            return false;
        }
        if self.progress < tech.cost() {
            return false;
        }
        self.progress -= tech.cost();
        self.researched.push(tech);
        true
    }

    /// Bank science; auto-researches while affordable (sequential order).
    /// Returns nodes completed this call.
    pub fn add_science(&mut self, n: u32) -> Vec<Tech> {
        self.progress += n;
        let mut done = Vec::new();
        while let Some(tech) = self.next() {
            if !self.try_research(tech) {
                break;
            }
            done.push(tech);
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
        // M21: Age V capstone OrbitalRocketry keeps the original path intact.
        assert_eq!(tt.next(), Some(Tech::OrbitalRocketry));
        let done = tt.add_science(Tech::OrbitalRocketry.cost());
        assert_eq!(done, vec![Tech::OrbitalRocketry]);
        assert_eq!(tt.researched.len(), 6);
        // Phase 1 deep mining follows OrbitalRocketry without reordering it.
        assert_eq!(Tech::ORDER[6], Tech::DeepCoreBoring);
        assert_eq!(Tech::DeepCoreBoring.name(), "Deep Core Boring");
        assert_eq!(Tech::DeepCoreBoring.cost(), 900);
        assert_eq!(Tech::OrbitalRocketry.cost(), 1_650);
        assert_eq!(Tech::DeepCoreBoring.description(), "Tier 4 AetherBore drill & planetary core tunneling");
        assert_eq!(Tech::DeepCoreBoring.unlocks(), &["AetherBore", "CoreTunnel"]);
        assert_eq!(tt.next(), Some(Tech::DeepCoreBoring));
        tt.progress = Tech::DeepCoreBoring.cost() - 1;
        assert!(!tt.try_research(Tech::DeepCoreBoring));
        tt.progress = Tech::DeepCoreBoring.cost();
        assert!(tt.try_research(Tech::DeepCoreBoring));
        assert_eq!(tt.researched.len(), 7);
        assert!(!tt.try_research(Tech::DeepCoreBoring));
        assert_eq!(tt.next(), None);
        assert!(tt.has_unlock("StoneBrick"));
        assert!(tt.has_unlock("AetherCell"));
        assert!(tt.has_unlock("Launchpad"));
        assert!(tt.has_unlock("Colony Starship"));
        assert!(tt.has_unlock("AetherBore"));
        assert!(tt.has_unlock("CoreTunnel"));
        // M21 age helper, including DeepCoreBoring's standalone age.
        assert_eq!(Tech::Metallurgy.age(), 2);
        assert_eq!(Tech::OrbitalRocketry.age(), 5);
        assert_eq!(Tech::DeepCoreBoring.age(), 4);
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

        // Deep Core Boring can bypass the later sequential nodes once AetherPower is done.
        let mut tt = TechTree {
            researched: vec![Tech::Metallurgy, Tech::Logistics, Tech::BioEngineering, Tech::AetherPower],
            progress: Tech::DeepCoreBoring.cost(),
        };
        assert_eq!(Tech::DeepCoreBoring.prereq(), Some(Tech::AetherPower));
        assert!(tt.try_research(Tech::DeepCoreBoring));
        assert_eq!(tt.progress, 0);
        assert!(tt.researched.contains(&Tech::DeepCoreBoring));

        let mut locked = TechTree {
            researched: Tech::ORDER[..4].to_vec(),
            progress: u32::MAX,
        };
        locked.researched.pop();
        assert!(!locked.try_research(Tech::DeepCoreBoring));
    }
}