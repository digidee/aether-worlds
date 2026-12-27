# Aether Worlds

**A 3-scale sci-fi god game, 360° voxel-planet colony builder, and evolutionary sandbox**: written in native Rust with `wgpu` (Vulkan).

Guide an autonomous colony of evolving robots across a **360° voxel cube-sphere planet**, uncover ancient relics, launch observer probes into an uncharted **live 3D star system**, and expand into a multi-world empire with a **3-ring Dyson Sphere** and **Aether Warp Gate**.

Play completely hands-off in **Optimal** mode — watching your bots plan highways, bridges, cities, hover drones, and starships on their own — or step in anytime with terrain sculpting, God Powers, and custom city layouts in **Manual** mode.

![3D Star System & Dyson Empire](docs/img/galaxy.png)

| Surface Colony | Stratified Mantle Cutaway | Core X-Ray & Express Tunnels |
|---|---|---|
| ![Surface Colony](docs/img/surface.png) | ![Stratified Mantle Cutaway](docs/img/cutaway_mantle.png) | ![Core X-Ray & Express Tunnels](docs/img/cutaway_core_xray.png) |

| Deep Mining & 3D Landmarks | Alpine Aurora Night | Seamless Star-System Zoom |
|---|---|---|
| ![Deep Mining & Landmarks](docs/img/deep_mining_landmarks.png) | ![Alpine Aurora Night](docs/img/alpine_aurora.png) | ![Seamless Zoom](docs/img/globe.png) |

---

## How the Game Plays (Quick Start)

1. **Bootstrap the Colony (Ages I–IV)**
   - You start with a **Colony Core** and 4 pioneer bots on a fog-shrouded 360° voxel world.
   - Bots harvest **Wood, Stone, Iron Ore, and Aether Crystals**, refine them into **Planks, Bricks, Iron Ingots, and Aether Cells**, build paved highways and elevated viaduct bridges over water, and expand into satellite cities.
   - Research unlocks higher tool tiers, **Hover Engineer Drones** that fly across oceans and cliffs to build distant blueprints, and an **Age V Orbital Space Station** above your planet.
2. **Watch Your Bots Evolve**
   - Every bot carries real **genetics** (`Speed`, `Mining`, `Strength`, `Carry Cap`, `Longevity`, `Road Affinity`).
   - Top performers breed stronger generations and visibly evolve in 3D (winglets + slipstream trails for fast couriers, golden armor + plasma drills for heavy excavators, golden crowns for Gen-5+ champions).
   - Open **Colony Overview (`Tab`) → Bots & Evolution** to pin strains (highlighting them in 3D and on `GLOBE MAP`), rename lineages, splice parents, or revive retired champions from the **Hall of Fame Clone Vat**.
3. **Descend into Subterranean Strata & Planetary Core Tunnels**
   - Sink a **Mine Shaft** elevator (`MineShaft`) and deploy **Deep Miners** (`BotKind::DeepMiner`) using `DigDeep [7]` to excavate 6 stratified underground layers (`D1..D6`) shielded from surface storms (`SolarFlare`/`DeepFrost`).
   - Breach procedural **Natural Caverns**, **Crystal Grottos**, and **Magma Pockets** (which radiate subterranean recharge auras) to harvest **Quartz** (+15% lab science & Starship Brick discounts), **Titanium** (Starship Ingot discounts), and **Uranium** (35% Starship precharge).
   - Toggle **Cutaway** (`Off -> Mantle Cutaway -> Core X-Ray`) to slice open a solid 6-layer voxel cross-section of the planet, and unlock **Deep Core Boring** (`CoreBore [8]`) to drill glowing **Planetary Core Express Tunnels** connecting antipodal cities straight through the molten core.
4. **Explore the Planet & Weather the Eras**
   - Frontier scouts and local **Orbital Recon Satellites** (`[Observer X/3]` on `GLOBE MAP`) chart continents and oceans.
   - Each planet hides **6 Ancient Landmarks** (rendered as custom sculpted Blender 3D models): discovering them awards Science, triggers interactive **Ancient Vault** dilemmas, and grants a permanent **+5% speed & mining Relic bonus** per landmark (up to +30%).
   - Dynamic weather eras (**Temperate**, **Bloom Rain**, **Solar Flare**, **Deep Frost**) reshape colony strategy — harsh eras activate geodesic **Aether Shield Domes** over hubs, and occasional **Meteor Showers** drop rich ore craters.
