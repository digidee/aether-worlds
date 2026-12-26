# Deep Mining, Underground Strata & Planetary Core Express Tunnels — Implementation Plan

**Feature Branch:** `feat/deep-mining-and-core-tunnels`
**Merge Policy:** Do **NOT** merge into `main` until all 5 phases are complete, verified, visually QA'd, and explicitly approved by the user.

## Approved User Decisions
1. **Economy Depth:** Excavated deep minerals (`TitaniumOre`, `Uranium`, `Quartz`, etc.) feed into new/faster late-game recipes & bonuses (accelerating Starship stages, Dyson Nodes, and Core Express tubes) while keeping the existing Wood/Stone/Iron/Aether chain 100% intact so colonies never soft-lock.
2. **Who Builds Tunnels:** **Both** the player (manual dock tools) **and** Optimal AI (automatically digs deep mines & builds Core Express shortcuts once unlocked).
3. **Operating Model:**
   - Delegate heavy Rust/WGSL implementation to local Hermes (`basalt-mistral5-concise.service` on `127.0.0.1:8080`):
     `hermes chat --in /home/digi/aether-worlds --yolo -Q --reasoning high --max-turns 25 --query-file -`
   - Stop any running `aether-worlds` process (`pkill -x aether-worlds`) before heavy Hermes runs so GPU 0 (RTX 5070 Ti 16 GB) VRAM stays free for Basalt; only relaunch after `--render-test` & visual QA pass.
   - Review every Hermes diff carefully, run `cargo clippy --all-targets -- -D warnings`, `cargo test --release`, `--render-test` (with visual screenshot inspection for renderer/shader changes), and `--soak-space`, iterating with feedback until each phase is clean.
   - **Never run `cargo fmt`**. Keep all HUD text **strictly ASCII**. Leave untracked `saves/` untouched.

---

## Core Architecture (Two-Zone Underground Model)

Our planet is a 24,576-tile 360° cube-sphere (`6 × 64 × 64`, `PLANET_R = 64.0`, `LAYER_H = 0.85`).

### Zone A — Concentric Underground Strata (`Depth 1..=6` beneath dry tiles)
- Compact sparse/layered underground storage (`UndergroundWorld` / strata map) so memory stays minimal and surface meshing/pathfinding keep full speed.
- Deterministic biome-aware vein generation by depth, with strict **Tool-Tier Gating** (matching existing `Block::min_tool_tier()`):
  - **Depth 1–2 (Upper Crust):** `Stone`, `Coal`, `CopperOre` -> requires **WoodPick** (Tier 1)
  - **Depth 3–4 (Deep Crust):** `IronOre`, `Quartz` -> requires **StonePick** (Tier 2)
  - **Depth 5–6 (Upper Mantle):** `TitaniumOre`, `Obsidian` -> requires **IronPick** (Tier 3)
  - **Core Veins / Core Bore:** `Uranium`, rich `AetherCore` -> requires **Tier 4 `AetherBore`** (unlocked via new **Deep Core Boring** tech, crafted from `IronIngot + AetherCell`).
- **`Building::MineShaft`**: Vertical elevator shaft linking surface `(tile, depth=0)` down to excavated depths `(tile, depth=1..=6)`.
- **Underground Tunnel Shortcuts**: Excavated horizontal passages at any depth act as weather-proof shortcuts for all bots (immune to `SolarFlare` and `DeepFrost` penalties) with warm glowing mine lanterns.

### Zone B — Planetary Core Express Tunnels ("Other Side of the Earth")
- Unlocked with **Deep Core Boring** + **Tier 4 `AetherBore`**.
- Any two distant `MineShaft`s (including antipodal/opposite-hemisphere cities like `+Y ↔ -Y`) can be linked with a **Core Bore** order.
- `DeepMiner` bots visibly bore straight along the **3D chord** through the glowing molten/crystalline Planet Core, extracting rich **Core Aether & Uranium** veins as progress advances.
- Once complete, the chord becomes a glowing **Core Express Mag-Lev Tube** slicing straight through the planet interior: bots ride down a `MineShaft`, shoot across the planet core (~4x faster than surface travel), and emerge on the far hemisphere!

---

## 5-Phase Execution Plan

