//! M16 P2 egui HUD: top bars (resources / tool / tech + [Overview (Tab)] /
//! speed / play modes + [Follow AI]), CITIES card (per-city fly-to + local
//! bot counts), Civ Score & AI Strategy card (gold score + breakdown
//! sparkline + Goal + Colony counts + milestones + color-coded clickable
//! action feed), bottom sculpt/build dock (context-aware brush controls +
//! rich build/recruit tooltips), the full Colony Overview dialog
//! (5 tabs: Buildings / Resources / Tech & Quests / Bots & Evolution /
//! Cities & World), controls pill, tooltip. Surface-only (no Slice
//! slider — no underground digging yet).

use egui::{Align, Color32, Pos2, RichText, Stroke, Vec2};

use crate::sim::Colony;
use crate::sim::dynasty_relic_desc;
use crate::sim::actions::{FeedEntry, FeedKind};
use crate::sim::bot::BotKind;
use crate::sim::buildings::{BlueprintKind, Building, rocket_stage_cost, rocket_stage_name};
use crate::sim::economy::Resource;
use crate::sim::insights;
use crate::sim::pathfinding::ROAD_SPEED;
use crate::sim::r#terraform::Brush;
use crate::sim::score;
use crate::sim::tech::Tech;
use crate::sim::tools::{recipe_for, tier_name};
use crate::voxel::block::Block;
use crate::voxel::{PlanetTheme, SEA_LEVEL, TileCoord, sphere_to_tile, step_tile, tile_normal};

/// Active sculpt / build tool (bottom dock). M17 P2 civil engineering:
/// Inspect, Cut / Fill / Tunnel (physical blueprint queueing), Demolish
/// (building or blueprint) + Build.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Inspect,
    Cut,
    Fill,
    Tunnel,
    Demolish,
    /// M20: point-to-point smart highway planner (pin start, click goal).
    Highway,
    Build(Building),
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Inspect => "Inspect",
            Tool::Cut => "Cut",
            Tool::Fill => "Fill",
            Tool::Tunnel => "Tunnel",
            Tool::Demolish => "Demolish",
            Tool::Highway => "Highway",
            Tool::Build(k) => k.name(),
        }
    }

    pub fn hotkey(self) -> &'static str {
        match self {
            Tool::Inspect => "1",
            Tool::Cut => "2",
            Tool::Fill => "3",
            Tool::Tunnel => "4",
            Tool::Demolish => "5",
            Tool::Highway => "6",
            Tool::Build(_) => "B",
        }
    }

    /// M17 P2 hover tooltip (verbatim spec strings).
    pub fn on_hover_text(self) -> &'static str {
        match self {
            Tool::Inspect => "Inspect [1]: select bots / buildings / tiles",
            Tool::Cut => "Cut [2]: FREE — dig hills down 1 layer (yields +1 Dirt or +1 Stone for Fill!)",
            Tool::Fill => "Fill [3]: Raise terrain 1 layer (costs 1 Dirt or Stone earned from Cut)",
            Tool::Tunnel => {
                "Tunnel [4]: Dig a flat mountain tunnel (requires WoodPick, yields +1 Stone)"
            }
            Tool::Demolish => "Demolish [5]: Remove a building or cancel a blueprint (full cost refund)",
            Tool::Highway => {
                "Highway [6]: Click start -> click destination to auto-plan roads/bridges/cuts (3.0x speed, 0.45x drain!)"
            }
            Tool::Build(_) => "",
        }
    }
}

/// Play modes: human manual play vs. the spectator AI mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PlayMode {
    #[default]
    Manual,
    SimOptimal,
}

impl PlayMode {
    pub fn label(self) -> &'static str {
        match self {
            PlayMode::Manual => "Manual",
            PlayMode::SimOptimal => "Optimal",
        }
    }
}

/// Buildable structures shown in the dock (M16 P2 progression order +
/// M15 CityHub + M15 P3 Charger + M21 Age V Launchpad; surface-only, no
/// MineLift).
pub const BUILD_ROW: [Building; 15] = [
    Building::WoodStorage,
    Building::Sawmill,
    Building::Workshop,
    Building::StoneStorage,
    Building::Stonecutter,
    Building::OreStorage,
    Building::Smelter,
    Building::CrystalStorage,
    Building::AetherRefinery,
    Building::ResearchLab,
    Building::ChargingStation,
    Building::CityHub,
    Building::Road,
    Building::Ramp,
    Building::Launchpad,
];

/// M16 P2 Colony Overview tab selector (6 clear buttons).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OverviewTab {
    #[default]
    Buildings,
    Resources,
    TechQuests,
    BotsEvo,
    CitiesWorld,
    /// M18: planetary Survival Insights (strongest bot abilities + facts).
    Insights,
    /// #1: colony metabolism — the energy / road-burn / breeding-eligibility
    /// loop made legible (per-bot burn multiplier + breed readiness + the
    /// road-hover burn-reduction preview lives in the Highway tool readout).
    Metabolism,
    /// Pass 3: dynasty relics and departed-planet history.
    Dynasty,
}

impl OverviewTab {
    pub fn label(self) -> &'static str {
        match self {
            OverviewTab::Buildings => "Buildings",
            OverviewTab::Resources => "Resources",
            OverviewTab::TechQuests => "Tech & Quests",
            OverviewTab::BotsEvo => "Bots & Evolution",
            OverviewTab::CitiesWorld => "Cities & World",
            OverviewTab::Insights => "Insights",
            OverviewTab::Metabolism => "Metabolism",
            OverviewTab::Dynasty => "Dynasty",
        }
    }
}

/// M18: refresh cadence of the Survival Insights snapshot (ticks). The heavy
/// 24,576-tile planet scan is cached separately by
/// `(seed, sculpt_epoch, network_sig)`; only the cheap O(bots) ranking is
/// throttled, and it is forced whenever the Insights tab is open.
pub const INSIGHTS_REFRESH_TICKS: u64 = 16;

/// M18 Survival Insights cache (see [`crate::sim::insights`]).
#[derive(Clone, Debug, Default)]
pub struct InsightsCache {
    /// Cached heavy planet scan (keyed by seed / sculpt epoch / known network).
    pub stats: Option<insights::WorldTerrainStats>,
    /// Cached light ranking + facts snapshot.
    pub insights: Option<insights::SurvivalInsights>,
    pub last_tick: u64,
    /// Discovery revision used to invalidate known-terrain snapshots.
    pub fog_epoch: u64,
}

impl InsightsCache {
    /// Refresh (terrain scan only when the key changed) and return the
    /// current snapshot. `force` = the Insights tab is on screen.
    pub fn ensure(&mut self, colony: &Colony, force: bool) -> Option<&insights::SurvivalInsights> {
        let network_sig = colony
            .road_decks
            .keys()
            .chain(colony.tunnels.keys())
            .filter(|tile| colony.is_tile_discovered(**tile))
            .count();
        let fresh = self.fog_epoch == colony.fog_epoch
            && self
                .stats
                .is_some_and(|s| s.key() == (colony.seed, colony.sculpt_epoch, network_sig));
        let stats_refreshed = !fresh;
        if stats_refreshed {
            self.stats = Some(insights::compute_world_terrain_stats(&colony.world, colony));
            self.fog_epoch = colony.fog_epoch;
        }
        let stale = self.insights.is_none()
            || stats_refreshed
            || colony.tick_count.saturating_sub(self.last_tick) >= INSIGHTS_REFRESH_TICKS;
        if (force || stale)
            && let Some(stats) = self.stats
        {
            self.insights = Some(insights::compute_survival_insights(colony, &stats));
            self.last_tick = colony.tick_count;
        }
        self.insights.as_ref()
    }
}

/// Feed colors: `[BUILD]` gold · `[BOT]` cyan · `[ROAD]` slate-blue ·
/// `[TECH]` violet.
fn feed_color(kind: FeedKind) -> Color32 {
    match kind {
        FeedKind::Build => Color32::from_rgb(255, 200, 90),
        FeedKind::Bot => Color32::from_rgb(80, 220, 255),
        FeedKind::Road => Color32::from_rgb(130, 150, 220),
        FeedKind::Tech => Color32::from_rgb(190, 130, 255),
    }
}

/// Evaluate a player-facing value only when its tile is known. Keeping the
/// read inside the callback makes it impossible for hidden terrain or
/// infrastructure to influence a HUD result indirectly.
fn discovered_value<T>(
    colony: &Colony,
    tile: TileCoord,
    read: impl FnOnce() -> T,
) -> Option<T> {
    colony.is_tile_discovered(tile).then(read)
}

/// Average off-road surface drain for a highway preview, excluding unknown
/// tiles before reading their surface. `None` means no known preview tile.
fn discovered_preview_drain(
    colony: &Colony,
    preview: &[(TileCoord, BlueprintKind)],
) -> Option<f32> {
    let mut sum = 0.0;
    let mut count = 0usize;
    for (tile, _) in preview {
        if !colony.is_tile_discovered(*tile) {
            continue;
        }
        sum += colony.world.surface_block(*tile).energy_drain_mult();
        count += 1;
    }
    (count > 0).then_some(sum / count as f32)
}

/// Can `kind` be placed on `tile` right now? (dry land, free, tech-gated,
/// affordable). `None` = valid.
pub fn build_check(colony: &Colony, kind: Building, tile: TileCoord) -> Option<String> {
    if !colony.is_tile_discovered(tile) {
        return Some("Unexplored".into());
    }
    let h = colony.world.height(tile);
    if kind != Building::Road && (h < SEA_LEVEL || colony.world.is_water(tile)) {
        return Some(format!("{} needs dry land", kind.name()));
    }
    if crate::sim::r#terraform::building_at(colony, tile).is_some() {
        return Some("Tile occupied".into());
    }
    // M15: satellite city limit (clear reason next to the dock).
    if kind == Building::CityHub && colony.city_hubs().len() >= crate::sim::MAX_CITIES {
        return Some(format!("Max {} cities", crate::sim::MAX_CITIES));
    }
    // M21: the orbital Launchpad needs Age V Orbital Rocketry and is
    // capped at ONE per planet.
    if kind == Building::Launchpad {
        if !colony.has_orbital_rocketry() {
            return Some("Needs Orbital Rocketry".into());
        }
        if colony.count_or_planned(Building::Launchpad) > 0 {
            return Some("Max 1 Launchpad".into());
        }
    }
    if let Some(g) = kind.tech_gate()
        && !colony.tech.researched.contains(&g)
    {
        return Some(format!("Needs {}", g.name()));
    }
    for (r, n) in kind.cost() {
        if colony.stockpile.get(r) < n {
            return Some(format!("{} {}/{} {}", r.name(), colony.stockpile.get(r), n, kind.name()));
        }
    }
    None
}

/// Sort key for the right-hand Bot Roster overview card.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BotSort {
    #[default]
    Score,
    Gen,
    Energy,
    Speed,
}

impl BotSort {
    pub fn label(self) -> &'static str {
        match self {
            BotSort::Score => "Score",
            BotSort::Gen => "Gen",
            BotSort::Energy => "Eng",
            BotSort::Speed => "Spd",
        }
    }
}

/// Equirectangular projection centered on `ColonyCore` (`+Y` = `(0.5, 0.5)`),
/// so the starting continent sits cleanly at the center of the minimap with
/// zero polar stretching while the entire 360-degree globe remains visible.
pub fn dir_to_map_uv(dir: glam::Vec3) -> (f32, f32) {
    let d = dir.normalize_or_zero();
    let lon = d.x.atan2(d.y); // -PI..=PI, 0 at +Y (capital)
    let lat = (-d.z).clamp(-1.0, 1.0).asin(); // -PI/2..=PI/2, 0 at +Y
    let u = (lon / std::f32::consts::TAU + 0.5).rem_euclid(1.0);
    let v = (0.5 - lat / std::f32::consts::PI).clamp(0.0, 1.0);
    (u, v)
}

/// Exact inverse of [`dir_to_map_uv`]: converts a minimap `(u, v)` in
/// `0..=1 x 0..=1` back to a unit surface normal on the 360-degree globe.
pub fn map_uv_to_dir(u: f32, v: f32) -> glam::Vec3 {
    let lon = (u.clamp(0.0, 1.0) - 0.5) * std::f32::consts::TAU;
    let lat = (0.5 - v.clamp(0.0, 1.0)) * std::f32::consts::PI;
    let c = lat.cos();
    glam::Vec3::new(c * lon.sin(), c * lon.cos(), -lat.sin()).normalize()
}

/// A known tile on the frontier of the currently known map. The caller still
/// checks the bot and target tiles separately before drawing a scout tether.
fn is_map_fog_frontier(colony: &Colony, tile: TileCoord) -> bool {
    colony.is_tile_discovered(tile)
        && [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|&(du, dv)| !colony.is_tile_discovered(step_tile(tile, du, dv)))
}

/// Cached 160x80 RGBA terrain texture for the bottom-right globe minimap.
/// Rebuilt only when `(seed, sculpt_epoch, planet theme)` changes (~0.3 ms)
/// so rendering the minimap costs a single textured quad per frame at
/// 144 FPS. M22: liquid + terrain palette follows the planet class.
#[derive(Default)]
pub struct MinimapCache {
    key: (u64, u64, u8, u64, bool),
    tex: Option<egui::TextureHandle>,
}

/// M22: minimap liquid (ocean / lava) colors per planet class —
/// `(coastal shelf, deep basin)`.
fn minimap_water(theme: PlanetTheme, coastal: bool) -> [u8; 3] {
    match theme {
        PlanetTheme::Terran => {
            if coastal { [30, 86, 122] } else { [18, 48, 84] }
        }
        PlanetTheme::Archipelago => {
            if coastal { [46, 178, 168] } else { [16, 96, 106] }
        }
        PlanetTheme::FrozenAlpine => {
            if coastal { [128, 168, 208] } else { [58, 92, 138] }
        }
        // Molten orange lava seas.
        PlanetTheme::VolcanicIron => {
            if coastal { [242, 128, 24] } else { [178, 56, 10] }
        }
        PlanetTheme::AetherDesert => {
            if coastal { [42, 158, 158] } else { [16, 88, 100] }
        }
    }
}

/// M22: minimap terrain colors per planet class for one surface block.
fn minimap_terrain(theme: PlanetTheme, surf: Block) -> [u8; 3] {
    match theme {
        PlanetTheme::Terran => match surf {
            Block::Sand => [146, 130, 92],
            Block::Grass | Block::Dirt => [54, 108, 66],
            Block::Wood => [38, 88, 48],
            Block::Stone => [96, 104, 114],
            Block::IronOre => [130, 92, 68],
            Block::AetherCore => [68, 152, 178],
            Block::Snow | Block::Ice => [168, 184, 202],
            _ => [84, 88, 96],
        },
        PlanetTheme::Archipelago => match surf {
            // Lush tropical islands + pale beaches.
            Block::Sand => [196, 182, 138],
            Block::Grass | Block::Dirt => [62, 148, 78],
            Block::Wood => [44, 116, 58],
            Block::Stone => [102, 112, 118],
            Block::IronOre => [136, 96, 70],
            Block::AetherCore => [70, 156, 180],
            _ => [88, 92, 100],
        },
        PlanetTheme::FrozenAlpine => match surf {
            // Bright ice-white highlands + cold blue-grey rock.
            Block::Sand => [172, 176, 180],
            Block::Grass | Block::Dirt => [86, 116, 104],
            Block::Wood => [56, 92, 78],
            Block::Stone => [88, 100, 122],
            Block::IronOre => [116, 96, 92],
            Block::AetherCore => [96, 158, 190],
            Block::Snow | Block::Ice => [214, 228, 242],
            _ => [92, 100, 116],
        },
        PlanetTheme::VolcanicIron => match surf {
            // Charcoal basalt + smoky rust + hot ore.
            Block::Sand => [74, 60, 48],
            Block::Grass | Block::Dirt => [52, 44, 38],
            Block::Wood => [60, 52, 40],
            Block::Stone => [58, 50, 48],
            Block::Obsidian => [34, 30, 38],
            Block::IronOre => [158, 92, 48],
            Block::AetherCore => [92, 148, 176],
            Block::Snow | Block::Ice => [120, 116, 120],
            _ => [48, 44, 46],
        },
        PlanetTheme::AetherDesert => match surf {
            // Warm golden dunes + sun-baked terracotta ridges.
            Block::Sand => [204, 162, 76],
            Block::Grass | Block::Dirt => [122, 128, 66],
            Block::Wood => [96, 110, 56],
            Block::Stone => [158, 92, 56],
            Block::IronOre => [168, 100, 56],
            Block::AetherCore => [86, 160, 178],
            Block::Snow | Block::Ice => [196, 190, 168],
            _ => [120, 96, 66],
        },
    }
}

const MINIMAP_MIST_RGB: [u8; 3] = [25, 38, 58];

/// Returns terrain colors only for tiles the colony has discovered. Unknown
/// tiles return before reading any world terrain data.
fn minimap_tile_color(colony: &Colony, tile: TileCoord) -> [u8; 3] {
    if !colony.is_tile_discovered(tile) {
        return MINIMAP_MIST_RGB;
    }

    let theme = colony.world.theme;
    let h = colony.world.height(tile);
    if colony.world.is_water(tile) {
        minimap_water(theme, h + 1 >= SEA_LEVEL)
    } else {
        let elev = ((h as i32 - SEA_LEVEL as i32).clamp(-2, 10)) as f32;
        let shade = (0.86 + elev * 0.032).clamp(0.75, 1.25);
        let base: [f32; 3] =
            minimap_terrain(theme, colony.world.surface_block(tile)).map(|c| c as f32);
        [
            (base[0] * shade).clamp(0.0, 255.0) as u8,
            (base[1] * shade).clamp(0.0, 255.0) as u8,
            (base[2] * shade).clamp(0.0, 255.0) as u8,
        ]
    }
}

impl MinimapCache {
    const W: usize = 160;
    const H: usize = 80;

    fn ensure(
        &mut self,
        ctx: &egui::Context,
        colony: &Colony,
        fog_enabled: bool,
    ) -> &egui::TextureHandle {
        let key = (
            colony.seed,
            colony.sculpt_epoch,
            colony.world.theme as u8,
            colony.fog_epoch,
            fog_enabled,
        );
        if self.tex.is_none() || self.key != key {
            let mut rgba = vec![0u8; Self::W * Self::H * 4];
            for py in 0..Self::H {
                let v = (py as f32 + 0.5) / Self::H as f32;
                for px in 0..Self::W {
                    let u = (px as f32 + 0.5) / Self::W as f32;
                    let tile = sphere_to_tile(map_uv_to_dir(u, v));
                    let rgb = minimap_tile_color(colony, tile);
                    let idx = (py * Self::W + px) * 4;
                    rgba[idx] = rgb[0];
                    rgba[idx + 1] = rgb[1];
                    rgba[idx + 2] = rgb[2];
                    rgba[idx + 3] = 255;
                }
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([Self::W, Self::H], &rgba);
            self.tex = Some(ctx.load_texture(
                "globe_minimap_tex",
                img,
                egui::TextureOptions::LINEAR,
            ));
            self.key = key;
        }
        self.tex.as_ref().expect("minimap texture initialized")
    }
}

/// Planetary lighting mode. Orbit follows the simulation day/night cycle;
/// Day and Night are locked lighting modes for building and screenshots.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SunMode {
    #[default]
    Orbit,
    Day,
    Night,
}

impl SunMode {
    pub fn next(self) -> Self {
        match self {
            Self::Orbit => Self::Day,
            Self::Day => Self::Night,
            Self::Night => Self::Orbit,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Orbit => "Sun: Orbit",
            Self::Day => "Sun: Day",
            Self::Night => "Sun: Night",
        }
    }
}

pub struct HudState {
    pub speed: u32,
    pub last_speed: u32,
    /// Legacy lock used by older callers; SunMode is the authoritative mode.
    pub night: bool,
    pub sun_mode: SunMode,
    pub fog_of_war: bool,
    pub tunnel_cutaway: bool,
    pub follow_bot_id: Option<u32>,
    pub muted: bool,
    pub volume: f32,
    pub tool: Tool,
    pub brush: Brush,
    /// Red-ghost reason shown next to the dock ("Need 4 Stone", ...).
    pub build_reason: Option<String>,
    /// M16 P2: the full Colony Overview dialog (Tab hotkey / top bar).
    pub overview_open: bool,
    /// M16 P2: active tab inside the Colony Overview dialog.
    pub overview_tab: OverviewTab,
    /// M16 P2: cycles through built instances when clicking [Locate].
    pub locate_building_idx: usize,
    /// App consumes + clears (New Seed request).
    pub new_planet: bool,
    /// M22: app consumes + clears — boot a fresh planet of this class
    /// (the compact Biome cycle button / destination selector).
    pub new_themed_planet: Option<PlanetTheme>,
    /// M22: chosen destination biome for Starship deployment
    /// (`None` = "Auto (New Biome)": deterministic fresh biome from seed).
    pub next_planet_theme: Option<PlanetTheme>,
    pub prev_stock: Vec<(Resource, u32)>,
    pub prev_tick: u64,
    /// Sim ticks per second at 1x speed (for +/s rates).
    pub tick_rate: f32,
    /// App consumes + clears (Home button -> glide back to the colony).
    pub home_request: bool,
    // ---- M10/M11 spectator + strategy visibility ----
    /// Play Mode selector (Manual / Optimal).
    pub play_mode: PlayMode,
    /// Latest Optimal planner explanation, shown above the action feed.
    pub optimal_thought: String,
    /// Rolling civ-score history (sampled every 10 ticks by the app).
    pub score_hist: score::ScoreHistory,
    /// [Follow AI] camera toggle (ON by default in spectator modes).
    pub follow_ai: bool,
    /// Color-coded action timeline (newest first, max 6; click = fly to).
    pub feed: Vec<FeedEntry>,
    /// App consumes + clears: jump the camera to a feed entry's tile.
    pub jump_request: Option<TileCoord>,
    /// App consumes + clears (Recruit Bot dock button).
    pub recruit_request: Option<BotKind>,
    // ---- M13 selection / inspection ----
    /// Building selected with the Inspect tool (golden ring + inspector).
    pub selected_building: Option<TileCoord>,
    /// Tile selected with the Inspect tool (compact tile inspector).
    pub selected_tile: Option<TileCoord>,
    // ---- M14 bot inspection ----
    /// Bot selected with the Inspect tool (id key; golden ring tracks its
    /// live tile + the Bot Inspector card shows its genome/lifespan).
    pub selected_bot: Option<u32>,
    // ---- M15 evolution lab & bot roster ----
    /// Evolution Lab window toggle (live trait chart + active strains).
    pub evo_graph_open: bool,
    /// M28 Evolution Lab controls consumed by the app.
    pub selection_pressure_request: Option<crate::sim::SelectionPressure>,
    pub splice_parent_a: Option<u32>,
    pub splice_parent_b: Option<u32>,
    pub splice_request: Option<(u32, u32)>,
    /// Right-hand Bot Roster overview panel toggle (expanded by default).
    pub roster_open: bool,
    /// Active sort column for the right-hand Bot Roster.
    pub roster_sort: BotSort,
    // ---- M18 planetary Survival Insights ----
    /// Cached planet scan + ability ranking / facts (see [`InsightsCache`]).
    pub insights_cache: InsightsCache,
    // ---- Bottom-right clickable 360-degree globe minimap ----
    /// Expanded by default; click [-] to collapse to a compact pill.
    pub minimap_open: bool,
    /// F2 full-screen map view; other HUD cards are hidden while active.
    pub minimap_fullscreen: bool,
    /// App consumes + clears: smoothly rotate globe camera to this direction.
    pub minimap_dir_request: Option<glam::Vec3>,
    /// Cached 160x80 terrain texture keyed by `(seed, sculpt_epoch)`.
    pub minimap_cache: MinimapCache,
    // ---- M19 Pass B: minimap resource overlays + god-game requests ----
    /// Minimap overlay: draw living-bot dots (default ON).
    pub map_show_bots: bool,
    /// Minimap overlay: draw ore nodes (IronOre copper / AetherCore cyan).
    pub map_show_ores: bool,
    /// Minimap overlay: draw forest (Wood) nodes as bright-green dots.
    pub map_show_forests: bool,
    /// App consumes + clears: `Some(Some(tile))` sets the Rally Banner,
    /// `Some(None)` clears it (minimap RMB / [Clear Rally]).
    pub rally_request: Option<Option<TileCoord>>,
    /// App consumes + clears: clone this bot id for 6 Planks.
    pub clone_bot_request: Option<u32>,
    /// App consumes + clears: LIFTOFF the fully assembled Colony Starship.
    pub launch_request: bool,
    // ---- M21 Pass B: starship stage build + mission complete modal ----
    /// App consumes + clears: queue the next Colony Starship stage
    /// (`GameAction::BuildRocketStage`, paid upfront).
    pub build_rocket_stage_request: bool,
    /// PLANET MASTERY — STARSHIP LAUNCHED! modal open (auto-opens ~3.2s
    /// after liftoff; re-openable via [Mission Summary / Deploy]).
    pub victory_modal_open: bool,
    /// Prevents the auto-modal re-opening after [Keep Exploring].
    pub victory_modal_shown: bool,
    /// App consumes + clears: boot a FRESH planet seeded by the champion
    /// crew (`Colony::new_with_seed_crew`).
    pub deploy_new_planet_request: bool,
    /// App consumes + clears: toggle favored species (triple breed weight).
    pub favor_species_request: Option<String>,
    /// App consumes + clears: save the colony to saves/colony_save.json.
    pub save_request: bool,
    /// App consumes + clears: load the saved colony.
    pub load_request: bool,
    // ---- M29 dynasty god powers, save slots and seed launcher ----
    pub active_god_power: Option<crate::sim::GodPower>,
    pub active_stamp: Option<crate::sim::actions::DistrictStamp>,
    pub logistics_overlay: bool,
    pub save_slots_open: bool,
    pub save_slot_request: Option<u8>,
    pub load_slot_request: Option<u8>,
    pub seed_input: String,
    pub load_seed_request: Option<u64>,
    /// App consumes + clears: rotate the planetary era (Era badge click).
    pub cycle_era_request: bool,
    // ---- M22 Pass B: F1 Cinema / Photo Mode ----
    /// F1 hides ALL HUD panels (bars / minimap / modals) so the player can
    /// admire the 360° planet, gliding bots, weather & liftoff unobstructed;
    /// a tiny corner pill stays visible ("Cinema Mode — F1 to show HUD").
    pub cinema_mode: bool,
    /// Phase 4: active voyage caption. When set, normal HUD panels are
    /// replaced by a single opaque cinema caption bar.
    pub voyage_caption: Option<String>,
    /// M37 transient discovery banner: text and remaining seconds.
    pub active_toast: Option<(String, f32)>,
    // ---- M20 manual highway planner + modular autonomy ----
    /// Pinned highway start tile (Tool::Highway; None = awaiting first click).
    pub highway_start: Option<TileCoord>,
    /// #1: live highway hover-preview tiles `(tile, kind)` mirrored from the
    /// app each frame so the HUD can show the predicted ROAD-BURN reduction
    /// (off-road drain x -> paved 0.45x) while the Highway tool is active.
    pub highway_preview: Vec<(TileCoord, BlueprintKind)>,
    /// M20: modular autonomy — auto building construction sites.
    pub auto_build: bool,
    /// M20: modular autonomy — auto roads / highways / earthworks.
    pub auto_roads: bool,
    /// M20: modular autonomy — auto bot recruitment.
    pub auto_recruit: bool,
    /// Phase 2: interactive 3D galaxy view and destination requests.
    pub galaxy_mode: bool,
    pub toggle_galaxy_request: bool,
    pub exit_galaxy_request: bool,
    pub zoom_to_planet_request: Option<usize>,
    pub select_galaxy_planet_request: Option<usize>,
    pub colonize_galaxy_planet_request: Option<usize>,
    pub travel_to_galaxy_planet_request: Option<usize>,
    pub build_dyson_node_request: bool,
    pub toggle_rivals_request: bool,
    pub sign_pact_request: Option<crate::render::galaxy::Faction>,
    pub annex_planet_request: Option<usize>,
    pub launch_observer_request: Option<usize>,
    pub launch_recon_satellite_request: bool,
    pub auto_observer_request: bool,
    pub auto_survey_galaxy: bool,
    /// Uncolonized planet currently being surveyed up close (no bots/buildings).
    pub inspecting_planet:
        Option<(String, PlanetTheme, crate::render::galaxy::Faction, bool)>,
    pub return_home_colony_request: bool,
    /// Track last viewport size so floating HUD windows auto-reflow to screen
    /// edges and fit the new height whenever the OS window is resized.
    pub last_hud_size: egui::Vec2,
    /// True on frames when the OS viewport resized, so windows smoothly snap
    /// via `current_pos` without calling `reset_areas()` (zero flicker).
    pub hud_reflow_frame: bool,
    /// User-resized window rects (all 4 edges / corners) keyed by window id.
    pub window_rects: std::collections::HashMap<egui::Id, egui::Rect>,
    /// Windows whose min corner moved from a Top/Left edge drag; their
    /// `current_pos(r.min)` is applied on the next frame without blocking
    /// normal title-bar dragging.
    pub resize_pos_dirty: std::collections::HashSet<egui::Id>,
}

/// Deterministic right-aligned two-column HUD geometry derived purely from the
/// viewport rect so windows never drift or overlap on 1280x720..4K screens.
struct RightHudLayout {
    top_y: f32,
    col1_x: f32,
    col1_w: f32,
    col2_x: f32,
    col2_w: f32,
    civ_total_h: f32,
    civ_scroll_max_h: f32,
    roster_y: f32,
    roster_total_h: f32,
    roster_scroll_max_h: f32,
    globe_y: f32,
    globe_h: f32,
}

impl RightHudLayout {
    fn compute(hud_rect: egui::Rect) -> Self {
        let gap = 8.0;
        let top_y = hud_rect.top() + 74.0;
        let bottom_y = (hud_rect.bottom() - 68.0).max(top_y + 380.0);
        let avail_h = (bottom_y - top_y).max(380.0);

        let col1_w = 304.0;
        let col1_outer = col1_w + 18.0;
        let col1_x = (hud_rect.right() - col1_outer - gap).max(hud_rect.left() + gap);

        let col2_w = 196.0;
        let col2_x = hud_rect.left() + gap;

        let globe_h = 156.0_f32.min((avail_h * 0.28).max(140.0));
        let globe_y = bottom_y - globe_h;

        let remaining_h = (globe_y - gap - top_y).max(200.0);
        let civ_outer_h = (remaining_h * 0.50).clamp(155.0, 560.0);
        let civ_total_h = (civ_outer_h - 44.0).max(110.0);
        let civ_scroll_max_h = (civ_outer_h - 136.0).max(52.0);

        let roster_y = top_y + civ_outer_h + gap;
        let roster_outer_h = (globe_y - gap - roster_y).max(110.0);
        let roster_total_h = (roster_outer_h - 56.0).max(56.0);
        let roster_scroll_max_h = (roster_outer_h - 148.0).max(28.0);

        Self {
            top_y,
            col1_x,
            col1_w,
            col2_x,
            col2_w,
            civ_total_h,
            civ_scroll_max_h,
            roster_y,
            roster_total_h,
            roster_scroll_max_h,
            globe_y,
            globe_h,
        }
    }
}

/// All 4 edges + 4 corners for custom window resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ResizeEdge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

