use super::*;

fn whole_number(value: f32) -> String {
    score::commas(value.max(0.0) as u64)
}

fn explored_percent(value: f32) -> String {
    format!("{value:.1}%")
}

fn value_range(values: &[f32]) -> Option<(f32, f32)> {
    values.first().map(|first| {
        values
            .iter()
            .skip(1)
            .fold((*first, *first), |(lo, hi), value| {
                (lo.min(*value), hi.max(*value))
            })
    })
}

fn paint_series_chart(
    ui: &mut egui::Ui,
    title: &str,
    values: &[f32],
    color: Color32,
    fixed_range: Option<(f32, f32)>,
    format_value: fn(f32) -> String,
) {
    let (card, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), 125.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(
        card,
        5.0,
        Color32::from_rgba_unmultiplied(8, 12, 20, 210),
    );
    painter.rect_stroke(
        card,
        5.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(90, 110, 140, 150)),
        egui::StrokeKind::Inside,
    );

    let current = values.last().copied().unwrap_or(0.0);
    painter.text(
        egui::pos2(card.left() + 7.0, card.top() + 5.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::monospace(10.0),
        color,
    );
    painter.text(
        egui::pos2(card.right() - 7.0, card.top() + 5.0),
        egui::Align2::RIGHT_TOP,
        format_value(current),
        egui::FontId::monospace(10.0),
        Color32::from_rgb(235, 240, 248),
    );
    let range_text = if let Some((lo, hi)) = value_range(values) {
        format!("min {}  max {}", format_value(lo), format_value(hi))
    } else {
        "min --  max --".to_string()
    };
    painter.text(
        egui::pos2(card.left() + 7.0, card.top() + 19.0),
        egui::Align2::LEFT_TOP,
        range_text,
        egui::FontId::monospace(8.5),
        Color32::from_rgb(140, 155, 175),
    );

    let plot = egui::Rect::from_min_max(
        egui::pos2(card.left() + 8.0, card.top() + 36.0),
        egui::pos2(card.right() - 8.0, card.bottom() - 6.0),
    );
    for fraction in [0.25, 0.5, 0.75] {
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 85, 105, 100)),
        );
    }

    if values.len() < 2 {
        painter.text(
            plot.center(),
            egui::Align2::CENTER_CENTER,
            "Collecting telemetry...",
            egui::FontId::monospace(10.0),
            Color32::from_rgb(140, 155, 175),
        );
        return;
    }

    let (lo, hi) = fixed_range.unwrap_or_else(|| value_range(values).unwrap_or((0.0, 1.0)));
    let span = if hi > lo { hi - lo } else { 1.0 };
    let points: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = plot.left() + plot.width() * index as f32 / (values.len() - 1) as f32;
            let y = plot.bottom() - plot.height() * ((*value - lo) / span).clamp(0.0, 1.0);
            Pos2::new(x, y)
        })
        .collect();

    let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 48);
    for pair in points.windows(2) {
        let quad = vec![
            pair[0],
            pair[1],
            Pos2::new(pair[1].x, plot.bottom()),
            Pos2::new(pair[0].x, plot.bottom()),
        ];
        painter.add(egui::Shape::convex_polygon(quad, fill_col, Stroke::NONE));
        painter.line_segment([pair[0], pair[1]], Stroke::new(2.0, color));
    }

    let latest = *points.last().unwrap_or(&plot.center());
    painter.circle_filled(
        latest,
        5.0,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 65),
    );
    painter.circle_filled(latest, 2.5, color);

    if response.hovered()
        && let Some(pointer) = ui.ctx().pointer_hover_pos()
    {
        let index = (((pointer.x - plot.left()) / plot.width().max(1.0))
            * (values.len() - 1) as f32)
            .round()
            .clamp(0.0, (values.len() - 1) as f32) as usize;
        let point = points[index];
        let crosshair = Color32::from_rgba_unmultiplied(220, 230, 245, 150);
        painter.line_segment(
            [egui::pos2(point.x, plot.top()), egui::pos2(point.x, plot.bottom())],
            Stroke::new(1.0, crosshair),
        );
        painter.line_segment(
            [egui::pos2(plot.left(), point.y), egui::pos2(plot.right(), point.y)],
            Stroke::new(1.0, crosshair),
        );
        painter.circle_filled(point, 3.0, Color32::WHITE);
        painter.text(
            egui::pos2(
                point.x.clamp(plot.left() + 42.0, plot.right() - 42.0),
                plot.top() + 4.0,
            ),
            egui::Align2::CENTER_TOP,
            format_value(values[index]),
            egui::FontId::monospace(9.0),
            Color32::WHITE,
        );
    }
}

pub(super) fn overview_telemetry_tab(
    ui: &mut egui::Ui,
    colony: &Colony,
    st: &HudState,
) {
    let legacy = colony.sector_index.saturating_sub(1) * 15;
    let sector_text = if colony.sector_index > 1 {
        format!("Sector #{} (+{}% Legacy)", colony.sector_index, legacy)
    } else {
        format!("Sector #{}: Base Sector", colony.sector_index)
    };
    let relics = colony.discovered_landmark_count();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("EMPIRE MULTIPLIERS")
                .strong()
                .size(10.0)
                .color(Color32::from_rgb(255, 210, 95)),
        );
        ui.label(
            RichText::new(sector_text)
                .size(10.0)
                .color(Color32::from_rgb(215, 160, 255)),
        );
        ui.label(
            RichText::new(format!(
                "Dyson: {}/24 (+{}% Speed)",
                colony.dyson_nodes,
                colony.dyson_nodes * 5
            ))
            .size(10.0)
            .color(Color32::from_rgb(255, 210, 95)),
        );
        ui.label(
            RichText::new(format!("Relics: {relics}/6 (+{}%)", relics * 5))
                .size(10.0)
                .color(Color32::from_rgb(255, 200, 85)),
        );
        ui.label(
            RichText::new(format!(
                "Drones: {}/4  Recon: {}/3",
                colony.hover_drones.len(),
                colony.recon_satellites
            ))
            .size(10.0)
            .color(Color32::from_rgb(120, 220, 255)),
        );
    });
    ui.add_space(6.0);

    let history: Vec<f32> = st
        .score_hist
        .history
        .iter()
        .map(|&value| value as f32)
        .collect();
    let population: Vec<f32> = st
        .score_hist
        .population_history
        .iter()
        .map(|&value| value as f32)
        .collect();
    let explored = &st.score_hist.explored_history;
    let technology: Vec<f32> = st
        .score_hist
        .technology_history
        .iter()
        .map(|&value| value as f32)
        .collect();

    ui.columns(2, |columns| {
        paint_series_chart(
            &mut columns[0],
            "CIV SCORE",
            &history,
            Color32::from_rgb(255, 200, 85),
            None,
            whole_number,
        );
        columns[0].add_space(6.0);
        paint_series_chart(
            &mut columns[0],
            "POPULATION (BOTS)",
            &population,
            Color32::from_rgb(105, 235, 145),
            None,
            whole_number,
        );
        paint_series_chart(
            &mut columns[1],
            "PLANET EXPLORED (%)",
            explored,
            Color32::from_rgb(90, 225, 255),
            Some((0.0, 100.0)),
            explored_percent,
        );
        columns[1].add_space(6.0);
        paint_series_chart(
            &mut columns[1],
            "TECH & INDUSTRY",
            &technology,
            Color32::from_rgb(185, 130, 255),
            None,
            whole_number,
        );
    });
}
