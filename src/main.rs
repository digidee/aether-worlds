//! Aether Worlds — main (Milestone 16): ONE TRUE 360° CUBE-SPHERE VOXEL
//! PLANET + surface-only colony + watchable AI. The planet is a genuine
//! watertight 6-face equiangular voxel sphere (24,576 tiles, no smooth globe
//! underneath); everything happens on its surface; pulsing 3D action
//! beacons plus [Follow AI] and the color-coded strategy feed make the
//! Optimal effortless to watch. winit 0.30 loop (`run_app`) over ONE continuous
//! wheel-zoom chain (16..260): close surface building -> full 360° voxel
//! planet in orbit. Headless `--render-test` (zoom-sweep PNGs) and
//! `--playtest` (PASS).

mod ai;
mod gpu;
mod render;
mod render_test;
mod sim;
mod voxel;

mod audio;

use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glam::{FloatExt, Vec3};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, PhysicalPosition},
    event::{ElementState, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::{Window, WindowAttributes, WindowId},
};

use render::Renderer;
use render::camera::OrbitCamera;
use render::entities::GhostBox;
use render::hud::{HudState, PlayMode, Tool, build_check};
use sim::Colony;
use sim::actions::{self, ActionBeacon, ActionResult, FeedKind, GameAction};
use sim::buildings::Building;
use sim::economy::{DeepMineral, Resource};
use sim::score;
use sim::r#terraform::{self, Brush};
use sim::tools;
use voxel::block::Block;
use voxel::raycast::raycast;
use voxel::{Face, PlanetTheme, SEA_LEVEL, TileCoord, step_tile, surface_pos_for, tile_normal};

#[cfg(test)]
const SEED: u64 = 1337;
const PLAYTEST_SEED: u64 = 2026_1221;
const LOGICAL: (f64, f64) = (1280.0, 720.0);