fn apply_edge_drag(
    rect: egui::Rect,
    edge: ResizeEdge,
    delta: egui::Vec2,
    min_size: egui::Vec2,
    max_size: egui::Vec2,
    bounds: egui::Rect,
) -> egui::Rect {
    let mut out = rect;
    match edge {
        ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft => {
            let new_width = (rect.width() - delta.x).clamp(min_size.x, max_size.x);
            let min_x = (rect.max.x - new_width).max(bounds.min.x);
            let clamped_w = (rect.max.x - min_x).clamp(min_size.x, max_size.x);
            out.min.x = rect.max.x - clamped_w;
        }
        ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight => {
            let new_width = (rect.width() + delta.x).clamp(min_size.x, max_size.x);
            let max_x = (rect.min.x + new_width).min(bounds.max.x);
            let clamped_w = (max_x - rect.min.x).clamp(min_size.x, max_size.x);
            out.max.x = rect.min.x + clamped_w;
        }
        ResizeEdge::Top | ResizeEdge::Bottom => {}
    }
    match edge {
        ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight => {
            let new_height = (rect.height() - delta.y).clamp(min_size.y, max_size.y);
            let min_y = (rect.max.y - new_height).max(bounds.min.y);
            let clamped_h = (rect.max.y - min_y).clamp(min_size.y, max_size.y);
            out.min.y = rect.max.y - clamped_h;
        }
        ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight => {
            let new_height = (rect.height() + delta.y).clamp(min_size.y, max_size.y);
            let max_y = (rect.min.y + new_height).min(bounds.max.y);
            let clamped_h = (max_y - rect.min.y).clamp(min_size.y, max_size.y);
            out.max.y = rect.min.y + clamped_h;
        }
        ResizeEdge::Left | ResizeEdge::Right => {}
    }
    out
}

fn apply_custom_window_rect<'a>(
    mut win: egui::Window<'a>,
    id: egui::Id,
    st: &mut HudState,
    default_fixed_size: Option<egui::Vec2>,
) -> egui::Window<'a> {
    if !st.hud_reflow_frame
        && let Some(&r) = st.window_rects.get(&id)
    {
        win = win.fixed_size(r.size());
        if st.resize_pos_dirty.remove(&id) {
            win = win.current_pos(r.min);
        }
    } else if let Some(sz) = default_fixed_size {
        win = win.fixed_size(sz);
    }
    win
}

fn all_edge_resize_handles<R>(
    ctx: &egui::Context,
    id: egui::Id,
    resp: Option<&egui::InnerResponse<Option<R>>>,
    order: egui::Order,
    min_size: egui::Vec2,
    max_size: egui::Vec2,
    st: &mut HudState,
) {
    let Some(ir) = resp else { return };
    if ir.inner.is_none() {
        return;
    }
    let rect = ir.response.rect;
    let bounds = ctx.content_rect();
    let mut any_dragging = false;
    let painter = ctx.layer_painter(egui::LayerId::new(order, id.with("resize_highlight")));
    let stroke = egui::Stroke::new(2.0, Color32::from_rgb(90, 235, 255));
    for (edge, hit_rect, icon) in [
        (
            ResizeEdge::Left,
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x - 3.0, rect.min.y + 8.0),
                egui::pos2(rect.min.x + 3.0, rect.max.y - 8.0),
            ),
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            ResizeEdge::Right,
            egui::Rect::from_min_max(
                egui::pos2(rect.max.x - 3.0, rect.min.y + 8.0),
                egui::pos2(rect.max.x + 3.0, rect.max.y - 8.0),
            ),
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            ResizeEdge::Top,
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + 8.0, rect.min.y - 3.0),
                egui::pos2(rect.max.x - 8.0, rect.min.y + 3.0),
            ),
            egui::CursorIcon::ResizeVertical,
        ),
        (
            ResizeEdge::Bottom,
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + 8.0, rect.max.y - 3.0),
                egui::pos2(rect.max.x - 8.0, rect.max.y + 3.0),
            ),
            egui::CursorIcon::ResizeVertical,
        ),
        (
            ResizeEdge::TopLeft,
            egui::Rect::from_center_size(egui::pos2(rect.min.x, rect.min.y), egui::Vec2::splat(10.0)),
            egui::CursorIcon::ResizeNwSe,
        ),
        (
            ResizeEdge::TopRight,
            egui::Rect::from_center_size(egui::pos2(rect.max.x, rect.min.y), egui::Vec2::splat(10.0)),
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            ResizeEdge::BottomLeft,
            egui::Rect::from_center_size(egui::pos2(rect.min.x, rect.max.y), egui::Vec2::splat(10.0)),
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            ResizeEdge::BottomRight,
            egui::Rect::from_center_size(egui::pos2(rect.max.x, rect.max.y), egui::Vec2::splat(10.0)),
            egui::CursorIcon::ResizeNwSe,
        ),
    ] {
        if hit_rect.width() <= 0.5 || hit_rect.height() <= 0.5 {
            continue;
        }
        let handle_id = id.with(edge);
        let handle = egui::Area::new(handle_id)
            .fixed_pos(hit_rect.min)
            .order(order)
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.allocate_exact_size(hit_rect.size(), egui::Sense::drag()).1
            });
        let hresp = handle.inner;
        let active = hresp.dragged() || hresp.hovered();
        if hresp.dragged() {
            any_dragging = true;
            let new_rect = apply_edge_drag(rect, edge, hresp.drag_delta(), min_size, max_size, bounds);
            st.window_rects.insert(id, new_rect);
            if matches!(
                edge,
                ResizeEdge::Left
                    | ResizeEdge::Top
                    | ResizeEdge::TopLeft
                    | ResizeEdge::TopRight
                    | ResizeEdge::BottomLeft
            ) {
                st.resize_pos_dirty.insert(id);
            }
        }
        if active {
            ctx.output_mut(|o| o.cursor_icon = icon);
            match edge {
                ResizeEdge::Left => painter.line_segment(
                    [egui::pos2(rect.min.x, rect.min.y), egui::pos2(rect.min.x, rect.max.y)],
                    stroke,
                ),
                ResizeEdge::Right => painter.line_segment(
                    [egui::pos2(rect.max.x, rect.min.y), egui::pos2(rect.max.x, rect.max.y)],
                    stroke,
                ),
                ResizeEdge::Top => painter.line_segment(
                    [egui::pos2(rect.min.x, rect.min.y), egui::pos2(rect.max.x, rect.min.y)],
                    stroke,
                ),
                ResizeEdge::Bottom => painter.line_segment(
                    [egui::pos2(rect.min.x, rect.max.y), egui::pos2(rect.max.x, rect.max.y)],
                    stroke,
                ),
                ResizeEdge::TopLeft
                | ResizeEdge::TopRight
                | ResizeEdge::BottomLeft
                | ResizeEdge::BottomRight => {
                    painter.rect_stroke(hit_rect, 2.0, stroke, egui::StrokeKind::Outside)
                }
            };
        }
    }
    if !any_dragging
        && let Some(saved) = st.window_rects.get_mut(&id)
        && (saved.min - rect.min).length_sq() > 0.5
    {
        let size = saved.size();
        saved.min = rect.min;
        saved.max = rect.min + size;
    }
}

fn panel() -> egui::Frame {
    egui::Frame::default()
        .fill(Color32::from_rgba_unmultiplied(12, 16, 24, 214))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(90, 110, 140, 120)))
        .corner_radius(8.0)
        .inner_margin(8.0)
}

/// One top-bar row: `|` separators + labelled buttons/toggles.
fn bar_row(ui: &mut egui::Ui, row: impl FnOnce(&mut egui::Ui)) {
    egui::Panel::top("hud_top").frame(panel()).show(ui, |ui| {
        ui.horizontal(|ui| {
            row(ui);
        });
    });
}

fn sep(ui: &mut egui::Ui) {
    ui.label(RichText::new("|").color(Color32::from_rgb(90, 105, 125)));
}

const SPEED_MAX: u32 = 10;

/// Step simulation speed down by 1x, floored at 1x.
fn speed_step_down(current: u32) -> u32 {
    current.saturating_sub(1).clamp(1, SPEED_MAX)
}

/// Step simulation speed up by 1x, capped at 10x.
fn speed_step_up(current: u32) -> u32 {
    current.saturating_add(1).clamp(1, SPEED_MAX)
}

/// Colored toggle button (active = amber). Returns the raw egui Response
/// so callers can read `.clicked()` and hang hover tooltips on it.
fn toggle_btn(ui: &mut egui::Ui, active: bool, text: &str) -> egui::Response {
    if active {
        ui.add(
            egui::Button::new(RichText::new(text).color(Color32::from_rgb(10, 14, 22)).strong())
                .fill(Color32::from_rgb(110, 195, 255)),
        )
    } else {
        ui.add(egui::Button::new(RichText::new(text)))
    }
}

/// M22: HUD accent color per planet class (expedition badges / selectors).
fn theme_color(theme: PlanetTheme) -> Color32 {
    match theme {
        PlanetTheme::Terran => Color32::from_rgb(110, 235, 130),
        PlanetTheme::Archipelago => Color32::from_rgb(60, 215, 195),
        PlanetTheme::FrozenAlpine => Color32::from_rgb(150, 205, 255),
        PlanetTheme::VolcanicIron => Color32::from_rgb(255, 130, 50),
        PlanetTheme::AetherDesert => Color32::from_rgb(240, 190, 80),
    }
}

fn faction_color(faction: crate::render::galaxy::Faction) -> Color32 {
    let color = faction.color();
    Color32::from_rgb(
        (color[0] * 255.0) as u8,
        (color[1] * 255.0) as u8,
        (color[2] * 255.0) as u8,
    )
}

/// Phase 2: compact galaxy-only HUD. Surface cards and dock are intentionally
/// replaced so the real 3D star system remains visible.
fn galaxy_hud(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    system: &crate::render::galaxy::GalaxySystem,
    cam: &crate::render::galaxy::GalaxyCamera,
    orbit_cam: &crate::render::camera::OrbitCamera,
) {
    let selected_idx = cam.selected_planet;
    ctx.root_ui(|ui| {
        bar_row(ui, |ui| {
            if toggle_btn(ui, true, "[Galaxy]")
                .on_hover_text("Toggle 3D Galaxy View (G) or zoom out past orbit")
                .clicked()
            {
                st.toggle_galaxy_request = true;
            }
            ui.label(RichText::new(format!("{} System", system.star_name)).color(OV_CYAN));
            if toggle_btn(
                ui,
                system.rivals_enabled,
                if system.rivals_enabled {
                    "[Rivals: ON]"
                } else {
                    "[Rivals: OFF]"
                },
            )
            .clicked()
            {
                st.toggle_rivals_request = true;
            }
            let colonized_count = system.planets.iter().filter(|p| p.colonized).count();
            if colonized_count >= 1 {
                let surveyed_count = system.planets.iter().filter(|p| p.surveyed).count();
                ui.label(format!(
                    "Empire: {} World{} | Surveyed: {}/{}",
                    colonized_count,
                    if colonized_count == 1 { "" } else { "s" },
                    surveyed_count,
                    system.planets.len()
                ));
            }
        });
    });

    let banner = if colony.can_launch_starship() || colony.starship_launched {
        "STARSHIP READY -- Click a candidate planet to launch & colonize!  |  [G] Return".to_string()
    } else {
        format!(
            "GALAXY VIEW -- {} System  |  Click any planet to survey  |  [G] Return",
            system.star_name
        )
    };
    egui::Area::new(egui::Id::unique("galaxy_banner"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 56.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.label(RichText::new(banner).strong().color(OV_AMBER).size(12.5));
            });
        });

    egui::Area::new(egui::Id::unique("galaxy_roster"))
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(8.0, 56.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.set_width(230.0);
                ui.label(RichText::new("System Planets").strong().color(OV_CYAN));
                for (idx, planet) in system.planets.iter().enumerate() {
                    let biome_tag = if planet.surveyed {
                        planet.theme.short_tag()
                    } else {
                        "???"
                    };
                    let survey_tag = if planet.surveyed {
                        ""
                    } else if system.probe_en_route(idx).is_some() {
                        "[SCANNING]"
                    } else {
                        "[UNCHARTED]"
                    };
                    let rival = system.rivals_enabled
                        && matches!(
                            planet.owner,
                            crate::render::galaxy::Faction::Solaris
                                | crate::render::galaxy::Faction::Vesper
                        );
                    let marker = if planet.is_current {
                        "[CURRENT]"
                    } else if planet.colonized {
                        "[COLONIZED]"
                    } else {
                        "[CANDIDATE]"
                    };
                    let faction_tag = if rival {
                        format!("[{}]", planet.owner.short_tag())
                    } else {
                        String::new()
                    };
                    let selected = selected_idx == Some(idx);
                    let row = format!(
                        "{} {} {} {} {} {}",
                        planet.name,
                        biome_tag,
                        marker,
                        survey_tag,
                        faction_tag,
                        if selected { ">" } else { "" }
                    );
                    if ui
                        .button(
                            RichText::new(row)
                                .color(if rival {
                                    faction_color(planet.owner)
                                } else {
                                    theme_color(planet.theme)
                                })
                                .size(10.5),
                        )
                        .clicked()
                    {
                        st.select_galaxy_planet_request = Some(idx);
                    }
                }
                if !system.probes.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("ACTIVE PROBES").color(OV_CYAN).size(10.5));
                    for probe in &system.probes {
                        if let Some(planet) = system.planets.get(probe.to_idx) {
                            let frac = (probe.elapsed / probe.duration.max(0.1)).clamp(0.0, 1.0);
                            let eta = (probe.duration - probe.elapsed).max(0.0);
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .fill(OV_CYAN)
                                    .desired_height(10.0)
                                    .text(format!(
                                        "{} {:.0}% ({:.0}s)",
                                        planet.name,
                                        frac * 100.0,
                                        eta
                                    )),
                            );
                        }
                    }
                }
                let auto_observer_enabled = system.nearest_uncharted_planet().is_some()
                    && colony.can_launch_observer().is_ok();
                if ui
                    .add_enabled(
                        auto_observer_enabled,
                        egui::Button::new("[Send Auto-Observer]"),
                    )
                    .clicked()
                {
                    st.auto_observer_request = true;
                }
                if ui
                    .button(if st.auto_survey_galaxy {
                        "[Auto-Survey: ON]"
                    } else {
                        "[Auto-Survey: OFF]"
                    })
                    .on_hover_text(
                        "Automatically launch Observer Probes to uncharted planets when Metallurgy, ResearchLab, and 8+ Ingots & Bricks are available",
                    )
                    .clicked()
                {
                    st.auto_survey_galaxy = !st.auto_survey_galaxy;
                }
            });
        });

    let time = crate::render::scene_time(colony);
    let vp = ctx.content_rect().size();
    for (idx, planet) in system.planets.iter().enumerate() {
        let anchor_3d = system.unified_planet_pos(idx, time)
            + glam::Vec3::Y * (planet.planet_radius * system.unified_scale() * 1.35);
        let Some([sx, sy]) = orbit_cam.project_to_screen(anchor_3d, [vp.x, vp.y]) else {
            continue;
        };
        if sx < 16.0 || sx > vp.x - 16.0 || sy < 86.0 || sy > vp.y - 16.0 {
            continue;
        }
        let rival = system.rivals_enabled
            && matches!(
                planet.owner,
                crate::render::galaxy::Faction::Solaris | crate::render::galaxy::Faction::Vesper
            );
        let border = if selected_idx == Some(idx) {
            Color32::from_rgb(255, 196, 64)
        } else if planet.is_current {
            Color32::from_rgb(60, 220, 235)
        } else if rival {
            faction_color(planet.owner)
        } else if planet.colonized {
            Color32::from_rgb(65, 220, 135)
        } else {
            Color32::from_rgb(105, 120, 145)
        };
        egui::Area::new(egui::Id::unique(("galaxy_label", idx)))
            .fixed_pos(egui::pos2(sx - 44.0, sy - 14.0))
            .order(egui::Order::Middle)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(7, 12, 22, 215))
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(5.0)
                    .inner_margin(3.0)
                    .show(ui, |ui| {
                        let biome_tag = if planet.surveyed {
                            planet.theme.short_tag()
                        } else {
                            "???"
                        };
                        let survey_tag = if planet.surveyed {
                            ""
                        } else if system.probe_en_route(idx).is_some() {
                            "[SCANNING]"
                        } else {
                            "[UNCHARTED]"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{}  {} {} {}",
                                        planet.name,
                                        biome_tag,
                                        survey_tag,
                                        if rival {
                                            format!("[{}]", planet.owner.short_tag())
                                        } else {
                                            String::new()
                                        }
                                    ))
                                    .color(Color32::from_rgb(225, 235, 245))
                                    .size(10.0),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            st.select_galaxy_planet_request = Some(idx);
                        }
                    });
            });
    }

    let dyson_build = colony.can_build_dyson_node();
    egui::Area::new(egui::Id::unique("galaxy_dyson_card"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -14.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.set_width(230.0);
                ui.label(
                    RichText::new(format!(
                        "AETHER DYSON RING: {}/{} (+{}% Speed)",
                        colony.dyson_nodes,
                        Colony::DYSON_MAX_NODES,
                        colony.dyson_nodes.min(Colony::DYSON_MAX_NODES) * 5
                    ))
                    .strong()
                    .color(OV_AMBER),
                );
                if system.rivals_enabled {
                    ui.label(RichText::new(format!(
                        "Race -- You {} | Sol {} | Vsp {}",
                        colony.dyson_nodes, system.solaris_dyson, system.vesper_dyson
                    ))
                    .color(OV_AMBER));
                    let mut pacts = Vec::new();
                    if system.solaris_pact {
                        pacts.push("Solaris");
                    }
                    if system.vesper_pact {
                        pacts.push("Vesper");
                    }
                    if !pacts.is_empty() {
                        ui.label(format!("Pacts: {}", pacts.join(", ")));
                    }
                }
                ui.add(
                    egui::ProgressBar::new(
                        colony.dyson_nodes as f32 / Colony::DYSON_MAX_NODES as f32,
                    )
                    .desired_width(230.0)
                    .fill(OV_AMBER),
                );
                if colony.dyson_nodes >= Colony::DYSON_MAX_NODES {
                    ui.label(
                        RichText::new("DYSON RING COMPLETE -- MAX SOLAR HARVEST")
                            .color(OV_AMBER),
                    );
                } else {
                    ui.label("Cost: 6 IronIngot + 4 AetherCell");
                    if ui
                        .add_enabled(
                            dyson_build.is_ok(),
                            egui::Button::new("[Launch Dyson Collector]"),
                        )
                        .clicked()
                    {
                        st.build_dyson_node_request = true;
                    }
                    if let Err(reason) = dyson_build {
                        ui.label(RichText::new(reason).color(OV_AMBER));
                    }
                }
            });
        });

    let Some(idx) = selected_idx else { return };
    let Some(planet) = system.planets.get(idx).cloned() else { return };
    let status = if planet.is_current {
        "CURRENT WORLD"
    } else if planet.colonized {
        "COLONIZED"
    } else {
        "CANDIDATE"
    };
    let ready = colony.can_launch_starship() || colony.starship_launched;
    egui::Area::new(egui::Id::unique("galaxy_survey"))
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-8.0, 56.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.set_width(264.0);
                ui.label(
                    RichText::new(format!("{}  [{}]", planet.name, status))
                        .strong()
                        .color(theme_color(planet.theme))
                        .size(14.0),
                );
                if !planet.surveyed {
                    ui.label(RichText::new("STATUS: UNCHARTED").color(OV_AMBER));
                    ui.label("Biome: ???");
                    ui.label("Ocean: ???");
                    ui.label("Iron: ??? | Crystal: ???");
                    ui.label("Hazards: ???");
                    ui.label("Export: ???");
                    ui.label("Dynasty Relic: ???");
                    if let Some(probe) = system.probes.iter().find(|p| p.to_idx == idx) {
                        let frac = (probe.elapsed / probe.duration.max(0.1)).clamp(0.0, 1.0);
                        let eta = (probe.duration - probe.elapsed).max(0.0);
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .fill(OV_CYAN)
                                .text(format!(
                                    "Observer Probe En Route: {:.0}% ({:.0}s)",
                                    frac * 100.0,
                                    eta
                                )),
                        );
                    } else {
                        let observer_ready = colony.can_launch_observer();
                        if ui
                            .add_enabled(
                                observer_ready.is_ok(),
                                egui::Button::new(
                                    "[Launch Observer Probe (4 IronIngot + 4 StoneBrick)]",
                                ),
                            )
                            .clicked()
                        {
                            st.launch_observer_request = Some(idx);
                        }
                        if let Err(reason) = observer_ready {
                            ui.label(RichText::new(reason).color(OV_AMBER));
                        }
                    }
                } else {
                ui.label(format!("Biome: {} - {}", planet.theme.name(), planet.theme.summary()));
                ui.label(format!("Ocean Coverage: {}%", planet.ocean_pct));
                ui.add(
                    egui::ProgressBar::new(planet.ocean_pct as f32 / 100.0)
                        .desired_width(264.0)
                        .desired_height(8.0)
                        .fill(Color32::from_rgb(55, 145, 210)),
                );
                ui.label(format!(
                    "Iron Richness: {}/5  |  Crystal Richness: {}/5",
                    planet.iron_richness, planet.crystal_richness
                ));
                ui.label(format!("Hazards: {}", planet.hazards));
                if system.rivals_enabled
                    && matches!(
                        planet.owner,
                        crate::render::galaxy::Faction::Solaris
                            | crate::render::galaxy::Faction::Vesper
                    )
                {
                    ui.label(
                        RichText::new(format!("Faction: {}", planet.owner.name()))
                            .color(faction_color(planet.owner)),
                    );
                    if !system.has_pact(planet.owner) {
                        if ui
                            .add_enabled(
                                colony.stockpile.has(Resource::IronIngot, 4),
                                egui::Button::new("[Sign Trade Pact (4 IronIngot)]"),
                            )
                            .clicked()
                        {
                            st.sign_pact_request = Some(planet.owner);
                        }
                    } else {
                        ui.label("Trade Pact ACTIVE (+6 Sci / cycle)");
                    }
                    if ui
                        .add_enabled(
                            (colony.starship_stage >= 4
                                || colony.starship_launched
                                || colony.planet_index >= 2)
                                && colony.stockpile.has(Resource::AetherCell, 6),
                            egui::Button::new("[Diplomatic Annex (6 AetherCell)]"),
                        )
                        .clicked()
                    {
                        st.annex_planet_request = Some(idx);
                    }
                }
                let export = Colony::biome_export_resource(planet.theme).name();
                ui.label(if planet.colonized {
                    format!("Export: {export} (+2 / freighter)")
                } else {
                    format!("Potential Export: {export}")
                });
                let (relic, bonus) = dynasty_relic_desc(planet.theme);
                let unlocked = colony.has_relic(planet.theme);
                ui.label(
                    RichText::new(format!(
                        "Dynasty Relic: {} - {bonus} [{}]",
                        if unlocked { "[UNLOCKED]" } else { "[UNCLAIMED]" },
                        relic
                    ))
                    .color(if unlocked { OV_GREEN } else { OV_AMBER }),
                );
                }
                ui.separator();
                if idx == system.viewed_planet_idx {
                    if ui.button("[Return to Surface]").clicked() {
                        st.exit_galaxy_request = true;
                    }
                } else {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("[Zoom Down to Surface]")
                                    .strong()
                                    .color(Color32::from_rgb(8, 24, 30)),
                            )
                            .fill(OV_CYAN),
                        )
                        .on_hover_text(
                            "Descend seamlessly onto this planet's live 360-degree voxel surface",
                        )
                        .clicked()
                    {
                        st.zoom_to_planet_request = Some(idx);
                    }
                }
                if !planet.is_current && !planet.colonized && ready {
                    let response = ui.add(
                        egui::Button::new(
                            RichText::new("[Launch & Colonize]")
                                .strong()
                                .color(Color32::from_rgb(8, 24, 30)),
                        )
                        .fill(OV_AMBER),
                    );
                    if response.clicked() {
                        st.colonize_galaxy_planet_request = Some(idx);
                    }
                } else {
                    ui.add_enabled(
                        false,
                        egui::Button::new("[Launch & Colonize]"),
                    );
                    ui.label(format!(
                        "Requires Starship Stage 4 Ready (Stage {}/4)",
                        colony.starship_stage.min(4)
                    ));
                }
            });
        });
}

/// Clean read-only HUD shown when zoomed into an uncolonized planet for surface inspection.
fn inspection_hud(
    ctx: &egui::Context,
    st: &mut HudState,
    name: &str,
    theme: PlanetTheme,
    owner: crate::render::galaxy::Faction,
    surveyed: bool,
) {
    ctx.root_ui(|ui| {
        bar_row(ui, |ui| {
            if toggle_btn(ui, false, "[Galaxy]")
                .on_hover_text("Zoom back out to 3D Galaxy View (G)")
                .clicked()
            {
                st.toggle_galaxy_request = true;
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("[Return to Home Colony]")
                            .strong()
                            .color(Color32::from_rgb(8, 24, 30)),
                    )
                    .fill(OV_CYAN),
                )
                .on_hover_text("Return to your active colonized world (H)")
                .clicked()
            {
                st.return_home_colony_request = true;
            }
            sep(ui);
            let sun_lbl = match st.sun_mode {
                SunMode::Orbit => "Sun: Orbit",
                SunMode::Day => "Sun: Day",
                SunMode::Night => "Sun: Night",
            };
            if ui.button(sun_lbl).clicked() {
                st.set_sun_mode(st.sun_mode.next());
            }
        });
    });

    let status = match owner {
        crate::render::galaxy::Faction::Neutral => "Uncolonized World (No Bots / Buildings)",
        crate::render::galaxy::Faction::Solaris => "Solaris Concord Territory",
        crate::render::galaxy::Faction::Vesper => "Vesper Syndicate Territory",
        crate::render::galaxy::Faction::Player => "Colonized",
    };
    let (relic, bonus) = dynasty_relic_desc(theme);
    let export = Colony::biome_export_resource(theme).name();
    egui::Area::new(egui::Id::unique("planet_inspection_banner"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 52.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "PLANET SURVEY: {name} ({}) -- {status}",
                            if surveyed { theme.name() } else { "???" }
                        ))
                        .strong()
                        .color(theme_color(theme))
                        .size(13.0),
                    );
                    if surveyed {
                        ui.label(
                            RichText::new(format!(
                                "Export: {export}  |  Dynasty Relic: {relic} ({bonus})  |  Scroll out for Galaxy View or press [H] to return home"
                            ))
                            .color(OV_TEXT)
                            .size(10.5),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "Export: ???  |  Dynasty Relic: ???  |  Scroll out for Galaxy View or press [H] to return home",
                            )
                            .color(OV_TEXT)
                            .size(10.5),
                        );
                        ui.label(RichText::new(
                            "UNCHARTED -- Launch an Observer Probe from Galaxy View to scan this world",
                        ).color(OV_AMBER));
                    }
                });
            });
        });
}