### Phase 1 — Underground Strata Data Model, Deep Ores & Tier 4 `AetherBore`
- Add `UndergroundCell` / sparse multi-depth strata (`depth: 1..=6`) on `World` with deterministic biome-aware ore distribution (never altering existing surface generation seeds!).
- Add `Resource::DeepAlloy` / `Titanium` / `Uranium` (or map `TitaniumOre`/`Uranium`/`Quartz` cleanly into `Resource` + late-game booster recipes for Starship stages / Dyson nodes / Core Tubes without breaking any existing recipes or tests!).
- Add Tier 4 tool `TIER_AETHER = 4` (`AetherBore`) and `Tech::DeepCoreBoring` (after `Metallurgy`/`AetherTech`, keeping `OrbitalRocketry` reachable on the existing path so `--soak-space` never slows down).
- Full unit tests for strata determinism, tool-tier gating, and backwards-compatible save/load.

### Phase 2 — `BotKind::DeepMiner`, `Building::MineShaft` & 3D Underground Pathfinding
- Add `BotKind::DeepMiner` (rotary drill 3D silhouette + reinforced armor + bright cave headlamp) and `Building::MineShaft` vertical lift.
- Add `depth: u8` (`0` = surface, `1..=6` = underground) on `Bot` and extend A* pathfinding cleanly over `(TileCoord, u8)` (vertical transitions via `MineShaft`, horizontal underground moves through excavated tiles, weather-proof travel bonus).
- Implement real tool-gated underground excavation jobs (`DigZone` / `MineOrder` at depth) so `DeepMiner` bots ride `MineShaft`s down, mine ore voxels according to tool tier, carve tunnels, and haul minerals back up.
- Full unit tests for shaft transit, underground A*, tool gating, and weather immunity.

### Phase 3 — Interactive Planet Cutaway / X-Ray Cross-Section Renderer
- Upgrade the top-bar `Cutaway` mode from a simple boolean into a multi-mode slice/peel (`Off` / `Crust` / `Mantle` / `Core X-Ray`) in `src/render/` and `src/shaders/voxel.wgsl`.
- Render real excavated underground chambers, ore wall faces, glowing mine lanterns, vertical `MineShaft` elevator columns, underground `DeepMiner` bots, and a glowing molten/crystalline **Planet Core** sphere at the center of the planet when sliced open.
- Add `--render-test` cutaway screenshot(s) and visually inspect them.

### Phase 4 — Planetary Core Express Tunnels ("Other Side of the Earth")
- Add `CoreTunnel` (`shaft_a`, `shaft_b`, `progress: 0.0..1.0`, `complete: bool`) on `Colony` (persisted in `save.rs`).
- `DeepMiner` bots assigned to an active `CoreTunnel` bore straight along the 3D interior chord, yielding rich `AetherCrystal` + `Uranium` / deep minerals during excavation.
- Render active boring progress + glowing completed **Core Express Mag-Lev Tubes** slicing straight through the Planet Core in Cutaway / X-Ray view (plus transit streaks for bots zipping through!).
- Integrate completed `CoreTunnel` endpoints as direct fast-transit portals in pathfinding & city highway network linking (instant inter-hemisphere city link!).

### Phase 5 — HUD Tools, Optimal AI Integration, Save/Load & Grand QA
- Add player dock tools & UI: `MineShaft` building button, underground `Dig Depth` / `Tunnel` / `Core Bore` tools, `Cutaway` depth-mode selector, underground depth indicator on `GLOBE MAP` & Tile Inspector.
- Teach **Optimal AI** to recruit `DeepMiner`s, build `MineShaft`s when deep ores help or surface veins thin, and bore a **Core Express Tunnel** linking distant/overseas cities when `DeepCoreBoring` is unlocked.
- Run full QA gates:
  - `cargo clippy --all-targets -- -D warnings` (0 warnings)
  - `cargo test --release` (100% pass)
  - `./target/release/aether-worlds --render-test` (visual QA of surface, cutaway mines, core tunnels, galaxy)
  - `./target/release/aether-worlds --soak-space` (16/16 pass rate, no regression)
- Report summary & screenshots to the user and **wait for explicit user approval before merging to `main`**.
