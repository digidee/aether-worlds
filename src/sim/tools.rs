//! M12 tool tiers & the Workshop. Bots auto-equip the highest crafted tier;
//! all four picks are Workshop recipes reachable from ZERO resources
//! (Wood -> Planks -> WoodPick -> ...). `TechTree` stays for spaceflight +
//! civ score only — no tech catch-22 blocks the pick progression.

use crate::sim::economy::Resource;
use crate::voxel::block::{
    Block, TIER_AETHER, TIER_HAND, TIER_IRON, TIER_STONE, TIER_UNMINABLE, TIER_WOOD,
};

pub const TIER0: u8 = TIER_HAND; // BareHands (starting tool)
pub const TIER1: u8 = TIER_WOOD; // WoodPick  (Workshop: 4 Planks)
pub const TIER2: u8 = TIER_STONE; // StonePick (Workshop: 4 StoneBrick + 2 Planks)
pub const TIER3: u8 = TIER_IRON; // IronPick  (Workshop: 4 IronIngot + 2 Planks)
pub const TIER4: u8 = TIER_AETHER; // AetherBore (Deep Core Boring: 6 IronIngot + 2 AetherCell)

pub fn tier_name(t: u8) -> &'static str {
    match t {
        TIER0 => "BareHands",
        TIER1 => "WoodPick",
        TIER2 => "StonePick",
        TIER3 => "IronPick",
        TIER4 => "AetherBore",
        _ => "???",
    }
}

/// M12: start with BARE HANDS (crafted = 0). Every pick tier is unlocked and
/// simply waits on Workshop materials; `effective()` = min(crafted, unlocked).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolInventory {
    pub crafted: u8,  // highest tier actually built
    pub unlocked: u8, // highest tier the Workshop can build
}

impl Default for ToolInventory {
    fn default() -> Self {
        Self {
            crafted: TIER0,
            unlocked: TIER3,
        }
    }
}

#[allow(dead_code)]
impl ToolInventory {
    /// Highest tier currently usable by bots.
    pub fn effective(&self) -> u8 {
        self.crafted.min(self.unlocked)
    }

    /// Can a bot with tool tier `t` mine block `b`? (Bedrock: never.)
    pub fn can_mine(t: u8, b: Block) -> bool {
        b.min_tool_tier() != TIER_UNMINABLE && t >= b.min_tool_tier()
    }

    pub fn can_mine_at_depth(t: u8, b: Block, depth: u8) -> bool {
        b.min_tool_tier_at_depth(depth) != TIER_UNMINABLE
            && t >= b.min_tool_tier_at_depth(depth)
    }

    /// Multi-tick mining effort for `tier` vs `block`: base hardness minus
    /// one tick per tier of tool overkill, floored at 1 tick.
    pub fn mining_duration(t: u8, b: Block) -> u8 {
        let base = b.mining_ticks();
        let req = b.min_tool_tier();
        base.saturating_sub(t.saturating_sub(req)).max(1)
    }

    pub fn mining_duration_at_depth(t: u8, b: Block, depth: u8) -> u8 {
        let base = b.mining_ticks();
        let req = b.min_tool_tier_at_depth(depth);
        base.saturating_sub(t.saturating_sub(req)).max(1)
    }

    /// Unlock through Tier 4 without lowering an existing higher cap.
    pub fn unlock_tier(&mut self, tier: u8) {
        self.unlocked = self.unlocked.max(tier.min(TIER4));
    }

    /// Workshop recipe for the NEXT tier (crafted+1 ..= unlocked); None when
    /// maxed out.
    pub fn next_recipe(&self) -> Option<(u8, Vec<(Resource, u32)>)> {
        let next = self.crafted + 1;
        if next > self.unlocked {
            return None;
        }
        Some((next, recipe_for(next)))
    }

    /// Craft `tier` if unlocked and above the current tier (caller deducts
    /// costs, then sets `crafted = tier`).
    pub fn craft(&mut self, tier: u8) -> bool {
        tier <= self.unlocked && tier > self.crafted
    }
}