/// Draw the whole HUD. `st` carries the app-synced state; requests flow back
/// through it (app consumes + clears).
pub fn draw(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    cam_dist: f32,
    cam_focus_dir: glam::Vec3,
    orbit_cam: &crate::render::camera::OrbitCamera,
    galaxy: Option<(
        &crate::render::galaxy::GalaxySystem,
        &crate::render::galaxy::GalaxyCamera,
    )>,
) {
    let viewport_size = ctx.content_rect().size();
    st.hud_reflow_frame = st.last_hud_size != egui::Vec2::ZERO
        && (viewport_size - st.last_hud_size).length_sq() > 1.0;
    st.last_hud_size = viewport_size;
    if st.hud_reflow_frame {
        st.window_rects.clear();
        st.resize_pos_dirty.clear();
    }
    if st.galaxy_mode && let Some((system, cam)) = galaxy
    {
        galaxy_hud(ctx, colony, st, system, cam, orbit_cam);
        return;
    }
    if !st.galaxy_mode && let Some((ref text, rem)) = st.active_toast {
        let alpha = (rem / 0.8).clamp(0.0, 1.0);
        egui::Area::new(egui::Id::unique("discovery_toast"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 62.0))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(8, 18, 28, (225.0 * alpha) as u8))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(70, 225, 255, (190.0 * alpha) as u8),
                    ))
                    .corner_radius(14.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(text.clone())
                                .color(Color32::from_rgba_unmultiplied(
                                    170,
                                    245,
                                    255,
                                    (255.0 * alpha) as u8,
                                ))
                                .size(12.0)
                                .strong(),
                        );
                    });
            });
    }
    if let Some((name, theme, owner, surveyed)) = st.inspecting_planet.clone() {
        inspection_hud(ctx, st, &name, theme, owner, surveyed);
        return;
    }
    ctx.root_ui(|ui| {
    // Phase 4 voyage cinema: hide every normal panel and keep only the
    // current act caption plus the skip hint.
    if let Some(caption) = st.voyage_caption.as_deref() {
        egui::Area::new(egui::Id::unique("voyage_caption"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -24.0))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(8, 12, 20, 255))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(90, 150, 190)))
                    .corner_radius(6.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{caption}  [Space / Esc] Skip"))
                                .color(Color32::from_rgb(225, 238, 248))
                                .size(14.0)
                                .strong(),
                        );
                    });
            });
        return;
    }
    // ---- M22 Pass B: Cinema / Photo Mode (F1) — skip EVERY HUD panel and
    // render only a tiny, ultra-subtle corner pill so the player can admire
    // the full 360° voxel planet, gliding bots, weather & Starship liftoff. ----
    if st.cinema_mode {
        egui::Area::new(egui::Id::unique("cinema_mode_pill"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -8.0))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(12, 16, 24, 120))
                    .corner_radius(8.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Cinema Mode - F1/Esc to show HUD")
                                .color(Color32::from_rgba_unmultiplied(150, 165, 185, 200))
                                .size(10.5),
                        );
                    });
            });
        return;
    }
    // F2 gives the globe map the whole window without the other HUD cards.
    if st.minimap_fullscreen {
        globe_minimap_card(ctx, colony, st, cam_focus_dir);
        return;
    }
    // ---- #1: ROAD-BURN hover preview (Highway tool): predicted burn
    // reduction along the planned corridor (off-road drain x -> paved 0.45x).
    let preview_avg = discovered_preview_drain(colony, &st.highway_preview);
    if let Some(avg_off) = preview_avg.filter(|_| {
        st.tool == Tool::Highway && !st.highway_preview.is_empty()
    }) {
        let era_drain = colony.era.offroad_drain_mult();
        let theme_drain = colony.world.theme.offroad_drain_mult();
        let n = st.highway_preview.len();
        let paved = st
            .highway_preview
            .iter()
            .filter(|(_, k)| matches!(k, BlueprintKind::Road { .. } | BlueprintKind::Ramp))
            .count();
        let avg_off = (avg_off * era_drain * theme_drain).max(0.01);
        let reduction = (1.0 - 0.45 / avg_off) * 100.0;
        egui::Area::new(egui::Id::unique("road_burn_preview"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -112.0))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                panel().show(ui, |ui| {
                    ui.label(
                        RichText::new("ROAD BURN PREVIEW")
                            .strong()
                            .size(11.5)
                            .color(Color32::from_rgb(120, 235, 255)),
                    );
                    ui.label(
                        RichText::new(format!("{n} tiles ({paved} paved Road/Ramp)"))
                            .size(10.5)
                            .color(Color32::from_rgb(205, 215, 230)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "off-road drain ~{avg_off:.2}x avg -> paved 0.45x"
                        ))
                        .size(10.5)
                        .color(Color32::from_rgb(255, 200, 90)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "burn reduction -{reduction:.0}%  (BridgeRunner -35% more)"
                        ))
                        .size(10.5)
                        .color(Color32::from_rgb(120, 235, 165)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "era {} x{era_drain:.2} | theme x{theme_drain:.2}",
                            colony.era.name()
                        ))
                        .size(9.5)
                        .color(Color32::from_rgb(150, 165, 185)),
                    );
                });
            });
    }
    // ---- top bar 1: Raw | Refined | Tool | Tech (ASCII-only) ----
    bar_row(ui, |ui| {
        for r in Resource::ALL {
            if r == Resource::Planks {
                // Raw | Refined separator.
                sep(ui);
            }
            let have = colony.stockpile.get(r);
            let rate = st
                .prev_stock
                .iter()
                .find(|(pr, _)| *pr == r)
                .map(|(_, v)| have as i64 - *v as i64)
                .unwrap_or(0);
            let mut txt = format!("{} {}", r.name(), have);
            if rate > 0 {
                txt.push_str(&format!(" (+{})", rate));
            }
            ui.label(RichText::new(txt).color(Color32::from_rgb(225, 232, 240)));
        }
        sep(ui);
        let eff_tier = colony.tools.effective();
        let has_ws = colony.buildings.iter().any(|b| b.kind == Building::Workshop);
        let tool_tip = match eff_tier {
            0 if !has_ws => "Current pickaxe: BareHands (Wood only)\nBuild a Workshop (6 Planks) to auto-craft WoodPick -> StonePick -> IronPick!".to_string(),
            0 => "Workshop auto-crafts WoodPick as soon as you have 4 Planks (unlocks Stone mining)".to_string(),
            1 => "Workshop auto-crafts StonePick as soon as you have 4 Planks + 4 StoneBricks (unlocks IronOre)".to_string(),
            2 => "Workshop auto-crafts IronPick as soon as you have 4 Planks + 4 IronIngots (unlocks AetherCore!)".to_string(),
            _ => "Max pickaxe tier (IronPick) — bots can mine Wood, Stone, IronOre, and AetherCore!".to_string(),
        };
        ui.label(
            RichText::new(format!(
                "Tool: {}",
                crate::sim::tools::tier_name(eff_tier)
            ))
            .color(Color32::from_rgb(255, 210, 130)),
        )
        .on_hover_text(tool_tip);
        sep(ui);
        let next = colony.tech.next();
        let tech_txt = match next {
            Some(t) => format!(
                "Tech: {} {} ({}/{})",
                t.name(),
                if colony.tech.researched.contains(&t) { "[x]" } else { "" },
                colony.tech.progress,
                t.cost()
            ),
            None => "Tech: all researched".into(),
        };
        let (lab_sci, res_sci, spire_sci) = colony.science_breakdown();
        let total_sci = lab_sci + res_sci + spire_sci;
        ui.label(RichText::new(tech_txt).color(Color32::from_rgb(170, 210, 255)))
            .on_hover_text(format!(
                "Science rate: +{total_sci}/tick (Labs +{lab_sci} | Staffed Researchers +{res_sci} | Aether Spires +{spire_sci})\nEach ResearchLab can staff up to 2 Researcher bots (+1 science/tick each)!"
            ));
        if toggle_btn(ui, st.overview_open, "Overview (Tab)").clicked() {
            st.overview_open = !st.overview_open;
        }
        if toggle_btn(ui, st.galaxy_mode, "[Galaxy]")
            .on_hover_text("Toggle 3D Galaxy View (G) or zoom out past orbit")
            .clicked()
        {
            st.toggle_galaxy_request = true;
        }
    });

    // ---- top bar 2: pause + 1x..10x minus/plus / 24h clock / era / night / mute / seed / play / auto ----
    bar_row(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if ui.button(if st.speed == 0 { ">" } else { "||" }).clicked() {
            if st.speed == 0 {
                st.speed = st.last_speed.clamp(1, SPEED_MAX);
            } else {
                st.last_speed = st.speed.clamp(1, SPEED_MAX);
                st.speed = 0;
            }
        }
        let spd = if st.speed == 0 {
            st.last_speed.clamp(1, SPEED_MAX)
        } else {
            st.speed.clamp(1, SPEED_MAX)
        };
        if ui
            .add_enabled(spd > 1, egui::Button::new("-").small())
            .on_hover_text("Decrease simulation speed by 1x (minimum 1x)")
            .clicked()
        {
            let next = speed_step_down(spd);
            st.speed = next;
            st.last_speed = next;
        }
        let spd_col = if st.speed == 0 {
            Color32::from_rgb(135, 145, 160)
        } else {
            Color32::from_rgb(230, 240, 255)
        };
        ui.label(RichText::new(format!("{spd:>2}x")).monospace().strong().color(spd_col));
        if ui
            .add_enabled(spd < SPEED_MAX, egui::Button::new("+").small())
            .on_hover_text("Increase simulation speed by 1x (maximum 10x)")
            .clicked()
        {
            let next = speed_step_up(spd);
            st.speed = next;
            st.last_speed = next;
        }
        sep(ui);
        ui.label(
            RichText::new(colony.clock_string())
                .color(Color32::from_rgb(255, 220, 140))
                .strong(),
        );
        // ---- M19 Pass B: planetary Era badge (era-colored; click = rotate
        // era; hover = remaining days/time + full effect summary) ----
        let era = colony.era;
        let (era_txt, era_col) = match era {
            crate::sim::WorldEra::Temperate => ("Era: Temperate", Color32::from_rgb(205, 235, 210)),
            crate::sim::WorldEra::SolarFlare => ("Era: Solar Flare", Color32::from_rgb(255, 180, 80)),
            crate::sim::WorldEra::BloomRain => ("Era: Bloom Rain", Color32::from_rgb(90, 235, 190)),
            crate::sim::WorldEra::DeepFrost => ("Era: Deep Frost", Color32::from_rgb(150, 205, 255)),
        };
        let era_resp = ui.add(
            egui::Label::new(RichText::new(era_txt).color(era_col).strong().size(11.5))
                .sense(egui::Sense::click()),
        );
        // Remaining era time: ERA_DURATION_TICKS = 1,440 ticks = 3 in-game
        // days at 480 ticks/day; 20 ticks = 1 in-game hour.
        let rem = crate::sim::ERA_DURATION_TICKS.saturating_sub(colony.era_ticks);
        let era_resp = era_resp.on_hover_text(format!(
            "{} era | {}d {}h remaining\n{}\nClick: rotate to the next era",
            era.name(),
            rem / 480,
            (rem % 480) / 20,
            era.effect_summary()
        ));
        if era_resp.clicked() {
            st.cycle_era_request = true;
        }
        sep(ui);
        if ui.button(st.sun_mode.label()).on_hover_text(
            "Cycle planetary sunlight: Orbit -> Day -> Night -> Orbit",
        ).clicked() {
            st.set_sun_mode(st.sun_mode.next());
        }
        sep(ui);
        if toggle_btn(ui, st.fog_of_war, "Fog").clicked() {
            st.fog_of_war = !st.fog_of_war;
        }
        if toggle_btn(ui, st.tunnel_cutaway, "Cutaway")
            .on_hover_text("Toggle tunnel roof cutaway view (U) to see inside carved mountain tunnels")
            .clicked()
        {
            st.tunnel_cutaway = !st.tunnel_cutaway;
        }
        if toggle_btn(ui, st.logistics_overlay, "[Flow]")
            .on_hover_text("Toggle 3D Logistics Flow & Charger Coverage Overlay (L)")
            .clicked()
        {
            st.logistics_overlay = !st.logistics_overlay;
        }
        sep(ui);
        if toggle_btn(ui, st.muted, if st.muted { "Mute" } else { "Vol" }).clicked() {
            st.muted = !st.muted;
        }
        ui.add(egui::Slider::new(&mut st.volume, 0.0..=1.0).show_value(false));
        sep(ui);
        if ui.button("New Seed").on_hover_text("Generate a fresh random planet seed").clicked() {
            st.new_planet = true;
        }
        // ---- M22: compact Biome cycle button (~58px) — click cycles the
        // planet class (Terran -> Ocean -> Alpine -> Volcanic -> Desert)
        // and immediately boots a fresh planet of that class. ----
        let cur_theme = colony.world.theme;
        let next_theme = PlanetTheme::ALL
            .iter()
            .position(|&t| t == cur_theme)
            .map(|i| PlanetTheme::ALL[(i + 1) % PlanetTheme::ALL.len()])
            .unwrap_or(PlanetTheme::Archipelago);
        let biome_tip = format!(
            "Planet classes: {}\nClick: boot a fresh {} planet",
            PlanetTheme::ALL
                .iter()
                .map(|t| t.short_tag())
                .collect::<Vec<_>>()
                .join(" / "),
            next_theme.name()
        );
        let biome_resp = ui.add(
            egui::Button::new(
                RichText::new(cur_theme.short_tag())
                    .color(theme_color(cur_theme))
                    .strong()
                    .size(11.0),
            )
            .min_size(Vec2::new(58.0, 0.0)),
        );
        // (egui 0.38: on_hover_text consumes the Response.)
        let biome_resp = biome_resp.on_hover_text(biome_tip);
        if biome_resp.clicked() {
            st.new_themed_planet = Some(next_theme);
        }
        // ---- M19 Pass B: save / load the colony ----
        let save_resp = ui.button("Save").on_hover_text("Save colony to saves/colony_save.json");
        if save_resp.clicked() {
            st.save_request = true;
        }
        let load_resp = ui.button("Load").on_hover_text("Load saved colony");
        if load_resp.clicked() {
            st.load_request = true;
        }
        if toggle_btn(ui, st.save_slots_open, "[Slots]")
            .on_hover_text("Save, load, or launch a dynasty seed")
            .clicked()
        {
            st.save_slots_open = !st.save_slots_open;
        }
        sep(ui);
        ui.label("Play:");
        for mode in [PlayMode::Manual, PlayMode::SimOptimal] {
            let resp = toggle_btn(ui, st.play_mode == mode, mode.label());
            if resp.clicked() {
                st.play_mode = mode;
                // M20: Play Mode buttons double as 1-click autonomy presets.
                match mode {
                    PlayMode::Manual => {
                        st.auto_build = false;
                        st.auto_roads = false;
                        st.auto_recruit = false;
                    }
                    PlayMode::SimOptimal => {
                        st.auto_build = true;
                        st.auto_roads = true;
                        st.auto_recruit = true;
                    }
                }
                // Follow AI defaults ON when switching to a spectator mode.
                if mode != PlayMode::Manual {
                    st.follow_ai = true;
                }
            }
            let tip = match mode {
                PlayMode::Manual => "You place every building and tool directly. Auto toggles are off.",
                PlayMode::SimOptimal => "Optimal AI mines, hauls, researches and builds automatically.",
            };
            resp.on_hover_text(tip);
        }
        // M20: modular autonomy toggles beside the Play modes.
        // If code switched to Optimal programmatically with all 3 flags still
        // false (e.g. playtest), honor Optimal by enabling all three.
        if st.play_mode == PlayMode::SimOptimal
            && !st.auto_build
            && !st.auto_roads
            && !st.auto_recruit
        {
            st.auto_build = true;
            st.auto_roads = true;
            st.auto_recruit = true;
        }
        sep(ui);
        ui.label("Auto:");
        let mut auto_changed = false;
        if toggle_btn(ui, st.auto_build, "Build")
            .on_hover_text("Auto-place buildings, Chargers, Labs & satellite CityHubs")
            .clicked()
        {
            st.auto_build = !st.auto_build;
            auto_changed = true;
        }
        if toggle_btn(ui, st.auto_roads, "Roads")
            .on_hover_text("Auto-plan highways, bridges, cuts, fills & tunnels")
            .clicked()
        {
            st.auto_roads = !st.auto_roads;
            auto_changed = true;
        }
        if toggle_btn(ui, st.auto_recruit, "Bots")
            .on_hover_text("Auto-recruit Miners, Haulers & Researchers")
            .clicked()
        {
            st.auto_recruit = !st.auto_recruit;
            auto_changed = true;
        }
        if auto_changed {
            // Keep PlayMode in sync: ANY toggle ON => Optimal, ALL OFF => Manual.
            st.play_mode = if st.auto_build || st.auto_roads || st.auto_recruit {
                PlayMode::SimOptimal
            } else {
                PlayMode::Manual
            };
        }
        // M16 P2: [Follow] only matters when autonomy is active.
        if st.play_mode != PlayMode::Manual {
            sep(ui);
            if toggle_btn(ui, st.follow_ai, "Follow")
                .on_hover_text("Follow AI camera to newest action beacon")
                .clicked()
            {
                st.follow_ai = !st.follow_ai;
            }
        }
    });

    // ---- M29 dynasty save slots and seed launcher ----
    if st.save_slots_open {
        egui::Window::new("Dynasty Saves & Seed")
            .order(egui::Order::Tooltip)
            .fade_in(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                for slot in 1..=3 {
                    ui.horizontal(|ui| {
                        if let Some(save) = crate::sim::save::inspect_save_slot(slot) {
                            ui.label(format!(
                                "Slot {slot} | Planet {} | Day {} | {} | {} bots | {} Dyson | Seed {}",
                                save.planet_index,
                                save.day,
                                save.theme.name(),
                                save.bots,
                                save.dyson_nodes,
                                save.seed
                            ));
                        } else {
                            ui.label(format!("Slot {slot}: Empty Slot"));
                        }
                        if ui.button("Save").clicked() {
                            st.save_slot_request = Some(slot);
                        }
                        if ui.button("Load").clicked() {
                            st.load_slot_request = Some(slot);
                        }
                    });
                }
                ui.separator();
                ui.label(format!("Current Seed: {}", colony.seed));
                ui.add(egui::TextEdit::singleline(&mut st.seed_input).desired_width(300.0));
                let seed = st.seed_input.trim().parse::<u64>();
                if ui.add_enabled(seed.is_ok(), egui::Button::new("Launch Seed")).clicked()
                    && let Ok(seed) = seed
                {
                    st.load_seed_request = Some(seed);
                }
            });
    }

    // ---- bottom dock: tools + brush + build row + recruit ----
    egui::Panel::bottom("hud_dock").frame(panel()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Tool:");
            for tool in [
                Tool::Inspect,
                Tool::Cut,
                Tool::Fill,
                Tool::Tunnel,
                Tool::Demolish,
                Tool::Highway,
            ] {
                let resp = toggle_btn(ui, st.tool == tool, &format!("{} [{}]", tool.label(), tool.hotkey()));
                if resp.clicked() {
                    st.tool = tool;
                    st.build_reason = None;
                    // M20: leaving the Highway tool clears any pinned start.
                    if tool != Tool::Highway {
                        st.highway_start = None;
                    }
                }
                resp.on_hover_text(tool.on_hover_text());
            }
            // M17 P2: context-aware brush controls — Brush only appears for
            // the tools that actually use them (clean Inspect/Build).
            if matches!(st.tool, Tool::Cut | Tool::Fill | Tool::Demolish) {
                sep(ui);
                ui.label("Brush:");
                for b in [Brush::B1, Brush::B3] {
                    if toggle_btn(ui, st.brush == b, b.label()).clicked() {
                        st.brush = b;
                    }
                }
            }
            sep(ui);
            ui.label("Build:");
            for kind in BUILD_ROW {
                let active = st.tool == Tool::Build(kind);
                let block_reason = crate::sim::actions::building_block_reason(colony, kind);
                let blocked = block_reason.is_some();
                let resp = if active {
                    ui.add(
                        egui::Button::new(
                            RichText::new(kind.name())
                                .color(Color32::from_rgb(10, 14, 22))
                                .strong(),
                        )
                        .fill(Color32::from_rgb(110, 195, 255)),
                    )
                } else {
                    ui.add_enabled(block_reason.is_none(), egui::Button::new(kind.name()))
                };
                if resp.clicked() {
                    st.tool = Tool::Build(kind);
                    st.build_reason = None;
                    st.highway_start = None;
                }
                // M16 P2: rich hover tooltip (Name | Category + cost + effect).
                let cost_txt = kind
                    .cost()
                    .iter()
                    .map(|(r, n)| format!("{n} {}", r.name()))
                    .collect::<Vec<_>>()
                    .join(" + ");
                let cost_txt = if cost_txt.is_empty() {
                    "Pre-built".to_string()
                } else {
                    cost_txt
                };
                let mut tip = format!(
                    "{} | {}\nCost: {}\nEffect: {}",
                    kind.name(),
                    kind.category(),
                    cost_txt,
                    kind.recipe_summary()
                );
                if let Some(reason) = block_reason {
                    tip.push('\n');
                    tip.push_str(&reason);
                }
                if blocked && !active {
                    resp.on_hover_text(tip.clone())
                        .on_disabled_hover_text(tip);
                } else {
                    resp.on_hover_text(tip);
                }
            }
            sep(ui);
            ui.label("Recruit:");
            for kind in [BotKind::Miner, BotKind::Hauler, BotKind::Researcher] {
                let block_reason = crate::sim::actions::recruit_block_reason(colony, kind);
                let blocked = block_reason.is_some();
                let resp = ui.add_enabled(
                    block_reason.is_none(),
                    egui::Button::new(kind.name()),
                );
                if resp.clicked() {
                    st.recruit_request = Some(kind);
                }
                // M16 P2: exact recruitment cost + role in the tooltip.
                let cost_txt = crate::sim::actions::recruit_cost(kind)
                    .iter()
                    .map(|(r, n)| format!("{n} {}", r.name()))
                    .collect::<Vec<_>>()
                    .join(" + ");
                let role = match kind {
                    BotKind::Miner => "Chops Wood, mines Stone/Ore/Crystal",
                    BotKind::Hauler => "Hauls deposits to storage + refiners",
                    BotKind::Researcher => "Patrols + generates Science",
                };
                let mut tip = format!(
                    "{} | Cost: {}\nRole: {role}",
                    kind.name(),
                    cost_txt
                );
                if let Some(reason) = block_reason {
                    tip.push('\n');
                    tip.push_str(&reason);
                }
                if blocked {
                    resp.on_hover_text(tip.clone())
                        .on_disabled_hover_text(tip);
                } else {
                    resp.on_hover_text(tip);
                }
            }
            sep(ui);
            ui.label("God Powers:");
            for power in crate::sim::GodPower::ALL {
                let cooldown = colony.god_power_cooldown_left(power);
                let text = format!(
                    "{} | {} AetherCell{}",
                    power.name(),
                    power.cost(),
                    if cooldown > 0 {
                        format!(" | CD {cooldown}")
                    } else {
                        String::new()
                    }
                );
                let resp = toggle_btn(ui, st.active_god_power == Some(power), &text);
                if resp.clicked() {
                    st.active_god_power = if st.active_god_power == Some(power) {
                        None
                    } else {
                        Some(power)
                    };
                    st.active_stamp = None;
                }
                resp.on_hover_text(power.description());
            }
            sep(ui);
            ui.label("Stamps:");
            for stamp in crate::sim::actions::DistrictStamp::ALL {
                let resp = toggle_btn(ui, st.active_stamp == Some(stamp), &format!("[{}]", stamp.name()));
                if resp.clicked() {
                    st.active_stamp = if st.active_stamp == Some(stamp) {
                        None
                    } else {
                        Some(stamp)
                    };
                    st.active_god_power = None;
                }
                resp.on_hover_text(stamp.description());
            }
            if let Some(reason) = &st.build_reason {
                ui.label(RichText::new(reason).color(Color32::from_rgb(255, 120, 100)));
            }
        });
    });

    // ---- Civ Score & AI Strategy card (floating top-right) ----
    let hud_rect = ctx.content_rect();
    let layout = RightHudLayout::compute(hud_rect);
    let civ_id = egui::Id::unique("civ_score_card");
    let mut civ_win = egui::Window::new("CIV SCORE")
        .id(civ_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(panel())
        .default_pos(egui::pos2(layout.col1_x, layout.top_y))
        .default_width(layout.col1_w)
        .min_size(egui::vec2(220.0, 160.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    civ_win = apply_custom_window_rect(
        civ_win,
        civ_id,
        st,
        Some(egui::vec2(layout.col1_w, layout.civ_total_h)),
    );
    if st.hud_reflow_frame {
        civ_win = civ_win.current_pos(egui::pos2(layout.col1_x, layout.top_y));
    }
    let civ_resp = civ_win.show(ctx, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            if !st.window_rects.contains_key(&civ_id) {
                ui.set_min_width(layout.col1_w);
                ui.set_max_width(layout.col1_w);
            }
            let s = score::CivScore::compute(colony);
            ui.label(
                RichText::new(format!("Total {}", score::commas(s.total))).color(Color32::WHITE),
            );
            ui.separator();
            // Keep the planner explanation pinned above the scrollable details.
            if st.play_mode == PlayMode::SimOptimal {
                let goal = crate::ai::strategy::OptimalAgent::current_goal(colony);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Goal: {goal}"))
                            .color(Color32::from_rgb(140, 230, 160)),
                    )
                    .wrap(),
                );
                if !st.optimal_thought.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("THINKING: {}", st.optimal_thought))
                                .color(Color32::from_rgb(255, 210, 130))
                                .size(10.5),
                        )
                        .wrap(),
                    );
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("civ_score_scroll")
                .auto_shrink([false, true])
                .max_height(if st.window_rects.contains_key(&civ_id) {
                    f32::INFINITY
                } else {
                    layout.civ_scroll_max_h
                })
                .show(ui, |ui| {
            // 4-category breakdown.
            let cats = [
                ("Structures", s.structures),
                ("Resources", s.resources),
                ("Population", s.population),
                ("Technology", s.technology),
            ];
            // Age I..V + Quest ladder progress on one crisp header row.
            let quests = crate::ai::strategy::all_quests(colony);
            let qdone = quests.iter().filter(|q| q.done).count();
            let (_age_num, age_label) = crate::sim::tech::current_age(colony);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Age {age_label}"))
                        .color(Color32::from_rgb(130, 220, 255))
                        .strong()
                        .size(11.0),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                    ui.label(
                        RichText::new(format!("Quests {qdone}/{}", quests.len()))
                            .color(Color32::from_rgb(255, 200, 90))
                            .size(11.0),
                    );
                });
            });
            for (name, v) in cats {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).color(Color32::from_rgb(180, 195, 215)));
                    ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                        ui.label(score::commas(v));
                    });
                });
            }
            // M21: Space Program score + always-visible Starship Stage N/4
            // progress bar so both Age and Rocket Stage are clear from Day 1.
            ui.horizontal(|ui| {
                ui.label(RichText::new("Space Program").color(Color32::from_rgb(255, 175, 110)));
                ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                    ui.label(score::commas(s.space_program));
                });
            });
            let stage_txt = if colony.starship_launched {
                "Starship LAUNCHED (100%)".to_string()
            } else if let Some((st_num, frac)) = colony.rocket_stage_in_progress() {
                format!(
                    "Starship Stage {}/4 -> S{} ({:.0}%)",
                    colony.starship_stage.min(4),
                    st_num,
                    frac * 100.0
                )
            } else {
                format!(
                    "Starship Stage {}/4 ({}%)",
                    colony.starship_stage.min(4),
                    s.rocket_readiness_pct
                )
            };
            let bar_col = if colony.starship_launched {
                Color32::from_rgb(90, 235, 165)
            } else if colony.can_launch_starship() {
                Color32::from_rgb(255, 205, 80)
            } else {
                Color32::from_rgb(235, 130, 65)
            };
            ui.add(
                egui::ProgressBar::new(s.rocket_readiness_pct as f32 / 100.0)
                    .desired_height(14.0)
                    .fill(bar_col)
                    .text(
                        RichText::new(stage_txt)
                            .color(Color32::from_rgb(245, 248, 255))
                            .size(10.5)
                            .strong(),
                    ),
            );
            // M21 Pass B: one-click starship stage assembly (Manual AND
            // Optimal modes) — the exact upfront cost lives in the
            // hover tooltip; clicking queues `BuildRocketStage`.
            if let Some(next) = colony.next_rocket_stage() {
                let afford = colony.can_afford_rocket_stage(next);
                let cost_txt = rocket_stage_cost(next)
                    .iter()
                    .map(|(r, n)| format!("{n} {}", r.name()))
                    .collect::<Vec<_>>()
                    .join(" + ");
                let resp = ui
                    .button(RichText::new(format!(
                        "[Build Stage {next}: {}]",
                        rocket_stage_name(next)
                    ))
                    .color(if afford {
                        Color32::from_rgb(120, 230, 140)
                    } else {
                        Color32::from_rgb(150, 165, 185)
                    }))
                    .on_hover_text(format!("Cost: {cost_txt}"));
                if resp.clicked() && afford {
                    st.build_rocket_stage_request = true;
                }
            }
            // M21 Pass B: re-open the mission summary / deploy modal
            // anytime after liftoff.
            if colony.starship_launched
                && ui
                    .button(RichText::new("[Mission Summary / Deploy]").color(Color32::from_rgb(255, 200, 90)))
                    .clicked()
            {
                st.victory_modal_open = true;
            }
            // M21: the player's final click — LIFTOFF!
            if colony.can_launch_starship()
                && ui
                    .add(
                        egui::Button::new(
                            RichText::new("[LAUNCH STARSHIP!]")
                                .strong()
                                .color(Color32::from_rgb(12, 16, 24)),
                        )
                        .fill(Color32::from_rgb(255, 195, 75)),
                    )
                    .clicked()
            {
                st.launch_request = true;
            }
            // Filled sparkline with min/max labels.
            let hist = &st.score_hist.history;
            if hist.len() >= 2 {
                let (lo, hi) = hist.iter().fold((u64::MAX, 0u64), |(lo, hi), &v| (lo.min(v), hi.max(v)));
                ui.label(
                    RichText::new(format!("min {} - max {}", score::commas(lo), score::commas(hi)))
                        .color(Color32::from_rgb(150, 165, 185))
                        .size(11.0),
                );
                let (resp, _) = ui.allocate_exact_size(Vec2::new(210.0, 34.0), egui::Sense::hover());
                let span = (hi.saturating_sub(lo)).max(1) as f32;
                let pts: Vec<Pos2> = hist
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        let x = resp.left() + resp.width() * i as f32 / (hist.len() - 1).max(1) as f32;
                        let y = resp.bottom() - resp.height() * (v.saturating_sub(lo)) as f32 / span;
                        Pos2::new(x, y)
                    })
                    .collect();
                // Filled area under the line.
                let mut fill = pts.clone();
                fill.push(Pos2::new(resp.right(), resp.bottom()));
                fill.push(Pos2::new(resp.left(), resp.bottom()));
                ui.painter().add(egui::Shape::convex_polygon(
                    fill,
                    Color32::from_rgba_unmultiplied(255, 200, 90, 60),
                    Stroke::NONE,
                ));
                for w in pts.windows(2) {
                    ui.painter().add(egui::Shape::LineSegment {
                        points: [w[0], w[1]],
                        stroke: Stroke::new(1.5, Color32::from_rgb(255, 200, 90)),
                    });
                }
            }
            ui.separator();
            // ---- Colony counts + milestones ----
            let count = |k: Building| colony.buildings.iter().filter(|b| b.kind == k).count();
            ui.label(
                RichText::new(format!(
                    "Tool: {} | Cities: {} | Bots: {}/{}",
                    crate::sim::tools::tier_name(colony.tools.effective()),
                    colony.cities().len(),
                    colony.bots.len(),
                    colony.bot_cap(),
                ))
                .color(Color32::from_rgb(255, 210, 130))
                .size(11.0),
            );
            ui.label(
                RichText::new(format!(
                    "Store W{} S{} O{} C{} | Refine Saw{} Cut{} Smelt{} Ref{} | Lab{}",
                    count(Building::WoodStorage),
                    count(Building::StoneStorage),
                    count(Building::OreStorage),
                    count(Building::CrystalStorage),
                    count(Building::Sawmill),
                    count(Building::Stonecutter),
                    count(Building::Smelter),
                    count(Building::AetherRefinery),
                    count(Building::ResearchLab),
                ))
                .color(Color32::from_rgb(190, 205, 225))
                .size(11.0),
            );
            // Contextual strategy hint (only shown when a key bottleneck hits,
            // making Workshop auto-crafting, road penalties, Dirt/Cut, and
            // GLOBE MAP [Ores] + Rally intuitive without HUD clutter).
            let any_low = colony.bots.iter().any(|b| b.is_depleted());
            let tip: Option<&'static str> = if colony.can_launch_starship() {
                Some("Tip: Press [LAUNCH STARSHIP!] to deploy Top 4 bots to a new world")
            } else if any_low && count(Building::ChargingStation) == 0 {
                Some("Tip: Build Charger (4P+4B) & Roads — off-road drains 3-8x faster!")
            } else if colony.tools.effective() == 0
                && count(Building::Sawmill) >= 1
                && count(Building::Workshop) == 0
            {
                Some("Tip: Build Workshop (6P) — auto-crafts picks as materials arrive")
            } else if count(Building::Stonecutter) >= 1
                && colony.stockpile.get(Resource::StoneBrick) == 0
                && colony.stockpile.get(Resource::Dirt) == 0
            {
                Some("Tip: Cut [2] on hills is free & yields Dirt to Fill [3] beaches/valleys")
            } else if count(Building::AetherRefinery) >= 1
                && colony.stockpile.get(Resource::AetherCell) < 14
                && colony.starship_stage < 4
            {
                Some("Tip: Toggle GLOBE MAP [Ores] + RMB Rally Banner on cyan Aether veins")
            } else {
                None
            };
            if let Some(t) = tip {
                ui.label(
                    RichText::new(t)
                        .color(Color32::from_rgb(135, 225, 210))
                        .size(10.5),
                );
            }
            let milestones = crate::ai::strategy::OptimalAgent::colony_milestones(colony);
            // ---- M13 NEXT QUEST (gold header; visible in ALL modes) ----
            let q = colony.current_quest();
            ui.label(
                RichText::new(format!("QUEST [{}/{}]: {}", q.step, q.total, q.title))
                    .color(Color32::from_rgb(255, 190, 70))
                    .size(11.0),
            );
            ui.label(
                RichText::new(format!("Unlocks: {}", q.unlocks))
                    .color(Color32::from_rgb(205, 180, 120))
                    .size(11.0),
            );
            ui.label(
                RichText::new(&q.progress)
                    .color(Color32::from_rgb(210, 220, 235))
                    .size(11.0),
            );
            if !milestones.is_empty() {
                ui.label(RichText::new("Milestones:").color(Color32::from_rgb(160, 175, 195)).size(11.0));
                for m in milestones.iter().take(3) {
                    ui.label(RichText::new(format!("> {m}")).color(Color32::from_rgb(210, 220, 235)).size(11.0));
                }
            }
            // ---- M14/M15 EVOLUTION readout + Evolution Lab toggle ----
            let evo = colony.evolution_stats();
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "EVO: Gen {} | Born {} | Low {}",
                        evo.max_gen, evo.births, evo.depleted_count
                    ))
                    .color(Color32::from_rgb(150, 235, 200))
                    .size(11.0),
                );
                if toggle_btn(ui, st.evo_graph_open, "[Lab]").clicked() {
                    st.evo_graph_open = !st.evo_graph_open;
                }
                if toggle_btn(ui, st.roster_open, "[Bots]").clicked() {
                    st.roster_open = !st.roster_open;
                }
                // M18: [Insights] opens the Colony Overview straight on the
                // Survival Insights tab (and toggles it off when already open).
                let insights_active =
                    st.overview_open && st.overview_tab == OverviewTab::Insights;
                if toggle_btn(ui, insights_active, "[Insights]").clicked() {
                    if insights_active {
                        st.overview_open = false;
                    } else {
                        st.overview_tab = OverviewTab::Insights;
                        st.overview_open = true;
                    }
                }
            });
            ui.label(
                RichText::new(format!(
                    "Spd {:.2} Mine {:.2} Road {:.0}% Ore {:.0}%",
                    evo.avg_speed,
                    evo.avg_mining,
                    evo.avg_road_affinity * 100.0,
                    evo.avg_ore_bias * 100.0
                ))
                .color(Color32::from_rgb(140, 215, 185))
                .size(11.0),
            );
            // ---- M18: 1-line teaser for the #1 strongest survival ability on
            // this planet (cached: planet scan keyed by sculpt/network epoch,
            // ranking refreshed every INSIGHTS_REFRESH_TICKS ticks). ----
            let insights_open = st.overview_open && st.overview_tab == OverviewTab::Insights;
            if let Some(ins) = st.insights_cache.ensure(colony, insights_open)
                && let Some(top) = ins.abilities.first()
            {
                ui.label(
                    RichText::new(format!(
                        "Top Ability: {} ({:.0}/100)",
                        top.name, top.score
                    ))
                    .color(Color32::from_rgb(255, 210, 130))
                    .size(11.0),
                );
            }
            // ---- color-coded action feed (click = fly to tile) ----
            ui.separator();
            ui.label(RichText::new("Action Feed").color(Color32::from_rgb(160, 175, 195)).size(11.0));
            if st.feed.is_empty() {
                ui.label(RichText::new("(no actions yet)").color(Color32::from_rgb(120, 132, 150)).size(11.0));
            }
            for entry in st.feed.iter().take(3) {
                let tag = entry.kind.tag();
                let col = feed_color(entry.kind);
                let txt = format!("{tag} {}", entry.label);
                let resp = ui.horizontal(|ui| {
                    ui.label(RichText::new(&txt).color(col).size(11.0))
                }).response;
                if resp.clicked() && entry.tile.is_some() {
                    st.jump_request = entry.tile;
                }
            }
                });
        });

    all_edge_resize_handles(
        ctx,
        civ_id,
        civ_resp.as_ref(),
        egui::Order::Foreground,
        egui::vec2(220.0, 160.0),
        hud_rect.size(),
        st,
    );

    let civ_rect = civ_resp
        .as_ref()
        .map(|response| response.response.rect)
        .unwrap_or_else(|| {
            egui::Rect::from_min_size(
                egui::pos2(layout.col1_x, layout.top_y),
                egui::vec2(layout.col1_w, layout.civ_total_h),
            )
        });

    // ---- M16 P2 CITIES card (floating in the second right-side column): clean,
    // dedicated city list — each row glides the camera to that city and
    // shows its local bot count so the player sees WHERE the bots are. ----
    let cities_id = egui::Id::unique("cities_card_float");
    let mut cities_win = egui::Window::new("CITIES")
        .id(cities_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(panel())
        .default_pos(egui::pos2(layout.col2_x, layout.top_y))
        .default_width(layout.col2_w)
        .min_size(egui::vec2(180.0, 90.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    cities_win = apply_custom_window_rect(cities_win, cities_id, st, None);
    if st.hud_reflow_frame {
        cities_win = cities_win.current_pos(egui::pos2(layout.col2_x, layout.top_y));
    }
    let cities_resp = cities_win.show(ctx, |ui| {
            if !st.window_rects.contains_key(&cities_id) {
                ui.set_max_width(layout.col2_w);
            }
            egui::ScrollArea::vertical()
                .id_salt("cities_scroll")
                .auto_shrink([true, true])
                .max_height(if st.window_rects.contains_key(&cities_id) {
                    f32::INFINITY
                } else {
                    180.0
                })
                .show(ui, |ui| {
                let cities = colony.cities();
                // ---- M22 expedition badge: Planet #N | <class> ----
                let ptheme = colony.world.theme;
                let dynasty_badge = if colony.dynasty.planets_launched() > 0 {
                    format!(" | Dynasty: {}", colony.dynasty.planets_launched())
                } else {
                    String::new()
                };
                ui.label(
                    RichText::new(format!(
                        "Planet #{} | {}{}",
                        colony.planet_index,
                        ptheme.short_tag(),
                        dynasty_badge
                    ))
                    .color(theme_color(ptheme))
                    .strong()
                    .size(11.0),
                )
                .on_hover_text(format!("{}\n{}", ptheme.name(), ptheme.description()));
                if !colony.conquered_biomes.is_empty() {
                    let relic_count = PlanetTheme::ALL
                        .iter()
                        .filter(|theme| colony.has_relic(**theme))
                        .count();
                    let relic_tooltip = PlanetTheme::ALL
                        .iter()
                        .filter(|theme| colony.has_relic(**theme))
                        .map(|theme| {
                            let (name, bonus) = dynasty_relic_desc(*theme);
                            format!("{name}: {bonus}")
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.label(
                        RichText::new(format!("Relics: {relic_count}/5"))
                            .color(Color32::from_rgb(255, 210, 130))
                            .size(10.5),
                    )
                    .on_hover_text(relic_tooltip);
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "CITIES ({}/{})",
                            cities.len(),
                            crate::sim::MAX_CITIES
                        ))
                        .color(Color32::from_rgb(255, 200, 90))
                        .strong()
                        .size(11.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                        if ui.small_button("[Overview]").clicked() {
                            st.overview_tab = OverviewTab::CitiesWorld;
                            st.overview_open = true;
                        }
                    });
                });
                ui.separator();
                for city in &cities {
                    // Local bots within radius 14 of the hub (at-a-glance
                    // bot distribution across cities).
                    let local_bots = colony
                        .bots
                        .iter()
                        .filter(|b| crate::sim::pathfinding::heuristic(b.tile, city.hub) <= 14)
                        .count();
                    // M19 Pass B: city specialization tag next to the bot
                    // count; hover shows the full specialty + live bonus.
                    // M22 Pass B: satellite rows carry a tiny link badge —
                    // [Link] (vivid emerald-cyan) when the hub shares the
                    // capital's flat-walkable component, [Unlinked] (muted
                    // grey) otherwise.
                    let (badge, badge_col): (&str, Option<Color32>) = if city.is_capital {
                        ("", None)
                    } else if colony.same_component(colony.core_tile, city.hub) {
                        (" [Link]", Some(Color32::from_rgb(80, 255, 210)))
                    } else {
                        (" [Unlinked]", Some(Color32::from_rgb(130, 140, 155)))
                    };
                    let label = if city.is_capital {
                        format!("* {} ({local_bots}) [{}]", city.name, city.specialty.tag())
                    } else {
                        format!(
                            "{} ({local_bots}) [{}]{}",
                            city.name,
                            city.specialty.tag(),
                            badge
                        )
                    };
                    let mut text = RichText::new(&label).size(11.0);
                    if let Some(c) = badge_col {
                        text = text.color(c);
                    }
                    let resp = ui.add(egui::Button::new(text)).on_hover_text(format!(
                        "{} [{}]\n{}",
                        city.specialty.name(),
                        city.specialty.tag(),
                        if city.is_capital {
                            city.specialty.bonus_desc().to_string()
                        } else if badge_col == Some(Color32::from_rgb(80, 255, 210)) {
                            format!(
                                "{}\nBridge-connected to Capital! +20% Refining & +1 Science/tick",
                                city.specialty.bonus_desc()
                            )
                        } else {
                            format!(
                                "{}\nBuild a highway/bridge to Capital for +20% network bonus",
                                city.specialty.bonus_desc()
                            )
                        }
                    ));
                    if resp.clicked() {
                        st.jump_request = Some(city.hub);
                    }
                }
                // M22 Pass B: 1-line network bonus summary (connected cities).
                let connected = colony.connected_satellite_cities();
                if connected > 0 {
                    ui.label(
                        RichText::new(format!(
                            "Network Bonus: +{}% Refine | +{} Sci/t",
                            connected * 20,
                            connected
                        ))
                        .color(Color32::from_rgb(80, 255, 210))
                        .strong()
                        .size(10.5),
                    );
                }
                ui.separator();
                if ui.small_button("Home (colony)").clicked() {
                    st.home_request = true;
                }
            });
        });

    all_edge_resize_handles(
        ctx,
        cities_id,
        cities_resp.as_ref(),
        egui::Order::Foreground,
        egui::vec2(180.0, 90.0),
        hud_rect.size(),
        st,
    );

    let cities_rect = cities_resp
        .as_ref()
        .map(|response| response.response.rect)
        .unwrap_or_else(|| {
            egui::Rect::from_min_size(
                egui::pos2(hud_rect.right() - 590.0, hud_rect.top() + 74.0),
                egui::vec2(280.0, 180.0),
            )
        });

    // ---- Right-hand Bot Roster overview (all bots with score + attributes) ----
    let roster_rect = bot_roster_card(ctx, colony, st, civ_rect, cities_rect);

    // ---- Bottom-right clickable 360-degree Globe Minimap (shows all bots,
    // cities & roads; click or drag to rotate the globe straight to them) ----
    globe_minimap_card(ctx, colony, st, cam_focus_dir);

    // ---- M14 Bot Inspector / M13 Building+Tile Inspector ----
    if !bot_inspector(ctx, colony, st, cities_rect, roster_rect) {
        building_inspector(ctx, colony, st, cities_rect, roster_rect);
    }

    // ---- M15 Evolution Lab (live trait chart + active strains) ----
    if st.evo_graph_open {
        evo_lab_window(ctx, colony, st);
    }

    // ---- M16 P2: full Colony Overview dialog (Tab hotkey / [Overview]) ----
    if st.overview_open {
        colony_overview_window(ctx, colony, st, galaxy.map(|(sys, _)| sys));
    }

    // ---- M21 Pass B: PLANET MASTERY — STARSHIP LAUNCHED! modal ----
    if st.victory_modal_open {
        victory_modal_window(ctx, colony, st);
    }

    // ---- controls pill (above bottom dock, never overlapping) ----
    egui::Area::new(egui::Id::unique("controls_pill"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -76.0))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .show(ctx, |ui| {
            egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(12, 16, 24, 200))
                .corner_radius(8.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("LMB drag turn globe / click inspect - RMB orbit - WASD glide - Wheel zoom - Tab overview - Esc close - H home - F1 cinema - F2 map")
                            .color(Color32::from_rgb(150, 165, 185))
                            .size(11.0),
                    );
                });
        });

    // ---- stockpile rate bookkeeping ----
    if st.prev_tick != colony.tick_count {
        st.prev_tick = colony.tick_count;
        st.prev_stock = Resource::ALL.iter().map(|r| (*r, colony.stockpile.get(*r))).collect();
    }
    let _ = cam_dist;
    }); // root_ui
}
/// Compact live ecological-niche readout shared by the Lab and overview.
fn ecological_niches_ui(ui: &mut egui::Ui, counts: [usize; 4]) {
    use crate::sim::bot::EvoNiche;

    ui.separator();
    ui.label(
        RichText::new("Ecological Niches")
            .strong()
            .color(Color32::from_rgb(150, 235, 200))
            .size(11.0),
    );
    for niche in [
        EvoNiche::BridgeRunner,
        EvoNiche::TunnelDriller,
        EvoNiche::AltruistMedic,
        EvoNiche::Generalist,
    ] {
        ui.label(
            RichText::new(format!(
                "{} [{}] x{}: {}",
                niche.name(),
                niche.short_tag(),
                counts[niche as usize],
                niche.payoff_desc()
            ))
            .color(Color32::from_rgb(190, 220, 215))
            .size(9.5),
        );
    }
}

