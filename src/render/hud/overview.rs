use super::*;

/// #1: Colony Metabolism — makes the energy / road-burn / breeding-eligibility
/// loop legible: colony energy summary, the growth-loop diagram, and a
/// per-bot table of burn multiplier (road 0.45x vs off-road block x era x
/// theme) + breeding readiness (energy / age / gathered / cooldown).
pub(super) fn overview_metabolism_tab(ui: &mut egui::Ui, colony: &Colony, _st: &mut HudState) {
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

/// `Dynasty` tab: live star-system empire, relic unlocks and departed-planet log.
pub(super) fn overview_dynasty_tab(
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
        use crate::sim::ACHIEVEMENTS;

        let unlocked = colony.unlocked_achievement_count();
        ui.label(
            RichText::new(format!("EMPIRE ACHIEVEMENTS ({unlocked}/12)"))
                .strong()
                .color(Color32::from_rgb(255, 215, 90)),
        );
        ui.add(
            egui::ProgressBar::new(unlocked as f32 / ACHIEVEMENTS.len() as f32)
                .fill(Color32::from_rgb(255, 215, 90))
                .text(format!("{unlocked}/12")),
        );
        ui.columns(2, |columns| {
            for (index, def) in ACHIEVEMENTS.iter().enumerate() {
                let unlocked = colony.achievements_mask & (1u32 << def.bit) != 0;
                columns[index % 2].label(
                    RichText::new(format!("[{}] {}", if unlocked { "X" } else { " " }, def.name))
                        .color(if unlocked {
                            Color32::from_rgb(255, 215, 90)
                        } else {
                            Color32::from_rgb(135, 148, 165)
                        }),
                );
                columns[index % 2].label(
                    RichText::new(def.desc)
                        .color(if unlocked {
                            Color32::from_rgb(205, 215, 230)
                        } else {
                            Color32::from_rgb(95, 105, 120)
                        })
                        .size(10.0),
                );
            }
        });
    });

    ui.add_space(8.0);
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
pub(super) fn overview_buildings_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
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
                .filter(|b| b.kind == kind && colony.is_tile_discovered(b.tile))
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
                    if !built.is_empty() && ui.button("[Focus]").clicked() {
                        let tile = built[st.building_focus_cursor % built.len()];
                        st.building_focus_cursor = st.building_focus_cursor.wrapping_add(1);
                        st.jump_request = Some(tile);
                        st.selected_building = Some(tile);
                        st.selected_tile = Some(tile);
                        st.selected_bot = None;
                        st.overview_open = false;
                    }
                });
            });
        }
    }
}

/// `Resources` tab: live planet census + the 4-tier supply-chain table
/// (Tier 0..3) + the terrain speed reference footer.
pub(super) fn overview_resources_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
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
    // ---- M23: deep excavation and planetary core express status ----
    let deep_minerals = crate::sim::economy::DeepMineral::ALL
        .into_iter()
        .map(|m| format!("{}: {}", m.name(), colony.stockpile.get_deep(m)))
        .collect::<Vec<_>>()
        .join(" | ");
    let core_express_complete = colony.core_tunnels.iter().filter(|t| t.complete).count();
    ui.label(
        RichText::new("DEEP MINERALS & CORE EXPRESS")
            .strong()
            .color(OV_CYAN)
            .size(11.0),
    );
    ui.label(
        RichText::new(deep_minerals)
            .color(OV_TEXT)
            .size(10.5),
    );
    ui.label(
        RichText::new(format!(
            "MineShafts: {} | Dig Orders: {} | Core Express Tunnels: {}/{} complete",
            count_b(Building::MineShaft),
            colony.dig_orders.len(),
            core_express_complete,
            colony.core_tunnels.len()
        ))
        .color(OV_TEXT)
        .size(10.5),
    );
    ui.label(
        RichText::new(format!(
            "ORBITAL MEGASTRUCTURES ({}/3 online)",
            colony.megastructure_count()
        ))
        .strong()
        .color(OV_CYAN)
        .size(11.0),
    );
    for kind in crate::sim::OrbitalMegastructure::ALL {
        let surface_cost = kind
            .surface_cost()
            .iter()
            .map(|(resource, amount)| format!("{amount} {}", resource.name()))
            .collect::<Vec<_>>()
            .join(" + ");
        let deep_cost = kind
            .deep_cost()
            .iter()
            .map(|(mineral, amount)| format!("{amount} {}", mineral.name()))
            .collect::<Vec<_>>()
            .join(" + ");
        ui.label(
            RichText::new(format!("{} | {}", kind.name(), kind.summary()))
                .color(OV_TEXT)
                .size(10.5),
        );
        ui.label(
            RichText::new(format!("Cost: {surface_cost} + {deep_cost}"))
                .color(OV_GRAY)
                .size(10.0),
        );
        if colony.has_megastructure(kind) {
            ui.label(RichText::new("[ONLINE]").color(OV_GREEN).strong());
        } else {
            let build_check = colony.can_build_megastructure(kind);
            let tooltip = match &build_check {
                Ok(()) => "Construct this dynasty-wide orbital megastructure",
                Err(reason) => reason,
            };
            let response = ui
                .add_enabled(build_check.is_ok(), egui::Button::new("[Build]"))
                .on_hover_text(tooltip);
            if response.clicked() {
                st.build_megastructure_request = Some(kind);
            }
        }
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
pub(super) fn overview_tech_quests_tab(ui: &mut egui::Ui, colony: &Colony) {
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
            RichText::new("[x] Stage 5: LIFTOFF -- Champion crew ascending to orbit!")
                .color(OV_GREEN)
                .size(11.0),
        );
    } else if colony.can_launch_starship() {
        ui.label(
            RichText::new("[>] READY TO LAUNCH -- press [LAUNCH STARSHIP!] on the CIV SCORE card")
                .color(OV_AMBER)
                .size(11.0),
        );
    }
}

