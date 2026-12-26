//! M12 economy: the clean 9-resource model (5 raw + 4 refined) + the colony
//! stockpile. True scratch bootstrap: `Stockpile::starter()` is EMPTY — the
//! colony must chop its first tree before anything else exists. M17 adds
//! `Dirt` (soil excavated by Cut/Fill earthworks & mountain tunnels).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::voxel::block::{TIER_AETHER, TIER_IRON, TIER_STONE, TIER_WOOD};

/// Every resource in the game: 5 RAW (harvested from surface voxels + M17
/// excavated Dirt) + 4 REFINED (produced by refining buildings).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Resource {
    // ---- Raw ----
    Wood,
    Stone,
    IronOre,
    AetherCrystal,
    /// M17: soil excavated by Cut earthworks (fills raise terrain back up).
    Dirt,
    // ---- Refined ----
    Planks,
    StoneBrick,
    IronIngot,
    AetherCell,
}

impl Resource {
    pub const ALL: [Resource; 9] = [
        Resource::Wood,
        Resource::Stone,
        Resource::IronOre,
        Resource::AetherCrystal,
        Resource::Dirt,
        Resource::Planks,
        Resource::StoneBrick,
        Resource::IronIngot,
        Resource::AetherCell,
    ];

    /// Concise ASCII label (HUD top bar / feed).
    pub fn name(self) -> &'static str {
        match self {
            Resource::Wood => "Wood",
            Resource::Stone => "Stone",
            Resource::IronOre => "IronOre",
            Resource::AetherCrystal => "Crystal",
            Resource::Dirt => "Dirt",
            Resource::Planks => "Planks",
            Resource::StoneBrick => "Bricks",
            Resource::IronIngot => "Ingots",
            Resource::AetherCell => "Aether",
        }
    }

    /// True for refined resources (produced, not harvested).
    #[allow(dead_code)] // HUD/spec surface; exercised by tests.
    pub fn is_refined(self) -> bool {
        matches!(
            self,
            Resource::Planks | Resource::StoneBrick | Resource::IronIngot | Resource::AetherCell
        )
    }
}

/// Excavated minerals tracked separately from the original nine resources.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DeepMineral {
    Coal,
    Copper,
    Quartz,
    Titanium,
    Obsidian,
    Uranium,
}

#[allow(dead_code)]
impl DeepMineral {
    pub const ALL: [DeepMineral; 6] = [
        DeepMineral::Coal,
        DeepMineral::Copper,
        DeepMineral::Quartz,
        DeepMineral::Titanium,
        DeepMineral::Obsidian,
        DeepMineral::Uranium,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DeepMineral::Coal => "Coal",
            DeepMineral::Copper => "Copper",
            DeepMineral::Quartz => "Quartz",
            DeepMineral::Titanium => "Titanium",
            DeepMineral::Obsidian => "Obsidian",
            DeepMineral::Uranium => "Uranium",
        }
    }

    pub fn tier(self) -> u8 {
        match self {
            DeepMineral::Coal | DeepMineral::Copper => TIER_WOOD,
            DeepMineral::Quartz => TIER_STONE,
            DeepMineral::Titanium | DeepMineral::Obsidian => TIER_IRON,
            DeepMineral::Uranium => TIER_AETHER,
        }
    }
}

/// Colony stockpile: resource -> amount. M12 starts at ZERO of everything.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Stockpile {
    pub counts: HashMap<Resource, u32>,
    #[serde(default)]
    pub deep_minerals: HashMap<DeepMineral, u32>,
}

#[allow(dead_code)]
impl Stockpile {
    /// M12 true scratch bootstrap: 0 of every resource.
    pub fn starter() -> Self {
        Self::default()
    }

    pub fn get(&self, r: Resource) -> u32 {
        self.counts.get(&r).copied().unwrap_or(0)
    }

    pub fn add(&mut self, r: Resource, n: u32) {
        *self.counts.entry(r).or_insert(0) += n;
    }

    pub fn remove(&mut self, r: Resource, n: u32) {
        if let Some(e) = self.counts.get_mut(&r) {
            *e = e.saturating_sub(n);
        }
    }

    pub fn has(&self, r: Resource, n: u32) -> bool {
        self.get(r) >= n
    }

