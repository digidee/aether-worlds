use super::*;
use crate::voxel::{sphere_to_tile, tile_normal};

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
pub(super) fn minimap_tile_color(colony: &Colony, tile: TileCoord) -> [u8; 3] {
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


/// Paints an ASCII tooltip inside the map clip region so entity details never
/// depend on egui's external tooltip API or leak outside the minimap.
fn paint_minimap_tooltip(
    ctx: &egui::Context,
    painter: &egui::Painter,
    map_rect: egui::Rect,
    marker: Pos2,
    text: String,
) {
    let font_id = egui::FontId::proportional(10.0);
    let text_color = Color32::from_rgb(235, 242, 250);
    let text_width = ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.clone(), font_id.clone(), text_color)
            .size()
            .x
    });
    let size = Vec2::new(
        (text_width + 10.0).min((map_rect.width() - 4.0).max(0.0)),
        18.0_f32.min((map_rect.height() - 4.0).max(0.0)),
    );
    let max_x = (map_rect.right() - size.x - 2.0).max(map_rect.left() + 2.0);
    let max_y = (map_rect.bottom() - size.y - 2.0).max(map_rect.top() + 2.0);
    let preferred_y = if marker.y - size.y - 8.0 >= map_rect.top() + 2.0 {
        marker.y - size.y - 8.0
    } else {
        marker.y + 8.0
    };
    let tooltip_rect = egui::Rect::from_min_size(
        Pos2::new(
            (marker.x - size.x / 2.0).clamp(map_rect.left() + 2.0, max_x),
            preferred_y.clamp(map_rect.top() + 2.0, max_y),
        ),
        size,
    );
    painter.rect_filled(
        tooltip_rect,
        4.0,
        Color32::from_rgba_unmultiplied(8, 12, 20, 235),
    );
    painter.rect_stroke(
        tooltip_rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(255, 215, 95)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        tooltip_rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font_id,
        text_color,
    );
}

