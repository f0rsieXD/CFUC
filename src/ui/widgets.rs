// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Reusable interface pieces.

use super::theme::{self, *};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Mesh, Rect, Response, RichText, Sense, Shape,
    StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
};

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(stroke(1.0, BORDER))
        .corner_radius(RADIUS)
        .inner_margin(PAD)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(TEXT_DIM)
}

pub fn small_dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(TEXT_DIM).size(12.0)
}

pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(semibold(size)).color(TEXT)
}

/// An icon glyph, or nothing when the icon font lacks it (labels always
/// accompany icons, so nothing is lost).
pub fn icon(ui: &mut Ui, glyph: char, size: f32, color: Color32) {
    let font = icon_font(size);
    if ui.fonts(|f| f.has_glyph(&font, glyph)) {
        ui.label(RichText::new(glyph).font(font).color(color));
    }
}

pub fn card_title(ui: &mut Ui, glyph: Option<char>, title: &str, subtitle: Option<&str>) {
    ui.horizontal(|ui| {
        if let Some(g) = glyph {
            icon(ui, g, 16.0, TEXT_DIM);
        }
        ui.label(strong(title, 15.0));
    });
    if let Some(s) = subtitle {
        ui.label(small_dim(s));
    }
    ui.add_space(4.0);
}

/// Small status label: a colored dot plus text, on a tinted background.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(12.0), TEXT);
    let size = vec2(galley.size().x + 28.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 11.0, blend(CARD, color, 0.16));
        p.circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.5, color);
        p.galley(pos2(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    }
    resp
}

fn focus_ring(ui: &Ui, rect: Rect, radius: f32, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius + 2.0, stroke(1.5, TEXT), StrokeKind::Outside);
    }
}

/// On/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let (enabled, state) = (ui.is_enabled(), *on);
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, state, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
        let mut track = blend(MUTED_HI, ACCENT, t);
        if resp.hovered() {
            track = blend(track, TEXT, 0.08);
        }
        if !enabled {
            track = blend(track, CARD, 0.5);
        }
        let p = ui.painter();
        p.rect_filled(rect, 11.0, track);
        let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
        p.circle_filled(pos2(x, rect.center().y), 8.0, if enabled { TEXT } else { TEXT_DIM });
        focus_ring(ui, rect, 11.0, &resp);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A switch with a label and an optional explanation underneath.
pub fn toggle_row(ui: &mut Ui, on: &mut bool, label: &str, hint: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        changed = toggle(ui, on).changed();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(label);
            if !hint.is_empty() {
                ui.label(small_dim(hint));
            }
        });
    });
    changed
}

/// A row of mutually exclusive choices.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new().fill(SIDEBAR).corner_radius(10).inner_margin(3).stroke(stroke(1.0, BORDER)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (option, label) in options {
                let selected = *value == *option;
                let galley = ui.painter().layout_no_wrap(label.to_string(), regular(14.0), TEXT);
                let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 28.0), Sense::click());
                resp.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, selected, *label));
                if ui.is_rect_visible(rect) {
                    let fill = if selected {
                        ACCENT
                    } else if resp.hovered() {
                        MUTED_HI
                    } else {
                        Color32::TRANSPARENT
                    };
                    let p = ui.painter();
                    p.rect_filled(rect, 8.0, fill);
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        if selected { semibold(14.0) } else { regular(14.0) },
                        if selected { ON_ACCENT } else { TEXT },
                    );
                    focus_ring(ui, rect, 8.0, &resp);
                }
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !selected {
                    *value = *option;
                    changed = true;
                }
            }
        });
    });
    changed
}

fn painted_button(ui: &mut Ui, text: &str, fill: Color32, hover: Color32, ink: Color32, font: egui::FontId) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, ink);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, text));
    if ui.is_rect_visible(rect) {
        let mut bg = if resp.hovered() || resp.has_focus() { hover } else { fill };
        if resp.is_pointer_button_down_on() {
            bg = blend(bg, BG, 0.2);
        }
        let (bg, ink) = if enabled { (bg, ink) } else { (MUTED, TEXT_DIM) };
        let p = ui.painter();
        p.rect_filled(rect, 8.0, bg);
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, ink);
        focus_ring(ui, rect, 8.0, &resp);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// The one prominent action of a card.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    painted_button(ui, text, ACCENT, blend(ACCENT, TEXT, 0.18), ON_ACCENT, semibold(14.0))
}

pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    painted_button(ui, text, MUTED_HI, BORDER_STRONG, TEXT, regular(14.0))
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    painted_button(ui, text, blend(CARD, DANGER, 0.3), blend(CARD, DANGER, 0.45), TEXT, regular(14.0))
}

/// Horizontal fill bar, 0..=1.
pub fn bar(ui: &mut Ui, fraction: f32, size: Vec2, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let r = size.y / 2.0;
        let p = ui.painter();
        p.rect_filled(rect, r, MUTED);
        let w = rect.width() * fraction.clamp(0.0, 1.0);
        if w > 0.5 {
            p.rect_filled(Rect::from_min_size(rect.min, vec2(w.max(size.y), size.y)), r, color);
        }
    }
}

/// Tiny trend line. `range` fixes the vertical scale; otherwise it adapts.
pub fn sparkline(ui: &mut Ui, values: &[f32], size: Vec2, color: Color32, range: Option<(f32, f32)>) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) || values.len() < 2 {
        return;
    }
    let (lo, hi) = range.unwrap_or_else(|| {
        let lo = values.iter().copied().fold(f32::MAX, f32::min);
        let hi = values.iter().copied().fold(f32::MIN, f32::max);
        let pad = ((hi - lo) * 0.15).max(1.0);
        (lo - pad, hi + pad)
    });
    let span = (hi - lo).max(0.001);
    let n = values.len();
    let pts: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + rect.width() * i as f32 / (n - 1) as f32;
            let y = rect.bottom() - rect.height() * ((v - lo) / span).clamp(0.0, 1.0);
            pos2(x, y)
        })
        .collect();
    let mut mesh = Mesh::default();
    let top = color.gamma_multiply(0.22);
    for (i, p) in pts.iter().enumerate() {
        mesh.colored_vertex(*p, top);
        mesh.colored_vertex(pos2(p.x, rect.bottom()), Color32::TRANSPARENT);
        if i > 0 {
            let b = (i * 2) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b, b + 1);
        }
    }
    let p = ui.painter();
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(pts, stroke(1.5, color)));
}

/// A strip of colors, used for palette swatches and the lighting preview.
pub fn color_strip(ui: &mut Ui, colors: &[[u8; 3]], size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) && !colors.is_empty() {
        let p = ui.painter().with_clip_rect(rect);
        let w = rect.width() / colors.len() as f32;
        for (i, c) in colors.iter().enumerate() {
            let x = rect.left() + w * i as f32;
            p.rect_filled(
                Rect::from_min_max(pos2(x, rect.top()), pos2(x + w + 0.5, rect.bottom())),
                0.0,
                Color32::from_rgb(c[0], c[1], c[2]),
            );
        }
        ui.painter().rect_stroke(rect, 6.0, stroke(1.0, BORDER_STRONG), StrokeKind::Inside);
    }
    resp
}

pub const CURVE_T_MIN: f32 = 20.0;
pub const CURVE_T_MAX: f32 = 100.0;
pub const CURVE_MAX_POINTS: usize = 10;

