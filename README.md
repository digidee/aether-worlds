# Aether Worlds

**A 360° voxel-sphere planet colony builder, civil-engineering puzzle, and evolutionary sandbox god-game**: written in native Rust with `wgpu` (Vulkan).

Land a colony core on a procedurally generated voxel planet. Sculpt the terrain by cutting, filling and tunnelling, and lay out roads, ramps and highways across continents. Build the production chain from Wood to Planks, Bricks, Ingots and Aether. Then watch your autonomous, evolving bot workforce carry the civilization from first sawmill to a Starship liftoff.

![Surface view](docs/img/surface.png)

| Globe | Colony Overview |
|---|---|
| ![Globe](docs/img/globe.png) | ![Overview](docs/img/overview.png) |

## Features

- **True spherical voxel planets**: a cube-sphere world with strata, ores, oceans, forests and Aether crystal spires. One mouse-wheel zoom chain runs from close surface view to orbit to the galaxy.
- **Civil engineering**: Cut, Fill, Tunnel, Demolish and Highway tools with 1x1 / 3x3 brushes. Roads respect slope and elevation, using Ramps, Cuts, Fills and Tunnels, and bots pay real travel and energy costs.
- **Production economy**: storages, Sawmill, Workshop, Stonecutter, Smelter, Aether Refinery, Research Lab, Chargers, satellite City Hubs and a Launchpad, all driven by a tech tree and a 10-step quest line.
- **Evolving bot colony**: Miner, Hauler and Researcher roles. Bots have genes, age, reproduce and drift, and the population is ranked by fitness. Battery and charger logistics matter.
- **Space program**: four Starship stages through to a full liftoff, then on to a new planet.
- **Play modes**: `Manual` (you plan everything), `Optimal` (a scripted strategy agent plays) and `Learned AI` (an experimental trained agent).
- **Presentation**: HDR bloom with ACES tonemapping, shadows, clouds, atmosphere halo, procedural `cpal` audio at 48 kHz, and an `egui` HUD (Colony Overview, Evolution Lab, Insights, Globe Map, Civ Score).
- **Biomes**: Terran, Archipelago, FrozenAlpine, VolcanicIron and AetherDesert.

## Tech stack

| Area | Crate / tech |
|---|---|
| Language | Rust, edition 2024 |
| GPU | `wgpu` 30 (Vulkan), WGSL shaders |
| Math | `glam` 0.34 |
| UI | `egui` 0.38 (+ `egui-wgpu`) |
| Windowing | `winit` |
| Audio | `cpal` (procedural synthesis) |
| Assets | glTF `.glb` models generated with Blender (`tools/blender/generate_assets.py`) |

## Building & running

Requires a recent stable Rust toolchain and a Vulkan-capable GPU.

```bash
cargo build --release
cargo run --release
```

### Command-line modes

| Flag | Purpose | GPU? |
|---|---|---|
| *(none)* | Launch the game | yes |
| `--playtest` | Scripted end-to-end smoke test, writes `screenshots/playtest_*.png` | yes (headless) |
| `--render-test` | Offscreen render checks | yes (headless) |
| `--soak-space [--seed <u64> --theme <name>]` | Parallel CPU-only soak of the Optimal agent across seeds and biomes. Reports milestone ticks up to Starship liftoff. | **no** |
| `--train` / `--benchmark-ai` | Train / benchmark the Learned AI agent | yes |

### Quality gates

```bash
cargo clippy --all-targets -- -D warnings
cargo test --release
```

## Controls

| Input | Action |
|---|---|
| LMB drag / click | Turn globe / inspect tile, bot or building |
| RMB drag | Orbit camera (on Globe Map: place rally banner) |
| WASD | Glide over the surface |
| Mouse wheel | Zoom (surface -> orbit -> system -> galaxy) |
| `1`-`6` | Inspect, Cut, Fill, Tunnel, Demolish, Highway |
| Tab | Colony Overview |
| H | Return home to the colony |
| F1 | Cinema mode |
| F2 | Full-screen globe map (Esc returns) |
| Esc | Close windows |

## Project layout

```
src/
  main.rs        entry point, CLI modes, playtest harness
  gpu.rs         wgpu device/surface setup
  voxel/         block types, world gen, greedy mesher, raycasting
  sim/           colony sim: bots, buildings, economy, tech, pathfinding,
                 terraform, actions (engineering), score, insights, save/load
  ai/            Optimal strategy agent, learned agent, CPU soak harness
  render/        camera, chunks, globe, entities, models, post-FX, HUD
  audio/         procedural cpal audio
  shaders/       WGSL
assets/models/   generated .glb models
tools/blender/   asset generation script
```

## Development notes

- Milestone history: [`PROGRESS.md`](PROGRESS.md)
- AI / space-program tuning log: [`overnight_optimization_log.md`](overnight_optimization_log.md)
- HUD text is ASCII-only by convention.

## Status

Active personal project. Not yet licensed for redistribution.