/// M15: the Evolution Lab — live trait chart over `colony.evo_history`
/// (speed / mining / road affinity / ore bias / population) + the Active
/// Strains table. ASCII-only, opaque window, opened from the CIV SCORE
/// card's `[Lab]` toggle. M19 Pass B: favored strain readout + per-strain
/// [Favor] buttons (triple parent weight in breeds).
fn evo_lab_window(ctx: &egui::Context, colony: &Colony, st: &mut HudState) {
    let modal_frame = egui::Frame::default()
        .fill(Color32::from_rgba_unmultiplied(10, 14, 22, 248))
        .stroke(Stroke::new(1.5, Color32::from_rgba_unmultiplied(110, 165, 215, 185)))
        .corner_radius(10.0)
        .inner_margin(10.0);
    let evo_id = egui::Id::unique("evolution_lab_win");
    let mut evo_win = egui::Window::new("Evolution Lab")
        .id(evo_id)
        .resizable(false)
        .movable(true)
        .collapsible(false)
        .fade_in(false)
        .order(egui::Order::Tooltip)
        .default_pos(egui::pos2(340.0, 96.0))
        .min_size(egui::vec2(360.0, 260.0))
        .frame(modal_frame);
    evo_win = apply_custom_window_rect(evo_win, evo_id, st, None);
    let evo_resp = evo_win.show(ctx, |ui| {
            let s = colony.evolution_stats();
            ui.label(
                RichText::new(format!(
                    "Gen {} | Pop {}/{} | Natural Births {} | Starved {} | Energy Shares: {} | Stopped (0% Eng): {}",
                    s.max_gen,
                    colony.bots.len(),
                    colony.bot_cap(),
                    s.natural_births,
                    s.starved,
                    s.energy_shares,
                    s.depleted_count
                ))
                .color(Color32::from_rgb(150, 235, 200))
                .size(11.0),
            );
            ecological_niches_ui(ui, s.niche_counts);
            // ---- multi-line live trait chart (280 x 110) ----
            let (chart, _) = ui.allocate_exact_size(Vec2::new(280.0, 110.0), egui::Sense::hover());
            {
                let painter = ui.painter();
                painter.rect_stroke(
                    chart,
                    4.0,
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(90, 110, 140, 170)),
                    egui::StrokeKind::Inside,
                );
                // Subtle horizontal grid lines at 0.25 / 0.50 / 0.75.
                for g in [0.25f32, 0.50, 0.75] {
                    let y = chart.bottom() - chart.height() * g;
                    painter.add(egui::Shape::LineSegment {
                        points: [egui::pos2(chart.left(), y), egui::pos2(chart.right(), y)],
                        stroke: Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 85, 105, 120)),
                    });
                }
                let hist = &colony.evo_history;
                if hist.len() >= 2 {
                    let cap = colony.bot_cap().max(1) as f32;
                    // Time-accurate x-axis from the SAMPLE TICKS (not index).
                    let t0 = hist.first().map(|s| s.tick).unwrap_or(0);
                    let t1 = hist.last().map(|s| s.tick).unwrap_or(t0);
                    let span = t1.saturating_sub(t0).max(1) as f32;
                    let x_at = |s: &crate::sim::EvoSample| {
                        chart.left() + chart.width() * s.tick.saturating_sub(t0) as f32 / span
                    };
                    let y_at = |v: f32| chart.bottom() - chart.height() * v.clamp(0.0, 1.0);
                    // (color, value extractor): Speed/Mining normalized over
                    // the 0.65..1.65 gene band, RoadAff/OreBias are 0..1
                    // fractions, Pop is pop / bot_cap.
                    type CurveFn = fn(&crate::sim::EvoSample, f32) -> f32;
                    let curves: [(Color32, CurveFn); 5] = [
                        (Color32::from_rgb(80, 220, 255), |s, _| (s.avg_speed - 0.65) / 1.0),
                        (Color32::from_rgb(255, 200, 80), |s, _| (s.avg_mining - 0.65) / 1.0),
                        (Color32::from_rgb(90, 235, 145), |s, _| s.avg_road_aff),
                        (Color32::from_rgb(235, 120, 235), |s, _| s.avg_ore_bias),
                        (Color32::from_rgb(200, 210, 225), |s, cap| s.pop as f32 / cap),
                    ];
                    for (col, f) in curves {
                        for pair in hist.windows(2) {
                            painter.add(egui::Shape::LineSegment {
                                points: [
                                    egui::pos2(x_at(&pair[0]), y_at(f(&pair[0], cap))),
                                    egui::pos2(x_at(&pair[1]), y_at(f(&pair[1], cap))),
                                ],
                                stroke: Stroke::new(1.4, col),
                            });
                        }
                    }
                } else {
                    painter.text(
                        chart.center(),
                        egui::Align2::CENTER_CENTER,
                        "collecting evolution samples...",
                        egui::FontId::monospace(10.0),
                        Color32::from_rgb(120, 132, 150),
                    );
                }
            }
            // ---- compact color-coded legend row ----
            let (legend, _) =
                ui.allocate_exact_size(Vec2::new(280.0, 14.0), egui::Sense::hover());
            {
                let painter = ui.painter();
                let mut lx = legend.left();
                for (name, col) in [
                    ("Speed", Color32::from_rgb(80, 220, 255)),
                    ("Mining", Color32::from_rgb(255, 200, 80)),
                    ("RoadAff", Color32::from_rgb(90, 235, 145)),
                    ("OreBias", Color32::from_rgb(235, 120, 235)),
                    ("Pop", Color32::from_rgb(200, 210, 225)),
                ] {
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(lx, legend.center().y - 3.0),
                            Vec2::new(8.0, 6.0),
                        ),
                        1.0,
                        col,
                    );
                    lx += 11.0;
                    painter.text(
                        egui::pos2(lx, legend.center().y),
                        egui::Align2::LEFT_CENTER,
                        name,
                        egui::FontId::monospace(9.5),
                        col,
                    );
                    lx += name.len() as f32 * 6.0 + 9.0;
                }
            }
            // ---- Active Strains (top 4 species by live bot count) ----
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Active Strains:")
                        .color(Color32::from_rgb(160, 175, 195))
                        .size(11.0),
                );
                // M19 Pass B: favored strain readout (if any).
                if let Some(sp) = &colony.favored_species {
                    ui.label(
                        RichText::new(format!("Favored: {sp}"))
                            .color(Color32::from_rgb(120, 240, 255))
                            .size(11.0)
                            .strong(),
                    );
                } else {
                    ui.label(
                        RichText::new("(no favored strain)")
                            .color(Color32::from_rgb(120, 132, 150))
                            .size(10.0),
                    );
                }
            });
            if s.top_species.is_empty() {
                ui.label(
                    RichText::new("(no living bots)")
                        .color(Color32::from_rgb(120, 132, 150))
                        .size(11.0),
                );
            }
            for (name, count, rgb) in s.top_species.iter().take(4) {
                let swatch = Color32::from_rgb(
                    (rgb[0].clamp(0.0, 1.0) * 255.0) as u8,
                    (rgb[1].clamp(0.0, 1.0) * 255.0) as u8,
                    (rgb[2].clamp(0.0, 1.0) * 255.0) as u8,
                );
                let (row, _) =
                    ui.allocate_exact_size(Vec2::new(280.0, 15.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(row.min, Vec2::new(9.0, 9.0)),
                    2.0,
                    swatch,
                );
                ui.painter().text(
                    egui::pos2(row.left() + 14.0, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{name}: {count} bots"),
                    egui::FontId::monospace(10.5),
                    Color32::from_rgb(210, 220, 235),
                );
                // M19 Pass B: [Favor] this strain (toggle).
                let favored = colony.favored_species.as_deref() == Some(name);
                let fb = ui.put(
                    egui::Rect::from_min_size(
                        egui::pos2(row.right() - 44.0, row.center().y - 7.0),
                        Vec2::new(44.0, 14.0),
                    ),
                    egui::Button::new(
                        RichText::new(if favored { "[*Favor]" } else { "[Favor]" })
                            .color(if favored {
                                Color32::from_rgb(120, 240, 255)
                            } else {
                                Color32::from_rgb(210, 220, 235)
                            })
                            .size(9.5),
                    ),
                );
                let fb = fb.on_hover_text(format!(
                    "Favor \"{name}\" breeding: triple parent weight in breeds"
                ));
                if fb.clicked() {
                    st.favor_species_request = Some(name.to_string());
                }
            }

            // ---- M28 selection pressure + two-parent gene splicer ----
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Selection Pressure");
                for pressure in crate::sim::SelectionPressure::ALL {
                    if toggle_btn(ui, colony.selection_pressure == pressure, pressure.name())
                        .clicked()
                    {
                        st.selection_pressure_request = Some(pressure);
                    }
                }
            });
            ui.label("Gene Splicer");
            let mut candidates: Vec<_> = colony.bots.iter().collect();
            candidates.sort_by(|a, b| b.fitness().total_cmp(&a.fitness()));
            for bot in candidates.into_iter().take(6) {
                ui.horizontal(|ui| {
                    ui.label(format!("#{} G{} fit {}", bot.id, bot.generation, bot.fitness() as u32));
                    if ui.small_button("[A]").clicked() {
                        st.splice_parent_a = Some(bot.id);
                    }
                    if ui.small_button("[B]").clicked() {
                        st.splice_parent_b = Some(bot.id);
                    }
                });
            }
            ui.label(format!(
                "Parent A: {} | Parent B: {}",
                st.splice_parent_a
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "-".to_string()),
                st.splice_parent_b
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "-".to_string())
            ));
            let distinct_living_parents = match (st.splice_parent_a, st.splice_parent_b) {
                (Some(a), Some(b)) => {
                    a != b
                        && colony.bots.iter().any(|bot| bot.id == a)
                        && colony.bots.iter().any(|bot| bot.id == b)
                }
                _ => false,
            };
            let can_splice = distinct_living_parents
                && crate::sim::Colony::SPLICE_COST
                    .iter()
                    .all(|&(resource, amount)| colony.stockpile.has(resource, amount));
            if ui
                .add_enabled(
                    can_splice,
                    egui::Button::new("[Splice Hybrid (6 Planks + 2 IronIngot)]"),
                )
                .clicked()
                && let (Some(a), Some(b)) = (st.splice_parent_a, st.splice_parent_b)
            {
                st.splice_request = Some((a, b));
            }
        });
    all_edge_resize_handles(
        ctx,
        evo_id,
        evo_resp.as_ref(),
        egui::Order::Tooltip,
        egui::vec2(360.0, 260.0),
        ctx.content_rect().size(),
        st,
    );
}

/// M14: Bot Inspector card (same LEFT_TOP slot as the building inspector,
/// width 225): lineage + archetype, lifespan bar, efficiency/delivered
/// ledger, the 4 genome traits and the bot's live status. Returns true when
/// a card was drawn (so the building/tile inspector stays hidden).
fn bot_inspector(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    cities_rect: egui::Rect,
    _roster_rect: egui::Rect,
) -> bool {
    let Some(id) = st.selected_bot else {
        return false;
    };
    let Some(bot) = colony.bots.iter().find(|b| b.id == id) else {
        st.selected_bot = None; // died / retired
        return false;
    };
    let g = bot.genome;
    let cap = g.carry_cap();
    let remaining = bot.max_age.saturating_sub(bot.age);
    let life_frac = (bot.age as f32 / bot.max_age.max(1) as f32).clamp(0.0, 1.0);
    // M15 P3: depleted bots read as STOPPED (awaiting charge/share);
    // awake low-energy harvesters with Chargers around read as SEEKING.
    let known_tile = colony.is_tile_discovered(bot.tile);
    let chargers_exist = discovered_value(colony, bot.tile, || {
        colony.buildings.iter().any(|b| {
            b.kind == Building::ChargingStation && colony.is_tile_discovered(b.tile)
        })
    })
    .unwrap_or(false);
    let ok_col = Color32::from_rgb(150, 235, 200);
    let (status, status_col) = if !known_tile {
        (
            "Unexplored — location contents hidden".to_string(),
            Color32::from_rgb(170, 185, 205),
        )
    } else if bot.is_depleted() {
        (
            "Stopped (Low Battery - awaiting charge/share)".to_string(),
            Color32::from_rgb(255, 95, 60),
        )
    } else if bot.kind.harvests()
        && bot.energy < crate::sim::bot::LOW_ENERGY_SEEK
        && chargers_exist
    {
        ("Seeking Charger".to_string(), Color32::from_rgb(255, 170, 80))
    } else if let Some((res, amt)) = bot.carrying {
        (
            format!("Carrying {amt}/{cap} {}", res.name()),
            ok_col,
        )
    } else if bot.mining_accum > 0.0 {
        let node = bot
            .target
            .and_then(|t| discovered_value(colony, t, || colony.world.node_at(t)).flatten())
            .map(|n| n.kind.name())
            .unwrap_or("node");
        (format!("Mining {node}"), ok_col)
    } else if discovered_value(colony, bot.tile, || {
        colony.tunnels.contains_key(&bot.tile)
    })
    .unwrap_or(false)
    {
        // M17 P2: bot is boring through a mountain tunnel right now.
        ("In Tunnel".to_string(), Color32::from_rgb(130, 200, 255))
    } else if colony.blueprints.iter().any(|bp| {
        colony.is_tile_discovered(bp.tile) && bp.tile == bot.tile
    }) || colony
        .blueprints
        .iter()
        .any(|bp| {
            colony.is_tile_discovered(bp.tile)
                && crate::sim::pathfinding::heuristic(bp.tile, bot.tile) <= 1
        })
    {
        // M17 P2: bot is on / next to a queued blueprint it is constructing.
        ("Building blueprint".to_string(), Color32::from_rgb(255, 190, 90))
    } else if !bot.path.is_empty() {
        ("Walking".to_string(), ok_col)
    } else {
        ("Idle".to_string(), ok_col)
    };
    let hud_rect = ctx.content_rect();
    let layout = RightHudLayout::compute(hud_rect);
    let bot_insp_pos = egui::pos2(
        layout.col2_x,
        (cities_rect.bottom() + 8.0).max(layout.top_y + 120.0),
    );
    let bot_insp_id = egui::Id::unique("bot_inspector");
    let mut bot_insp_win = egui::Window::new("BOT INSPECTOR")
        .id(bot_insp_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(
            egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(10, 14, 22, 240))
                .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 235, 190, 130)))
                .corner_radius(8.0)
                .inner_margin(8.0),
        )
        .default_pos(bot_insp_pos)
        .default_width(layout.col2_w)
        .min_size(egui::vec2(220.0, 140.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    bot_insp_win = apply_custom_window_rect(bot_insp_win, bot_insp_id, st, None);
    if st.hud_reflow_frame {
        bot_insp_win = bot_insp_win.current_pos(bot_insp_pos);
    }
    let bot_insp_resp = bot_insp_win.show(ctx, |ui| {
            ui.take_available_width();
            egui::ScrollArea::vertical()
                .id_salt("bot_inspector_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Bot #{} ({}) - Gen {}",
                                bot.id,
                                bot.kind.name(),
                                bot.generation
                            ))
                            .color(Color32::from_rgb(120, 235, 190))
                            .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                            if ui.button(RichText::new("[X]")).clicked() {
                                st.selected_bot = None;
                            }
                        });
                    });
                    ui.label(
                        RichText::new(format!(
                            "Trait: {} | Tile {} ({},{})",
                            g.archetype(),
                            bot.tile.face.name(),
                            bot.tile.u,
                            bot.tile.v
                        ))
                        .color(Color32::from_rgb(170, 185, 205))
                        .size(11.0),
                    );
                    // M15: SPECIES badge with the bot's strain color dot.
                    let strain = crate::sim::bot::BotGenome::strain_rgb(g.strain_hue);
                    let strain32 = Color32::from_rgb(
                        (strain[0].clamp(0.0, 1.0) * 255.0) as u8,
                        (strain[1].clamp(0.0, 1.0) * 255.0) as u8,
                        (strain[2].clamp(0.0, 1.0) * 255.0) as u8,
                    );
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(Vec2::new(10.0, 10.0), egui::Sense::hover());
                        ui.painter().rect_filled(dot, 5.0, strain32);
                        ui.label(
                            RichText::new(format!("Species: {}", g.species_name()))
                                .color(strain32)
                                .strong()
                                .size(11.0),
                        );
                    });
                    let niche = g.niche();
                    ui.label(
                        RichText::new(format!(
                            "Niche: {} [{}] | Active payoff: {}",
                            niche.name(),
                            niche.short_tag(),
                            niche.payoff_desc()
                        ))
                        .color(Color32::from_rgb(140, 225, 210))
                        .size(10.0),
                    );
                    // M15: energy bar + readout (green >= 60, yellow 25..60,
                    // red < 25, bright cyan >= 135 = reproducing!).
                    let e_col = if bot.energy >= crate::sim::bot::REPRO_ENERGY {
                        Color32::from_rgb(120, 240, 255)
                    } else if bot.energy >= 60.0 {
                        Color32::from_rgb(110, 230, 130)
                    } else if bot.energy >= 25.0 {
                        Color32::from_rgb(255, 205, 80)
                    } else {
                        Color32::from_rgb(255, 100, 90)
                    };
                    ui.label(
                        RichText::new(format!(
                            "Energy: {:.0}/{:.0}",
                            bot.energy, bot.max_energy
                        ))
                        .color(e_col)
                        .size(11.0),
                    );
                    let e_frac = (bot.energy / bot.max_energy.max(1.0)).clamp(0.0, 1.0);
                    let (resp, _) =
                        ui.allocate_exact_size(Vec2::new(205.0, 6.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        resp,
                        2.0,
                        Color32::from_rgba_unmultiplied(40, 52, 66, 255),
                    );
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            resp.min,
                            Vec2::new(resp.width() * e_frac, resp.height()),
                        ),
                        2.0,
                        e_col,
                    );
                    ui.label(
                        RichText::new(format!(
                            "Life: {remaining}/{}t (Age {})",
                            bot.max_age, bot.age
                        ))
                        .color(Color32::from_rgb(210, 220, 235))
                        .size(11.0),
                    );
                    // Lifespan bar (fills as the bot ages out).
                    let (resp, _) = ui.allocate_exact_size(Vec2::new(205.0, 6.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        resp,
                        2.0,
                        Color32::from_rgba_unmultiplied(40, 52, 66, 255),
                    );
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            resp.min,
                            Vec2::new(resp.width() * life_frac, resp.height()),
                        ),
                        2.0,
                        if life_frac > 0.8 {
                            Color32::from_rgb(255, 170, 90)
                        } else {
                            Color32::from_rgb(120, 235, 190)
                        },
                    );
                    ui.label(
                        RichText::new(format!(
                            "Efficiency: {:.1} | Delivered: {} (Val {})",
                            bot.efficiency(),
                            bot.gathered_count,
                            bot.gathered_value
                        ))
                        .color(Color32::from_rgb(255, 210, 130))
                        .size(11.0),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Speed: {:.2}x", g.speed))
                            .color(Color32::from_rgb(210, 220, 235))
                            .size(11.0),
                    );
                    ui.label(
                        RichText::new(format!("Mining: {:.2}x", g.mining_power))
                            .color(Color32::from_rgb(210, 220, 235))
                            .size(11.0),
                    );
                    ui.label(
                        RichText::new(format!("Carry Cap: {cap} (Str {:.2})", g.strength))
                            .color(Color32::from_rgb(210, 220, 235))
                            .size(11.0),
                    );
                    ui.label(
                        RichText::new(format!("Longevity: {:.2}x", g.longevity))
                            .color(Color32::from_rgb(210, 220, 235))
                            .size(11.0),
                    );
                    // M15: behavior genes (compact).
                    ui.label(
                        RichText::new(format!(
                            "Road Aff: {:.0}% | Roam: {:.2}x | Ore Bias: {:.0}%",
                            g.road_affinity * 100.0,
                            g.roam_range,
                            g.ore_bias * 100.0
                        ))
                        .color(Color32::from_rgb(210, 220, 235))
                        .size(11.0),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Status: {status} | Tier: {}", tier_name(bot.tier)))
                            .color(status_col)
                            .size(11.0),
                    );
                    // ---- M19 Pass B: god-game clone / favor strain ----
                    let species = g.species_name().to_string();
                    let favored = colony.favored_species.as_deref() == Some(species.as_str());
                    let can_clone = colony.stockpile.has(Resource::Planks, 6)
                        && colony.bots.len() < colony.bot_cap();
                    ui.separator();
                    ui.horizontal(|ui| {
                        let clone_btn = ui
                            .add_enabled(
                                can_clone,
                                egui::Button::new(RichText::new("[Clone (6P)]").size(11.0)),
                            )
                            .on_hover_text(format!(
                                "Clone bot #{id} for 6 Planks (needs room under cap {cap_n})\nGenetics + strain carry over (generation +1)",
                                cap_n = colony.bot_cap()
                            ));
                        if clone_btn.clicked() {
                            st.clone_bot_request = Some(id);
                        }
                        let favor_btn = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if favored { "[Favor Strain *]" } else { "[Favor Strain]" })
                                        .color(if favored {
                                            Color32::from_rgb(120, 240, 255)
                                        } else {
                                            Color32::from_rgb(210, 220, 235)
                                        })
                                        .size(11.0),
                                ),
                            )
                            .on_hover_text(format!(
                                "Favor \"{species}\" breeding: triple parent weight in breeds\nClick to toggle"
                            ));
                        if favor_btn.clicked() {
                            st.favor_species_request = Some(species.clone());
                        }
                        let following = st.follow_bot_id == Some(id);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if following { "[Following *]" } else { "[Follow (F)]" })
                                        .color(if following {
                                            Color32::from_rgb(120, 240, 175)
                                        } else {
                                            Color32::from_rgb(210, 220, 235)
                                        })
                                        .size(11.0),
                                ),
                            )
                            .on_hover_text("Smoothly follow this bot with the camera (F)")
                            .clicked()
                        {
                            st.follow_bot_id = if following { None } else { Some(id) };
                        }
                    });
                });
        });
    all_edge_resize_handles(
        ctx,
        bot_insp_id,
        bot_insp_resp.as_ref(),
        egui::Order::Foreground,
        egui::vec2(220.0, 140.0),
        hud_rect.size(),
        st,
    );
    true
}

