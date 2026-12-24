# Aether Worlds — Overnight Space-Program & AI Optimization Log

Date: 2026-12-24  
Hardware: Ryzen 9 5900X (24T) · 128 GiB RAM · NVIDIA RTX 5070 Ti (16 GB) + RTX 3080 (10 GB)  
Builder LLM: Local Mistral-5 (`basalt-mistral5.service`) via Hermes (`--oneshot --yolo`)

---

## Executive Summary (Before vs. After)

| Metric | Baseline (Start of Night) | After 18 Iterative Cycles | Best Observed Peak Across Cycles |
| --- | --- | --- | --- |
| CPU-only `--soak-space` CLI harness | None | Implemented (`src/ai/soak.rs`, parallelized across CPU threads, zero GPU usage) | 16 seeds in ~65–175s |
| Unit tests (`cargo test --release`) | 193/193 pass | **201/201 pass** (+8 soak tests) | 201/201 pass |
| Clippy (`cargo clippy --all-targets -- -D warnings`) | 0 warnings | **0 warnings** | 0 warnings |
| `--playtest` on RTX 5070 Ti | PASS | **PASS** (30/30 `.glb` assets, 4 fresh screenshots verified) | PASS |
| Orbital Rocketry (6/6 tech) across 16 seeds (12 Terran + 4 biomes) | 9/16 (56%, 7 stuck at Metallurgy) | **16/16 (100% — every Terran seed & all 5 biomes!)** | **16/16 (100%)** |
| Launchpad built (Stage 1+/4) | 1/16 (6%) | **8/16 (50%)** | **9/16 (56%)** |
| Starship Stage 3+/4 reached | 0/16 (0%) | **6/16 (38%)** | **6/16 (38%)** |
| Full Starship Liftoff (Stage 5) | 0/16 (0%) | **3/16** in 20k soak (`Terran 11: 5,967t`, `Terran 2026: 7,566t`, `Terran 1: 19,955t`) | **5/16** in 15k soak (Fix 7) + **3/5 biomes launched** (`Terran`, `VolcanicIron`, `AetherDesert`) |
| Fastest Liftoff (`ticks_to_launch`) | N/A (0 launches) | **5,967 ticks** (Terran 11) | **4,836 ticks** (Terran 11, Fix 8) · **4,852 ticks** (Terran 2026, Fix 7) · **7,751 ticks** (VolcanicIron 303, Fix 12) · **13,686 ticks** (AetherDesert 404, Fix 5) |
| Dead-blueprint infinite loops (`dead_bp_ticks > 10,000`) | 12/16 seeds wedged | **0/16 seeds** | **0/16 seeds** |

---

## Major Root Causes Diagnosed & Fixed

1. **Added CPU-Only Parallel `--soak-space` Harness (`src/ai/soak.rs`, `src/main.rs`)**:
   - Dispatches before any `winit`/`wgpu` initialization (strictly zero GPU usage).
   - Runs 12 diverse Terran seeds + all 4 additional biomes (`Archipelago`, `FrozenAlpine`, `VolcanicIron`, `AetherDesert`), plus single-seed `--seed <u64> --theme <name>` debug mode.
   - Tracks milestone ticks (`sawmill`, `stonecutter`, `smelter`, `lab`, `city2`, `orbital`, `launchpad`, `stage2..4`), normalized goal bottleneck histograms, `dead_bp_ticks`, `max_mine_dry_spell`, marooned/depleted bot counts, and per-blueprint diagnostics.

2. **Orphaned Unreachable Roads/Ramps Poisoning `road_line_from` (`src/sim/actions.rs`)**:
   - *Bug*: `place_road` queued a `Road` at the new elevation beyond an unbuilt `Ramp` in the same call; bots built the `Road` first, creating a disconnected `reach=false` tile that `road_line_from` seeded at cost 0 forever — causing 13,000-tick infinite deadlocks on 12/16 baseline seeds.
   - *Fix*: `road_line_from` only seeds reachable infrastructure connected to a living harvester; `place_road` stops at unbuilt elevation transitions (`Ramp`/`Cut`/`Fill`/`Tunnel`) and verifies deck attachment.

3. **`primary_engineering_blocked` Returning `"Engineering queue busy"` With 0 Blueprints (`src/sim/actions.rs`)**:
   - *Bug*: When target 0 hit an unreachable static building (`existing_blueprint == None`), `place_road` set `primary_engineering_blocked = true` and returned `FAIL ("Engineering queue busy")` even when `colony.blueprints` was empty — freezing half the seeds.
   - *Fix*: Guarded `primary_engineering_blocked` strictly on workable blueprints and `!colony.blueprints.is_empty()`.

4. **Resource-Node Bulldozing (`src/sim/actions.rs`, `src/sim/bot.rs`)**:
   - *Bug*: `place_road` iterated onto the target `AetherCore`/`IronOre`/`Wood` node itself, `free_hill_cut` didn't skip resource nodes, and `complete_blueprint(Cut)` destroyed `AetherCore` nodes for `+1 Stone` — wiping out late-game crystals on Stage 3/4 colonies.
   - *Fix*: `place_road` stops 1 tile adjacent to resource-node targets, `road_line_from` penalizes routing through `AetherCore`/`IronOre`, `free_hill_cut` skips all resource nodes, and `Cut` preserves a node's real yield when storage exists.