5. **Conquer the 3D Star System (Age V+)**
   - Zoom seamlessly out from street level into the **3D star system** (zero scene cuts!) and launch **Observer Probes** to chart uncharted worlds before your Starship is even built.
   - Construct deep-mineral **Orbital Megastructures** (`Orbital Elevator`, `Planetary Shield`, and `Aether Accelerator`) visible in 3D orbit above your world, compete or trade with actively expanding **Rival Factions** (`Solaris` & `Vesper`) via rotating **Trade Bounties**, and watch faction patrol corvettes orbit rival worlds.
   - Once your **Launchpad** and **4-stage Colony Starship** are ready, pick a target planet in Galaxy View and watch your champion crew fly across the system to colonize a new biome, exchange **Biome Exotics** & **Deep Minerals** via 3D **Drop Pod** freighters, construct a **24-node 3-ring Dyson Sphere**, and build the **Aether Warp Gate** to jump into deeper Sectors (`+15%` stacking **Sector Legacy** bonus per sector).

> **Tip for your first 5 minutes:** Leave **Optimal** mode enabled at `2x–4x` speed while exploring the globe, inspecting bots and landmarks, and watching your first Sawmill → Stonecutter → Smelter → Research Lab chain come online. Cast a **God Power** from the bottom dock, drop a Rally Banner on `GLOBE MAP`, or zoom out to launch your first **Observer Probe**.

---

## Key Features

- **Seamless 3-Scale 3D Engine**: One continuous mouse-wheel zoom chain from voxel micro-detail to planetary orbit to a live 3D star system with a central blazing star, tumbling asteroid belt, orbiting moonlets, and trade relay lanes — zero loading screens or hard cuts.
- **5 Distinct Biomes**: `Terran`, `Archipelago`, `FrozenAlpine`, `VolcanicIron`, and `AetherDesert`, each with tailored terrain generation, skies, biome exotics, and Dynasty Relics.
- **Next-Gen Rendering**: Cook-Torrance GGX PBR specular + hemisphere IBL, 9-tap rotated Poisson-disk PCF shadows, depth-buffer SSAO contact shadows, HDR bloom + ACES tonemapping, FXAA 3.11, procedural sky cirrus + twilight scattering, shoreline surf foam, night bot headlamps, viaduct bridge lanterns, and milestone Aether fireworks.
- **Deep Mining, Solid Voxel Cutaway & Core Express Tunnels**: 6 stratified underground layers (`D1..D6`), vertical `MineShaft` elevators, 3D `(TileCoord, depth)` pathfinding, procedural Caverns / Crystal Grottos / Magma Pockets, weather-immune `DeepMiner` bots, stratified voxel cross-section cutaway + glowing planetary core X-Ray view, and straight-through **Core Express Tunnels**.
- **Orbital Megastructures & Living Star System**: Constructible 3D `Orbital Elevator` (2x freighter imports), `Planetary Shield` (halves harsh era drain & intercepts meteors), and `Aether Accelerator` (+50% science & 25% Dyson discount), plus actively expanding **Solaris** & **Vesper** rival factions with 3D patrol corvettes and rotating **Trade Bounties**.
- **Live FPS & Frame-Time Profiler HUD**: Top-bar live FPS badge (`Cur | Avg | Hi | Lo` over a 240-frame rolling window) and click-to-toggle `PERF MONITOR` floating panel with per-stage `Sim / Entities / HUD / Render` millisecond breakdown bars, hotspot detector, and sparkline.
- **5 Tactile God Powers**: `Overcharge`, `Terraform`, `Aether Bloom`, `Mutate`, and `Climate Harmony` (calms harsh weather into `Bloom Rain` and energizes bots), each with signature 3D shockwave VFX.
- **Full Star-System Persistence & Progression**: Quick-save + 3 metadata-rich Save Slots (including `.galaxy.json` system sidecars), 12 persistent **Empire Achievements** in the Dynasty Trophy Hall, custom city & strain renaming, and a 2×2 interactive **Telemetry** history graphs tab.
- **Procedural Spatial DSP Audio**: Pure-Rust `cpal` synth engine with altitude-reactive ambience, biome soundscapes, tactile work cues, Starship liftoff roar, and musical stingers (zero external audio files).
- **Flexible Non-Overlapping HUD**: All-edge resizable panels with OS resize cursors, persistent custom layouts across window resizes, interactive `GLOBE MAP` hover tooltips & click-to-inspect, camera bookmarks, and `F9` / `[Reset HUD]` recovery.

---

## Controls