/// `Bots & Evolution` tab: bot roles & recruitment with live counts +
/// costs, the living petri dish stats, average genome traits, active
/// species and quick action buttons.
pub(super) fn overview_bots_evo_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    // ---- Section A: bot roles & recruitment ----
    ui.label(
        RichText::new("A. BOT ROLES & RECRUITMENT")
            .strong()
            .color(Color32::from_rgb(190, 205, 225)),
    );
    let cap = colony.bot_cap();
    for kind in [BotKind::Miner, BotKind::Hauler, BotKind::Researcher, BotKind::DeepMiner] {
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
            BotKind::DeepMiner => "Rides MineShafts, mines deep strata & tunnels",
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
    ui.separator();
    // ---- Hall of Fame champion clone vat ----
    ui.label(
        RichText::new("HALL OF FAME CHAMPIONS (CLONE VAT)")
            .strong()
            .color(OV_CYAN),
    );
    if colony.gene_pool.is_empty() {
        ui.label(
            RichText::new("(champions are archived here as elite generations complete their lifespans)")
                .color(OV_GRAY)
                .size(10.5),
        );
    } else {
        let can_revive = colony.stockpile.get(Resource::AetherCell) >= 2
            && colony.bots.len() < colony.bot_cap();
        for (idx, (fitness, generation, genome)) in colony.gene_pool.iter().take(4).enumerate() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "#{} {} | Gen {} | Fitness {:.0}",
                        idx + 1,
                        genome.species_name(),
                        generation,
                        fitness
                    ))
                    .color(OV_TEXT)
                    .size(10.5),
                );
                if ui
                    .add_enabled(can_revive, egui::Button::new("[Revive (2 Aether)]"))
                    .clicked()
                {
                    st.revive_champion_request = Some(idx);
                }
            });
            ui.horizontal(|ui| {
                for (fraction, label) in [
                    ((genome.speed - 0.65) / 1.0, format!("Spd {:.2}x", genome.speed)),
                    (
                        (genome.mining_power - 0.65) / 1.0,
                        format!("Min {:.2}x", genome.mining_power),
                    ),
                    (
                        (genome.strength - 0.65) / 1.0,
                        format!("Str {:.2}x", genome.strength),
                    ),
                ] {
                    ui.add(
                        egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
                            .text(label)
                            .desired_width(82.0),
                    );
                }
                ui.label(format!("Cap {}", genome.carry_cap()));
            });
        }
    }
}

#[derive(Default)]
pub(super) struct TerrainCensus {
    pub(super) ocean: u64,
    pub(super) beach: u64,
    pub(super) grass: u64,
    pub(super) rock: u64,
    pub(super) snow: u64,
}

/// Terrain bands for the player-facing overview. Unknown tiles are skipped
/// before reading their height so hidden topography cannot affect the counts.
pub(super) fn discovered_terrain_census(colony: &Colony) -> TerrainCensus {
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
pub(super) fn overview_cities_world_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
    // ---- Section A: 360° voxel planet summary ----
    ui.label(
        RichText::new("A. 360-DEG VOXEL PLANET SUMMARY")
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
                if st.editing_city_hub == Some(city.hub) {
                    ui.add(egui::TextEdit::singleline(&mut st.city_rename_buf).desired_width(120.0));
                    if ui.button("[Save]").clicked() {
                        st.city_rename_request = Some((city.hub, st.city_rename_buf.clone()));
                        st.editing_city_hub = None;
                    }
                    if ui.button("[Cancel]").clicked() {
                        st.editing_city_hub = None;
                    }
                } else if ui.button("[Rename]").clicked() {
                    st.editing_city_hub = Some(city.hub);
                    st.city_rename_buf = city.name.clone();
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
    // ---- Section C: discovered Ancient Landmarks directory ----
    let landmarks: Vec<_> = colony
        .world
        .landmarks
        .iter()
        .filter(|lm| colony.is_tile_discovered(lm.tile))
        .collect();
    ui.label(
        RichText::new(format!(
            "ANCIENT LANDMARKS ({}/6)  Relic Bonus: +{}% Speed & Mining",
            landmarks.len(),
            landmarks.len() * 5
        ))
        .strong()
        .color(Color32::from_rgb(255, 215, 95)),
    );
    if landmarks.is_empty() {
        ui.label(
            RichText::new("(explore the globe to uncover Ancient Landmarks)")
                .color(OV_GRAY)
                .size(10.0),
        );
    }
    for lm in landmarks {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} ({} {},{})",
                    lm.kind.display_name(),
                    lm.tile.face.name(),
                    lm.tile.u,
                    lm.tile.v
                ))
                .color(OV_TEXT)
                .size(10.5),
            );
            if ui.button("[Fly To]").clicked() {
                st.jump_request = Some(lm.tile);
                st.selected_tile = Some(lm.tile);
                st.selected_building = None;
                st.selected_bot = None;
                st.overview_open = false;
            }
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
pub(super) fn overview_insights_tab(ui: &mut egui::Ui, colony: &Colony, st: &mut HudState) {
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
