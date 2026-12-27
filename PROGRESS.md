# Aether Worlds — Progress Log

3-scale god-game: Dyson Sphere Program × Minecraft voxel strata × autonomous bot colony.
Milestone 1 (Phases 1–4) — this run. Milestone 2: globe/universe/spaceships/rival gods. Milestone 3: post-FX/audio/HUD polish. Milestone 4: true 3D spherical planets. Milestone 5: giant 160³ planets + graphics overhaul + mining/colony UX. Milestone 6: huge flat-surface voxel world + god-mode terrain facilitator. Milestone 7: seamless giant-planet globe ↔ huge flat voxel surface zoom (one 14..1600 wheel chain).

## Environment
Linux, NVIDIA RTX 5070 Ti (primary, 16 GB) + RTX 3080. Vulkan 1.4. rustc 1.100.1, edition 2024.
Golden rules: glam `proj::directx`, `FrontFace::Ccw`, sun_dir TOWARD sun, headless GPU support, egui 0.38 manual RawInput.

## Status

### Phase 1 — Project & Vulkan Bootstrap
- [x] Cargo.toml (pinned deps)
- [x] src/gpu.rs — RTX 5070 Ti selection + headless (2 unit tests: score ordering)
- [x] src/main.rs — winit 0.30 `run_app` loop + `--render-test` hook
- [x] PROGRESS.md
- Gate: `cargo check` 0 err, `cargo test` 2/2 pass, headless run selects "NVIDIA GeForce RTX 5070 Ti" (score 11318)
- wgpu 30 API notes: `Instance::new(desc)` by value (`InstanceDescriptor::new_without_display_handle()`), async `enumerate_adapters(Backends)`, `DeviceDescriptor{required_features,required_limits,experimental_features,memory_hints,trace}`, `Adapter::get_info()` inherent (no util trait), `Surface<'window>` via `SurfaceTargetUnsafe::from_window` (raw handles, no lifetime).
- winit 0.30.13 API notes: NO `WindowBuilder`/`EventLoop::create_window`/`EventLoop::run` (deprecated) → `WindowAttributes::default().with_inner_size(LogicalSize::new(f64,f64))`, `ActiveEventLoop::create_window`, `run_app(&mut App)`; keys = `WindowEvent::KeyboardInput{event: KeyEvent, is_synthetic}`.