| Input | Action |
|---|---|
| `LMB` drag / click | Turn 360° globe / inspect tile, bot, building, or landmark (or sculpt with active tool) |
| `RMB` drag | Orbit camera (on `GLOBE MAP`: place/clear Rally Banner) |
| `WASD` | Glide smoothly along the planet surface |
| Mouse wheel | Continuous zoom (`surface ↔ orbit ↔ 3D star system`, or scroll HUD panels) |
| `1`–`8` | Tools: Inspect, Cut, Fill, Tunnel, Demolish, Highway, DigDeep, CoreBore |
| `Numpad 1`–`4` / `-` `+` | Simulation speed presets (`1x`/`2x`/`4x`/`10x`) & step down/up (`0.1x` slow-mo through `100x`, or top-bar `|| /10 - 1x + x10`) |
| `U` | Cycle **Cutaway** mode (`Off -> Mantle Cutaway -> Core X-Ray`) |
| `G` | Toggle **Galaxy View** (`[` / `]` cycles planets in orbit order) |
| `Tab` | Open **Colony Overview** (Buildings, Tech, Evolution, Telemetry Graphs, Achievements & Dynasty) |
| `H` | Fly home to your capital |
| `L` | Toggle 3D Logistics & Charger coverage overlay |
| `Shift+F5`–`F8` / `F5`–`F8` | Save / recall 4 planetary camera bookmarks (or click `[1]`–`[4]` in `CITIES`) |
| `F1` / `F12` | Cinema mode (hide HUD) / Save clean HUD-free PNG photo (`screenshots/photo_*.png`) |
| `F2` | Full-screen **Globe Map** (`Esc` returns) |
| `F9` | Reset HUD window layout (`[Reset HUD]`) |
| `M` / `Esc` | Mute audio / Close open dialogs |

---

## Tech Stack

| Area | Crate / Tech |
|---|---|
| Language | Rust (edition 2024) |
| GPU | `wgpu` 30 (Vulkan), custom WGSL shaders |
| Math & Parallelism | `glam` 0.34, `rayon`, `rustc-hash` |
| UI | `egui` 0.38 (`egui-wgpu`), `winit` 0.30 |
| Audio | `cpal` (pure-Rust procedural DSP) |
| 3D Assets | 37 glTF `.glb` models generated via Blender (`tools/blender/generate_assets.py` & `generate_deep_and_landmarks.py`) |

---

## Building & Running

Requires a recent stable Rust toolchain and a Vulkan-capable GPU.

```bash
cargo build --release
cargo run --release
```

### Command-Line Modes

| Flag | Purpose | GPU? |
|---|---|---|
| *(none)* | Launch the game | Yes |
| `--render-test` | Headless offscreen render verification (17 PNGs across zoom levels, cutaway/core X-ray, landmarks, biomes & galaxy views) | Yes (headless) |
| `--playtest` | Scripted end-to-end smoke test writing `screenshots/playtest_*.png` | Yes (headless) |
| `--soak-space [--seeds <N> \| --seed <u64> --theme <name>]` | Parallel CPU-only soak of the Optimal agent across 16+ seeds & all 5 biomes up to Starship liftoff | **No** |
| `--soak-deep [--seeds <N>]` | Parallel CPU-only multi-biome deep-mining & Starship stress harness across all 5 biomes | **No** |

### Quality Gates

```bash
cargo clippy --all-targets -- -D warnings
cargo test --release
./target/release/aether-worlds --render-test
./target/release/aether-worlds --soak-space
./target/release/aether-worlds --soak-deep
```

Latest verified status: **0 clippy warnings**, **412 unit tests**, **37/37 Blender `.glb` assets**, **17/17 `--render-test` PNGs**, **512/512 `--soak-space` launches (100% pass rate across 512 worlds, min 1,093, median 1,752.5, mean 1,970.0 ticks)**, and **50/50 `--soak-deep` multi-biome launches (100% across all 5 biomes, median 1,691.5, mean 1,843.0 ticks)**.

---

## Project Layout

```text
src/
  main.rs              app loop, input, CLI modes, playtest harness
  render_test.rs       headless 17-frame GPU verification suite
  gpu.rs               wgpu device & discrete GPU selection
  voxel/               cube-sphere blocks, world/landmark gen, parallel greedy mesher, raycasting
  sim/                 colony sim: bots & genetics, buildings, economy, tech, A* pathfinding,
                       terraform, engineering actions, telemetry score, insights, save/load
  ai/                  Optimal strategy agent & parallel CPU soak harness
  render/
    mod.rs             unified surface/orbit/star-system renderer & F12 photo capture
    camera.rs          spherical parallel-transport camera with zoom inertia & shake
    galaxy.rs          3D star system, observer probes, Dyson Sphere, rivals & freighters
    entities/          procedural + .glb bots, buildings, landmarks, drones, asteroid belt, VFX
    hud/               modular egui HUD (mod, overview, minimap, galaxy, telemetry)
    post.rs            HDR bloom, SSAO, FXAA 3.11 & ACES tonemapping
  audio/               procedural cpal spatial DSP engine
  shaders/             WGSL shaders (voxel, entity, fog, galaxy_planet, background, tonemap, etc.)
assets/models/         37 generated .glb assets
tools/blender/         procedural Blender asset generators
```

## Development Notes

- Full milestone history: [`PROGRESS.md`](PROGRESS.md)
- AI & space-program tuning log: [`overnight_optimization_log.md`](overnight_optimization_log.md)
- All HUD text is strictly ASCII by convention.

## Status

Active personal project. Not yet licensed for redistribution.
