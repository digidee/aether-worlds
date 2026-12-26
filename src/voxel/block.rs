//! Voxel material enum + per-block properties (color, emissive, solidity,
//! required tool tier, yielded resource). Strata layout is enforced by gen.rs.

use crate::sim::economy::{DeepMineral, Resource};

/// M12 tool tiers (see sim/tools.rs): BareHands=0, WoodPick=1, StonePick=2,
/// IronPick=3, AetherBore=4. Each tier mines the resource one step above bare hands.
pub const TIER_HAND: u8 = 0;
pub const TIER_WOOD: u8 = 1;
pub const TIER_STONE: u8 = 2;
pub const TIER_IRON: u8 = 3;
pub const TIER_AETHER: u8 = 4;
/// Bedrock: unmineable by any tool.
pub const TIER_UNMINABLE: u8 = u8::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Block {
    Air = 0,
    Water = 1,
    // Surface / flora
    Grass = 2,
    Dirt = 3,
    Sand = 4,
    Snow = 5,
    Wood = 6,
    Leaves = 7,
    // Tier 1 (WoodPick)
    Stone = 8,
    Coal = 9,
    CopperOre = 10,
    // Tier 2 (StonePick)
    IronOre = 11,
    Quartz = 12,
    // Tier 3 (IronPick)
    TitaniumOre = 13,
    Obsidian = 14,
    Uranium = 15,
    AetherCore = 16,
    Bedrock = 17,
    // Milestone 2 planet-kind blocks
    Lava = 18, // Volcanic oceans: glowing molten surface
    Ice = 19,  // CryoIce frozen oceans + cryo terrain
}

#[allow(dead_code)]
impl Block {
    pub const COUNT: usize = 20;