/// M13: Selected Building Inspector card (anchored LEFT_TOP under the
/// Planet Card, width 225, opaque frame). Shows the placed building's
/// category / usage / cost / live status, or — when no building is
/// selected — a compact Tile Inspector (material, bot speed, resource).
fn building_inspector(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    cities_rect: egui::Rect,
    _roster_rect: egui::Rect,
) {
    let Some(sel) = st.selected_building.or(st.selected_tile) else {
        return;
    };
    let placed = colony
        .buildings
        .iter()
        .find(|b| b.tile == sel && st.selected_building.is_some());
    let hud_rect = ctx.content_rect();
    let layout = RightHudLayout::compute(hud_rect);
    let insp_pos = egui::pos2(
        layout.col2_x,
        (cities_rect.bottom() + 8.0).max(layout.top_y + 120.0),
    );
    let building_insp_id = egui::Id::unique("building_inspector");
    let mut insp_win = egui::Window::new("INSPECTOR")
        .id(building_insp_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(
            egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(10, 14, 22, 240))
                .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 200, 90, 120)))
                .corner_radius(8.0)
                .inner_margin(8.0),
        )
        .default_pos(insp_pos)
        .default_width(layout.col2_w)
        .min_size(egui::vec2(220.0, 140.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    insp_win = apply_custom_window_rect(insp_win, building_insp_id, st, None);
    if st.hud_reflow_frame {
        insp_win = insp_win.current_pos(insp_pos);
    }
    let insp_resp = insp_win.show(ctx, |ui| {
            ui.take_available_width();
            egui::ScrollArea::vertical()
                .id_salt("building_inspector_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if !colony.is_tile_discovered(sel) {
                        ui.label(format!(
                            "Tile {} ({},{})",
                            sel.face.name(),
                            sel.u,
                            sel.v
                        ));
                        ui.label("Unexplored — terrain and resources hidden");
                        if ui.button("[X]").clicked() {
                            st.selected_building = None;
                            st.selected_tile = None;
                            st.selected_bot = None;
                        }
                        return;
                    }
                    match placed {
                        Some(p) => {
                            let kind = p.kind;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} [{}]",
                                        kind.name(),
                                        kind.category()
                                    ))
                                    .color(Color32::from_rgb(255, 200, 90))
                                    .strong(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::RIGHT),
                                    |ui| {
                                        if ui.button(RichText::new("[X]")).clicked() {
                                            st.selected_building = None;
                                            st.selected_tile = None;
                                            st.selected_bot = None;
                                        }
                                    },
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "Tile: {} ({},{})",
                                    p.tile.face.name(),
                                    p.tile.u,
                                    p.tile.v
                                ))
                                .color(Color32::from_rgb(170, 185, 205))
                                .size(11.0),
                            );
                            ui.label(
                                RichText::new(format!("Usage: {}", kind.description()))
                                    .color(Color32::from_rgb(225, 232, 240))
                                    .size(11.0),
                            );
                            let cost = if kind.cost().is_empty() {
                                "Pre-built".to_string()
                            } else {
                                kind.cost()
                                    .iter()
                                    .map(|(r, n)| format!("{n} {}", r.name()))
                                    .collect::<Vec<_>>()
                                    .join(" + ")
                            };
                            ui.label(
                                RichText::new(format!("Build Cost: {cost}"))
                                    .color(Color32::from_rgb(200, 212, 228))
                                    .size(11.0),
                            );
                            ui.separator();
                            // ---- live function / status section ----
                            if let Some(res) = kind.storage_resource() {
                                let stock = colony.stockpile.get(res);
                                let inbound = colony
                                    .bots
                                    .iter()
                                    .filter(|b| {
                                        b.carrying.is_some_and(|(r, _)| r == res)
                                            && b.target == Some(p.tile)
                                    })
                                    .count();
                                ui.label(
                                    RichText::new(format!(
                                        "Stores: {} | In Stock: {stock}",
                                        res.name()
                                    ))
                                    .color(Color32::from_rgb(210, 220, 235))
                                    .size(11.0),
                                );
                                ui.label(
                                    RichText::new(format!("Haulers inbound: {inbound}"))
                                        .color(Color32::from_rgb(150, 165, 185))
                                        .size(11.0),
                                );
                            } else if matches!(
                                kind,
                                Building::Sawmill
                                    | Building::Stonecutter
                                    | Building::Smelter
                                    | Building::AetherRefinery
                            ) {
                                let inputs: &[(Resource, u32)] = match kind {
                                    Building::Sawmill => &[(Resource::Wood, 1)],
                                    Building::Stonecutter => &[(Resource::Stone, 1)],
                                    Building::Smelter => {
                                        &[(Resource::IronOre, 1), (Resource::Wood, 1)]
                                    }
                                    _ => &[(Resource::AetherCrystal, 1), (Resource::IronIngot, 1)],
                                };
                                let active = inputs
                                    .iter()
                                    .all(|(r, n)| colony.stockpile.get(*r) >= *n);
                                ui.label(
                                    RichText::new(format!("Recipe: {}", kind.recipe_summary()))
                                        .color(Color32::from_rgb(210, 220, 235))
                                        .size(11.0),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Inputs: {}",
                                        inputs
                                            .iter()
                                            .map(|(r, n)| format!(
                                                "{} {}/{}",
                                                r.name(),
                                                colony.stockpile.get(*r),
                                                n
                                            ))
                                            .collect::<Vec<_>>()
                                            .join(" | ")
                                    ))
                                    .color(Color32::from_rgb(150, 165, 185))
                                    .size(11.0),
                                );
                                ui.label(
                                    RichText::new(if active {
                                        "Status: ACTIVE"
                                    } else {
                                        "Status: WAITING FOR INPUT"
                                    })
                                    .color(if active {
                                        Color32::from_rgb(120, 230, 140)
                                    } else {
                                        Color32::from_rgb(255, 170, 90)
                                    })
                                    .size(11.0),
                                );
                            } else if kind == Building::Workshop {
                                for tier in 1..=3u8 {
                                    let recipe = recipe_for(tier)
                                        .iter()
                                        .map(|(r, n)| format!("{n} {}", r.name()))
                                        .collect::<Vec<_>>()
                                        .join(" + ");
                                    let tag = if colony.tools.crafted >= tier {
                                        "[CRAFTED]"
                                    } else if colony.tools.crafted + 1 == tier {
                                        "[NEXT]"
                                    } else {
                                        "[LOCKED]"
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{}: {recipe} {tag}",
                                            tier_name(tier)
                                        ))
                                        .color(Color32::from_rgb(210, 220, 235))
                                        .size(11.0),
                                    );
                                }
                            } else if kind == Building::ResearchLab {
                                ui.label(
                                    RichText::new("Output: +1 Science/tick")
                                        .color(Color32::from_rgb(170, 210, 255))
                                        .size(11.0),
                                );
                                match colony.tech.next() {
                                    Some(t) => ui.label(
                                        RichText::new(format!(
                                            "{} {}/{}",
                                            t.name(),
                                            colony.tech.progress,
                                            t.cost()
                                        ))
                                        .color(Color32::from_rgb(210, 220, 235))
                                        .size(11.0),
                                    ),
                                    None => ui.label(
                                        RichText::new("All tech researched")
                                            .color(Color32::from_rgb(120, 230, 140))
                                            .size(11.0),
                                    ),
                                };
                            } else if kind == Building::Road {
                                ui.label(
                                    RichText::new(
                                        "Speed: 3.00x | viaduct decks span water & valleys",
                                    )
                                    .color(Color32::from_rgb(210, 220, 235))
                                    .size(11.0),
                                );
                            } else if kind == Building::Ramp {
                                ui.label(
                                    RichText::new(
                                        "Bridges a 1-voxel step at full road speed (dh=1)",
                                    )
                                    .color(Color32::from_rgb(210, 220, 235))
                                    .size(11.0),
                                );
                            } else if kind == Building::ColonyCore {
                                ui.label(
                                    RichText::new(format!(
                                        "Bots: {}/{} | Active Tool: {} | Delivered: {}",
                                        colony.bots.len(),
                                        colony.bot_cap(),
                                        tier_name(colony.tools.effective()),
                                        colony.mined_total
                                    ))
                                    .color(Color32::from_rgb(210, 220, 235))
                                    .size(11.0),
                                );
                            } else if kind == Building::Launchpad {
                                // ---- M21 Pass B: Colony Starship assembly ----
                                let stage = colony.starship_stage.min(4);
                                ui.label(
                                    RichText::new(format!("Starship Stage: {stage}/4"))
                                        .strong()
                                        .color(Color32::from_rgb(255, 150, 90))
                                        .size(11.0),
                                );
                                // Live stage progress while under construction.
                                if let Some((s, frac)) = colony.rocket_stage_in_progress() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Building Stage {s}: {} — {}",
                                            (frac * 100.0) as u32,
                                            rocket_stage_name(s)
                                        ))
                                        .color(Color32::from_rgb(210, 220, 235))
                                        .size(11.0),
                                    );
                                    ui.add(
                                        egui::ProgressBar::new(frac)
                                            .text(format!("{:.0}%", frac * 100.0))
                                            .desired_width(200.0),
                                    );
                                }
                                if colony.starship_launched {
                                    ui.label(
                                        RichText::new("Status: LAUNCHED — Champion crew aboard!")
                                            .color(Color32::from_rgb(120, 230, 140))
                                            .size(11.0),
                                    );
                                    if ui
                                        .button(RichText::new("[Mission Summary / Deploy]").color(Color32::from_rgb(255, 200, 90)))
                                        .clicked()
                                    {
                                        st.victory_modal_open = true;
                                    }
                                } else if let Some(next) = colony.next_rocket_stage() {
                                    let afford = colony.can_afford_rocket_stage(next);
                                    let cost_txt = rocket_stage_cost(next)
                                        .iter()
                                        .map(|(r, n)| format!("{n} {}", r.name()))
                                        .collect::<Vec<_>>()
                                        .join(" + ");
                                    let resp = ui
                                        .button(RichText::new(format!(
                                            "[Build Stage {next}: {}]",
                                            rocket_stage_name(next)
                                        ))
                                        .color(if afford {
                                            Color32::from_rgb(120, 230, 140)
                                        } else {
                                            Color32::from_rgb(150, 165, 185)
                                        }))
                                        .on_hover_text(format!("Cost: {cost_txt}"));
                                    if resp.clicked() && afford {
                                        st.build_rocket_stage_request = true;
                                    }
                                } else if colony.can_launch_starship()
                                    && ui
                                        .button(RichText::new("[LAUNCH STARSHIP!]").strong().color(Color32::WHITE))
                                        .clicked()
                                {
                                    st.launch_request = true;
                                }
                            }
                            // ---- tile terrain speed under the building ----
                            ui.separator();
                            let on_road = colony.buildings.iter().any(|b| {
                                b.kind == Building::Road && b.tile == p.tile
                            });
                            let surf = colony.world.surface_block(p.tile);
                            let speed = if on_road {
                                ROAD_SPEED
                            } else {
                                surf.move_speed()
                            };
                            ui.label(
                                RichText::new(format!(
                                    "Ground: {} | Speed: {speed:.2}x",
                                    surf.name()
                                ))
                                .color(Color32::from_rgb(150, 165, 185))
                                .size(11.0),
                            );
                        }
                        None => {
                            // ---- compact Tile Inspector ----
                            ui.label(
                                RichText::new(format!(
                                    "Tile {} ({},{})",
                                    sel.face.name(),
                                    sel.u,
                                    sel.v
                                ))
                                .color(Color32::WHITE)
                                .strong(),
                            );
                            if ui.button(RichText::new("[X]")).clicked() {
                                st.selected_building = None;
                                st.selected_tile = None;
                                st.selected_bot = None;
                            }
                            let on_road = colony
                                .buildings
                                .iter()
                                .any(|b| b.kind == Building::Road && b.tile == sel);
                            let surf = colony.world.surface_block(sel);
                            let speed = if on_road { ROAD_SPEED } else { surf.move_speed() };
                            ui.label(
                                RichText::new(format!("Surface: {}", surf.name()))
                                    .color(Color32::from_rgb(225, 232, 240))
                                    .size(11.0),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Bot speed: {speed:.2}x (Road: {ROAD_SPEED:.2}x)"
                                ))
                                .color(Color32::from_rgb(210, 220, 235))
                                .size(11.0),
                            );
                            if let Some(node) = colony.world.node_at(sel) {
                                ui.label(
                                    RichText::new(format!(
                                        "Resource: {} | Tool: {} | Effort: {}t",
                                        node.kind.name(),
                                        tier_name(node.kind.min_tool_tier()),
                                        node.kind.mining_ticks()
                                    ))
                                    .color(Color32::from_rgb(255, 210, 130))
                                    .size(11.0),
                                );
                            }
                            // M17 P2: civil-engineering readout (height /
                            // surface block / deck / tunnel layers).
                            ui.label(
                                RichText::new(crate::sim::r#terraform::inspect(colony, sel))
                                    .color(Color32::from_rgb(170, 210, 255))
                                    .size(11.0),
                            );
                            // ---- M19 Pass B: Blueprint inspector ----
                            if let Some(bp) = colony.blueprints.iter().find(|b| b.tile == sel) {
                                let kind_label = match bp.kind {
                                    crate::sim::buildings::BlueprintKind::Cut { target_h } => {
                                        format!("Cut -> h={target_h}")
                                    }
                                    crate::sim::buildings::BlueprintKind::Fill { target_h } => {
                                        format!("Fill -> h={target_h}")
                                    }
                                    crate::sim::buildings::BlueprintKind::Road { .. } => {
                                        "Viaduct Road".to_string()
                                    }
                                    crate::sim::buildings::BlueprintKind::Ramp => "Ramp".to_string(),
                                    crate::sim::buildings::BlueprintKind::Tunnel { floor_h } => {
                                        format!("Tunnel -> h={floor_h}")
                                    }
                                    crate::sim::buildings::BlueprintKind::Build { kind } => {
                                        format!("Build {}", kind.name())
                                    }
                                    crate::sim::buildings::BlueprintKind::RocketStage { stage } => {
                                        // M21: physical Colony Starship stage build.
                                        format!(
                                            "Starship Stage {stage}: {}",
                                            crate::sim::buildings::rocket_stage_name(stage)
                                        )
                                    }
                                };
                                let work = bp.kind.work_required().max(0.1);
                                let pct = ((bp.progress / work) * 100.0).clamp(0.0, 100.0);
                                // A bot on/near the blueprint (or explicitly
                                // targeting it) => workable right now.
                                let workable = colony.bots.iter().any(|b| {
                                    b.target == Some(sel)
                                        || b.tile == sel
                                        || crate::sim::pathfinding::heuristic(b.tile, sel) <= 2
                                });
                                ui.separator();
                                ui.label(
                                    RichText::new(format!("Blueprint: {kind_label}"))
                                        .color(Color32::from_rgb(140, 220, 255))
                                        .strong()
                                        .size(11.0),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Progress: {pct:.0}% ({:.1}/{:.1} work ticks)",
                                        bp.progress.min(work),
                                        work
                                    ))
                                    .color(Color32::from_rgb(210, 220, 235))
                                    .size(11.0),
                                );
                                ui.label(
                                    RichText::new(if workable {
                                        "Workable (bot en route)"
                                    } else {
                                        "Waiting on materials/access"
                                    })
                                    .color(if workable {
                                        Color32::from_rgb(120, 230, 140)
                                    } else {
                                        Color32::from_rgb(255, 190, 90)
                                    })
                                    .size(11.0),
                                );
                            }
                        }
                    }
                });
        });
    all_edge_resize_handles(
        ctx,
        building_insp_id,
        insp_resp.as_ref(),
        egui::Order::Foreground,
        egui::vec2(220.0, 140.0),
        hud_rect.size(),
        st,
    );
}

/// Right-hand Bot Roster overview: scrollable list of ALL living bots with
/// strain color swatch, role, generation, fitness score, and key attributes
/// (`Spd`, `Min`, `Cap`, `Eng%`). Click any row to select that bot and fly
/// the camera directly to its tile on the 360° globe.
/// Anchored below `CIV SCORE` and bounded above `GLOBE MAP` so the right-hand
/// column fits its content without overlapping either persistent card.
fn bot_roster_card(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    _civ_rect: egui::Rect,
    _cities_rect: egui::Rect,
) -> egui::Rect {
    let hud_rect = ctx.content_rect();
    let layout = RightHudLayout::compute(hud_rect);
    let fallback = egui::Rect::from_min_size(
        egui::pos2(layout.col1_x, layout.roster_y),
        egui::vec2(layout.col1_w, 0.0),
    );
    if !st.roster_open {
        return fallback;
    }

    let available_between_civ_and_globe = layout.roster_scroll_max_h;

    let mut order: Vec<usize> = (0..colony.bots.len()).collect();
    order.sort_by(|&a, &b| {
        let ba = &colony.bots[a];
        let bb = &colony.bots[b];
        let ord = match st.roster_sort {
            BotSort::Score => bb
                .fitness()
                .partial_cmp(&ba.fitness())
                .unwrap_or(std::cmp::Ordering::Equal),
            BotSort::Gen => bb.generation.cmp(&ba.generation),
            BotSort::Energy => bb
                .energy
                .partial_cmp(&ba.energy)
                .unwrap_or(std::cmp::Ordering::Equal),
            BotSort::Speed => bb
                .genome
                .speed
                .partial_cmp(&ba.genome.speed)
                .unwrap_or(std::cmp::Ordering::Equal),
        };
        ord.then_with(|| ba.id.cmp(&bb.id))
    });

    let roster_id = egui::Id::unique("bot_roster_card");
    let mut roster_win = egui::Window::new("BOT ROSTER")
        .id(roster_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(panel())
        .default_pos(egui::pos2(layout.col1_x, layout.roster_y))
        .default_width(layout.col1_w)
        .min_size(egui::vec2(220.0, 140.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    roster_win = apply_custom_window_rect(
        roster_win,
        roster_id,
        st,
        Some(egui::vec2(layout.col1_w, layout.roster_total_h)),
    );
    if st.hud_reflow_frame {
        roster_win = roster_win.current_pos(egui::pos2(layout.col1_x, layout.roster_y));
    }
    let roster_resp = roster_win.show(ctx, |ui| {
            if !st.window_rects.contains_key(&roster_id) {
                ui.set_min_width(layout.col1_w);
                ui.set_max_width(layout.col1_w);
            }
            ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "BOT ROSTER ({}/{})",
                            colony.bots.len(),
                            colony.bot_cap()
                        ))
                        .color(Color32::from_rgb(120, 235, 190))
                        .strong()
                        .size(11.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                        if ui.small_button("[-]").clicked() {
                            st.roster_open = false;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Sort:")
                            .color(Color32::from_rgb(150, 165, 185))
                            .size(10.5),
                    );
                    for s in [BotSort::Score, BotSort::Gen, BotSort::Energy, BotSort::Speed] {
                        let active = st.roster_sort == s;
                        let resp = if active {
                            ui.add(
                                egui::Button::new(
                                    RichText::new(s.label())
                                        .color(Color32::from_rgb(10, 14, 22))
                                        .strong()
                                        .size(10.0),
                                )
                                .fill(Color32::from_rgb(110, 195, 255)),
                            )
                        } else {
                            ui.add(egui::Button::new(
                                RichText::new(s.label()).size(10.0),
                            ))
                        };
                        if resp.clicked() {
                            st.roster_sort = s;
                        }
                    }
                });
                ui.label(
                    RichText::new("Bot    G  Scr  Spd  Min C Eng")
                        .color(Color32::from_rgb(145, 160, 180))
                        .monospace()
                        .size(10.0),
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("bot_roster_scroll")
                    .auto_shrink([false, true])
                    .max_height(if st.window_rects.contains_key(&roster_id) {
                        f32::INFINITY
                    } else {
                        available_between_civ_and_globe
                    })
                    .show(ui, |ui| {
                        for idx in order {
                            let b = &colony.bots[idx];
                            let g = b.genome;
                            let role = match b.kind {
                                BotKind::Miner => 'M',
                                BotKind::Hauler => 'H',
                                BotKind::Researcher => 'R',
                            };
                            let rgb = crate::sim::bot::BotGenome::strain_rgb(g.strain_hue);
                            let swatch = Color32::from_rgb(
                                (rgb[0] * 255.0) as u8,
                                (rgb[1] * 255.0) as u8,
                                (rgb[2] * 255.0) as u8,
                            );
                            let score = b.fitness().round() as u32;
                            let eng_pct = ((b.energy / b.max_energy.max(1.0)) * 100.0).round() as u32;
                            // M15 P3: stopped (depleted) bots show STOP in
                            // bright red-amber so they jump out immediately.
                            let stopped = b.is_depleted();
                            let eng_col = if stopped {
                                Color32::from_rgb(255, 110, 60)
                            } else if !b.kind.harvests() {
                                Color32::from_rgb(150, 190, 235)
                            } else if b.energy >= crate::sim::bot::REPRO_ENERGY {
                                Color32::from_rgb(80, 235, 255)
                            } else if b.energy >= 55.0 {
                                Color32::from_rgb(120, 235, 165)
                            } else if b.energy >= 25.0 {
                                Color32::from_rgb(255, 200, 90)
                            } else {
                                Color32::from_rgb(255, 105, 95)
                            };
                            let eng_txt = if stopped {
                                "STOP".to_string()
                            } else {
                                format!("{:>3}%", eng_pct.min(100))
                            };
                            // #1: per-bot burn multiplier (road 0.45x vs
                            // off-road block x era x theme) + breed reason.
                            let on_paved = crate::sim::buildings::road_tiles(&colony.buildings).contains(&b.tile)
                                || colony.ramp_tiles().contains(&b.tile)
                                || colony.tunnels.contains_key(&b.tile);
                            let burn = b.metabolic_burn_on(
                                &colony.world,
                                on_paved,
                                colony.era.offroad_drain_mult(),
                            ) * if colony.tech.researched.contains(&Tech::BioEngineering) { 0.75 } else { 1.0 };
                            let breed = if !b.kind.harvests() {
                                "n/a".to_string()
                            } else if b.energy >= crate::sim::bot::REPRO_ENERGY
                                && b.age >= crate::sim::bot::REPRO_MIN_AGE
                                && b.repro_cooldown == 0
                                && b.gathered_count >= crate::sim::bot::REPRO_MIN_GATHERED
                            {
                                "READY".to_string()
                            } else if b.repro_cooldown > 0 {
                                format!("cooldown {}", b.repro_cooldown)
                            } else {
                                format!("E {:.0}/{:.0}", b.energy, crate::sim::bot::REPRO_ENERGY)
                            };
                            let selected = st.selected_bot == Some(b.id);
                            let line = format!(
                                "#{:<3}{} {:>2} {:>4} {:.2} {:.2} {} {}",
                                b.id,
                                role,
                                b.generation,
                                score.min(9999),
                                g.speed,
                                g.mining_power,
                                g.carry_cap(),
                                eng_txt,
                            );
                            let row = ui.horizontal(|ui| {
                                let (sw, _) = ui.allocate_exact_size(
                                    Vec2::new(7.0, 11.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(sw, 2.0, swatch);
                                let text_col = if selected {
                                    Color32::from_rgb(255, 225, 110)
                                } else {
                                    eng_col
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&line)
                                            .color(text_col)
                                            .monospace()
                                            .size(10.0),
                                    )
                                    .sense(egui::Sense::click()),
                                )
                            });
                            let clicked = row.inner.clicked() || row.response.clicked();
                            row.inner.on_hover_text(format!(
                                "Bot #{} ({}) - Gen {} - {}\nScore: {} | Eff: {:.1} | Delivered: {}\nSpd {:.2}x | Mine {:.2}x | Cap {} | Lon {:.2}x\nRoad {:.0}% | Roam {:.2}x | Ore {:.0}%\nEnergy: {:.0}/{:.0} | Age: {}/{}\nBurn: {:.2} E/t ({})\nBreed: {}\nClick to select & fly to bot",
                                b.id,
                                b.kind.name(),
                                b.generation,
                                g.species_name(),
                                score,
                                b.efficiency(),
                                b.gathered_count,
                                g.speed,
                                g.mining_power,
                                g.carry_cap(),
                                g.longevity,
                                g.road_affinity * 100.0,
                                g.roam_range,
                                g.ore_bias * 100.0,
                                b.energy,
                                b.max_energy,
                                b.age,
                                b.max_age,
                                burn,
                                if on_paved { "ROAD 0.45x" } else { "off-road" },
                                breed,
                            ));
                            if clicked {
                                st.selected_bot = Some(b.id);
                                st.selected_building = None;
                                st.selected_tile = None;
                                st.jump_request = Some(b.tile);
                            }
                        }
                    });
        });
    all_edge_resize_handles(
        ctx,
        roster_id,
        roster_resp.as_ref(),
        egui::Order::Foreground,
        egui::vec2(220.0, 140.0),
        hud_rect.size(),
        st,
    );
    roster_resp
        .map(|response| response.response.rect)
        .unwrap_or(fallback)
}

/// #1: Colony Metabolism — makes the energy / road-burn / breeding-eligibility
/// loop legible: colony energy summary, the growth-loop diagram, and a
/// per-bot table of burn multiplier (road 0.45x vs off-road block x era x
/// theme) + breeding readiness (energy / age / gathered / cooldown).
fn overview_metabolism_tab(ui: &mut egui::Ui, colony: &Colony, _st: &mut HudState) {
    use crate::sim::bot::{MAX_ENERGY, REPRO_ENERGY, REPRO_MIN_AGE, REPRO_MIN_GATHERED};
    let roads: std::collections::HashSet<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::Road && colony.is_tile_discovered(b.tile))
        .map(|b| b.tile)
        .collect();
    let ramps: std::collections::HashSet<TileCoord> = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::Ramp && colony.is_tile_discovered(b.tile))
        .map(|b| b.tile)
        .collect();
    let on_paved = |t: TileCoord| {
        colony.is_tile_discovered(t)
            && (roads.contains(&t) || ramps.contains(&t) || colony.tunnels.contains_key(&t))
    };
    let era_drain = colony.era.offroad_drain_mult();
    let theme_drain = colony.world.theme.offroad_drain_mult();
    let bio_eng = colony.tech.researched.contains(&Tech::BioEngineering);
    let burn_mult = if bio_eng { 0.75 } else { 1.0 };

    let bots = &colony.bots;
    let n = bots.len();
    let (sum_e, min_e, max_e) = if n == 0 {
        (0.0, 0.0, 0.0)
    } else {
        let mut s = 0.0;
        let mut mn = f32::MAX;
        let mut mx = f32::MIN;
        for b in bots {
            s += b.energy;
            mn = mn.min(b.energy);
            mx = mx.max(b.energy);
        }
        (s / n as f32, mn, mx)
    };
    let eligible = bots
        .iter()
        .filter(|b| {
            b.kind.harvests()
                && b.energy >= REPRO_ENERGY
                && b.age >= REPRO_MIN_AGE
                && b.repro_cooldown == 0
                && b.gathered_count >= REPRO_MIN_GATHERED
        })
        .count();
    let depleted = bots.iter().filter(|b| b.is_depleted()).count();
    let on_road = bots
        .iter()
        .filter(|b| colony.is_tile_discovered(b.tile) && on_paved(b.tile))
        .count();
    let unexplored = bots
        .iter()
        .filter(|b| !colony.is_tile_discovered(b.tile))
        .count();
    let off_road = n.saturating_sub(on_road + unexplored);
    let paved_tiles = roads.len() + ramps.len();
    let known_city_hubs = colony
        .city_hubs()
        .into_iter()
        .filter(|tile| colony.is_tile_discovered(*tile))
        .count();
    let known_bot_cap = (crate::sim::actions::BOT_CAP
        + known_city_hubs
            .saturating_sub(1)
            .saturating_mul(crate::sim::BOT_CAP_PER_CITY))
    .min(crate::sim::MAX_BOT_CAP);

    ui.label(
        RichText::new("COLONY METABOLISM")
            .strong()
            .size(13.0)
            .color(Color32::from_rgb(120, 235, 190)),
    );
    ui.label(
        RichText::new(format!(
            "Bots {}/{}  |  AvgE {:.0}  min {:.0}  max {:.0}  (cap {:.0})  |  Eligible-to-breed {}  |  Depleted {}",
            n,
            known_bot_cap,
            sum_e,
            min_e,
            max_e,
            MAX_ENERGY,
            eligible,
            depleted,
        ))
        .color(Color32::from_rgb(205, 215, 230))
        .size(11.0),
    );
    ui.label(
        RichText::new(format!(
            "Roads: {} paved tiles  |  {} bots on-road (burn x0.45)  |  {} off-road  |  {} unexplored",
            paved_tiles,
            on_road,
            off_road,
            unexplored,
        ))
        .color(Color32::from_rgb(205, 215, 230))
        .size(11.0),
    );
    ui.label(
        RichText::new(format!(
            "Era {} x{:.2} off-road drain  |  theme x{:.2}  |  Bio-Eng burn x{:.2}",
            colony.era.name(),
            era_drain,
            theme_drain,
            burn_mult,
        ))
        .color(Color32::from_rgb(170, 210, 255))
        .size(10.5),
    );
    ui.separator();
    ui.label(
        RichText::new("THE GROWTH LOOP")
            .strong()
            .color(Color32::from_rgb(255, 200, 90))
            .size(11.5),
    );
    ui.monospace(format!(
        " deposits -> energy -> breed (>={REPRO_ENERGY:.0} E, age>={REPRO_MIN_AGE}, gathered>={REPRO_MIN_GATHERED})\n\
         -> haul -> roads -> burn x0.45 -> more energy\n\
         live: {on_road}/{n} on-road | {eligible} eligible now | era x{era_drain:.2} off-road drain",
    ));
    ui.separator();
    ui.label(
        RichText::new("PER-BOT BURN & BREEDING (sorted by energy)")
            .strong()
            .color(Color32::from_rgb(120, 235, 190))
            .size(11.5),
    );
    ui.label(
        RichText::new("Bot   Eng%   Burn E/t            Breed status")
            .monospace()
            .color(Color32::from_rgb(145, 160, 180))
            .size(10.0),
    );
    ui.separator();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        bots[b]
            .energy
            .partial_cmp(&bots[a].energy)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| bots[a].id.cmp(&bots[b].id))
    });
    egui::ScrollArea::vertical()
        .id_salt("metabolism_bots")
        .max_height(300.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for idx in order {
                let b = &bots[idx];
                let known_tile = colony.is_tile_discovered(b.tile);
                let on = known_tile && on_paved(b.tile);
                let burn = if known_tile {
                    b.metabolic_burn_on(&colony.world, on, era_drain) * burn_mult
                } else {
                    0.0
                };
                let eng_pct = ((b.energy / b.max_energy.max(1.0)) * 100.0).round() as u32;
                let eng_col = if b.is_depleted() {
                    Color32::from_rgb(255, 110, 60)
                } else if b.energy >= REPRO_ENERGY {
                    Color32::from_rgb(80, 235, 255)
                } else if b.energy >= 55.0 {
                    Color32::from_rgb(120, 235, 165)
                } else if b.energy >= 25.0 {
                    Color32::from_rgb(255, 200, 90)
                } else {
                    Color32::from_rgb(255, 105, 95)
                };
                let (burn_col, burn_txt) = if !known_tile {
                    (
                        Color32::from_rgb(170, 185, 205),
                        "  -- Unexplored".to_string(),
                    )
                } else if on {
                    (
                        Color32::from_rgb(80, 235, 255),
                        format!("{burn:>5.2} ROAD"),
                    )
                } else {
                    let blk = colony.world.surface_block(b.tile);
                    (
                        Color32::from_rgb(255, 170, 110),
                        format!("{burn:>5.2} {} {}", blk.name(), blk.energy_drain_mult()),
                    )
                };
                let (breed_col, breed_txt) = if !b.kind.harvests() {
                    (Color32::from_rgb(150, 190, 235), "n/a (non-harvester)".to_string())
                } else if b.energy >= REPRO_ENERGY
                    && b.age >= REPRO_MIN_AGE
                    && b.repro_cooldown == 0
                    && b.gathered_count >= REPRO_MIN_GATHERED
                {
                    (Color32::from_rgb(80, 235, 165), "READY".to_string())
                } else if b.repro_cooldown > 0 {
                    (
                        Color32::from_rgb(255, 200, 90),
                        format!("cooldown {}", b.repro_cooldown),
                    )
                } else if b.age < REPRO_MIN_AGE {
                    (
                        Color32::from_rgb(255, 200, 90),
                        format!("age {}/{}", b.age, REPRO_MIN_AGE),
                    )
                } else if b.gathered_count < REPRO_MIN_GATHERED {
                    (
                        Color32::from_rgb(255, 200, 90),
                        format!("gathered {}/{}", b.gathered_count, REPRO_MIN_GATHERED),
                    )
                } else {
                    (
                        Color32::from_rgb(255, 140, 90),
                        format!("E {:.0}/{REPRO_ENERGY:.0}", b.energy),
                    )
                };
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("#{:<3}", b.id))
                                .monospace()
                                .size(10.0),
                        ),
                    );
                    let (bar, _) =
                        ui.allocate_exact_size(Vec2::new(46.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, 2.0, Color32::from_rgb(40, 50, 64));
                    let frac = (b.energy / b.max_energy.max(1.0)).clamp(0.0, 1.0);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            bar.min,
                            Vec2::new(bar.width() * frac, bar.height()),
                        ),
                        2.0,
                        eng_col,
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{:>3}%", eng_pct.min(100)))
                                .monospace()
                                .color(eng_col)
                                .size(10.0),
                        ),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{} E/t", burn_txt))
                                .monospace()
                                .color(burn_col)
                                .size(10.0),
                        ),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&breed_txt)
                                .monospace()
                                .color(breed_col)
                                .size(10.0),
                        ),
                    );
                });
            }
        });
}