/// Interactive fan curve. Drag points, double-click empty space to add one,
/// right-click a point to remove it. `marker` shows the live operating point
/// as (temperature, duty). Returns true when the curve changed.
pub fn curve_editor(ui: &mut Ui, points: &mut Vec<[f32; 2]>, marker: Option<(f32, f32)>, height: f32) -> bool {
    let mut changed = false;
    let (rect, bg) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let plot = Rect::from_min_max(rect.min + vec2(44.0, 12.0), rect.max - vec2(14.0, 28.0));
    let to_screen = |p: [f32; 2]| {
        pos2(
            egui::remap_clamp(p[0], CURVE_T_MIN..=CURVE_T_MAX, plot.left()..=plot.right()),
            egui::remap_clamp(p[1], 0.0..=100.0, plot.bottom()..=plot.top()),
        )
    };
    let from_screen = |pos: egui::Pos2| {
        [
            egui::remap_clamp(pos.x, plot.left()..=plot.right(), CURVE_T_MIN..=CURVE_T_MAX).round(),
            egui::remap_clamp(pos.y, plot.bottom()..=plot.top(), 0.0..=100.0).round(),
        ]
    };

    points.sort_by(|a, b| a[0].total_cmp(&b[0]));

    // Point handles sit on top of the background and take the pointer first.
    let mut remove = None;
    let mut hovered: Option<usize> = None;
    for i in 0..points.len() {
        let center = to_screen(points[i]);
        let resp = ui
            .interact(Rect::from_center_size(center, Vec2::splat(24.0)), bg.id.with(("pt", i)), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let mut v = from_screen(pos);
                let lo = if i > 0 { points[i - 1][0] + 1.0 } else { CURVE_T_MIN };
                let hi = if i + 1 < points.len() { points[i + 1][0] - 1.0 } else { CURVE_T_MAX };
                if lo <= hi {
                    v[0] = v[0].clamp(lo, hi);
                    if points[i] != v {
                        points[i] = v;
                        changed = true;
                    }
                }
            }
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if resp.hovered() || resp.dragged() {
            hovered = Some(i);
        }
        if resp.secondary_clicked() && points.len() > 2 {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        points.remove(i);
        changed = true;
        hovered = None;
    }
    if bg.double_clicked() && points.len() < CURVE_MAX_POINTS {
        if let Some(pos) = bg.interact_pointer_pos().filter(|p| plot.expand(6.0).contains(*p)) {
            let v = from_screen(pos);
            if points.iter().all(|p| (p[0] - v[0]).abs() >= 1.0) {
                points.push(v);
                points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                changed = true;
            }
        }
    }

    if !ui.is_rect_visible(rect) {
        return changed;
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 10.0, SIDEBAR);
    p.rect_stroke(rect, 10.0, stroke(1.0, BORDER), StrokeKind::Inside);

    // Grid and axis labels.
    let grid = stroke(1.0, BORDER.gamma_multiply(0.7));
    let mut t = CURVE_T_MIN;
    while t <= CURVE_T_MAX {
        let x = to_screen([t, 0.0]).x;
        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], grid);
        p.text(pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{t:.0}°"), regular(12.0), TEXT_DIM);
        t += 10.0;
    }
    for d in [0.0, 25.0, 50.0, 75.0, 100.0] {
        let y = to_screen([CURVE_T_MIN, d]).y;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], grid);
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{d:.0}%"), regular(12.0), TEXT_DIM);
    }

    // The curve, extended flat to both edges like the engine evaluates it.
    if let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) {
        let mut line = Vec::with_capacity(points.len() + 2);
        line.push(to_screen([CURVE_T_MIN, first[1]]));
        line.extend(points.iter().map(|pt| to_screen(*pt)));
        line.push(to_screen([CURVE_T_MAX, last[1]]));

        let mut mesh = Mesh::default();
        let top = ACCENT.gamma_multiply(0.20);
        for (i, pt) in line.iter().enumerate() {
            mesh.colored_vertex(*pt, top);
            mesh.colored_vertex(pos2(pt.x, plot.bottom()), ACCENT.gamma_multiply(0.02));
            if i > 0 {
                let b = (i * 2) as u32;
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b - 1, b, b + 1);
            }
        }
        p.add(Shape::mesh(mesh));
        p.add(Shape::line(line, stroke(2.0, ACCENT)));
    }

    // Live operating point.
    if let Some((temp, duty)) = marker {
        let m = to_screen([temp, duty]);
        p.line_segment([pos2(m.x, plot.top()), pos2(m.x, plot.bottom())], stroke(1.0, TEXT_DIM));
        p.circle_filled(m, 5.0, TEXT);
        p.circle_stroke(m, 5.0, stroke(2.0, BG));
        let label = format!("now {temp:.0}° → {duty:.0}%");
        let left = m.x > plot.center().x;
        p.text(
            pos2(if left { m.x - 8.0 } else { m.x + 8.0 }, plot.top() + 2.0),
            if left { Align2::RIGHT_TOP } else { Align2::LEFT_TOP },
            label,
            regular(12.0),
            TEXT,
        );
    }

    for (i, pt) in points.iter().enumerate() {
        let c = to_screen(*pt);
        let hot = hovered == Some(i);
        p.circle_filled(c, if hot { 7.5 } else { 6.0 }, if hot { TEXT } else { ACCENT });
        p.circle_stroke(c, if hot { 7.5 } else { 6.0 }, stroke(2.0, BG));
        if hot {
            let above = c.y > plot.top() + 28.0;
            p.text(
                pos2(c.x, if above { c.y - 12.0 } else { c.y + 12.0 }),
                if above { Align2::CENTER_BOTTOM } else { Align2::CENTER_TOP },
                format!("{:.0}° → {:.0}%", pt[0], pt[1]),
                theme::semibold(12.0),
                TEXT,
            );
        }
    }
    changed
}