/// Bottom-right clickable 360-degree globe minimap showing terrain, paved
/// highways, cities, camera reticle, and every living bot (strain-colored;
/// red-amber ring if stopped/depleted; gold ring if selected). Clicking or
/// dragging anywhere smoothly rotates the 3D globe camera to that location;
/// clicking near a bot snaps right onto that bot and selects it.
pub(super) fn globe_minimap_card(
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
            .default_size(egui::vec2(layout.col1_w, (layout.globe_h - 44.0).max(110.0)));
        if !custom_globe {
            w = w
                .min_width(layout.col1_w)
                .max_width(layout.col1_w)
                .max_height((layout.globe_h - 44.0).max(110.0));
        }
        w = apply_custom_window_rect(
            w,
            globe_id,
            st,
            Some(egui::vec2(layout.col1_w, (layout.globe_h - 44.0).max(110.0))),
        );
        if st.hud_reflow_frame && !st.window_rects.contains_key(&globe_id) {
            w = w.current_pos(egui::pos2(layout.col1_x, layout.globe_y));
        }
        w
    };
    let custom_rect = if !st.minimap_fullscreen {
        st.window_rects.get(&globe_id).copied()
    } else {
        None
    };
    let globe_resp = win.show(ctx, |ui| {
            if !st.minimap_fullscreen && !custom_globe {
                ui.set_min_width(layout.col1_w);
                ui.set_max_width(layout.col1_w);
            }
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
                    let badge = if colony.hover_drones.is_empty() {
                        badge
                    } else {
                        format!(
                            "{badge}  Drones: {}/{}",
                            colony.hover_drones.len(),
                            crate::sim::MAX_HOVER_DRONES
                        )
                    };
                    let badge_col = if depleted > 0 {
                        Color32::from_rgb(255, 145, 95)
                    } else {
                        Color32::from_rgb(165, 215, 185)
                    };
                    let shafts = colony
                        .buildings
                        .iter()
                        .filter(|b| b.kind == Building::MineShaft)
                        .count();
                    let deep_bots = colony.bots.iter().filter(|b| b.depth >= 1).count();
                    let core_done = colony.core_tunnels.iter().filter(|ct| ct.complete).count();
                    let core_total = colony.core_tunnels.len();
                    ui.label(RichText::new(badge).color(badge_col).size(10.0));
                    if shafts > 0 || deep_bots > 0 || core_total > 0 {
                        ui.label(
                            RichText::new(format!(
                                "Shafts:{shafts} Deep:{deep_bots} Core:{core_done}/{core_total}"
                            ))
                            .color(Color32::from_rgb(90, 220, 255))
                            .size(9.5),
                        );
                    }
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
                // Auto-resize the minimap to fill BOTH the window's inner width
                // and inner height cleanly (no dead void on either axis).
                let (map_w, map_h) = if st.minimap_fullscreen {
                    let mw = (screen_rect.width() * 0.82).clamp(240.0, 1200.0);
                    (mw, (screen_rect.height() * 0.62).clamp(140.0, mw * 0.65))
                } else if let Some(cr) = custom_rect {
                    // Use the custom resized outer window rect directly so there
                    // is zero 1-frame lag when dragging any edge or corner.
                    let mw = (cr.width() - 20.0).max(160.0);
                    let mh = (cr.height() - 108.0).max(60.0);
                    (mw, mh)
                } else {
                    let mw = (ui.available_width() - 2.0).max(160.0);
                    let mh = (layout.globe_h - 114.0).max(60.0);
                    (mw, mh)
                };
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
                for (i, hub) in colony
                    .city_hubs()
                    .into_iter()
                    .filter(|hub| colony.is_tile_discovered(*hub))
                    .enumerate()
                {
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

                // Phase 5: discovered MineShafts and their underground chords.
                for ct in &colony.core_tunnels {
                    if !colony.is_tile_discovered(ct.shaft_a)
                        || !colony.is_tile_discovered(ct.shaft_b)
                    {
                        continue;
                    }
                    let col = if ct.complete {
                        Color32::from_rgb(50, 235, 255)
                    } else {
                        Color32::from_rgb(255, 175, 65)
                    };
                    painter.line_segment(
                        [to_pos(tile_normal(ct.shaft_a)), to_pos(tile_normal(ct.shaft_b))],
                        Stroke::new(1.5, col),
                    );
                }
                for b in &colony.buildings {
                    if b.kind == Building::MineShaft && colony.is_tile_discovered(b.tile) {
                        let shaft = b.tile;
                        painter.rect_filled(
                            egui::Rect::from_center_size(
                                to_pos(tile_normal(shaft)),
                                Vec2::splat(4.0),
                            ),
                            0.0,
                            Color32::from_rgb(245, 185, 60),
                        );
                    }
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

                // Priority-ordered hover detection only includes discovered entities.
                let hover_pos = resp.hover_pos();
                let mut hovered_landmark: Option<(usize, Pos2)> = None;
                let mut hovered_city: Option<(usize, Pos2)> = None;
                let mut hovered_drone: Option<(usize, Pos2)> = None;
                let mut hovered_bot: Option<(usize, Pos2)> = None;
                if let Some(hp) = hover_pos {
                    for (idx, landmark) in colony
                        .world
                        .landmarks
                        .iter()
                        .enumerate()
                        .filter(|(_, lm)| colony.is_tile_discovered(lm.tile))
                    {
                        let p = to_pos(tile_normal(landmark.tile));
                        let d = hp.distance(p);
                        if d <= 9.0
                            && hovered_landmark.is_none_or(|(_, bp)| d < hp.distance(bp))
                        {
                            hovered_landmark = Some((idx, p));
                        }
                    }
                    let cities = colony.cities();
                    for (idx, city) in cities
                        .iter()
                        .enumerate()
                        .filter(|(_, city)| colony.is_tile_discovered(city.hub))
                    {
                        let p = to_pos(tile_normal(city.hub));
                        let d = hp.distance(p);
                        if d <= 9.0 && hovered_city.is_none_or(|(_, bp)| d < hp.distance(bp)) {
                            hovered_city = Some((idx, p));
                        }
                    }
                    for (idx, drone) in colony
                        .hover_drones
                        .iter()
                        .enumerate()
                        .filter(|(_, drone)| colony.is_tile_discovered(drone.tile))
                    {
                        let p = to_pos(tile_normal(drone.tile));
                        let d = hp.distance(p);
                        if d <= 9.0
                            && hovered_drone.is_none_or(|(_, bp)| d < hp.distance(bp))
                        {
                            hovered_drone = Some((idx, p));
                        }
                    }
                    if st.map_show_bots {
                        for (idx, b) in colony
                            .bots
                            .iter()
                            .enumerate()
                            .filter(|(_, bot)| colony.is_tile_discovered(bot.tile))
                        {
                            let p = to_pos(tile_normal(b.tile));
                            let d = hp.distance(p);
                            if d <= 8.0 && hovered_bot.is_none_or(|(_, bp)| d < hp.distance(bp)) {
                                hovered_bot = Some((idx, p));
                            }
                        }
                    }
                }

                let bot_positions: Vec<(usize, Pos2)> = colony
                    .bots
                    .iter()
                    .enumerate()
                    .map(|(idx, b)| (idx, to_pos(tile_normal(b.tile))))
                    .collect();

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
                        if !colony.is_tile_discovered(b.tile) {
                            continue;
                        }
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
                        if b.depth >= 1 {
                            painter.circle_stroke(
                                p,
                                5.6,
                                Stroke::new(1.2, Color32::from_rgb(50, 235, 255)),
                            );
                        }
                        if stopped {
                            painter.circle_stroke(p, 4.8, Stroke::new(1.1, Color32::from_rgb(255, 110, 65)));
                        }
                        if st.pinned_strain.as_deref().is_some_and(|pinned| {
                            pinned == b.genome.species_name()
                                || colony.display_species_name(b.genome.species_name()) == pinned
                        }) {
                            let pulse = ((ctx.time() as f32) * 4.0).sin() * 0.5 + 0.5;
                            painter.circle_stroke(
                                p,
                                6.5,
                                Stroke::new(
                                    1.0 + pulse,
                                    Color32::from_rgb(255, 90, 235),
                                ),
                            );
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

                // M49: Hover Engineers remain distinct from ground bots, with
                // a cyan tether to each discovered assignment target.
                for drone in &colony.hover_drones {
                    if !colony.is_tile_discovered(drone.tile) {
                        continue;
                    }
                    let p = to_pos(tile_normal(drone.tile));
                    if let Some(target) = drone.target
                        && colony.is_tile_discovered(target)
                    {
                        painter.line_segment(
                            [p, to_pos(tile_normal(target))],
                            Stroke::new(
                                1.1,
                                Color32::from_rgba_unmultiplied(95, 245, 255, 130),
                            ),
                        );
                    }
                    let r = 4.2;
                    let diamond = [
                        Pos2::new(p.x, p.y - r),
                        Pos2::new(p.x + r, p.y),
                        Pos2::new(p.x, p.y + r),
                        Pos2::new(p.x - r, p.y),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        diamond.to_vec(),
                        Color32::from_rgb(90, 245, 255),
                        Stroke::new(1.0, Color32::from_rgb(10, 30, 45)),
                    ));
                    let pulse = 0.5 + 0.5 * (ctx.time() as f32 * 4.0).sin();
                    painter.circle_stroke(
                        p,
                        6.4 + pulse,
                        Stroke::new(
                            0.8,
                            Color32::from_rgba_unmultiplied(90, 245, 255, 120),
                        ),
                    );
                }

                let hovered_marker = hovered_landmark
                    .or(hovered_city)
                    .or(hovered_drone)
                    .or(hovered_bot);
                if let Some((_, p)) = hovered_marker {
                    painter.circle_stroke(
                        p,
                        7.5,
                        Stroke::new(1.3, Color32::from_rgb(255, 225, 105)),
                    );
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
                    if let Some((idx, _)) = hovered_landmark {
                        let lm = colony.world.landmarks[idx];
                        st.minimap_dir_request = Some(tile_normal(lm.tile));
                        st.selected_tile = Some(lm.tile);
                        st.selected_building = None;
                        st.selected_bot = None;
                    } else if let Some((idx, _)) = hovered_city {
                        let hub = colony.cities()[idx].hub;
                        st.minimap_dir_request = Some(tile_normal(hub));
                        st.selected_building = Some(hub);
                        st.selected_tile = Some(hub);
                        st.selected_bot = None;
                    } else if let Some((bidx, _)) = hovered_bot.filter(|_| hovered_drone.is_none()) {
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

                // Compact rich entity tooltip, painted inside the map clip rect.
                let hover_text = if let Some((idx, p)) = hovered_landmark {
                    let lm = colony.world.landmarks[idx];
                    Some((
                        p,
                        format!(
                            "{} [Relic +5%] (Click to inspect)",
                            lm.kind.display_name()
                        ),
                    ))
                } else if let Some((idx, p)) = hovered_city {
                    let city = colony.cities()[idx].clone();
                    let bots = colony
                        .bots
                        .iter()
                        .filter(|b| {
                            crate::sim::pathfinding::heuristic(b.tile, city.hub) <= 14
                        })
                        .count();
                    let link = if city.is_capital {
                        "Cap"
                    } else if colony.same_component(colony.core_tile, city.hub) {
                        "Link"
                    } else {
                        "Unlinked"
                    };
                    Some((p, format!("{} ({bots} bots) [{link}]", city.name)))
                } else if let Some((idx, p)) = hovered_drone {
                    let drone = &colony.hover_drones[idx];
                    let status = if drone.target.is_some() {
                        "Building"
                    } else {
                        "Idle"
                    };
                    Some((p, format!("Hover Drone #{} ({status})", drone.id)))
                } else if let Some((bidx, p)) = hovered_bot {
                    let b = &colony.bots[bidx];
                    let eng_pct = ((b.energy / b.max_energy.max(1.0)) * 100.0).round() as u32;
                    let species = colony.display_species_name(b.genome.species_name());
                    let species: String = species
                        .chars()
                        .map(|c| if c.is_ascii() { c } else { '?' })
                        .collect();
                    let mut label = format!(
                        "Bot #{} {} | Gen {} | {}%",
                        b.id, species, b.generation, eng_pct
                    );
                    if b.depth >= 1 {
                        label.push_str(&format!(" D{}", b.depth));
                    }
                    Some((p, label))
                } else {
                    None
                };
                if let Some((p, text)) = hover_text {
                    paint_minimap_tooltip(ctx, &painter, rect, p, text);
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