/// Workshop recipes — strictly reachable refined ingredients at craft time.
pub fn recipe_for(tier: u8) -> Vec<(Resource, u32)> {
    match tier {
        TIER1 => vec![(Resource::Planks, 4)],
        TIER2 => vec![(Resource::StoneBrick, 4), (Resource::Planks, 2)],
        TIER3 => vec![(Resource::IronIngot, 4), (Resource::Planks, 2)],
        TIER4 => vec![(Resource::IronIngot, 6), (Resource::AetherCell, 2)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_gating_barehands_to_ironpick() {
        // Bare hands mine Wood only.
        assert!(ToolInventory::can_mine(TIER0, Block::Wood));
        assert!(!ToolInventory::can_mine(TIER0, Block::Stone));
        assert!(!ToolInventory::can_mine(TIER0, Block::IronOre));
        // WoodPick mines Stone, not iron.
        assert!(ToolInventory::can_mine(TIER1, Block::Stone));
        assert!(!ToolInventory::can_mine(TIER1, Block::IronOre));
        // StonePick mines IronOre, not aether.
        assert!(ToolInventory::can_mine(TIER2, Block::IronOre));
        assert!(!ToolInventory::can_mine(TIER2, Block::AetherCore));
        // IronPick mines AetherCore; nobody mines Bedrock.
        assert!(ToolInventory::can_mine(TIER3, Block::AetherCore));
        assert!(!ToolInventory::can_mine(TIER3, Block::Bedrock));
    }

    #[test]
    fn starting_tool_is_bare_hands() {
        let inv = ToolInventory::default();
        assert_eq!(inv.crafted, TIER0);
        assert_eq!(inv.unlocked, TIER3);
        assert_eq!(inv.effective(), TIER0);
        // Workshop progression is unlocked from the start.
        let (tier, recipe) = inv.next_recipe().expect("T1 recipe");
        assert_eq!(tier, TIER1);
        assert_eq!(recipe, vec![(Resource::Planks, 4)]);
    }

    #[test]
    fn aether_bore_recipe_and_depth_gating() {
        assert_eq!(tier_name(TIER4), "AetherBore");
        assert_eq!(
            recipe_for(TIER4),
            vec![(Resource::IronIngot, 6), (Resource::AetherCell, 2)]
        );
        let mut inv = ToolInventory::default();
        assert_eq!(inv.unlocked, TIER3);
        inv.unlock_tier(TIER4);
        inv.unlock_tier(255);
        assert_eq!(inv.unlocked, TIER4);
        inv.crafted = TIER3;
        assert_eq!(inv.next_recipe(), Some((TIER4, recipe_for(TIER4))));
        assert!(inv.craft(TIER4));

        assert!(ToolInventory::can_mine_at_depth(TIER1, Block::Coal, 1));
        assert!(ToolInventory::can_mine_at_depth(TIER1, Block::CopperOre, 2));
        assert!(!ToolInventory::can_mine_at_depth(TIER1, Block::Quartz, 3));
        assert!(ToolInventory::can_mine_at_depth(TIER2, Block::Quartz, 4));
        assert!(!ToolInventory::can_mine_at_depth(TIER2, Block::TitaniumOre, 5));
        assert!(ToolInventory::can_mine_at_depth(TIER3, Block::Obsidian, 6));
        assert!(!ToolInventory::can_mine_at_depth(TIER3, Block::Uranium, 6));
        assert!(ToolInventory::can_mine_at_depth(TIER4, Block::Uranium, 6));
        assert!(ToolInventory::can_mine_at_depth(TIER4, Block::Coal, 3));
        assert!(ToolInventory::can_mine_at_depth(TIER3, Block::AetherCore, 0));
        assert!(!ToolInventory::can_mine_at_depth(TIER3, Block::AetherCore, 6));
        assert!(ToolInventory::can_mine_at_depth(TIER4, Block::AetherCore, 6));

        assert_eq!(ToolInventory::mining_duration_at_depth(TIER3, Block::AetherCore, 0), 11);
        assert_eq!(ToolInventory::mining_duration_at_depth(TIER3, Block::AetherCore, 6), 11);
        assert_eq!(ToolInventory::mining_duration_at_depth(TIER4, Block::AetherCore, 6), 11);
        assert_eq!(ToolInventory::mining_duration_at_depth(TIER4, Block::Uranium, 6), 14);
    }

    #[test]
    fn mining_duration_formula() {
        // Exact base hardness at the required tier.
        assert_eq!(ToolInventory::mining_duration(TIER0, Block::Wood), 2);
        assert_eq!(ToolInventory::mining_duration(TIER1, Block::Stone), 4);
        assert_eq!(ToolInventory::mining_duration(TIER2, Block::IronOre), 7);
        assert_eq!(ToolInventory::mining_duration(TIER3, Block::AetherCore), 11);
        // Overkill tools speed things up, floored at 1 tick.
        assert_eq!(ToolInventory::mining_duration(TIER3, Block::Wood), 1);
        assert_eq!(ToolInventory::mining_duration(TIER3, Block::Stone), 2);
        // Under-tier tools still take base time (never zero).
        assert_eq!(ToolInventory::mining_duration(TIER0, Block::Stone), 4);
    }

    #[test]
    fn workshop_progression_no_catch22() {
        let mut inv = ToolInventory::default();
        assert_eq!(inv.crafted, TIER0);
        // WoodPick: Planks only (Sawmill <- Wood <- bare hands).
        for (r, _) in recipe_for(TIER1) {
            assert_eq!(r, Resource::Planks);
        }
        // StonePick: StoneBrick + Planks (Stonecutter/Sawmill reachable).
        let r2 = recipe_for(TIER2);
        assert!(r2.contains(&(Resource::StoneBrick, 4)));
        assert!(r2.contains(&(Resource::Planks, 2)));
        // IronPick: IronIngot + Planks (Smelter reachable).
        let r3 = recipe_for(TIER3);
        assert!(r3.contains(&(Resource::IronIngot, 4)));
        assert!(r3.contains(&(Resource::Planks, 2)));
        // Sequential crafting works up to IronPick, then stops.
        assert!(inv.craft(TIER1));
        inv.crafted = TIER1;
        assert_eq!(inv.effective(), TIER1);
        assert!(inv.craft(TIER2));
        inv.crafted = TIER2;
        assert!(inv.craft(TIER3));
        inv.crafted = TIER3;
        assert!(inv.next_recipe().is_none());
    }
}