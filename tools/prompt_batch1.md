# Aether Worlds — Batch 1: HUD clarity & correctness

You are the implementer. Project: /home/digi/aether-worlds (Rust 2024, wgpu 30, egui 0.38, glam 0.34).
Read only the code regions you need (files are large: hud.rs is 5k lines — use grep + ranged reads).

## HARD RULES
- The only commands you may run: `cargo clippy --all-targets -- -D warnings`, `cargo test --release`, `cargo build --release` (plus grep/sed/cat for reading).
- NEVER run the binary (`--playtest`, `--render-test`, `--train`, `--benchmark-ai`, `--soak-space`, or the GUI). A GPU LLM server is running.
- egui text must be ASCII-only (no unicode arrows/bullets/emoji). Keep opaque frames and `.fade_in(false)` on Areas.
- Do not rename public APIs used elsewhere unless you update all callers. Keep save compatibility (`#[serde(default)]` on new fields).
- Finish with clippy clean (0 warnings), all tests passing, release build OK.

## Tasks

### 1. Responsive top bar + dock (src/render/hud.rs ~L900-1110)
At 1280x720 the top bar's `Auto:` group (L~966) is clipped off the right edge, and the bottom dock (`Tool:` / `Build:` L~1045 / `Recruit:`) wraps to 2 rows.
- When `ctx.screen_rect().width() < 1600.0`, collapse the `Play:` group (Manual/Optimal/Learned AI) into one ComboBox showing the current mode, and the `Auto:` toggles into a single `egui::menu::menu_button("Auto ...")` (or `ui.menu_button`) containing the checkable toggles. At >= 1600 keep the current inline buttons.
- Make the bottom dock a single row inside `egui::ScrollArea::horizontal()` (hide scroll bar when content fits).
- Nothing on the top bar may be clipped at 1280 px width.

### 2. Clean view + default collapse (hud.rs)
- Add `pub clean_view: bool` to `HudState` (L476). Toggle it with `F2` wherever keyboard shortcuts like `F1` cinema / `H` home are handled (grep `Key::F1`; it may be in src/main.rs).
- When `clean_view` is true, skip drawing: civ_score_card (L~1116), cities_card_float (L~1481), bot_roster_card (L~2691), globe_minimap_card (L~4516). The top bar and dock remain.
- In Manual play mode, the Bot Roster and Globe Map cards should start collapsed (title row + `[+]` button only) — they already have a `[-]` collapse button; just make the default collapsed when the mode is Manual on first frame (don't override the user's later choice; store the "initialized" flag in HudState).
- Shorten the controls_pill hint (L~1637) so it fits one line at 1280 px, e.g. `LMB turn/inspect | RMB orbit | WASD | Wheel zoom | Tab overview | F1 cinema | F2 clean`. Ensure the pill does not wrap (use `.wrap_mode(egui::TextWrapMode::Extend)` or equivalent).

### 3. Monotonic quests (src/ai/strategy.rs L289 `current_quest`, src/sim/mod.rs L419 `Colony`)
Bug: `current_quest` recomputes from live building counts, so after a building is lost the tracker shows `QUEST [1/10]: Build a Sawmill` while the score card shows `Quests 6/10` and the Starship launched.
- Add `#[serde(default)] pub quest_step_latched: u8` to `Colony` (and to any manual constructor / Default).
- `current_quest` must never report a step lower than the latch: compute normally, then if computed step < latched, return the quest info for the latched step (title/progress for that step; if latched == total, return the "complete" state). Update the latch where the colony ticks (sim step) so it is `max(latch, computed)`. If `current_quest` takes `&Colony`, add a separate `pub fn latch_quest(colony: &mut Colony)` called once per sim tick.
- Make the score card's `Quests N/10` and the QUEST header use the same source so they always agree.
- Add a unit test: build a colony to the point the Sawmill quest is done, record step, remove the Sawmill building, assert `current_quest(...).step` did not decrease.

### 4. Hide floating cards while a modal is open
When the Colony Overview window (L~3129), Evolution Lab (L~1694) or Planet Mastery (L~3218) is open, skip drawing civ_score_card, cities_card_float, bot_roster_card and globe_minimap_card (same skip path as clean_view).

### 5. Explain disabled Build buttons (dock `Build:` L~1045 and Overview [Build] buttons)
When a build button is disabled, `.on_disabled_hover_text(...)` must state the exact shortfall, e.g. `Need +2 Bricks, +1 Ingots` and/or `Requires tech: Metallurgy`. Reuse existing cost/tech lookup functions in src/sim/buildings.rs / tech.rs. Add a small pure helper `fn shortfall_text(colony, kind) -> Option<String>` with a unit test.

## Deliverable
Append a short `## M23 — Batch 1 HUD clarity` section to PROGRESS.md listing changes and test count. Then stop.