    pub fn from_u8(v: u8) -> Block {
        assert!(v < Block::COUNT as u8, "block discriminant out of range");
        // SAFETY-free: exhaustive match on discriminant.
        match v {
            0 => Block::Air,
            1 => Block::Water,
            2 => Block::Grass,
            3 => Block::Dirt,
            4 => Block::Sand,
            5 => Block::Snow,
            6 => Block::Wood,
            7 => Block::Leaves,
            8 => Block::Stone,
            9 => Block::Coal,
            10 => Block::CopperOre,
            11 => Block::IronOre,
            12 => Block::Quartz,
            13 => Block::TitaniumOre,
            14 => Block::Obsidian,
            15 => Block::Uranium,
            16 => Block::AetherCore,
            17 => Block::Bedrock,
            18 => Block::Lava,
            _ => Block::Ice,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    /// Human-readable name (HUD inspect / feed labels).
    pub fn name(self) -> &'static str {
        match self {
            Block::Air => "Air",
            Block::Water => "Water",
            Block::Grass => "Grass",
            Block::Dirt => "Dirt",
            Block::Sand => "Sand",
            Block::Snow => "Snow",
            Block::Wood => "Wood",
            Block::Leaves => "Leaves",
            Block::Stone => "Stone",
            Block::Coal => "Coal",
            Block::CopperOre => "CopperOre",
            Block::IronOre => "IronOre",
            Block::Quartz => "Quartz",
            Block::TitaniumOre => "TitaniumOre",
            Block::Obsidian => "Obsidian",
            Block::Uranium => "Uranium",
            Block::AetherCore => "AetherCore",
            Block::Bedrock => "Bedrock",
            Block::Lava => "Lava",
            Block::Ice => "Ice",
        }
    }

    /// All blocks that count as "opaque" for face culling / AO (solid, non-water).
    pub fn opaque(self) -> bool {
        self.solid()
    }

    pub fn solid(self) -> bool {
        !matches!(self, Block::Air | Block::Water)
    }

    pub fn color(self) -> [f32; 3] {
        // M5 rich high-contrast palette: lush emerald grass, warm dirt,
        // golden-tan sand, crisp snow, deep slate stone, charcoal obsidian,
        // warm copper/iron + gold/cyan/emerald ore flecks.
        // M13: mineral terrain voxels are unmistakable full-block colors —
        // cool slate Stone, rich warm rust-iron IronOre, vivid glowing
        // cyan-turquoise AetherCore.
        match self {
            Block::Air => [0.0, 0.0, 0.0],
            Block::Water => [0.05, 0.32, 0.62], // deep sapphire
            Block::Grass => [0.14, 0.55, 0.18], // lush emerald/forest
            Block::Dirt => [0.44, 0.28, 0.16],  // rich warm brown
            Block::Sand => [0.87, 0.72, 0.42],  // golden tan
            Block::Snow => [0.95, 0.97, 1.0],   // crisp highland white
            Block::Wood => [0.40, 0.26, 0.13],
            Block::Leaves => [0.13, 0.42, 0.14],
            Block::Stone => [0.34, 0.37, 0.42], // cool slate grey
            Block::Coal => [0.10, 0.10, 0.12],  // charcoal
            Block::CopperOre => [0.85, 0.45, 0.18], // warm copper
            Block::IronOre => [0.58, 0.26, 0.12],  // rich warm rust-iron ore
            Block::Quartz => [0.80, 0.90, 0.98],   // pale cyan crystal
            Block::TitaniumOre => [0.40, 0.64, 0.80], // cyan steel
            Block::Obsidian => [0.13, 0.11, 0.16],   // dark charcoal
            Block::Uranium => [0.28, 0.95, 0.42],   // emerald glow
            Block::AetherCore => [0.12, 0.86, 0.96], // vivid glowing cyan-turquoise
            Block::Bedrock => [0.10, 0.10, 0.12],
            Block::Lava => [1.00, 0.42, 0.05], // HDR-ish molten glow
            Block::Ice => [0.68, 0.85, 0.98],
        }
    }

    /// Emissive strength baked per-vertex (0 = none). AetherCore glows
    /// hardest; IronOre catches a faint warm metallic sheen (M13).
    pub fn emissive(self) -> f32 {
        match self {
            Block::AetherCore => 0.65,
            Block::Lava => 2.2,
            Block::Uranium => 0.45,
            Block::Ice => 0.06,
            Block::Quartz => 0.15,
            Block::IronOre => 0.05,
            _ => 0.0,
        }
    }

    /// Movement speed (tiles/tick OFF-ROAD) — brutal penalties vs paved Road's
    /// `ROAD_SPEED` (3.00): grass/dirt 0.18 (16.7x slower), loose sand 0.10
    /// (30x), jagged rock/ore 0.06 (50x), snow/ice/obsidian 0.04 (75x).
    pub fn move_speed(self) -> f32 {
        match self {
            Block::Grass | Block::Dirt => 0.18,
            Block::Sand => 0.10,
            Block::Stone | Block::IronOre | Block::AetherCore => 0.06,
            Block::Snow | Block::Ice | Block::Obsidian | Block::Lava => 0.04,
            _ => 0.15,
        }
    }

    /// Off-road metabolic energy drain multiplier (vs 0.45x on paved Road):
    /// trudging off-road through mud, sand, rock or snow drains bot batteries
    /// 4x-8x faster than cruising on a paved highway!
    pub fn energy_drain_mult(self) -> f32 {
        match self {
            Block::Grass | Block::Dirt => 1.35,
            Block::Sand => 2.4,
            Block::Stone | Block::IronOre | Block::AetherCore => 3.0,
            Block::Snow | Block::Ice | Block::Obsidian | Block::Lava => 3.6,
            _ => 1.35,
        }
    }

    /// Required tool tier to mine (TIER_UNMINABLE = never).
    pub fn min_tool_tier(self) -> u8 {
        match self {
            Block::Air | Block::Water => TIER_UNMINABLE,
            // Bare-hands harvestables: flora + soft surface.
            Block::Wood | Block::Leaves | Block::Grass | Block::Dirt | Block::Sand | Block::Snow => {
                TIER_HAND
            }
            // WoodPick tier: upper crust rock + frozen/molten surfaces.
            Block::Stone | Block::Ice | Block::Lava | Block::Coal | Block::CopperOre => TIER_WOOD,
            // StonePick tier: deep iron and quartz veins.
            Block::IronOre | Block::Quartz => TIER_STONE,
            // IronPick tier: aether crystals, titanium and obsidian.
            Block::AetherCore | Block::TitaniumOre | Block::Obsidian => TIER_IRON,
            // AetherBore tier: core uranium veins.
            Block::Uranium => TIER_AETHER,
            Block::Bedrock => TIER_UNMINABLE,
        }
    }

    /// Base mining effort (ticks) for the node's resource hardness. Higher
    /// tool tiers reduce this (see `tools::mining_duration`).
    pub fn mining_ticks(self) -> u8 {
        match self {
            Block::Wood => 2,
            Block::Stone => 4,
            Block::IronOre => 7,
            Block::AetherCore => 11,
            Block::Coal | Block::CopperOre => 5,
            Block::Quartz => 8,
            Block::TitaniumOre | Block::Obsidian => 11,
            Block::Uranium => 14,
            _ => 2,
        }
    }

    pub fn min_tool_tier_at_depth(self, depth: u8) -> u8 {
        if depth >= 1 && matches!(self, Block::AetherCore | Block::Uranium) {
            TIER_AETHER
        } else {
            self.min_tool_tier()
        }
    }

    /// Raw resource yielded by a harvestable surface node (M12: exactly the
    /// 4 scattered node types; everything else yields nothing).
    pub fn yields(self) -> Option<Resource> {
        match self {
            Block::Wood => Some(Resource::Wood),
            Block::Stone => Some(Resource::Stone),
            Block::IronOre => Some(Resource::IronOre),
            Block::AetherCore => Some(Resource::AetherCrystal),
            _ => None, // Air, Water, Leaves, terrain, decorative ores, Bedrock
        }
    }

    /// Deep excavation yield, kept separate from surface `Resource` yields.
    pub fn deep_mineral(self) -> Option<DeepMineral> {
        match self {
            Block::Coal => Some(DeepMineral::Coal),
            Block::CopperOre => Some(DeepMineral::Copper),
            Block::Quartz => Some(DeepMineral::Quartz),
            Block::TitaniumOre => Some(DeepMineral::Titanium),
            Block::Obsidian => Some(DeepMineral::Obsidian),
            Block::Uranium => Some(DeepMineral::Uranium),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discriminants_roundtrip() {
        for v in 0..Block::COUNT as u8 {
            assert_eq!(Block::from_u8(v).as_u8(), v);
        }
    }

    #[test]
    fn tier_gating_values() {
        // Bare hands mine flora/soft surface only.
        assert_eq!(Block::Wood.min_tool_tier(), TIER_HAND);
        assert_eq!(Block::Grass.min_tool_tier(), TIER_HAND);
        assert_eq!(Block::Snow.min_tool_tier(), TIER_HAND);
        // WoodPick mines rock.
        assert_eq!(Block::Stone.min_tool_tier(), TIER_WOOD);
        assert_eq!(Block::Ice.min_tool_tier(), TIER_WOOD);
        // StonePick mines iron and quartz.
        assert_eq!(Block::IronOre.min_tool_tier(), TIER_STONE);
        assert_eq!(Block::Quartz.min_tool_tier(), TIER_STONE);
        // IronPick mines aether crystals, titanium and obsidian.
        assert_eq!(Block::AetherCore.min_tool_tier(), TIER_IRON);
        assert_eq!(Block::TitaniumOre.min_tool_tier(), TIER_IRON);
        assert_eq!(Block::Obsidian.min_tool_tier(), TIER_IRON);
        // AetherBore mines core uranium.
        assert_eq!(Block::Uranium.min_tool_tier(), TIER_AETHER);
        assert_eq!(Block::Bedrock.min_tool_tier(), TIER_UNMINABLE);
    }

    #[test]
    fn mining_effort_scales_with_hardness() {
        assert_eq!(Block::Wood.mining_ticks(), 2);
        assert_eq!(Block::Stone.mining_ticks(), 4);
        assert_eq!(Block::IronOre.mining_ticks(), 7);
        assert_eq!(Block::AetherCore.mining_ticks(), 11);
    }

    #[test]
    fn underground_tiers_and_deep_minerals() {
        assert_eq!(TIER_AETHER, 4);
        assert_eq!(Block::AetherCore.min_tool_tier(), TIER_IRON);
        assert_eq!(Block::AetherCore.min_tool_tier_at_depth(0), TIER_IRON);
        assert_eq!(Block::AetherCore.min_tool_tier_at_depth(1), TIER_AETHER);
        assert_eq!(Block::Uranium.min_tool_tier_at_depth(0), TIER_AETHER);
        assert_eq!(Block::Uranium.min_tool_tier_at_depth(6), TIER_AETHER);
        assert_eq!(Block::Stone.min_tool_tier_at_depth(6), TIER_WOOD);
        let cases = [
            (Block::Coal, DeepMineral::Coal),
            (Block::CopperOre, DeepMineral::Copper),
            (Block::Quartz, DeepMineral::Quartz),
            (Block::TitaniumOre, DeepMineral::Titanium),
            (Block::Obsidian, DeepMineral::Obsidian),
            (Block::Uranium, DeepMineral::Uranium),
        ];
        for (block, mineral) in cases {
            assert_eq!(block.deep_mineral(), Some(mineral));
        }
        assert_eq!(Block::Stone.deep_mineral(), None);
    }

    #[test]
    fn deep_mining_ticks_preserve_surface_hardness() {
        assert_eq!(Block::Wood.mining_ticks(), 2);
        assert_eq!(Block::Stone.mining_ticks(), 4);
        assert_eq!(Block::IronOre.mining_ticks(), 7);
        assert_eq!(Block::AetherCore.mining_ticks(), 11);
        assert_eq!(Block::Coal.mining_ticks(), 5);
        assert_eq!(Block::CopperOre.mining_ticks(), 5);
        assert_eq!(Block::Quartz.mining_ticks(), 8);
        assert_eq!(Block::TitaniumOre.mining_ticks(), 11);
        assert_eq!(Block::Obsidian.mining_ticks(), 11);
        assert_eq!(Block::Uranium.mining_ticks(), 14);
    }

    #[test]
    fn emissive_and_yields() {
        assert!(Block::AetherCore.emissive() > 0.4);
        assert!(Block::Uranium.emissive() > 0.0);
        assert!(Block::IronOre.emissive() > 0.0, "iron sheen");
        assert!(Block::Lava.emissive() > 0.5, "lava glows");
        assert_eq!(Block::Stone.emissive(), 0.0);
        // M13: mineral voxel colors are distinct from Sand/Dirt.
        assert_eq!(Block::Stone.color(), [0.34, 0.37, 0.42]);
        assert_eq!(Block::IronOre.color(), [0.58, 0.26, 0.12]);
        assert_eq!(Block::AetherCore.color(), [0.12, 0.86, 0.96]);
        assert_eq!(Block::AetherCore.emissive(), 0.65);
        // M12: only the 4 harvestable node types yield.
        assert_eq!(Block::Wood.yields(), Some(Resource::Wood));
        assert_eq!(Block::Stone.yields(), Some(Resource::Stone));
        assert_eq!(Block::IronOre.yields(), Some(Resource::IronOre));
        assert_eq!(Block::AetherCore.yields(), Some(Resource::AetherCrystal));
        assert_eq!(Block::Quartz.yields(), None);
        assert_eq!(Block::Bedrock.yields(), None);
        assert!(!Block::Water.solid());
        assert!(Block::Stone.solid() && Block::Stone.opaque());
        assert!(Block::Lava.solid() && Block::Ice.solid());
    }

    /// Drastic per-material off-road movement penalties & energy drain.
    #[test]
    fn move_speed_penalties_by_material() {
        assert_eq!(Block::Grass.move_speed(), 0.18);
        assert_eq!(Block::Dirt.move_speed(), 0.18);
        assert_eq!(Block::Sand.move_speed(), 0.10);
        assert_eq!(Block::Stone.move_speed(), 0.06);
        assert_eq!(Block::IronOre.move_speed(), 0.06);
        assert_eq!(Block::AetherCore.move_speed(), 0.06);
        assert_eq!(Block::Snow.move_speed(), 0.04);
        assert_eq!(Block::Ice.move_speed(), 0.04);
        assert_eq!(Block::Obsidian.move_speed(), 0.04);
        assert_eq!(Block::Lava.move_speed(), 0.04);
        assert_eq!(Block::Wood.move_speed(), 0.15); // fallback
        // Road is 3.00 tiles/tick: grass is 16.7x slower, snow 75x slower.
        assert!((3.00 / Block::Grass.move_speed() - 50.0 / 3.0).abs() < 1e-2);
        assert!((3.00 / Block::Snow.move_speed() - 75.0).abs() < 1e-3);
        assert!(Block::Snow.energy_drain_mult() > Block::Grass.energy_drain_mult());
    }
}