    pub fn get_deep(&self, mineral: DeepMineral) -> u32 {
        self.deep_minerals.get(&mineral).copied().unwrap_or(0)
    }

    pub fn add_deep(&mut self, mineral: DeepMineral, n: u32) {
        *self.deep_minerals.entry(mineral).or_insert(0) += n;
    }

    pub fn remove_deep(&mut self, mineral: DeepMineral, n: u32) {
        if let Some(e) = self.deep_minerals.get_mut(&mineral) {
            *e = e.saturating_sub(n);
        }
    }

    pub fn has_deep(&self, mineral: DeepMineral, n: u32) -> bool {
        self.get_deep(mineral) >= n
    }

    pub fn total_deep(&self) -> u32 {
        self.deep_minerals.values().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_stockpile_is_scratch() {
        let s = Stockpile::starter();
        for r in Resource::ALL {
            assert_eq!(s.get(r), 0, "{} must start at 0", r.name());
        }
    }

    #[test]
    fn add_remove_has() {
        let mut s = Stockpile::starter();
        s.add(Resource::Wood, 10);
        assert_eq!(s.get(Resource::Wood), 10);
        assert!(s.has(Resource::Wood, 10));
        s.remove(Resource::Wood, 4);
        assert_eq!(s.get(Resource::Wood), 6);
        s.remove(Resource::Wood, 100); // saturating
        assert_eq!(s.get(Resource::Wood), 0);
    }

    #[test]
    fn labels_and_refined_split() {
        assert_eq!(Resource::ALL.len(), 9);
        assert_eq!(Resource::Wood.name(), "Wood");
        assert_eq!(Resource::AetherCrystal.name(), "Crystal");
        // M17: excavated soil.
        assert_eq!(Resource::Dirt.name(), "Dirt");
        assert!(!Resource::Wood.is_refined());
        assert!(!Resource::Dirt.is_refined());
        assert!(Resource::Planks.is_refined());
        assert!(Resource::AetherCell.is_refined());
    }

    #[test]
    fn deep_mineral_labels_and_tiers() {
        assert_eq!(DeepMineral::ALL.len(), 6);
        assert_eq!(DeepMineral::Coal.name(), "Coal");
        assert_eq!(DeepMineral::Copper.name(), "Copper");
        assert_eq!(DeepMineral::Quartz.name(), "Quartz");
        assert_eq!(DeepMineral::Titanium.name(), "Titanium");
        assert_eq!(DeepMineral::Obsidian.name(), "Obsidian");
        assert_eq!(DeepMineral::Uranium.name(), "Uranium");
        assert_eq!(DeepMineral::Coal.tier(), TIER_WOOD);
        assert_eq!(DeepMineral::Copper.tier(), TIER_WOOD);
        assert_eq!(DeepMineral::Quartz.tier(), TIER_STONE);
        assert_eq!(DeepMineral::Titanium.tier(), TIER_IRON);
        assert_eq!(DeepMineral::Obsidian.tier(), TIER_IRON);
        assert_eq!(DeepMineral::Uranium.tier(), TIER_AETHER);
    }

    #[test]
    fn deep_mineral_stockpile_operations() {
        let mut s = Stockpile::starter();
        for mineral in DeepMineral::ALL {
            assert_eq!(s.get_deep(mineral), 0);
        }
        s.add_deep(DeepMineral::Uranium, 10);
        assert_eq!(s.get_deep(DeepMineral::Uranium), 10);
        assert!(s.has_deep(DeepMineral::Uranium, 10));
        s.remove_deep(DeepMineral::Uranium, 4);
        assert_eq!(s.get_deep(DeepMineral::Uranium), 6);
        s.remove_deep(DeepMineral::Uranium, 100);
        assert_eq!(s.get_deep(DeepMineral::Uranium), 0);
        s.add_deep(DeepMineral::Coal, 3);
        s.add_deep(DeepMineral::Quartz, 5);
        assert_eq!(s.total_deep(), 8);
        assert_eq!(s.get(Resource::Wood), 0);
    }

    #[test]
    fn old_stockpile_save_gets_empty_deep_minerals() {
        let s: Stockpile = serde_json::from_str("{\"counts\":{}}").expect("old save");
        assert!(s.deep_minerals.is_empty());
    }
}