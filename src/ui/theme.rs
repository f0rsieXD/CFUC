// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Colors, fonts and widget styling. Every color used by the interface is
//! defined here, nowhere else.

use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x0B, 0x11, 0x20);
pub const CARD: Color32 = Color32::from_rgb(0x1B, 0x23, 0x36);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x22, 0x2C, 0x43);
pub const MUTED: Color32 = Color32::from_rgb(0x27, 0x2F, 0x42);
pub const MUTED_HI: Color32 = Color32::from_rgb(0x33, 0x3D, 0x55);
pub const BORDER: Color32 = Color32::from_rgb(0x2E, 0x3A, 0x52);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
pub const TEXT: Color32 = Color32::from_rgb(0xF8, 0xFA, 0xFC);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
pub const ACCENT: Color32 = Color32::from_rgb(0x22, 0xC5, 0x5E);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0x15, 0x80, 0x3D);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const DANGER: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
pub const WARN: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const CPU: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
pub const GPU: Color32 = Color32::from_rgb(0xA7, 0x8B, 0xFA);
pub const BOARD: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);

/// Spacing scale (dense dashboard): 4 / 8 / 12 / 16 / 24.
pub const GAP: f32 = 12.0;
pub const PAD: i8 = 16;
pub const RADIUS: u8 = 12;

const SEMIBOLD: &str = "semibold";
const ICONS: &str = "icons";

/// Typed constructor (keeps line widths unambiguously `f32`).
pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke { width, color }
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

/// Glyphs from Segoe Fluent Icons / Segoe MDL2 Assets.
pub mod icon {
    pub const HOME: char = '\u{E80F}';
    pub const COOLING: char = '\u{E9CA}';
    pub const LIGHTING: char = '\u{E790}';
    pub const DEVICES: char = '\u{E950}';
    pub const SETTINGS: char = '\u{E713}';
    pub const CHECK: char = '\u{E73E}';
    pub const WARNING: char = '\u{E7BA}';
    pub const INFO: char = '\u{E946}';
    pub const SHIELD: char = '\u{EA18}';
}

fn load(name: &str) -> Option<Vec<u8>> {
    let root = std::env::var_os("SystemRoot")?;
    std::fs::read(std::path::Path::new(&root).join("Fonts").join(name)).ok()
}

/// Installs fonts and the visual style. Uses the system's Segoe UI so the
/// app looks native; falls back to egui's bundled font when it is missing.
pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();

    let mut body = fallback.clone();
    if let Some(bytes) = load("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        body.insert(0, "segoe".into());
    }
    let mut strong = body.clone();
    if let Some(bytes) = load("seguisb.ttf") {
        fonts.font_data.insert("segoe-sb".into(), Arc::new(egui::FontData::from_owned(bytes)));
        strong.insert(0, "segoe-sb".into());
    }
    let mut icons = body.clone();
    if let Some(bytes) = load("SegoeIcons.ttf").or_else(|| load("segmdl2.ttf")) {
        fonts.font_data.insert("segoe-icons".into(), Arc::new(egui::FontData::from_owned(bytes)));
        icons.insert(0, "segoe-icons".into());
    }
    fonts.families.insert(FontFamily::Proportional, body);
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), strong);
    fonts.families.insert(FontFamily::Name(ICONS.into()), icons);
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Small, regular(12.0)),
        (TextStyle::Body, regular(14.0)),
        (TextStyle::Button, regular(14.0)),
        (TextStyle::Heading, semibold(20.0)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(40.0, 30.0);
    style.spacing.slider_width = 200.0;
    style.spacing.combo_width = 170.0;
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.spacing.scroll.bar_width = 8.0;
    style.interaction.selectable_labels = false;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = SIDEBAR;
    v.faint_bg_color = MUTED;
    v.hyperlink_color = ACCENT;
    v.window_corner_radius = RADIUS.into();
    v.menu_corner_radius = 8.into();
    v.window_stroke = stroke(1.0, BORDER_STRONG);
    v.slider_trailing_fill = true;
    v.selection.bg_fill = ACCENT_DEEP;
    v.selection.stroke = stroke(1.5, TEXT);

    let radius = 8.into();
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = stroke(1.0, BORDER);
    w.noninteractive.fg_stroke = stroke(1.0, TEXT);
    w.noninteractive.corner_radius = radius;
    w.inactive.bg_fill = MUTED_HI;
    w.inactive.weak_bg_fill = MUTED;
    w.inactive.bg_stroke = stroke(1.0, BORDER);
    w.inactive.fg_stroke = stroke(1.0, TEXT);
    w.inactive.corner_radius = radius;
    w.hovered.bg_fill = BORDER_STRONG;
    w.hovered.weak_bg_fill = MUTED_HI;
    w.hovered.bg_stroke = stroke(1.0, BORDER_STRONG);
    w.hovered.fg_stroke = stroke(1.5, TEXT);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = BORDER_STRONG;
    w.active.weak_bg_fill = MUTED_HI;
    w.active.bg_stroke = stroke(1.0, ACCENT);
    w.active.fg_stroke = stroke(1.5, TEXT);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;
    w.open = w.hovered;
    ctx.set_style(style);
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}
