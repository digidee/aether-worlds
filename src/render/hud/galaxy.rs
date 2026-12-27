use super::*;

/// Phase 2: compact galaxy-only HUD. Surface cards and dock are intentionally
/// replaced so the real 3D star system remains visible.
pub(super) fn galaxy_hud(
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
            ui.label(RichText::new(format!(
                "Sector #{} -- {}",
                colony.sector_index, system.star_name
            ))
            .color(OV_CYAN));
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
        "STARSHIP READY -- Click a planet to target, click again (or press [Launch & Colonize]) to launch! | [ / ] cycle planets | [G] Return".to_string()
    } else {
        format!(
            "GALAXY VIEW -- {} System  |  Click any planet to survey  |  [ / ] cycle planets  |  [G] Return",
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
                ui.horizontal(|ui| {
                    for (label, filter) in [
                        ("[All]", GalaxyFilter::All),
                        ("[Col]", GalaxyFilter::Colonized),
                        ("[Srv]", GalaxyFilter::Surveyed),
                        ("[Unc]", GalaxyFilter::Uncharted),
                    ] {
                        if toggle_btn(ui, st.galaxy_filter == filter, label).clicked() {
                            st.galaxy_filter = filter;
                        }
                    }
                });
                let matches_filter = |planet: &crate::render::galaxy::GalaxyPlanet| {
                    match st.galaxy_filter {
                        GalaxyFilter::All => true,
                        GalaxyFilter::Colonized => planet.colonized,
                        GalaxyFilter::Surveyed => planet.surveyed && !planet.colonized,
                        GalaxyFilter::Uncharted => !planet.surveyed,
                    }
                };
                let matching_count = system
                    .planets
                    .iter()
                    .filter(|planet| matches_filter(planet))
                    .count();
                for (idx, planet) in system.planets.iter().enumerate() {
                    if !matches_filter(planet) {
                        continue;
                    }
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
                    let explored = if planet.colonized {
                        format!(" {}%", (planet.explored_frac * 100.0).round() as u32)
                    } else {
                        String::new()
                    };
                    let row = format!(
                        "{} {} {} {} {} {}{}",
                        planet.name,
                        biome_tag,
                        marker,
                        survey_tag,
                        faction_tag,
                        if selected { ">" } else { "" },
                        explored
                    );
                    ui.horizontal(|ui| {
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
                        if !planet.surveyed && system.probe_en_route(idx).is_none()
                            && ui
                                .add_enabled(
                                    colony.can_launch_observer().is_ok(),
                                    egui::Button::new("[Probe]"),
                                )
                                .clicked()
                        {
                            st.launch_observer_request = Some(idx);
                        }
                    });
                }
                if matching_count == 0 {
                    ui.label(RichText::new("(no matching planets)").color(OV_GRAY));
                }
                if let Some(bounty) = &system.active_bounty {
                    ui.separator();
                    ui.label(RichText::new("RIVAL TRADE BOUNTY").strong().color(OV_AMBER));
                    ui.label(format!(
                        "{} requests {} {}",
                        bounty.faction.name(),
                        bounty.request_amount,
                        bounty.request_resource.name()
                    ));
                    ui.label(format!(
                        "Reward: +{} {} + {} Sci",
                        bounty.reward_deep_amount,
                        bounty.reward_deep.name(),
                        bounty.reward_science
                    ));
                    if ui
                        .add_enabled(
                            colony
                                .stockpile
                                .has(bounty.request_resource, bounty.request_amount),
                            egui::Button::new("[Fulfill Bounty]"),
                        )
                        .clicked()
                    {
                        st.fulfill_bounty_request = true;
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
                        "AETHER DYSON SPHERE: {}/{} (+{}% Speed)",
                        colony.dyson_nodes,
                        Colony::DYSON_MAX_NODES,
                        colony.dyson_nodes.min(Colony::DYSON_MAX_NODES) * 5
                    ))
                    .strong()
                    .color(OV_AMBER),
                );
                let tier = match colony.dyson_nodes {
                    0..=5 => "Swarm",
                    6..=11 => "Ring",
                    12..=17 => "Tri-Ring",
                    18..=23 => "Cage",
                    _ => "STELLAR FORGE COMPLETE",
                };
                ui.label(RichText::new(tier).strong().color(OV_AMBER));
                let mut exotics = Vec::new();
                for (theme, count) in PlanetTheme::ALL.into_iter().zip(colony.exotics) {
                    if count > 0 {
                        exotics.push(format!("{} {count}", Colony::exotic_name(theme)));
                    }
                }
                if exotics.is_empty() {
                    ui.label("Exotics: none (refine Aether)");
                } else {
                    ui.label(format!("Exotics: {}", exotics.join(" | ")));
                }
                ui.label("Or: 3 Ingot + 2 Aether + 1 Exotic");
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
                    ui.label(RichText::new("MAX SOLAR HARVEST").color(OV_AMBER));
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
                if colony.warp_gate_built {
                    if ui
                        .button(RichText::new(format!(
                            "[WARP TO SECTOR #{}]",
                            colony.sector_index.saturating_add(1)
                        ))
                        .strong()
                        .color(Color32::from_rgb(255, 80, 220)))
                        .clicked()
                    {
                        st.warp_next_sector_request = true;
                    }
                } else if (colony.dyson_nodes >= Colony::DYSON_MAX_NODES
                    || colony.exotics.iter().all(|&n| n >= 1))
                    && ui
                        .add_enabled(
                            colony.can_build_warp_gate().is_ok(),
                            egui::Button::new("[Build Aether Warp Gate]"),
                        )
                        .clicked()
                {
                    st.build_warp_gate_request = true;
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
pub(super) fn inspection_hud(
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