### Phase 2 — Chunked Voxel World & Greedy Mesher (src/voxel/) — DONE
- [x] mod.rs: 128×128×48, 192 chunks, flat u8 storage, dirty-chunk tracking (self + boundary neighbors), slice_y cutaway visibility
- [x] block.rs: 18 materials, color/emissive/solid/min_tool_tier/yields, TIER_* consts, Bedrock=u8::MAX unmineable
- [x] r#gen.rs: Fbm continents+hills+detail heightmap (sea=24, snow≥32), beaches/sea-floor sand, ocean water fill, 3D Fbm caves, 7 ore vein bands by strata, AetherCore y1..5, flat landing zone (h=26, r=7) + 4 starter trees, 3% forest
- [x] mesher.rs: 6-dir greedy mesh (Lintula sweep), A×B=N CCW winding, 4-corner AO 0.45..1.0 baked into vertex color, emissive attr, cutaway via visible(), water shell mode, remesh_dirty()
- Gate: cargo test 21/21 (chunk indexing, strata all-tiers+landing zone+caves, greedy 16-verts-vs-2560, CCW every triangle, cutaway hides>slice & exposes top face, AO darkening, water shell, dirty remesh)
- Pitfalls found: edition-2024 reserves `gen` (use `pub mod r#gen`); raw Perlin::get at integer lattice points ≡ 0 (offset +0.5 for veins/detail; Fbm scales by frequency so it's safe); emit_quad lattice coords must be ABSOLUTE (origin+ci), not i0-relative.

### Phase 3 — Colony Sim, Tools, Tech, Bots (src/sim/) — DONE
- [x] economy.rs: 9 raw + 7 refined resources, Stockpile (add/remove/has/get), starter 30W/25S/10C/8Cu
- [x] tools.rs: TIER1..4 (StonePick/IronPick/TitaniumBore/PlasmaDrill), ToolInventory {crafted, unlocked}, effective()=min, can_mine gating, Foundry recipes (T4 = TiAlloy+Steel, no AetherCell catch-22)
- [x] buildings.rs: 10 buildings, costs (reachable-only), tech gates (Launchpad←OrbitalRocketry), lift_columns, colony_core
- [x] tech.rs: 6-node sequential tree (20/40/60/90/130/180 sci), add_science auto-research, tool_ceiling, unlocks
- [x] pathfinding.rs: 3D A* — standable/passable model, ±1 slope steps, MineLift column vertical rides, integer keys (rustc 1.100: f32: Ord GONE)
- [x] bot.rs: Miner auto-equips best tier, dig zones, gravity settle, A* to mine stances, mines real voxels → stockpile
- [x] mod.rs Colony: tick = science → smelt (1 job/recipe/tick, tech-gated) → foundry craft → bots; try_place; refine_recipes
- Gate: 41/41 tests (tier gating, recipes reachable, tech progression, smelting, A* slope+lift+unreachable, 500-tick soak: bot excavates 73 voxels, stockpiles grow, exact zone-air accounting)
- Pitfalls: ToolInventory::default must be Tier1 (u8::default=0 broke everything); SteelPlate consumes IronIngot same tick (test for SteelPlate not ingots); bot mines straight down then gets stuck in 1-wide shaft (realistic; MineLift fixes in M2).

### Phase 4 — Renderer, Cutaway, HUD, --render-test (src/render/, src/shaders/) — DONE
- [x] shaders/voxel.wgsl: directional sun + hemisphere ambient + baked-AO vertex color + emissive (×2.4 at night) + 2048² PCF shadow map, golden shadow UV `vec2(lp.x/lp.w*0.5+0.5, 0.5-lp.y/lp.w*0.5)`, water fresnel shell mode
- [x] shaders/entity.wgsl: instanced unit cubes (storage buffer, @builtin(instance_index)), per-instance model/color/emissive
- [x] shaders/shadow.wgsl: depth-only pass
- [x] render/pipelines.rs: merged single-group BGLs (WGSL @group(0) for everything!), FrontFace::Ccw, directx projection via glam camera rh module
- [x] render/chunks.rs: ChunkCache — dirty-chunk upload + water shells + lazy depth target
- [x] render/entities.rs: bot/building instance visuals (class colors, glowing visors/furnaces/lanterns)
- [x] render/camera.rs: orbit camera (WASD pan, RMB orbit, wheel zoom), `camera::rh::view::look_at_mat4` + `proj::directx::perspective`
- [x] render/hud.rs: egui colony panel — resources, tool tier, research status, Depth-Slice slider (1..47), `|| / 1× / 2× / 4×` speed, Inspect/Build/Dig modes, night toggle
- [x] main.rs: winit run_app loop, manual RawInput (SystemTime stamp), slice hotkeys `[`/`]`, 300-tick colony warmup in --render-test, 4 PNGs + mean/std asserts
- Gate: clippy --all-targets -D warnings = 0; tests 46/46 debug+release; release build; --render-test: surface std=0.187, underground_slice std=0.224, core_slice std=0.121, night std=0.034 — all pass
- Pitfalls (wgpu 30 / glam 0.34 / egui 0.38):
  - `TextureUsages` has NO depth flags; depth attachment = format + RENDER_ATTACHMENT usage; shadow map needs TEXTURE_BINDING|RENDER_ATTACHMENT
  - `TextureSampleType::Depth` for texture_depth_2d bindings (not Float{filterable})
  - `PipelineLayoutDescriptor{bind_group_layouts: &[Option<&BGL>], immediate_size}` (no push_constant_ranges); `RenderPassDescriptor` needs `multiview_mask: None`
  - `VertexState{module: &ShaderModule, entry_point: Option<&str>, compilation_options, buffers: &[Option<VBL>]}`; `create_render_pipeline(&desc)`
  - `RenderPass::draw_indexed(Range<u32>, base, Range<u32>)`; `Queue::present(SurfaceTexture)`; `map_async(mode, callback)` + `PollType::wait_indefinitely()`
  - egui-wgpu 0.38 needs `RenderPass<'static>` → `.forget_lifetime()` on the egui pass
  - glam 0.34: `camera::rh::proj::directx::perspective(...)` (module!), `camera::rh::view::look_at_mat4`; bytemuck Pod needs `features=["bytemuck"]`
  - winit 0.30.13: MouseMotion is a DeviceEvent — derive orbit deltas from consecutive CursorMoved positions
  - WGSL: no mat4x4→mat3x3 cast (build from model[0..2].xyz); no trailing-comma structs with `@builtin` issues
  - clippy 1.100: edition-2024 let-chains (`if let X = e && cond`), `is_multiple_of`, needless_range_loop in greedy mesher

### Part 0 — Milestone-1 visual fixes (applied first) — DONE
- [x] Shadow bisect line: ortho frustum r=95 around camera focus; `shadow_sample` returns 1.0 (lit) outside [0,1] uv or depth>1.0; hemisphere fill brightened (blue-grey, never crushed).
- [x] Daytime sky: Surface clears to (0.42,0.68,0.92) day → (0.02,0.03,0.09) starry indigo night; Globe/Galaxy always deep space.
- [x] Water: clean translucent plane at SEA_LEVEL-0.12, smooth depth tint turquoise→deep blue, no seabed z-fighting (water shell + plane split in mesher/chunks).
- [x] Night lights: 16 dynamic point lights in voxel.wgsl (ColonyCore, lanterns, smelters, AetherCore) — night.png mean 0.128 std 0.090 warm glow.

### Phase 5 — Multi-Star Universe, Planets & Rival AI Gods (src/universe/) — DONE
- [x] gen.rs: 8 star systems on a 3D disc, 3–5 planets each (28–36 total), 6 PlanetKinds (Terran/Volcanic/CryoIce/CrystalWorld/AridDesert/Oceanic), procedural names, per-planet seed/owner/colony/pop/tech/defense/stock; homeworld = planet 0 Terran with app seed ("Aether Prime").
- [x] factions.rs: Player (cyan) + Neutral + Solaris (amber) / Vesper (violet) / Korr (emerald); ai.rs: 1 Hz rival tick — gather, tech, colony ships, expand/defend; rivals reach Tier-2 tools on their worlds.
- [x] ships.rs: Launchpad+OrbitalRocketry gating, SHIP_COST, bezier trajectories, travel time = dist/26, arrival = claim neutral / occupy rival (strength vs defense_power); Planets X/N score + standings.
- [x] voxel/gen.rs kind-aware: `generate_kind(world, seed, kind)` — volcanic lava/obsidian, cryo ice/snow/quartz, crystal spires, desert canyons/sandstone, oceanic archipelagos; ore strata + per-kind ore_delta; lazy `Planet::surface` = Colony::new_planet(seed, kind, owner).

### Phase 6 — 3-Scale Seamless Zoom & Globe/Galaxy Renderers — DONE
- [x] ViewScale::{Surface,Globe,Galaxy}; wheel transitions both ways + hotkeys 1/2/3 + HUD scale buttons; ray-sphere picking selects planets in Globe/Galaxy.
- [x] globe.rs + globe.wgsl: 32×64 UV sphere (CCW outward), procedural oceans/continents/ice caps/mountain relief by kind+seed, night city lights, fresnel atmosphere rim, drifting cloud layer, faction equator ring; click/Land drops to voxel surface.
- [x] galaxy.rs + galaxy.wgsl: instanced billboards (stars w/ spectral halos, kind-colored planets + faction rings, 240 twinkling bg stars, ships + 5-sample exhaust trails), LineList orbital rings (72 segs/planet), additive blending.

### Phase 7 — HUD Integration & 6-PNG --render-test — DONE
- [x] hud.rs: top bar ([1] Surface | [2] Planet Globe | [3] Galaxy + system/planet/owner + Planets X/N), planet info card (kind/owner/tech/defense/rich ores/Rival God badge/Land on Surface/Launch Colony Ship w/ cost+travel time), rival leaderboard, surface depth-slice slider + tool tier + tech progress.
- [x] --render-test: 6 PNGs (surface/underground_slice/core_slice/night/globe/galaxy) + mean/std asserts; visual QA: globe shows continents/oceans/ice/atmosphere/clouds/cyan faction ring; galaxy shows 8 systems, ~30 planets, rings, bg stars, ships in flight.

## Milestone 2 Gates (all green)
1. `cargo clippy --all-targets -- -D warnings` — 0 warnings
2. `cargo test` — 78/78 debug
3. `cargo test --release` — 78/78
4. `cargo build --release` — ok
5. `--render-test` — 6 PNGs: surface std 0.155, underground 0.201, core 0.119, night 0.094, globe 0.142, galaxy 0.025 — all pass
6. PROGRESS.md updated (this file)

M2 pitfalls (new): rand 0.10 → `RngExt` (random_bool/random_range) + `Rng` (gen_range); edition-2024 reserves `gen` → `pub mod r#gen` but rustc still wants the FILE named gen.rs; glam Mat4 `to_cols_array` = [f32;16] (no _64); camera far plane was 600 (galaxy scale clipped flat — now 2400); WGSL `sin(vec3)` returns vec3 (hash must scalarize); vein() threshold is `v > thr` (lower thr = richer); boot furniture consumes starter stock before supply drops (stockpile asserts need drops AFTER placement); UV-sphere pole triangles are degenerate (skip area≈0 in winding tests).

## Milestone 4 — True 3D Spherical Voxel Planets + Unified Seamless Zoom Universe — DONE

- **World**: `80×80×80` cube (125 chunks of 16³), `CENTER = (40,40,40)`, `SEA_RADIUS = 31`.
  Every planet is a TRUE voxel sphere: 3D Perlin FBM sampled on the unit direction
  `dir = normalize(p - CENTER)` carves continents/oceans/beaches/polar caps
  (`|dir.y| > 0.78`)/ridges; voxel trees grow radially outward. Radial strata by
  `r = |p - CENTER|`: Bedrock heart (<4) → glowing AetherCore (4..8.5) → Obsidian/
  Uranium mantle (8.5..15) → Stone/Ti/Quartz/Iron deep crust + spherical caves
  (15..22) → upper crust (22..surface) → spherical ocean shell band (surface..31;
  Lava on Volcanic, Ice on CryoIce). Six kinds share the pipeline.
- **Cutaway mesher**: greedy per-chunk mesher keeps baked 4-corner AO + dirty
  remeshing; `CutawayMode::{None, RadialShell{max_r}, WedgeCut{octant}}` hides
  voxels and emits CUT_BIT faces with bright cross-section lighting. The
  translucent ocean shell is cutaway-aware (rebuilt on mode change) so wedge /
  peel views reveal the interior. `[`/`]` peel (slider 6..38), `X` camera-facing
  Earth cross-section.
- **One camera, one universe**: `OrbitCamera` — RMB drag / WASD / arrows orbit
  (pitch ±85°), wheel = continuous log zoom 42→1200; HUD/buttons/keys 1-4
  animate `cam.dist` (exp lerp) to Surface/Globe/System/Galaxy presets. Fly To
  lerps `cam.focus`; Follow Miner (`Tab`) tracks a mining bot and auto-enables
  the cross-section when it is underground.
- **Unified 3D scene**: focused planet = greedy voxel sphere + sphere-oriented
  bots/buildings (`Quat::from_rotation_arc(Y, normalize(pos-CENTER))`) + spherical
  ocean + Fresnel halo rim; every other planet = procedural globe with altitude
  fade; 8 star systems, orbital rings, animated colony ships + trails; sky
  blends atmosphere↔starfield continuously (`space_alpha(dist)` 50..95).
- **Sim**: 3D radial pathfinding (6-neighbor + step ±1 + MineLift rides; bots
  "boat" across spherical oceans; nudge-then-`None`, never panics); one-click
  3×3 radial Dig Shaft; all M1–M3 gameplay intact (tool tiers, smelters, foundry,
  tech tree, launchpad, colony ships, 3 rival AI gods, cpal audio, bloom+ACES).
- **Gates**: clippy `-D warnings` clean; 102 tests debug+release; `--render-test`
  6 PNGs (voxel_surface / voxel_globe / voxel_cutaway / voxel_core_peel /
  system_zoom / galaxy_zoom); `--playtest` PASS incl. spherical strata census,
  radial shaft + smelting + PlasmaDrill → AetherCore → AetherCell, colony ship
  claim, rival planet visit, HUD WedgeCut screenshots.

## Milestone 5 — Giant 160³ Voxel Planets, Graphics Overhaul & Gameplay Polish — DONE

- **Giant planets**: `160×160×160` (4.096 M voxels, 1,000 chunks of 16³), `CENTER = (80,80,80)`, `SEA_RADIUS = 68`, `LANDING_R = 70`. Strata rescaled: Bedrock `<6` → AetherCore `6..14` → Obsidian/Uranium mantle `14..28` → Stone/Ti/Quartz/Iron deep crust + spherical caves `28..46` → upper crust `46..surface_r` → ocean shell `surface_r..68`. Landing-cone foliage clearing guarantees dry flat touchdown.
- **Perf guard**: `mesher::chunk_uniform` skips fully-air chunks and deep-solid interior chunks (all 4,096 voxels + 6 boundary slices opaque, no cutaway exposure); gen writes `world.blocks[voxel_index(..)]` directly with an `r > 78` early-out. Full gen+mesh stays far under 1 s in release.
- **Tangent surface camera**: `DIST_MIN 80`, presets 84/185/460/1600, far plane 4000. Under `dist < 115` the look-target smoothly blends onto the surface anchor + tangent forward lead (~49° diorama angle) so WASD glides across near-flat terrain; zooming out re-centers on the core for 360° globe → system → galaxy.
- **Graphics overhaul**: rich high-contrast palette; `floor(wpos*4)` ±6% micro-grain in `voxel.wgsl`; AO deepened 0.38..1.0; warm sun `[1.0,0.94,0.82]` / indigo ambient `[0.18,0.24,0.36]`; animated ocean ripples + fresnel glints + **coastal foam** via new per-vertex `aux` attribute (loc 4, offset 40); **golden sunset terminator** halo band (`dot(N,sun)≈0`, tuned to 0.55 so bloom doesn't blow it white) + sapphire day-side limb; drifting 3-octave **cloud shell** at r = 74.5 (hidden in cutaway, alpha 0.6); bloom 1.15/0.45/0.5 + ACES exposure 1.1.
- **FX**: mining spark bursts (10 particles, 0.9 s, deterministic seeds, 240 cap) at `Colony::last_mine_cell`; Launchpad exhaust plumes; green/red 3D placement ghost under the hovered voxel (Build/Dig/Demolish).
- **Gameplay UX**: Dig on ore flood-fills the connected vein (≤ 32 cells, one click); Dig on surface = 3×3 radial shaft (depth 16) + **auto MineLift** down the shaft axis; `Building::Road` (1 Stone, click-drag painted) gives bots **2.5× speed** via fractional `move_accum`; **My Worlds** quick-jump strip; **Orbital Contest** toasts (8 s) on every fleet arrival; rival-colored colony ships in galaxy view.
- **Gates**: clippy `-D warnings` 0; **106/106 tests** debug (226 s) + release (8.4 s); `--render-test` 6 PNGs in 3.1 s total; `--playtest` PASS (2.9 s).
- Screenshot luma mean/std: surface 0.756/0.152, globe 0.338/0.275, cutaway 0.484/0.167, peel 0.744/0.101, system 0.180/0.149, galaxy 0.154/0.092.
- M5 pitfalls: egui 0.38 deprecates `Id::new` → `Id::unique("…")` (stable, hash-seeded); halo/cloud shells sit BETWEEN surface (~70) and close camera (80–115) — radius/alpha tuning decides the surface-view washout; landing plateau can end in a cliff (tests must scan deep for minable targets); `cargo test` accepts only one filter arg (use `-- a b`).

## Milestone 6 — Huge Flat-Surface Voxel World & God-Mode Terrain Facilitator — DONE

- **Flat 256×64×256 world** (`src/voxel/`): 1,024 chunks of 16³, flat +Y gravity,
  `CENTER = (128, 32, 128)`, `SEA_LEVEL = 28`. Horizontal **depth-slice cutaway**
  (`slice_y`, default 63, keys `[`/`]` + Shift+Wheel + HUD slider 1..63): hides
  `y > slice_y`, bright cut faces at the peel plane. Uniform-chunk skip kept;
  full gen+mesh well under 1 s, single-chunk remesh < 1 ms.
- **Continental generator** (`voxel/gen.rs`): 2D FBM continents + ridged alpine
  peaks + terraced mesas; beaches/dry lowlands (Sand), meadows (Grass), snow
  peaks ≥ 44; dense multi-voxel forests; strata Bedrock(0) → AetherCore(1..5,
  molten orange, emissive 0.55) → Obsidian/Uranium mantle(6..14) → deep crust
  caves + Ti/Quartz/Iron(14..24) → upper crust Coal/Copper + Dirt(24..surface).
  Guaranteed flat landing plateau at (128,128) with starter-tree ring, exposed
  Stone/Coal/Copper quarry cliff east (x 139..157, top y=40, coal seams), carved
  river/bay south-east. 6 planet kinds re-skinned (Volcanic lava seas, AridDesert
  sand worlds, CryoIce, CrystalWorld spires, Oceanic archipelagos).
- **Exact 3D DDA** (`voxel/raycast.rs`): Amanatides-Woo march returning
  `VoxelHit { voxel, prev, normal }`, slice-aware; tests for horizontal tops,
  vertical cliff walls and cutaway floors.
- **God-mode sculpting** (`src/sim/terraform.rs`): Carve (full-column dig,
  Bedrock/building tiles survive, ore drops + `exposed` zone one cell beyond
  the cut), Add (Dirt/Stone causeways at the clicked face), Flatten (locked
  `target_y` pads), Ramp (axis-aligned 1-voxel-per-step staircase, feathered by
  brush). Every op bumps `sculpt_epoch`; bots drop stale paths/targets and rush
  newly opened cuts (`Bot::path_epoch`).
- **Brush ghosts** (`render/entities.rs`): one glowing edge-frame `GhostBox`
  per tool (amber Carve / cyan Add / gold Flatten-Ramp / green-red Build),
  drawn under the cursor via `build_fx_instances`.
- **Planar RTS camera** (`render/camera.rs`): focus WASD/arrows pan (speed ∝
  dist), Q/E + RMB orbit (pitch 22°..80°), wheel zoom 14..180, far plane 1000,
  continuous space fade; `directx` projection always. Shadows scale with dist.
- **HUD** (`render/hud.rs`): top slim bar (16 resources + live +/s, tech badge,
  slice slider + strata label, speed/day-night/volume, New Planet), centered
  bottom dock (Sculpt row + brush 1×1/3×3/5×5; Build row ×10 + Demolish),
  collapsible Controls pill, `egui_wants_pointer_input` blocks world clicks.
- **Water**: flat translucent plane at `SEA_LEVEL - 0.12` (`water_plane_mesh`,
  8×8 grid, coastal foam), replacing the spherical ocean shell.
- **AetherCore look**: albedo [0.80, 0.20, 0.04] + emissive 0.55 → molten
  orange in `core_slice.png` (was blown-out cream at emissive 2.8).
- **Gates**: clippy `-D warnings` 0; **108/108 tests** debug+release; release
  build; `--render-test` 5 PNGs (surface_wide 0.628/0.190, surface_closeup
  0.588/0.190, sculpted_ramp 0.595/0.195, underground_slice 0.712/0.157,
  core_slice 0.634/0.164); `--playtest` PASS (13 sections: DDA exact, carve
  270 voxels + 239 exposed, causeway, flatten pad, ramp A* 13 steps Δy 8,
  5 buildings, 250-tick soak, PlasmaDrill → 33 AetherCell, colony ship claim,
  rival world, HUD screenshots).
- M6 pitfalls: egui 0.38 has no `TopBottomPanel`/`Frame::top_bar` (use
  `Panel::top/bottom` + `ctx.root_ui` + `Frame::new`); winit 0.30
  `MouseWheel` has no `modifiers` (track Shift in `keys_held`); glam `Vec4`
  swizzles need the trait in scope (use `clip.x / clip.w`); `[usize;3]` has no
  Display (format components); diagonal A* staircases are unreachable with
  4-neighbour moves (ramps must be axis-aligned); starter-tree canopies can
  land inside the plateau test box (ring r ≥ 10); ACES blows emissive ≥ ~2
  to cream (keep molten blocks ≤ ~1.4 total).

## Milestone 7 — Seamless Giant Planet Globe ↔ Huge Flat Voxel Surface Zoom — DONE

One continuous logarithmic wheel-zoom chain (dist 14..1600, `FAR_PLANE`
4000) reconnects M6's huge flat-feeling 256×64×256 voxel surface to the
giant 3D planet globes and the 8-star / 30-planet galaxy:

- **Altitude blends** (`render/camera.rs`, all smoothstep):
  `curve_strength`/`curve_inv_2r` (55..155, `CURVE_2R = 900`) planetary
  horizon curvature; `globe_blend` (140..195) voxel↔globe cross-fade;
  `space_alpha` (90..175) atmosphere↔deep space. Presets: Surface 42 /
  Globe 220 / System 520 / Galaxy 1150 (HUD pills, animated glide).
- **Shader curvature**: `voxel.wgsl` (opaque + water), `entity.wgsl` and
  `shadow.wgsl` all apply `y -= dot(rel_xz, rel_xz) * curve_inv_2r` around
  the focused world centre — entities stay glued to the bending continent;
  shadow map matches so lighting stays correct.
- **Dither cross-fade**: voxel/entity/water fragment shaders discard by
  world-space hash vs `params.x` (globe_blend) while the giant focused
  globe (`GLOBE_R = 48`, `globe.wgsl` + clouds + golden-terminator halo)
  condenses in with matching alpha — seamless surface↔globe dissolve.
- **Giant globe detail**: kind signature emissives (Volcanic lava cracks,
  Crystal spire facets), colony city-light grid driven by `seed.w`
  (focused planet burns brightest; owned neighbours faint), faction ring.
- **Adaptive HUD** (`render/hud.rs`): top-bar scale pills + selected
  planet identity + Empire X/N; bottom sculpt/build dock auto-hides above
  the cross-fade; right planet card (Land on Surface, Launch Colony Ship
  cost + travel time, My Worlds quick-jump, Rival Gods leaderboard) from
  globe_blend 0.35. Clicking planets in space selects them (NDC-ray pick).
- **Universe live**: ships/AI/rivals tick every frame; sim cadence 4 Hz ×
  speed; WASD becomes 360° orbit above globe_blend 0.5; Land glides the
  camera onto any planet's voxel surface (lazy surface cache).

Gates: clippy `-D warnings` clean; 110 tests (debug + release); render-test
6/6 PNGs (surface_closeup 36, surface_horizon 125, planet_globe 220,
galaxy_zoom 1150, underground_slice 48/y20, core_slice 48/y5); playtest
PASS (15 sections incl. zoom-chain monotonicity + playtest_globe.png).

M7 pitfalls: `Uniforms` member order MUST mirror WGSL positional offsets —
inserting `curve` between `params` and `model_offset` requires the same edit
in voxel/entity/globe-free shaders AND the shadow prefix struct; egui
`SidePanel::show` inside `root_ui` stacks awkwardly (use `egui::Area` with
`Align2::RIGHT_CENTER` for floating cards); `SHIP_COST` is `(&str, u32)`
(names, not `Resource`); `planet_ids_of` yields `usize` by value; a
`GlobeUniforms { ..gu }` struct-update copies `params.w` (globe layer), so
the focused cloud shell must set `params.w = 1.0` explicitly or it draws a
second opaque surface; egui default font lacks U+25B8/U+2715 (tofu) — use
ASCII markers in HUD labels.

Screenshots (M7): ./screenshots/{surface_closeup,surface_horizon,
planet_globe,galaxy_zoom,underground_slice,core_slice,playtest_surface,
playtest_galaxy,playtest_globe}.png

## Milestone 8 — Truly Seamless Continuous Zoom (Zero Pop, Zero Dither, Tangent Giant Planet) — DONE

M7's mid-zoom (dist 110..150) had a mode-switch feel: a tiny `r = 48*gb`
globe inflated out of the middle of the 256×256 continent while the voxel
sheet turned into dithered Swiss cheese; neighbouring planet orbs bled
through the horizon; rival gods hit T9 / 12 worlds within 2 minutes. M8
rebuilds the handoff as an exact tangent-sphere projection:

- **Constant R=140 giant globe tangent at sea level** (`render/mod.rs`
  `GLOBE_R = 140.0`): the focused planet's globe is ALWAYS R=140 with its
  top +Y pole exactly at voxel `SEA_LEVEL = 28`
  (`gc = (CENTER.x, SEA_LEVEL - 140, CENTER.z) + voxel_offset`). It never
  shrinks/inflates.
- **Exact tangent-sphere wrap** (`wrap_to_globe` in `voxel.wgsl`,
  `entity.wgsl`, `shadow.wgsl`): every vertex blends from flat to
  `gc + normalize(vec3(rel_x, R, rel_z)) * (R + y_offset)` by
  `curve_strength` (dist 55..150 → 0..1, i.e. 1/(2R) sag equivalent); the
  cap rim (r_xz 105..126) sinks `EDGE_MAX = 64` and `CAP_SINK = 0.35` tucks
  it under the globe's sea — the continent wraps 100% flush onto the sphere
  cap: zero chopped slab edges, zero popping bubble. Normals rotate with
  the wrap; the shadow pass wraps identically so lighting stays glued.
- **Zero dither**: the `hash13` dissolve is GONE from voxel/entity; instead
  `params.x = voxel_fade` (dist 240..320 → 1..0) alpha-fades the chunks
  while the exact same R=140 globe (same position + size) stays in front;
  voxel/water/entity pipelines are alpha-blended (`pipelines.rs`), the
  shadow pass is gated `vf > 0.004`.
- **Shared continent texture** (`render/continent.rs`, 512², extent 180):
  CPU mirror of the `voxel/gen.rs` FBM heightfield + block palette (ocean
  depth ramp, beaches, snow caps, landing plateau, per-kind reskin);
  `globe.wgsl` samples it through the inverse tangent-plane projection
  (`gp = gc.xz + n.xz * R / n.y`) gated to the in-bounds north cap — the
  globe's continents/oceans/beaches/snow match the voxel cap exactly.
- **Camera focus handoff** (`render/camera.rs`): `blend_center` glides the
  orbit pivot surface point → globe centre over dist 140..280
  (`focus_blend`); `DIST_MAX = 3200`, `FAR_PLANE = 8000`; presets
  Surface 42 / Globe 360 / System 800 / Galaxy 2200. Feel: ground pan
  < 160 → planetary orbit 280..600 → system 600..1200 → galaxy 1200..3200.
- **Neighbour bleed fixed**: galaxy billboards skip the focused planet
  (`build_galaxy_instances(.., skip_planet)` — the giant globe IS it);
  orbit radii ×2.2 and the homeworld star's orbit ≥ 190 so no neighbouring
  planet clips inside the R=140 globe.
- **Continuous HUD** (`render/hud.rs`): mode pills replaced by an `Alt:`
  readout (m / km / Orbit / Galaxy) + one `Home` glide button; bottom
  sculpt/build dock visible at dist < 180; right planet card + Rival Gods
  leaderboard at dist ≥ 220.
- **Rival slowdown** (`universe/ai.rs`): tech cost `40 * (level + 1)`,
  `expand_cd = 35 + id * 8` seconds.

Gates: clippy `-D warnings` clean; 116 tests (debug + release); render-test
8/8 zoom-sweep PNGs (zoom_01_close_36, zoom_02_mid_90, zoom_03_horizon_150,
zoom_04_blend_220, zoom_05_globe_360, zoom_06_system_800,
zoom_07_galaxy_2200, zoom_08_underground_45); playtest PASS (15 sections
incl. monotonic wrap/focus/fade chain + playtest_surface/globe.png).

M8 pitfalls: noise-crate FBM is un-normalised (continent `c` spans ±1.875),
so the `hi == SEA_LEVEL` beach ring is thin — classify beaches exactly like
gen.rs (`hi <= SEA_LEVEL || dry lowland`); a texture census comparing raw
0..255 bytes against 0..1 thresholds silently mis-classifies (divide by
255 first); `BindGroupEntry.resource` for a sampler is
`BindingResource::Sampler(&sampler)`, not `as_entire_binding`; wgpu keeps
bind-group texture/sampler references alive, so the Renderer only needs to
store the texture handle it re-uploads into.

Screenshots (M8): ./screenshots/{zoom_01_close_36,zoom_02_mid_90,
zoom_03_horizon_150,zoom_04_blend_220,zoom_05_globe_360,zoom_06_system_800,
zoom_07_galaxy_2200,zoom_08_underground_45,playtest_surface,
playtest_galaxy,playtest_globe}.png

## Milestone 9 — Live-Play Bug Fixes & Visual Polish — DONE

A real 20 s windowed live-play run (desktop `spectacle` screenshot) caught
**4 critical bugs + 1 polish item** that `t = 0` headless tests missed:

- **Bug 1 — camera orbit lock** (`src/main.rs`): `App::resumed` sets
  `cam.focus = cell_galaxy(core_pos)` ONCE at `uni.time = 0`; every
  `about_to_wait` sim tick advances `uni.time`, so
  `fp.world_pos(star, uni.time)` orbits away in galaxy space while the
  focus stays behind — the planet drifts off-screen within ~10 s. Fix:
  `prev_planet_pos` on `App` (anchored at boot / `land_on` / New Universe)
  + `track_planet_drift()` at the top of every `frame()`: `delta =
  planet_pos(focused) - prev`, added to BOTH `cam.focus` and
  `cam.focus_target` (if `Some`). The camera now rides 100% locked onto
  the orbiting planet at any t. Proof: new `camera_tracks_orbiting_planet`
  unit test + playtest §13b — after 60 simulated seconds (240 × 0.25 s
  ticks) focus error < 0.01 units.
- **Bug 2 — diagonal water stripes** (`src/shaders/voxel.wgsl`): the M5
  water branch's single diagonal `sin(wv.x*0.45 + wv.z*0.5)` deep↔turq
  band + high-frequency diagonal foam read as harsh repeating white/blue
  stripes at grazing angles. Fix: THREE multi-directional ripple trains
  (higher frequency, ±0.055 normal perturbation, flatter ndl2 response
  0.52+0.62 — first iteration at ±0.11 still banded ~40-80 px at water
  distance, measured + halved), smooth turquoise↔sapphire depth gradient
  from large-scale `vnoise2` value noise (slow drift, smoothstep-gated —
  never banded), gentler Fresnel (pow 4, ×0.42) + sun glint, softened
  foam frequency. Water already skips self-shadowing entirely
  (`shadow_factor` gated to `params.w < 0.5`) — no acne stripes possible.
  Verified: water scanline std 2-5/255 (was harsh deep↔turq alternation).
- **Bug 3 — HiDPI/Wayland cursor scaling** (`src/main.rs`):
  `CursorMoved`/`MouseInput` pushed raw physical `PhysicalPosition` into
  `egui::Event::PointerMoved` / `PointerButton` — on HiDPI displays HUD
  clicks landed offset from the buttons. Fix: divide both by
  `window.scale_factor()` (egui works in logical points, matching the
  `size_pts` screen rect); NDC raycasting keeps physical pixels
  (`mouse_pos / self.size`).
- **Bug 4 — space-mode WASD** (`src/main.rs`): the space branch called
  `cam.orbit(fwd*1.6*dt, rgt*1.2*dt)` — swapped axes AND `orbit()`
  multiplies by 0.008, making WASD orbit in space almost immobile. Fix:
  `cam.rotate(-rgt*1.6*dt, fwd*1.2*dt)` — A/D yaw smoothly around the
  globe horizontally, W/S tilts pitch cleanly.
- **Bug 5 — rich sky + horizon haze** (`background.wgsl`, `voxel.wgsl`,
  `render/mod.rs`): the daytime sky was pale near-white (ACES-exposed
  (0.88, 0.92, 0.96)). Fix: 3-stop cerulean→warm-horizon gradient (zenith
  (0.07, 0.24, 0.70) → mid (0.16, 0.38, 0.80) → warm horizon (0.30,
  0.50, 0.82)), sun-azimuth horizon bloom, tighter sun glow (pow 120/10,
  ×0.06); bands start below the horizon line AND all stops are deepened
  pre-ACES (Narkowicz + gamma 1/2.2 lifts them back) so even the
  all-below-horizon Alt-42 sky reads rich blue — measured sky pixels
  (181,209,228) vs the washed-out (224,235,245); matching day clear
  color. NEW gentle distance haze in voxel.wgsl (opaque + water):
  `smoothstep(90, 520, cam-dist)` toward `HAZE_DAY` = the horizon color
  (night-dimmed) so distant terrain dissolves into the sky — the planet
  feels vast and lush.

Gates: clippy `-D warnings` clean; **117 tests** release (new
`camera_tracks_orbiting_planet`); release build; `--render-test` 8/8
zoom-sweep PNGs; `--playtest` PASS (16 sections incl. §13b orbit lock,
focus error 0.000008); REAL 20 s windowed live run on the RTX 5070 Ti +
`spectacle` capture — planet framed (orbit lock), smooth water, rich
blue sky, HUD laid out (./screenshots/m9_live_20s.png).

M9 pitfalls: the sim ticks in `about_to_wait` BEFORE `frame()` — drift
tracking must run at the top of `frame()` to catch the ticked `uni.time`;
`land_on`/New-Universe re-anchor `prev_planet_pos` or the first delta
after a focus change spikes; playtest §13b must COPY the orbit params out
of `uni` (closure borrows vs `uni.tick`'s mutable borrow); naga
`include_wgsl!` compiles shaders at cargo-build time, so `cargo clippy`
already validates WGSL syntax.

## Milestone 10 — Civilization Scoring, Playable Action API, Optimal Strategy & Spectator Sims — DONE

- **Part 1 — Civ Score (`src/sim/score.rs`)**: transparent 5-category
  weighted sum over live `Colony` + `Universe` — structures (Road/Lantern
  10 … Launchpad 200, ColonyCore 100), resources (raw ×1-3, refined ×6-15,
  FuelCell 25, AetherCell 50, + mined voxels ×1), population (bots ×35 +
  tool tier ×120), technology (researched ×250 + science progress ×2),
  empire (planets ×500 + ships ×150). `CivScore::compute` + `total` = sum;
  `ScoreHistory` samples every 10 ticks capped at 240 points for the HUD
  sparkline. Unit tests prove per-category monotonicity + exact weights.
- **Part 2 — unified Action API (`src/sim/actions.rs`)**: `GameAction`
  (RecruitBot / DigShaftNearCore / ExpandMineDeeper / FlattenAndPlace /
  PlaceRoad / LaunchColonyShip / Wait) executed by ONE `apply_action` with
  real rule + cost checks (zero cheating): recruits cost 6W+6S early or
  4 IronIngot + 2 CopperIngot trained (cap 48 bots); shafts auto-place
  MineLifts when affordable; FlattenAndPlace auto-levels a 3×3 pad then
  real `try_place` deduction; roads pave core→nearest building at 1 Stone
  per tile; ColonyShips need OrbitalRocketry + Launchpad + 4 SteelPlate +
  2 FuelCell. Every result is `ActionResult { executed, label }`.
- **Part 3 — Optimal Strategy + Spectator mode (`src/ai/strategy.rs`,
  `src/render/hud.rs`, `src/main.rs`)**: `OptimalAgent::decide` bootstraps
  shafts + Miner recruits, climbs Smelter → ResearchLab → ToolFoundry →
  PowerPlant/Pylon → MineLift → Depot, scales the workforce, paves roads,
  then Launchpad + ColonyShips once OrbitalRocketry lands. HUD gains a
  **Play** selector (`Manual` / `Sim: Optimal`) — in
  sim modes the AI plays every 8 sim ticks through the same API while the
  player watches (orbit/zoom/slice/`1×`-`8×` speed, Numpad4 = 8×); a
  top-right **Civilization Score card** shows the big score, category
  breakdown, cyan sparkline and the last 4 executed actions.
- Gates: clippy `-D warnings` clean; **135 tests** release (new: score
  weights/monotonicity/history, action legality + costs + cap, strategy
  progression); release build; `--render-test` 8/8 PNGs; `--playtest` PASS incl.
  §15 spectator run (civ score 7,908 → 10,625, bots 4 → 8, zones 4) +
  `screenshots/playtest_sim_mode.png` (score card + sparkline + feed).

M10 pitfalls: rustc 1.100 format strings have NO `{:,}` grouping (use
`score::commas`); edition-2024 reserves `gen` as an identifier; a
`let x = { … }` block initializer still needs the statement `;`;
`ui.horizontal` does NOT wrap at max_rect — use `ui.horizontal_wrapped`
for overflow-safe strips; `egui::Id::new` is deprecated → `Id::unique`;
boot stockpiles are Wood 50 / Stone 51 / Coal 16 (the boot ResearchLab
silently fails — Quartz is 0 until after furniture placement);
`try_place` checks only tech gate + cost (no ground test); agent
cadences must key off zone counts / 8-multiple tick windows, never
`tick % 96` (decide slots are multiples of 8 and can miss the window);
playtest §15 must re-frame `cam.focus` from the CURRENT planet position
after its 320-tick sim or the screenshot renders empty sky.

## Milestone 14 — Bulletproof Weighted A* (Frozen-Bot Fix) + Evolutionary Survival-of-the-Fittest Bots — DONE

- **Part A — pathfinding hardening (`src/sim/pathfinding.rs`, `src/sim/bot.rs`)**:
  the old cross-face heuristic was `face_dist * 4`, and `face_dist` returns an
  `i64::MAX / 4` sentinel across cube-sphere faces, so a carrying bot whose
  nodes sat across a bay seeded an astronomically large f-score and expanded
  like blind Dijkstra until `max_nodes` ran out — `find_path` returned `None`
  EVERY tick and every bot froze forever. Fixes:
  - `heuristic()` is now integer TILE UNITS: same-face exact Manhattan
    `(du.abs() + dv.abs())`, cross-face spherical arc
    `acos(clamp(dot(normal_a, normal_b))) * (FACE_N / (PI/2))` (verified:
    1 tile for a true seam neighbour, 127 for opposite poles — finite, no
    sentinel, monotone).
  - `h_weight()` = **25** when `roads.is_empty()` (exactly the minimum
    off-road step cost ⇒ 100% admissible) and **10** when roads exist
    (bounded weighted A*: still detours onto cost-4 Roads over 25..67
    Sand/Stone/Snow, ~6x fewer expansions). `weighted_astar_prefers_road_detour_over_sand`
    still passes; the new `bay_detour_solves_well_under_the_node_budget`
    proves a 40-tile C-shaped bay detour solves under 1_800 nodes.
  - `greedy_step_toward()` fallback: min over passable neighbours by
    `(heuristic, step_cost)` — a monotone descent that never panics.
  - Bots: `pick_target_and_path` now partial-selects the **TOP 12** scored
    candidates with `max_nodes: 1_800` (4 nearest nodes across a lagoon no
    longer end the search), and `walk_toward` uses `max_nodes: 4_000` plus
    the greedy step when A* still exhausts its budget.
  - New tests: `cross_face_heuristic_is_finite_and_ordered`,
    `greedy_step_toward_moves_closer_and_never_panics`,
    `bay_detour_solves_well_under_the_node_budget`,
    `long_bay_detour_never_freezes_carrying_bot` (25+ tile water detour,
    deposits at WoodStorage).
- **Part B — bot genetics (`src/sim/bot.rs`)**: heritable `BotGenome`
  `{speed, mining_power, strength, longevity}` (serde, bounded
  0.65..=1.65 / 0.70..=1.50, `sanitize()` on every constructor).
  `carry_cap()` = 1/2/3 by strength; metabolic
  `max_age() = clamp(560 * longevity / (0.55 + 0.45 * mean(perf genes)),
  260, 960)` — fast/strong/hard-working bots burn out unless they also
  evolve longevity. `random_starter(seed, idx)` gives the 4 boot bots
  ±0.18 natural variation; `breed(a, b, rng_seed)` is a deterministic
  SmallRng crossover (parent A / parent B / average) + ±0.14 mutation;
  `archetype()` tags Runner / Driller / Hauler+ / Elder / Balanced.
  `Bot` gains `id`, `generation`, `age`, `max_age`, `mining_accum: f32`
  (scales with `mining_power`), `gathered_count`, `gathered_value`,
  `Bot::spawn` (single construction site), `efficiency()` (value/tick,
  age floored at 25) and `fitness()` = value*4 + efficiency*3.
  MULTI-CARRY: a bot with pack room and a same-resource node within
  `face_dist <= 6` keeps stacking up to `carry_cap`; an aging bot
  (`age + 45 >= max_age`) hurries home and banks the whole stack in ONE
  deposit (`stockpile.add`, `mined_total`, `gathered_count/value`).
  The SPEED GENE multiplies `tile_move_speed` on terrain AND roads.
- **Part B — colony evolution engine (`src/sim/mod.rs`, `src/sim/actions.rs`)**:
  `Colony` gains `next_bot_id`, `births_total`, `deaths_total`,
  `max_generation` and `gene_pool` (Hall of Fame, top `GENE_POOL_MAX` = 8
  by descending fitness via `record_genome`). `breed_offspring(kind)` runs
  a deterministic fitness-weighted tournament over living harvesters +
  the Hall of Fame, breeds, bumps the generation and spawns at
  `standable_near(core_tile, 3)`. `evolution_tick()` (called every
  `Colony::tick`) ages everyone, retires the expired into the gene pool,
  and breeds one same-kind replacement each — population is conserved
  (no extinction soft-lock, no free-bot CivScore exploit).
  `recruit_bot` now recruits BRED offspring and the feed names the
  generation (`Recruited Miner Gen 3 (6 Planks)`). `EvolutionStats` +
  `Colony::evolution_stats()` feed the HUD.
- **Part B — visuals + inspector (`src/render/entities.rs`,
  `src/render/hud.rs`, `src/main.rs`)**: bot body width scales with the
  strength gene (0.52 sleek .. 0.72 chunky), multi-unit cargo draws one
  stacked block per unit overhead, and elders past 80% of lifespan get a
  silvered/faded visor. `HudState::selected_bot` + Inspect-tool bot
  picking (bots win over buildings), the golden selection ring now tracks
  the selected bot's LIVE tile, `Esc` clears it, and a Bot Inspector card
  (LEFT_TOP 8,215) shows lineage/archetype, a lifespan bar,
  efficiency/delivered ledger, all 4 genome traits and live status.
  A compact 2-line `EVOLUTION` readout lives inside the CIV SCORE card
  above the Action Feed (feed trimmed to 3 rows so it never reaches the
  bottom dock at 720p). All HUD text stays ASCII.
- Gate: `cargo clippy --all-targets -- -D warnings` clean,
  `cargo test --release` **154 passed / 0 failed** (12 new M14 tests),
  `cargo build --release` clean.
- Pitfalls found: rustc 1.100 edition-2024 reserves `gen` as a keyword
  (every local named `gen` must be `r#gen`/renamed); `EInst.emissive[3]`
  is always 0.0 (the emissive SCALE is pre-multiplied into rgb), so test
  filters must test the rgb channels; `Mat4::from_scale` columns make
  `model.col(0).truncate().length()` the exact body width (used to assert
  the strength-gene silhouette); a top-up bot must PIN its target to the
  same-resource node or `pick_target_and_path` happily re-routes it.

## Milestone 16 — Single-Planet Focus & Codebase Simplification (Part 1) — DONE

Removed the galaxy / multi-planet universe / colony ships / rival factions /
filler; the entire codebase is now 100% focused on the ONE 360° voxel planet.

- Deleted: `src/universe/*` (mod/gen/ships/ai/factions), `render/{galaxy,continent}.rs`,
  `shaders/{galaxy,globe}.wgsl`; `uv_sphere_mesh` kept for the rim halo + cloud shell.
- Renderer/camera: planet centre ALWAYS `Vec3::ZERO`; globe/galaxy/orbit pipelines,
  continent texture, `GlobeUniforms`, `upload_orbits` removed; `build_lights` drops
  Lantern/Launchpad and adds a warm-gold CityHub light; camera zoom clamped to
  16..260 (PRESET_GALAXY / track_planet_drift / galaxy fade removed).
- Voxel: `PlanetKind` + `generate_kind` removed — `World::new(seed)` + `generate()`
  only (rich Terran planet).
- Sim: `Building::Launchpad`/`Lantern` removed (`ALL` = 14); tech tree -> 5 crisp
  single-planet nodes (Metallurgy 20 / Logistics 40 / BioEngineering 60 /
  AetherPower 90 / PlanetaryUnity 130) with `Tech::description()`; `BotKind::Builder`
  removed; `GameAction::LaunchColonyShip` removed; `CivScore` = 4 planetary
  categories; `Colony::new(seed)` is the single clean constructor.
- AI: `OptimalAgent` takes `&Colony` only; quest 10 = 3 cities +
  PlanetaryUnity; `all_quests()` helper added for the Colony Overview dialog.
- HUD: galaxy buttons / Empire score row removed; tech panel now shows each tech's
  description + unlocks; Quests X/10 line added; planet card -> Colony card.
- main.rs: `--playtest` / `--render-test` streamlined for the single-planet engine
  (6 zoom-sweep PNGs; multi-city + charger + planetary-mastery assertions kept).

Tests: 143 passing (`cargo test --release`); `cargo clippy --all-targets -- -D warnings` clean.

## Milestone 18 — Flat-Only Engineering Deadlock Fix + Planetary Survival Insights — DONE

**Part 1 — bots no longer stall on depleted starter meadows**
- `road_line_from` (src/sim/actions.rs) is now MATERIAL AWARE: pending Brick/Fill
  blueprints are subtracted from the stockpile, and an uncrossable dip
  (`h < deck_h` with no bricks and no fill), an un-rampable 1-step rise, and an
  un-minable peak all cost `90` instead of `2/3/80`, so corridors route through
  free `Cut`table hills instead of drowning in a valley.
- `place_road` never jumps an unbuildable gap any more: `corridor_blueprint ->
  None` on an unoccupied tile now `break`s the tile loop (the old `continue`
  queued unreachable "ghost" blueprints beyond the valley).
- Self-heal: `Colony::has_any_workable_blueprint()` /
  `Colony::prune_dead_blueprints()` (src/sim/mod.rs, reusing the now-public
  `bot::blueprint_workable`) clear dead ghosts at the start of `place_road` and
  whenever the queue reaches 14, so a wedged queue can never block re-planning.
- Free escape hatches when nothing is queueable: `free_hill_cut` (up to 3 free
  `Cut` tiles on the capital plateau frontier, nearest unreached Wood/Stone
  first — free Dirt/Stone income) and `dirt_borrow_tile` (dig one grass voxel
  off a plateau edge that touches a lower tile when Dirt == Stone == Bricks == 0).
- `stone_blocked` now pushes the nearest Stone nodes ahead of generic targets
  (mirroring `wood_blocked`), and `OptimalAgent` (src/ai/strategy.rs) gates
  section 2a on `!can-afford-milestone` with the corrected
  `Wood == 0 && Planks < 8` / `StoneStorage >= 1 && Stone == 0 && Bricks < 8`
  gates plus a `bp_room = len < 18 || !has_any_workable_blueprint()` deadlock
  detector.
- New test `optimal_agent_never_stalls_across_diverse_seeds` (seeds 1/7/11/42/99,
  1000 ticks each): mining >= 15, Sawmill + Stonecutter built, roads/earthworks
  built, and no end-state dead-queue-with-zero-reachable-resources.

**Part 2 — planetary Survival Insights**
- New `src/sim/insights.rs`: `compute_world_terrain_stats` (the ONE 24,576-tile
  scan: ocean / flat grass / harsh / rugged / connected land), `PlanetProfile`
  (5 archetypes + percentages + paved/connected footprint + summary),
  `AbilityRank` (all 7 genes scored 0..100 from planet demand + elite selection
  advantage + Gen-1 drift, sorted so `#1` is the strongest survival ability) and
  6 `InsightFact`s (APEX / SPECIES / DRIFT / ENERGY / INFRA / ADVICE).
- `src/render/hud.rs`: `InsightsCache` caches the terrain scan by
  `(seed, sculpt_epoch, road_decks + tunnels)` and refreshes the cheap
  bot/gene ranking every `INSIGHTS_REFRESH_TICKS = 16` ticks (forced while the
  tab is open) — per-frame HUD cost stays ~0 at 144 FPS. New 6th
  `OverviewTab::Insights` (planet profile bars, ranked ability cards with
  Pop/Elite/Drift badges, color-coded fact badges), an `[Insights]` button next
  to `[Lab]`/`[Bots]`, and a `Top Ability: <name> (<score>/100)` teaser in the
  EVO block. ASCII-only glyphs throughout.

Tests: 164 (new in M18: sim::insights 4, hud insights cache 1, strategy
anti-stall 5-seed 1). `cargo clippy --all-targets -- -D warnings`,
`cargo test --release` and `cargo build --release` all green.

## File Inventory (M6)
```
     6 src/universe/mod.rs
    18 Cargo.toml
    21 src/shaders/shadow.wgsl
    45 src/shaders/halo.wgsl
    51 src/shaders/clouds.wgsl
    54 src/shaders/tonemap.wgsl
    56 src/shaders/bloom.wgsl
    58 src/shaders/entity.wgsl
    82 src/universe/factions.rs
   107 src/render/globe.rs
   109 src/shaders/galaxy.wgsl
   120 src/universe/ai.rs
   133 src/sim/tools.rs
   143 src/render/chunks.rs
   145 src/shaders/background.wgsl
   149 src/sim/economy.rs
   155 src/shaders/voxel.wgsl
   163 src/gpu.rs
   167 src/shaders/globe.wgsl
   193 src/sim/buildings.rs
   196 src/sim/tech.rs
   199 src/voxel/block.rs
   214 src/voxel/raycast.rs
   226 src/render/galaxy.rs
   260 src/sim/pathfinding.rs
   262 src/render/camera.rs
   263 src/universe/ships.rs
   271 src/voxel/mod.rs
   377 src/sim/terraform.rs
   406 src/sim/mod.rs
   408 src/render/hud.rs
   420 src/universe/gen.rs
   453 src/render/entities.rs
   473 src/render/post.rs
   511 src/sim/bot.rs
   570 src/audio/mod.rs
   661 src/voxel/mesher.rs
   683 src/render/pipelines.rs
   716 src/voxel/gen.rs
   817 src/render/mod.rs
  1509 src/main.rs
 11852 total
```
Tests: 108 (new in M6: voxel::raycast 3, sim::terraform 5, camera NDC projection; gen tests re-based on flat strata). Screenshots: ./screenshots/{surface_wide,surface_closeup,sculpted_ramp,underground_slice,core_slice,playtest_surface,playtest_galaxy}.png

## Milestone 23 — HUD Responsiveness and Persistent Quest Progress — DONE

- Move the guided quest ladder into `src/sim/quests.rs`; store the earned-rung
  cursor on `Colony`, advance it during simulation ticks, and serialize it with
  a backward-compatible serde default. Demolition, resource spending, and
  save/load cannot rewind an earned quest.
- Add exact missing-resource/technology and capacity explanations to disabled
  build and recruitment buttons. Manual and Optimal remain the primary controls.
- Add F2 full-screen globe map, preserve F1 cinema mode, and make Escape close
  cinema, full-screen map, overview, evolution lab, and mission-summary windows
  before clearing selection or quitting.

Tests: 207 passing (`cargo test --release`); `cargo clippy --all-targets -- -D warnings` clean.
GPU/runtime modes were not run while the local LLM service was active.

## Starship/Optimal release candidate — DONE

- Baseline `--soak-space --max-ticks 4800 --threads 16` rerun on `77b8f4f`:
  3/16 launches (3658–4689 ticks), 13 timeouts.
- **Reachability & storage consistency** (`src/sim/bot.rs`, `src/ai/strategy.rs`,
  `src/sim/actions.rs`): unified `harvest_node_ready` (tool tier + component-local
  `can_work_from` storage) across bots, deposit execution, strategy starvation
  checks, and pavement rescue.
- **Workforce & bottleneck scheduling** (`src/sim/bot.rs`, `src/ai/strategy.rs`,
  `src/sim/actions.rs`):
  - Added deterministic `EngineeringCrew` per-blueprint caps (up to 2 engineers
    per civil blueprint, 6 per building/starship site) so a single road/cut
    never hijacks the entire mining workforce.
  - Added active space-program & pre-Smelter demand weighting in harvester
    target selection, 24-candidate resource-diverse A* pathfinding, immediate
    2nd ResearchLab after core industry, earlier 2nd ChargingStation at 12+
    bots, and satellite `StoneStorage` / `OreStorage` scaling.
  - Added per-Stone stall tracking (`last_stone_mine_tick`, backward-compatible
    `#[serde(default)]` in `src/sim/save.rs`) and milestone brick-reserve
    protection (`preserve_space_bricks`) for Smelter, Launchpad, and Stages 3–4.
  - Generalized `frontier_expand_fallback`, `free_hill_cut`, and
    `dirt_borrow_tile` to all active harvester components.
- **Refinery balance & planetary solvability** (`src/sim/mod.rs`, `src/voxel/gen.rs`):
  - Protected `IronIngot` from surplus `AetherRefinery` consumption (`AetherCell >= 8
    && IronIngot < 16`) and protected Stage 1+ `Planks` from `Smelter` Wood
    consumption when `IronIngot >= 8`.
  - Added deterministic constructive starter solvability (`ensure_starter_solvability`,
    50/50 seeds × biomes verified: ≥18 Wood, ≥18 Stone, ≥10 IronOre reachable
    from the landing basin, with shoreline expansion on Archipelago).
  - Added physical, deterministic `forest_regrowth_tick` and `quarry_outcrop_tick`
    (zero free resources: bots physically walk, mine, haul, and refine).
- **Final 16-case `--soak-space --max-ticks 4800 --threads 16` (target ≥12/16)**:
  **13/16 LAUNCHED** (VolcanicIron 303 @ 1470, Terran 1337 @ 1561, 99 @ 1592,
  11 @ 1718, 7777 @ 1727, 7 @ 1804, 7797926479904853473 @ 1900, 2026 @ 2212,
  590278744785759813 @ 2517, 1 @ 2722, FrozenAlpine 202 @ 2737, 12221 @ 2916,
  4096 @ 3557); 3 timeouts (Terran 42, Archipelago 101, AetherDesert 404).
- **Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings`
  0 warnings; `cargo test --release` **287 passed, 0 failed** (23 new
  regression tests); `cargo build --release` clean. Pushed to `origin/main`
  (`digidee/aether-worlds`).

## Polish Pass — Fast Tests, Learned AI Retirement, Bridge Reuse & WGSL Shader Upgrades — DONE

- **Test-suite speed & cleanup**: marked `probe_population_trajectory` in
  `src/ai/soak.rs` as `#[ignore]` (still runnable via `-- --ignored`), cutting
  full `cargo test --release` from ~38 min to **63 s**; retired `Learned AI`
  (`src/ai/learner.rs`, `models/aether_ai.json`, and HUD/CLI plumbing) so
  `Manual` and `Optimal` remain crisp.
- **Single-lane bridge reuse & compact-island regrowth**:
  - `road_line_from` (`src/sim/actions.rs`) keeps existing infrastructure at
    cost `1` and prices new water bridges/fills at `16`, funneling routes across
    existing ocean bridges instead of laying parallel mega-bridges.
  - `open_surface_candidate` (`src/sim/mod.rs`) falls back to reachable
    component tiles (`2..=24`, any ramp/road elevation) on compact islands;
    `--soak-space --max-ticks 4800 --threads 16` hits **12/16 launches**
    including **Archipelago 101 @ 3730** and **Terran 42 reaching Stage 2**
    (15/16 Launchpads; fast launches down to 1286 ticks).
- **WGSL graphics upgrades** (`src/shaders/{voxel,entity,background}.wgsl`):
  - Radial cliff-wall sedimentary rock stratification, spherical hemisphere
    ambient (`dot(n, up)`), and restrained top-face specular glint on
    bright/icy/mineral surfaces.
  - Sun-tinted Fresnel rim lighting (`0.16..0.22`) on `.glb` models for crisp
    silhouettes day and night.
  - Golden-hour dawn/dusk sun and horizon-haze warmth calibrated for ACES + bloom.
- **Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings`
  0 warnings; `cargo test --release` **278 passed, 0 failed, 1 ignored (63.36 s)**;
  `cargo build --release` clean. Pushed to `origin/main`.

## Feature Bundle — Optimal Thinking HUD, Living-World Visuals, Dynasty Relics & Frontier Scouting — DONE

- **Optimal Thinking HUD** (`src/ai/strategy.rs`, `src/main.rs`, `src/render/hud.rs`):
  - Added `OptimalDecision { action, reason }` and `decide_filtered_with_reason`
    / `decide_with_reason` across every planner branch (with `decide` kept as a
    thin wrapper).
  - Wired a live wrapped `THINKING: <reason>` readout above the 3-row Action
    Feed in `PlayMode::SimOptimal`, plus concise reason-bearing feed entries.
- **Living-World Visuals & Vignette** (`src/render/entities.rs`, `src/shaders/tonemap.wgsl`):
  - Added phase-based warm furnace pulses on `Smelter`/`AetherRefinery`, soft
    cyan beacon pulses on `ChargingStation`/`ResearchLab`, a bounded 1.35×
    Starship liftoff plume boost, and a subtle cinematic edge vignette in
    `tonemap.wgsl`.
- **Dynasty Relics & Planet History** (`src/sim/mod.rs`, `src/sim/bot.rs`,
  `src/sim/save.rs`, `src/render/hud.rs`):
  - Added `PlanetRecord`, `conquered_biomes`, `planet_history`, and 5 permanent
    per-biome Dynasty Relics (*Verdant Charter*, *Forge Mastery*,
    *Bridgewrights*, *Cryo Cells*, *Astral Resonance*) carried across
    `deploy_to_new_planet` with backward-compatible `#[serde(default)]` save
    fields.
  - Added a top-left `Relics: X/5` tooltip badge and an `OverviewTab::Dynasty`
    tab showing relic unlocks and the launched-planet history table.
- **Frontier Scouting & Global Discovery** (`src/sim/bot.rs`, `src/sim/mod.rs`,
  `src/sim/save.rs`):
  - Added deterministic fog-frontier scouting (`pick_fog_frontier_target`,
    2 scouts at 10–23 bots / 3 at 24+) preferring unexplored cube-sphere faces.
  - Added one-time `+35` science rewards per newly discovered cube-sphere face
    and `+25` science per 10% globe exploration milestone (20%–90%), persisted
    via `#[serde(default)]` snapshot cursors.
- **Final 16-case `--soak-space --max-ticks 4800 --threads 16`**:
  **14/16 LAUNCHED — 5/5 BIOMES LAUNCHING** (VolcanicIron 303 @ 1431,
  Terran 7777 @ 1523, 11 @ 1569, 7 @ 1757, 1 @ 1991, 2026 @ 2091,
  7797926479904853473 @ 2280, 99 @ 2735, FrozenAlpine 202 @ 3074,
  12221 @ 3352, AetherDesert 404 @ 3664, 4096 @ 3891, Archipelago 101 @ 4419,
  590278744785759813 @ 4716); remaining 2 (`42`, `1337`) both built Launchpads
  and reached Stage 2 (16/16 Launchpads).
- **Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings`
  0 warnings; `cargo test --release` **285 passed, 0 failed, 1 ignored (68.00 s)**;
  `cargo build --release` clean. Pushed to `origin/main`.

## Milestone 24 (Overnight Overhaul) — GPU Voxel Ray-Marching, 49k-Tri Blender Assets, Voyage Cutscene & Biome Landmarks — DONE

- **Phase 1 — 15/16 Launch Reliability & Lean Ocean Bridges** (`3368c4b`):
  - Added deep-seam `Block::IronOre` fallback and 24-tick quarry cadence in
    `src/sim/mod.rs`, `+20` parallel-water-bridge penalty in `src/sim/actions.rs`,
    and a 120-road proactive cap in `src/ai/strategy.rs`.
  - Hit **15/16 launches** (all 5/5 biomes launching, Archipelago 101 dropping
    from 339 roads / 4419 ticks to 96 roads / 1962 ticks; Terran 42 @ 1683).
- **Phase 2 — GPU Voxel Ray-Marched Lighting** (`8d1b11b`):
  - Upgraded the `384x64` fog atlas (`src/render/mod.rs`) to `Rg8Unorm`
    (`.r = fog_vis`, `.g = terrain_height`, epoch-synced, zero bind-group churn).
  - Added per-pixel ray-marched voxel soft sun shadows, sky-visibility GI /
    horizon AO, ray-marched ocean cliff/island reflections, drifting cloud
    shadows (`src/shaders/voxel.wgsl`), and `.glb` entity base contact shadows
    (`src/shaders/entity.wgsl`).
- **Phase 3 — Blender 5.3.1 30-Asset Overhaul** (`ba952cb`):
  - Upgraded `tools/blender/generate_assets.py` with beveled/chamfered forms,
    gantries, trusses, pipes, energy rings, foliage clusters, and loader-compatible
    material-space baked shading; regenerated all 30 `.glb` files with Blender
    5.3.1 (**101,422 verts / 49,236 tris**, 3.9x richer detail).
- **Phase 4 — Interplanetary Starship Voyage & Landing Cutscene** (`0647aae`):
  - Added `src/render/voyage.rs` and wired a skippable (`Space`/`Esc`) 3-act
    ~8.5 s voyage cutscene (Act 1 Orbital Ascent -> Act 2 Deep-Space Galaxy
    Transit with departing/destination biome orbs + `starship_s4.glb` on a
    glowing Bezier trajectory -> Act 3 Atmospheric Entry & Touchdown onto the
    new planet's `ColonyCore`).
- **Phase 5 — Signature Biome Landmarks, Scout Map Trails & Discovery Chimes**:
  - Added 6 deterministic biome-matched landmarks per planet (`HeartwoodGrove`,
    `GeothermalVent`, `AncientMonolith`, `CrystallineRidge`, `TidalBeacon`) in
    `src/voxel/{mod,gen}.rs`, fog-gated 3D landmark rendering in
    `src/render/entities.rs`, `+40` one-time discovery science + passive
    `GeothermalVent` (+14) / `HeartwoodGrove` (+6) recharge in `src/sim/`,
    backward-compatible save/load in `src/sim/save.rs`, Scout & Landmark
    overlays on the Globe Map (`src/render/hud.rs`), and `play_discovery_chime`
    (`src/audio/mod.rs`, `src/main.rs`).
- **Final Overnight Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings`
  0 warnings; `cargo test --release` **294 passed, 0 failed, 1 ignored (69.65 s)**;
  `cargo build --release` clean; `--render-test` **30/30 GLB assets loaded, 6/6 PNGs PASS**;
  `--soak-space --max-ticks 4800 --threads 16` **13/16 LAUNCHED (all 5/5 biomes)**
  with Archipelago 101 @ 1903 (84 roads), VolcanicIron 303 @ 1813, Terran 42 @ 1683,
  FrozenAlpine 202 @ 2078, AetherDesert 404 @ 3483. Pushed to `origin/main`.


## Milestone 25 — Real 3D Planet & Galaxy Renderer, Interactive Galaxy Mode & Starship Destination Picker — DONE

- **Real 3D Planet & Star-System Renderer** (`src/render/galaxy.rs`, `src/shaders/galaxy_planet.wgsl`, `src/shaders/orbit_line.wgsl`, `src/shaders/background.wgsl`, `src/render/globe.rs`, `src/render/pipelines.rs`, `src/render/mod.rs`):
  - Upgraded UV sphere geometry to `48×96` and added an instanced `galaxy_planet` WGSL pipeline + `32`-body storage buffer rendering a blazing convective-plasma central star and 7 high-res 3D shaded biome planets (biome continents, Blinn-Phong specular oceans, polar caps, drifting clouds with surface shadows, glowing VolcanicIron lava fissures & AetherDesert crystal basins, colonized night-side city lights, real central-star lighting, and atmospheric Fresnel rim glow).
  - Upgraded `background.wgsl` with crisp pinpoint multi-layer spectral stars and a tilted deep-space spiral galaxy / Milky Way band; added translucent 3D `LineList` orbital rings + selection/current equatorial rings (`orbit_line.wgsl`).
  - Removed the placeholder blocky voxel cubes (`push_voyage_orb`) from `src/render/entities.rs`; Act 2 Starship transit now flies `starship_s4.glb` + its glowing cyan/gold ion exhaust trail across the real 3D star system between the departing and destination planets.
- **Interactive Galaxy Mode & Destination Picker** (`src/main.rs`, `src/render/hud.rs`, `src/render/voyage.rs`):
  - Zoom out past orbit (`DIST_MAX`), press `G`, or click `[Galaxy]` in the top bar to enter 3D Galaxy Mode (`Esc` / `G` / zoom in on current planet / `[Return to Surface]` returns).
  - Click any planet (or select from the System Planets roster) to focus it and inspect a floating **Planet Survey Card** (biome, modifier summary, ocean %, Iron/Crystal richness, hazards, Dynasty Relic name/bonus + unlock status).
  - When Starship Stage 4 is ready (or from the Victory modal), click `[Choose Destination in Galaxy]` and `[Launch & Colonize]` on any candidate world to fly the Starship across the real 3D star system and land on that exact planet, updating colonized status across the Dynasty.
- **Gates**: `cargo clippy --all-targets -- -D warnings` 0 warnings; `cargo test --release` **303 passed, 0 failed, 1 ignored**; `cargo build --release` clean; `--render-test` **8/8 PNGs PASS** including visually verified `screenshots/galaxy_view.png` (mean 0.136, std 0.115) and `screenshots/voyage_transit.png` (mean 0.239, std 0.228). Pushed to `origin/main`.


## Milestone 26 — Multi-Planet Dynasty Logistics, Orbital Dyson Ring, World Switching & 3D Galaxy Labels — DONE

- **Aether Dyson Ring & Multi-Planet Dynasty Sim** (`src/sim/mod.rs`, `src/sim/save.rs`, `src/sim/score.rs`):
  - Added dynasty-wide `dyson_nodes` (`0..=24`, cost `6 IronIngot + 4 AetherCell`, `+5%` global charging speed per node up to `2.20×`, `+150` Civ Score per node), persisted with backward-compatible `#[serde(default)]` in `ColonySnapshot` and carried across deployments & world switches (`Colony::sync_dynasty_from`).
  - Added per-planet Dynasty snapshots (`save_dynasty_planet` / `load_dynasty_planet` under `dynasty/planet_<id>.json`), biome export mappings (`Colony::biome_export_resource`), and periodic off-world freighter supply deliveries (`+2` biome export + `+8` Science per colonized off-world planet every 180 ticks).
- **3D Dyson Collectors, Live Freighters, Trade/Preview Lanes & Floating Labels** (`src/render/galaxy.rs`, `src/render/entities.rs`, `src/render/mod.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Rendered built Dyson collectors as glowing 3D golden-cyan orbital collector modules (`build_galaxy_empire_instances`) orbiting the central star on a tilted golden/blueprint ring, live 3D interplanetary Freighters (`StarshipS4` + HDR ion exhaust trails) flying along cyan-teal dashed 3D Bezier trade lanes between colonized worlds, and a bright gold dashed Launch Trajectory Preview Arc to the selected candidate planet.
  - Added clickable floating 3D screen-space planet labels in Galaxy Mode (`GalaxyCamera::project_to_screen`), the **Aether Dyson Ring** builder card, biome export readouts, and `[Travel to World]` switching on colonized worlds (auto-saving the departing colony before switching or deploying).
  - Also shipped 1x–10x minus/plus speed buttons (`4ce5f71`) and all-4-edge + all-4-corner HUD window resizing (`82e115e`).
- **Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings` 0 warnings; `cargo test --release` **309 passed, 0 failed, 1 ignored**; `cargo build --release` clean; `--render-test` **9/9 PNGs PASS** including visually verified `screenshots/galaxy_empire.png` (mean 0.152, std 0.131). Pushed to `origin/main`.


## Milestone 27 — Planetary Surface Visuals & Living Biome Atmosphere — DONE

- **Biome-Distinct Skies, Fog Mist & Aurora Borealis** (`src/render/post.rs`, `src/render/mod.rs`, `src/shaders/background.wgsl`, `src/shaders/fog.wgsl`):
  - Threaded `theme_id` through `SkyUniforms.params[3]` and `fog_shell` uniforms (`HaloUniforms.params[3]`), giving all 5 biomes distinct pre-ACES daytime skies, lighting harmony, and undiscovered atmospheric mist (smoldering crimson-amber + magma glow on `VolcanicIron`, crisp polar cobalt + shimmering emerald-cyan-violet **Aurora Borealis** curtains on `FrozenAlpine`, warm ochre + astral zenith on `AetherDesert`, radiant tropical azure on `Archipelago`).
- **Ocean Caustics, Animated Bots & Buildings, Mining Laser Beams & Biome Weather** (`src/shaders/voxel.wgsl`, `src/render/entities.rs`):
  - Added dual-wave sunlit ocean caustics shimmer in `voxel.wgsl`, bot hover/walk bob + mining vibration, glowing cyan-gold mining laser beams + impact sparks, rotating holographic rings on `ResearchLab`/`AetherRefinery`/`ChargingStation`, and signature Temperate biome ambiance particles (embers, snow flurries, desert dust/aether motes, sea mist).
- **Visual QA**: Added `screenshots/biome_volcanic.png` (mean 0.379, std 0.144) and `screenshots/biome_alpine_aurora.png` (mean 0.189, std 0.114) to `--render-test` (11/11 PNGs PASS). Pushed (`c30e7d4`).

## Milestone 28 — Deep Bot Evolution, Visual Speciation, Gene Splicing & Hazard Counterplay — DONE

- **Selection Pressure & 2-Parent Gene Splicing** (`src/sim/mod.rs`, `src/sim/save.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Added `SelectionPressure` (`Balanced`/`Speed`/`Mining`/`Hauling`/`Longevity`, backward-compatible `#[serde(default)]`) weighting tournament breeding, plus `Colony::splice_bots` (`6 Planks + 2 IronIngot`) letting players pin 2 champion bots in the Evolution Lab to cross-breed a Gen+1 hybrid with hybrid vigor.
- **Visual Speciation & Planetary Hazard Counterplay** (`src/render/entities.rs`, `src/sim/mod.rs`, `src/sim/bot.rs`):
  - High-trait bots (`>= 1.25`) visibly grow metallic shoulder armor (`strength`), glowing cyan rear speed thrusters (`speed`), and amber-plasma drill heads (`mining_power`).
  - `WorldEra::SolarFlare` boosts `ChargingStation` recharge by `1.40×` while roads shield bots from extra flare drain; `WorldEra::DeepFrost` halves cold drain on roads or within radius 5 of a `GeothermalVent`.
- **Gates**: 0 clippy warnings, new speciation & gene-splicing unit tests passing. Pushed (`2efdc75`).

## Milestone 29 — Tactile God Powers & Multi-Slot Dynasty Save Manager — DONE

- **Tactile God Powers with 3D Shockwave VFX** (`src/sim/mod.rs`, `src/render/entities.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Added 4 Aether-powered, cooldown-gated God Powers (`OverchargeAura`, `TerraformBurst`, `AetherBloom`, `MutationPulse`) cast via bottom-dock selector + surface click, each emitting an expanding 16-segment glowing 3D shockwave ring on the sphere surface.
- **Multi-Slot Dynasty Saves & Seed Loader** (`src/sim/save.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Added 3 named save slots (`slot_1.json`..`slot_3.json`) with live metadata inspection (`SaveSlotSummary`: Planet #, Biome, Day, Bots, Dyson Nodes, Seed) plus a custom `u64` Seed launcher inside the `[Slots]` modal.
- **Final Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings` 0 warnings; `cargo test --release` **316 passed, 0 failed, 1 ignored**; `cargo build --release` clean; `--render-test` **11/11 PNGs PASS**. Pushed to `origin/main`.


## Milestone 30 — Orbital & Surface VFX Overhaul — DONE

- **Orbital Drop Pods** (`src/sim/mod.rs`, `src/sim/save.rs`, `src/render/entities.rs`, `src/main.rs`): off-world freighter deliveries now drop a blazing cyan-gold Orbital Drop Pod with a fiery re-entry plasma tail onto the Launchpad/Core followed by a golden touchdown burst ring (`DropPod`, 48-tick lifetime).
- **Signature 3D God-Power VFX, Blueprint Welding Sparks & Warm Night Windows** (`src/render/entities.rs`, `src/shaders/halo.wgsl`): added cyan lightning spires (`OverchargeAura`), rising golden dust motes (`TerraformBurst`), emerald crystal pillars (`AetherBloom`), twin counter-rotating violet-gold DNA helixes (`MutationPulse`), flickering welding sparks on active blueprints, warm amber night windows on industrial buildings, and a richer bounded sunset/sunrise terminator in `halo.wgsl`.
- **Visual QA**: verified `screenshots/vfx_drop_pod.png` (mean 0.477, std 0.163). Pushed (`5028aec`).

## Milestone 31 — Rival AI Spacefaring Factions & Star-System Diplomacy — DONE

- **Rival Factions & Dyson Race** (`src/render/galaxy.rs`, `src/render/mod.rs`, `src/render/hud.rs`, `src/main.rs`): added `Faction::{Player, Neutral, Solaris, Vesper}` with distinct amber/violet faction orbits, equatorial rings, night-side city lights, toggleable `[Rivals: ON/OFF]`, Dyson Race standings (`You | Sol | Vsp`), `[Sign Trade Pact (4 IronIngot)]` (+6 Sci/cycle + faction trade lanes/freighters), and `[Diplomatic Annex (6 AetherCell)]`. Pushed (`4962dea`).

## Milestone 32 — Colony Automation, Logistics Overlay & Multi-Planet Empire Table — DONE

- **3D Logistics Flow Overlay** (`src/render/entities.rs`, `src/render/mod.rs`, `src/render/hud.rs`, `src/main.rs`): toggled via `L` or `[Flow]` in the top bar; renders cyan/red bot haul flow lines and 16-segment glowing emerald-cyan charger coverage rings around every `ColonyCore`/`CityHub`/`ChargingStation`.
- **One-Click District Stamps & Live Empire Table** (`src/sim/actions.rs`, `src/render/hud.rs`, `src/main.rs`): added `[Outpost]` and `[Refinery Hub]` stamps using real placement rules + a Live Star-System Empire table with one-click `[Travel]` buttons inside Colony Overview's `Dynasty` tab. Pushed (`6d34028`).

## Milestone 33 — Reactive Space & Biome Soundscape, Final Visual QA & Soak Verification — DONE

- **Reactive Audio & New SFX** (`src/audio/mod.rs`, `src/main.rs`): added lock-free `set_space_mode` (ethereal deep-space fifth/octave harmonic pad in Galaxy Mode / Voyage Transit) and `set_biome` (5 biome-tailored surface ambient harmonic profiles), plus 3 new bounded DSP SFX (`GodPowerCast`, `DropPodLand`, `GeneSplice`).
- **Visual QA**: fixed a great-circle radius bug in `build_logistics_overlay` caught via `screenshots/logistics_overlay.png` (mean 0.496, std 0.159).
- **Final Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings` 0 warnings; `cargo test --release` **322 passed, 0 failed, 1 ignored**; `cargo build --release` clean; `--render-test` **13/13 PNGs PASS**; `--soak-space --max-ticks 4800 --threads 16` **14/16 LAUNCHED (5/5 biomes, median 2099.5 ticks)**. Pushed to `origin/main`.


## Milestone 34 — Crisp 3D Lit Planet Fog, Frontier Mineral Exploration & Unified Seamless Zoom — DONE

- **Crisp 3D Lit Planet-Shape Fog Globe** (`src/render/mod.rs`, `src/render/pipelines.rs`, `src/shaders/fog.wgsl`):
  - Fixed `fog_shell` radius from `PLANET_R + 98` (2.4× planet size!) to `PLANET_R + (SEA_LEVEL + 1.0) * LAYER_H` (`69.1`) with `CullMode::Back`, and upgraded `fog.wgsl` into a true 3D sun-lit swirling cloud/mist globe with real day/night terminator, golden sunset band, biome-tinted atmospheric Fresnel rim, and FrozenAlpine polar aurora reflection — so even unexplored planets always read as a crisp round 3D sphere floating in starry space.
- **Regional Mineral Stratification & Early Frontier Scouts** (`src/voxel/gen.rs`, `src/sim/bot.rs`):
  - Removed `Block::AetherCore` from the close starter basin (`AETHER_FRONTIER_DIST = 18` on `PosY`), boosted frontier Aether Crystal & Iron vein scatter across outer continents/cube faces, guaranteed 24 dry frontier Aether Crystals, and unlocked 2 early frontier scouts (`Metallurgy` or `>= 6` bots when 0 crystals discovered).
- **Unified Seamless Surface ↔ Star-System Zoom & Zoom Down to Any Planet** (`src/render/camera.rs`, `src/render/galaxy.rs`, `src/render/mod.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Extended `OrbitCamera` to continuous `16..2400` zoom (`FAR_PLANE = 18000`) with smooth `system_offset` tracking, rendering the live 360° voxel planet at `Vec3::ZERO` intact inside its real 3D orbit alongside the central star, Dyson Ring, freighters, orbital rings, and all 6 other 3D planets in ONE unified render pass — zero scene cut!
  - Click any planet at system altitude to focus it, and scroll IN (or click `[Zoom Down to Surface]`) to descend seamlessly onto ANY planet's live 360° voxel surface (auto-saving colonized worlds) and zoom smoothly back out into the exact same intact star system.
- **Final Gates**: `git diff --check` clean; `cargo clippy --all-targets -- -D warnings` 0 warnings; `cargo test --release` **322 passed, 0 failed, 1 ignored**; `cargo build --release` clean; `--render-test` **14/14 PNGs PASS** (including visually verified `zoom_05_globe_260.png` and `seamless_zoom_900.png`); `--soak-space --max-ticks 4800 --threads 16` **15/16 LAUNCHED (12/12 Terran 100%, 5/5 biomes, median 1760 ticks)**. Pushed to `origin/main`.


## Milestone 35 — Observer Probes, Uncharted Star-System Exploration & Pristine Planet Inspection — DONE

- **Uncharted Star System & Observer Probes** (`src/sim/mod.rs`, `src/render/galaxy.rs`, `src/render/entities.rs`, `src/render/hud.rs`, `src/main.rs`):
  - Only the starting homeworld begins surveyed (`surveyed: true`); all other planets start `UNCHARTED` (`???` Biome/Ocean/Iron/Crystal/Hazards/Export/Relic) and remain shrouded in their 3D cloud-fog globe until scanned.
  - Unlocked **Observer Probes** mid-game (`Tech::Metallurgy` + `Building::ResearchLab`, cost `4 IronIngot + 4 StoneBrick` — well before Starship Stage 4).
  - Clicking **`[Launch Observer Probe]`** or **`[Send Auto-Observer]`** launches a glowing electric-cyan 3D Observer Probe along a dashed telemetry arc across the unified star system (~7 s flight); on arrival, plays `DiscoveryChime`, marks the world surveyed, reveals its full Survey Card & pristine 360° surface, and awards `+25 Science`.
- **Effortless Zoom-In Inspection & Startup UX** (`src/main.rs`, `src/render/hud.rs`, `src/render/galaxy.rs`):
  - Fixed the zoom-in handoff threshold (`dist < 500` with hover-pick fallback) and added lossless homeworld stashing so zooming into any uncolonized planet renders a pristine read-only 360° world with zero bots/buildings; defaulted `rivals_enabled: false` (1-click toggleable) and `follow_ai: false` on startup.
- **Gates**: `cargo clippy --all-targets -- -D warnings` 0 warnings; `render::galaxy` 11/11 + `render::hud` 20/20 passing; `cargo build --release` clean; `--render-test` 14/14 PNGs PASS. Pushed to `origin/main`.


## Milestones 36–39 — Zero-Pop Unified Zoom, Depth-Occluded Fog, Orbital Recon Satellites, Relic Buffs & Live Probe Telemetry — DONE

- **M36 — True Zero-Pop Planet-to-Planet Zoom, Depth-Occluded Fog & Organic Exploration** (`src/render/camera.rs`, `src/render/mod.rs`, `src/render/pipelines.rs`, `src/shaders/fog.wgsl`, `src/shaders/galaxy_planet.wgsl`, `src/render/hud.rs`, `src/voxel/gen.rs`, `src/sim/mod.rs`, `src/sim/bot.rs`, `src/main.rs`):
  - Eliminated every visual switch during continuous planet-to-planet zoom: matched uncharted cloud noise/lighting/Fresnel/radius pixel-for-pixel across `fog.wgsl` and `galaxy_planet.wgsl`, kept the live home colony at `Vec3::ZERO` while orbiting/zooming uncharted planets via `OrbitCamera::look_target()`, synced `selected_planet` on Starship landing, enabled `depth_write_enabled: true` + `fog_atlas` discard on `fog_shell` (zero back-side x-raying), and fixed `GLOBE MAP` minimap scaling to fill resized window width & height.
  - Added **Local Orbital Recon Satellites** (`0..=3` planetary Observer Rockets using `Metallurgy` + `ResearchLab` + `4 IronIngot + 4 StoneBrick`, live 3D polar-orbiting satellites sweeping an 8-tile ground swath across all 6 faces, auto-deployed in Optimal mode), **6-sector compass Frontier Scouts** (`4_500` A* budget), and **outer-face Aether & Iron spread** (30 AetherCore veins across the 5 outer cube-sphere faces).
  - `--soak-space` improved to **16/16 LAUNCHED (12/12 Terran 100%, 5/5 biomes, median 1806.5 ticks)**.
- **M37 — Orbital Recon Scan Footprint VFX, Minimap Orbital Tracks & Discovery Toasts** (`src/render/entities.rs`, `src/render/hud.rs`, `src/sim/mod.rs`, `src/sim/save.rs`, `src/main.rs`):
  - Added rotating 8-segment cyan surface scan rings beneath every orbiting Recon Satellite, 12-segment date-line-safe cyan ground-track trails on `GLOBE MAP`, and animated top-center ASCII discovery toast banners with `DiscoveryChime` audio for newly charted cube-sphere faces and Ancient Landmarks.
- **M38 — Ancient Landmark Expedition Relic Buffs** (`src/sim/mod.rs`, `src/sim/bot.rs`, `src/render/hud.rs`):
  - Each discovered Ancient Biome Landmark across the 6 cube-sphere faces now grants a real **+5% colony-wide bot movement & mining speed buff** (up to +30% at 6/6) with a gold `Relics: X/6` pill and hover breakdown in `GLOBE MAP`.
- **M39 — Live Observer Probe Telemetry, Auto-Survey System & Empire Readout** (`src/render/hud.rs`, `src/render/galaxy.rs`, `src/main.rs`):
  - Added live `ACTIVE PROBES` progress bars & ETAs in Galaxy View's left panel and right-hand Planet Survey Card, an `[Auto-Survey: ON/OFF]` toggle for hands-free system charting, and an `Empire: X Worlds | Surveyed: Y/Z` top-bar readout.


## Refactoring Phases A–C & Next-Level Improvements M40–M44 — DONE

- **Phase A — Performance & Rendering Upgrades** (`f6825dc`):
  - Cached immutable GPU instance/model bind groups once in `Renderer::new()` and reused per-frame scratch vectors (`unified_bodies`, `unified_orbit_vertices`, `packed`).
  - Added `rustc-hash` (`FxHashMap`/`FxHashSet` in hot A* pathfinding) and `rayon` (parallel dirty-chunk greedy remeshing in `mesher.rs`).
  - Added FXAA 3.11 edge anti-aliasing in `tonemap.wgsl` (eliminating shimmering on thin galaxy orbit rings and planet rims) and rotated 9-tap Poisson-disk PCF shadows with slope-scaled bias in `voxel.wgsl`.
- **Phase B — Clean Modular Refactor & Fog Frontier Cache** (`e159314`):
  - Split `src/render/hud.rs` into `src/render/hud/{mod,galaxy,minimap}.rs`, split `src/render/entities.rs` into `src/render/entities/{mod,landmarks,galaxy}.rs`, and extracted `--render-test` into `src/render_test.rs`.
  - Added incremental `fog_frontier_cache` on `Colony`, cutting full `cargo test --release` runtime by **3×** (from 120s down to 40s!).
- **Phase C — Next-Gen Visuals: PBR Specular IBL & Depth-Buffer SSAO** (`0fef155`):
  - Added analytic Cook-Torrance GGX specular + hemisphere sky IBL reflections to `entity.wgsl` and `voxel.wgsl`.
  - Added 8-tap rotated depth-buffer SSAO contact shadows in `tonemap.wgsl` (distance-faded so orbital/galaxy views have zero silhouette haloing).
- **M40 (Imp #1) — Biome Exotic Materials, Freighter Deliveries & 3-Ring Dyson Sphere** (`f0952df`):
  - Added 5 persistent Dynasty Exotic Materials (`Bio-Core`, `Bio-Resin`, `Cryo-Lattice`, `Magma Core`, `Aether Prism`) extracted by refineries and delivered via real 40s interplanetary freighter Drop Pods from off-world colonies.
  - Upgraded the Dyson Sphere to a visible 3-ring 3D cage (12 equatorial + 6 at +52° + 6 at -52°) with tier progression (`Swarm` -> `STELLAR FORGE COMPLETE`) and an exotic-boosted collector discount (`3 Ingot + 2 Aether + 1 Exotic`).
- **M41 (Imp #2) — Net Resource Production Rates & Progressive Build Dock** (`d09dfee`):
  - Added EMA-smoothed `(+X/m)` / `(-X/m)` net production rates beside every top-bar resource, plus a clean progressive-disclosure build dock (hiding tech-locked buildings and pre-Aether God Powers behind a `[+Locked]` toggle).
- **M42 (Imp #3) — 3D Meteor Showers & Ancient Vault God Dilemmas** (`a436211`):
  - Added periodic blazing 3D Meteor Showers (molten core + 4-segment plasma tail + impact shockwave ring) that safely form rich `IronOre` / `AetherCore` craters without overwriting buildings.
  - Added non-blocking interactive 3-choice `ANCIENT VAULT AWAKENED` God Dilemmas on the 1st, 3rd, and 5th landmark discoveries.
- **M43 (Imp #4) — Evolved Bot Silhouettes & Dynamic City Tier Growth** (`5f51ed4`):
  - Added sleek cyan winglets & moving slipstream trails for fast couriers (`speed >= 1.20`), golden armor & plasma-drill tips for heavy excavators (`mining_power >= 1.20`), golden crowns for Gen-5+ champions, Town streetlamp pylons (`6+` local buildings), and glowing Metropolis spires with counter-rotating halos (`12+` local buildings).
- **M44 (Imp #5) — Surface Micro-Detail, Shoreline Surf Foam & Night Urban Glow** (`src/shaders/voxel.wgsl`):
  - Added radial cliff strata banding, organic flat-top micro-dapple, animated lapping coastal surf-foam ribbons, and subtle warm golden/cyan night-hemisphere urban shimmer.


## Milestones 45–59 — Endgame Expansion, HUD Overhaul, Game Feel, Living Atmosphere & Visual Polish — DONE

- **Anti-Stall Hardening & HUD Layout Overhaul** (`5e559df`, `d4fa2a5`, `be4444a`, `963cebb`):
  - Added overseas Drop-Pod Pioneer Deployment in `migration_tick`, deep-crust AetherCore fissure fallback, periodic dead-blueprint pruning, and Recon surplus guards -> **16/16 `--soak-space` (100% pass rate)**.
  - Rebuilt HUD window docking & ergonomics: `BOT ROSTER` anchored on the left beneath `CITIES`, `GLOBE MAP` auto-resizing to full custom window width/height, `12px` all-edge resize handles with cyan hover glow + OS cursor icons, custom window rect persistence across OS resizes, strict non-overlap on drags, pre-launch `PLANET MASTERY` modal, and direct click-to-target/click-to-launch in Galaxy View.
- **M45 — Star-System Persistence, 3D Aether Warp Gate & Interstellar Sector Jump** (`acaf0b2`):
  - Added `.galaxy.json` sidecar persistence across quick-save & Slots 1–3, a 16-segment violet-cyan 3D Aether Warp Gate megastructure, and Sector Jump (`Sector #1 -> #2 -> #3...`, `+15%` Sector Legacy bonus per sector).
- **M46 — Hovering Aether Engineer Drones & Hazard Shield Domes** (`2c3ae11`):
  - Added up to 4 hovering Aether Engineer Drones (`4 IronIngot + 2 AetherCell`) that glide over water/cliffs to construct distant blueprints, plus glowing geodesic Aether Shield Domes over hubs/chargers during `SolarFlare` & `DeepFrost`.
- **M47 — Evolution Lab 2.0 Custom Strain Renaming, Pinning & Dynasty Lineage Timeline** (`8d7f4e3`):
  - Added persistent ASCII custom strain names (`custom_strain_names`), Evolution Lab `[Pin]`/`[Rename]` tools, pulsing magenta highlights on `GLOBE MAP`, and a Dynasty Lineage Timeline.
- **M48 — Game Feel, Camera Juice, F12 Photo Mode & Altitude-Reactive Soundscape** (`e15c84f`):
  - Added smooth logarithmic mouse-wheel zoom inertia (`zoom_impulse`), HUD scroll-wheel forwarding for `egui`, damped camera shake on Starship liftoff / meteor impacts / God Powers, clean HUD-free `F12` PNG photo capture (`capture_clean_png` with 256-byte row alignment), altitude-reactive DSP ambience, and `DysonChime` + `VaultAwaken` stingers.
- **M49 — Hover Drone Autonomy, 3D Pinned-Strain Halos & Minimap Drone Telemetry** (`7c28d6b`):
  - Added surplus-guarded Optimal Hover Drone auto-deployment, pulsing 3D magenta-cyan halos + overhead diamonds above pinned-strain bots, and Hover Drone icons + blueprint tethers on `GLOBE MAP`.
- **M50 — Cinematic Sky Scattering, Star-System Solar Corona & Volcanic Night Haze** (`830269e`):
  - Added drifting procedural sky cirrus clouds, enhanced Rayleigh twilight scattering, volcanic night horizon glow (`background.wgsl`), animated solar corona prominences/flares, and golden planetary terminator glow (`galaxy_planet.wgsl`).
- **M51 — Colony Telemetry History Graphs & Prestige Badges** (`e29c095`):
  - Extended `ScoreHistory` with rolling 240-sample `population`, `explored %`, `technology`, and `industry` histories, added a modular `Telemetry` tab (`src/render/hud/telemetry.rs`) with 2x2 interactive hover-crosshair charts, and added `Sector Legacy` & `Dyson Swarm` prestige badges to `CIV SCORE`.
- **M52 — Age V Rotating Orbital Space Station Ring & Milestone Aether Fireworks** (`8322a61`):
  - Added a rotating 3D toroidal Orbital Space Station unlocked with `OrbitalRocketry` and ascending/blooming 3D Aether Fireworks on tech unlocks, landmark discoveries, and Starship Stage 4 completion.
- **M53 — Deep-Space Asteroid Belt, Interplanetary Trade Relay Buoys, Planetary Moonlets & `spark_rand` Fix** (`b0d701e`):
  - Added 72 deterministic tumbling asteroids in a planet-cleared orbital belt, sequentially pulsing cyan-gold trade relay buoys between colonized worlds, and orbiting moonlets on surveyed worlds.
  - Fixed a longstanding `u64 -> u32` cast bug in `spark_rand` that restored era weather particles (snow/rain/petals/embers), blueprint welding sparks, mining sparks, and exact asteroid belt bounds.
- **M54 — Climate Harmony God Power & `F9` / `[Reset HUD]` Layout Recovery** (`493fa31`):
  - Added 5th God Power `ClimateHarmony` (calms hazards into `BloomRain`, restores bot energy, emits emerald-aqua sky wave VFX) and `F9` / `[Reset HUD]` one-click recovery for non-overlapping default HUD docking.
- **M55 — Code-Health Modularity Refactor** (`2004310`):
  - Extracted 1,465 lines of Colony Overview tabs cleanly into `src/render/hud/overview.rs`.
- **M56 — Ancient Landmark Lore Cards & Interactive Minimap Hover Tooltips** (`f8533b4`):
  - Added `LandmarkKind::display_name` & atmospheric lore cards + Relic bonus readouts in Tile Inspector (strictly discovered-only) and prioritized hover tooltips + click-to-inspect for landmarks, cities, hover drones, and bots on `GLOBE MAP`.
- **M57 — Persistent Empire Achievements & Dynasty Trophy Hall** (`31a2d4b`):
  - Added 12 persistent achievements (`achievements_mask`) with celebratory unlock toasts/fireworks and a 2-column Trophy Hall inside `Colony Overview -> Dynasty`.
- **M58 — Illuminated Viaduct Bridge Lanterns, Awake Bot Headlamps & Landmark Directory** (`38dd9c7`):
  - Added glowing cyan viaduct bridge bollards, warm-white roving headlamps on awake bots for night-side colonies, and a discovered-only `ANCIENT LANDMARKS (X/6)` directory with `[Fly To]` in `Cities & World`.
- **M59 — Planetary Camera Bookmarks & Building Quick-Focus Tour** (`6e56aa3`):
  - Added 4 planetary camera bookmarks (`F5..F8` / `Shift+F5..F8` + clickable `[1]..[4]` pills in `CITIES`) and cycling `[Focus]` buttons for built discovered structures in `Colony Overview -> Buildings`.
- **M60 Verification Gates**:
  - `cargo clippy --all-targets -- -D warnings`: **0 warnings**
  - `cargo test --release`: **359 passed, 0 failed, 1 ignored** (41.3s)
  - `--render-test`: **14/14 PNGs PASS** (visually verified)
  - `--soak-space`: **16/16 LAUNCHED (12/12 Terran 100%, 5/5 biomes, median 1,653.0 ticks)**

## Milestones 61–64 — Champion Clone Vat, Actionable Alerts, City Renaming & Galaxy Roster Polish — DONE

- **M61 — Hall of Fame Champion Clone Vat** (`3776cf6`):
  - Added `Colony::revive_champion` (`2 AetherCell`) to spawn Gen+1 elite clones directly from the Hall of Fame `gene_pool`, with visual trait bars (`Spd`/`Min`/`Str`/`Cap`) and `[Revive (2 Aether)]` controls in `Bots & Evolution`.
- **M62 — Smart Top-Bar Alert Pill & 3D Holographic Galaxy Target-Lock Reticle** (`52b4070`):
  - Added a single priority-ordered actionable top-bar alert pill (`[! Vault Ready]` -> `[! Starship Ready]` -> `[! Warp Gate Ready]` -> `[+ Dyson Node Ready]`) and a tangential counter-rotating cyan-gold 3D target-lock bracket ring around selected planets in Galaxy View and unified zoom.
- **M63 — Custom City Renaming & Top-Bar Era Forecast Tooltip** (`9ce3252`):
  - Added persistent ASCII custom city renaming (`Colony::rename_city`, inline `[Rename]/[Save]/[Cancel]` in `Cities & World`, saved in `save.rs`) and an interactive top-bar Era tooltip showing elapsed %, Next Era forecast, effect summary, and Harmony tip during harsh weather.
- **M64 — Galaxy Roster Filters, Inline `[Probe]` Quick-Launch & `[ / ]` Planet Cycling**:
  - Added `[All] [Col] [Srv] [Unc]` planet filters, colonized exploration percentages, inline 1-click `[Probe]` launch buttons on uncharted worlds in Galaxy View, and `[` / `]` keyboard planet cycling synced to camera & target-lock reticle.
  - Final gates: `cargo clippy --all-targets -- -D warnings` (0 warnings), `cargo build --release` (ok), `--render-test` (14/14 PNGs PASS), **366 unit tests passing**.

## Deep Mining & Planetary Core Tunnels (Phases 1–5) + Overnight Polish, Megastructures, Rivals, Perf & AI Training (`feat/deep-mining-and-core-tunnels`) — DONE

- **Deep Mining Phases 1–5** (`169ab49`..`2026-12-26`):
  - **Phase 1**: 6-layer deterministic `UndergroundStrata` (`D1..D6`), `DeepMineral` (`Titanium`, `Quartz`, `Uranium`) stockpile & biome distributions, and `Colony::mine_underground`.
  - **Phase 2**: `Building::MineShaft` vertical elevators, `BotKind::DeepMiner`, `Bot.depth` + `DigOrder` persistence (`#[serde(default)]`), 3D `(TileCoord, u8)` A* pathfinding, weather-proof subterranean immunity (`SolarFlare`/`DeepFrost`), and deep hauling loop.
  - **Phase 3**: `CutawayMode::{Off, MantleCutaway, CoreXRay}`, glowing molten planetary core sphere, underground cavern/lantern/shaft/core-tunnel rendering, and `Tool::DigDeep [7]`.
  - **Phase 4**: `Tech::DeepCoreBoring`, Tier-4 `AetherBore`, `CoreTunnel` planetary core expressway linking distant `MineShaft`s through the planet center, and `Tool::CoreBore [8]`.
  - **Phase 5**: Deep-mineral Starship boosters (`Titanium` 50% Ingot discount, `Quartz` +15% Lab science & 50% Brick/Plank discount, `Uranium` 35% Starship assembly precharge), `OptimalAgent` deep-mining & core-express integration.
- **Solid Planet Density, Camera Stability & Performance Overhaul** (`d2df577`, `5287408`, `5366d09`, `a670e19`, `a50874f`):
  - Replaced hollow surface shell with solid 2-layer dense planet rendering (`planet_backing_bg` no-discard + flush sea-level `fog_shell_bg`), eliminating see-through starfields and Alpine floating-slab artifacts.
  - Reused per-tick `PlanningKnowledge` with `planning_knowledge_sig()`, sparse `KnowledgeNav`, and `fog_epoch`-gated `ChunkCache::sync_known_with_epoch` -> cut `--soak-space` wall-clock time from **99.87s -> 5.85s (17.1x faster!)**.
  - Halved `fog.wgsl` FBM octaves (5+5 -> 3+2 renormalized), cached undiscovered-tile scan & 48 KiB fog atlas buffer, single-pass `FxHashSet` entity building (`0.149 ms` avg for 60 bots + 40 buildings), and zero-alloc HUD/minimap reads.
  - Added live FPS badge (`Cur | Avg | Hi | Lo`, 240-frame rolling window) + click-to-toggle `PERF MONITOR` floating panel with per-stage `Sim / Entities / HUD / Render` bars, hotspot detector, and sparkline.
  - Fixed Galaxy View antipodal camera inversion via `OrbitCamera::slerp_focus_toward` + automatic `+Y` upright leveling at `dist >= GALAXY_ALTITUDE` + continuous LMB/WASD globe turning up to Galaxy altitude.
- **Visuals, 3D Blender Assets & Subterranean Audio (Option 1)** (`88b5a00`, `899d85f`, `24906f8`):
  - Added 6-layer stepped voxel strata cross-sections along cutaway rims with biome tinting & ore veins plus front-culled concave subterranean interior bowl (`cutaway_mantle_mines.png`, `cutaway_core_xray.png`).
  - Generated 7 new sculpted Blender 5.3 `.glb` models (`tools/blender/generate_deep_and_landmarks.py`): `bot_deep_miner.glb`, `mine_shaft.glb`, and all 5 Biome Landmarks -> **37/37 Blender `.glb` assets loaded** (152,680 verts / 72,916 tris), verified in `deep_mining_landmarks_closeup.png` (`17/17` PNGs).
  - Added procedural DSP audio cues (`Sfx::DeepDrill`, `Sfx::ShaftLift`, `Sfx::CoreBoreSurge`, `Sfx::CutawaySweep`) and `Scene::Underground` cutaway ambience.
- **Orbital Megastructures & Active Rival Diplomacy (Option 2)** (`699e905`, `f0eeff6`, `d4b7dc9`):
  - Added `OrbitalElevator` (2x freighter imports + 3D tether/climbers), `PlanetaryShield` (halves SolarFlare/DeepFrost drain + intercepts meteors for bonus ore + 3D geodesic orbital rings), and `AetherAccelerator` (+50% science + 25% Dyson discount + 3D particle-accelerator torus), with dynasty persistence, Overview build UI, and biome-specialized Deep Mineral freighter exports.
  - Added active rival planet expansion (`Solaris` & `Vesper`, always leaving >=2 neutral worlds), rotating expiring `RivalBounty` diplomatic trade contracts awarding deep minerals + science, Galaxy HUD bounty card, and 3D 12-segment faction patrol rings + orbiting corvettes (`galaxy_empire.png`).
- **Procedural Caverns, Subterranean Auras & `--soak-deep` (Option 3)** (`89d572e`, `571a44a`):
  - Added deterministic `NaturalCavern` (`Hollow`, `CrystalGrotto`, `MagmaPocket`) at `D2..D5` with automatic neighbor breach excavation, lantern illumination, deep-mineral/crystal treasure bonuses, glowing cutaway chamber visuals, `+18` energy/tick shaft & magma recharge aura, 3D hover ghosts for `Tool::DigDeep`/`Tool::CoreBore`, and `--soak-deep` multi-biome telemetry harness.
- **HUD ASCII Audit, Save Fuzzing & Optimal AI Training (Options 4–5)** (`cb3dc1a`, `c3b2246`, `6113f9c`, `a0cf14b`, `cf3a697`, `8eab824`, `1d84620`, `ba4586b`, `ebf0a1d`):
  - Scrubbed all legacy non-ASCII UI strings (**0 non-ASCII lines across `src/render/hud/`**) and added full-stack + legacy-field-stripping save/load fuzz tests.
  - Fixed critical sim/AI bottlenecks across 20+ controlled A/B & coordinate-descent iterations:
    - Pruned energetically unreachable unpaid earthwork blueprints (`blueprint_idle_ticks >= 240`) and added cross-cube-face-seam severe-famine Stone/Iron/Wood outcrop & regrowth rescue (`t = 144/168`, ahead of `preserve_space_bricks`'s `180`-tick window).
    - Fixed `bot_spawn_tile_near` walkable-component check (eliminated cliff birth-marooning bug that stranded newborn bots on elevated ring-2 ledges).
    - Eliminated `CityHub` no-discovered-site infinite AI no-op loop (`has_city_site`), protected Starship `IronIngot`s in `AetherRefinery`, guarded Chargers #3..#6 from cannibalizing Launchpad/Stage 3 Bricks, reserved Bricks for Charger #1 & Lab #1 ahead of Smelter, and added surplus-gated midgame `MineShaft` + free `QueueDeepDig` + organic `DeepMiner` niche hatching.
    - Prefer land-linked (`+12`) and compact-highway (`+12`) `CityHub` sites, and applied coordinate-descent-converged parameters (`prebank_sci=420`, `min_bricks_early=2`, `brick_floor=2`).
  - **Final Verified Gates (`ebf0a1d`)**:
    - `cargo clippy --all-targets -- -D warnings`: **0 warnings**
    - `cargo test --release`: **412 passed, 0 failed, 1 ignored** (`4.70s`)
    - `--render-test`: **17/17 PNGs PASS**, **37/37 Blender `.glb` assets**
    - `--soak-space` (16 seeds): **16/16 (100%)**, `min=1407`, `median=1781.5`, `mean=1859.4`, `p90=2290`, `max=2419` (`5.85s`, down from `99.87s` / `max=5718`)
    - `--soak-space --seeds 60` (64 seeds): **64/64 (100%)**, `min=1244`, `median=1762.0`, `mean=1896.3`, `p90=2489`, `max=4133` (vs baseline `63/64`, `mean=2300.6`, `p90=3394`, `max=10596 + TIMEOUT`)
    - `--soak-space --seeds 124` (128 seeds): **128/128 (100%)**, `min=1163`, `median=1738.5`, `mean=1868.2`, `p90=2566`, `max=4133` (`39.7s`)
    - `--soak-space --seeds 252` (256 seeds, 128 unseen holdout): **256/256 (100%)**, `min=1163`, `median=1726.5`, `mean=1888.2`, `p90=2682`, `max=5686` (`75.3s`)
    - `--soak-space --seeds 508` (512-world stress gauntlet): **512/512 (100%)**, `min=1093`, `median=1752.5`, `mean=1970.0`, `p90=2705`, `max=10605` (`156.7s`, 99.0% <= 4,301 ticks)
    - `--soak-deep --seeds 10` (50 multi-biome worlds across all 5 biomes): **50/50 (100%)**, `median=1691.5`, `mean=1843.0` (`18.6s`)