/// M16 P2: the full Colony Overview dialog — a crisp, centered, opaque
/// window with a summary header, a 5-tab bar and a scrollable body:
/// Buildings (complete building map + [Build]/[Locate] actions),
/// Resources (4-tier supply chain + terrain speeds), Tech & Quests,
/// Bots & Evolution and Cities & World. ASCII-only glyphs throughout.
fn colony_overview_window(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    galaxy_sys: Option<&crate::render::galaxy::GalaxySystem>,
) {
    let modal_frame = egui::Frame::default()
        .fill(Color32::from_rgba_unmultiplied(10, 14, 22, 255))
        .stroke(Stroke::new(1.5, Color32::from_rgba_unmultiplied(110, 165, 215, 190)))
        .corner_radius(10.0)
        .inner_margin(12.0);
    let overview_id = egui::Id::unique("colony_overview_win");
    let mut overview_win = egui::Window::new("Colony Overview")
        .id(overview_id)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .movable(true)
        .fade_in(false)
        .min_size(egui::vec2(440.0, 320.0))
        .order(egui::Order::Tooltip)
        .frame(modal_frame);
    if !st.window_rects.contains_key(&overview_id) {
        overview_win = overview_win.anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO);
    }
    overview_win = apply_custom_window_rect(overview_win, overview_id, st, None);
    let overview_resp = overview_win.show(ctx, |ui| {
            if !st.window_rects.contains_key(&overview_id) {
                ui.set_width(720.0);
            }
            // ---- header banner: summary strip + right-aligned [Close] ----
            let civ = score::CivScore::compute(colony);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Colony Overview")
                        .strong()
                        .size(15.0)
                        .color(Color32::from_rgb(255, 200, 90)),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!(
                        "Terran | Cities {}/{} | Bots {}/{} | Civ Score {} | Tool: {}",
                        colony.cities().len(),
                        crate::sim::MAX_CITIES,
                        colony.bots.len(),
                        colony.bot_cap(),
                        score::commas(civ.total),
                        crate::sim::tools::tier_name(colony.tools.effective()),
                    ))
                    .color(Color32::from_rgb(205, 215, 230))
                    .size(11.0),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                    if ui.button(RichText::new("[Close (Esc)]")).clicked() {
                        st.overview_open = false;
                    }
                });
            });
            ui.separator();
            // ---- tab bar (5 clear buttons) ----
            ui.horizontal(|ui| {
                for tab in [
                    OverviewTab::Buildings,
                    OverviewTab::Resources,
                    OverviewTab::TechQuests,
                    OverviewTab::BotsEvo,
                    OverviewTab::CitiesWorld,
                    OverviewTab::Insights,
                    OverviewTab::Metabolism,
                    OverviewTab::Dynasty,
                ] {
                    if toggle_btn(ui, st.overview_tab == tab, &format!("[{}]", tab.label())).clicked() {
                        st.overview_tab = tab;
                    }
                }
            });
            ui.separator();
            // ---- scrollable body ----
            egui::ScrollArea::vertical()
                .id_salt("colony_overview_body")
                .max_height(if st.window_rects.contains_key(&overview_id) {
                    f32::INFINITY
                } else {
                    410.0
                })
                .show(ui, |ui| match st.overview_tab {
                    OverviewTab::Buildings => overview_buildings_tab(ui, colony, st),
                    OverviewTab::Resources => overview_resources_tab(ui, colony),
                    OverviewTab::TechQuests => overview_tech_quests_tab(ui, colony),
                    OverviewTab::BotsEvo => overview_bots_evo_tab(ui, colony, st),
                    OverviewTab::CitiesWorld => overview_cities_world_tab(ui, colony, st),
                    OverviewTab::Insights => overview_insights_tab(ui, colony, st),
                    OverviewTab::Metabolism => overview_metabolism_tab(ui, colony, st),
                    OverviewTab::Dynasty => overview_dynasty_tab(ui, colony, st, galaxy_sys),
                });
        });
    all_edge_resize_handles(
        ctx,
        overview_id,
        overview_resp.as_ref(),
        egui::Order::Tooltip,
        egui::vec2(440.0, 320.0),
        ctx.content_rect().size(),
        st,
    );
}

/// M21 Pass B: the PLANET MASTERY — STARSHIP LAUNCHED! mission-complete
/// modal. Clean opaque top-layer window (Order::Tooltip, fade_in(false),
/// ASCII-only): mission stats card + the 4 champion seed-crew genomes +
/// [Deploy Crew to New Planet] / [Keep Exploring This Planet].
fn victory_modal_window(ctx: &egui::Context, colony: &Colony, st: &mut HudState) {
    let modal_frame = egui::Frame::default()
        .fill(Color32::from_rgba_unmultiplied(10, 14, 22, 252))
        .stroke(Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 200, 90, 200)))
        .corner_radius(10.0)
        .inner_margin(12.0);
    // Planet archetype from the cached insights (if available).
    let archetype = st
        .insights_cache
        .ensure(colony, false)
        .map(|i| i.planet.archetype)
        .unwrap_or("Unknown");
    egui::Window::new("Planet Mastery")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fade_in(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .order(egui::Order::Tooltip)
        .frame(modal_frame)
        .show(ctx, |ui| {
            ui.set_width(470.0);
            ui.label(
                RichText::new("PLANET MASTERY — STARSHIP LAUNCHED!")
                    .strong()
                    .size(15.0)
                    .color(Color32::from_rgb(255, 200, 90)),
            );
            ui.separator();
            // ---- Mission stats card ----
            let day = colony.launch_day.unwrap_or_else(|| colony.day_number());
            let final_score = colony
                .launch_civ_score
                .unwrap_or_else(|| score::CivScore::compute(colony).total);
            ui.label(
                RichText::new(format!("Days Elapsed: Day {day}"))
                    .color(Color32::from_rgb(210, 220, 235))
                    .size(11.5),
            );
            ui.label(
                RichText::new(format!("Final Civ Score: {}", score::commas(final_score)))
                    .strong()
                    .color(Color32::from_rgb(255, 200, 90))
                    .size(12.0),
            );
            ui.label(
                RichText::new(format!(
                    "Cities Founded: {} | Max Generation: Gen {} | Born: {}",
                    colony.cities().len(),
                    colony.max_generation,
                    colony.births_total
                ))
                .color(Color32::from_rgb(210, 220, 235))
                .size(11.0),
            );
            ui.label(
                RichText::new(format!("Planet Archetype: {archetype}"))
                    .color(OV_CYAN)
                    .size(11.0),
            );
            // ---- M22: conquered planet class + expedition counter ----
            let ptheme = colony.world.theme;
            ui.label(
                RichText::new(format!(
                    "Planet #{} Conquered ({})",
                    colony.planet_index,
                    ptheme.name()
                ))
                .color(theme_color(ptheme))
                .strong()
                .size(11.5),
            )
            .on_hover_text(ptheme.description());
            ui.separator();
            // ---- Starship seed crew (top 4 evolved champion bots) ----
            ui.label(
                RichText::new("STARSHIP SEED CREW (TOP 4 EVOLVED CHAMPION BOTS)")
                    .strong()
                    .color(Color32::from_rgb(190, 205, 225))
                    .size(11.5),
            );
            ui.label(
                RichText::new("These 4 champion genomes will hatch as Gen + 1 founders on your next planet!")
                    .color(OV_GRAY)
                    .size(10.0),
            );
            for (i, (genome, generation, species)) in colony.starship_crew.iter().enumerate() {
                let swatch = crate::sim::bot::BotGenome::strain_rgb(genome.strain_hue);
                let col = Color32::from_rgb(
                    (swatch[0] * 255.0) as u8,
                    (swatch[1] * 255.0) as u8,
                    (swatch[2] * 255.0) as u8,
                );
                ui.horizontal(|ui| {
                    // Strain color swatch.
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(10.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 2.0, col);
                    ui.label(
                        RichText::new(format!("{}. {species} (Gen {generation})", i + 1))
                            .color(col)
                            .strong()
                            .size(11.0),
                    );
                });
                ui.label(
                    RichText::new(format!(
                        "   Spd {:.2}x | Mine {:.2}x | Cap {} | Road {:.0}% | Roam {:.2}x | Ore {:.0}%",
                        genome.speed,
                        genome.mining_power,
                        genome.carry_cap(),
                        genome.road_affinity * 100.0,
                        genome.roam_range,
                        genome.ore_bias * 100.0,
                    ))
                    .color(OV_TEXT)
                    .size(10.0),
                );
            }
            ui.separator();
            let dynasty = &colony.dynasty;
            let fastest = dynasty
                .fastest_launch_day
                .map(|day| format!("Day {day}"))
                .unwrap_or_else(|| "--".to_string());
            let multi = dynasty
                .multi_planet_lineages()
                .into_iter()
                .map(|(name, count)| format!("{name} ({count} planets)"))
                .collect::<Vec<_>>()
                .join(", ");
            let multi = if multi.is_empty() { "--".to_string() } else { multi };
            egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(18, 28, 38, 255))
                .stroke(Stroke::new(1.0, Color32::from_rgb(110, 195, 180)))
                .corner_radius(6.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Dynasty Record")
                            .strong()
                            .color(Color32::from_rgb(120, 240, 220))
                            .size(11.0),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Launches: {} | Fastest: {} | Cumulative Generations: {}",
                            dynasty.planets_launched(),
                            fastest,
                            dynasty.cumulative_generations
                        ))
                        .color(OV_TEXT)
                        .size(10.0),
                    );
                    ui.label(
                        RichText::new(format!("Multi-planet lineages: {multi}"))
                            .color(OV_TEXT)
                            .size(10.0),
                    );
                });
            // ---- M22: Destination Planet Class selector (1 row) ----
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Destination Planet Class:")
                        .color(OV_GRAY)
                        .size(10.5),
                );
                let auto_active = st.next_planet_theme.is_none();
                let auto_btn = egui::Button::new(
                    RichText::new("[Auto]")
                        .size(10.5)
                        .color(if auto_active {
                            Color32::from_rgb(8, 30, 26)
                        } else {
                            OV_TEXT
                        }),
                )
                .fill(if auto_active {
                    Color32::from_rgb(35, 210, 170)
                } else {
                    Color32::from_rgba_unmultiplied(40, 50, 66, 255)
                });
                if ui.add(auto_btn).clicked() {
                    st.next_planet_theme = None;
                }
                for &t in &PlanetTheme::ALL {
                    let active = st.next_planet_theme == Some(t);
                    let btn = egui::Button::new(
                        RichText::new(format!("[{}]", t.short_tag()))
                            .size(10.5)
                            .strong()
                            .color(if active {
                                Color32::from_rgb(8, 30, 26)
                            } else {
                                theme_color(t)
                            }),
                    )
                    .fill(if active {
                        theme_color(t)
                    } else {
                        Color32::from_rgba_unmultiplied(40, 50, 66, 255)
                    });
                    let resp = ui.add(btn).on_hover_text(format!("{} — {}", t.name(), t.description()));
                    if resp.clicked() {
                        st.next_planet_theme = Some(t);
                    }
                }
            });
            // ---- Action buttons ----
            ui.horizontal(|ui| {
                // Vivid emerald-cyan highlighted deploy button.
                let deploy = egui::Button::new(
                    RichText::new("[Deploy Crew to New Planet]")
                        .strong()
                        .color(Color32::from_rgb(8, 30, 26)),
                )
                .fill(Color32::from_rgb(35, 210, 170));
                if ui.add(deploy).clicked() {
                    st.deploy_new_planet_request = true;
                    st.victory_modal_open = false;
                    st.victory_modal_shown = true;
                }
                if ui
                    .button(RichText::new("[Choose Destination in Galaxy]").color(OV_CYAN))
                    .clicked()
                {
                    st.toggle_galaxy_request = true;
                    st.victory_modal_open = false;
                }
                if ui
                    .button(RichText::new("[Keep Exploring This Planet]").color(Color32::from_rgb(205, 215, 230)))
                    .clicked()
                {
                    st.victory_modal_open = false;
                    st.victory_modal_shown = true;
                }
            });
        });
}

/// Colors shared by the overview tabs (ASCII palette).
const OV_GREEN: Color32 = Color32::from_rgb(110, 235, 130);
const OV_AMBER: Color32 = Color32::from_rgb(255, 190, 90);
const OV_CYAN: Color32 = Color32::from_rgb(90, 220, 255);
const OV_GRAY: Color32 = Color32::from_rgb(150, 165, 185);
const OV_TEXT: Color32 = Color32::from_rgb(210, 220, 235);

/// `Dynasty` tab: live star-system empire, relic unlocks and departed-planet log.
fn overview_dynasty_tab(
    ui: &mut egui::Ui,
    colony: &Colony,
    st: &mut HudState,
    galaxy_sys: Option<&crate::render::galaxy::GalaxySystem>,
) {
    if let Some(sys) = galaxy_sys {
        ui.group(|ui| {
            let owned = sys.planets.iter().filter(|p| p.colonized).count();
            ui.label(
                RichText::new(format!(
                    "Live Star-System Empire -- {} Worlds | Dyson Ring {}/{}",
                    owned,
                    colony.dyson_nodes,
                    Colony::DYSON_MAX_NODES
                ))
                .strong()
                .color(OV_CYAN),
            );
            ui.add_space(4.0);
            for (idx, planet) in sys.planets.iter().enumerate() {
                if !planet.colonized {
                    continue;
                }
                let export = Colony::biome_export_resource(planet.theme).name();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} ({}) -- Export: {}",
                            planet.name,
                            planet.theme.name(),
                            export
                        ))
                        .color(theme_color(planet.theme)),
                    );
                    if planet.is_current {
                        ui.label(RichText::new("[CURRENT]").strong().color(OV_GREEN));
                    } else if ui.small_button("[Travel]").clicked() {
                        st.travel_to_galaxy_planet_request = Some(idx);
                        st.overview_open = false;
                    }
                });
            }
        });
        ui.add_space(6.0);
    }
    ui.group(|ui| {
        ui.label(RichText::new("Dynasty Relics").strong().color(OV_AMBER));
        ui.add_space(4.0);
        for theme in PlanetTheme::ALL {
            let unlocked = colony.has_relic(theme);
            let (relic_name, bonus) = dynasty_relic_desc(theme);
            let state = if unlocked { "[x]" } else { "[ ]" };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(state)
                        .monospace()
                        .color(if unlocked { OV_AMBER } else { OV_GRAY }),
                );
                ui.label(
                    RichText::new(format!("{} | {} | {}", theme.name(), relic_name, bonus))
                        .color(if unlocked { OV_TEXT } else { OV_GRAY })
                        .size(10.5),
                );
            });
        }
    });

    ui.add_space(8.0);
    ui.group(|ui| {
        ui.label(RichText::new("Launched Planets").strong().color(OV_AMBER));
        ui.add_space(4.0);
        if colony.planet_history.is_empty() {
            ui.label(
                RichText::new("(Launch your first Starship to begin your Dynasty!)")
                    .color(OV_GRAY),
            );
        } else {
            egui::Grid::new("dynasty_launched_planets")
                .num_columns(5)
                .spacing([18.0, 4.0])
                .show(ui, |ui| {
                    for header in ["Planet #", "Biome", "Launch Tick", "Gen", "Bots"] {
                        ui.label(
                            RichText::new(header)
                                .monospace()
                                .strong()
                                .color(OV_GRAY),
                        );
                    }
                    ui.end_row();
                    for record in &colony.planet_history {
                        ui.label(
                            RichText::new(record.planet_index.to_string())
                                .monospace()
                                .color(OV_TEXT),
                        );
                        ui.label(
                            RichText::new(record.theme.name())
                                .monospace()
                                .color(OV_TEXT),
                        );
                        ui.label(
                            RichText::new(record.launch_tick.to_string())
                                .monospace()
                                .color(OV_TEXT),
                        );
                        ui.label(
                            RichText::new(record.champion_gen.to_string())
                                .monospace()
                                .color(OV_TEXT),
                        );
                        ui.label(
                            RichText::new(record.bots_at_launch.to_string())
                                .monospace()
                                .color(OV_TEXT),
                        );
                        ui.end_row();
                    }
                });
        }
    });
}

/// `Buildings` tab: complete building map — every one of the 15 buildings
/// grouped under 4 bold headers with built counts, buildability badges,
/// costs, recipes/effects and one-click [Build] / [Locate] actions.
fn overview_buildings_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    let cities = colony.cities().len();
    let groups: [(&str, &[Building]); 4] = [
        (
            "Cities & Hubs",
            &[Building::ColonyCore, Building::CityHub],
        ),
        (
            "Resource Storage",
            &[
                Building::WoodStorage,
                Building::StoneStorage,
                Building::OreStorage,
                Building::CrystalStorage,
            ],
        ),
        (
            "Refiners & Crafting",
            &[
                Building::Sawmill,
                Building::Stonecutter,
                Building::Smelter,
                Building::AetherRefinery,
                Building::Workshop,
            ],
        ),
        (
            "Science, Energy & Logistics",
            &[
                Building::ResearchLab,
                Building::ChargingStation,
                Building::Road,
                Building::Ramp,
            ],
        ),
    ];
    for (header, kinds) in groups {
        ui.add_space(4.0);
        ui.label(RichText::new(header).strong().color(Color32::from_rgb(190, 205, 225)));
        for &kind in kinds {
            let built: Vec<TileCoord> = colony
                .buildings
                .iter()
                .filter(|b| b.kind == kind)
                .map(|b| b.tile)
                .collect();
            ui.group(|ui| {
                // ---- name + built count + status badge ----
                ui.horizontal(|ui| {
                    ui.label(RichText::new(kind.name()).strong().size(12.0));
                    ui.label(
                        RichText::new(format!("Built: {}", built.len()))
                            .color(OV_TEXT)
                            .size(11.0),
                    );
                    if kind == Building::ColonyCore {
                        ui.label(
                            RichText::new("[Starter Hub]")
                                .color(OV_CYAN)
                                .size(11.0)
                                .strong(),
                        );
                    } else if kind == Building::CityHub && cities >= crate::sim::MAX_CITIES {
                        ui.label(
                            RichText::new(format!(
                                "[Max {}/{}]",
                                cities,
                                crate::sim::MAX_CITIES
                            ))
                            .color(OV_GRAY)
                            .size(11.0),
                        );
                    } else {
                        let missing: Vec<String> = kind
                            .cost()
                            .iter()
                            .filter(|(r, n)| colony.stockpile.get(*r) < *n)
                            .map(|(r, n)| format!("{n} {}", r.name()))
                            .collect();
                        if missing.is_empty() {
                            ui.label(
                                RichText::new("[Can Build]")
                                    .color(OV_GREEN)
                                    .size(11.0)
                                    .strong(),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("[Need: {}]", missing.join(", ")))
                                    .color(OV_AMBER)
                                    .size(11.0),
                            );
                        }
                    }
                });
                // ---- cost + recipe / effect ----
                let cost_txt = kind
                    .cost()
                    .iter()
                    .map(|(r, n)| format!("{n} {}", r.name()))
                    .collect::<Vec<_>>()
                    .join(" + ");
                ui.label(
                    RichText::new(format!("Cost: {}", if cost_txt.is_empty() {
                        "Free (pre-built)".to_string()
                    } else {
                        cost_txt
                    }))
                    .color(OV_TEXT)
                    .size(10.5),
                );
                ui.label(
                    RichText::new(format!(
                        "Effect: {} | {}",
                        kind.recipe_summary(),
                        kind.description()
                    ))
                    .color(OV_GRAY)
                    .size(10.0),
                );
                // ---- one-click actions ----
                ui.horizontal(|ui| {
                    if kind != Building::ColonyCore && ui.button("[Build]").clicked() {
                        st.tool = Tool::Build(kind);
                        st.build_reason = None;
                        st.overview_open = false;
                    }
                    if !built.is_empty() && ui.button("[Locate]").clicked() {
                        // Cycle through built instances via locate_building_idx.
                        let idx = st.locate_building_idx % built.len();
                        st.jump_request = Some(built[idx]);
                        st.selected_building = Some(built[idx]);
                        st.selected_tile = Some(built[idx]);
                        st.overview_open = false;
                        st.locate_building_idx = st.locate_building_idx.wrapping_add(1);
                    }
                });
            });
        }
    }
}

