//! Guided colony quest ladder and persistent quest progress.
//!
//! Quest completion is earned once. The next unfinished rung is tracked on
//! `Colony`, rather than recomputed from the currently standing buildings, so
//! demolishing a structure cannot send the player backwards.

use super::Colony;
use super::buildings::Building;
use super::economy::Resource;
use super::tech::Tech;

/// One rung of the guided 10-step colony ladder.
#[derive(Clone, Debug, PartialEq, Eq)]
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

    fn complete() -> Self {
        Self::step(
            10,
            "Colony Mastery Complete!",
            "The whole 360° world is yours",
            "[x] All 10 quests complete".to_string(),
            true,
        )
    }
}

fn count(colony: &Colony, kind: Building) -> usize {
    colony.buildings.iter().filter(|b| b.kind == kind).count()
}

fn has_tech(colony: &Colony, tech: Tech) -> bool {
    colony.tech.researched.contains(&tech)
}

/// Advance the persistent cursor over rungs that are already complete.
/// Later rungs can be completed early; they are skipped once their predecessors
/// are earned as well.
pub fn advance(colony: &mut Colony) {
    let ladder = quest_ladder(colony);
    while let Some(quest) = ladder.get(colony.quest_step) {
        if !quest.done {
            break;
        }
        colony.quest_step += 1;
    }
}

/// Every rung of the ladder, with earned rungs kept complete in the overview.
pub fn all_quests(colony: &Colony) -> Vec<QuestInfo> {
    let mut ladder = quest_ladder(colony);
    let earned = colony.quest_step.min(ladder.len());
    for quest in ladder.iter_mut().take(earned) {
        quest.done = true;
    }
    ladder.into_iter().collect()
}

/// The player's current quest. Earned rungs never become unfinished again,
/// even if their building or resource requirement later disappears.
pub fn current_quest(colony: &Colony) -> QuestInfo {
    let ladder = quest_ladder(colony);
    let start = colony.quest_step.min(ladder.len());
    ladder
        .into_iter()
        .skip(start)
        .find(|quest| !quest.done)
        .unwrap_or_else(QuestInfo::complete)
}

fn quest_ladder(colony: &Colony) -> [QuestInfo; 10] {
    let n = |kind| count(colony, kind);
    let res = |resource| colony.stockpile.get(resource);
    let tool = colony.tools.effective();
    let flag = |ok| if ok { "[x]" } else { "[ ]" };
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
            "Age V Starship Program - deploy to a new planet!",
            format!(
                "Stage {}/4 | Launched {}",
                colony.starship_stage.min(4),
                flag(colony.starship_launched),
            ),
            colony.starship_launched,
        ),
    ]
}