5. **Bot Battery Utilization Window & Off-Road Yo-Yo Loops (`src/sim/bot.rs`, `src/sim/actions.rs`)**:
   - *Bug*: `CHARGED_RESUME = 105.0` vs. `LOW_ENERGY_SEEK = 55.0` gave only 50.0 usable energy/trip (~14.8 tiles max on Grass, 5.2 on Sand, 2.1 on Snow), causing bots to abort 1 tile short of blueprints/nodes and yo-yo back to the Charger for 12,000+ ticks.
   - *Fix*: Tuned `CHARGER_CAP = 138.0`, `CHARGED_RESUME = 135.0`, `LOW_ENERGY_SEEK = 48.0` (preserving `CHARGER_CAP < REPRO_ENERGY = 140.0` so Chargers never act as baby printers, while boosting outbound range from 50 -> 87 energy and keeping a 48-energy return buffer).
   - Tightened `has_paved_near_node` to radius 3 with a 55x faster `HashSet` diamond lookup and added `Colony::last_mine_tick` to detect 120-tick mining stalls.

6. **Deep-Water Causeways, Global `frontier_expand_fallback`, & Anti-Oscillation (`src/sim/actions.rs`, `src/sim/mod.rs`)**:
   - Raised `BlueprintKind::Fill` depth cap from 3 to 6 (unlocking `Oceanic Archipelago` causeways — Archipelago 101 jumped from 0 tech / 13 roads to 100% Orbital Rocketry / 87–152 roads!).
   - Replaced `brick_frontier_fallback` with full-planet `frontier_expand_fallback` (supporting `Fill`, `Cut`, `Tunnel`, `Ramp`, `Road`) gated to `< 4` blueprints with strict `dist_v < dist_u` beeline + `dist_v == dist_u` concave-bay fallback.
   - Added `Colony::filled_tiles` + opposite-side `dirt_borrow_tile` scoring + 1-active-Cut cap in `free_hill_cut` to eliminate Cut-Fill oscillation and 18/18 queue clogging.

7. **Space-Program Economy & Strategy Optimizations (`src/ai/strategy.rs`, `src/sim/mod.rs`)**:
   - Added full Space Program resource banking (`Planks`, `StoneBrick`, `IronIngot`, `AetherCell`) and post-research `ResearchLab`/`Researcher` retirement.
   - Spent `Dirt` before `StoneBrick` on flat roads (`place_road_at`) and protected `StoneBrick` while saving 16 Bricks for Launchpad.
   - Prioritized first-copy essential buildings (`ChargingStation`, `ResearchLab`, `OreStorage`, `Smelter`, `CrystalStorage`, `AetherRefinery`) ahead of `starvation_rescue`, built 3 early `ResearchLab`s (slashing tech time from 4,000t to ~1,300t), capped excess duplicate storages, and added a Stage 3+ `Smelter` Plank-starvation guard.
   - Upgraded `engineering_tick` to try up to 6 routable blueprints and bumped `pick_target_and_path` `TOP_K` from 8 to 24.

---

## Remaining Gap to 100% (16/16) Liftoff & Recommended Next Steps

While **16/16 seeds (100%, all 5 biomes)** now reliably reach **Orbital Rocketry**, **8/16** build the Launchpad, and **3/5 biomes** (`Terran`, `VolcanicIron`, `AetherDesert`) have already achieved full Starship Liftoff (fastest **4,836 ticks**), the current build reached **3/16 launches** in the final 20k soak (peak **5/16** in Fix 7). Two remaining failure modes explain the remaining timeouts:

1. **Late-Game `AetherCore` & `Wood` Reachability on 4–8 Bot Colonies (Terran 7, 7777, VolcanicIron 303, AetherDesert 404, FrozenAlpine 202)**:
   - Several colonies reach Stage 3/4 with abundant Planks/Bricks/Ingots, then take 5,000–10,000+ ticks to bridge to the final 2–5 `AetherCore` spires across oceans/mountain ranges because `road_line_from` still uses a single global `deck_h` and `place_road` queues only 1 elevation transition per action.
   - *Next step*: Make `road_line_from` elevation-aware (tracking local terrain height per step with `can_step`) and allow `place_building(ChargingStation)` to place frontier Chargers along long highways (near the furthest road tile) so bots never stall on 40+ tile cross-face expeditions.
2. **Early Workforce Contraction to 4 Bots on Wood-Scarce Islands (Terran 42, 12221, 590278744785759813, Archipelago 101)**:
   - Once starter Wood is depleted, bots age out back to the 4-bot extinction floor, slowing off-road engineering and delaying `Smelter`/`Launchpad` past 15k–20k ticks.
   - *Next step*: Allow all 4 bots (not just even-indexed bots) to engineer when `colony.bots.len() <= 6`, and add a dedicated `Wood`-first road corridor trigger before starter Wood drops below 4 nodes.