/// `Resources` tab: live planet census + the 4-tier supply-chain table
/// (Tier 0..3) + the terrain speed reference footer.
fn overview_resources_tab(ui: &mut egui::Ui, colony: &Colony) {
    ui.label(
        RichText::new("4-TIER SUPPLY CHAIN & PLANET CENSUS")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let count_kind = |k: Block| colony.known_nodes().filter(|n| n.kind == k).count();
    let count_b = |k: Building| colony.buildings.iter().filter(|b| b.kind == k).count();
    let tool = colony.tools.effective();
    let rows: [(Resource, Resource, u8, Block, Building, Building, &str); 4] = [
        (
            Resource::Wood,
            Resource::Planks,
            0,
            Block::Wood,
            Building::WoodStorage,
            Building::Sawmill,
            "1 Wood -> 2 Planks",
        ),
        (
            Resource::Stone,
            Resource::StoneBrick,
            1,
            Block::Stone,
            Building::StoneStorage,
            Building::Stonecutter,
            "1 Stone -> 2 Bricks",
        ),
        (
            Resource::IronOre,
            Resource::IronIngot,
            2,
            Block::IronOre,
            Building::OreStorage,
            Building::Smelter,
            "1 Ore + 1 Wood -> 2 Ingots",
        ),
        (
            Resource::AetherCrystal,
            Resource::AetherCell,
            3,
            Block::AetherCore,
            Building::CrystalStorage,
            Building::AetherRefinery,
            "1 Crystal + 1 Ingot -> 1 Aether",
        ),
    ];
    for (raw, refined, tier, node_kind, storage, refiner, recipe) in rows {
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Tier {tier}: {} -> {}", raw.name(), refined.name()))
                        .strong()
                        .size(12.0),
                );
                let ok = tool >= tier;
                ui.label(
                    RichText::new(format!(
                        "Tool: {} [{}]",
                        crate::sim::tools::tier_name(tier),
                        if ok { "x" } else { " " }
                    ))
                    .color(if ok { OV_GREEN } else { OV_GRAY })
                    .size(11.0),
                );
            });
            ui.label(
                RichText::new(format!(
                    "Raw Stock: {} | Planet Left: {}",
                    colony.stockpile.get(raw),
                    count_kind(node_kind)
                ))
                .color(OV_TEXT)
                .size(10.5),
            );
            ui.label(
                RichText::new(format!(
                    "Refined Stock: {} | Storage: {} x{} | Refiner: {} x{}",
                    colony.stockpile.get(refined),
                    storage.name(),
                    count_b(storage),
                    refiner.name(),
                    count_b(refiner),
                ))
                .color(OV_TEXT)
                .size(10.5),
            );
            ui.label(
                RichText::new(format!("Recipe: {recipe}"))
                    .color(OV_GRAY)
                    .size(10.0),
            );
        });
    }
    ui.separator();
    // ---- terrain speed & energy drain reference (why roads & bridges matter) ----
    ui.label(
        RichText::new(
            "Terrain Speed (Drain): Road/Bridge: 3.00x (0.45x) | Grass/Dirt: 0.18x (1.35x) | \
             Sand: 0.10x (2.4x) | Rock/Ore: 0.06x (3.0x) | Snow/Ice: 0.04x (3.6x)",
        )
        .color(OV_CYAN)
        .size(10.5),
    );
    ui.separator();
    // ---- M17 P2 civil-engineering readout: Dirt stock, queued blueprints,
    // tunnels + the movement rules tip (verbatim spec string). ----
    ui.label(
        RichText::new(format!(
            "Dirt Stock: {} | Blueprints: {} queued | Tunnels: {}",
            colony.stockpile.get(Resource::Dirt),
            colony.blueprints.len(),
            colony.tunnels.len()
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(
        RichText::new(
            "Movement: Strictly flat off-road (dh=0) | Ramp bridges dh=1 | \
             Viaduct bridges span water & valleys | Tunnels cut through mountains",
        )
        .color(OV_AMBER)
        .size(10.5),
    );
}

/// `Tech & Quests` tab: Workshop tool progression, the 5-node technology
/// tree with live science rate + progress bars, and the full 10-step
/// planetary quest ladder.
fn overview_tech_quests_tab(ui: &mut egui::Ui, colony: &Colony) {
    // ---- Section A: tool progression (Workshop auto-craft) ----
    ui.label(
        RichText::new("A. TOOL PROGRESSION (WORKSHOP AUTO-CRAFT)")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let eff = colony.tools.effective();
    for tier in 0..=3u8 {
        let (badge, col) = if eff == tier {
            ("[Equipped]", OV_CYAN)
        } else if colony.tools.crafted >= tier {
            ("[Crafted]", OV_GREEN)
        } else {
            ("[Locked]", OV_GRAY)
        };
        let recipe = if tier == 0 {
            "starting tool (free)".to_string()
        } else {
            recipe_for(tier)
                .iter()
                .map(|(r, n)| format!("{n} {}", r.name()))
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let mineral = match tier {
            0 => Block::Wood,
            1 => Block::Stone,
            2 => Block::IronOre,
            _ => Block::AetherCore,
        };
        ui.label(
            RichText::new(format!(
                "{} {} | Recipe: {} | Unlocks {} (mines in {} ticks)",
                crate::sim::tools::tier_name(tier),
                badge,
                recipe,
                mineral.name(),
                crate::sim::tools::ToolInventory::mining_duration(tier, mineral),
            ))
            .color(col)
            .size(11.0),
        );
    }
    ui.separator();
    // ---- Section B: technology tree ----
    let labs = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::ResearchLab)
        .count();
    ui.label(
        RichText::new(format!("B. TECHNOLOGY TREE (+{labs} Science/tick from {labs} ResearchLab(s)"))
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    // M21: current planetary age (Age I..V Starship Program ladder).
    let (_age, age_label) = crate::sim::tech::current_age(colony);
    ui.label(
        RichText::new(format!("Planetary Age: {age_label}"))
            .strong()
            .color(Color32::from_rgb(255, 150, 90)),
    );
    let researching = colony.tech.next();
    for t in Tech::ORDER {
        let done = colony.tech.researched.contains(&t);
        let is_next = researching == Some(t);
        ui.horizontal(|ui| {
            if done {
                ui.label(RichText::new("[DONE]").color(OV_GREEN).size(11.0).strong());
            } else if is_next {
                ui.label(
                    RichText::new(format!(
                        "[RESEARCHING {}/{}]",
                        colony.tech.progress,
                        t.cost()
                    ))
                    .color(OV_CYAN)
                    .size(11.0)
                    .strong(),
                );
                let frac = (colony.tech.progress as f32 / t.cost().max(1) as f32).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("{:.0}%", frac * 100.0))
                        .desired_width(120.0),
                );
            } else {
                ui.label(RichText::new("[LOCKED]").color(OV_GRAY).size(11.0));
            }
            ui.label(
                RichText::new(format!("{} ({} science)", t.name(), t.cost()))
                    .color(OV_TEXT)
                    .size(11.0),
            );
        });
        ui.label(
            RichText::new(format!("    {}", t.description()))
                .color(OV_GRAY)
                .size(10.0),
        );
        if done {
            ui.label(
                RichText::new(format!("    Unlocks: {}", t.unlocks().join(", ")))
                    .color(Color32::from_rgb(120, 200, 140))
                    .size(10.0),
            );
        }
    }
    // Live unlock chips (StoneBrick / AetherCell mastery).
    let chips: Vec<&str> = ["StoneBrick", "AetherCell"]
        .into_iter()
        .filter(|n| colony.tech.has_unlock(n))
        .collect();
    if !chips.is_empty() {
        ui.label(
            RichText::new(format!("Online: {}", chips.join(" + ")))
                .color(Color32::from_rgb(190, 130, 255))
                .size(10.0),
        );
    }
    ui.separator();
    // ---- Section C: planetary quest ladder (all 10 steps) ----
    ui.label(
        RichText::new("C. PLANETARY QUEST LADDER (10 STEPS)")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let quests = crate::ai::strategy::all_quests(colony);
    let current_step = quests.iter().find(|q| !q.done).map(|q| q.step);
    for q in &quests {
        let (mark, col) = if q.done {
            ("[x]", OV_GREEN)
        } else if current_step == Some(q.step) {
            ("[>]", OV_AMBER)
        } else {
            ("[ ]", OV_GRAY)
        };
        ui.label(
            RichText::new(format!(
                "{} {}/{}: {} ({} science)",
                mark, q.step, q.total, q.title, q.unlocks
            ))
            .color(col)
            .size(11.0),
        );
        if current_step == Some(q.step) {
            ui.label(
                RichText::new(format!("    Progress: {}", q.progress))
                    .color(OV_TEXT)
                    .size(10.0),
            );
        }
    }
    ui.separator();
    // ---- Section D: M21 Age V Starship Program — 4-stage checklist ----
    ui.label(
        RichText::new("D. AGE V STARSHIP PROGRAM (COLONY STARSHIP)")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let mark = |done: bool| {
        if done {
            ("[x]", OV_GREEN)
        } else {
            ("[ ]", OV_GRAY)
        }
    };
    // Stage 1 = the Launchpad foundation itself.
    let stage1_done = colony.starship_stage >= 1;
    let (m, c) = mark(stage1_done);
    ui.label(
        RichText::new(format!(
            "{m} Stage 1: Launchpad | Cost: 16 StoneBrick + 8 IronIngot | {}",
            if stage1_done { "BUILT" } else { "PENDING" }
        ))
        .color(c)
        .size(11.0),
    );
    // Stages 2-4: physical starship stages (paid upfront, bot-built).
    let stage_names = ["Hull & Frame", "Thruster & Aether Drive", "Cryo-Seed Capsule & Fuel"];
    for (i, stage) in (2..=4u8).enumerate() {
        let done = colony.starship_stage >= stage;
        let cost_txt = rocket_stage_cost(stage)
            .iter()
            .map(|(r, n)| format!("{n} {}", r.name()))
            .collect::<Vec<_>>()
            .join(" + ");
        let building = colony
            .rocket_stage_in_progress()
            .is_some_and(|(s, _)| s == stage);
        let status = if done {
            "ASSEMBLED"
        } else if building {
            "BUILDING..."
        } else {
            "PENDING"
        };
        let (m, c) = mark(done);
        ui.label(
            RichText::new(format!(
                "{m} Stage {stage}: {} | Cost: {cost_txt} | {status}",
                stage_names[i]
            ))
            .color(c)
            .size(11.0),
        );
    }
    // Launch status line.
    if colony.starship_launched {
        ui.label(
            RichText::new("[x] Stage 5: LIFTOFF — Champion crew ascending to orbit!")
                .color(OV_GREEN)
                .size(11.0),
        );
    } else if colony.can_launch_starship() {
        ui.label(
            RichText::new("[>] READY TO LAUNCH — press [LAUNCH STARSHIP!] on the CIV SCORE card")
                .color(OV_AMBER)
                .size(11.0),
        );
    }
}

/// `Bots & Evolution` tab: bot roles & recruitment with live counts +
/// costs, the living petri dish stats, average genome traits, active
/// species and quick action buttons.
fn overview_bots_evo_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    // ---- Section A: bot roles & recruitment ----
    ui.label(
        RichText::new("A. BOT ROLES & RECRUITMENT")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let cap = colony.bot_cap();
    for kind in [BotKind::Miner, BotKind::Hauler, BotKind::Researcher] {
        let live = colony.bots.iter().filter(|b| b.kind == kind).count();
        let cost = crate::sim::actions::recruit_cost(kind);
        let cost_txt = cost
            .iter()
            .map(|(r, n)| format!("{n} {}", r.name()))
            .collect::<Vec<_>>()
            .join(" + ");
        let role = match kind {
            BotKind::Miner => "Chops Wood, mines Stone/Ore/Crystal",
            BotKind::Hauler => "Hauls deposits to storage + refiners",
            BotKind::Researcher => "Patrols + generates Science",
        };
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} x{live} | {role}", kind.name()))
                        .strong()
                        .size(11.5),
                );
                if colony.bots.len() >= cap {
                    ui.label(RichText::new("[At Cap]").color(OV_GRAY).size(11.0));
                } else {
                    let missing: Vec<String> = cost
                        .iter()
                        .filter(|(r, n)| colony.stockpile.get(*r) < *n)
                        .map(|(r, n)| format!("{n} {}", r.name()))
                        .collect();
                    if missing.is_empty() {
                        ui.label(RichText::new("[Can Recruit]").color(OV_GREEN).size(11.0));
                    } else {
                        ui.label(
                            RichText::new(format!("[Need: {}]", missing.join(", ")))
                                .color(OV_AMBER)
                                .size(11.0),
                        );
                    }
                }
                if ui.button("[Recruit]").clicked() {
                    st.recruit_request = Some(kind);
                }
            });
            ui.label(
                RichText::new(format!("Cost: {cost_txt} | Bots {}/{}", colony.bots.len(), cap))
                    .color(OV_GRAY)
                    .size(10.0),
            );
        });
    }
    ui.separator();
    // ---- Section B: living petri dish & energy overview ----
    let evo = colony.evolution_stats();
    ui.label(
        RichText::new("B. LIVING PETRI DISH & ENERGY OVERVIEW")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    ui.label(
        RichText::new(format!(
            "Max Gen {} | Avg Gen {:.2} | Total Born {} | Natural Births {} | Energy Shares {} | Stopped (0% Eng) {}",
            evo.max_gen, evo.avg_gen, evo.births, evo.natural_births, evo.energy_shares, evo.depleted_count
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(
        RichText::new(format!(
            "Genome Averages: Speed {:.2}x | Mining {:.2}x | Carry Cap {:.1} | Longevity {:.2}x | Road Aff {:.0}% | Roam {:.2}x | Ore Bias {:.0}%",
            evo.avg_speed,
            evo.avg_mining,
            evo.avg_carry,
            evo.avg_longevity,
            evo.avg_road_affinity * 100.0,
            evo.avg_roam_range,
            evo.avg_ore_bias * 100.0,
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ecological_niches_ui(ui, evo.niche_counts);
    // ---- active species with strain swatches (M19: [Favor] toggles) ----
    ui.horizontal(|ui| {
        ui.label(RichText::new("Active Species:").color(OV_GRAY).size(10.5));
        if let Some(sp) = &colony.favored_species {
            ui.label(
                RichText::new(format!("Favored: {sp}"))
                    .color(Color32::from_rgb(120, 240, 255))
                    .size(10.5)
                    .strong(),
            );
        }
    });
    if evo.top_species.is_empty() {
        ui.label(RichText::new("(no living bots)").color(OV_GRAY).size(10.5));
    }
    for (name, count, rgb) in evo.top_species.iter().take(4) {
        let swatch = Color32::from_rgb(
            (rgb[0].clamp(0.0, 1.0) * 255.0) as u8,
            (rgb[1].clamp(0.0, 1.0) * 255.0) as u8,
            (rgb[2].clamp(0.0, 1.0) * 255.0) as u8,
        );
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::new(9.0, 9.0), egui::Sense::hover());
            ui.painter().rect_filled(dot, 2.0, swatch);
            ui.label(
                RichText::new(format!("{name}: {count} bots"))
                    .color(OV_TEXT)
                    .size(10.5),
            );
            // M19 Pass B: favor this strain (triple parent weight in breeds).
            let favored = colony.favored_species.as_deref() == Some(name);
            let fb = ui
                .button(
                    RichText::new(if favored { "[*Favor]" } else { "[Favor]" })
                        .color(if favored {
                            Color32::from_rgb(120, 240, 255)
                        } else {
                            OV_TEXT
                        })
                        .size(10.0),
                )
                .on_hover_text(format!("Favor \"{name}\" breeding: triple parent weight"));
            if fb.clicked() {
                st.favor_species_request = Some(name.to_string());
            }
        });
    }
    // ---- quick actions ----
    ui.horizontal(|ui| {
        if ui.button("[Open Evolution Lab Graph]").clicked() {
            st.evo_graph_open = true;
            st.overview_open = false;
        }
        if ui.button("[Toggle Bot Roster]").clicked() {
            st.roster_open = !st.roster_open;
        }
    });
}

#[derive(Default)]
struct TerrainCensus {
    ocean: u64,
    beach: u64,
    grass: u64,
    rock: u64,
    snow: u64,
}

/// Terrain bands for the player-facing overview. Unknown tiles are skipped
/// before reading their height so hidden topography cannot affect the counts.
fn discovered_terrain_census(colony: &Colony) -> TerrainCensus {
    let mut census = TerrainCensus::default();
    for face in crate::voxel::Face::ALL {
        for v in 0..crate::voxel::FACE_N {
            for u in 0..crate::voxel::FACE_N {
                let tile = TileCoord::new(face, u, v);
                if colony.discovered.get(tile.index()).copied().unwrap_or(0)
                    < crate::sim::DISCOVERED_KNOWN_THRESHOLD
                {
                    continue;
                }
                let h = colony.world.height(tile);
                if h < SEA_LEVEL {
                    census.ocean += 1;
                } else if h == SEA_LEVEL {
                    census.beach += 1;
                } else if h <= 9 {
                    census.grass += 1;
                } else if h <= 11 {
                    census.rock += 1;
                } else {
                    census.snow += 1;
                }
            }
        }
    }
    census
}

/// `Cities & World` tab: 360° voxel planet summary (seed, surface census,
/// terrain breakdown, paved roads, mined voxels) + per-city radius-14
/// stats with [Fly To] buttons.
fn overview_cities_world_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    // ---- Section A: 360° voxel planet summary ----
    ui.label(
        RichText::new("A. 360° VOXEL PLANET SUMMARY")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    ui.label(
        RichText::new(format!(
            "Seed {} | Surface Tiles {} (6 faces x 64x64)",
            colony.seed,
            6 * crate::voxel::FACE_TILES
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(
        RichText::new(format!(
            "Biome Modifier ({}): {}",
            colony.world.theme.name(),
            colony.world.theme.modifier_desc()
        ))
        .color(Color32::from_rgb(130, 225, 200))
        .size(10.5),
    );
    // Live terrain breakdown (same census bands as the playtest).
    let TerrainCensus {
        ocean,
        beach,
        grass,
        rock,
        snow,
    } = discovered_terrain_census(colony);
    ui.label(
        RichText::new(format!(
            "Terrain: Ocean {ocean} | Beach {beach} | Grass {grass} | Rock {rock} | Snow {snow}"
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    let roads = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::Road)
        .count();
    let ramps = colony
        .buildings
        .iter()
        .filter(|b| b.kind == Building::Ramp)
        .count();
    ui.label(
        RichText::new(format!(
            "Roads & Bridges Paved: {roads} | Ramps: {ramps} | Blueprints: {} queued | \
             Tunnels: {} | Total Voxels Mined: {}",
            colony.blueprints.len(),
            colony.tunnels.len(),
            colony.mined_total
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.separator();
    // ---- Section B: cities (N / 6) ----
    let cities = colony.cities();
    ui.label(
        RichText::new(format!("B. CITIES ({}/{})", cities.len(), crate::sim::MAX_CITIES))
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    for city in &cities {
        // Local stats within radius 14 of the hub.
        let near = |t: TileCoord| crate::sim::pathfinding::heuristic(t, city.hub) <= 14;
        let local_buildings = colony.buildings.iter().filter(|b| near(b.tile)).count();
        let local_bots = colony.bots.iter().filter(|b| near(b.tile)).count();
        let charger = colony
            .buildings
            .iter()
            .any(|b| b.kind == Building::ChargingStation && near(b.tile));
        // Highway: capital always counts, satellites need a cardinal Road.
        let highway = city.is_capital
            || [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|&(du, dv)| {
                let nb = crate::voxel::step_tile(city.hub, du, dv);
                colony
                    .buildings
                    .iter()
                    .any(|b| b.kind == Building::Road && b.tile == nb)
            });
        ui.group(|ui| {
            ui.horizontal(|ui| {
                let name = if city.is_capital {
                    format!("* {}", city.name)
                } else {
                    city.name.clone()
                };
                ui.label(
                    RichText::new(format!(
                        "{name} | {} ({},{})",
                        city.hub.face.name(),
                        city.hub.u,
                        city.hub.v
                    ))
                    .strong()
                    .size(11.5),
                );
                if ui.button("[Fly To]").clicked() {
                    st.jump_request = Some(city.hub);
                    st.overview_open = false;
                }
            });
            ui.label(
                RichText::new(format!(
                    "Buildings: {local_buildings} | Bots: {local_bots} | Charger: [{}] | Highway: [{}]",
                    if charger { "x" } else { " " },
                    if highway { "x" } else { " " },
                ))
                .color(OV_TEXT)
                .size(10.5),
            );
        });
    }
    ui.separator();
    ui.label(
        RichText::new("C. EXPEDITION DYNASTY LOG")
            .strong()
            .color(Color32::from_rgb(255, 200, 90)),
    );
    let dynasty = &colony.dynasty;
    let fastest = dynasty
        .fastest_launch_day
        .map(|day| format!("Day {day}"))
        .unwrap_or_else(|| "--".to_string());
    ui.label(
        RichText::new(format!(
            "Planets Launched: {} | Fastest Launch: {}",
            dynasty.planets_launched(),
            fastest
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(
        RichText::new(format!(
            "Best CivScore: {} | Cumulative Generations: {}",
            score::commas(dynasty.best_civ_score),
            dynasty.cumulative_generations
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(RichText::new("Surviving Lineages:").color(OV_GRAY).size(10.5));
    if dynasty.lineage_planets.is_empty() {
        ui.label(RichText::new("(no launched lineages yet)").color(OV_GRAY).size(10.0));
    }
    for (name, count) in dynasty.lineage_planets.iter().take(6) {
        let marker = if *count >= 2 { "*" } else { " " };
        ui.label(
            RichText::new(format!("{} {} | {} planets", marker, name, count))
                .color(if *count >= 2 {
                    Color32::from_rgb(120, 240, 255)
                } else {
                    OV_TEXT
                })
                .size(10.0),
        );
    }
    ui.label(RichText::new("Launched Planets:").color(OV_GRAY).size(10.5));
    egui::ScrollArea::vertical()
        .id_salt("dynasty_expedition_log")
        .max_height(130.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if dynasty.launches.is_empty() {
                ui.label(RichText::new("(no launches recorded)").color(OV_GRAY).size(10.0));
            }
            for entry in &dynasty.launches {
                let crew = if entry.champion_species.is_empty() {
                    "--".to_string()
                } else {
                    entry.champion_species.join(", ")
                };
                ui.label(
                    RichText::new(format!(
                        "Planet #{} | {} | Day {} | Score {} | Gen {} | Cities {} | Crew: {}",
                        entry.planet_index,
                        entry.theme.name(),
                        entry.launch_day,
                        score::commas(entry.launch_civ_score),
                        entry.max_generation,
                        entry.cities_count,
                        crew
                    ))
                    .color(OV_TEXT)
                    .size(10.0),
                );
            }
        });
}

/// M18: horizontal strength/metric bar (opaque track + colored fill).
fn insights_bar(ui: &mut egui::Ui, width: f32, frac: f32, col: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 7.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(40, 52, 66, 255));
    let f = frac.clamp(0.0, 1.0);
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, Vec2::new(rect.width() * f, rect.height())),
        2.0,
        col,
    );
}

/// Rank badge color: #1 gold, #2 cyan, #3 green, the rest slate.
fn rank_color(rank: usize) -> Color32 {
    match rank {
        1 => Color32::from_rgb(255, 200, 90),
        2 => Color32::from_rgb(90, 220, 255),
        3 => Color32::from_rgb(110, 235, 130),
        _ => Color32::from_rgb(160, 175, 195),
    }
}

/// Fact category badge color.
fn fact_color(category: &str) -> Color32 {
    match category {
        "APEX" => Color32::from_rgb(255, 200, 90),
        "SPECIES" => Color32::from_rgb(120, 235, 190),
        "DRIFT" => Color32::from_rgb(235, 130, 235),
        "ENERGY" => Color32::from_rgb(90, 220, 255),
        "INFRA" => Color32::from_rgb(170, 200, 240),
        _ => Color32::from_rgb(150, 235, 200),
    }
}

/// `Insights` tab (M18): planetary Survival Profile + the strongest bot
/// abilities for THIS planet right now + live evolution/survival facts.
/// ASCII-only, opaque frames; data comes from the cached [`InsightsCache`].
fn overview_insights_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    // Snapshot the (Copy) land count BEFORE the cache borrow.
    let land_tiles = st.insights_cache.stats.map(|s| s.land_tiles).unwrap_or(0);
    let Some(ins) = st.insights_cache.ensure(colony, true) else {
        ui.label(RichText::new("Survival Insights: collecting planet data...").color(OV_GRAY));
        return;
    };
    let p = &ins.planet;
    // ---- Section A: planet survival profile ----
    ui.label(
        RichText::new("A. PLANET SURVIVAL PROFILE")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("[{}]", p.archetype))
                .strong()
                .color(Color32::from_rgb(110, 195, 255))
                .size(12.0),
        );
        ui.label(
            RichText::new(format!(
                "Cities {} | Paved {} | Land {} tiles | Bots {}/{}",
                p.cities,
                p.paved_tiles,
                land_tiles,
                colony.bots.len(),
                colony.bot_cap()
            ))
            .color(OV_GRAY)
            .size(10.5),
        );
    });
    let metrics: [(&str, f32, Color32); 5] = [
        ("Ocean %", p.ocean_pct, Color32::from_rgb(80, 160, 235)),
        ("Flat Grass %", p.flat_grass_pct, OV_GREEN),
        ("Harsh Terrain %", p.harsh_terrain_pct, OV_AMBER),
        ("Rugged Steps %", p.rugged_pct, Color32::from_rgb(235, 130, 235)),
        ("Connected Land %", p.connected_pct, OV_CYAN),
    ];
    for (label, pct, col) in metrics {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{label:<16}"))
                    .color(OV_TEXT)
                    .monospace()
                    .size(10.5),
            );
            insights_bar(ui, 220.0, pct / 100.0, col);
            ui.label(
                RichText::new(format!("{pct:>5.1}%"))
                    .color(col)
                    .monospace()
                    .size(10.5),
            );
        });
    }
    ui.label(
        RichText::new(format!("Survival challenge: {}", p.summary))
            .color(OV_TEXT)
            .size(10.5),
    );
    ui.separator();
    // ---- Section B: strongest survival abilities (ranked #1..#7) ----
    ui.label(
        RichText::new("B. STRONGEST SURVIVAL ABILITIES FOR THIS PLANET")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    for a in &ins.abilities {
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("#{}", a.rank))
                        .strong()
                        .color(rank_color(a.rank))
                        .monospace()
                        .size(11.5),
                );
                ui.label(
                    RichText::new(format!("{} [{}]", a.name, a.short_tag))
                        .strong()
                        .color(OV_TEXT)
                        .size(11.5),
                );
                insights_bar(ui, 130.0, a.score / 100.0, rank_color(a.rank));
                ui.label(
                    RichText::new(format!("{:.0}/100", a.score))
                        .color(rank_color(a.rank))
                        .monospace()
                        .size(10.5),
                );
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Pop {} | Elite {} | Drift {}",
                        a.pop_avg_label, a.elite_avg_label, a.drift_label
                    ))
                    .color(OV_GRAY)
                    .monospace()
                    .size(10.0),
                );
            });
            ui.label(
                RichText::new(format!("-> {}", a.verdict))
                    .color(Color32::from_rgb(205, 215, 230))
                    .size(10.0),
            );
        });
    }
    ui.separator();
    // ---- Section C: interesting planet & evolution facts ----
    ui.label(
        RichText::new("C. INTERESTING PLANET & EVOLUTION FACTS")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    for f in &ins.facts {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("[{}]", f.category))
                    .strong()
                    .color(fact_color(f.category))
                    .monospace()
                    .size(10.5),
            );
            ui.label(
                RichText::new(format!("{} - {}", f.headline, f.detail))
                    .color(OV_TEXT)
                    .size(10.5),
            );
        });
    }
}

/// Bottom-right clickable 360-degree globe minimap showing terrain, paved
/// highways, cities, camera reticle, and every living bot (strain-colored;
/// red-amber ring if stopped/depleted; gold ring if selected). Clicking or
/// dragging anywhere smoothly rotates the 3D globe camera to that location;
/// clicking near a bot snaps right onto that bot and selects it.
fn globe_minimap_card(
    ctx: &egui::Context,
    colony: &Colony,
    st: &mut HudState,
    cam_focus_dir: glam::Vec3,
) {
    let screen_rect = ctx.content_rect();
    let layout = RightHudLayout::compute(screen_rect);
    let globe_id = egui::Id::unique("globe_minimap_card");
    let custom_globe = !st.minimap_fullscreen && st.window_rects.contains_key(&globe_id);
    let mut win = egui::Window::new("GLOBE MAP")
        .id(globe_id)
        .resizable(false)
        .movable(true)
        .collapsible(true)
        .frame(panel())
        .min_size(egui::vec2(220.0, 140.0))
        .order(egui::Order::Foreground)
        .fade_in(false);
    win = if st.minimap_fullscreen {
        let map_w = (screen_rect.width() * 0.82).clamp(160.0, 1100.0);
        let map_h = map_w * 0.5;
        win.pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen_rect.center())
            .default_size(egui::vec2(map_w + 56.0, map_h + 138.0))
    } else {
        let mut w = win
            .default_pos(egui::pos2(layout.col1_x, layout.globe_y))
            .default_size(egui::vec2(layout.col1_w, layout.globe_h));
        if !custom_globe {
            w = w
                .min_width(layout.col1_w)
                .max_width(layout.col1_w)
                .max_height(layout.globe_h);
        }
        w = apply_custom_window_rect(w, globe_id, st, None);
        if st.hud_reflow_frame {
            w = w.current_pos(egui::pos2(layout.col1_x, layout.globe_y));
        }
        w
    };
    let globe_resp = win.show(ctx, |ui| {
            if !st.minimap_fullscreen && !custom_globe {
                ui.set_min_width(layout.col1_w);
                ui.set_max_width(layout.col1_w);
            }
            let outer_avail = ui.available_size();
            ui.take_available_width();
            egui::ScrollArea::vertical()
                .id_salt("globe_minimap_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                let depleted = colony.bots.iter().filter(|b| b.is_depleted()).count();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("GLOBE MAP")
                            .color(Color32::from_rgb(130, 215, 255))
                            .strong()
                            .size(11.0),
                    );
                    ui.label(
                        RichText::new(format!("Explored: {:.0}%", colony.discovered_pct()))
                            .color(Color32::from_rgb(165, 195, 215))
                            .size(10.0),
                    );
                    let relics = colony.discovered_landmark_count();
                    let relic_color = if relics > 0 {
                        Color32::from_rgb(255, 190, 65)
                    } else {
                        Color32::from_rgb(120, 120, 120)
                    };
                    ui.label(
                        RichText::new(format!("Relics: {}/{}", relics, 6))
                            .color(relic_color)
                            .size(10.0),
                    )
                    .on_hover_text(format!(
                        "+{}% bot speed & mining from discovered Ancient Landmarks across all 6 faces",
                        relics * 5
                    ));
                    let badge = if depleted > 0 {
                        format!("{} bots ({} low)", colony.bots.len(), depleted)
                    } else {
                        format!("{} bots", colony.bots.len())
                    };
                    let badge_col = if depleted > 0 {
                        Color32::from_rgb(255, 145, 95)
                    } else {
                        Color32::from_rgb(165, 215, 185)
                    };
                    ui.label(RichText::new(badge).color(badge_col).size(10.0));
                    ui.with_layout(egui::Layout::right_to_left(Align::RIGHT), |ui| {
                        let lbl = if st.minimap_open { "[-]" } else { "[+]" };
                        if ui.small_button(lbl).clicked() {
                            if st.minimap_fullscreen {
                                st.minimap_fullscreen = false;
                                st.minimap_open = true;
                            } else {
                                st.minimap_open = !st.minimap_open;
                            }
                        }
                    });
                });
                if !st.minimap_open {
                    return;
                }
                let tex_id = st.minimap_cache.ensure(ctx, colony, st.fog_of_war).id();
                // Fit a 2:1 globe into the outer window's available width &
                // height (captured before ScrollArea) so resizing the window
                // in either axis scales the minimap smoothly.
                let max_map_w = (outer_avail.x - 4.0).max(160.0);
                let max_map_h = (outer_avail.y - 76.0).max(80.0);
                let map_w = max_map_w.min(max_map_h * 2.0).max(160.0);
                let map_h = map_w * 0.5;
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(map_w, map_h), egui::Sense::click_and_drag());
                let painter = ui.painter_at(rect);
                let uv_rect = egui::Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0));
                painter.image(tex_id, rect, uv_rect, Color32::WHITE);

                // Subtle graticule (equator + capital meridian) + crisp border.
                let grid_col = Color32::from_rgba_unmultiplied(180, 210, 240, 28);
                let cx = rect.center().x;
                let cy = rect.center().y;
                painter.line_segment(
                    [Pos2::new(rect.left(), cy), Pos2::new(rect.right(), cy)],
                    Stroke::new(1.0, grid_col),
                );
                painter.line_segment(
                    [Pos2::new(cx, rect.top()), Pos2::new(cx, rect.bottom())],
                    Stroke::new(1.0, grid_col),
                );

                let to_pos = |dir: glam::Vec3| -> Pos2 {
                    let (u, v) = dir_to_map_uv(dir);
                    Pos2::new(rect.left() + u * rect.width(), rect.top() + v * rect.height())
                };

                // Paved highways (Roads / Ramps / Tunnels) as subtle light-silver dots.
                let road_col = Color32::from_rgba_unmultiplied(205, 218, 232, 165);
                for &t in colony.road_decks.keys().chain(colony.tunnels.keys()) {
                    let p = to_pos(tile_normal(t));
                    painter.rect_filled(
                        egui::Rect::from_center_size(p, Vec2::splat(1.8)),
                        0.0,
                        road_col,
                    );
                }

                // ---- M19 Pass B: resource node overlays ----
                if st.map_show_ores {
                    // IronOre: copper-orange 2.4px dots; AetherCore: vivid
                    // glowing cyan 3px dots.
                    for n in colony.known_nodes().filter(|n| {
                        matches!(n.kind, Block::IronOre | Block::AetherCore)
                    }) {
                        let p = to_pos(tile_normal(n.tile));
                        let (col, r) = if n.kind == Block::AetherCore {
                            (Color32::from_rgb(80, 240, 255), 1.5f32)
                        } else {
                            (Color32::from_rgb(245, 145, 65), 1.2f32)
                        };
                        painter.circle_filled(p, r, col);
                    }
                }
                if st.map_show_forests {
                    // Forest (Wood) nodes: crisp bright-green 2px dots.
                    let forest_col = Color32::from_rgb(75, 225, 95);
                    for n in colony.known_nodes().filter(|n| n.kind == Block::Wood) {
                        painter.rect_filled(
                            egui::Rect::from_center_size(to_pos(tile_normal(n.tile)), Vec2::splat(2.0)),
                            0.0,
                            forest_col,
                        );
                    }
                }

                // Cities: cyan-white diamond for Capital, emerald-gold diamond for satellites.
                for (i, hub) in colony.city_hubs().into_iter().enumerate() {
                    let p = to_pos(tile_normal(hub));
                    let fill = if i == 0 {
                        Color32::from_rgb(130, 235, 255)
                    } else {
                        Color32::from_rgb(255, 215, 95)
                    };
                    let r = if i == 0 { 4.2 } else { 3.5 };
                    let pts = vec![
                        Pos2::new(p.x, p.y - r),
                        Pos2::new(p.x + r, p.y),
                        Pos2::new(p.x, p.y + r),
                        Pos2::new(p.x - r, p.y),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        pts,
                        fill,
                        Stroke::new(1.0, Color32::from_rgb(10, 14, 22)),
                    ));
                }

                // M19 Pass B: the Rally Banner — bright magenta-gold diamond
                // with a white outline + gold halo so it pops on the map.
                let rally_pos = colony.rally_tile.map(|r| to_pos(tile_normal(r)));
                if let Some(p) = rally_pos {
                    let r = 4.5;
                    let pts = vec![
                        Pos2::new(p.x, p.y - r),
                        Pos2::new(p.x + r, p.y),
                        Pos2::new(p.x, p.y + r),
                        Pos2::new(p.x - r, p.y),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        pts,
                        Color32::from_rgb(255, 95, 215),
                        Stroke::new(1.2, Color32::WHITE),
                    ));
                    painter.circle_stroke(
                        p,
                        r + 1.6,
                        Stroke::new(1.0, Color32::from_rgb(255, 200, 90)),
                    );
                }

                // Phase 5: discovered biome landmarks are magenta/gold stars,
                // deliberately distinct from cyan city diamonds and the rally.
                for landmark in colony
                    .world
                    .landmarks
                    .iter()
                    .filter(|lm| colony.is_tile_discovered(lm.tile))
                {
                    let p = to_pos(tile_normal(landmark.tile));
                    let r = 5.2;
                    let pts = vec![
                        Pos2::new(p.x, p.y - r),
                        Pos2::new(p.x + r, p.y),
                        Pos2::new(p.x, p.y + r),
                        Pos2::new(p.x - r, p.y),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        pts,
                        Color32::from_rgb(255, 75, 205),
                        Stroke::new(1.4, Color32::from_rgb(255, 215, 90)),
                    ));
                    painter.circle_filled(p, 1.35, Color32::from_rgb(255, 235, 145));
                }

                // Hover detection against live bot positions so clicking a bot dot
                // snaps cleanly onto that bot and selects it.
                let hover_pos = resp.hover_pos();
                let mut hovered_bot: Option<(usize, Pos2)> = None;
                let mut bot_positions: Vec<(usize, Pos2)> = Vec::with_capacity(colony.bots.len());
                for (idx, b) in colony.bots.iter().enumerate() {
                    let p = to_pos(tile_normal(b.tile));
                    bot_positions.push((idx, p));
                    if let Some(hp) = hover_pos {
                        let d = hp.distance(p);
                        if d <= 8.0
                            && hovered_bot.is_none_or(|(_, bp)| d < hp.distance(bp))
                        {
                            hovered_bot = Some((idx, p));
                        }
                    }
                }

                // Active Frontier Scouts: a gold ring on the known bot tile and
                // a restrained tether to its known frontier target. Neither the
                // ring nor the line is allowed to disclose an unknown tile.
                for &(idx, p) in &bot_positions {
                    let bot = &colony.bots[idx];
                    let Some(target) = bot.target else {
                        continue;
                    };
                    if !colony.is_tile_discovered(bot.tile)
                        || !colony.is_tile_discovered(target)
                        || !is_map_fog_frontier(colony, target)
                    {
                        continue;
                    }
                    let target_p = to_pos(tile_normal(target));
                    painter.line_segment(
                        [p, target_p],
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 215, 90, 105)),
                    );
                    painter.circle_stroke(
                        p,
                        6.2,
                        Stroke::new(1.5, Color32::from_rgb(255, 225, 105)),
                    );
                }

                // Draw every living bot (dark outline + vivid strain dot; red-amber
                // ring if stopped/depleted; gold ring if selected or hovered).
                // M19 Pass B: gated by the [Bots] map overlay toggle.
                if st.map_show_bots {
                    for &(idx, p) in &bot_positions {
                        let b = &colony.bots[idx];
                        let stopped = b.is_depleted();
                        let col = if stopped {
                            Color32::from_rgb(255, 95, 60)
                        } else {
                            let rgb = crate::sim::bot::BotGenome::strain_rgb(b.genome.strain_hue);
                            Color32::from_rgb(
                                (rgb[0] * 255.0).clamp(80.0, 255.0) as u8,
                                (rgb[1] * 255.0).clamp(80.0, 255.0) as u8,
                                (rgb[2] * 255.0).clamp(80.0, 255.0) as u8,
                            )
                        };
                        painter.circle_filled(p, 3.6, Color32::from_rgb(8, 12, 18));
                        painter.circle_filled(p, 2.5, col);
                        if stopped {
                            painter.circle_stroke(p, 4.8, Stroke::new(1.1, Color32::from_rgb(255, 110, 65)));
                        }
                        if st.selected_bot == Some(b.id)
                            || hovered_bot.is_some_and(|(hi, _)| hi == idx)
                        {
                            painter.circle_stroke(
                                p,
                                5.2,
                                Stroke::new(1.3, Color32::from_rgb(255, 225, 105)),
                            );
                        }
                    }
                }

                // Current camera focus reticle (white crosshair + subtle box).
                let cam_p = to_pos(cam_focus_dir);
                let ret_col = Color32::from_rgba_unmultiplied(245, 250, 255, 220);
                painter.rect_stroke(
                    egui::Rect::from_center_size(cam_p, Vec2::new(12.0, 8.0)),
                    1.0,
                    Stroke::new(1.0, ret_col),
                    egui::StrokeKind::Middle,
                );
                painter.line_segment(
                    [Pos2::new(cam_p.x - 3.0, cam_p.y), Pos2::new(cam_p.x + 3.0, cam_p.y)],
                    Stroke::new(1.0, ret_col),
                );
                painter.line_segment(
                    [Pos2::new(cam_p.x, cam_p.y - 3.0), Pos2::new(cam_p.x, cam_p.y + 3.0)],
                    Stroke::new(1.0, ret_col),
                );

                // Local Orbital Recon Satellites on the minimap with fading
                // 12-segment ground tracks. Date-line wraps are not stroked.
                for sat in 0..colony.recon_satellites {
                    let track: [Pos2; 13] = std::array::from_fn(|k| {
                        to_pos(crate::sim::Colony::recon_satellite_dir(
                            sat,
                            (colony.sim_seconds - k as f64 * 1.1).max(0.0),
                        ))
                    });
                    for (k, segment) in track.windows(2).enumerate() {
                        let p0 = segment[0];
                        let p1 = segment[1];
                        if (p1.x - p0.x).abs() > rect.width() * 0.45 {
                            continue;
                        }
                        let fade = 1.0 - k as f32 / 12.0;
                        painter.line_segment(
                            [p0, p1],
                            Stroke::new(
                                0.8 + fade,
                                Color32::from_rgba_unmultiplied(70, 235, 255, (165.0 * fade) as u8),
                            ),
                        );
                    }
                    let sdir = crate::sim::Colony::recon_satellite_dir(sat, colony.sim_seconds);
                    let sp = to_pos(sdir);
                    painter.circle_stroke(
                        sp,
                        7.5,
                        Stroke::new(1.2, Color32::from_rgba_unmultiplied(70, 235, 255, 175)),
                    );
                    painter.circle_filled(sp, 3.0, Color32::from_rgb(120, 245, 255));
                }

                // Crisp frame border.
                painter.rect_stroke(
                    rect,
                    3.0,
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 155, 195, 165)),
                    egui::StrokeKind::Inside,
                );

                // Click or drag to rotate the globe smoothly to the clicked spot / bot!
                if resp.clicked() {
                    if let Some((bidx, _)) = hovered_bot {
                        let b = &colony.bots[bidx];
                        st.minimap_dir_request = Some(tile_normal(b.tile));
                        st.selected_bot = Some(b.id);
                        st.selected_building = None;
                        st.selected_tile = None;
                    } else if let Some(pos) = resp.interact_pointer_pos() {
                        let u = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        let v = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                        st.minimap_dir_request = Some(map_uv_to_dir(u, v));
                    }
                } else if resp.dragged()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let u = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let v = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                    st.minimap_dir_request = Some(map_uv_to_dir(u, v));
                }

                // M19 Pass B: RMB on the map drops the Rally Banner on that
                // tile — clicking within 10px of the existing rally diamond
                // clears it instead.
                if resp.secondary_clicked()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let near_rally = rally_pos.is_some_and(|rp| rp.distance(pos) <= 10.0);
                    let u = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let v = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
                    st.rally_request = Some(if near_rally {
                        None
                    } else {
                        Some(sphere_to_tile(map_uv_to_dir(u, v)))
                    });
                }

                // Helpful hover tooltip (bot summary or map navigation hint).
                if let Some((bidx, _)) = hovered_bot {
                    let b = &colony.bots[bidx];
                    let eng_pct = ((b.energy / b.max_energy.max(1.0)) * 100.0).round() as u32;
                    let status = if b.is_depleted() {
                        "STOP (0%)".to_string()
                    } else {
                        format!("{eng_pct}% eng")
                    };
                    resp.on_hover_text(format!(
                        "Bot #{} ({}) - Gen {} - {} | {}\nClick to rotate globe to bot",
                        b.id,
                        b.kind.name(),
                        b.generation,
                        b.genome.species_name(),
                        status
                    ));
                } else {
                    resp.on_hover_text(
                        "360-deg Globe Minimap (Capital centered)\nLMB click/drag: rotate globe | RMB: drop/clear Rally Banner\nDots = bots, Diamonds = cities",
                    );
                }

                // ---- M19 Pass B: compact overlay toggles + rally clear ----
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Map:")
                            .color(Color32::from_rgb(145, 162, 185))
                            .size(9.5),
                    );
                    for (label, on) in [
                        ("[Bots]", st.map_show_bots),
                        ("[Ores]", st.map_show_ores),
                        ("[Forests]", st.map_show_forests),
                    ] {
                        let resp = if on {
                            ui.add(
                                egui::Button::new(
                                    RichText::new(label)
                                        .color(Color32::from_rgb(10, 14, 22))
                                        .strong()
                                        .size(9.5),
                                )
                                .fill(Color32::from_rgb(110, 195, 255)),
                            )
                        } else {
                            ui.add(egui::Button::new(RichText::new(label).size(9.5)))
                        };
                        if resp.clicked() {
                            match label {
                                "[Bots]" => st.map_show_bots = !st.map_show_bots,
                                "[Ores]" => st.map_show_ores = !st.map_show_ores,
                                _ => st.map_show_forests = !st.map_show_forests,
                            }
                        }
                    }
                    if colony.rally_tile.is_some() {
                        let clear = ui
                            .button(
                                RichText::new("[Clear Rally]")
                                    .color(Color32::from_rgb(255, 150, 220))
                                    .size(9.5),
                            )
                            .on_hover_text("Remove the Rally Banner");
                        if clear.clicked() {
                            st.rally_request = Some(None);
                        }
                    }
                    let sat_count = colony.recon_satellites;
                    let max_sats = crate::sim::MAX_RECON_SATELLITES;
                    let can_sat = sat_count < max_sats && colony.can_launch_observer().is_ok();
                    let sat_lbl = format!("[Observer {sat_count}/{max_sats}]");
                    let sat_tip = if sat_count >= max_sats {
                        "All 3 Orbital Recon Satellites are actively scanning this world"
                    } else if can_sat {
                        "Launch an Orbital Observer Rocket (4 IronIngot + 4 StoneBrick) into polar orbit to scan this planet's fog"
                    } else {
                        "Needs Metallurgy + ResearchLab + 4 IronIngot + 4 StoneBrick"
                    };
                    if ui
                        .add_enabled(
                            can_sat,
                            egui::Button::new(
                                RichText::new(sat_lbl)
                                    .color(if can_sat {
                                        Color32::from_rgb(120, 240, 255)
                                    } else {
                                        Color32::from_rgb(130, 145, 165)
                                    })
                                    .size(9.5),
                            ),
                        )
                        .on_hover_text(sat_tip)
                        .clicked()
                    {
                        st.launch_recon_satellite_request = true;
                    }
                });
                ui.label(
                    RichText::new("LMB: rotate globe - RMB: rally banner")
                        .color(Color32::from_rgb(145, 162, 185))
                        .size(9.5),
                );
            });
        });
    if !st.minimap_fullscreen {
        all_edge_resize_handles(
            ctx,
            globe_id,
            globe_resp.as_ref(),
            egui::Order::Foreground,
            egui::vec2(220.0, 140.0),
            screen_rect.size(),
            st,
        );
    }
}