fn now_secs() -> f64 {
    UNIX_EPOCH.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Interactive launch seed: wall-clock entropy (render-test / playtest stay
/// deterministic on their own fixed seeds).
fn random_seed() -> u64 {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // SplitMix-style mix so tiny clock differences decorrelate.
    let mut x = n as u64;
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x.wrapping_mul(0x94D0_49BB_1331_11EB) ^ x >> 31
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Keep this first: soak mode must never initialize winit, a window, or wgpu.
    if args.iter().any(|a| a == "--soak-space") {
        match ai::soak::run_space_soak(&args[1..]) {
            Ok(true) => return,
            Ok(false) => std::process::exit(1),
            Err(message) => {
                eprintln!("[soak-space] error: {message}");
                std::process::exit(2);
            }
        }
    }
    if args.iter().any(|a| a == "--soak-deep") {
        ai::soak::run_deep_soak(&args[1..]);
        return;
    }
    if args.iter().any(|a| a == "--render-test") {
        render_test::render_test();
        return;
    }
    if args.iter().any(|a| a == "--playtest") {
        playtest();
        return;
    }
    let seed = random_seed();
    println!("[boot] interactive universe seed {seed}");
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.run_app(&mut App::new(seed)).expect("run_app");
}

// ---------------------------------------------------------------- app (windowed)

struct App {
    window: Option<Window>,
    gpu: Option<gpu::Gpu<'static>>,
    renderer: Option<Renderer>,
    colony: Colony,
    cam: OrbitCamera,
    hud: HudState,
    egui_events: Vec<egui::Event>,
    mouse_pos: LogicalPosition<f64>,
    right_down: bool,
    left_down: bool,
    left_press_pos: LogicalPosition<f64>,
    left_dragged: bool,
    left_started_over_hud: bool,
    keys_held: HashSet<PhysicalKey>,
    modifiers: ModifiersState,
    sim_tick_acc: f64,
    last_frame: Instant,
    pending_sim_ms: f32,
    pending_sim_ticks: u32,
    size: [u32; 2],
    /// Harvest spark queued on a tile (consumed by the next frame).
    pending_spark: Option<TileCoord>,
    /// M11 pulsing 3D action beacons (spawned on every executed action).
    beacons: Vec<ActionBeacon>,
    /// Phase 4 interactive voyage; direct colony deployment remains available
    /// to deterministic headless callers.
    voyage: Option<render::voyage::VoyageState>,
    voyage_start_dist: f32,
    galaxy: render::galaxy::GalaxySystem,
    galaxy_cam: render::galaxy::GalaxyCamera,
    galaxy_mode: bool,
    /// Real home colony preserved while inspecting an uncolonized world.
    stashed_home_colony: Option<(usize, Colony)>,
    /// Real-time interplanetary freighter delivery timer.
    freighter_import_timer: f32,
    // ---- Milestone 3: audio + event SFX bookkeeping ----
    audio: audio::AudioEngine,
    prev_wood_chopped: u32,
    prev_mineral_mined: u32,
    prev_hammer_taps: u32,
    prev_energy_shares: u32,
    last_work_sfx: Instant,
    prev_buildings: usize,
    prev_tech: usize,
    prev_mastery: bool,
    prev_explored_faces: u8,
    prev_landmarks_mask: u32,
    prev_meteor_impacts: u32,
    prev_dyson_nodes: u32,
    prev_dilemma_active: bool,
    prev_underground_overrides: usize,
    prev_mine_shafts: usize,
    prev_completed_core_tunnels: usize,
    // ---- Milestone 22 Pass B: live highway hover preview ----
    /// Hovered tile while the Highway tool is active (preview endpoint).
    hovered_tile: Option<TileCoord>,
    /// Cache key `(start, goal, sculpt_epoch)` of the current preview.
    highway_preview_key: Option<(TileCoord, TileCoord, u64)>,
    /// Cached `(tile, kind)` pairs for the live highway hover preview.
    highway_preview: Vec<(TileCoord, sim::buildings::BlueprintKind)>,
}

impl App {
    fn new(seed: u64) -> Self {
        let colony = Colony::new(seed);
        let galaxy = render::galaxy::GalaxySystem::generate(
            seed,
            colony.world.theme,
            &colony.conquered_biomes,
        );
        let prev_explored_faces = colony.explored_faces_rewarded;
        let prev_landmarks_mask = colony.discovered_landmarks_mask;
        Self {
            window: None,
            gpu: None,
            renderer: None,
            colony,
            cam: OrbitCamera::default(),
            hud: HudState::default(),
            egui_events: Vec::new(),
            mouse_pos: LogicalPosition::new(0.0, 0.0),
            right_down: false,
            left_down: false,
            left_press_pos: LogicalPosition::new(0.0, 0.0),
            left_dragged: false,
            left_started_over_hud: false,
            keys_held: HashSet::new(),
            modifiers: ModifiersState::default(),
            sim_tick_acc: 0.0,
            last_frame: Instant::now(),
            pending_sim_ms: 0.0,
            pending_sim_ticks: 0,
            size: [1280, 720],
            pending_spark: None,
            beacons: Vec::new(),
            voyage: None,
            voyage_start_dist: 48.0,
            galaxy,
            galaxy_cam: render::galaxy::GalaxyCamera::default(),
            galaxy_mode: false,
            stashed_home_colony: None,
            freighter_import_timer: 0.0,
            audio: audio::AudioEngine::new(),
            prev_wood_chopped: 0,
            prev_mineral_mined: 0,
            prev_hammer_taps: 0,
            prev_energy_shares: 0,
            last_work_sfx: Instant::now(),
            prev_buildings: 0,
            prev_tech: 0,
            prev_mastery: false,
            prev_explored_faces,
            prev_landmarks_mask,
            prev_meteor_impacts: 0,
            prev_dyson_nodes: 0,
            prev_dilemma_active: false,
            prev_underground_overrides: 0,
            prev_mine_shafts: 0,
            prev_completed_core_tunnels: 0,
            hovered_tile: None,
            highway_preview_key: None,
            highway_preview: Vec::new(),
        }
    }

    /// Rebuild the renderer for a freshly generated voxel world.
    fn rebuild_renderer(&mut self) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let r = Renderer::new(gpu, &mut self.colony.world, self.size);
        if let Some(surface) = &gpu.surface {
            surface.configure(
                &gpu.device,
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: r.surface_format,
                    width: self.size[0],
                    height: self.size[1],
                    present_mode: wgpu::PresentMode::Fifo,
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    color_space: wgpu::SurfaceColorSpace::Auto,
                    view_formats: vec![],
                    desired_maximum_frame_latency: 2,
                },
            );
        }
        self.renderer = Some(r);
    }

    /// Start discovery audio tracking at the current colony's cursors so a
    /// new planet or loaded save cannot replay old discoveries as new ones.
    fn sync_discovery_audio_tracking(&mut self) {
        self.prev_explored_faces = self.colony.explored_faces_rewarded;
        self.prev_landmarks_mask = self.colony.discovered_landmarks_mask;
        self.prev_meteor_impacts = self.colony.meteor_impacts_total;
        self.prev_dyson_nodes = self.colony.dyson_nodes;
        self.prev_dilemma_active = self.colony.active_dilemma.is_some();
    }

    /// Atomically adopt a loaded or seed-generated colony and refresh every
    /// renderer/cache that depends on the previous world.
    fn adopt_colony(&mut self, loaded: sim::Colony, message: String) {
        self.colony = loaded;
        self.galaxy = render::galaxy::GalaxySystem::generate(
            self.colony.seed,
            self.colony.world.theme,
            &self.colony.conquered_biomes,
        );
        self.galaxy_cam = render::galaxy::GalaxyCamera::default();
        self.galaxy_mode = false;
        self.rebuild_renderer();
        self.beacons.clear();
        self.hud.insights_cache = render::hud::InsightsCache::default();
        self.hud.minimap_cache = render::hud::MinimapCache::default();
        self.hud.selected_building = None;
        self.hud.selected_tile = None;
        self.hud.selected_bot = None;
        self.hud.highway_start = None;
        self.hud.core_bore_start = None;
        self.hud.camera_bookmarks = [None; 4];
        self.hud.victory_modal_open = false;
        self.hud.victory_modal_shown = false;
        self.prev_wood_chopped = self.colony.wood_chopped_total;
        self.prev_mineral_mined = self.colony.mineral_mined_total;
        self.prev_hammer_taps = self.colony.hammer_taps_total;
        self.prev_energy_shares = self.colony.energy_shares_total;
        self.prev_buildings = self.colony.buildings.len();
        self.prev_tech = self.colony.tech.researched.len();
        self.prev_underground_overrides = self.colony.world.underground.overrides.len();
        self.prev_mine_shafts = self
            .colony
            .buildings
            .iter()
            .filter(|b| b.kind == Building::MineShaft)
            .count();
        self.prev_completed_core_tunnels = self
            .colony
            .core_tunnels
            .iter()
            .filter(|tunnel| tunnel.complete)
            .count();
        self.sync_discovery_audio_tracking();
        self.cam.glide_to_dir(tile_normal(self.colony.core_tile));
        self.hud.follow_ai = false;
        self.note_action(
            &ActionResult {
                executed: true,
                label: message,
                tile: Some(self.colony.core_tile),
                feed: Some(FeedKind::Build),
            },
            "[Manual]",
        );
    }

    /// Exact mouse ray -> 360° sphere pick (planet centre = origin).
    fn pick(&self) -> Option<voxel::raycast::TileHit> {
        let aspect = self.size[0] as f32 / self.size[1].max(1) as f32;
        let ndc = [
            2.0 * self.mouse_pos.x as f32 / self.size[0] as f32 - 1.0,
            1.0 - 2.0 * self.mouse_pos.y as f32 / self.size[1] as f32,
        ];
        let (origin, dir) = self.cam.ray(ndc, aspect);
        raycast(&self.colony.world, origin, dir, 800.0)
    }

    fn handle_camera_bookmark(&mut self, slot: usize, force_save: bool) {
        if force_save || self.hud.camera_bookmarks[slot].is_none() {
            self.hud.camera_bookmarks[slot] = Some(render::hud::CameraBookmark {
                focus_dir: self.cam.focus_dir,
                yaw: self.cam.yaw,
                pitch: self.cam.pitch,
                dist: self.cam.dist,
            });
            self.hud.active_toast =
                Some((format!("VIEW BOOKMARK #{} SAVED", slot + 1), 3.0));
            self.audio.trigger(audio::Sfx::DiscoveryChime);
        } else if let Some(bm) = self.hud.camera_bookmarks[slot] {
            self.cam.glide_to_dir(bm.focus_dir);
            self.cam.zoom_preset(bm.dist);
            self.cam.yaw = bm.yaw;
            self.cam.pitch = bm.pitch;
            self.hud.follow_ai = false;
            self.hud.follow_bot_id = None;
            if self.galaxy_mode {
                self.galaxy_mode = false;
            }
        }
    }

    fn toggle_galaxy_mode(&mut self) {
        let time = render::scene_time(&self.colony);
        if self.cam.dist < render::camera::GALAXY_ALTITUDE {
            self.cam.zoom_preset(render::camera::PRESET_GALAXY);
            self.cam.glide_to_dir(Vec3::Y);
            self.cam.system_offset_target =
                Some(self.galaxy.unified_world_pos(Vec3::ZERO, time));
        } else {
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
            self.cam.glide_to_dir(tile_normal(self.colony.core_tile));
            self.cam.system_offset_target = Some(Vec3::ZERO);
        }
    }

    fn pick_galaxy_planet(&mut self) {
        let aspect = self.size[0] as f32 / self.size[1].max(1) as f32;
        let ndc = [
            2.0 * self.mouse_pos.x as f32 / self.size[0] as f32 - 1.0,
            1.0 - 2.0 * self.mouse_pos.y as f32 / self.size[1] as f32,
        ];
        let time = render::scene_time(&self.colony);
        let (ro, rd) = self.cam.ray(ndc, aspect);
        let picked = self.galaxy.unified_ray_pick(ro, rd, time);
        let ready = self.colony.can_launch_starship() || self.colony.starship_launched;
        if ready
            && let Some(idx) = picked
            && self.galaxy_cam.selected_planet == Some(idx)
            && idx != self.galaxy.current_planet_idx()
            && !self.galaxy.planets[idx].colonized
        {
            self.hud.colonize_galaxy_planet_request = Some(idx);
            return;
        }
        self.galaxy_cam.selected_planet = picked;
        self.cam.system_offset_target = Some(match picked {
            Some(idx) => self.galaxy.unified_planet_pos(idx, time),
            None => self.galaxy.unified_world_pos(Vec3::ZERO, time),
        });
    }

    fn switch_viewed_planet(&mut self, target_idx: usize) {
        if target_idx == self.galaxy.viewed_planet_idx
            || target_idx >= self.galaxy.planets.len()
        {
            return;
        }
        let time = render::scene_time(&self.colony);
        let old_tick_count = self.colony.tick_count;
        if let Some(cur_p) = self.galaxy.planets.get_mut(self.galaxy.viewed_planet_idx)
            && cur_p.colonized
            && !self.colony.discovered.is_empty()
        {
            let known = self
                .colony
                .discovered
                .iter()
                .filter(|&&d| d >= sim::DISCOVERED_KNOWN_THRESHOLD)
                .count();
            cur_p.explored_frac = known as f32 / self.colony.discovered.len() as f32;
        }
        // Record the target planet's exact world offset BEFORE shifting the
        // unified origin so the camera handoff has zero jump.
        let target_offset = self.galaxy.unified_planet_pos(target_idx, time);
        let target = self.galaxy.planets[target_idx].clone();
        if !target.colonized {
            if self.stashed_home_colony.is_none() {
                self.stashed_home_colony = Some((
                    self.galaxy.viewed_planet_idx,
                    self.colony.clone(),
                ));
            }
            let mut preview = Colony::new_themed(target.seed, target.theme);
            preview.buildings.clear();
            preview.bots.clear();
            preview.tick_count = old_tick_count;
            preview.discovered.fill(if target.surveyed { 255 } else { 0 });
            preview.fog_dirty = true;
            preview.fog_frontier_dirty = true;
            preview.sync_dynasty_from(&self.colony);
            self.colony = preview;
            self.hud.inspecting_planet =
                Some((target.name.clone(), target.theme, target.owner, target.surveyed));
        } else if self
            .stashed_home_colony
            .as_ref()
            .is_some_and(|(idx, _)| *idx == target_idx)
        {
            let (_, stashed) = self
                .stashed_home_colony
                .take()
                .expect("stashed home colony exists");
            self.colony = stashed;
        } else {
            if let Some((home_idx, home_col)) = self.stashed_home_colony.take() {
                let _ = sim::save::save_dynasty_planet(&home_col, home_idx);
            } else {
                let _ = sim::save::save_dynasty_planet(
                    &self.colony,
                    self.galaxy.viewed_planet_idx,
                );
            }
            let mut loaded = sim::save::load_dynasty_planet(target_idx)
                .unwrap_or_else(|_| Colony::new_themed(target.seed, target.theme));
            loaded.sync_dynasty_from(&self.colony);
            self.colony = loaded;
        }
        self.galaxy.set_viewed_planet(target_idx);
        self.galaxy_cam.selected_planet = Some(target_idx);
        if target.colonized {
            self.hud.inspecting_planet = None;
        }
        // Shift system_offset by -target_offset so the camera stays at the
        // exact same world point and smoothly finishes gliding to Vec3::ZERO.
        self.cam.system_offset -= target_offset;
        self.cam.system_offset_target = Some(Vec3::ZERO);
        self.hud.selected_bot = None;
        self.hud.selected_tile = None;
        self.beacons.clear();
        self.rebuild_renderer();
        self.note_action(
            &ActionResult {
                executed: true,
                label: format!("Descended to {} ({})", target.name, target.theme.name()),
                tile: Some(self.colony.core_tile),
                feed: Some(FeedKind::Build),
            },
            "[Manual]",
        );
    }

    /// M11 brush ghost: glowing oriented footprint for the active tool.
    fn compute_ghost(&mut self) -> Option<GhostBox> {
        let hit = self.pick()?;
        let r = self.hud.brush.radius();
        match self.hud.tool {
            Tool::Inspect => None,
            // M20: the highway planner pins tiles (anchor ring FX); no ghost.
            Tool::Highway => None,
            Tool::DigDeep => {
                let valid = self.colony.is_tile_discovered(hit.tile);
                Some(GhostBox {
                    cells: r#terraform::footprint(hit.tile, r),
                    color: if valid {
                        [0.2, 0.85, 1.0]
                    } else {
                        [0.95, 0.25, 0.2]
                    },
                    emissive: if valid {
                        [0.15, 0.75, 0.9]
                    } else {
                        [0.95, 0.2, 0.15]
                    },
                    emissive_scale: 1.2,
                })
            }
            Tool::CoreBore => {
                let shaft = self
                    .colony
                    .mine_shafts()
                    .into_iter()
                    .filter(|&tile| {
                        self.colony.is_tile_discovered(tile)
                            && sim::pathfinding::heuristic(tile, hit.tile) <= 2
                    })
                    .min_by_key(|&tile| sim::pathfinding::heuristic(tile, hit.tile));
                let valid = shaft.is_some();
                Some(GhostBox {
                    cells: vec![shaft.unwrap_or(hit.tile)],
                    color: if valid {
                        [0.2, 0.95, 0.75]
                    } else {
                        [0.95, 0.25, 0.2]
                    },
                    emissive: if valid {
                        [0.15, 0.9, 0.65]
                    } else {
                        [0.95, 0.2, 0.15]
                    },
                    emissive_scale: 1.5,
                })
            }
            Tool::Demolish => {
                let occupied = r#terraform::building_at(&self.colony, hit.tile);
                Some(GhostBox {
                    cells: vec![hit.tile],
                    color: if occupied.is_some() {
                        [0.95, 0.5, 0.15]
                    } else {
                        [0.5, 0.5, 0.55]
                    },
                    emissive: if occupied.is_some() {
                        [0.9, 0.45, 0.1]
                    } else {
                        [0.4, 0.4, 0.45]
                    },
                    emissive_scale: 1.3,
                })
            }
            Tool::Build(kind) => {
                let reason = build_check(&self.colony, kind, hit.tile);
                let valid = reason.is_none();
                self.hud.build_reason = reason;
                Some(GhostBox {
                    cells: vec![hit.tile],
                    color: if valid {
                        [0.25, 0.95, 0.4]
                    } else {
                        [0.95, 0.25, 0.2]
                    },
                    emissive: if valid {
                        [0.2, 0.9, 0.35]
                    } else {
                        [0.95, 0.2, 0.15]
                    },
                    emissive_scale: 1.5,
                })
            }
            Tool::Cut | Tool::Fill | Tool::Tunnel => Some(GhostBox {
                cells: r#terraform::footprint(hit.tile, r),
                color: match self.hud.tool {
                    Tool::Cut => [1.0, 0.55, 0.15],
                    Tool::Fill => [0.85, 0.72, 0.35],
                    _ => [0.78, 0.45, 1.0],
                },
                emissive: match self.hud.tool {
                    Tool::Cut => [1.0, 0.55, 0.15],
                    Tool::Fill => [0.85, 0.72, 0.35],
                    _ => [0.78, 0.45, 1.0],
                },
                emissive_scale: 1.2,
            }),
        }
    }

    /// One LMB press (not over HUD): run the active tool at the pick.
    fn sculpt_press(&mut self) {
        if self.stashed_home_colony.is_some() {
            return;
        }
        let Some(hit) = self.pick() else { return };
        let brush = self.hud.brush;
        match self.hud.tool {
            Tool::Inspect => {
                // M14: select a BOT standing on the clicked tile (exact tile
                // first, else within face_dist <= 1); bots win over buildings
                // so an inspector never hides a bot under a storage shed.
                let bot = self
                    .colony
                    .bots
                    .iter()
                    .find(|b| b.tile == hit.tile)
                    .or_else(|| {
                        self.colony
                            .bots
                            .iter()
                            .find(|b| b.tile.face_dist(hit.tile) <= 1)
                    });
                if let Some(bot) = bot {
                    self.hud.selected_bot = Some(bot.id);
                    self.hud.selected_building = None;
                    self.hud.selected_tile = None;
                    return;
                }
                self.hud.selected_bot = None;
                // M13: select a building (exact tile first, else the nearest
                // within face_dist <= 1 so slightly off-center clicks still
                // select cleanly); otherwise select the bare tile.
                let b = self
                    .colony
                    .buildings
                    .iter()
                    .find(|b| b.tile == hit.tile)
                    .or_else(|| {
                        self.colony
                            .buildings
                            .iter()
                            .find(|b| b.tile.face_dist(hit.tile) <= 1)
                    });
                match b {
                    Some(b) => {
                        self.hud.selected_building = Some(b.tile);
                        self.hud.selected_tile = Some(b.tile);
                    }
                    None => {
                        self.hud.selected_building = None;
                        self.hud.selected_tile = Some(hit.tile);
                    }
                }
            }
            Tool::Cut => {
                let n = r#terraform::cut(&mut self.colony, hit.tile, brush);
                if n > 0 {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("queued {n} Cut blueprint(s) — bots dig 1 layer"),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
            }
            Tool::Fill => {
                let n = r#terraform::fill(&mut self.colony, hit.tile, brush);
                if n > 0 {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("queued {n} Fill blueprint(s) — bots raise 1 layer"),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
            }
            Tool::Tunnel => {
                let floor = r#terraform::tunnel_floor_h(&self.colony, hit.tile);
                if r#terraform::tunnel(&mut self.colony, hit.tile) {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("queued Tunnel blueprint (floor h={floor})"),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Road),
                        },
                        "[Manual]",
                    );
                }
            }
            Tool::Demolish => match r#terraform::demolish(&mut self.colony, hit.tile) {
                Some(r#terraform::Demolished::Building(kind)) => {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("demolished {}", kind.name()),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
                Some(r#terraform::Demolished::Blueprint(kind)) => {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!(
                                "cancelled {} blueprint",
                                match kind {
                                    sim::buildings::BlueprintKind::Cut { .. } => "Cut".to_string(),
                                    sim::buildings::BlueprintKind::Fill { .. } =>
                                        "Fill".to_string(),
                                    sim::buildings::BlueprintKind::Road { .. } =>
                                        "Road".to_string(),
                                    sim::buildings::BlueprintKind::Ramp => "Ramp".to_string(),
                                    sim::buildings::BlueprintKind::Tunnel { .. } =>
                                        "Tunnel".to_string(),
                                    sim::buildings::BlueprintKind::Build { kind } =>
                                        kind.name().to_string(),
                                    sim::buildings::BlueprintKind::RocketStage { stage } => {
                                        // M21: starship stage build.
                                        format!("Starship Stage {stage}")
                                    }
                                }
                            ),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Road),
                        },
                        "[Manual]",
                    );
                }
                None => {}
            },
            // M17 P2: Road/Ramp are PHYSICAL blueprints — the click queues
            // them (bots build) instead of instant placement. deck_h is
            // inferred from adjacent roads/tunnels/hubs so dragging across a
            // valley or lake queues one perfectly flat elevated viaduct.
            Tool::Build(kind) if matches!(kind, Building::Road | Building::Ramp) => {
                if build_check(&self.colony, kind, hit.tile).is_none() {
                    let deck_h = self.colony.inferred_deck_h(hit.tile);
                    let blueprint = if kind == Building::Road {
                        sim::buildings::BlueprintKind::Road { deck_h }
                    } else {
                        sim::buildings::BlueprintKind::Ramp
                    };
                    if self.colony.queue_blueprint(hit.tile, blueprint) {
                        self.note_action(
                            &ActionResult {
                                executed: true,
                                label: match kind {
                                    Building::Road => format!(
                                        "queued Road blueprint (deck h={deck_h}) — viaduct bots build"
                                    ),
                                    _ => "queued Ramp blueprint — bots pave the step".to_string(),
                                },
                                tile: Some(hit.tile),
                                feed: Some(FeedKind::Road),
                            },
                            "[Manual]",
                        );
                    }
                }
            }
            Tool::Build(kind) => {
                if build_check(&self.colony, kind, hit.tile).is_none() {
                    // Auto-flatten dry land pads; keep water intact under Road bridges!
                    let h = self.colony.world.height(hit.tile);
                    if kind != Building::Road || h >= crate::voxel::SEA_LEVEL {
                        // M15: CityHub manual placement gets a crisp 3x3
                        // city plaza; normal pads stay B1.
                        let brush = if kind == Building::CityHub {
                            Brush::B3
                        } else {
                            Brush::B1
                        };
                        r#terraform::flatten(&mut self.colony, hit.tile, h, brush);
                    }
                    // M20: CityHub stays an instant orbital drop-pod; every
                    // other building queues a PAID construction site so the
                    // player watches bots hammer it into existence.
                    if kind == Building::CityHub {
                        self.colony.try_place(kind, hit.tile);
                    } else if let Some(t) = self.colony.queue_building_site(kind, hit.tile) {
                        self.note_action(
                            &ActionResult {
                                executed: true,
                                label: format!(
                                    "Queued {} site at {} ({},{})",
                                    kind.name(),
                                    t.face.name(),
                                    t.u,
                                    t.v
                                ),
                                tile: Some(t),
                                feed: Some(FeedKind::Build),
                            },
                            "[Manual]",
                        );
                    }
                }
            }
            // M20: point-to-point smart highway planner — first click pins
            // the start tile (cyan-gold anchor ring), second click plans the
            // corridor (Esc / RMB cancels the pin).
            Tool::Highway => {
                match self.hud.highway_start {
                    None => {
                        self.hud.highway_start = Some(hit.tile);
                        self.hud.build_reason = Some(
                            "Highway start pinned -> click destination (Esc/RMB cancel)".into(),
                        );
                    }
                    Some(a) => {
                        let res = actions::plan_highway_between(&mut self.colony, a, hit.tile);
                        if res.executed {
                            self.audio.trigger(audio::Sfx::TechUnlock); // success chime
                            self.note_action(&res, "[Manual]");
                        } else {
                            self.hud.build_reason = Some(res.label);
                        }
                        self.hud.highway_start = None;
                    }
                }
            }
            Tool::DigDeep => {
                let radius = match self.hud.brush {
                    Brush::B1 => 0,
                    Brush::B3 => 1,
                    Brush::B5 => 2,
                };
                let depth = self
                    .hud
                    .dig_depth
                    .clamp(1, crate::voxel::MAX_UNDERGROUND_DEPTH);
                let added = self.colony.add_dig_zone(hit.tile, radius, depth);
                if added > 0 {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("Queued {added} underground dig order(s) at D{depth}"),
                            tile: Some(hit.tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
            }
            Tool::CoreBore => {
                let shaft = self
                    .colony
                    .mine_shafts()
                    .into_iter()
                    .filter(|&t| {
                        self.colony.is_tile_discovered(t)
                            && sim::pathfinding::heuristic(t, hit.tile) <= 2
                    })
                    .min_by_key(|&t| sim::pathfinding::heuristic(t, hit.tile));
                match (shaft, self.hud.core_bore_start) {
                    (None, _) => {
                        self.hud.build_reason = Some(
                            "Click a built MineShaft to link a Core Express Tunnel".into(),
                        );
                    }
                    (Some(a), None) => {
                        self.hud.core_bore_start = Some(a);
                        self.hud.build_reason = Some(
                            "CoreBore start pinned -> click destination MineShaft (Esc/RMB cancel)"
                                .into(),
                        );
                    }
                    (Some(b), Some(a)) => {
                        match self.colony.queue_core_tunnel(a, b) {
                            Ok(_) => {
                                self.audio.trigger(audio::Sfx::CoreBoreSurge);
                                self.note_action(
                                    &ActionResult {
                                        executed: true,
                                        label: format!(
                                            "Core Express bore started: {} <-> {}",
                                            a.face.name(),
                                            b.face.name()
                                        ),
                                        tile: Some(a),
                                        feed: Some(FeedKind::Tech),
                                    },
                                    "[Manual]",
                                );
                                self.hud.build_reason = None;
                            }
                            Err(msg) => {
                                self.hud.build_reason = Some(msg);
                            }
                        }
                        self.hud.core_bore_start = None;
                    }
                }
            }
        }
    }

    /// LMB held + moved: continue drag tools (cut/fill queue blueprints
    /// per swept tile, tunnel bores per swept tile).
    fn sculpt_drag(&mut self) {
        if self.stashed_home_colony.is_some() {
            return;
        }
        let Some(hit) = self.pick() else { return };
        let brush = self.hud.brush;
        match self.hud.tool {
            Tool::Cut => {
                r#terraform::cut(&mut self.colony, hit.tile, brush);
            }
            Tool::Fill => {
                r#terraform::fill(&mut self.colony, hit.tile, brush);
            }
            Tool::Tunnel => {
                r#terraform::tunnel(&mut self.colony, hit.tile);
            }
            Tool::DigDeep => {
                let radius = match brush {
                    Brush::B1 => 0,
                    Brush::B3 => 1,
                    Brush::B5 => 2,
                };
                let depth = self
                    .hud
                    .dig_depth
                    .clamp(1, crate::voxel::MAX_UNDERGROUND_DEPTH);
                self.colony.add_dig_zone(hit.tile, radius, depth);
            }
            Tool::CoreBore => {}
            _ => {}
        }
    }

    /// M11: spawn a pulsing beacon + feed entry for one executed action.
    fn note_action(&mut self, res: &ActionResult, prefix: &str) {
        let Some(tile) = res.tile else { return };
        let kind = res.feed.unwrap_or(FeedKind::Build);
        self.beacons.push(ActionBeacon {
            tile,
            kind,
            born_tick: self.colony.tick_count,
        });
        if self.beacons.len() > 32 {
            self.beacons.drain(..self.beacons.len() - 32);
        }
        self.hud.feed.insert(
            0,
            sim::actions::FeedEntry {
                tick: self.colony.tick_count,
                kind,
                label: format!("{prefix} {}", res.label),
                tile: Some(tile),
            },
        );
        self.hud.feed.truncate(6);
    }

    /// Keep the Optimal action label concise while retaining its explanation.
    fn note_optimal_action(&mut self, res: &ActionResult, prefix: &str, reason: &str) {
        let mut res = res.clone();
        let mut label = format!("{} -- {}", res.label, reason);
        if label.len() > 72 {
            let mut end = 72;
            while !label.is_char_boundary(end) {
                end -= 1;
            }
            label.truncate(end);
        }
        res.label = label;
        self.note_action(&res, prefix);
    }

    /// Immediate deployment used by deterministic callers and by the voyage
    /// swap. Keep this as the single place that resets renderer/HUD caches.
    fn deploy_to_new_planet_now(&mut self, seed: u64, target_theme: PlanetTheme) {
        let crew = self.colony.starship_crew.clone();
        let founder_gen = crew
            .iter()
            .map(|&(_, g, _)| g)
            .max()
            .unwrap_or(1)
            .saturating_add(1);
        let next_idx = self.colony.planet_index + 1;
        self.colony = self.colony.deploy_to_new_planet(seed, target_theme);
        self.hud = HudState::default();
        self.beacons.clear();
        self.rebuild_renderer();
        self.cam = OrbitCamera::default();
        self.prev_wood_chopped = 0;
        self.prev_mineral_mined = 0;
        self.prev_hammer_taps = 0;
        self.prev_energy_shares = 0;
        self.prev_buildings = 0;
        self.prev_tech = 0;
        self.prev_mastery = false;
        self.sync_discovery_audio_tracking();
        self.hud.feed.insert(
            0,
            sim::actions::FeedEntry {
                tick: 0,
                kind: FeedKind::Bot,
                label: format!(
                    "[BOT] Deployed {} evolved Gen-{founder_gen} champion founders onto Planet #{next_idx} ({})!",
                    crew.len(),
                    target_theme.name()
                ),
                tile: Some(self.colony.core_tile),
            },
        );
        self.hud.feed.truncate(6);
        println!(
            "[app] deployed Gen-{founder_gen} champion founders to Planet #{next_idx} {} seed {seed}",
            target_theme.name()
        );
    }

    /// Advance the real-time cutscene. Taking the state out first lets the
    /// Entry swap rebuild the renderer without holding a borrow on self.
    fn update_voyage(&mut self, dt: f32) {
        let Some(mut voyage) = self.voyage.take() else {
            return;
        };
        voyage.elapsed += dt;

        if voyage.act() == render::voyage::VoyageAct::Entry && !voyage.swapped_colony {
            let _ = sim::save::save_dynasty_planet(
                &self.colony,
                self.galaxy.current_planet_idx(),
            );
            self.deploy_to_new_planet_now(voyage.next_seed, voyage.to_theme);
            if let Some(dest_idx) = voyage.dest_planet_idx {
                self.galaxy.mark_colonized_and_switch(dest_idx);
            }
            self.galaxy_cam.selected_planet = Some(self.galaxy.viewed_planet_idx);
            self.hud.inspecting_planet = None;
            voyage.swapped_colony = true;
            self.cam = OrbitCamera {
                focus_dir: tile_normal(self.colony.core_tile),
                ..Default::default()
            };
        }

        match voyage.act() {
            render::voyage::VoyageAct::Ascent => {
                let p = voyage.act_progress();
                let eased = p * p * (3.0 - 2.0 * p);
                self.cam.dist = self.voyage_start_dist.lerp(250.0, eased);
                self.cam.zoom_target = None;
                self.cam.focus_target = None;
                if let Some(t) = self.colony.launch_anim.as_mut() {
                    *t += dt;
                } else {
                    self.colony.launch_anim = Some(dt);
                }
            }
            render::voyage::VoyageAct::Transit => {
                self.cam.dist = 250.0;
                self.cam.zoom_target = None;
                self.cam.focus_target = None;
            }
            render::voyage::VoyageAct::Entry => {
                let p = voyage.act_progress();
                let eased = p * p * (3.0 - 2.0 * p);
                self.cam.dist = 240.0f32.lerp(48.0, eased);
                self.cam.zoom_target = None;
                self.cam.focus_target = None;
            }
        }
        self.hud.follow_ai = false;
        self.hud.voyage_caption = Some(voyage.caption());
        if voyage.finished() {
            self.cam.dist = 48.0;
            self.hud.voyage_caption = None;
            self.voyage = None;
        } else {
            self.voyage = Some(voyage);
        }
    }

    /// Space/Esc skips directly to the landed colony, performing the same
    /// deployment and cache reset if Entry has not happened yet.
    fn skip_voyage(&mut self) {
        let Some(voyage) = self.voyage.take() else {
            return;
        };
        if !voyage.swapped_colony {
            let _ = sim::save::save_dynasty_planet(
                &self.colony,
                self.galaxy.current_planet_idx(),
            );
            self.deploy_to_new_planet_now(voyage.next_seed, voyage.to_theme);
            if let Some(dest_idx) = voyage.dest_planet_idx {
                self.galaxy.mark_colonized_and_switch(dest_idx);
            }
            self.cam = OrbitCamera {
                focus_dir: tile_normal(self.colony.core_tile),
                ..Default::default()
            };
        }
        self.cam.dist = 48.0;
        self.cam.zoom_target = None;
        self.cam.focus_target = None;
        self.hud.follow_ai = false;
        self.hud.voyage_caption = None;
    }

    fn frame(&mut self) {
        // Scale factor before any &mut self work (window borrow would clash).
        let ppp = self
            .window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0);
        let now = Instant::now();
        let raw_frame_ms = now.duration_since(self.last_frame).as_secs_f32() * 1000.0;
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        if let Some((_, rem)) = self.hud.active_toast.as_mut() {
            *rem -= dt;
            if *rem <= 0.0 {
                self.hud.active_toast = None;
            }
        }

        if self.stashed_home_colony.is_none() && self.hud.speed > 0.0 {
            let other_colonies: Vec<(PlanetTheme, String)> = self
                .galaxy
                .planets
                .iter()
                .enumerate()
                .filter(|(idx, planet)| {
                    *idx != self.galaxy.viewed_planet_idx && planet.colonized
                })
                .map(|(_, planet)| (planet.theme, planet.name.clone()))
                .collect();
            if !other_colonies.is_empty() {
                self.freighter_import_timer += dt * self.hud.speed;
                while self.freighter_import_timer >= 40.0 {
                    self.freighter_import_timer -= 40.0;
                    let drop_tile = self.colony.core_tile;
                    let mult = self.colony.freighter_import_mult();
                    for (theme, from_name) in &other_colonies {
                        let (resource, amount) = match theme {
                            PlanetTheme::Terran | PlanetTheme::Archipelago => {
                                (Resource::Planks, 4)
                            }
                            PlanetTheme::FrozenAlpine => (Resource::StoneBrick, 4),
                            PlanetTheme::VolcanicIron => (Resource::IronIngot, 4),
                            PlanetTheme::AetherDesert => (Resource::AetherCell, 2),
                        };
                        let amount = amount * mult;
                        let deep_mineral = match theme {
                            PlanetTheme::VolcanicIron => DeepMineral::Titanium,
                            PlanetTheme::FrozenAlpine => DeepMineral::Quartz,
                            PlanetTheme::AetherDesert => DeepMineral::Uranium,
                            PlanetTheme::Archipelago | PlanetTheme::Terran => DeepMineral::Copper,
                        };
                        self.colony.stockpile.add(resource, amount);
                        self.colony.stockpile.add_deep(deep_mineral, mult);
                        let exotic = Colony::exotic_index(*theme);
                        self.colony.exotics[exotic] += 1;
                        self.colony.spawn_drop_pod(
                            drop_tile,
                            resource,
                            amount,
                            from_name.clone(),
                        );
                        self.audio.trigger(audio::Sfx::DropPodLand);
                        self.note_action(
                            &ActionResult {
                                executed: true,
                                label: format!(
                                    "{} +{} {} +{} {} +1 {}",
                                    from_name,
                                    amount,
                                    resource.name(),
                                    mult,
                                    deep_mineral.name(),
                                    Colony::exotic_name(*theme)
                                ),
                                tile: Some(drop_tile),
                                feed: Some(FeedKind::Build),
                            },
                            "[FREIGHT]",
                        );
                    }
                }
            }
        }

        for (idx, name) in self.galaxy.tick_probes(dt) {
            if let Some((_, home)) = self.stashed_home_colony.as_mut() {
                home.tech.add_science(25);
            } else {
                self.colony.tech.add_science(25);
            }
            self.audio.trigger(audio::Sfx::DiscoveryChime);
            println!("[OBSERVER] Surveyed {name}! (+25 Sci)");
            if self.galaxy.viewed_planet_idx == idx {
                self.colony.discovered.fill(255);
                self.colony.fog_dirty = true;
                self.colony.fog_frontier_dirty = true;
                if let Some(info) = self.hud.inspecting_planet.as_mut() {
                    info.3 = true;
                }
            }
        }

        // Animated camera targets (presets / fly-to / follow).
        self.cam.tick(dt);
        // M22 Pass B: advance the smooth tile-to-tile bot glide with REAL
        // frame dt (4.2 tiles/s at 1x, scaling down to 0.1x slow-mo and up to
        // 6x fast-forward) so bots visibly GLIDE between tiles instead of snapping.
        if self.hud.speed > 0.0 {
            let glide_rate = 4.2 * self.hud.speed.clamp(0.1, 6.0);
            for b in &mut self.colony.bots {
                if b.step_t < 1.0 {
                    b.step_t = (b.step_t + dt * glide_rate).min(1.0);
                }
            }
        }
        // Pre-launch Planet Mastery modal: appears once as soon as Starship
        // Stage 4 finishes (BEFORE ignition) so the player can review their
        // mastery & pick a target world, leaving the full 3-act liftoff and
        // galaxy transit completely unobstructed.
        if self.voyage.is_none()
            && self.stashed_home_colony.is_none()
            && self.colony.can_launch_starship()
            && !self.hud.victory_modal_shown
        {
            self.hud.victory_modal_open = true;
            self.hud.victory_modal_shown = true;
        }
        if self.voyage.is_none()
            && let Some(t) = self.colony.launch_anim.as_mut()
        {
            *t += dt;
        }
        // M42: apply vault input on the next frame; Colony::tick never waits.
        if let Some(choice) = self.hud.dilemma_choice_request.take() {
            let result = if choice == usize::MAX {
                self.colony.active_dilemma = None;
                Ok("Ancient Vault left dormant".to_string())
            } else {
                self.colony.resolve_dilemma(choice)
            };
            self.cam.add_shake(0.35);
            self.audio.trigger(audio::Sfx::GodPowerCast);
            self.hud.active_toast = Some((result.unwrap_or_else(|error| error), 4.5));
        }
        // Phase 2: galaxy navigation and destination selection requests.
        if std::mem::take(&mut self.hud.toggle_galaxy_request) && self.voyage.is_none() {
            self.toggle_galaxy_mode();
        }
        let auto_observer_target = if std::mem::take(&mut self.hud.auto_observer_request) {
            self.galaxy.nearest_uncharted_planet()
        } else {
            None
        };
        let auto_survey_target = if self.hud.auto_survey_galaxy {
            let target = self.galaxy.nearest_uncharted_planet();
            let home_ready = if let Some((_, home)) = self.stashed_home_colony.as_ref() {
                home.can_launch_observer().is_ok()
                    && home.stockpile.get(Resource::IronIngot) >= 8
                    && home.stockpile.get(Resource::StoneBrick) >= 8
            } else {
                self.colony.can_launch_observer().is_ok()
                    && self.colony.stockpile.get(Resource::IronIngot) >= 8
                    && self.colony.stockpile.get(Resource::StoneBrick) >= 8
            };
            if home_ready { target } else { None }
        } else {
            None
        };
        if std::mem::take(&mut self.hud.launch_recon_satellite_request) {
            match self.colony.launch_recon_satellite() {
                Ok(n) => {
                    self.audio.trigger(audio::Sfx::RocketLaunch);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!(
                                "Orbital Observer Satellite #{n} deployed into polar orbit"
                            ),
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[RECON]",
                    );
                }
                Err(msg) => self.hud.build_reason = Some(msg),
            }
        }
        // In Optimal autonomy mode, automatically deploy Orbital Recon
        // Satellites only when surplus ingots & bricks exist so Starship
        // stages and Launchpad are never starved of materials.
        let auto_sat_cap = if self.colony.starship_stage >= 1 { 2 } else { 1 };
        if self.hud.play_mode == render::hud::PlayMode::SimOptimal
            && self.stashed_home_colony.is_none()
            && self.colony.recon_satellites < auto_sat_cap
            && self.colony.discovered_pct() < 80.0
            && self.colony.can_launch_observer().is_ok()
            && self.colony.stockpile.get(Resource::IronIngot) >= 14
            && self.colony.stockpile.get(Resource::StoneBrick) >= 18
            && self.colony.launch_recon_satellite().is_ok()
        {
            self.audio.trigger(audio::Sfx::RocketLaunch);
        }
        // Optimal autonomy deploys up to two Hover Engineers while preserving
        // the surplus needed for starship construction.
        if self.hud.play_mode == render::hud::PlayMode::SimOptimal
            && self.stashed_home_colony.is_none()
            && self.colony.hover_drones.len() < 2
            && !self.colony.blueprints.is_empty()
            && self.colony.stockpile.get(Resource::IronIngot) >= 10
            && self.colony.stockpile.get(Resource::AetherCell) >= 6
            && let Ok(n) = self.colony.build_hover_drone()
        {
            self.audio.trigger(audio::Sfx::BuildThud);
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: format!("Optimal AI deployed Hover Engineer Drone #{n}"),
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Build),
                },
                "[DRONE]",
            );
        }
        if let Some(kind) = self.hud.build_megastructure_request.take() {
            match self.colony.build_megastructure(kind) {
                Ok(msg) => {
                    self.audio.trigger(audio::Sfx::DysonChime);
                    self.cam.add_shake(0.45);
                    self.hud.active_toast = Some((msg.clone(), 4.5));
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: msg,
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[MEGA]",
                    );
                }
                Err(msg) => self.hud.active_toast = Some((msg, 3.5)),
            }
        }
        if let Some(idx) = std::mem::take(&mut self.hud.launch_observer_request)
            .or(auto_observer_target)
            .or(auto_survey_target)
        {
            let result = if let Some((_, home)) = self.stashed_home_colony.as_mut() {
                home.pay_observer_cost()
            } else {
                self.colony.pay_observer_cost()
            };
            let result = match result {
                Ok(()) => self.galaxy.launch_observer(idx),
                Err(msg) => Err(msg),
            };
            match result {
                Ok(name) => {
                    self.audio.trigger(audio::Sfx::RocketLaunch);
                    println!("[OBSERVER] Launched Observer Probe to {name}");
                }
                Err(msg) => self.hud.build_reason = Some(msg),
            }
        }
        if std::mem::take(&mut self.hud.exit_galaxy_request) {
            self.galaxy_cam.selected_planet = Some(self.galaxy.viewed_planet_idx);
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
            self.cam.system_offset_target = Some(Vec3::ZERO);
        }
        if let Some(idx) = std::mem::take(&mut self.hud.zoom_to_planet_request)
            && idx < self.galaxy.planets.len()
        {
            if self.galaxy.planets[idx].surveyed {
                self.switch_viewed_planet(idx);
            } else {
                self.galaxy_cam.selected_planet = Some(idx);
                self.cam.system_offset_target = Some(
                    self.galaxy
                        .unified_planet_pos(idx, render::scene_time(&self.colony)),
                );
            }
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
        }
        if std::mem::take(&mut self.hud.return_home_colony_request) {
            if let Some((home_idx, _)) = self.stashed_home_colony.as_ref() {
                self.switch_viewed_planet(*home_idx);
            } else {
                self.galaxy_cam.selected_planet = Some(self.galaxy.viewed_planet_idx);
                self.cam.system_offset_target = Some(Vec3::ZERO);
            }
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
        }
        if let Some(idx) = std::mem::take(&mut self.hud.select_galaxy_planet_request)
            && idx < self.galaxy.planets.len()
        {
            self.galaxy_cam.selected_planet = Some(idx);
            self.cam.system_offset_target =
                Some(self.galaxy.unified_planet_pos(idx, render::scene_time(&self.colony)));
        }
        if self.cam.zoom_target.is_some_and(|target| target < 300.0)
            && self.cam.dist < 420.0
            && let Some(idx) = self.galaxy_cam.selected_planet
            && idx != self.galaxy.viewed_planet_idx
            && self.galaxy.planets[idx].surveyed
        {
            self.switch_viewed_planet(idx);
        }
        if self.stashed_home_colony.is_some() {
            self.hud.sign_pact_request = None;
            self.hud.fulfill_bounty_request = false;
            self.hud.annex_planet_request = None;
            self.hud.build_dyson_node_request = false;
            self.hud.build_megastructure_request = None;
            self.hud.recruit_request = None;
            self.hud.build_hover_drone_request = false;
            self.hud.rally_request = None;
            self.hud.clone_bot_request = None;
            self.hud.build_rocket_stage_request = false;
            self.hud.launch_request = false;
            self.hud.deploy_new_planet_request = false;
            self.hud.favor_species_request = None;
            self.hud.selection_pressure_request = None;
            self.hud.splice_request = None;
            self.hud.cycle_era_request = false;
        }
        if std::mem::take(&mut self.hud.toggle_rivals_request) {
            self.galaxy.rivals_enabled = !self.galaxy.rivals_enabled;
        }
        if let Some(faction) = std::mem::take(&mut self.hud.sign_pact_request)
            && self.colony.stockpile.has(Resource::IronIngot, 4)
        {
            self.colony.stockpile.remove(Resource::IronIngot, 4);
            self.galaxy.set_pact(faction, true);
            self.audio.trigger(audio::Sfx::TechUnlock);
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: format!("Trade Pact signed with {}", faction.name()),
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Tech),
                },
                "[DIPLO]",
            );
        }
        if std::mem::take(&mut self.hud.fulfill_bounty_request) {
            match self.galaxy.fulfill_bounty(&mut self.colony) {
                Ok(msg) => {
                    self.audio.trigger(audio::Sfx::TechUnlock);
                    self.hud.active_toast = Some((msg.clone(), 4.5));
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: msg,
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Tech),
                        },
                        "[DIPLO]",
                    );
                }
                Err(msg) => self.hud.active_toast = Some((msg, 3.5)),
            }
        }
        if let Some(idx) = std::mem::take(&mut self.hud.annex_planet_request)
            && self.colony.stockpile.has(Resource::AetherCell, 6)
            && (self.colony.starship_stage >= 4
                || self.colony.starship_launched
                || self.colony.planet_index >= 2)
            && let Ok(msg) = self.galaxy.annex_rival_planet(idx)
        {
            self.colony.stockpile.remove(Resource::AetherCell, 6);
            self.audio.trigger(audio::Sfx::RocketLaunch);
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: msg,
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Tech),
                },
                "[DIPLO]",
            );
        }
        if std::mem::take(&mut self.hud.build_dyson_node_request) {
            match self.colony.build_dyson_node() {
                Ok(count) => {
                    self.audio.trigger(audio::Sfx::RocketLaunch);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!(
                                "Launched Dyson Collector #{count}/{} (+{}% Speed)",
                                Colony::DYSON_MAX_NODES,
                                count * 5
                            ),
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
                Err(reason) => {
                    self.hud.build_reason = Some(reason);
                }
            }
        }
        if std::mem::take(&mut self.hud.build_warp_gate_request) {
            match self.colony.build_warp_gate() {
                Ok(()) => {
                    self.audio.trigger(audio::Sfx::TechUnlock);
                    self.hud.active_toast = Some((
                        "AETHER WARP GATE ONLINE -- Ready for Sector Jump!".to_string(),
                        4.5,
                    ));
                }
                Err(reason) => self.hud.build_reason = Some(reason),
            }
        }
        if std::mem::take(&mut self.hud.warp_next_sector_request) {
            if self.colony.warp_gate_built {
                let crew = self.colony.top_champion_crew();
                let next_sector = self.colony.sector_index.saturating_add(1);
                self.colony.sector_index = next_sector;
                self.colony.dyson_nodes = 0;
                self.colony.warp_gate_built = false;
                let mut arrived = sim::Colony::new_with_seed_crew_themed(
                    random_seed(),
                    self.colony.world.theme,
                    self.colony.planet_index,
                    &crew,
                );
                arrived.sync_dynasty_from(&self.colony);
                arrived.dyson_nodes = 0;
                arrived.warp_gate_built = false;
                let message = format!("WARP JUMP COMPLETE: Arrived in Sector #{next_sector}!");
                self.adopt_colony(arrived, message.clone());
                let star_names = [
                    "Aether Sun",
                    "Lyra Forge",
                    "Hyperion Reach",
                    "Vega Crown",
                    "Orion Spire",
                ];
                self.galaxy.star_name = star_names
                    [(next_sector.saturating_sub(1) as usize) % star_names.len()]
                    .to_string();
                self.galaxy_cam.selected_planet = Some(self.galaxy.viewed_planet_idx);
                self.audio.trigger(audio::Sfx::RocketLaunch);
                self.hud.active_toast = Some((message, 4.5));
            } else {
                self.hud.build_reason = Some("Build an Aether Warp Gate first".to_string());
            }
        }
        if let Some(target_idx) = std::mem::take(&mut self.hud.travel_to_galaxy_planet_request)
            && target_idx != self.galaxy.current_planet_idx()
            && self
                .galaxy
                .planets
                .get(target_idx)
                .is_some_and(|planet| planet.colonized)
        {
            if let Some((home_idx, _)) = self.stashed_home_colony.as_ref() {
                self.switch_viewed_planet(*home_idx);
            }
            let target = self.galaxy.planets[target_idx].clone();
            let _ = sim::save::save_dynasty_planet(
                &self.colony,
                self.galaxy.current_planet_idx(),
            );
            let mut loaded = sim::save::load_dynasty_planet(target_idx)
                .unwrap_or_else(|_| Colony::new_themed(target.seed, target.theme));
            loaded.sync_dynasty_from(&self.colony);
            self.colony = loaded;
            self.galaxy.mark_colonized_and_switch(target_idx);
            self.galaxy_mode = false;
            self.hud.selected_bot = None;
            self.hud.selected_tile = None;
            self.hud.camera_bookmarks = [None; 4];
            self.hud.insights_cache = render::hud::InsightsCache::default();
            self.beacons.clear();
            self.rebuild_renderer();
            self.cam.glide_to_dir(tile_normal(self.colony.core_tile));
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: format!("Arrived at {} ({})", target.name, target.theme.name()),
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Build),
                },
                "[Manual]",
            );
        }
        if let Some(dest_idx) = std::mem::take(&mut self.hud.colonize_galaxy_planet_request)
            && let Some(dest) = self.galaxy.planets.get(dest_idx).cloned()
        {
            if let Some((home_idx, _)) = self.stashed_home_colony.as_ref() {
                self.switch_viewed_planet(*home_idx);
            }
            if self.colony.can_launch_starship()
                && !self.colony.starship_launched
                && self.colony.launch_starship().is_ok()
            {
                self.cam.add_shake(1.1);
                self.audio.trigger(audio::Sfx::RocketLaunch);
            }
            if self.colony.starship_launched {
                let time = render::scene_time(&self.colony);
                let current_idx = self.galaxy.current_planet_idx();
                let pad = self
                    .colony
                    .launchpad_tile()
                    .unwrap_or(self.colony.core_tile);
                self.cam.set_focus_dir(tile_normal(pad));
                self.cam.system_offset = Vec3::ZERO;
                self.cam.system_offset_target = Some(Vec3::ZERO);
                self.cam.dist = 78.0;
                self.cam.zoom_target = None;
                self.voyage_start_dist = 78.0;
                self.voyage = Some(render::voyage::VoyageState::new_in_galaxy(
                    self.colony.world.theme,
                    dest.theme,
                    dest.seed,
                    self.colony.planet_index + 1,
                    self.galaxy.planet_pos(current_idx, time),
                    self.galaxy.planet_pos(dest_idx, time),
                    dest.name,
                    Some(dest_idx),
                ));
                self.galaxy_mode = false;
                self.hud.victory_modal_open = false;
                self.hud.victory_modal_shown = true;
                self.hud.voyage_caption = self.voyage.as_ref().map(|v| v.caption());
            }
        }
        // HUD camera bookmarks share the keyboard save/recall implementation.
        if let Some(slot) = std::mem::take(&mut self.hud.bookmark_save_request) {
            self.handle_camera_bookmark(slot, true);
        }
        if let Some(slot) = std::mem::take(&mut self.hud.bookmark_recall_request) {
            self.handle_camera_bookmark(slot, false);
        }
        // HUD requests: Home glide / city jump.
        if std::mem::take(&mut self.hud.home_request) {
            self.cam.glide_to_dir(tile_normal(self.colony.core_tile));
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
        }
        // HUD "Recruit Bot" dock button -> unified action API.
        if let Some(kind) = std::mem::take(&mut self.hud.recruit_request) {
            let res = actions::apply_action(&mut self.colony, &GameAction::RecruitBot(kind));
            if res.executed {
                self.note_action(&res, "[Manual]");
            }
        }
        if std::mem::take(&mut self.hud.build_hover_drone_request) {
            match self.colony.build_hover_drone() {
                Ok(id) => {
                    self.audio.trigger(audio::Sfx::DropPodLand);
                    self.hud.active_toast = Some((
                        format!("Aether Hover Drone #{id} deployed!"),
                        4.5,
                    ));
                }
                Err(reason) => self.hud.build_reason = Some(reason),
            }
        }
        // M11 feed click: smoothly jump the camera to that action's tile.
        if let Some(tile) = std::mem::take(&mut self.hud.jump_request) {
            self.cam.glide_to_dir(tile_normal(tile));
            self.cam.zoom_preset(render::camera::PRESET_SURFACE);
            self.hud.follow_ai = false; // stop fighting the user
        }
        // Bottom-right globe minimap click/drag: smoothly rotate the globe
        // toward the clicked bot or map coordinate while keeping user zoom.
        if let Some(dir) = std::mem::take(&mut self.hud.minimap_dir_request) {
            self.cam.glide_to_dir(dir);
            self.hud.follow_ai = false;
        }
        // Sync multi-mode cutaway state and remesh tunnel chunks when needed.
        let cutaway_changed = self.colony.world.cutaway_mode != self.hud.cutaway_mode;
        if cutaway_changed
            || self.colony.world.tunnel_cutaway != self.hud.cutaway_mode.is_active()
        {
            if cutaway_changed {
                self.audio.trigger(audio::Sfx::CutawaySweep);
            }
            self.colony.world.cutaway_mode = self.hud.cutaway_mode;
            self.hud.tunnel_cutaway = self.hud.cutaway_mode.is_active();
            let prev = self.colony.world.tunnel_cutaway;
            self.colony.world.tunnel_cutaway = self.hud.tunnel_cutaway;
            if prev != self.colony.world.tunnel_cutaway {
                let tiles: Vec<TileCoord> = self.colony.tunnels.keys().copied().collect();
                for t in tiles {
                    self.colony.world.mark_dirty_with_neighbors(t);
                }
            }
        }
        // M24 [Follow Bot]: smoothly glide camera onto the followed bot.
        if let Some(bot_id) = self.hud.follow_bot_id {
            if let Some(bot) = self.colony.bots.iter().find(|b| b.id == bot_id) {
                self.cam.glide_to_dir(tile_normal(bot.tile));
                self.hud.follow_ai = false;
            } else {
                self.hud.follow_bot_id = None;
            }
        }
        // M11 [Follow AI]: glide onto the newest beacon while enabled.
        if self.hud.follow_ai
            && self.hud.play_mode != PlayMode::Manual
            && let Some(last) = self.beacons.last()
        {
            self.cam.glide_to_dir(tile_normal(last.tile));
        }
        // "New Seed": reseed the colony (wall-clock seed).
        if std::mem::take(&mut self.hud.new_planet) {
            let seed = random_seed();
            self.colony = Colony::new(seed);
            self.galaxy = render::galaxy::GalaxySystem::generate(
                seed,
                self.colony.world.theme,
                &self.colony.conquered_biomes,
            );
            self.galaxy_cam = render::galaxy::GalaxyCamera::default();
            self.galaxy_mode = false;
            self.hud = HudState::default();
            self.beacons.clear();
            self.rebuild_renderer();
            self.cam = OrbitCamera::default();
            self.prev_wood_chopped = 0;
            self.prev_mineral_mined = 0;
            self.prev_hammer_taps = 0;
            self.prev_energy_shares = 0;
            self.prev_buildings = 0;
            self.prev_tech = 0;
            self.prev_mastery = false;
            self.sync_discovery_audio_tracking();
            println!("[app] new planet seed {seed}");
        }
        // M22 "Biome" cycle: boot a fresh planet of the chosen class.
        if let Some(theme) = std::mem::take(&mut self.hud.new_themed_planet) {
            let seed = random_seed();
            self.colony = Colony::new_themed(seed, theme);
            self.galaxy = render::galaxy::GalaxySystem::generate(
                seed,
                self.colony.world.theme,
                &self.colony.conquered_biomes,
            );
            self.galaxy_cam = render::galaxy::GalaxyCamera::default();
            self.galaxy_mode = false;
            self.hud = HudState::default();
            self.beacons.clear();
            self.rebuild_renderer();
            self.cam = OrbitCamera::default();
            self.prev_wood_chopped = 0;
            self.prev_mineral_mined = 0;
            self.prev_hammer_taps = 0;
            self.prev_energy_shares = 0;
            self.prev_buildings = 0;
            self.prev_tech = 0;
            self.prev_mastery = false;
            self.sync_discovery_audio_tracking();
            println!("[app] new {} planet seed {seed}", theme.name());
        }
        // ---- M19 Pass B: god-game + save/load requests (consume + clear) ----
        if let Some(opt_tile) = std::mem::take(&mut self.hud.rally_request) {
            let cleared = opt_tile.is_none();
            let beacon_tile =
                opt_tile.unwrap_or(self.colony.rally_tile.unwrap_or(self.colony.core_tile));
            self.colony.set_rally(opt_tile);
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: if cleared {
                        "Rally Banner cleared".to_string()
                    } else {
                        let t = beacon_tile;
                        format!("Rally Banner placed at {} ({},{})", t.face.name(), t.u, t.v)
                    },
                    tile: Some(beacon_tile),
                    feed: Some(FeedKind::Road),
                },
                "[Manual]",
            );
        }
        if let Some(bot_id) = std::mem::take(&mut self.hud.clone_bot_request) {
            match self.colony.clone_bot(bot_id) {
                Ok(new_id) => {
                    self.audio.trigger(audio::Sfx::GeneSplice); // chime
                    let tile = self
                        .colony
                        .bots
                        .iter()
                        .find(|b| b.id == new_id)
                        .map(|b| b.tile)
                        .unwrap_or(self.colony.core_tile);
                    let gen_n = self
                        .colony
                        .bots
                        .iter()
                        .find(|b| b.id == new_id)
                        .map(|b| b.generation)
                        .unwrap_or(0);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!(
                                "Cloned bot #{bot_id} -> #{new_id} (Gen {gen_n}) for 6 Planks"
                            ),
                            tile: Some(tile),
                            feed: Some(FeedKind::Bot),
                        },
                        "[Manual]",
                    );
                }
                Err(reason) => {
                    // Brief build-reason readout in the dock (no crash).
                    self.hud.build_reason = Some(reason);
                }
            }
        }
        if let Some(pool_index) = std::mem::take(&mut self.hud.revive_champion_request) {
            match self.colony.revive_champion(pool_index) {
                Ok(id) => {
                    self.audio.trigger(audio::Sfx::GeneSplice);
                    self.hud.selected_bot = Some(id);
                    self.hud.active_toast =
                        Some((format!("CHAMPION CLONE #{id} REVIVED"), 4.0));
                    let tile = self
                        .colony
                        .bots
                        .iter()
                        .find(|bot| bot.id == id)
                        .map(|bot| bot.tile)
                        .unwrap_or(self.colony.core_tile);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("Revived champion clone #{id}"),
                            tile: Some(tile),
                            feed: Some(FeedKind::Bot),
                        },
                        "[CLONE]",
                    );
                }
                Err(msg) => self.hud.build_reason = Some(msg),
            }
        }
        // M21 Pass B: manual starship stage build (Manual AND Optimal).
        if std::mem::take(&mut self.hud.build_rocket_stage_request) {
            let res = actions::apply_action(&mut self.colony, &GameAction::BuildRocketStage);
            if res.executed {
                self.audio.trigger(audio::Sfx::TechUnlock); // success chime
                self.note_action(&res, "[Manual]");
            } else {
                self.hud.build_reason = Some(res.label);
            }
        }
        // M21: clicking [LAUNCH STARSHIP!] zooms out to Galaxy View so the
        // player can click which target planet the rocket should fly to.
        if std::mem::take(&mut self.hud.launch_request) {
            if !self.galaxy_mode {
                self.hud.victory_modal_open = false;
                self.hud.victory_modal_shown = true;
                self.toggle_galaxy_mode();
            } else if let Some(idx) = self.galaxy_cam.selected_planet
                && idx != self.galaxy.current_planet_idx()
                && !self.galaxy.planets[idx].colonized
            {
                self.hud.colonize_galaxy_planet_request = Some(idx);
            }
        }
        // M21 Pass B: DEPLOY the champion crew to a brand-new planet!
        if std::mem::take(&mut self.hud.deploy_new_planet_request) {
            if self.colony.can_launch_starship()
                && !self.colony.starship_launched
                && self.colony.launch_starship().is_ok()
            {
                self.cam.add_shake(1.1);
                self.audio.trigger(audio::Sfx::RocketLaunch);
            }
            let pad = self
                .colony
                .launchpad_tile()
                .unwrap_or(self.colony.core_tile);
            self.cam.set_focus_dir(tile_normal(pad));
            self.cam.system_offset = Vec3::ZERO;
            self.cam.system_offset_target = Some(Vec3::ZERO);
            self.cam.dist = 78.0;
            self.cam.zoom_target = None;
            let seed = random_seed();
            // M22: destination biome (chosen in the victory modal, or
            // Auto = deterministic fresh biome from the seed).
            let target_theme = self
                .hud
                .next_planet_theme
                .unwrap_or_else(|| PlanetTheme::next_for_seed(seed, self.colony.world.theme));
            let from_theme = self.colony.world.theme;
            let next_idx = self.colony.planet_index + 1;
            self.voyage_start_dist = 78.0;
            let time = render::scene_time(&self.colony);
            let current_idx = self.galaxy.current_planet_idx();
            let dest = self
                .galaxy
                .planets
                .iter()
                .enumerate()
                .find(|(_, planet)| !planet.colonized && planet.theme == target_theme)
                .or_else(|| {
                    self.galaxy
                        .planets
                        .iter()
                        .enumerate()
                        .find(|(_, planet)| !planet.colonized)
                })
                .map(|(idx, planet)| (idx, planet.clone()));
            let voyage = if let Some((dest_idx, dest)) = dest {
                render::voyage::VoyageState::new_in_galaxy(
                    from_theme,
                    dest.theme,
                    dest.seed,
                    next_idx,
                    self.galaxy.planet_pos(current_idx, time),
                    self.galaxy.planet_pos(dest_idx, time),
                    dest.name,
                    Some(dest_idx),
                )
            } else {
                render::voyage::VoyageState::new(from_theme, target_theme, seed, next_idx)
            };
            self.hud.victory_modal_open = false;
            self.hud.victory_modal_shown = true;
            self.hud.voyage_caption = Some(voyage.caption());
            self.voyage = Some(voyage);
        }
        self.update_voyage(dt);
        self.galaxy_mode =
            self.voyage.is_none() && self.cam.dist >= render::camera::GALAXY_ALTITUDE;
        if self.voyage.is_none()
            && let Some(idx) = self.galaxy_cam.selected_planet
            && idx < self.galaxy.planets.len()
        {
            if idx == self.galaxy.viewed_planet_idx {
                self.cam.system_offset_target = Some(Vec3::ZERO);
            } else if self.galaxy_mode || !self.galaxy.planets[idx].surveyed {
                self.cam.system_offset_target = Some(
                    self.galaxy
                        .unified_planet_pos(idx, render::scene_time(&self.colony)),
                );
            } else {
                self.galaxy_cam.selected_planet = Some(self.galaxy.viewed_planet_idx);
                self.cam.system_offset_target = Some(Vec3::ZERO);
            }
        }
        if self.stashed_home_colony.is_none() {
            if !self.galaxy_mode
                && let Some(idx) = self.galaxy_cam.selected_planet
                && idx != self.galaxy.viewed_planet_idx
                && let Some(p) = self.galaxy.planets.get(idx)
            {
                self.hud.inspecting_planet =
                    Some((p.name.clone(), p.theme, p.owner, p.surveyed));
            } else {
                self.hud.inspecting_planet = None;
            }
        }
        if let Some((hub, name)) = self.hud.city_rename_request.take() {
            match self.colony.rename_city(hub, &name) {
                Ok(clean) => {
                    self.hud.active_toast = Some((format!("CITY RENAMED: {clean}"), 4.5));
                    self.audio.trigger(audio::Sfx::DiscoveryChime);
                }
                Err(msg) => self.hud.build_reason = Some(msg),
            }
        }
        if let Some((raw, alias)) = self.hud.rename_strain_request.take() {
            self.colony.rename_strain(&raw, &alias);
            self.hud.rename_strain_target = None;
            self.hud.rename_strain_buf.clear();
            self.hud.active_toast = Some(("Strain renamed!".to_string(), 2.0));
        }
        if let Some(sp) = std::mem::take(&mut self.hud.favor_species_request) {
            self.colony.toggle_favor_species(&sp);
            let favored = self.colony.favored_species.as_deref() == Some(sp.as_str());
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: if favored {
                        format!("Favored strain: {sp} (triple breed weight)")
                    } else {
                        "Cleared favored strain".to_string()
                    },
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Bot),
                },
                "[Manual]",
            );
        }
        if let Some(pressure) = std::mem::take(&mut self.hud.selection_pressure_request) {
            self.colony.selection_pressure = pressure;
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: format!("Selection pressure: {}", pressure.name()),
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Bot),
                },
                "[Manual]",
            );
        }
        if let Some((parent_a, parent_b)) = std::mem::take(&mut self.hud.splice_request) {
            match self.colony.splice_bots(parent_a, parent_b) {
                Ok(new_id) => {
                    self.audio.trigger(audio::Sfx::GeneSplice);
                    let hybrid = self
                        .colony
                        .bots
                        .iter()
                        .find(|bot| bot.id == new_id)
                        .expect("spliced hybrid exists");
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!(
                                "Spliced #{parent_a} + #{parent_b} -> #{new_id} (Gen {})",
                                hybrid.generation
                            ),
                            tile: Some(hybrid.tile),
                            feed: Some(FeedKind::Bot),
                        },
                        "[Manual]",
                    );
                    self.hud.splice_parent_a = None;
                    self.hud.splice_parent_b = None;
                }
                Err(reason) => self.hud.build_reason = Some(reason),
            }
        }
        for pin in [&mut self.hud.splice_parent_a, &mut self.hud.splice_parent_b] {
            if pin.is_some_and(|id| !self.colony.bots.iter().any(|bot| bot.id == id)) {
                *pin = None;
            }
        }
        if std::mem::take(&mut self.hud.save_request) {
            let path = sim::save::default_save_path();
            match sim::save::save_colony(&self.colony, &path) {
                Ok(()) => {
                    let _ = sim::save::save_galaxy_system(&self.galaxy, &path);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: "Saved world & star system to saves/colony_save.json"
                                .to_string(),
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
                Err(e) => self.hud.build_reason = Some(format!("Save failed: {e}")),
            }
        }
        if std::mem::take(&mut self.hud.load_request) {
            let path = sim::save::default_save_path();
            match sim::save::load_colony(&path) {
                Ok(loaded) => {
                    self.adopt_colony(loaded, "Loaded saved colony!".to_string());
                    if let Ok(sys) = sim::save::load_galaxy_system(&path) {
                        self.galaxy_cam.selected_planet = Some(sys.viewed_planet_idx);
                        self.galaxy = sys;
                    }
                }
                Err(e) => {
                    self.hud.build_reason = Some(format!("Load failed: {e}"));
                    println!("[app] load failed: {e}");
                }
            }
        }
        if let Some(slot) = std::mem::take(&mut self.hud.save_slot_request) {
            let path = sim::save::slot_save_path(slot);
            match sim::save::save_colony(&self.colony, &path) {
                Ok(()) => {
                    let _ = sim::save::save_galaxy_system(&self.galaxy, &path);
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: format!("Saved dynasty slot {slot} (with star system)"),
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Build),
                        },
                        "[Manual]",
                    );
                }
                Err(e) => self.hud.build_reason = Some(format!("Save failed: {e}")),
            }
        }
        if let Some(slot) = std::mem::take(&mut self.hud.load_slot_request) {
            let path = sim::save::slot_save_path(slot);
            match sim::save::load_colony(&path) {
                Ok(loaded) => {
                    self.adopt_colony(loaded, format!("Loaded dynasty slot {slot}!"));
                    if let Ok(sys) = sim::save::load_galaxy_system(&path) {
                        self.galaxy_cam.selected_planet = Some(sys.viewed_planet_idx);
                        self.galaxy = sys;
                    }
                }
                Err(e) => {
                    self.hud.build_reason = Some(format!("Load failed: {e}"));
                    println!("[app] slot load failed: {e}");
                }
            }
        }
        if let Some(seed) = std::mem::take(&mut self.hud.load_seed_request) {
            self.adopt_colony(sim::Colony::new(seed), format!("Launched seed {seed}"));
            self.hud.save_slots_open = false;
        }
        if std::mem::take(&mut self.hud.cycle_era_request) {
            self.colony.era = self.colony.era.next();
            self.colony.era_ticks = 0;
            self.note_action(
                &ActionResult {
                    executed: true,
                    label: format!(
                        "Era rotated: {} ({})",
                        self.colony.era.name(),
                        self.colony.era.effect_summary()
                    ),
                    tile: Some(self.colony.core_tile),
                    feed: Some(FeedKind::Tech),
                },
                "[Manual]",
            );
        }
        // ---- Audio: scene adaptation + event SFX + HUD sync ----
        let space = render::camera::space_alpha(self.cam.dist);
        let in_galaxy_view = self.galaxy_mode
            || self
                .voyage
                .as_ref()
                .is_some_and(|v| v.act() == render::voyage::VoyageAct::Transit);
        let scene = if space > 0.5 || in_galaxy_view {
            audio::Scene::Space
        } else if self.colony.world.cutaway_mode.is_active() {
            audio::Scene::Underground
        } else {
            audio::Scene::SurfaceDay
        };
        self.audio.set_scene(scene);
        self.audio.set_muted(self.hud.muted);
        self.audio.set_volume(self.hud.volume);
        let work_prox = ((115.0 - self.cam.dist) / (115.0 - 48.0)).clamp(0.0, 1.0);
        self.audio.set_work_proximity(work_prox);
        let charger_count = self
            .colony
            .buildings
            .iter()
            .filter(|b| b.kind == Building::ChargingStation)
            .count();
        let core_near = self
            .colony
            .bots
            .iter()
            .any(|bot| sim::pathfinding::heuristic(bot.tile, self.colony.core_tile) <= 4);
        let charger_level =
            (charger_count as f32 * 0.25 + if core_near { 0.15 } else { 0.0 }).min(1.0);
        let charger_hum = if self.hud.speed <= 0.0 {
            0.0
        } else {
            charger_level * work_prox
        };
        self.audio.set_charger_hum(charger_hum);
        self.audio.set_space_mode(in_galaxy_view);
        let biome_id = PlanetTheme::ALL
            .iter()
            .position(|&t| t == self.colony.world.theme)
            .unwrap_or(0) as u32;
        self.audio.set_biome(biome_id);

        let new_wood = self
            .colony
            .wood_chopped_total
            .saturating_sub(self.prev_wood_chopped);
        let new_minerals = self
            .colony
            .mineral_mined_total
            .saturating_sub(self.prev_mineral_mined);
        let new_hammers = self
            .colony
            .hammer_taps_total
            .saturating_sub(self.prev_hammer_taps);
        let new_shares = self
            .colony
            .energy_shares_total
            .saturating_sub(self.prev_energy_shares);
        let underground_overrides = self.colony.world.underground.overrides.len();
        let new_underground = underground_overrides.saturating_sub(self.prev_underground_overrides);
        let work_cue = if new_underground > 0 {
            Some(audio::Sfx::DeepDrill)
        } else if new_wood > 0 {
            Some(audio::Sfx::WoodChop)
        } else if new_minerals > 0 {
            Some(audio::Sfx::PickClink)
        } else if new_hammers > 0 {
            Some(audio::Sfx::HammerTap)
        } else if new_shares > 0 {
            Some(audio::Sfx::EnergyShare)
        } else {
            None
        };
        if work_prox > 0.05
            && self.last_work_sfx.elapsed() >= Duration::from_millis(160)
            && let Some(cue) = work_cue
        {
            self.audio.trigger(cue);
            self.last_work_sfx = Instant::now();
        }
        self.prev_wood_chopped = self.colony.wood_chopped_total;
        self.prev_mineral_mined = self.colony.mineral_mined_total;
        self.prev_hammer_taps = self.colony.hammer_taps_total;
        self.prev_energy_shares = self.colony.energy_shares_total;
        self.prev_underground_overrides = underground_overrides;
        for msg in std::mem::take(&mut self.colony.discovery_toasts) {
            self.hud.active_toast = Some((msg, 4.5));
            self.audio.play_discovery_chime();
        }
        self.prev_explored_faces = self.colony.explored_faces_rewarded;
        self.prev_landmarks_mask = self.colony.discovered_landmarks_mask;
        if self.colony.meteor_impacts_total > self.prev_meteor_impacts {
            self.cam.add_shake(0.65);
            self.audio.trigger(audio::Sfx::DropPodLand);
        }
        if self.colony.dyson_nodes > self.prev_dyson_nodes {
            self.audio.trigger(audio::Sfx::DysonChime);
        }
        let dilemma_active = self.colony.active_dilemma.is_some();
        if dilemma_active && !self.prev_dilemma_active {
            self.audio.trigger(audio::Sfx::VaultAwaken);
        }
        self.prev_meteor_impacts = self.colony.meteor_impacts_total;
        self.prev_dyson_nodes = self.colony.dyson_nodes;
        self.prev_dilemma_active = dilemma_active;
        self.audio.set_altitude_frac(
            ((self.cam.dist - 24.0) / (260.0 - 24.0)).clamp(0.0, 1.0),
        );
        let mine_shafts = self
            .colony
            .buildings
            .iter()
            .filter(|b| b.kind == Building::MineShaft)
            .count();
        if mine_shafts > self.prev_mine_shafts {
            self.audio.trigger(audio::Sfx::ShaftLift);
        }
        self.prev_mine_shafts = mine_shafts;
        let completed_core_tunnels = self
            .colony
            .core_tunnels
            .iter()
            .filter(|tunnel| tunnel.complete)
            .count();
        if completed_core_tunnels > self.prev_completed_core_tunnels {
            self.audio.trigger(audio::Sfx::CoreBoreSurge);
        }
        self.prev_completed_core_tunnels = completed_core_tunnels;
        if self.colony.buildings.len() > self.prev_buildings {
            self.audio.trigger(audio::Sfx::BuildThud);
            self.prev_buildings = self.colony.buildings.len();
        }
        if self.colony.tech.researched.len() > self.prev_tech {
            self.audio.trigger(audio::Sfx::TechUnlock);
            self.prev_tech = self.colony.tech.researched.len();
        }
        // Planetary Unity mastery fanfare.
        let mastery = self
            .colony
            .tech
            .researched
            .contains(&sim::tech::Tech::PlanetaryUnity);
        if mastery && !self.prev_mastery {
            self.audio.trigger(audio::Sfx::MilestoneFanfare);
        }
        self.prev_mastery = mastery;

        // M22 Pass B: live highway hover preview — recompute ONLY when the
        // (start, goal, sculpt_epoch) key changes (zero per-frame Dijkstra).
        self.hovered_tile = if self.hud.tool == Tool::Highway {
            self.pick().map(|h| h.tile)
        } else {
            None
        };
        let preview_key = match (self.hud.highway_start, self.hovered_tile) {
            (Some(a), Some(b)) => Some((a, b, self.colony.sculpt_epoch)),
            _ => None,
        };
        if preview_key != self.highway_preview_key {
            self.highway_preview_key = preview_key;
            self.highway_preview = match preview_key {
                Some((a, b, _)) => sim::actions::preview_highway_between(&self.colony, a, b),
                None => Vec::new(),
            };
        }

        // M11 brush ghost + harvest debris burst (before the renderer borrow).
        let ghost = self.compute_ghost();
        let scene_t = render::scene_time(&self.colony);
        if let Some(tile) = self.pending_spark.take()
            && let Some(renderer) = self.renderer.as_mut()
        {
            renderer.spawn_sparks(tile, scene_t);
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let Some(gpu) = self.gpu.as_ref() else { return };
        if (new_minerals > 0 || new_wood > 0)
            && let Some(tile) = self.colony.last_harvest
        {
            renderer.spawn_sparks(tile, scene_t);
        }
        renderer.ghost = ghost;
        // M11 pulsing action beacons.
        renderer.beacons = self.beacons.clone();
        // M13/M14 golden pulsing selection ring: the selected building's
        // tile, or — when a bot is inspected — its LIVE tile so the ring
        // tracks the bot as it walks.
        renderer.selection = self.hud.selected_building.or_else(|| {
            self.hud
                .selected_bot
                .and_then(|id| self.colony.bots.iter().find(|b| b.id == id).map(|b| b.tile))
        });
        // M20: pulsing cyan-gold anchor ring on the pinned highway start.
        renderer.highway_anchor = self.hud.highway_start.or(self.hud.core_bore_start);
        // M22 Pass B: live highway hover preview instances (alongside the
        // pinned start anchor).
        renderer.highway_preview = self.highway_preview.clone();
        renderer.logistics_overlay = self.hud.logistics_overlay;
        renderer.pinned_strain = self.hud.pinned_strain.clone();
        // #1: mirror the highway hover preview into the HUD so it can show
        // the predicted ROAD-BURN reduction while the Highway tool is active.
        self.hud.highway_preview = self.highway_preview.clone();

        // ---- egui input ----
        let size_pts = [
            self.size[0] as f32 / ppp.max(1.0),
            self.size[1] as f32 / ppp.max(1.0),
        ];
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(size_pts[0], size_pts[1]),
            )),
            time: Some(now_secs()),
            max_texture_side: Some(renderer.max_texture_side as usize),
            events: std::mem::take(&mut self.egui_events),
            ..Default::default()
        };
        self.hud.galaxy_mode = self.galaxy_mode;
        let hud_start = Instant::now();
        renderer.egui_ctx.begin_pass(raw);
        render::hud::draw(
            &renderer.egui_ctx,
            &self.colony,
            &mut self.hud,
            self.cam.dist,
            self.cam.focus_dir,
            &self.cam,
            Some((&self.galaxy, &self.galaxy_cam)),
        );
        let out = renderer.egui_ctx.end_pass();
        if let Some(window) = self.window.as_ref() {
            let cursor = match out.platform_output.cursor_icon {
                egui::CursorIcon::ResizeHorizontal => winit::window::CursorIcon::EwResize,
                egui::CursorIcon::ResizeVertical => winit::window::CursorIcon::NsResize,
                egui::CursorIcon::ResizeNwSe => winit::window::CursorIcon::NwseResize,
                egui::CursorIcon::ResizeNeSw => winit::window::CursorIcon::NeswResize,
                egui::CursorIcon::PointingHand => winit::window::CursorIcon::Pointer,
                egui::CursorIcon::Text => winit::window::CursorIcon::Text,
                egui::CursorIcon::Grab => winit::window::CursorIcon::Grab,
                egui::CursorIcon::Grabbing => winit::window::CursorIcon::Grabbing,
                _ => winit::window::CursorIcon::Default,
            };
            window.set_cursor(cursor);
        }
        for (id, deltas) in &out.textures_delta.set {
            for d in deltas {
                renderer
                    .egui_renderer
                    .update_texture(&renderer.device, &renderer.queue, *id, d);
            }
        }
        let jobs = renderer.egui_ctx.tessellate(out.shapes, ppp);
        let hud_ms = hud_start.elapsed().as_secs_f32() * 1000.0;

        // ---- render + present ----
        let surface = gpu.surface.as_ref().expect("surface");
        let current = surface.get_current_texture();
        let st = match current {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => return,
        };
        let fb = [st.texture.width().max(1), st.texture.height().max(1)];
        let desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: fb,
            pixels_per_point: ppp,
        };
        let view = st
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let transit_cam = self
            .voyage
            .as_ref()
            .filter(|v| v.act() == render::voyage::VoyageAct::Transit)
            .map(|v| {
                let (ship_pos, _) = v.transit_pos(v.act_progress());
                let midpoint = (v.depart_pos + v.dest_pos) * 0.5;
                render::galaxy::GalaxyCamera {
                    focus: ship_pos.lerp(midpoint, 0.35),
                    yaw: 0.65 + v.elapsed * 0.08,
                    pitch: 0.42,
                    dist: 210.0,
                    ..Default::default()
                }
            });
        let galaxy_view = transit_cam
            .as_ref()
            .map(|cam| (&self.galaxy, cam));
        let unified_view = if galaxy_view.is_none() {
            Some(&self.galaxy)
        } else {
            None
        };
        renderer.galaxy_selected_planet = self.galaxy_cam.selected_planet;
        let render_start = Instant::now();
        renderer.render(
            &mut self.colony,
            &self.cam,
            if self.hud.night { 1.0 } else { 0.0 },
            self.hud.effective_sun_mode(),
            self.hud.fog_of_war,
            &view,
            fb,
            self.voyage.as_ref(),
            galaxy_view,
            unified_view,
            Some((jobs, desc)),
        );
        gpu.queue.present(st);
        let render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
        let ent_ms = renderer.last_entities_ms;
        let ent_cnt = renderer.last_entity_count;
        let mdl_cnt = renderer.last_model_count;
        let sim_ms = std::mem::take(&mut self.pending_sim_ms);
        let sim_ticks = std::mem::take(&mut self.pending_sim_ticks);
        self.hud.perf.record_frame(
            raw_frame_ms,
            sim_ms,
            hud_ms,
            ent_ms,
            render_ms,
            sim_ticks,
            ent_cnt,
            mdl_cnt,
        );
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("Aether Worlds")
            .with_inner_size(winit::dpi::LogicalSize::new(LOGICAL.0, LOGICAL.1));
        let window = event_loop.create_window(attrs).expect("window");
        let g = gpu::Gpu::windowed(event_loop, &window);
        let size = window.inner_size();
        self.size = [size.width.max(1), size.height.max(1)];
        let r = Renderer::new(&g, &mut self.colony.world, self.size);
        // Configure the surface once (Fifo present per golden rules).
        if let Some(surface) = &g.surface {
            surface.configure(
                &g.device,
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: r.surface_format,
                    width: self.size[0],
                    height: self.size[1],
                    present_mode: wgpu::PresentMode::Fifo,
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    color_space: wgpu::SurfaceColorSpace::Auto,
                    view_formats: vec![],
                    desired_maximum_frame_latency: 2,
                },
            );
        }
        println!("[boot] {} | seed {}", g.adapter_info.name, self.colony.seed);
        self.renderer = Some(r);
        self.gpu = Some(g);
        self.window = Some(window);
        self.sim_tick_acc = 0.0;
        // Camera anchored on the colony core (+Y pole = Colony Core).
        self.cam.set_focus_dir(tile_normal(self.colony.core_tile));
        self.cam.dist = render::camera::PRESET_SURFACE;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic: false,
                ..
            } => {
                let pressed = key.state == ElementState::Pressed;
                let voyage_skip_key = matches!(
                    key.physical_key,
                    PhysicalKey::Code(KeyCode::Space) | PhysicalKey::Code(KeyCode::Escape)
                );
                if self.voyage.is_some() && voyage_skip_key {
                    if pressed {
                        self.skip_voyage();
                    } else {
                        self.keys_held.remove(&key.physical_key);
                    }
                    return;
                }
                if key.physical_key == PhysicalKey::Code(KeyCode::Escape) && pressed {
                    // M16 P2 Esc chain: exit Galaxy Mode, close cinema/map/overlay dialogs first,
                    // then cancel a highway start, clear selection + reset the
                    // tool; quits only when fully idle.
                    if self.hud.active_stamp.is_some() {
                        self.hud.active_stamp = None;
                    } else if self.hud.active_god_power.is_some() {
                        self.hud.active_god_power = None;
                    } else if self.hud.save_slots_open {
                        self.hud.save_slots_open = false;
                    } else if self.galaxy_mode {
                        self.cam.zoom_preset(render::camera::PRESET_SURFACE);
                        self.cam.system_offset_target = Some(Vec3::ZERO);
                    } else if self.hud.cinema_mode {
                        self.hud.cinema_mode = false;
                    } else if self.hud.minimap_fullscreen {
                        self.hud.minimap_fullscreen = false;
                        self.hud.minimap_open = true;
                    } else if self.hud.overview_open
                        || self.hud.evo_graph_open
                        || self.hud.victory_modal_open
                    {
                        self.hud.overview_open = false;
                        self.hud.evo_graph_open = false;
                        self.hud.victory_modal_open = false;
                    } else if self.hud.highway_start.is_some()
                        || self.hud.core_bore_start.is_some()
                    {
                        self.hud.highway_start = None;
                        self.hud.core_bore_start = None;
                        self.hud.build_reason = None;
                    } else if self.hud.selected_building.is_some()
                        || self.hud.selected_tile.is_some()
                        || self.hud.selected_bot.is_some()
                        || self.hud.tool != Tool::Inspect
                    {
                        self.hud.selected_building = None;
                        self.hud.selected_tile = None;
                        self.hud.selected_bot = None;
                        self.hud.tool = Tool::Inspect;
                        self.hud.build_reason = None;
                    } else {
                        event_loop.exit();
                    }
                }
                if pressed {
                    self.keys_held.insert(key.physical_key);
                } else {
                    self.keys_held.remove(&key.physical_key);
                }
                // Hotkeys: 1-6 sculpt tools (Inspect/Cut/Fill/Tunnel/Demolish/
                // Highway), B brush cycle, Tab overview, H home, Numpad1/2/3/4
                // speed (1x/2x/4x/8x), N night, M mute.
                let typing_in_egui = self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| r.egui_ctx.egui_wants_keyboard_input());
                if pressed {
                    match key.physical_key {
                        PhysicalKey::Code(KeyCode::Digit1) => self.hud.tool = Tool::Inspect,
                        PhysicalKey::Code(KeyCode::Digit2) => self.hud.tool = Tool::Cut,
                        PhysicalKey::Code(KeyCode::Digit3) => self.hud.tool = Tool::Fill,
                        PhysicalKey::Code(KeyCode::Digit4) => self.hud.tool = Tool::Tunnel,
                        PhysicalKey::Code(KeyCode::Digit5) => self.hud.tool = Tool::Demolish,
                        PhysicalKey::Code(KeyCode::Digit6) => {
                            self.hud.tool = Tool::Highway;
                            self.hud.build_reason = None;
                        }
                        PhysicalKey::Code(KeyCode::Digit7) => {
                            self.hud.tool = Tool::DigDeep;
                            self.hud.highway_start = None;
                            self.hud.core_bore_start = None;
                        }
                        PhysicalKey::Code(KeyCode::Digit8) => {
                            self.hud.tool = Tool::CoreBore;
                            self.hud.highway_start = None;
                        }
                        PhysicalKey::Code(KeyCode::KeyB) => self.hud.brush = self.hud.brush.next(),
                        PhysicalKey::Code(KeyCode::Tab) => {
                            self.hud.overview_open = !self.hud.overview_open;
                        }
                        PhysicalKey::Code(KeyCode::KeyH) => {
                            if self.stashed_home_colony.is_some()
                                || self.hud.inspecting_planet.is_some()
                            {
                                self.hud.return_home_colony_request = true;
                            } else {
                                self.hud.home_request = true;
                            }
                        }
                        PhysicalKey::Code(KeyCode::Numpad1) => {
                            self.hud.speed = 1.0;
                            self.hud.last_speed = 1.0;
                        }
                        PhysicalKey::Code(KeyCode::Numpad2) => {
                            self.hud.speed = 2.0;
                            self.hud.last_speed = 2.0;
                        }
                        PhysicalKey::Code(KeyCode::Numpad3) => {
                            self.hud.speed = 4.0;
                            self.hud.last_speed = 4.0;
                        }
                        PhysicalKey::Code(KeyCode::Numpad4) => {
                            self.hud.speed = 10.0;
                            self.hud.last_speed = 10.0;
                        }
                        PhysicalKey::Code(KeyCode::NumpadSubtract) => {
                            let cur = if self.hud.speed <= 0.0 {
                                self.hud.last_speed
                            } else {
                                self.hud.speed
                            };
                            let next = render::hud::speed_step_down(cur);
                            self.hud.speed = next;
                            self.hud.last_speed = next;
                        }
                        PhysicalKey::Code(KeyCode::NumpadAdd) => {
                            let cur = if self.hud.speed <= 0.0 {
                                self.hud.last_speed
                            } else {
                                self.hud.speed
                            };
                            let next = render::hud::speed_step_up(cur);
                            self.hud.speed = next;
                            self.hud.last_speed = next;
                        }
                        PhysicalKey::Code(KeyCode::KeyN) => {
                            self.hud.set_sun_mode(self.hud.sun_mode.next());
                        }
                        PhysicalKey::Code(KeyCode::KeyU) => {
                            self.hud.cutaway_mode = self.hud.cutaway_mode.next();
                            self.hud.tunnel_cutaway = self.hud.cutaway_mode.is_active();
                        }
                        PhysicalKey::Code(KeyCode::KeyF) => {
                            if let Some(id) = self.hud.selected_bot {
                                self.hud.follow_bot_id = if self.hud.follow_bot_id == Some(id) {
                                    None
                                } else {
                                    Some(id)
                                };
                            } else {
                                self.hud.follow_bot_id = None;
                            }
                        }
                        PhysicalKey::Code(KeyCode::KeyM) => self.hud.muted = !self.hud.muted,
                        PhysicalKey::Code(KeyCode::KeyL) => {
                            self.hud.logistics_overlay = !self.hud.logistics_overlay;
                        }
                        PhysicalKey::Code(KeyCode::KeyG) if self.voyage.is_none() => {
                            self.toggle_galaxy_mode();
                        }
                        PhysicalKey::Code(KeyCode::BracketRight)
                            if self.galaxy_mode
                                && self.voyage.is_none()
                                && !typing_in_egui =>
                        {
                            let n = self.galaxy.planets.len();
                            if n > 0 {
                                let next = self
                                    .galaxy_cam
                                    .selected_planet
                                    .map_or(0, |cur| (cur + 1) % n);
                                self.galaxy_cam.selected_planet = Some(next);
                                let time = render::scene_time(&self.colony);
                                self.cam.system_offset_target =
                                    Some(self.galaxy.unified_planet_pos(next, time));
                                self.galaxy_cam.focus = self.galaxy.planet_pos(next, time);
                            }
                        }
                        PhysicalKey::Code(KeyCode::BracketLeft)
                            if self.galaxy_mode
                                && self.voyage.is_none()
                                && !typing_in_egui =>
                        {
                            let n = self.galaxy.planets.len();
                            if n > 0 {
                                let next = self
                                    .galaxy_cam
                                    .selected_planet
                                    .map_or(n - 1, |cur| (cur + n - 1) % n);
                                self.galaxy_cam.selected_planet = Some(next);
                                let time = render::scene_time(&self.colony);
                                self.cam.system_offset_target =
                                    Some(self.galaxy.unified_planet_pos(next, time));
                                self.galaxy_cam.focus = self.galaxy.planet_pos(next, time);
                            }
                        }
                        // M22 Pass B: F1 cinema / photo mode (hide ALL HUD).
                        PhysicalKey::Code(KeyCode::F1) => {
                            self.hud.cinema_mode = !self.hud.cinema_mode;
                            if self.hud.cinema_mode {
                                self.hud.minimap_fullscreen = false;
                            }
                        }
                        // F2 full-screen globe map; Esc or the [-] button returns.
                        PhysicalKey::Code(KeyCode::F2) => {
                            self.hud.minimap_fullscreen = !self.hud.minimap_fullscreen;
                            self.hud.minimap_open = true;
                            self.hud.cinema_mode = false;
                        }
                        PhysicalKey::Code(KeyCode::F5) => {
                            self.handle_camera_bookmark(0, self.modifiers.shift_key())
                        }
                        PhysicalKey::Code(KeyCode::F6) => {
                            self.handle_camera_bookmark(1, self.modifiers.shift_key())
                        }
                        PhysicalKey::Code(KeyCode::F7) => {
                            self.handle_camera_bookmark(2, self.modifiers.shift_key())
                        }
                        PhysicalKey::Code(KeyCode::F8) => {
                            self.handle_camera_bookmark(3, self.modifiers.shift_key())
                        }
                        PhysicalKey::Code(KeyCode::F9) => {
                            self.hud.reset_window_layout();
                            self.hud.active_toast =
                                Some(("HUD LAYOUT RESET".to_string(), 3.0));
                            self.audio.play_discovery_chime();
                        }
                        PhysicalKey::Code(KeyCode::F12) => {
                            let path = format!(
                                "screenshots/photo_{}.png",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs()
                            );
                            let transit_cam = self
                                .voyage
                                .as_ref()
                                .filter(|v| {
                                    v.act() == render::voyage::VoyageAct::Transit
                                })
                                .map(|v| {
                                    let (ship_pos, _) = v.transit_pos(v.act_progress());
                                    let midpoint =
                                        (v.depart_pos + v.dest_pos) * 0.5;
                                    render::galaxy::GalaxyCamera {
                                        focus: ship_pos.lerp(midpoint, 0.35),
                                        yaw: 0.65 + v.elapsed * 0.08,
                                        pitch: 0.42,
                                        dist: 210.0,
                                        ..Default::default()
                                    }
                                });
                            let galaxy_view = transit_cam
                                .as_ref()
                                .map(|cam| (&self.galaxy, cam));
                            let unified_view = if galaxy_view.is_none() {
                                Some(&self.galaxy)
                            } else {
                                None
                            };
                            let result = if let Some(renderer) = self.renderer.as_mut() {
                                std::fs::create_dir_all("screenshots")
                                    .map_err(|e| e.to_string())
                                    .and_then(|_| {
                                        renderer.capture_clean_png(
                                            &mut self.colony,
                                            &self.cam,
                                            self.hud.effective_sun_mode(),
                                            self.hud.fog_of_war,
                                            self.size,
                                            self.voyage.as_ref(),
                                            galaxy_view,
                                            unified_view,
                                            &path,
                                        )
                                    })
                            } else {
                                Err("Renderer unavailable".to_string())
                            };
                            match result {
                                Ok(()) => {
                                    self.hud.active_toast =
                                        Some((format!("PHOTO SAVED: {path}"), 4.0));
                                    self.audio.play_discovery_chime();
                                }
                                Err(e) => {
                                    self.hud.active_toast =
                                        Some((format!("PHOTO FAILED: {e}"), 4.0));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::CursorMoved {
                position: PhysicalPosition { x, y },
                ..
            } => {
                let dx = x - self.mouse_pos.x;
                let dy = y - self.mouse_pos.y;
                self.mouse_pos = LogicalPosition::new(x, y);
                let over_hud = self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| r.egui_ctx.egui_wants_pointer_input());
                if self.galaxy_mode && self.voyage.is_none() {
                    if !over_hud && self.right_down {
                        self.cam.orbit(dx as f32, dy as f32);
                    }
                    if self.left_down && !self.left_started_over_hud && !over_hud {
                        let dpx = x - self.left_press_pos.x;
                        let dpy = y - self.left_press_pos.y;
                        if !self.left_dragged && (dpx * dpx + dpy * dpy) >= 25.0 {
                            self.left_dragged = true;
                        }
                        if self.left_dragged {
                            self.cam.orbit(dx as f32, dy as f32);
                        }
                    }
                } else {
                    if self.right_down {
                        self.cam.orbit(dx as f32, dy as f32);
                    }
                    // Primary mouse drag: in Inspect mode (or zoomed out to the
                    // orbit view), drag turns the 360° globe smoothly under the cursor;
                    // in sculpt modes, drag continues flatten/add painting.
                    if self.left_down && !self.left_started_over_hud {
                        let zoom_out = render::camera::focus_blend(self.cam.dist) >= 0.5;
                        if zoom_out || self.hud.tool == Tool::Inspect {
                            let dpx = x - self.left_press_pos.x;
                            let dpy = y - self.left_press_pos.y;
                            if !self.left_dragged && (dpx * dpx + dpy * dpy) >= 25.0 {
                                self.left_dragged = true;
                            }
                            if self.left_dragged {
                                self.hud.follow_ai = false;
                                self.cam.drag_globe(dx as f32, dy as f32);
                            }
                        } else {
                            self.sculpt_drag();
                        }
                    }
                }
                // egui works in LOGICAL points — divide the physical cursor
                // position by the scale factor on HiDPI/Wayland.
                let ppp = self
                    .window
                    .as_ref()
                    .map(|w| w.scale_factor() as f32)
                    .unwrap_or(1.0)
                    .max(1.0);
                self.egui_events.push(egui::Event::PointerMoved(egui::pos2(
                    x as f32 / ppp,
                    y as f32 / ppp,
                )));
            }
            WindowEvent::MouseInput { button, state, .. } => {
                let pressed = state == ElementState::Pressed;
                if button == winit::event::MouseButton::Right {
                    self.right_down = pressed;
                    // M20: RMB cancels a pinned highway or core bore start.
                    if pressed
                        && (self.hud.highway_start.is_some() || self.hud.core_bore_start.is_some())
                    {
                        self.hud.highway_start = None;
                        self.hud.core_bore_start = None;
                        self.hud.build_reason = None;
                    }
                }
                // HUD panels swallow world clicks via egui_wants_pointer_input.
                let over_hud = self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| r.egui_ctx.egui_wants_pointer_input());
                if button == winit::event::MouseButton::Left {
                    let zoom_out = render::camera::focus_blend(self.cam.dist) >= 0.5;
                    if pressed {
                        self.left_down = true;
                        self.left_press_pos = self.mouse_pos;
                        self.left_dragged = false;
                        self.left_started_over_hud = over_hud;
                        // Immediate sculpt/build press when a non-Inspect tool is active on surface.
                        if !over_hud
                            && !self.galaxy_mode
                            && !zoom_out
                            && self.hud.active_god_power.is_none()
                            && self.hud.active_stamp.is_none()
                            && self.hud.tool != Tool::Inspect
                        {
                            self.sculpt_press();
                        }
                    } else {
                        // In Inspect mode or orbit view, short LMB click selects;
                        // drag turned the globe instead.
                        if self.left_down
                            && !self.left_started_over_hud
                            && !self.left_dragged
                            && !over_hud
                        {
                            if self.galaxy_mode {
                                self.pick_galaxy_planet();
                            } else if self.stashed_home_colony.is_some()
                                || self.hud.inspecting_planet.is_some()
                            {
                                // Inspection worlds are read-only.
                            } else if let Some(power) = self.hud.active_god_power {
                                if let Some(hit) = self.pick() {
                                    match self.colony.cast_god_power(power, hit.tile) {
                                        Ok(summary) => {
                                            self.cam.add_shake(0.35);
                                            self.audio.trigger(audio::Sfx::GodPowerCast);
                                            self.hud.active_god_power = None;
                                            self.note_action(
                                                &ActionResult {
                                                    executed: true,
                                                    label: format!("[GOD] {summary}"),
                                                    tile: Some(hit.tile),
                                                    feed: Some(FeedKind::Build),
                                                },
                                                "[GOD]",
                                            );
                                        }
                                        Err(reason) => self.hud.build_reason = Some(reason),
                                    }
                                }
                            } else if let Some(stamp) = self.hud.active_stamp {
                                if let Some(hit) = self.pick() {
                                    let res = sim::actions::place_district_stamp(
                                        &mut self.colony,
                                        stamp,
                                        hit.tile,
                                    );
                                    if res.executed {
                                        self.audio.trigger(audio::Sfx::BuildThud);
                                        self.hud.active_stamp = None;
                                        self.note_action(&res, "[Stamp]");
                                    } else {
                                        self.hud.build_reason = Some(res.label);
                                    }
                                }
                            } else if zoom_out || self.hud.tool == Tool::Inspect {
                                self.sculpt_press();
                            }
                        }
                        self.left_down = false;
                        self.left_dragged = false;
                        self.left_started_over_hud = false;
                    }
                }
                let pb = match button {
                    winit::event::MouseButton::Left => egui::PointerButton::Primary,
                    winit::event::MouseButton::Right => egui::PointerButton::Secondary,
                    winit::event::MouseButton::Middle => egui::PointerButton::Middle,
                    _ => egui::PointerButton::Extra1,
                };
                let ppp = self
                    .window
                    .as_ref()
                    .map(|w| w.scale_factor() as f32)
                    .unwrap_or(1.0)
                    .max(1.0);
                self.egui_events.push(egui::Event::PointerButton {
                    pos: egui::pos2(self.mouse_pos.x as f32 / ppp, self.mouse_pos.y as f32 / ppp),
                    button: pb,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32),
                    MouseScrollDelta::LineDelta(x, y) => (x * 40.0, y * 40.0),
                };
                let over_hud = self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| r.egui_ctx.egui_wants_pointer_input());
                if over_hud {
                    let (unit, vec) = match delta {
                        MouseScrollDelta::PixelDelta(p) => {
                            let ppp = self
                                .window
                                .as_ref()
                                .map(|w| w.scale_factor() as f32)
                                .unwrap_or(1.0)
                                .max(1.0);
                            (
                                egui::MouseWheelUnit::Point,
                                egui::vec2(p.x as f32 / ppp, p.y as f32 / ppp),
                            )
                        }
                        MouseScrollDelta::LineDelta(x, y) => {
                            (egui::MouseWheelUnit::Line, egui::vec2(x, y))
                        }
                    };
                    self.egui_events.push(egui::Event::MouseWheel {
                        unit,
                        delta: vec,
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::default(),
                        source: egui::MouseWheelSource::Wheel,
                    });
                    let _ = dx;
                } else if self.voyage.is_none() {
                    self.cam.zoom_impulse(-dy);
                    let zooming_in = dy < 0.0;
                    if zooming_in
                        && self.cam.dist >= 260.0
                        && self.galaxy_cam.selected_planet.is_none()
                    {
                        let aspect = self.size[0] as f32 / self.size[1].max(1) as f32;
                        let ndc = [
                            2.0 * self.mouse_pos.x as f32 / self.size[0] as f32 - 1.0,
                            1.0 - 2.0 * self.mouse_pos.y as f32 / self.size[1] as f32,
                        ];
                        let (ro, rd) = self.cam.ray(ndc, aspect);
                        if let Some(picked) = self
                            .galaxy
                            .unified_ray_pick(ro, rd, render::scene_time(&self.colony))
                        {
                            self.galaxy_cam.selected_planet = Some(picked);
                            self.cam.system_offset_target = Some(
                                self.galaxy
                                    .unified_planet_pos(picked, render::scene_time(&self.colony)),
                            );
                        }
                    }
                    if zooming_in
                        && self.cam.dist < 420.0
                        && let Some(idx) = self.galaxy_cam.selected_planet
                        && idx != self.galaxy.viewed_planet_idx
                        && self.galaxy.planets[idx].surveyed
                    {
                        self.switch_viewed_planet(idx);
                    }
                }
            }
            WindowEvent::Resized(sz) => {
                self.size = [sz.width.max(1), sz.height.max(1)];
                if let (Some(gpu), Some(renderer)) = (self.gpu.as_ref(), self.renderer.as_ref())
                    && let Some(surface) = &gpu.surface
                {
                    surface.configure(
                        &gpu.device,
                        &wgpu::SurfaceConfiguration {
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                            format: renderer.surface_format,
                            width: self.size[0],
                            height: self.size[1],
                            present_mode: wgpu::PresentMode::Fifo,
                            alpha_mode: wgpu::CompositeAlphaMode::Auto,
                            view_formats: vec![],
                            desired_maximum_frame_latency: 2,
                            color_space: Default::default(),
                        },
                    );
                }
            }
            WindowEvent::RedrawRequested => self.frame(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        let dt = 1.0 / 60.0;
        // Butter-smooth surface glide (WASD / arrows) + orbit (Q / E).
        let mut fwd = 0.0;
        let mut rgt = 0.0;
        let mut rot = 0.0;
        for k in &self.keys_held {
            match k {
                PhysicalKey::Code(KeyCode::KeyW | KeyCode::ArrowUp) => fwd += 1.0,
                PhysicalKey::Code(KeyCode::KeyS | KeyCode::ArrowDown) => fwd -= 1.0,
                PhysicalKey::Code(KeyCode::KeyA | KeyCode::ArrowLeft) => rgt -= 1.0,
                PhysicalKey::Code(KeyCode::KeyD | KeyCode::ArrowRight) => rgt += 1.0,
                PhysicalKey::Code(KeyCode::KeyQ) => rot -= 1.0,
                PhysicalKey::Code(KeyCode::KeyE) => rot += 1.0,
                _ => {}
            }
        }
        if fwd != 0.0 || rgt != 0.0 {
            if self.hud.follow_ai {
                self.hud.follow_ai = false;
            }
            if self.galaxy_mode {
                // Galaxy-mode WASD orbits the upright star system -- A/D yaw
                // HORIZONTALLY, W/S tilts pitch.
                self.cam.rotate(-rgt * 1.6 * dt, fwd * 1.2 * dt);
            } else {
                self.cam.pan(fwd, rgt, dt);
            }
        }
        if rot != 0.0 {
            self.cam.rotate(rot * 1.8 * dt, 0.0);
        }
        // Smooth per-frame sim accumulator: 4 ticks/sec at 1x (= 12 game-min/s,
        // so 1 full 24:00 day = 2 real minutes) scaling smoothly up to 1000x
        // with a 16ms frame budget so UI stays responsive at smooth FPS!
        let sim_start = Instant::now();
        if self.hud.speed > 0.0 && self.stashed_home_colony.is_none() {
            self.sim_tick_acc =
                (self.sim_tick_acc + dt as f64 * 4.0 * self.hud.speed as f64).min(200.0);
            let budget = Instant::now();
            let mut ran = 0u32;
            while self.sim_tick_acc >= 1.0 && budget.elapsed() < Duration::from_millis(16) {
                self.sim_tick_acc -= 1.0;
                self.colony.tick();
                if let Some(msg) = self.galaxy.rival_tick(self.colony.tick_count) {
                    self.note_action(
                        &ActionResult {
                            executed: true,
                            label: msg,
                            tile: Some(self.colony.core_tile),
                            feed: Some(FeedKind::Tech),
                        },
                        "[GALAXY]",
                    );
                }
                if self.colony.tick_count > 0
                    && self
                        .colony
                        .tick_count
                        .is_multiple_of(Colony::FREIGHTER_DELIVERY_TICKS)
                {
                    let rival_pacts = u32::from(self.galaxy.solaris_pact)
                        + u32::from(self.galaxy.vesper_pact);
                    self.colony.tech.add_science(6 * rival_pacts);
                }
                ran += 1;
                // Spectator modes: check EVERY tick inside the loop so 4x..100x
                // speeds NEVER skip past multiples of 8!
                if self.hud.play_mode != PlayMode::Manual
                    && self.colony.tick_count.is_multiple_of(8)
                {
                    let decision = match self.hud.play_mode {
                        PlayMode::SimOptimal => {
                            ai::strategy::OptimalAgent::decide_filtered_with_reason(
                                &self.colony,
                                self.hud.auto_build,
                                self.hud.auto_roads,
                                self.hud.auto_recruit,
                            )
                        }
                        PlayMode::Manual => ai::strategy::OptimalDecision {
                            action: GameAction::Wait,
                            reason: String::new(),
                        },
                    };
                    self.hud.optimal_thought = decision.reason.clone();
                    let prefix = if self.hud.play_mode == PlayMode::SimOptimal {
                        "[Optimal]"
                    } else {
                        "[AI]"
                    };
                    let res = actions::apply_action(&mut self.colony, &decision.action);
                    // Never log Wait: only meaningful actions reach the feed.
                    if res.executed && !matches!(decision.action, GameAction::Wait) {
                        if self.hud.play_mode == PlayMode::SimOptimal {
                            self.note_optimal_action(&res, prefix, &decision.reason);
                        } else {
                            self.note_action(&res, prefix);
                        }
                    }
                }
            }
            self.pending_sim_ms += sim_start.elapsed().as_secs_f32() * 1000.0;
            self.pending_sim_ticks = self.pending_sim_ticks.saturating_add(ran);
            if ran > 0 {
                self.hud.tick_rate = 4.0 * self.hud.speed;
                // Rolling civ-score history for the HUD sparkline.
                score::score_and_sample(&mut self.hud.score_hist, &self.colony);
            }
        }
        // ~60 FPS redraw.
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

// ------------------------------------------------------------------ playtest

/// Place a building on the first free dry-land tile spiralling out from the
/// colony core across the 360° surface (crosses cube-face seams).
fn pt_place(colony: &mut Colony, kind: Building, core: TileCoord) -> bool {
    for radius in 1..14i32 {
        for dv in -radius..=radius {
            for du in -radius..=radius {
                if du.abs().max(dv.abs()) != radius {
                    continue;
                }
                let t = step_tile(core, du, dv);
                if colony.world.height(t) >= SEA_LEVEL
                    && !colony.world.is_water(t)
                    && r#terraform::building_at(colony, t).is_none()
                    && colony.try_place(kind, t).is_some()
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Render one frame WITH the egui HUD, read it back, assert luminance and
/// save `screenshots/<name>.png`.
#[allow(clippy::too_many_arguments)]
fn save_hud_frame(
    renderer: &mut Renderer,
    gpu: &gpu::Gpu<'_>,
    colony: &mut Colony,
    st: &mut HudState,
    cam: &mut OrbitCamera,
    _night: f32,
    size: [u32; 2],
    color: &wgpu::Texture,
    staging: &wgpu::Buffer,
    name: &str,
) {
    let ppp = 1.0f32;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(size[0] as f32, size[1] as f32),
        )),
        time: Some(now_secs()),
        max_texture_side: Some(renderer.max_texture_side as usize),
        ..Default::default()
    };
    // Warmup pass: egui 0.38 resolves window layouts with a one-frame delay.
    renderer.egui_ctx.begin_pass(raw.clone());
    render::hud::draw(
        &renderer.egui_ctx,
        colony,
        st,
        cam.dist,
        cam.focus_dir,
        cam,
        None,
    );
    let warm = renderer.egui_ctx.end_pass();
    for (id, deltas) in &warm.textures_delta.set {
        for d in deltas {
            renderer
                .egui_renderer
                .update_texture(&renderer.device, &renderer.queue, *id, d);
        }
    }

    renderer.egui_ctx.begin_pass(raw);
    render::hud::draw(
        &renderer.egui_ctx,
        colony,
        st,
        cam.dist,
        cam.focus_dir,
        cam,
        None,
    );
    let out = renderer.egui_ctx.end_pass();
    let noop_ct = out
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, egui::epaint::Shape::Noop))
        .count();
    for (id, deltas) in &out.textures_delta.set {
        for d in deltas {
            renderer
                .egui_renderer
                .update_texture(&renderer.device, &renderer.queue, *id, d);
        }
    }
    let n_shapes = out.shapes.len();
    let jobs = renderer.egui_ctx.tessellate(out.shapes, ppp);
    eprintln!(
        "[hud dbg] {name}: shapes={n_shapes} noop={noop_ct} prims={}",
        jobs.len()
    );
    let desc = egui_wgpu::ScreenDescriptor {
        size_in_pixels: size,
        pixels_per_point: ppp,
    };
    let view = color.create_view(&wgpu::TextureViewDescriptor::default());
    renderer.render(
        colony,
        cam,
        _night,
        st.effective_sun_mode(),
        st.fog_of_war,
        &view,
        size,
        None,
        None,
        None,
        Some((jobs, desc)),
    );
    renderer.readback_copy(color, staging, size);

    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll");
    let pixels: Vec<u8> = staging
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec();
    staging.unmap();

    // BGRA -> RGBA + luminance stats.
    let mut rgba = vec![0u8; pixels.len()];
    let mut sum = 0f64;
    let mut sumsq = 0f64;
    for i in (0..pixels.len()).step_by(4) {
        rgba[i] = pixels[i + 2];
        rgba[i + 1] = pixels[i + 1];
        rgba[i + 2] = pixels[i];
        rgba[i + 3] = 255;
        let l =
            (0.2126 * rgba[i] as f64 + 0.7152 * rgba[i + 1] as f64 + 0.0722 * rgba[i + 2] as f64)
                / 255.0;
        sum += l;
        sumsq += l * l;
    }
    let n = (pixels.len() / 4) as f64;
    let mean = sum / n;
    let std = (sumsq / n - mean * mean).max(0.0).sqrt();
    println!("[playtest] {name}: mean={mean:.3} std={std:.3}");
    assert!(mean > 0.01, "{name}: black frame (mean {mean})");
    assert!(std > 0.025, "{name}: flat frame (std {std})");
    image::save_buffer(
        format!("screenshots/{name}.png"),
        &rgba,
        size[0],
        size[1],
        image::ExtendedColorType::Rgba8,
    )
    .expect("save png");
}

/// End-to-end headless playtest: boots the deterministic 360° cube sphere,
/// proves surface census + exact ray-sphere picking + Cut/Fill/Tunnel
/// blueprint sculpting + seam-crossing A* + building placement, 250-tick bot
/// harvesting + smelting, tech tree -> AetherPower -> AetherCore, multi-city
/// expansion + chargers, planetary mastery, zoom chain, and saves HUD
/// screenshots.
fn playtest() {
    use sim::pathfinding::{Pathfinder, find_path};
    use sim::tech::Tech;
    use sim::r#terraform::{Brush, SculptTool};
    use voxel::r#gen::LANDING_H;

    let gpu = gpu::Gpu::headless();
    let size: [u32; 2] = [1280, 720];
    std::fs::create_dir_all("screenshots").expect("screenshots dir");

    // 1. Deterministic homeworld.
    let mut colony = Colony::new(PLAYTEST_SEED);
    assert_eq!(colony.seed, PLAYTEST_SEED);
    println!("[playtest] 1. boot ok: Terran homeworld (seed {PLAYTEST_SEED})");

    // 2. Surface census: oceans / beaches / grass / rock / snow + nodes.
    {
        use std::collections::HashMap;
        let mut band: HashMap<&'static str, u64> = HashMap::new();
        for face in [
            Face::PosY,
            Face::NegY,
            Face::PosX,
            Face::NegX,
            Face::PosZ,
            Face::NegZ,
        ] {
            for v in 0..64u32 {
                for u in 0..64u32 {
                    let t = TileCoord::new(face, u, v);
                    let h = colony.world.height(t);
                    let key = if h < SEA_LEVEL {
                        "ocean"
                    } else if h == SEA_LEVEL {
                        "beach"
                    } else if h <= 9 {
                        "grass"
                    } else if h <= 11 {
                        "rock"
                    } else {
                        "snow"
                    };
                    *band.entry(key).or_default() += 1;
                }
            }
        }
        for n in &colony.world.nodes {
            *band.entry(n.kind.name()).or_default() += 1;
        }
        for k in ["ocean", "beach", "grass", "rock", "snow"] {
            assert!(band.get(k).copied().unwrap_or(0) > 0, "band missing: {k}");
        }
        assert!(
            band.get("Wood").copied().unwrap_or(0) > 50,
            "forest missing"
        );
        assert!(
            band.get("Stone").copied().unwrap_or(0) > 20,
            "boulders missing"
        );
        println!("[playtest] 2. surface census: {band:?}");
    }

    // 3. Exact ray-sphere picking: top-down ray onto the landing plateau.
    {
        let core = colony.core_tile;
        let up = tile_normal(core);
        let origin = surface_pos_for(core, 24) + up * 14.0;
        let hit = raycast(&colony.world, origin, -up, 64.0).expect("ray hits the plateau");
        assert_eq!(hit.tile, core, "plateau centre pick: {:?}", hit.tile);
        assert!(
            hit.normal.dot(up) > 0.99,
            "outward normal: {:?}",
            hit.normal
        );
        // A ray from off-plateau lands on a neighbouring tile (prev != hit).
        let off = step_tile(core, 6, 0);
        let o2 = surface_pos_for(off, 24) + tile_normal(off) * 10.0;
        let hit2 = raycast(&colony.world, o2, -tile_normal(off), 48.0).expect("ray 2");
        assert!(hit2.prev_tile != hit2.tile || hit2.tile == off);
        println!(
            "[playtest] 3. ray-sphere exact: core {:?} n·up={:.4} · off-tile {:?}",
            hit.tile,
            hit.normal.dot(up),
            hit2.tile
        );
    }

    // 4. Sculpting: Cut/Fill queue physical blueprints (executed by the
    //    bots in step 7), Tunnel bores a flat mountain floor, Flatten keeps
    //    levelling legacy pads, Demolish cancels.
    let (cut_tile, fill_tile, tun_tile);
    {
        let core = colony.core_tile;
        let pad = step_tile(core, 6, 0);
        let leveled = r#terraform::flatten(&mut colony, pad, SEA_LEVEL + 2, Brush::B3);
        assert!(leveled > 0);
        for t in r#terraform::footprint(pad, 1) {
            assert_eq!(colony.world.height(t), SEA_LEVEL + 2, "pad levelled");
        }
        // Cut + Fill queue per tile ON the flat plateau (h=7 landing —
        // reachable: off-road movement is strictly flat, M17 1A).
        cut_tile = step_tile(core, 3, 3);
        fill_tile = step_tile(core, 3, -3);
        assert_eq!(r#terraform::cut(&mut colony, cut_tile, Brush::B1), 1);
        assert_eq!(r#terraform::fill(&mut colony, fill_tile, Brush::B1), 1);
        // Tunnel through the plateau edge: floor matches the flat walk
        // elevation (all four neighbours are dry h=7 ground).
        tun_tile = step_tile(core, 4, 4);
        for (du, dv) in [(5i32, 4i32), (4, 5)] {
            colony
                .world
                .set_height(step_tile(tun_tile, du, dv), LANDING_H);
        }
        assert!(r#terraform::tunnel(&mut colony, tun_tile));
        let floor = r#terraform::tunnel_floor_h(&colony, tun_tile);
        assert_eq!(floor, LANDING_H, "tunnel floor matches the plateau");
        println!(
            "[playtest] 4. sculpt: cut+fill queued · tunnel floor h={floor} · pad {leveled} tiles"
        );
    }

    // 5. Surface A* pathfinding across cube-face seams.
    {
        let core = colony.core_tile;
        let roads: HashSet<TileCoord> = HashSet::new();
        let pf = Pathfinder {
            world: &colony.world,
            roads: &roads,
            max_nodes: 200_000,
        };
        // 40 tiles east crosses the PosY -> PosX face seam.
        let goal = step_tile(core, 40, 0);
        let path = find_path(&pf, core, goal).expect("A* crosses seams");
        assert!(path.len() >= 2);
        assert!(
            path.windows(2).any(|w| w[0].face != w[1].face),
            "path must cross a face seam"
        );
        println!("[playtest] 5. A* {} steps, crosses faces ✓", path.len());
    }

    // 6. Building placement on the sphere (M12 progression, surface only).
    let core = colony.core_tile;
    colony.tech.add_science(Tech::Metallurgy.cost());
    colony.stockpile.add(Resource::StoneBrick, 30);
    colony.stockpile.add(Resource::Planks, 20);
    for kind in [
        Building::Road,
        Building::Smelter,
        Building::Workshop,
        Building::ResearchLab,
    ] {
        assert!(pt_place(&mut colony, kind, core), "place {kind:?}");
    }
    println!("[playtest] 6. Road/Smelter/Workshop/ResearchLab placed on the sphere");

    // 7. Step 250 ticks: physical voxel harvesting + refining growth.
    let census = |c: &Colony| {
        let stone = c.stockpile.get(Resource::Stone) as u64;
        let ingots: u64 = c.stockpile.get(Resource::IronIngot) as u64;
        (c.mined_total, stone, ingots)
    };
    let (mined0, stone0, ingot0) = census(&colony);
    // Seed smelting feedstock (Smelter: 1 IronOre + 1 Wood -> 2 IronIngot).
    colony.stockpile.add(Resource::IronOre, 6);
    colony.stockpile.add(Resource::Wood, 6);
    for _ in 0..250 {
        colony.tick();
    }
    let (mined1, stone1, ingot1) = census(&colony);
    assert!(
        mined1 > mined0,
        "no surface harvesting: {mined0} -> {mined1}"
    );
    assert!(stone1 >= stone0, "stone stable: {stone0} -> {stone1}");
    assert!(ingot1 > ingot0, "no ingots smelted: {ingot0} -> {ingot1}");
    // M17 P2: all three queued blueprints executed during the 250 ticks —
    // Cut dug to h=6, Fill raised to h=8, Tunnel bored at floor h=7.
    assert_eq!(
        colony.world.height(cut_tile),
        6,
        "cut blueprint not executed"
    );
    assert_eq!(
        colony.world.height(fill_tile),
        8,
        "fill blueprint not executed"
    );
    assert_eq!(
        colony.tunnels.get(&tun_tile),
        Some(&LANDING_H),
        "tunnel blueprint not executed"
    );
    println!(
        "[playtest] 7. 250 ticks: harvested {mined0}->{mined1}, stone {stone0}->{stone1}, ingots {ingot0}->{ingot1}, cut/fill/tunnel executed"
    );

    // 8. Tech tree to AetherPower; IronPick progression; aether chain.
    for t in [
        Tech::Metallurgy,
        Tech::Logistics,
        Tech::BioEngineering,
        Tech::AetherPower,
    ] {
        colony.tech.add_science(t.cost());
    }
    // Seed the aether end of the chain: refinery + crystal storage + ore.
    colony.stockpile.add(Resource::IronIngot, 16);
    colony.stockpile.add(Resource::AetherCrystal, 4);
    colony.stockpile.add(Resource::StoneBrick, 20);
    colony.stockpile.add(Resource::Planks, 12);
    assert!(
        pt_place(&mut colony, Building::OreStorage, core),
        "place OreStorage"
    );
    assert!(
        pt_place(&mut colony, Building::CrystalStorage, core),
        "place CrystalStorage"
    );
    assert!(
        pt_place(&mut colony, Building::AetherRefinery, core),
        "place AetherRefinery"
    );
    for _ in 0..50 {
        colony.tick();
    }
    assert_eq!(
        colony.tools.effective(),
        3,
        "IronPick expected (Workshop chain)"
    );
    assert!(
        tools::ToolInventory::can_mine(3, Block::AetherCore),
        "T3 must mine AetherCore"
    );
    // Seed an AetherCore surface node near the colony + a Miner beside it.
    let ae_tile = step_tile(core, 8, 8);
    colony.world.add_node(voxel::SurfaceNode {
        tile: ae_tile,
        kind: Block::AetherCore,
    });
    for b in colony.bots.iter_mut() {
        if b.kind == sim::bot::BotKind::Miner {
            b.tile = step_tile(ae_tile, 1, 0);
            b.target = None;
            b.path.clear();
        }
    }
    for _ in 0..400 {
        colony.tick();
    }
    let aether_cells = colony.stockpile.get(Resource::AetherCell);
    assert!(aether_cells > 0, "AetherCore not refined into AetherCell");
    println!(
        "[playtest] 8. tech -> AetherPower, T3 {}, AetherCore -> AetherCell: {aether_cells}",
        tools::tier_name(3)
    );

    // 9. Multi-city expansion: 2 satellite CityHubs -> 3 cities total,
    //    then a ChargingStation for the bot workforce.
    colony.stockpile.add(Resource::Planks, 40);
    colony.stockpile.add(Resource::StoneBrick, 40);
    colony.stockpile.add(Resource::IronIngot, 24);
    assert!(
        pt_place(&mut colony, Building::CityHub, core),
        "place CityHub 1"
    );
    assert!(
        pt_place(&mut colony, Building::CityHub, core),
        "place CityHub 2"
    );
    for _ in 0..120 {
        colony.tick();
    }
    assert!(
        colony.cities().len() >= 3,
        "multi-city: {}",
        colony.cities().len()
    );
    assert!(
        pt_place(&mut colony, Building::ChargingStation, core),
        "place Charger"
    );
    println!(
        "[playtest] 9. multi-city: {} cities + charger",
        colony.cities().len()
    );

    // 10. M21 Age V Starship Program: PlanetaryUnity + Orbital Rocketry
    //     -> Launchpad -> bot-built stages 2-4 -> LIFTOFF; quest 10
    //     completes and the champion crew deploys onto a fresh planet.
    colony
        .tech
        .add_science(Tech::PlanetaryUnity.cost() + Tech::OrbitalRocketry.cost());
    for (r, n) in [
        (Resource::Planks, 40),
        (Resource::StoneBrick, 40),
        (Resource::IronIngot, 40),
        (Resource::AetherCell, 24),
    ] {
        colony.stockpile.add(r, n);
    }
    let res = actions::apply_action(&mut colony, &GameAction::PlaceBuilding(Building::Launchpad));
    assert!(res.executed, "launchpad site: {}", res.label);
    for _ in 0..400 {
        colony.tick();
        if colony.starship_stage >= 1 {
            break;
        }
    }
    assert_eq!(colony.starship_stage, 1, "launchpad foundation not built");
    for stage in 2..=4u8 {
        assert_eq!(
            colony.queue_rocket_stage(),
            Ok(stage),
            "queue stage {stage}"
        );
        for _ in 0..400 {
            colony.tick();
            if colony.starship_stage >= stage {
                break;
            }
        }
        assert!(
            colony.starship_stage >= stage,
            "stage {stage} not assembled"
        );
    }
    assert!(colony.can_launch_starship());
    let crew = colony.launch_starship().expect("liftoff");
    assert!((1..=4).contains(&crew.len()), "crew size {}", crew.len());
    assert_eq!(colony.starship_stage, 5);
    assert!(colony.starship_launched && colony.launch_anim.is_some());
    assert!(colony.launch_day.is_some() && colony.launch_civ_score.is_some());
    let q = ai::strategy::all_quests(&colony).pop().expect("quest 10");
    assert_eq!(q.step, 10);
    assert!(q.done, "quest 10 not done after liftoff: {}", q.progress);
    // Champion crew deploys onto a FRESH planet (Gen + 1 founders).
    let fresh = Colony::new_with_seed_crew(PLAYTEST_SEED + 7, &crew);
    assert_eq!(fresh.starship_stage, 0);
    assert!(!fresh.starship_launched);
    assert!(
        fresh
            .bots
            .iter()
            .zip(crew.iter())
            .all(|(b, (_, g, _))| b.generation == g.saturating_add(1)),
        "founder generations must be champion Gen + 1"
    );
    assert!(!fresh.gene_pool.is_empty(), "hall of fame must be seeded");
    println!(
        "[playtest] 10. quest 10 complete: {} | starship launched Day {} (crew {}) + fresh-planet deploy",
        q.title,
        colony.launch_day.unwrap_or(0),
        crew.len()
    );

    // 11. Continuous zoom chain: focus blend + space alpha rise
    //     monotonically; the voxel planet is drawn at EVERY altitude.
    {
        use render::camera::{DIST_MAX, PRESET_GLOBE, PRESET_SURFACE, focus_blend, space_alpha};
        let mut prev_f = -1.0;
        let mut prev_s = -1.0;
        for d in [PRESET_SURFACE, 90.0, 150.0, PRESET_GLOBE, DIST_MAX] {
            let f = focus_blend(d);
            let s = space_alpha(d);
            assert!(f >= prev_f - 1e-6 && s >= prev_s - 1e-6, "blend dip at {d}");
            prev_f = f;
            prev_s = s;
        }
        assert_eq!(focus_blend(PRESET_SURFACE), 0.0);
        assert!(
            focus_blend(PRESET_GLOBE) > 0.0,
            "planetary orbit blend engaging"
        );
        assert!(space_alpha(PRESET_SURFACE) < 0.05, "surface = atmosphere");
        assert!(space_alpha(DIST_MAX) > 0.9, "full orbit = deep space");
        println!(
            "[playtest] 11. zoom chain: surface({:.2}) -> orbit ({:.2} space)",
            space_alpha(PRESET_SURFACE),
            space_alpha(DIST_MAX)
        );
    }

    // 12. HUD screenshot: surface diorama with the M11 top bar + dock.
    let mut renderer = Renderer::new(&gpu, &mut colony.world, size);
    let color = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pt-color"),
        dimension: wgpu::TextureDimension::D2,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pt-staging"),
        size: (size[0] * size[1] * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut st = HudState {
        tool: Tool::Cut, // show the sculpt dock state in the screenshot
        brush: Brush::B3,
        ..Default::default()
    };
    // egui_wgpu init quirk: save each frame twice, keep the warm second one.
    let mut cam = OrbitCamera {
        focus_dir: tile_normal(colony.core_tile),
        yaw: 0.542,
        pitch: 0.86,
        dist: 62.0,
        ..Default::default()
    };
    save_hud_frame(
        &mut renderer,
        &gpu,
        &mut colony,
        &mut st,
        &mut cam,
        0.0,
        size,
        &color,
        &staging,
        "playtest_surface",
    );
    save_hud_frame(
        &mut renderer,
        &gpu,
        &mut colony,
        &mut st,
        &mut cam,
        0.0,
        size,
        &color,
        &staging,
        "playtest_surface",
    );

    // 13. Full 360° voxel planet frame from orbit (DIST_MAX).
    let mut gcam = OrbitCamera {
        yaw: 0.7,
        pitch: 0.95,
        dist: render::camera::DIST_MAX,
        ..Default::default()
    };
    save_hud_frame(
        &mut renderer,
        &gpu,
        &mut colony,
        &mut st,
        &mut gcam,
        0.0,
        size,
        &color,
        &staging,
        "playtest_globe",
    );
    save_hud_frame(
        &mut renderer,
        &gpu,
        &mut colony,
        &mut st,
        &mut gcam,
        0.0,
        size,
        &color,
        &staging,
        "playtest_globe",
    );

    // 14. M11: Civ Score + AI Strategy card (Optimal agent plays the LIVE
    //     colony through the unified GameAction API; beacons + feed).
    {
        use render::hud::PlayMode;
        let base = score::CivScore::compute(&colony);
        let mut st15 = HudState {
            play_mode: PlayMode::SimOptimal,
            follow_ai: true,
            ..Default::default()
        };
        let mut beacons: Vec<ActionBeacon> = Vec::new();
        for t in 0..320u64 {
            if t.is_multiple_of(8) {
                let a = ai::strategy::OptimalAgent::decide(&colony);
                let r = actions::apply_action(&mut colony, &a);
                if r.executed && !matches!(a, GameAction::Wait) {
                    let tile = r.tile.unwrap_or(colony.core_tile);
                    let kind = r.feed.unwrap_or(FeedKind::Build);
                    st15.feed.insert(
                        0,
                        sim::actions::FeedEntry {
                            tick: colony.tick_count,
                            kind,
                            label: format!("[Optimal] {}", r.label),
                            tile: Some(tile),
                        },
                    );
                    st15.feed.truncate(6);
                    beacons.push(ActionBeacon {
                        tile,
                        kind,
                        born_tick: colony.tick_count,
                    });
                }
            }
            colony.tick();
            score::score_and_sample(&mut st15.score_hist, &colony);
        }
        let fin = score::CivScore::compute(&colony);
        assert!(
            fin.total > base.total,
            "sim mode did not grow the civ score: {} -> {}",
            base.total,
            fin.total
        );
        assert!(
            colony.bots.len() > 4,
            "no bot growth: {}",
            colony.bots.len()
        );
        assert!(
            colony
                .buildings
                .iter()
                .any(|b| b.kind != Building::ColonyCore),
            "no AI buildings placed"
        );
        assert!(
            st15.score_hist.history.len() >= 30,
            "score history too short: {}",
            st15.score_hist.history.len()
        );
        assert!(!st15.feed.is_empty(), "no AI actions executed");
        assert!(st15.score_hist.latest() > 0);
        // Re-frame the surface camera.
        cam.focus_dir = tile_normal(colony.core_tile);
        renderer.beacons = beacons.clone();
        // Screenshot: spectator mode with the live Civ Score card + feed.
        save_hud_frame(
            &mut renderer,
            &gpu,
            &mut colony,
            &mut st15,
            &mut cam,
            0.0,
            size,
            &color,
            &staging,
            "playtest_sim_mode",
        );
        save_hud_frame(
            &mut renderer,
            &gpu,
            &mut colony,
            &mut st15,
            &mut cam,
            0.0,
            size,
            &color,
            &staging,
            "playtest_sim_mode",
        );
        // M16 P2: screenshot with the full Colony Overview dialog open.
        st15.overview_open = true;
        save_hud_frame(
            &mut renderer,
            &gpu,
            &mut colony,
            &mut st15,
            &mut cam,
            0.0,
            size,
            &color,
            &staging,
            "playtest_overview",
        );
        save_hud_frame(
            &mut renderer,
            &gpu,
            &mut colony,
            &mut st15,
            &mut cam,
            0.0,
            size,
            &color,
            &staging,
            "playtest_overview",
        );
        println!(
            "[playtest] 14. M11 civ score {} -> {} (bots {}, beacons {}, feed {})",
            score::commas(base.total),
            score::commas(fin.total),
            colony.bots.len(),
            beacons.len(),
            st15.feed.len()
        );
        // M14: the evolution engine really ran during the playtest episode.
        let evo = colony.evolution_stats();
        println!(
            "[playtest] 15. M14 evolution gen {} (avg {:.2}) born {} died {} | genes spd {:.2}x mine {:.2}x cap {:.1} lon {:.2}x eff {:.1} | best {:?}",
            evo.max_gen,
            evo.avg_gen,
            evo.births,
            evo.deaths,
            evo.avg_speed,
            evo.avg_mining,
            evo.avg_carry,
            evo.avg_longevity,
            evo.avg_efficiency,
            evo.best_bot
        );
        assert!(evo.max_gen >= 1);
        let _ = (evo.births, evo.deaths);
    }

    // Sculpt tool enum parity check (every variant constructs cleanly).
    let _ = [
        SculptTool::Inspect,
        SculptTool::Cut,
        SculptTool::Fill,
        SculptTool::Tunnel,
        SculptTool::Demolish,
    ];
    println!("[playtest] PASS");
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// M11: the colony core sits on the +Y pole (default camera focus) and
    /// the landing plateau is dry + flat.
    #[test]
    fn colony_core_is_the_north_pole_plateau() {
        let app = App::new(SEED);
        let core = app.colony.core_tile;
        assert_eq!(core.face, Face::PosY);
        assert_eq!((core.u, core.v), (32, 32));
        assert!(app.colony.world.height(core) >= SEA_LEVEL);
        assert!(!app.colony.world.is_water(core));
    }
}