impl HudState {
    pub fn set_sun_mode(&mut self, mode: SunMode) {
        self.sun_mode = mode;
        self.night = mode == SunMode::Night;
    }

    /// Honor legacy direct `night = true` writes while keeping the new mode
    /// control as the normal path.
    pub fn effective_sun_mode(&self) -> SunMode {
        if self.night {
            SunMode::Night
        } else {
            self.sun_mode
        }
    }
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            speed: 1,
            last_speed: 1,
            night: false,
            sun_mode: SunMode::Orbit,
            fog_of_war: true,
            tunnel_cutaway: false,
            follow_bot_id: None,
            muted: false,
            volume: 0.7,
            tool: Tool::Inspect,
            brush: Brush::B3,
            build_reason: None,
            overview_open: false,
            overview_tab: OverviewTab::default(),
            locate_building_idx: 0,
            new_planet: false,
            new_themed_planet: None,
            next_planet_theme: None,
            prev_stock: Vec::new(),
            prev_tick: 0,
            tick_rate: 4.0,
            home_request: false,
            play_mode: PlayMode::SimOptimal,
            optimal_thought: String::new(),
            score_hist: score::ScoreHistory::default(),
            follow_ai: false,
            feed: Vec::new(),
            jump_request: None,
            recruit_request: None,
            selected_building: None,
            selected_tile: None,
            selected_bot: None,
            evo_graph_open: false,
            selection_pressure_request: None,
            splice_parent_a: None,
            splice_parent_b: None,
            splice_request: None,
            roster_open: true,
            roster_sort: BotSort::Score,
            insights_cache: InsightsCache::default(),
            minimap_open: true,
            minimap_fullscreen: false,
            minimap_dir_request: None,
            minimap_cache: MinimapCache::default(),
            map_show_bots: true,
            map_show_ores: false,
            map_show_forests: false,
            rally_request: None,
            clone_bot_request: None,
            launch_request: false,
            build_rocket_stage_request: false,
            victory_modal_open: false,
            victory_modal_shown: false,
            deploy_new_planet_request: false,
            favor_species_request: None,
            save_request: false,
            load_request: false,
            active_god_power: None,
            active_stamp: None,
            logistics_overlay: false,
            save_slots_open: false,
            save_slot_request: None,
            load_slot_request: None,
            seed_input: String::new(),
            load_seed_request: None,
            cycle_era_request: false,
            cinema_mode: false,
            voyage_caption: None,
            active_toast: None,
            highway_start: None,
            highway_preview: Vec::new(),
            auto_build: true,
            auto_roads: true,
            auto_recruit: true,
            galaxy_mode: false,
            toggle_galaxy_request: false,
            exit_galaxy_request: false,
            zoom_to_planet_request: None,
            select_galaxy_planet_request: None,
            colonize_galaxy_planet_request: None,
            travel_to_galaxy_planet_request: None,
            build_dyson_node_request: false,
            toggle_rivals_request: false,
            sign_pact_request: None,
            annex_planet_request: None,
            launch_observer_request: None,
            launch_recon_satellite_request: false,
            auto_observer_request: false,
            auto_survey_galaxy: false,
            inspecting_planet: None,
            return_home_colony_request: false,
            last_hud_size: egui::Vec2::ZERO,
            hud_reflow_frame: false,
            window_rects: std::collections::HashMap::new(),
            resize_pos_dirty: std::collections::HashSet::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_state_defaults_to_optimal_mode() {
        let st = HudState::default();
        assert_eq!(st.play_mode, PlayMode::SimOptimal);
        assert!(st.auto_build);
        assert!(st.auto_roads);
        assert!(st.auto_recruit);
        assert!(!st.follow_ai);
        assert!(st.optimal_thought.is_empty());
    }

    #[test]
    fn speed_step_buttons_clamp_to_1x_through_10x() {
        assert_eq!(speed_step_down(0), 1);
        assert_eq!(speed_step_down(1), 1);
        assert_eq!(speed_step_down(5), 4);
        assert_eq!(speed_step_down(10), 9);
        assert_eq!(speed_step_up(0), 1);
        assert_eq!(speed_step_up(1), 2);
        assert_eq!(speed_step_up(9), 10);
        assert_eq!(speed_step_up(10), 10);
    }

    /// M16 P2: HudState::default() initializes the overview state cleanly
    /// (dialog closed, Buildings tab, Locate cycle at 0, roster open).
    #[test]
    fn hud_state_defaults_init_overview_cleanly() {
        let st = HudState::default();
        assert!(!st.overview_open);
        assert_eq!(st.overview_tab, OverviewTab::Buildings);
        assert_eq!(st.locate_building_idx, 0);
        assert!(st.roster_open);
        assert_eq!(OverviewTab::default(), OverviewTab::Buildings);
        assert_eq!(OverviewTab::Buildings.label(), "Buildings");
        assert_eq!(OverviewTab::Resources.label(), "Resources");
        assert_eq!(OverviewTab::TechQuests.label(), "Tech & Quests");
        assert_eq!(OverviewTab::BotsEvo.label(), "Bots & Evolution");
        assert_eq!(OverviewTab::CitiesWorld.label(), "Cities & World");
        // M18: the 6th tab + its cache default cleanly.
        assert_eq!(OverviewTab::Insights.label(), "Insights");
        assert!(st.insights_cache.stats.is_none() && st.insights_cache.insights.is_none());
        // Globe minimap defaults open with no pending rotation request.
        assert!(st.minimap_open);
        assert!(st.minimap_dir_request.is_none());
    }

    /// M19 Pass B: minimap overlay filters default cleanly (bots ON, ores +
    /// forests OFF) and every god-game / save-load request field starts
    /// idle (None / false) so the app consumes nothing on the first frame.
    #[test]
    fn m19_hud_defaults_and_minimap_filters_init_cleanly() {
        let st = HudState::default();
        assert!(st.map_show_bots, "bots overlay defaults ON");
        assert!(!st.map_show_ores);
        assert!(!st.map_show_forests);
        assert!(st.rally_request.is_none());
        assert!(st.clone_bot_request.is_none());
        assert!(st.favor_species_request.is_none());
        assert!(!st.save_request);
        assert!(!st.load_request);
        assert!(!st.cycle_era_request);
    }

    /// M21 Pass B: every starship-stage / mission-modal request field
    /// defaults to false (the app consumes nothing on the first frame).
    #[test]
    fn m21_starship_hud_defaults_init_cleanly() {
        let st = HudState::default();
        assert!(!st.build_rocket_stage_request);
        assert!(!st.launch_request);
        assert!(!st.victory_modal_open);
        assert!(!st.victory_modal_shown);
        assert!(!st.deploy_new_planet_request);
    }

    #[test]
    fn build_check_does_not_reveal_undiscovered_tiles() {
        let mut colony = Colony::new(11);
        let hidden = TileCoord::new(crate::voxel::Face::NegY, 0, 0);
        colony.discovered.fill(0);
        assert_eq!(
            build_check(&colony, Building::Road, hidden).as_deref(),
            Some("Unexplored")
        );
    }

    #[test]
    fn minimap_unknown_tiles_are_fixed_mist_and_ignore_hidden_terrain() {
        let mut colony = Colony::new(11);
        let tile = TileCoord::new(crate::voxel::Face::NegY, 0, 0);
        let known_height = SEA_LEVEL + 3;
        colony.world.set_height(tile, known_height);
        colony.world.overlay.insert(tile, Block::Grass);
        colony.discovered.fill(255);
        let known_color = minimap_tile_color(&colony, tile);
        assert_ne!(known_color, [25, 38, 58]);

        colony.discovered.fill(0);
        let hidden_color = minimap_tile_color(&colony, tile);
        assert_eq!(hidden_color, [25, 38, 58]);

        colony.world.set_height(tile, SEA_LEVEL - 1);
        colony.world.overlay.insert(tile, Block::AetherCore);
        assert_eq!(minimap_tile_color(&colony, tile), hidden_color);
        colony.discovered[tile.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD - 1;
        assert_eq!(minimap_tile_color(&colony, tile), hidden_color);

        colony.world.set_height(tile, known_height);
        colony.world.overlay.insert(tile, Block::Grass);
        colony.discovered[tile.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        assert_eq!(minimap_tile_color(&colony, tile), known_color);
    }

    #[test]
    fn minimap_projection_centers_capital_and_roundtrips_all_faces() {
        let (cu, cv) = dir_to_map_uv(glam::Vec3::Y);
        assert!((cu - 0.5).abs() < 1e-5 && (cv - 0.5).abs() < 1e-5);
        for d in [
            glam::Vec3::Y,
            glam::Vec3::X,
            glam::Vec3::NEG_X,
            glam::Vec3::Z,
            glam::Vec3::NEG_Z,
            glam::Vec3::new(0.4, 0.7, -0.5).normalize(),
            glam::Vec3::new(-0.6, -0.3, 0.7).normalize(),
        ] {
            let (u, v) = dir_to_map_uv(d);
            let back = map_uv_to_dir(u, v);
            assert!(
                (back - d).length() < 1e-4,
                "roundtrip mismatch for {d:?}: uv=({u},{v}) -> {back:?}"
            );
        }
    }

    /// M18: the Insights cache scans the planet once per
    /// `(seed, sculpt_epoch, network_sig)` and refreshes the light ranking on
    /// the tick cadence (forced while the tab is open).
    #[test]
    fn insights_cache_caches_terrain_and_refreshes_ranking() {
        let mut st = HudState::default();
        let mut c = Colony::new(11);
        let (facts0, abilities0, archetype0) = {
            let first = st.insights_cache.ensure(&c, true).expect("boot snapshot");
            (first.facts.len(), first.abilities.len(), first.planet.archetype)
        };
        assert_eq!((facts0, abilities0), (6, 7));
        let stats_a = st.insights_cache.stats.expect("terrain scan cached");
        // Same key => NO rescan (identical cached scan).
        st.insights_cache.ensure(&c, false);
        assert_eq!(st.insights_cache.stats.expect("cached"), stats_a);
        // Mining may remove a node and bump sculpt_epoch; that is a legitimate
        // cache invalidation, so check the same-key case before ticking.
        for _ in 0..8 {
            c.tick();
        }
        // A sculpt bumps the epoch => the heavy scan is recomputed.
        c.sculpt_epoch += 1;
        st.insights_cache.ensure(&c, true);
        let stats_b = st.insights_cache.stats.expect("rescanned");
        let refreshed_archetype = st
            .insights_cache
            .insights
            .as_ref()
            .expect("refreshed snapshot")
            .planet
            .archetype;
        assert_ne!(stats_b.key(), stats_a.key());
        assert_eq!(refreshed_archetype, archetype0);
    }

    #[test]
    fn insights_cache_rescans_when_discovery_changes() {
        let mut c = Colony::new(11);
        let mut st = HudState::default();
        st.insights_cache.ensure(&c, true);
        let before = st.insights_cache.stats.expect("initial terrain scan");
        let hidden = crate::voxel::Face::ALL.iter().find_map(|&face| {
            (0..crate::voxel::FACE_N).find_map(|u| {
                (0..crate::voxel::FACE_N)
                    .map(|v| TileCoord::new(face, u, v))
                    .find(|tile| !c.is_tile_discovered(*tile))
            })
        });
        let tile = hidden.expect("boot colony must have undiscovered terrain");
        c.world.overlay.insert(tile, Block::Obsidian);
        c.discovered[tile.index()] = crate::sim::DISCOVERED_KNOWN_THRESHOLD;
        c.fog_epoch = c.fog_epoch.wrapping_add(1);

        st.insights_cache.ensure(&c, true);
        let after = st.insights_cache.stats.expect("discovery terrain scan");
        assert!(after.total_tiles > before.total_tiles);
    }

    /// M16 P2: all_quests returns all 10 quests in order (steps 1..=10,
    /// total 10 each); the boot colony has completed none of them yet.
    #[test]
    fn all_quests_returns_ten_ordered_steps() {
        let colony = Colony::new(11);
        let quests = crate::ai::strategy::all_quests(&colony);
        assert_eq!(quests.len(), 10);
        assert!(quests.iter().zip(1..).all(|(q, i)| q.step == i && q.total == 10));
        assert!(quests.iter().all(|q| !q.done), "boot colony finishes quests");
        assert_eq!(quests[0].title, "Build a Sawmill");
        // M21: the ladder now ends with the Age V Starship Program.
        assert_eq!(
            quests[8].title,
            "Research Orbital Rocketry & Build Launchpad"
        );
        assert_eq!(
            quests[9].title,
            "Assemble & Launch the Colony Starship"
        );
    }

    fn collect_inspector_text(shape: &egui::Shape, text: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(label) => text.push(label.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_inspector_text(shape, text);
                }
            }
            _ => {}
        }
    }

    fn inspector_text(colony: &Colony, st: &mut HudState) -> String {
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                [800.0, 600.0].into(),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input(), |ui| {
            building_inspector(ui.ctx(), colony, st, egui::Rect::ZERO, egui::Rect::ZERO);
        });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| {
            building_inspector(ui.ctx(), colony, st, egui::Rect::ZERO, egui::Rect::ZERO);
        });
        out.textures_delta.clear();
        let mut text = Vec::new();
        for shape in &out.shapes {
            collect_inspector_text(&shape.shape, &mut text);
        }
        text.join("\n")
    }

    #[test]
    fn inspector_conceals_undiscovered_terrain_and_resources() {
        let mut colony = Colony::new(11);
        let tile = TileCoord::new(crate::voxel::Face::NegY, 0, 0);
        colony.discovered.fill(255);
        colony
            .world
            .add_node(crate::voxel::SurfaceNode {
                tile,
                kind: Block::AetherCore,
            });
        let mut st = HudState {
            selected_tile: Some(tile),
            ..Default::default()
        };
        let known = inspector_text(&colony, &mut st);
        assert!(known.contains("AetherCore"), "known inspector: {known}");

        colony.discovered[tile.index()] = 0;
        let hidden = inspector_text(&colony, &mut st);
        assert!(hidden.contains("Unexplored"), "hidden inspector: {hidden}");
        assert!(!hidden.contains("AetherCore"), "hidden inspector: {hidden}");
        assert!(!hidden.contains("Surface:"), "hidden inspector: {hidden}");
        assert!(!hidden.contains("Height"), "hidden inspector: {hidden}");
    }

    #[test]
    fn terrain_census_ignores_undiscovered_heights() {
        let mut colony = Colony::new(12);
        let known = TileCoord::new(crate::voxel::Face::PosY, 1, 1);
        let hidden = TileCoord::new(crate::voxel::Face::PosY, 2, 2);
        colony.discovered.fill(0);
        colony.discovered[known.index()] = 255;
        colony.world.heights[known.index()] = SEA_LEVEL + 20;
        colony.world.heights[hidden.index()] = SEA_LEVEL + 30;

        let census = discovered_terrain_census(&colony);
        assert_eq!(census.snow, 1);
        assert_eq!(census.ocean, 0);
    }

    #[test]
    fn highway_preview_drain_uses_only_discovered_tiles() {
        let mut colony = Colony::new(13);
        let known = TileCoord::new(crate::voxel::Face::NegY, 3, 3);
        let hidden = TileCoord::new(crate::voxel::Face::NegY, 4, 4);
        colony.discovered.fill(0);
        colony.discovered[known.index()] = 255;
        colony.world.overlay.insert(known, Block::Grass);
        colony.world.overlay.insert(hidden, Block::Obsidian);
        let preview = vec![
            (known, BlueprintKind::Ramp),
            (hidden, BlueprintKind::Ramp),
        ];

        assert_eq!(
            discovered_preview_drain(&colony, &preview),
            Some(Block::Grass.energy_drain_mult())
        );
        colony.discovered[known.index()] = 0;
        assert_eq!(discovered_preview_drain(&colony, &preview), None);
    }

    #[test]
    fn bot_inspector_does_not_reveal_hidden_infrastructure() {
        let mut colony = Colony::new(15);
        let hidden = TileCoord::new(crate::voxel::Face::PosY, 5, 5);
        colony.discovered.fill(0);
        let id = colony.bots[0].id;
        {
            let bot = colony.bots.iter_mut().find(|b| b.id == id).unwrap();
            bot.tile = hidden;
            bot.prev_tile = hidden;
            bot.path.clear();
            bot.target = None;
            bot.carrying = None;
            bot.mining_accum = 0.0;
        }
        colony.tunnels.insert(hidden, 5);
        let mut st = HudState {
            selected_bot: Some(id),
            ..Default::default()
        };

        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                [800.0, 600.0].into(),
            )),
            ..Default::default()
        };
        let mut first = ctx.run_ui(input(), |ui| {
            bot_inspector(ui.ctx(), &colony, &mut st, egui::Rect::ZERO, egui::Rect::ZERO);
        });
        first.textures_delta.clear();
        let out = ctx.run_ui(input(), |ui| {
            bot_inspector(ui.ctx(), &colony, &mut st, egui::Rect::ZERO, egui::Rect::ZERO);
        });
        let mut text = Vec::new();
        for shape in &out.shapes {
            collect_inspector_text(&shape.shape, &mut text);
        }
        let rendered = text.join("\n");
        assert!(
            !rendered.contains("In Tunnel"),
            "hidden tunnel leaked into bot inspector: {rendered}"
        );
        assert!(
            rendered.contains("Unexplored"),
            "hidden bot location should be marked unexplored: {rendered}"
        );
    }

    #[test]
    fn metabolism_tab_conceals_hidden_bot_terrain_and_infrastructure() {
        let mut colony = Colony::new(15);
        let hidden_tunnel = TileCoord::new(crate::voxel::Face::PosY, 5, 5);
        let hidden_surface = TileCoord::new(crate::voxel::Face::NegY, 6, 6);
        colony.discovered.fill(0);
        colony.tunnels.insert(hidden_tunnel, 5);
        colony.world.overlay.insert(hidden_surface, Block::Obsidian);
        for (bot, tile) in colony.bots.iter_mut().zip([hidden_tunnel, hidden_surface]) {
            bot.tile = tile;
            bot.prev_tile = tile;
            bot.path.clear();
        }
        let mut st = HudState::default();
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                [800.0, 600.0].into(),
            )),
            ..Default::default()
        };
        let mut first = ctx.run_ui(input(), |ui| {
            overview_metabolism_tab(ui, &colony, &mut st);
        });
        first.textures_delta.clear();
        let out = ctx.run_ui(input(), |ui| {
            overview_metabolism_tab(ui, &colony, &mut st);
        });
        let mut text = Vec::new();
        for shape in &out.shapes {
            collect_inspector_text(&shape.shape, &mut text);
        }
        let rendered = text.join("\n");
        assert!(
            !rendered.contains("Obsidian"),
            "hidden surface material leaked into metabolism: {rendered}"
        );
        assert!(
            !rendered.contains("ROAD"),
            "hidden tunnel/road status leaked into metabolism: {rendered}"
        );
        assert!(
            rendered.contains("Unexplored"),
            "hidden bot burn should be marked unexplored: {rendered}"
        );
    }

    #[test]
    fn undiscovered_bot_reads_are_not_evaluated() {
        let mut colony = Colony::new(14);
        let hidden = TileCoord::new(crate::voxel::Face::PosY, 5, 5);
        colony.discovered.fill(0);
        let value = discovered_value(&colony, hidden, || {
            panic!("hidden terrain read was evaluated")
        });
        assert_eq!(value, None);
    }

    #[test]
    fn right_aligned_hud_windows_fit_without_overlap() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
            let ctx = egui::Context::default();
            let mut colony = Colony::new(11);
            for _ in 0..80 {
                colony.tick();
            }
            let mut st = HudState::default();
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, h),
                )),
                ..Default::default()
            };
            for _ in 0..4 {
                ctx.begin_pass(input());
                draw(&ctx, &colony, &mut st, 10.0, glam::Vec3::Y, &crate::render::camera::OrbitCamera::default(), None);
                let _ = ctx.end_pass();
            }
            let names = [
                "civ_score_card",
                "bot_roster_card",
                "globe_minimap_card",
                "cities_card_float",
            ];
            let rects: Vec<(&str, egui::Rect)> = ctx.memory(|mem| {
                names
                    .into_iter()
                    .map(|name| {
                        let rect = mem
                            .area_rect(egui::Id::unique(name))
                            .unwrap_or_else(|| panic!("missing HUD window rect for {name}"));
                        (name, rect)
                    })
                    .collect()
            });
            for &(name, rect) in &rects {
                if name == "cities_card_float" {
                    assert!(
                        rect.right() < w * 0.5 && (rect.left() - 8.0).abs() <= 4.0,
                        "[{w}x{h}] HUD window {name} should align 8px from left edge: {rect:?}"
                    );
                } else {
                    assert!(
                        rect.left() > w * 0.5 && (rect.right() - (w - 8.0)).abs() <= 6.0,
                        "[{w}x{h}] HUD window {name} should align ~8px from right edge: {rect:?}"
                    );
                }
            }
            for i in 0..rects.len() {
                for j in (i + 1)..rects.len() {
                    let (a_name, a_rect) = rects[i];
                    let (b_name, b_rect) = rects[j];
                    assert!(
                        !a_rect.intersects(b_rect),
                        "[{w}x{h}] HUD windows {a_name} ({a_rect:?}) and {b_name} ({b_rect:?}) overlap"
                    );
                }
            }
        }
    }

    #[test]
    fn hud_windows_reflow_when_viewport_resizes() {
        let ctx = egui::Context::default();
        let mut colony = Colony::new(11);
        for _ in 0..80 {
            colony.tick();
        }
        let mut st = HudState::default();
        let make_input = |w: f32, h: f32| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, h),
            )),
            ..Default::default()
        };
        for _ in 0..3 {
            ctx.begin_pass(make_input(1280.0, 720.0));
            draw(&ctx, &colony, &mut st, 10.0, glam::Vec3::Y, &crate::render::camera::OrbitCamera::default(), None);
            let _ = ctx.end_pass();
        }
        let civ_h_720 = ctx
            .memory(|mem| mem.area_rect(egui::Id::unique("civ_score_card")))
            .expect("civ_score_card rect at 720p")
            .height();
        for _ in 0..3 {
            ctx.begin_pass(make_input(1920.0, 1080.0));
            draw(&ctx, &colony, &mut st, 10.0, glam::Vec3::Y, &crate::render::camera::OrbitCamera::default(), None);
            let _ = ctx.end_pass();
        }
        let civ_h_1080 = ctx
            .memory(|mem| mem.area_rect(egui::Id::unique("civ_score_card")))
            .expect("civ_score_card rect at 1080p")
            .height();
        assert!(
            civ_h_1080 > civ_h_720 + 60.0,
            "CIV SCORE should auto-expand in height on 1080p: 720p={civ_h_720}, 1080p={civ_h_1080}"
        );
        let names = [
            "civ_score_card",
            "bot_roster_card",
            "globe_minimap_card",
            "cities_card_float",
        ];
        let rects: Vec<(&str, egui::Rect)> = ctx.memory(|mem| {
            names
                .into_iter()
                .map(|name| {
                    let rect = mem
                        .area_rect(egui::Id::unique(name))
                        .unwrap_or_else(|| panic!("missing HUD window rect for {name}"));
                    (name, rect)
                })
                .collect()
        });
        for &(name, rect) in &rects {
            if name == "cities_card_float" {
                assert!(
                    rect.left() < 32.0,
                    "after resize, {name} should stay anchored to left edge: {rect:?}"
                );
            } else {
                assert!(
                    rect.right() > 1800.0,
                    "after resize to 1920x1080, {name} should follow right edge: {rect:?}"
                );
            }
        }
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (a_name, a_rect) = rects[i];
                let (b_name, b_rect) = rects[j];
                assert!(
                    !a_rect.intersects(b_rect),
                    "after resize, {a_name} ({a_rect:?}) and {b_name} ({b_rect:?}) overlap"
                );
            }
        }
    }

    #[test]
    fn all_edge_resize_anchors_opposite_side_and_clamps() {
        let base = egui::Rect::from_min_size(egui::pos2(200.0, 150.0), egui::vec2(300.0, 240.0));
        let min_sz = egui::vec2(180.0, 120.0);
        let max_sz = egui::vec2(600.0, 500.0);
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));

        // Left edge expands left while anchoring right edge.
        let left = apply_edge_drag(base, ResizeEdge::Left, egui::vec2(-40.0, 0.0), min_sz, max_sz, bounds);
        assert_eq!(left.min.x, 160.0);
        assert_eq!(left.max.x, base.max.x);
        assert_eq!(left.height(), base.height());

        // Right edge shrinks while anchoring left edge and respecting min width.
        let right = apply_edge_drag(base, ResizeEdge::Right, egui::vec2(-200.0, 0.0), min_sz, max_sz, bounds);
        assert_eq!(right.min.x, base.min.x);
        assert_eq!(right.width(), min_sz.x);

        // Top edge expands upward while anchoring bottom edge.
        let top = apply_edge_drag(base, ResizeEdge::Top, egui::vec2(0.0, -50.0), min_sz, max_sz, bounds);
        assert_eq!(top.min.y, 100.0);
        assert_eq!(top.max.y, base.max.y);

        // Bottom edge expands downward while anchoring top edge.
        let bottom = apply_edge_drag(base, ResizeEdge::Bottom, egui::vec2(0.0, 60.0), min_sz, max_sz, bounds);
        assert_eq!(bottom.min.y, base.min.y);
        assert_eq!(bottom.max.y, base.max.y + 60.0);

        // Corners adjust both axes and clamp inside viewport bounds.
        let tl = apply_edge_drag(base, ResizeEdge::TopLeft, egui::vec2(-400.0, -400.0), min_sz, max_sz, bounds);
        assert!(tl.min.x >= bounds.min.x);
        assert!(tl.min.y >= bounds.min.y);
        assert_eq!(tl.max, base.max);

        let tr = apply_edge_drag(base, ResizeEdge::TopRight, egui::vec2(40.0, -30.0), min_sz, max_sz, bounds);
        assert_eq!(tr.min.x, base.min.x);
        assert_eq!(tr.max.x, base.max.x + 40.0);
        assert_eq!(tr.min.y, base.min.y - 30.0);
        assert_eq!(tr.max.y, base.max.y);

        let bl = apply_edge_drag(base, ResizeEdge::BottomLeft, egui::vec2(-30.0, 40.0), min_sz, max_sz, bounds);
        assert_eq!(bl.min.x, base.min.x - 30.0);
        assert_eq!(bl.max.x, base.max.x);
        assert_eq!(bl.min.y, base.min.y);
        assert_eq!(bl.max.y, base.max.y + 40.0);

        let br = apply_edge_drag(base, ResizeEdge::BottomRight, egui::vec2(50.0, 35.0), min_sz, max_sz, bounds);
        assert_eq!(br.min, base.min);
        assert_eq!(br.max, base.max + egui::vec2(50.0, 35.0));
    }
}
