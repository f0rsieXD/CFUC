// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! The five pages.

use super::theme::*;
use super::widgets::{self, *};
use super::{CoolingTab, Page, ProfileBase, UiState};
use crate::autostart;
use crate::config::{
    builtin_palettes, Category, Config, CustomProfile, Effect, FanMode, Palette, Profile, ZoneConfig, MAX_PROFILES,
    MAX_PROFILE_NAME,
};
use crate::curve::{self, Thermal};
use crate::engine::{self, Cmd, FanState, Origin, Shared, Snapshot, TempKind, TempState};
use crate::hw::gpu::Vendor;
use crate::hw::{aura, hid, mystic};
use crate::rgb;
use crate::takeover::{self, Kind};
use eframe::egui::{self, vec2, Align, Color32, CursorIcon, Layout, Margin, RichText, Sense, StrokeKind, Ui};
use std::sync::Arc;
use std::time::Duration;

// ---------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------

fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(Margin { right: 12, ..Margin::ZERO }).show(ui, add);
    });
}

/// Lays `count` items out in as many equal columns as fit.
fn grid(ui: &mut Ui, count: usize, min_width: f32, mut add: impl FnMut(&mut Ui, usize)) {
    if count == 0 {
        return;
    }
    let cols = (((ui.available_width() + GAP) / (min_width + GAP)).floor() as usize).clamp(1, 4);
    for row in 0..count.div_ceil(cols) {
        ui.columns(cols, |columns| {
            for (k, column) in columns.iter_mut().enumerate() {
                let i = row * cols + k;
                if i < count {
                    add(column, i);
                }
            }
        });
        ui.add_space(GAP - 8.0);
    }
}

fn banner(ui: &mut Ui, color: Color32, glyph: char, text: &str) {
    egui::Frame::new()
        .fill(blend(BG, color, 0.14))
        .stroke(stroke(1.0, blend(BG, color, 0.55)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::icon(ui, glyph, 16.0, color);
                ui.add(egui::Label::new(RichText::new(text).color(TEXT)).wrap());
            });
        });
    ui.add_space(GAP - 8.0);
}

/// Safety advice about games with anti-cheat, shown at the top of the
/// Dashboard at all times (it cannot be dismissed on purpose).
fn anticheat_notice(ui: &mut Ui, st: &mut UiState) {
    egui::Frame::new()
        .fill(blend(BG, WARN, 0.14))
        .stroke(stroke(1.0, blend(BG, WARN, 0.55)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::icon(ui, icon::SHIELD, 18.0, WARN);
                ui.label(strong("Playing a game with anti-cheat? Close CFUC first.", 16.0));
            });
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "For your safety, do not use CFUC and do not leave it running while you play games with anti-cheat, \
                         above all kernel anti-cheats (Riot Vanguard, FACEIT, Easy Anti-Cheat, BattlEye and similar) and any \
                         anti-cheat that constantly checks your running apps and processes. Quit CFUC from the tray icon \
                         before you start the game (closing the window only hides it); your fans then go back to the BIOS. \
                         CFUC also pauses itself when it detects an anti-cheat, but that is only a safety net and cannot \
                         guarantee anything.",
                    )
                    .color(TEXT),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            if ui.link("Anti-cheat settings and details").clicked() {
                st.page = Page::Settings;
            }
        });
    ui.add_space(GAP - 8.0);
}

fn category_rank(c: Category) -> usize {
    Category::ALL.iter().position(|x| *x == c).unwrap_or(usize::MAX)
}

/// Fans worth showing: a tachometer signal was seen, or we control them.
fn visible_fans<'a>(cfg: &Config, snap: &'a Snapshot) -> Vec<&'a FanState> {
    let mut fans: Vec<&FanState> = snap
        .fans
        .iter()
        .filter(|f| f.controlled || cfg.fans.get(&f.id).is_some_and(|c| c.seen || c.mode != FanMode::Auto))
        .collect();
    fans.sort_by_key(|f| (cfg.fans.get(&f.id).map(|c| category_rank(c.category)).unwrap_or(usize::MAX), f.id.clone()));
    fans
}

fn mode_text(cfg: &Config, f: &FanState, paused: bool) -> (&'static str, Color32) {
    if paused {
        // The fan is on automatic whatever it is set to; the setting comes back on resume.
        return ("Paused", WARN);
    }
    match cfg.fans.get(&f.id).map(|c| c.mode) {
        Some(FanMode::Curve) => ("Curve", ACCENT),
        Some(FanMode::Fixed) => ("Fixed", CPU),
        _ => ("Automatic", TEXT_DIM),
    }
}

fn rpm_text(f: &FanState) -> String {
    match f.rpm {
        Some(0) => "Stopped".into(),
        Some(v) => format!("{v} RPM"),
        None => "No speed signal".into(),
    }
}

// ---------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------

pub fn dashboard(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    scroll(ui, |ui| {
        anticheat_notice(ui, st);
        if snap.tick == 0 {
            ui.label(dim("Scanning hardware…"));
            return;
        }
        if let Some(f) = &snap.failsafe {
            banner(ui, DANGER, icon::WARNING, f);
        }
        if let Some(reason) = &snap.paused {
            banner(
                ui,
                WARN,
                icon::SHIELD,
                &format!(
                    "CFUC is paused ({reason}). Your fans are back under BIOS and graphics-card control and CFUC has closed its hardware access. It resumes about 10 seconds after the anti-cheat closes."
                ),
            );
            if snap.paused_by_user {
                if primary_button(ui, "Resume now").clicked() {
                    shared.send(Cmd::SetManualPause(false));
                }
                ui.add_space(GAP - 8.0);
            }
        }
        for note in &snap.system.notes {
            banner(ui, WARN, icon::INFO, note);
        }
        if !cfg.onboarded {
            setup_card(ui, st, cfg, snap, shared);
            ui.add_space(GAP - 8.0);
        }

        let temps: Vec<&TempState> = snap.temps.iter().filter(|t| t.primary).collect();
        grid(ui, temps.len(), 200.0, |ui, i| temp_tile(ui, st, snap, temps[i]));

        ui.add_space(4.0);
        ui.label(strong("Fans", 16.0));
        let fans = visible_fans(cfg, snap);
        if fans.is_empty() {
            card(ui, |ui| {
                ui.label(dim("No fans found yet. Open Devices to see what was detected and why."));
            });
        }
        let mut open = None;
        grid(ui, fans.len(), 240.0, |ui, i| {
            if fan_tile(ui, cfg, fans[i], snap.paused.is_some()) {
                open = Some(fans[i].id.clone());
            }
        });
        if let Some(id) = open {
            st.selected_fan = Some(id);
            st.page = Page::Cooling;
        }
    });
}

fn temp_tile(ui: &mut Ui, st: &UiState, snap: &Snapshot, t: &TempState) {
    let (line, limit) = match t.kind {
        TempKind::Cpu => (CPU, snap.system.cpu_limit),
        TempKind::Gpu => (GPU, 93.0),
        TempKind::Board => (BOARD, 90.0),
    };
    card(ui, |ui| {
        ui.set_min_height(132.0);
        ui.horizontal(|ui| {
            ui.label(small_dim(t.label.to_uppercase()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(v) = t.value {
                    let (word, color) = if v >= limit - 5.0 {
                        ("Hot", DANGER)
                    } else if v >= limit - 20.0 {
                        ("Warm", WARN)
                    } else {
                        ("Normal", ACCENT)
                    };
                    pill(ui, word, color);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let text = t.value.map(|v| format!("{v:.0}")).unwrap_or_else(|| "–".into());
            ui.label(RichText::new(text).font(semibold(34.0)).color(TEXT));
            ui.label(dim("°C"));
        });
        let detail = match t.kind {
            TempKind::Cpu => format!("Limit {:.0} °C", snap.system.cpu_limit),
            TempKind::Gpu => match (snap.gpu_load, snap.gpu_power) {
                (Some(l), Some(p)) => format!("Load {l:.0} % · {p:.0} W"),
                (Some(l), None) => format!("Load {l:.0} %"),
                _ => String::new(),
            },
            TempKind::Board => "Motherboard sensor".to_string(),
        };
        ui.label(small_dim(detail));
        let w = ui.available_width();
        sparkline(ui, &st.series(&format!("t:{}", t.id)), vec2(w, 28.0), line, None);
    });
}

/// Returns true when the tile was clicked.
fn fan_tile(ui: &mut Ui, cfg: &Config, f: &FanState, paused: bool) -> bool {
    let fc = cfg.fans.get(&f.id);
    let name = fc.map(|c| c.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(&f.hw_label);
    let (mode, mode_color) = mode_text(cfg, f, paused);
    let inner = egui::Frame::new()
        .fill(CARD)
        .stroke(stroke(1.0, BORDER))
        .corner_radius(RADIUS)
        .inner_margin(PAD)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(104.0);
            ui.horizontal(|ui| {
                ui.label(strong(name, 14.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    pill(ui, mode, mode_color);
                });
            });
            ui.label(small_dim(format!("{} · {}", fc.map(|c| c.category.label()).unwrap_or("Unassigned"), f.hw_label)));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                match f.rpm {
                    Some(v) if v > 0 => {
                        ui.label(RichText::new(v.to_string()).font(semibold(26.0)).color(TEXT));
                        ui.label(dim("RPM"));
                    }
                    Some(_) => {
                        ui.label(RichText::new("Stopped").font(semibold(20.0)).color(TEXT_DIM));
                    }
                    None => {
                        ui.label(RichText::new("No signal").font(semibold(20.0)).color(TEXT_DIM));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(d) = f.duty {
                        ui.label(RichText::new(format!("{d:.0} %")).color(TEXT));
                    }
                });
            });
            let w = ui.available_width();
            bar(ui, f.duty.unwrap_or(0.0) / 100.0, vec2(w, 6.0), mode_color);
            if let Some(why) = &f.problem {
                // The driver refused the speed CFUC asked for: say why, in the tile itself.
                ui.add(egui::Label::new(RichText::new(why).size(12.0).color(WARN)).wrap());
            }
        });
    let resp = inner.response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_stroke(resp.rect, RADIUS, stroke(1.0, ACCENT), StrokeKind::Inside);
    }
    resp.on_hover_text("Open in Cooling").clicked()
}

fn step(ui: &mut Ui, number: usize, done: bool, title: &str, detail: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        let p = ui.painter();
        p.circle_filled(rect.center(), 13.0, if done { ACCENT } else { MUTED_HI });
        let font = icon_font(13.0);
        if done && ui.fonts(|f| f.has_glyph(&font, icon::CHECK)) {
            p.text(rect.center(), egui::Align2::CENTER_CENTER, icon::CHECK, font, ON_ACCENT);
        } else {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                number,
                semibold(13.0),
                if done { ON_ACCENT } else { TEXT },
            );
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(strong(title, 14.0));
            ui.add(egui::Label::new(small_dim(detail)).wrap());
            ui.add_space(4.0);
            add(ui);
        });
    });
    ui.add_space(6.0);
}

fn setup_card(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    card(ui, |ui| {
        card_title(ui, None, "Set up CFUC", Some("Three steps. Until you finish them, CFUC only watches and changes nothing."));

        // 1. other software
        let running: Vec<&takeover::Conflict> = snap.conflicts.iter().filter(|c| c.running).collect();
        let names: Vec<String> = running.iter().map(|c| c.name.clone()).collect();
        let detail = if running.is_empty() {
            "No other fan or lighting software is running.".to_string()
        } else {
            let mut labels: Vec<&str> = running.iter().map(|c| c.label.as_str()).collect();
            labels.dedup();
            format!("Running now: {}. They would fight CFUC over the same hardware.", labels.join(", "))
        };
        step(ui, 1, running.is_empty(), "Take control from other software", &detail, |ui| {
            if !running.is_empty() {
                ui.add_enabled_ui(!snap.busy, |ui| {
                    if primary_button(ui, "Take control").clicked() {
                        for n in &names {
                            if !cfg.takeover.targets.contains(n) {
                                cfg.takeover.targets.push(n.clone());
                            }
                        }
                        shared.send(Cmd::TakeControl(names.clone()));
                    }
                });
            }
        });

        // 2. measure
        let measured = cfg.fans.values().any(|f| f.calibration.is_some());
        step(
            ui,
            2,
            measured,
            "Detect and measure your fans",
            "Runs every motherboard fan from 100 % down to 20 % for about 45 seconds to learn which headers are in use and how each fan responds.",
            |ui| match &snap.calibration {
                Some(p) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::ProgressBar::new(p.fraction).desired_width(260.0).text(p.text.clone()));
                        if secondary_button(ui, "Cancel").clicked() {
                            shared.send(Cmd::CancelCalibration);
                        }
                    });
                }
                None => {
                    let label = if measured { "Measure again" } else { "Detect fans" };
                    let clicked = if measured { secondary_button(ui, label).clicked() } else { primary_button(ui, label).clicked() };
                    if clicked {
                        shared.send(Cmd::Calibrate);
                    }
                }
            },
        );

        // 3. curves
        let mut finished = false;
        step(
            ui,
            3,
            false,
            "Apply optimized curves",
            "Builds a curve for every detected fan from its measured speed range and the temperature limits of your CPU and graphics card.",
            |ui| {
                ui.horizontal(|ui| {
                    segmented(
                        ui,
                        &mut st.setup_profile,
                        &[(Profile::Silent, "Silent"), (Profile::Balanced, "Balanced"), (Profile::Performance, "Performance")],
                    );
                    if primary_button(ui, "Apply and finish").clicked() {
                        finished = true;
                    }
                });
            },
        );
        if finished {
            let n = engine::apply_recommended(cfg, snap, st.setup_profile);
            cfg.onboarded = true;
            st.toast(format!("{} curves applied to {n} fans", st.setup_profile.label()));
        }
        if ui.link("Skip setup and configure by hand").clicked() {
            cfg.onboarded = true;
        }
    });
}

// ---------------------------------------------------------------------------
// Cooling
// ---------------------------------------------------------------------------

pub fn cooling(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    if snap.tick == 0 {
        ui.label(dim("Scanning hardware…"));
        return;
    }
    ui.horizontal(|ui| {
        segmented(ui, &mut st.cooling_tab, &[(CoolingTab::Fans, "Fans"), (CoolingTab::Profiles, "Profiles")]);
        if !cfg.profiles.is_empty() {
            let active = cfg.profiles.iter().find(|p| p.is_active(cfg)).map(|p| p.name.clone());
            if let Some(name) = active {
                ui.add_space(8.0);
                ui.label(small_dim(format!("Profile in use: {name}")));
            }
        }
    });
    ui.add_space(6.0);
    if st.cooling_tab == CoolingTab::Profiles {
        profiles_tab(ui, st, cfg, snap);
        return;
    }
    if keep_possible(snap) {
        let hint = keep_curves_hint(cfg, snap);
        toggle_row(ui, &mut cfg.general.keep_curves_on_exit, "Keep my fan curves running after CFUC closes", &hint);
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        ui.label(dim("Optimize every fan:"));
        for profile in Profile::ALL {
            let hint = match profile {
                Profile::Silent => "Stays slow longer and ramps gently",
                Profile::Balanced => "Even response for everyday use",
                Profile::Performance => "Higher floor, earlier and faster ramp",
            };
            if secondary_button(ui, profile.label()).on_hover_text(hint).clicked() {
                let n = engine::apply_recommended(cfg, snap, profile);
                st.toast(format!("{} curves applied to {n} fans", profile.label()));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            match &snap.calibration {
                Some(_) => {
                    if secondary_button(ui, "Cancel detection").clicked() {
                        shared.send(Cmd::CancelCalibration);
                    }
                }
                None => {
                    if secondary_button(ui, "Detect fans")
                        .on_hover_text("Runs every motherboard fan from 100 % down to 20 % (about 45 seconds) to measure it")
                        .clicked()
                    {
                        shared.send(Cmd::Calibrate);
                    }
                }
            }
        });
    });
    if let Some(p) = &snap.calibration {
        ui.add(egui::ProgressBar::new(p.fraction).desired_width(ui.available_width() - 12.0).text(p.text.clone()));
    }
    ui.add_space(4.0);

    let shown = visible_fans(cfg, snap);
    let empty: Vec<&FanState> = snap.fans.iter().filter(|f| !shown.iter().any(|s| s.id == f.id)).collect();
    if st.selected_fan.as_ref().is_none_or(|id| !snap.fans.iter().any(|f| &f.id == id)) {
        st.selected_fan = shown.first().or(empty.first()).map(|f| f.id.clone());
    }

    egui::SidePanel::left("fan-list")
        .exact_width(288.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(Margin { right: 12, ..Margin::ZERO }))
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let mut last_category = None;
                for f in &shown {
                    let category = cfg.fans.get(&f.id).map(|c| c.category).unwrap_or(Category::Unassigned);
                    if last_category != Some(category) {
                        last_category = Some(category);
                        ui.add_space(4.0);
                        ui.label(small_dim(category.label().to_uppercase()));
                    }
                    if fan_row(ui, cfg, f, st.selected_fan.as_deref() == Some(f.id.as_str()), snap.paused.is_some()) {
                        st.selected_fan = Some(f.id.clone());
                    }
                }
                if shown.is_empty() {
                    ui.label(dim("No fans detected."));
                }
                if !empty.is_empty() {
                    ui.add_space(8.0);
                    let label = format!(
                        "{} {} header{} without a fan signal",
                        if st.show_empty_headers { "Hide" } else { "Show" },
                        empty.len(),
                        if empty.len() == 1 { "" } else { "s" }
                    );
                    if ui.link(label).clicked() {
                        st.show_empty_headers = !st.show_empty_headers;
                    }
                    if st.show_empty_headers {
                        for f in &empty {
                            if fan_row(ui, cfg, f, st.selected_fan.as_deref() == Some(f.id.as_str()), snap.paused.is_some()) {
                                st.selected_fan = Some(f.id.clone());
                            }
                        }
                    }
                }
            });
        });

    egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| {
        scroll(ui, |ui| {
            let selected = st.selected_fan.clone().and_then(|id| snap.fans.iter().find(|f| f.id == id));
            match selected {
                Some(fan) => fan_detail(ui, cfg, snap, shared, fan),
                None => {
                    ui.label(dim("Select a fan on the left."));
                }
            }
        });
    });
}

/// Whether CFUC can leave anything running after it closes on this PC: the fan
/// chip's own curve, or the curve of a Radeon card.
fn keep_possible(snap: &Snapshot) -> bool {
    snap.system.native_curves || snap.system.gpus.iter().any(|g| g.vendor == Vendor::Amd && g.can_control)
}

/// The fans that would keep running after CFUC closes, out of those that could:
/// (motherboard fans on a curve or a fixed speed that follow the processor or a
/// board sensor, motherboard fans with a speed) and (Radeon fans on a fixed speed
/// or a curve that follows the card, Radeon fans).
fn keepable_fans(cfg: &Config, snap: &Snapshot) -> ((usize, usize), (usize, usize)) {
    let (mut board, mut board_total, mut gpu, mut gpu_total) = (0, 0, 0, 0);
    for f in &snap.fans {
        match f.origin {
            engine::Origin::Motherboard(_) => {
                if f.rpm.is_none() {
                    continue; // a header with nothing plugged in does not count
                }
                board_total += 1;
                if let Some(fc) = cfg.fans.get(&f.id) {
                    if fc.mode == FanMode::Fixed || (fc.mode == FanMode::Curve && crate::hw::smartfan::can_follow(&fc.curve.sources)) {
                        board += 1;
                    }
                }
            }
            engine::Origin::Gpu { gpu: g, .. } => {
                if !snap.system.gpus.get(g).is_some_and(|d| d.vendor == Vendor::Amd && d.can_control) {
                    continue;
                }
                gpu_total += 1;
                if let Some(fc) = cfg.fans.get(&f.id) {
                    let own = format!("gpu{g}");
                    if fc.mode == FanMode::Fixed || (fc.mode == FanMode::Curve && (fc.curve.sources.is_empty() || fc.curve.sources.contains(&own))) {
                        gpu += 1;
                    }
                }
            }
        }
    }
    ((board, board_total), (gpu, gpu_total))
}

fn keep_curves_hint(cfg: &Config, snap: &Snapshot) -> String {
    let ((board, board_total), (gpu, gpu_total)) = keepable_fans(cfg, snap);
    let mut covers = Vec::new();
    if snap.system.native_curves && board_total > 0 {
        covers.push(format!("{board} of your {board_total} motherboard fans"));
    }
    if gpu_total > 0 {
        covers.push(format!("{gpu} of your {gpu_total} Radeon fans"));
    }
    let now = if covers.is_empty() {
        "No fan it could cover was found.".to_string()
    } else {
        format!("Right now this covers {}.", covers.join(" and "))
    };
    let mut text = String::new();
    if snap.system.curve_kind == crate::hw::superio::KeepKind::Ite {
        text += "EXPERIMENTAL, never tried on a real board. Before it quits (or steps aside for an anti-cheat), CFUC sets up the fan chip's own curve for each motherboard fan you have on a curve or a fixed speed: a straight ramp that is meant to be at least as fast as your curve (so it can be louder, not quieter) and never lets the fan stop. Closing takes a few seconds longer, because each fan's speed is checked afterwards and a fan that slows down is handed back instead. Fans on an ITE chip other than the IT8655E count only once \"Allow fan control on untested ITE chips\" is on in Settings. The next time CFUC starts it gives the BIOS curve back first.";
    } else if snap.system.native_curves {
        text += "Before it quits (or steps aside for an anti-cheat), CFUC writes a four-point copy of each curve into the fan chip, which then keeps following the temperature by itself. The next time CFUC starts it gives the BIOS curve back first.";
    }
    if gpu_total > 0 {
        if !text.is_empty() {
            text += " ";
        }
        text += "Radeon graphics cards: CFUC leaves your curve (or fixed speed) in the card itself, which keeps following it after CFUC closes, until Windows restarts or the graphics driver resets. The card applies it to its own temperature, so a curve that follows other sensors is followed on the card's temperature alone. This has only been tried against a simulated driver so far, not on a real Radeon card. The next time CFUC starts it gives the card's own curve back first.";
    }
    if snap.system.gpus.iter().any(|g| g.vendor == Vendor::Nvidia && g.can_control) {
        text += " NVIDIA cards cannot do this (their driver takes a fixed speed only), so those fans always go back to the card. ";
    }
    format!("{text} Fans on Auto, and fans that follow only a sensor the chip or card cannot see, go back to the BIOS or the card. While CFUC is closed nothing watches for overheating or lost sensors. The Settings page shows what became of each fan the last time. {now}")
        .replace("  ", " ")
}
enum ProfileAction {
    Apply(usize),
    Update(usize),
    Delete(usize),
    ConfirmDelete(usize),
    KeepIt,
}

/// "3 on curves · 1 fixed speed · 2 left to the BIOS or card"
fn profile_summary(cfg: &Config, p: &CustomProfile) -> String {
    let (mut curves, mut fixed, mut auto) = (0, 0, 0);
    for (id, s) in &p.fans {
        if !cfg.fans.contains_key(id) {
            continue;
        }
        match s.mode {
            FanMode::Curve => curves += 1,
            FanMode::Fixed => fixed += 1,
            FanMode::Auto => auto += 1,
        }
    }
    let mut parts = Vec::new();
    if curves > 0 {
        parts.push(format!("{curves} on curves"));
    }
    if fixed > 0 {
        parts.push(format!("{fixed} at a fixed speed"));
    }
    if auto > 0 {
        parts.push(format!("{auto} left to the BIOS or card"));
    }
    if parts.is_empty() {
        "covers none of the fans in this PC".to_string()
    } else {
        parts.join(" · ")
    }
}

/// The Profiles tab of the Cooling page: save the fans' setup under a name and
/// bring it back later.
fn profiles_tab(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot) {
    scroll(ui, |ui| {
        card(ui, |ui| {
            card_title(
                ui,
                None,
                "Create a profile",
                Some("Saves how every fan is set up (its mode, fixed speed and curve) under a name, so one click brings it back. Tune your fans on the Fans tab, then save them here, or start from one of the built-in setups."),
            );
            ui.horizontal(|ui| {
                ui.label(dim("Start from"));
                segmented(
                    ui,
                    &mut st.profile_base,
                    &[
                        (ProfileBase::Current, "What the fans do now"),
                        (ProfileBase::Preset(Profile::Silent), "Silent"),
                        (ProfileBase::Preset(Profile::Balanced), "Balanced"),
                        (ProfileBase::Preset(Profile::Performance), "Performance"),
                    ],
                );
            });
            ui.add_space(6.0);
            let problem = cfg.profile_name_problem(&st.profile_name, None);
            let full = cfg.profiles.len() >= MAX_PROFILES;
            let mut create = false;
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut st.profile_name)
                        .hint_text("Profile name, for example Night or Gaming")
                        .desired_width(300.0)
                        .char_limit(MAX_PROFILE_NAME),
                );
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ok = problem.is_none() && !full;
                let clicked = ui.add_enabled_ui(ok, |ui| primary_button(ui, "Create profile")).inner.clicked();
                create = ok && (clicked || enter);
            });
            if full {
                ui.label(small_dim("There is room for 24 profiles. Delete one to make space."));
            } else if let (Some(problem), false) = (problem, st.profile_name.trim().is_empty()) {
                ui.label(small_dim(problem));
            }
            if create {
                let name = st.profile_name.trim().to_string();
                let profile = match st.profile_base {
                    ProfileBase::Current => cfg.capture_profile(&name),
                    ProfileBase::Preset(p) => {
                        let mut scratch = cfg.clone();
                        engine::apply_recommended(&mut scratch, snap, p);
                        scratch.capture_profile(&name)
                    }
                };
                match cfg.add_profile(profile) {
                    Ok(_) => {
                        st.toast(format!("Profile \"{name}\" saved"));
                        st.profile_name.clear();
                    }
                    Err(e) => st.toast(e),
                }
            }
        });
        ui.add_space(GAP - 8.0);

        if cfg.profiles.is_empty() {
            card(ui, |ui| {
                ui.label(dim("No profiles yet. Create one above and it will show up here."));
            });
            return;
        }

        let mut action = None;
        for (i, p) in cfg.profiles.iter().enumerate() {
            let active = p.is_active(cfg);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(strong(&p.name, 15.0));
                    if active {
                        pill(ui, "In use", ACCENT);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if st.confirm_delete == Some(i) {
                            if danger_button(ui, "Click again to delete").clicked() {
                                action = Some(ProfileAction::Delete(i));
                            }
                            if secondary_button(ui, "Keep it").clicked() {
                                action = Some(ProfileAction::KeepIt);
                            }
                        } else {
                            if secondary_button(ui, "Delete").clicked() {
                                action = Some(ProfileAction::ConfirmDelete(i));
                            }
                            if secondary_button(ui, "Save current settings into it")
                                .on_hover_text("Replaces what this profile remembers with how the fans are set up right now")
                                .clicked()
                            {
                                action = Some(ProfileAction::Update(i));
                            }
                            if ui.add_enabled_ui(!active, |ui| primary_button(ui, "Apply")).inner.clicked() {
                                action = Some(ProfileAction::Apply(i));
                            }
                        }
                    });
                });
                ui.label(small_dim(profile_summary(cfg, p)));
            });
            ui.add_space(GAP - 8.0);
        }

        match action {
            Some(ProfileAction::Apply(i)) => {
                let n = cfg.apply_profile(i);
                let name = cfg.profiles[i].name.clone();
                st.toast(format!("\"{name}\" applied to {n} fan{}", if n == 1 { "" } else { "s" }));
                st.confirm_delete = None;
            }
            Some(ProfileAction::Update(i)) => {
                let name = cfg.profiles[i].name.clone();
                cfg.profiles[i] = cfg.capture_profile(&name);
                st.toast(format!("\"{name}\" now remembers the current fan settings"));
                st.confirm_delete = None;
            }
            Some(ProfileAction::ConfirmDelete(i)) => st.confirm_delete = Some(i),
            Some(ProfileAction::Delete(i)) => {
                let removed = cfg.profiles.remove(i);
                st.toast(format!("Profile \"{}\" deleted", removed.name));
                st.confirm_delete = None;
            }
            Some(ProfileAction::KeepIt) => st.confirm_delete = None,
            None => {}
        }
    });
}

fn fan_row(ui: &mut Ui, cfg: &Config, f: &FanState, selected: bool, paused: bool) -> bool {
    let name = cfg.fans.get(&f.id).map(|c| c.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(&f.hw_label);
    let (mode, mode_color) = mode_text(cfg, f, paused);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if selected {
            CARD_HOVER
        } else if resp.hovered() {
            CARD
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, 10.0, fill);
        let edge = if selected || resp.has_focus() { ACCENT } else { BORDER };
        p.rect_stroke(rect, 10.0, stroke(1.0, edge), StrokeKind::Inside);
        p.text(rect.left_top() + vec2(14.0, 9.0), egui::Align2::LEFT_TOP, name, semibold(14.0), TEXT);
        let sub = match f.duty {
            Some(d) => format!("{} · {d:.0} %", rpm_text(f)),
            None => rpm_text(f),
        };
        p.text(rect.left_bottom() + vec2(14.0, -9.0), egui::Align2::LEFT_BOTTOM, sub, regular(12.0), TEXT_DIM);
        p.circle_filled(rect.right_center() + vec2(-82.0, 0.0), 3.5, mode_color);
        p.text(rect.right_center() + vec2(-74.0, 0.0), egui::Align2::LEFT_CENTER, mode, regular(12.0), TEXT);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn fan_detail(ui: &mut Ui, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>, fan: &FanState) {
    let Some(fc) = cfg.fans.get_mut(&fan.id) else { return };
    let is_gpu = matches!(fan.origin, Origin::Gpu { .. });

    // ---- identity -----------------------------------------------------
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let mut name = fc.name.clone();
            let edit = ui.add(egui::TextEdit::singleline(&mut name).desired_width(210.0).char_limit(40).hint_text("Fan name"));
            if edit.changed() {
                fc.name = name;
                fc.edited = true;
            }
            let mut category = fc.category;
            egui::ComboBox::from_id_salt(("category", &fan.id)).selected_text(category.label()).show_ui(ui, |ui| {
                for c in Category::ALL {
                    ui.selectable_value(&mut category, c, c.label());
                }
            });
            if category != fc.category {
                fc.category = category;
                fc.edited = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let active = snap.identify.as_deref() == Some(fan.id.as_str());
                let label = if active { "Stop" } else { "Identify" };
                if secondary_button(ui, label)
                    .on_hover_text("Runs this fan at full speed for 8 seconds so you can find it in the case")
                    .clicked()
                {
                    shared.send(if active { Cmd::StopIdentify } else { Cmd::Identify(fan.id.clone()) });
                }
            });
        });
        let measured = fc.calibration.as_ref().map(|c| {
            let max = c.samples.iter().map(|s| s[1]).fold(0.0, f32::max);
            let min = c.samples.iter().map(|s| s[1]).fold(f32::MAX, f32::min);
            if c.responds {
                format!("Measured {min:.0}–{max:.0} RPM")
            } else {
                format!("Measured {max:.0} RPM, does not react to speed control")
            }
        });
        let mut line = format!("{} · {}", fan.hw_label, rpm_text(fan));
        if let Some(m) = measured {
            line += &format!(" · {m}");
        }
        ui.label(small_dim(line));
    });
    ui.add_space(GAP - 8.0);

    // ---- control ------------------------------------------------------
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(strong("Control", 15.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(t) = fan.target {
                    let text = if is_gpu && t < 1.0 { "Card's own zero-RPM mode".to_string() } else { format!("Target {t:.0} %") };
                    pill(ui, &text, ACCENT);
                }
            });
        });
        segmented(
            ui,
            &mut fc.mode,
            &[(FanMode::Auto, "Automatic"), (FanMode::Fixed, "Fixed speed"), (FanMode::Curve, "Curve")],
        );
        ui.add_space(4.0);

        let floor = fc.category.safety_floor().max(fan.duty_min);
        match fc.mode {
            FanMode::Auto => {
                ui.label(dim(if is_gpu {
                    "The graphics card runs this fan with its built-in curve."
                } else {
                    "The motherboard runs this fan with the curve set in the BIOS."
                }));
            }
            FanMode::Fixed => {
                ui.add(egui::Slider::new(&mut fc.fixed, 0.0..=100.0).suffix(" %").step_by(1.0).fixed_decimals(0));
                if fc.fixed < floor {
                    ui.label(small_dim(format!("This fan is never run below {floor:.0} %.")));
                }
            }
            FanMode::Curve => {
                let marker = fan.curve_temp.zip(fan.target);
                curve_editor(ui, &mut fc.curve.points, marker, 280.0);
                ui.label(small_dim("Drag a point to move it · double-click to add one · right-click to remove one"));

                egui::CollapsingHeader::new("Edit points as numbers").id_salt(("points", &fan.id)).show(ui, |ui| {
                    let mut remove = None;
                    let count = fc.curve.points.len();
                    for (i, p) in fc.curve.points.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut p[0]).range(CURVE_T_MIN..=CURVE_T_MAX).speed(0.5).fixed_decimals(0).suffix(" °C"));
                            ui.label(dim("→"));
                            ui.add(egui::DragValue::new(&mut p[1]).range(0.0..=100.0).speed(0.5).fixed_decimals(0).suffix(" %"));
                            if count > 2 && ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        fc.curve.points.remove(i);
                    }
                    if count < CURVE_MAX_POINTS && ui.small_button("Add point").clicked() {
                        let last = fc.curve.points.last().copied().unwrap_or([60.0, 50.0]);
                        fc.curve.points.push([(last[0] + 5.0).min(CURVE_T_MAX), last[1]]);
                    }
                    fc.curve.points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                });
                ui.add_space(6.0);

                ui.label(strong("Reacts to", 14.0));
                ui.label(small_dim("The hottest selected sensor drives the fan."));
                ui.horizontal_wrapped(|ui| {
                    for t in &snap.temps {
                        let on = fc.curve.sources.contains(&t.id);
                        let text = match t.value {
                            Some(v) => format!("{} {v:.0}°", t.label),
                            None => t.label.clone(),
                        };
                        if ui.selectable_label(on, text).clicked() {
                            if on {
                                fc.curve.sources.retain(|s| s != &t.id);
                            } else {
                                fc.curve.sources.push(t.id.clone());
                            }
                        }
                    }
                });
                if fc.curve.sources.is_empty() {
                    // A curve with no sensor would be meaningless; fall back
                    // to the natural one.
                    fc.curve.sources.push(match fan.origin {
                        Origin::Gpu { gpu, .. } => format!("gpu{gpu}"),
                        Origin::Motherboard(_) => "cpu".to_string(),
                    });
                }
                ui.add_space(6.0);

                ui.label(strong("Response", 14.0));
                egui::Grid::new(("response", &fan.id)).num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                    let c = &mut fc.curve;
                    ui.label("Hysteresis").on_hover_text("How far the temperature must fall before the fan slows down again");
                    ui.add(egui::Slider::new(&mut c.hysteresis, 0.0..=15.0).suffix(" °C").step_by(0.5).fixed_decimals(1));
                    ui.end_row();
                    ui.label("Smoothing").on_hover_text("Averages the temperature over this time so brief spikes do not rev the fan");
                    ui.add(egui::Slider::new(&mut c.smoothing_s, 0.0..=30.0).suffix(" s").step_by(1.0).fixed_decimals(0));
                    ui.end_row();
                    ui.label("Speed up").on_hover_text("Fastest the fan may accelerate");
                    ui.add(egui::Slider::new(&mut c.step_up, 1.0..=100.0).suffix(" %/s").step_by(1.0).fixed_decimals(0));
                    ui.end_row();
                    ui.label("Slow down").on_hover_text("Fastest the fan may decelerate");
                    ui.add(egui::Slider::new(&mut c.step_down, 1.0..=100.0).suffix(" %/s").step_by(1.0).fixed_decimals(0));
                    ui.end_row();
                });
                ui.add_space(6.0);

                ui.label(strong("Optimize this fan", 14.0));
                ui.label(small_dim(if fc.calibration.as_ref().is_some_and(|c| c.responds) {
                    "Uses this fan's measured speed range, so airflow rises evenly along the curve."
                } else {
                    "Run “Detect fans” first to tailor the curve to this fan's real speed range."
                }));
                ui.horizontal(|ui| {
                    for profile in Profile::ALL {
                        if secondary_button(ui, profile.label()).clicked() {
                            let has = |prefix: &str| fc.curve.sources.iter().any(|s| s.starts_with(prefix));
                            let limit = snap.system.cpu_limit;
                            let thermal = match (has("cpu") || has("mb:"), has("gpu")) {
                                (true, true) => Thermal::Mixed { cpu_limit: limit },
                                (false, true) => Thermal::Gpu,
                                _ => Thermal::Cpu { limit },
                            };
                            let sources = std::mem::take(&mut fc.curve.sources);
                            fc.curve = curve::recommend(profile, fc.category, thermal, fan.duty_min, fc.calibration.as_ref());
                            fc.curve.sources = sources;
                        }
                    }
                });
            }
        }

        if fc.mode != FanMode::Auto {
            ui.add_space(8.0);
            if fc.category.never_stop() {
                fc.allow_stop = false;
                ui.label(small_dim(format!(
                    "{} fans are never allowed to stop and never run below {floor:.0} %.",
                    fc.category.label()
                )));
            } else {
                toggle_row(
                    ui,
                    &mut fc.allow_stop,
                    "Allow this fan to stop",
                    if is_gpu {
                        "At 0 % the card's own zero-RPM mode takes over (its firmware cannot be forced below its minimum)."
                    } else {
                        "At 0 % the fan stops completely. It gets a short push when it has to start again."
                    },
                );
            }
        }
    });

    if fan.contention > 0 {
        ui.add_space(GAP - 8.0);
        banner(
            ui,
            WARN,
            icon::INFO,
            &format!(
                "Another program changed this fan {} time{} since CFUC started. CFUC put its setting back each time; see Devices to stop the other program.",
                fan.contention,
                if fan.contention == 1 { "" } else { "s" }
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// Lighting
// ---------------------------------------------------------------------------

fn choice_card(ui: &mut Ui, selected: bool, title: &str, hint: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, title));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 10.0, if selected { CARD_HOVER } else if resp.hovered() { MUTED } else { SIDEBAR });
        let edge = if selected || resp.has_focus() { ACCENT } else { BORDER };
        p.rect_stroke(rect, 10.0, stroke(if selected { 1.5 } else { 1.0 }, edge), StrokeKind::Inside);
        p.text(rect.left_top() + vec2(12.0, 8.0), egui::Align2::LEFT_TOP, title, semibold(14.0), TEXT);
        p.text(rect.left_bottom() + vec2(12.0, -8.0), egui::Align2::LEFT_BOTTOM, hint, regular(12.0), TEXT_DIM);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub fn lighting(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    let devices = shared.rgb.lock().unwrap_or_else(|e| e.into_inner()).clone();
    scroll(ui, |ui| {
        // ---- master switch + preview -------------------------------------
        card(ui, |ui| {
            toggle_row(
                ui,
                &mut cfg.lighting.enabled,
                "Control lighting with CFUC",
                "When on, CFUC draws every LED frame itself. When off, the LEDs keep whatever they last showed.",
            );
            ui.add_space(6.0);
            let l = &cfg.lighting;
            let mut frame = Vec::new();
            rgb::render(l, st.epoch.elapsed().as_secs_f64(), 64, snap.temp(&l.temp_source), &mut frame);
            let w = ui.available_width();
            color_strip(ui, &frame, vec2(w, 26.0)).on_hover_text("Live preview of the current effect");
            if l.effect.animated() {
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }

            ui.add_space(4.0);
            if devices.is_empty() {
                ui.label(dim("No supported lighting hardware found yet."));
            }
            for d in &devices {
                ui.horizontal(|ui| {
                    match &d.error {
                        None => pill(ui, "Connected", ACCENT),
                        Some(_) => pill(ui, "Problem", DANGER),
                    };
                    ui.label(&d.name);
                    ui.label(small_dim(match &d.error {
                        None => d.detail.clone(),
                        Some(e) => e.clone(),
                    }));
                });
            }
            let rivals: Vec<&str> = snap
                .conflicts
                .iter()
                .filter(|c| c.running && c.claims != takeover::Claims::Fans)
                .map(|c| c.label.as_str())
                .collect();
            if cfg.lighting.enabled && !rivals.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    widgets::icon(ui, icon::WARNING, 14.0, WARN);
                    ui.label(
                        RichText::new("Other lighting software is running and will keep overwriting the LEDs.").color(TEXT),
                    );
                    if ui.link("Open Devices to stop it").clicked() {
                        st.page = Page::Devices;
                    }
                });
            }
        });
        ui.add_space(GAP - 8.0);

        ui.columns(2, |cols| {
            // ---- effect ---------------------------------------------------
            card(&mut cols[0], |ui| {
                card_title(ui, None, "Effect", None);
                let l = &mut cfg.lighting;
                for pair in Effect::ALL.chunks(2) {
                    ui.columns(2, |c| {
                        for (column, effect) in c.iter_mut().zip(pair) {
                            if choice_card(column, l.effect == *effect, effect.label(), effect.hint()) {
                                l.effect = *effect;
                            }
                        }
                    });
                }
                ui.add_space(8.0);
                egui::Grid::new("effect-options").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                    ui.label("Brightness");
                    let mut percent = l.brightness * 100.0;
                    if ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).suffix(" %").step_by(1.0).fixed_decimals(0)).changed() {
                        l.brightness = percent / 100.0;
                    }
                    ui.end_row();
                    if l.effect.animated() {
                        ui.label("Speed");
                        ui.add(egui::Slider::new(&mut l.speed, 0.1..=3.0).suffix("×").step_by(0.1).fixed_decimals(1));
                        ui.end_row();
                    }
                    if matches!(l.effect, Effect::Gradient | Effect::Wave | Effect::Comet) {
                        ui.label("Reverse direction");
                        toggle(ui, &mut l.reverse);
                        ui.end_row();
                    }
                    if l.effect == Effect::Temperature {
                        ui.label("Sensor");
                        let current = snap
                            .temps
                            .iter()
                            .find(|t| t.id == l.temp_source)
                            .map(|t| t.label.clone())
                            .unwrap_or_else(|| l.temp_source.clone());
                        egui::ComboBox::from_id_salt("temp-source").selected_text(current).show_ui(ui, |ui| {
                            for t in &snap.temps {
                                ui.selectable_value(&mut l.temp_source, t.id.clone(), &t.label);
                            }
                        });
                        ui.end_row();
                        ui.label("Coolest color at");
                        ui.add(egui::Slider::new(&mut l.temp_min, 20.0..=70.0).suffix(" °C").step_by(1.0).fixed_decimals(0));
                        ui.end_row();
                        ui.label("Hottest color at");
                        ui.add(egui::Slider::new(&mut l.temp_max, 50.0..=100.0).suffix(" °C").step_by(1.0).fixed_decimals(0));
                        ui.end_row();
                        if l.temp_max < l.temp_min + 5.0 {
                            l.temp_max = l.temp_min + 5.0;
                        }
                    }
                });
                if matches!(l.effect, Effect::Static) {
                    ui.label(small_dim("Static uses the first color of the palette."));
                }
            });

            // ---- palette --------------------------------------------------
            card(&mut cols[1], |ui| {
                card_title(ui, None, "Palette", None);
                let l = &mut cfg.lighting;
                for i in 0..l.palettes.len() {
                    let selected = l.palette == i;
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                    let name = l.palettes[i].name.clone();
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, &name));
                    if ui.is_rect_visible(rect) {
                        let p = ui.painter();
                        if selected || resp.hovered() {
                            p.rect_filled(rect, 8.0, if selected { CARD_HOVER } else { MUTED });
                        }
                        if selected || resp.has_focus() {
                            p.rect_stroke(rect, 8.0, stroke(1.0, ACCENT), StrokeKind::Inside);
                        }
                        let strip = egui::Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(120.0, 16.0));
                        let colors = &l.palettes[i].colors;
                        let steps = 24;
                        let w = strip.width() / steps as f32;
                        for s in 0..steps {
                            let c = rgb::sample(colors, s as f32 / (steps - 1) as f32, false);
                            p.rect_filled(
                                egui::Rect::from_min_size(strip.left_top() + vec2(w * s as f32, 0.0), vec2(w + 0.5, strip.height())),
                                0.0,
                                Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8),
                            );
                        }
                        p.rect_stroke(strip, 3.0, stroke(1.0, BORDER_STRONG), StrokeKind::Outside);
                        p.text(rect.left_center() + vec2(140.0, 0.0), egui::Align2::LEFT_CENTER, &name, regular(14.0), TEXT);
                    }
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        l.palette = i;
                    }
                    ui.add_space(-4.0);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if secondary_button(ui, "New").clicked() && l.palettes.len() < 32 {
                        l.palettes.push(Palette { name: "My palette".into(), colors: vec![[0, 200, 255], [160, 60, 255]] });
                        l.palette = l.palettes.len() - 1;
                    }
                    if secondary_button(ui, "Duplicate").clicked() && l.palettes.len() < 32 {
                        let mut copy = l.palettes[l.palette].clone();
                        copy.name = format!("{} copy", copy.name);
                        l.palettes.push(copy);
                        l.palette = l.palettes.len() - 1;
                    }
                    ui.add_enabled_ui(l.palettes.len() > 1, |ui| {
                        if danger_button(ui, "Delete").clicked() {
                            l.palettes.remove(l.palette);
                            l.palette = l.palette.min(l.palettes.len() - 1);
                        }
                    });
                    if ui.link("Restore built-in palettes").clicked() {
                        for b in builtin_palettes() {
                            if !l.palettes.iter().any(|p| p.name == b.name) {
                                l.palettes.push(b);
                            }
                        }
                    }
                });

                ui.add_space(8.0);
                ui.separator();
                let index = l.palette.min(l.palettes.len() - 1);
                let pal = &mut l.palettes[index];
                ui.horizontal(|ui| {
                    ui.label(dim("Name"));
                    ui.add(egui::TextEdit::singleline(&mut pal.name).desired_width(200.0).char_limit(32));
                });
                ui.label(dim("Colors"));
                let mut remove = None;
                let count = pal.colors.len();
                ui.horizontal_wrapped(|ui| {
                    for (i, c) in pal.colors.iter_mut().enumerate() {
                        ui.color_edit_button_srgb(c).on_hover_text("Click to change this color");
                        if count > 1 && ui.small_button("×").on_hover_text("Remove this color").clicked() {
                            remove = Some(i);
                        }
                        ui.add_space(4.0);
                    }
                    if count < 16 && ui.button("Add color").clicked() {
                        let last = pal.colors.last().copied().unwrap_or([255, 255, 255]);
                        pal.colors.push(last);
                    }
                });
                if let Some(i) = remove {
                    pal.colors.remove(i);
                }
            });
        });
        ui.add_space(GAP - 8.0);

        // ---- zones ---------------------------------------------------------
        card(ui, |ui| {
            card_title(
                ui,
                None,
                "Zones",
                Some("Addressable headers cannot report how many LEDs are attached; set the count so effects span the strip correctly."),
            );
            let mut any = false;
            for d in devices.iter().filter(|d| d.error.is_none()) {
                for z in &d.zones {
                    any = true;
                    let zc = cfg
                        .lighting
                        .zones
                        .entry(z.id.clone())
                        .or_insert(ZoneConfig { enabled: true, leds: z.fixed_leds.unwrap_or(60) });
                    ui.horizontal(|ui| {
                        toggle(ui, &mut zc.enabled);
                        ui.label(&z.name);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| match z.fixed_leds {
                            Some(n) => {
                                ui.label(dim(if n == 1 { "1 colour".to_string() } else { format!("{n} LEDs") }));
                            }
                            None => {
                                ui.add(egui::DragValue::new(&mut zc.leds).range(1..=z.max_leds).speed(0.3).suffix(" LEDs"));
                            }
                        });
                    });
                }
            }
            if !any {
                ui.label(dim("No lighting zones available."));
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

fn kv(ui: &mut Ui, key: &str, value: &str) {
    ui.label(dim(key));
    ui.add(egui::Label::new(value).wrap());
    ui.end_row();
}

pub fn devices(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    scroll(ui, |ui| {
        let sys = &snap.system;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(snap.calibration.is_none(), |ui| {
                if secondary_button(ui, "Scan again")
                    .on_hover_text("Hands every fan back to automatic, then looks for hardware from scratch")
                    .clicked()
                {
                    shared.send(Cmd::Rescan);
                }
            });
            ui.label(small_dim("Scanning reads the firmware tables, the Super I/O chip, the graphics driver and every USB HID device."));
        });
        ui.add_space(4.0);

        // ---- this PC --------------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "This PC", None);
            egui::Grid::new("pc").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                kv(ui, "Motherboard", &sys.board);
                kv(ui, "BIOS", &sys.bios);
                kv(ui, "Processor", &format!("{} (limit {:.0} °C)", sys.cpu, sys.cpu_limit));
                kv(
                    ui,
                    "Graphics",
                    &if sys.gpus.is_empty() {
                        "No supported graphics card".to_string()
                    } else {
                        sys.gpus.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", ")
                    },
                );
                kv(ui, "Memory", &sys.memory.join(", "));
                ui.label(dim("Hardware driver"));
                if sys.driver_ok {
                    pill(ui, "PawnIO running", ACCENT);
                } else {
                    ui.horizontal(|ui| {
                        pill(ui, "PawnIO not available", DANGER);
                        ui.hyperlink_to("Get it from pawnio.eu", "https://pawnio.eu/");
                    });
                }
                ui.end_row();
            });
        });
        ui.add_space(GAP - 8.0);

        // ---- controllers ---------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "Fan controllers", None);
            if sys.chips.is_empty() && sys.gpus.is_empty() {
                ui.label(dim("None found."));
            }
            for c in &sys.chips {
                ui.horizontal(|ui| {
                    match (c.supported, c.verified) {
                        (true, true) => pill(ui, "Supported", ACCENT),
                        (true, false) => pill(ui, "Supported, untested model", WARN),
                        _ => pill(ui, "Not controllable", TEXT_DIM),
                    };
                    ui.label(&c.name);
                    let mut detail = format!("Super I/O at port 0x{:02X}", c.port);
                    if !c.note.is_empty() {
                        detail += &format!(" · {}", c.note);
                    }
                    ui.label(small_dim(detail));
                });
            }
            for g in &sys.gpus {
                ui.horizontal(|ui| {
                    match (g.can_control, g.verified) {
                        (true, true) => pill(ui, "Supported", ACCENT),
                        (true, false) => pill(ui, "Supported, not yet tested on this model", WARN),
                        _ => pill(ui, "Monitor only", TEXT_DIM),
                    };
                    ui.label(&g.name);
                    let mut detail = g.api.to_string();
                    if !g.note.is_empty() {
                        detail += &format!(" · {}", g.note);
                    }
                    ui.label(small_dim(detail));
                });
            }
            let headers = snap.fans.iter().filter(|f| matches!(f.origin, Origin::Motherboard(_))).count();
            let live = snap
                .fans
                .iter()
                .filter(|f| matches!(f.origin, Origin::Motherboard(_)) && cfg.fans.get(&f.id).is_some_and(|c| c.seen))
                .count();
            if headers > 0 {
                ui.label(small_dim(format!("{live} of {headers} motherboard fan headers report a fan speed.")));
            }
        });
        ui.add_space(GAP - 8.0);

        // ---- other software -------------------------------------------------------
        card(ui, |ui| {
            card_title(
                ui,
                None,
                "Other fan and lighting software",
                Some("Two programs driving the same hardware fight each other. CFUC can keep these stopped while it runs and start them again when it exits."),
            );
            if snap.conflicts.is_empty() {
                ui.label(dim("None installed or running."));
            }
            let all: Vec<String> = snap.conflicts.iter().map(|c| c.name.clone()).collect();
            let running: Vec<String> = snap.conflicts.iter().filter(|c| c.running).map(|c| c.name.clone()).collect();
            if !snap.conflicts.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!snap.busy, |ui| {
                        if primary_button(ui, "Take control of everything").clicked() {
                            for n in &all {
                                if !cfg.takeover.targets.contains(n) {
                                    cfg.takeover.targets.push(n.clone());
                                }
                            }
                            if !running.is_empty() {
                                shared.send(Cmd::TakeControl(running.clone()));
                            }
                        }
                        if secondary_button(ui, "Hand everything back").clicked() {
                            let services: Vec<String> = cfg
                                .takeover
                                .targets
                                .drain(..)
                                .filter(|n| takeover::kind_of(n) == Some(Kind::Service))
                                .collect();
                            if !services.is_empty() {
                                shared.send(Cmd::Release(services));
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
            for c in &snap.conflicts {
                ui.horizontal(|ui| {
                    let mut keep = cfg.takeover.targets.iter().any(|t| t.eq_ignore_ascii_case(&c.name));
                    let was = keep;
                    ui.add_enabled_ui(!snap.busy, |ui| toggle(ui, &mut keep).on_hover_text("Keep stopped while CFUC runs"));
                    if keep != was {
                        if keep {
                            cfg.takeover.targets.push(c.name.clone());
                            if c.running {
                                shared.send(Cmd::TakeControl(vec![c.name.clone()]));
                            }
                        } else {
                            cfg.takeover.targets.retain(|t| !t.eq_ignore_ascii_case(&c.name));
                            if c.kind == Kind::Service {
                                shared.send(Cmd::Release(vec![c.name.clone()]));
                            }
                        }
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(&c.label);
                        let kind = match c.kind {
                            Kind::Service => "Windows service",
                            Kind::Process => "Program",
                        };
                        ui.label(small_dim(format!("{kind} · {} · {}", c.name, c.claims.label())));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        pill(ui, if c.running { "Running" } else { "Stopped" }, if c.running { WARN } else { TEXT_DIM });
                        if c.kind == Kind::Service {
                            if let Some(start) = c.start_type {
                                let saved = cfg.takeover.start_types.get(&c.name).copied();
                                if start == takeover::START_AUTO {
                                    if ui
                                        .link("Don't start with Windows")
                                        .on_hover_text("Switches the service to manual start. CFUC remembers the original setting.")
                                        .clicked()
                                    {
                                        match takeover::set_start_type(&c.name, takeover::START_MANUAL) {
                                            Ok(previous) => {
                                                cfg.takeover.start_types.entry(c.name.clone()).or_insert(previous);
                                                shared.send(Cmd::Wake);
                                            }
                                            Err(e) => st.toast(e),
                                        }
                                    }
                                } else if let Some(original) = saved {
                                    if ui.link("Restore automatic start").clicked() {
                                        match takeover::set_start_type(&c.name, original) {
                                            Ok(_) => {
                                                cfg.takeover.start_types.remove(&c.name);
                                                shared.send(Cmd::Wake);
                                            }
                                            Err(e) => st.toast(e),
                                        }
                                    }
                                }
                            }
                        }
                    });
                });
                ui.add_space(2.0);
            }
            ui.add_space(6.0);
            ui.separator();
            toggle_row(
                ui,
                &mut cfg.takeover.guard,
                "Stay in control",
                "If something restarts one of the programs switched on above, stop it again.",
            );
            toggle_row(
                ui,
                &mut cfg.takeover.restore_on_exit,
                "Hand back on exit",
                "Start the stopped services again when CFUC quits.",
            );
        });
        ui.add_space(GAP - 8.0);

        // ---- sensors ----------------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "Temperature sensors", Some("Every sensor here can drive a fan curve."));
            egui::Grid::new("sensors").num_columns(3).spacing([24.0, 6.0]).show(ui, |ui| {
                for t in &snap.temps {
                    ui.label(&t.label);
                    ui.label(match t.value {
                        Some(v) => format!("{v:.1} °C"),
                        None => "no reading".to_string(),
                    });
                    ui.label(small_dim(match t.kind {
                        TempKind::Cpu => "Processor die",
                        TempKind::Gpu => "Graphics card",
                        TempKind::Board if t.primary => "Motherboard sensor",
                        TempKind::Board => "Motherboard input, purpose not documented",
                    }));
                    ui.end_row();
                }
            });
        });
        ui.add_space(GAP - 8.0);

        // ---- usb ---------------------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "USB devices", Some("Everything that answered the HID scan."));
            let aura_ok = shared.rgb.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| d.id == "aura" && d.error.is_none());
            let mystic_ok = shared.rgb.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| d.id == "mystic" && d.error.is_none());
            let mut seen: Vec<(u16, u16)> = Vec::new();
            egui::Grid::new("usb").num_columns(4).spacing([24.0, 6.0]).show(ui, |ui| {
                for d in &sys.hid {
                    if seen.contains(&(d.vid, d.pid)) {
                        continue;
                    }
                    seen.push((d.vid, d.pid));
                    // Interfaces of one device repeat; prefer one that names itself.
                    let best = sys.hid.iter().filter(|x| x.vid == d.vid && x.pid == d.pid).find(|x| !x.product.is_empty()).unwrap_or(d);
                    let clean = |s: &str| s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect::<String>();
                    let product = clean(&best.product);
                    ui.label(if product.is_empty() { "Unnamed device".to_string() } else { product });
                    ui.label(dim(hid::vendor_name(d.vid).map(str::to_string).unwrap_or_else(|| clean(&best.manufacturer))));
                    ui.label(small_dim(format!("{:04X}:{:04X}", d.vid, d.pid)));
                    if d.vid == aura::ASUS_VID && aura::MAINBOARD_PIDS.contains(&d.pid) {
                        if aura_ok {
                            pill(ui, "Lighting driven by CFUC", ACCENT);
                        } else {
                            pill(ui, "Lighting controller, not connected", WARN);
                        }
                    } else if d.vid == mystic::MSI_VID && mystic::PIDS.contains(&d.pid) {
                        if mystic_ok {
                            pill(ui, "Lighting driven by CFUC (experimental)", ACCENT);
                        } else {
                            ui.label(small_dim("Mystic Light controller; control is off (Settings > Experimental)"));
                        }
                    } else {
                        ui.label(small_dim("No lighting or fan driver for this device"));
                    }
                    ui.end_row();
                }
            });
        });
    });
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub fn settings(ui: &mut Ui, st: &mut UiState, cfg: &mut Config, snap: &Snapshot, shared: &Arc<Shared>) {
    scroll(ui, |ui| {
        card(ui, |ui| {
            card_title(ui, None, "Startup", None);
            let state = *st.autostart.lock().unwrap_or_else(|e| e.into_inner());
            let mut on = matches!(state, Some(autostart::State::On));
            ui.add_enabled_ui(state.is_some(), |ui| {
                let hint = match state {
                    None => "Checking…",
                    Some(autostart::State::Stale) => "A startup entry exists but points at a different copy of CFUC. Switch on to repair it.",
                    _ => "Starts with administrator rights at sign-in, without a permission prompt, hidden in the tray.",
                };
                if toggle_row(ui, &mut on, "Start CFUC with Windows", hint) {
                    let ctx = ui.ctx().clone();
                    st.set_autostart(on, move || ctx.request_repaint());
                }
            });
            if let Some(e) = st.autostart_error.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                ui.label(RichText::new(format!("Could not change the startup entry: {e}")).color(DANGER));
            }
            toggle_row(ui, &mut cfg.general.start_minimized, "Always start hidden in the tray", "Applies when you launch CFUC yourself; the Windows startup entry always starts hidden.");
            toggle_row(
                ui,
                &mut cfg.general.close_to_tray,
                "Keep running when the window is closed",
                "The close button hides the window; fan and lighting control continue. Quit from the tray icon.",
            );
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(ui, None, "Fan curves after CFUC closes", Some("Keep your curves working while CFUC is not running, for example while you play a game with anti-cheat."));
            if keep_possible(snap) {
                let hint = keep_curves_hint(cfg, snap);
                toggle_row(ui, &mut cfg.general.keep_curves_on_exit, "Keep my fan curves running after CFUC closes", &hint);
                ui.add_space(4.0);
                if snap.system.native_curves {
                let how = if snap.system.curve_kind == crate::hw::superio::KeepKind::Ite {
                    "How it works: your fan chip (an ITE IT86xx) has a \"Smart Guardian\" curve of its own: one temperature input, a start temperature, a start speed, a slope and a full-speed temperature. CFUC fits one straight ramp to each curve that is never slower than the curve (its slope is made deliberately steeper than the chip's documentation calls for, because the chip's own output cannot be read back) and never lets the fan stop. The chip follows the temperature input the BIOS chose for that header, a board sensor rather than the processor's own, so a curve that follows the processor is moved down by the difference CFUC sees plus 5 degrees, and full speed is set ten degrees under the processor's limit. That input can lag behind the processor when it works hard, and one straight ramp cannot copy every bend of a curve, so the fan can run at a different speed than your curve at a given temperature (the ramp errs on the fast side, but this has not been measured on a real board). After switching a fan over, CFUC watches its tachometer for a few seconds and puts back any fan that slowed down or stopped. Nothing is written to flash memory, and a restart of the PC brings the BIOS curve back on its own. Nobody has tried this on a real ITE board yet, the author included: switch it on at your own risk, watch your temperatures the first time, and if you can, run cfuc-diag smartfan and tell us how it went."
                } else {
                    "How it works: your fan chip (a Nuvoton NCT6798D/NCT6799D) can follow a curve of its own, the same way the BIOS curve works. CFUC reduces each curve to the chip's four points, writes them when you quit and takes the BIOS values back the next time it starts. The chip reads the processor temperature from its own input, which read about 8 degrees below CFUC's figure on the board it was tried on, so CFUC moves the curve down by the difference it sees when it closes (never more than 10 degrees, never upwards). Nothing is written to the BIOS or to flash memory, and a restart of the PC brings the BIOS curve back on its own. This is new and has been tried on one board only, at idle and light load: watch your temperatures the first time."
                };
                ui.add(egui::Label::new(small_dim(how)).wrap());
                }
                if snap.system.gpus.iter().any(|g| g.vendor == Vendor::Amd && g.can_control) {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(small_dim(
                            "How it works on a Radeon card: the card's driver takes a fan curve of its own (usually five points). When CFUC closes it writes your curve there, cut down to the card's points, with full speed from 88 degrees on (where CFUC's own safety takes over while it runs); a fixed speed stays as the flat curve that holds it. The card keeps following it until Windows restarts, the graphics driver resets or CFUC starts again, which gives the card's own curve back first. The card applies the curve to its own temperature reading (which may be the hot spot, higher than the edge temperature CFUC shows), so it can run faster than your curve, not slower. Not tried on a real Radeon card yet.",
                        ))
                        .wrap(),
                    );
                }
            } else {
                ui.add(
                    egui::Label::new(small_dim(
                        "Your fan chip cannot do this, and no Radeon graphics card with fan control was found. The fan chip needs to be a Nuvoton NCT6798D or NCT6799D, or an ITE IT8613E, IT8620E, IT8625E, IT8628E, IT8655E, IT8665E, IT8686E, IT8688E, IT8689E or IT8696E: the chips whose own curve CFUC knows how to set. Only the Nuvoton one has been read and checked on real hardware.",
                    ))
                    .wrap(),
                );
            }
            if let Some(last) = &snap.last_close {
                last_close_block(ui, last);
            }
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(
                ui,
                None,
                "Anti-cheat compatibility",
                Some("Anti-cheat programs such as Riot Vanguard, FACEIT, Easy Anti-Cheat and BattlEye are wary of software that talks to hardware drivers. CFUC does not try to hide from them. For your safety, close CFUC (tray icon, Quit) before you play games with kernel anti-cheat or any anti-cheat that constantly checks your running apps; the automatic pause below is only a safety net."),
            );
            toggle_row(
                ui,
                &mut cfg.general.anticheat_pause,
                "Pause CFUC while an anti-cheat is running (recommended)",
                "Hands your fans back to the BIOS, closes every connection CFUC has to the PawnIO driver and stops touching the hardware, then resumes about 10 seconds after the anti-cheat closes. Graphics-card readings stay on (read-only).",
            );
            ui.add_space(4.0);
            let status = match (&snap.paused, snap.anticheat.is_empty()) {
                (Some(reason), _) => format!("Paused now ({reason})."),
                (None, true) => "No anti-cheat is running right now.".to_string(),
                (None, false) => format!("Detected now: {} (pausing is switched off).", snap.anticheat.join(", ")),
            };
            ui.label(small_dim(status));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if snap.paused_by_user {
                    if primary_button(ui, "Resume now").clicked() {
                        shared.send(Cmd::SetManualPause(false));
                    }
                } else if secondary_button(ui, "Pause now").clicked() {
                    shared.send(Cmd::SetManualPause(true));
                }
            });
            ui.add(
                egui::Label::new(small_dim(
                    "The safest choice is to quit CFUC (tray icon, Quit) before you start a game with anti-cheat, and to leave Start with Windows off if you play such games. If you keep CFUC running, press Pause first. CFUC checks once a second and pauses as soon as it sees an anti-cheat, but a game that checks at the very instant it launches cannot be guaranteed to find CFUC already paused.",
                ))
                .wrap(),
            );

            ui.add_space(8.0);
            ui.label(strong("Also pause for these programs", 14.0));
            ui.add(
                egui::Label::new(small_dim(
                    "Add a game's program name (for example cs2.exe) if CFUC should pause whenever it runs.",
                ))
                .wrap(),
            );
            let mut remove = None;
            for (i, name) in cfg.general.anticheat_watch.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(name);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                cfg.general.anticheat_watch.remove(i);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.watch_input).hint_text("program.exe").desired_width(220.0).char_limit(64));
                if secondary_button(ui, "Add").clicked() {
                    let mut name = st.watch_input.trim().to_ascii_lowercase();
                    if !name.is_empty() && !name.contains(['\\', '/', ':']) {
                        if !name.contains('.') {
                            name.push_str(".exe");
                        }
                        if !cfg.general.anticheat_watch.contains(&name) && cfg.general.anticheat_watch.len() < 32 {
                            cfg.general.anticheat_watch.push(name);
                        }
                        st.watch_input.clear();
                    }
                }
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(small_dim(format!("Recognised automatically: {}.", anticheat::known_labels().join(", ")))).wrap());
            ui.hyperlink_to("What is known about each anti-cheat, and the limits of this feature", project::ANTICHEAT_URL);
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(
                ui,
                None,
                "Experimental hardware support",
                Some("Support that has never run on real hardware. Reading always works; these switches only decide whether CFUC may write."),
            );
            toggle_row(
                ui,
                &mut cfg.general.experimental_ite_control,
                "Allow fan control on untested ITE chips",
                "Motherboards with an ITE IT8613E, IT8620E, IT8625E, IT8628E, IT8631E, IT8638E, IT8665E, IT8686E, IT8688E, IT8689E or IT8696E fan chip are shown with their fan speeds only. Switch on to let CFUC also change those fans. Switching it off hands them back to the BIOS at once. The IT8655E is not affected: its fan control is on by default.",
            );
            toggle_row(
                ui,
                &mut cfg.general.experimental_mystic_light,
                "Control MSI Mystic Light motherboard lighting",
                "For MSI boards whose lighting controller is on OpenRGB's list of working boards. CFUC reads the controller's settings first, refuses anything that does not look right, shows one colour on every zone that is lit (no per-LED effects), never writes to its flash memory and gives the board its own lighting back when you switch this off or quit. Close MSI Center / Dragon Center first. Nobody has tried this on a real board yet and MSI's controllers have misbehaved with third-party software before: switch it on at your own risk. Graphics cards have their own switch below.",
            );
            toggle_row(
                ui,
                &mut cfg.general.experimental_mystic_gpu,
                "Control MSI graphics card lighting (GeForce and Radeon)",
                "For MSI cards that are on OpenRGB's list of working cards: GeForce GTX 10 / 16 and RTX 20 / 30, and Radeon RX 5600 XT, RX 6600 to RX 6950 and RX 7900 (checked by their PCI and MSI subsystem id; no other card or address is ever written to). CFUC reads the lighting chip first, refuses anything that does not look right, shows one static colour (no per-LED effects), never saves anything to the card's memory and puts the card's own lighting back when you switch this off, when an anti-cheat pauses CFUC and when you quit. It reaches the card's I2C bus through NVIDIA's NvAPI or AMD's driver library (ADL, installed with the Radeon driver). Close MSI Center, Afterburner, Armoury Crate / Aura Sync and any other lighting program first: they share the card's I2C bus and will overwrite each other. Only one GeForce model has ever been tried, and only the card's registers were checked, not the LEDs by eye; no Radeon has been tried at all. RTX 40 / 50 cards use a different controller and are not driven. Switch it on at your own risk.",
            );
            toggle_row(
                ui,
                &mut cfg.general.experimental_mystic_gpu_unlisted,
                "Also try MSI Radeon cards that are not on the list",
                "Needs the switch above. For an MSI Radeon RX card whose model is not on OpenRGB's list (for example an RX 5700 XT): CFUC reads address 0x68 on the card's I2C bus, the one MSI's lighting chip uses, and only goes on if the answers look exactly like that chip's; otherwise it leaves the card alone. Still a guess about a card nobody has tested, and a card that happens to answer there but is not an MSI lighting chip is the risk. If it works (or does not), please say so in a GitHub issue with the line `cfuc-diag gpulight` prints for your card. Integrated graphics are never touched.",
            );
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(ui, None, "Responsiveness", None);
            egui::Grid::new("perf").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
                ui.label("Sensor and fan update").on_hover_text("How often temperatures are read and fan speeds are adjusted");
                segmented(ui, &mut cfg.general.poll_ms, &[(500, "0.5 s"), (1000, "1 s"), (2000, "2 s")]);
                ui.end_row();
                ui.label("Lighting frame rate").on_hover_text("Only animated effects redraw; static lighting costs nothing");
                segmented(ui, &mut cfg.lighting.fps, &[(15, "15"), (30, "30"), (60, "60")]);
                ui.end_row();
            });
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(ui, None, "Safety", None);
            for line in [
                "Fans you leave on Automatic are never touched.",
                "CPU cooler fans and pumps cannot be stopped and have a minimum speed.",
                "If a temperature sensor stops answering, the fans that depend on it go to full speed.",
                "Near the CPU's thermal limit every controlled motherboard fan goes to full speed.",
                "On exit, a crash, or Quit from the tray, every fan is handed back to the BIOS or the graphics card, except the fans left on a curve of their own by \"Keep my fan curves running after CFUC closes\" (off unless you switch it on).",
                "If CFUC is force-closed from Task Manager it cannot hand fans back at that moment: they hold their last speed until CFUC next starts (it restores them first thing) or the PC restarts.",
            ] {
                ui.horizontal(|ui| {
                    widgets::icon(ui, icon::SHIELD, 14.0, TEXT_DIM);
                    ui.add(egui::Label::new(dim(line)).wrap());
                });
            }
        });
        ui.add_space(GAP - 8.0);

        card(ui, |ui| {
            card_title(ui, None, "About", None);
            ui.label(strong("Computer Fan Universal Controller", 14.0));
            ui.label(dim(format!("CFUC {}", env!("CARGO_PKG_VERSION"))));
            let dir = crate::config::config_dir();
            ui.horizontal(|ui| {
                ui.label(dim("Settings file"));
                ui.label(dir.join("config.json").display().to_string());
                if ui.link("Open folder").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
                }
            });
            ui.label(small_dim("Hardware access uses the PawnIO driver. Register maps follow the LibreHardwareMonitor and OpenRGB projects."));
        });
    });
}

// ---------------------------------------------------------------------------
// About
// ---------------------------------------------------------------------------

use crate::anticheat;
use crate::project;

fn open_link(ui: &Ui, url: &str) {
    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
}

/// "(3 hours ago)" for a time in seconds since 1970; nothing when it is unknown.
fn ago_text(when: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if when == 0 || now < when {
        return String::new();
    }
    let s = now - when;
    let plural = |n: u64, unit: &str| format!(" ({n} {unit}{} ago)", if n == 1 { "" } else { "s" });
    match s {
        0..=89 => " (just now)".to_string(),
        90..=5399 => plural((s + 30) / 60, "minute"),
        5400..=129_599 => plural((s + 1800) / 3600, "hour"),
        _ => plural((s + 43_200) / 86_400, "day"),
    }
}

/// What became of every fan the last time CFUC closed or paused, and why.
fn last_close_block(ui: &mut Ui, last: &engine::LastClose) {
    ui.add_space(8.0);
    let what = if last.how == "paused" { "paused" } else { "closed" };
    ui.label(RichText::new(format!("What became of your fans when CFUC last {what}{}", ago_text(last.when))).color(TEXT).size(13.0));
    for line in &last.lines {
        ui.add(egui::Label::new(small_dim(format!("•  {line}"))).wrap());
    }
}
/// Plain-text description of this PC and this build, for bug reports. It holds
/// hardware names only: no user name, no serial numbers, no file paths.
fn system_report(snap: &Snapshot) -> String {
    if snap.tick == 0 {
        return "Scanning hardware…".to_string();
    }
    let s = &snap.system;
    let join = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
    let chips: Vec<String> = s
        .chips
        .iter()
        .map(|c| {
            let state = match (c.supported, c.verified) {
                (true, true) => "supported, verified",
                (true, false) => "supported, untested model",
                _ => "not controllable",
            };
            format!("{} ({state})", c.name)
        })
        .collect();
    let gpus: Vec<String> = s
        .gpus
        .iter()
        .map(|g| {
            let state = match (g.can_control, g.verified) {
                (true, true) => "fan control, verified",
                (true, false) => "fan control, not yet tested on this model",
                _ if g.integrated => "integrated, no fan",
                _ => "monitor only",
            };
            let vendor = match g.vendor {
                Vendor::Nvidia => "NVIDIA",
                Vendor::Amd => "AMD",
            };
            format!("{} ({vendor}, {state})", g.name)
        })
        .collect();
    let board_fans: Vec<&FanState> = snap.fans.iter().filter(|f| matches!(f.origin, Origin::Motherboard(_))).collect();
    let board_live = board_fans.iter().filter(|f| f.rpm.is_some_and(|v| v > 0)).count();
    let gpu_fans = snap.fans.len() - board_fans.len();
    let running: Vec<String> = snap.conflicts.iter().filter(|c| c.running).map(|c| c.label.clone()).collect();

    let mut out = format!("{} {}\n", project::NAME, project::VERSION);
    out += &format!("Motherboard: {} (BIOS {})\n", s.board, s.bios);
    out += &format!("Processor: {}\n", s.cpu);
    out += &format!("Graphics: {}\n", join(&gpus));
    out += &format!("Memory: {}\n", join(&s.memory));
    out += &format!(
        "PawnIO driver: {}{}\n",
        if s.driver_ok { "running" } else { "not available" },
        s.pawnio_version.as_ref().map(|v| format!(" (version {v})")).unwrap_or_default()
    );
    out += &format!(
        "Anti-cheat detected: {}{}\n",
        join(&snap.anticheat),
        if snap.paused.is_some() { " (CFUC is paused)" } else { "" }
    );
    out += &format!("Fan controllers: {}\n", join(&chips));
    out += &format!("Motherboard fan headers: {board_live} of {} report a speed\n", board_fans.len());
    out += &format!("Graphics card fans: {gpu_fans}\n");
    for f in snap.fans.iter().filter(|f| f.problem.is_some()) {
        out += &format!("Fan problem ({}): {}\n", f.hw_label, f.problem.as_deref().unwrap_or_default());
    }
    out += &format!("Other fan/lighting software running: {}\n", join(&running));
    if let Some(last) = &snap.last_close {
        out += &format!("Last time CFUC {}{}:\n", if last.how == "paused" { "paused" } else { "closed" }, ago_text(last.when));
        for line in &last.lines {
            out += &format!("  {line}\n");
        }
    }
    for n in &s.notes {
        out += &format!("Note: {n}\n");
    }
    out
}

pub fn about(ui: &mut Ui, st: &mut UiState, snap: &Snapshot) {
    let logo = st.logo.id();
    let report = system_report(snap);
    // Present when installed with the installer (the license files sit next to the program).
    let license_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .filter(|d| d.join("LICENSE").is_file());

    scroll(ui, |ui| {
        // ---- who and what ---------------------------------------------------
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.image(egui::load::SizedTexture::new(logo, vec2(72.0, 72.0)));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new(project::FULL_NAME).font(semibold(22.0)).color(TEXT));
                    ui.label(dim(format!("{} · version {}", project::NAME, project::VERSION)));
                    ui.label("Free and open-source fan control and RGB lighting for Windows.");
                    ui.horizontal(|ui| {
                        pill(ui, "Free software", ACCENT);
                        pill(ui, project::LICENSE, CPU);
                    });
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Open on GitHub").clicked() {
                    open_link(ui, project::REPOSITORY);
                }
                if secondary_button(ui, "Report a problem").clicked() {
                    open_link(ui, project::NEW_ISSUE_URL);
                }
                if secondary_button(ui, "Releases").on_hover_text("Download newer versions").clicked() {
                    open_link(ui, project::RELEASES_URL);
                }
            });
        });
        ui.add_space(GAP - 8.0);

        // ---- the repository -------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "Project", Some("CFUC is open source. The code, the releases and the issue tracker are on GitHub."));
            egui::Grid::new("about-project").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                ui.label(dim("Repository"));
                ui.hyperlink_to(project::REPOSITORY.trim_start_matches("https://"), project::REPOSITORY);
                ui.end_row();
                ui.label(dim("Author"));
                ui.label(project::AUTHORS);
                ui.end_row();
                ui.label(dim("License"));
                ui.hyperlink_to(project::LICENSE, project::LICENSE_URL);
                ui.end_row();
                ui.label(dim("Version"));
                ui.label(project::VERSION);
                ui.end_row();
                ui.label(dim("Updates"));
                ui.hyperlink_to("Download the latest release", project::RELEASES_URL);
                ui.end_row();
                ui.label(dim("Issues"));
                ui.hyperlink_to("Report a bug or suggest a feature", project::ISSUES_URL);
                ui.end_row();
                ui.label(dim("Security"));
                ui.hyperlink_to("Report a vulnerability privately", project::SECURITY_URL);
                ui.end_row();
                ui.label(dim("Contributing"));
                ui.hyperlink_to("How to help", project::CONTRIBUTING_URL);
                ui.end_row();
            });
        });
        ui.add_space(GAP - 8.0);

        // ---- for bug reports -------------------------------------------------
        card(ui, |ui| {
            card_title(
                ui,
                None,
                "System information",
                Some("Paste this into a bug report. It is only copied when you press the button; nothing is sent anywhere."),
            );
            egui::Frame::new().fill(SIDEBAR).corner_radius(8).inner_margin(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&report).monospace().size(12.0).color(TEXT_DIM)).wrap());
            });
            ui.add_space(6.0);
            if secondary_button(ui, "Copy system info").clicked() {
                ui.ctx().copy_text(report.clone());
                st.toast("System information copied to the clipboard");
            }
        });
        ui.add_space(GAP - 8.0);

        // ---- legal -----------------------------------------------------------
        card(ui, |ui| {
            card_title(ui, None, "Legal", None);
            ui.add(
                egui::Label::new(dim(
                    "CFUC is free software under the GNU General Public License, version 3 or later, and comes with no warranty. \
                     It controls hardware directly: use it at your own risk and keep your motherboard's own temperature protections enabled.",
                ))
                .wrap(),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(small_dim(
                    "Product and company names are trademarks of their owners. CFUC is not affiliated with or endorsed by ASUS, NVIDIA, \
                     AMD, Kingston, Riot Games, Epic Games, FACEIT, BattlEye or any other vendor mentioned in the program. \
                     CFUC cannot guarantee that it works with any particular anti-cheat; see the README.",
                ))
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("Notices and credits", project::NOTICE_URL);
                ui.hyperlink_to("Third-party licenses", project::THIRD_PARTY_URL);
                ui.hyperlink_to("Privacy", project::PRIVACY_URL);
                ui.hyperlink_to("Full license text", project::LICENSE_URL);
            });
            if let Some(dir) = &license_dir {
                ui.add_space(6.0);
                if secondary_button(ui, "Open the license files on this PC").clicked() {
                    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                }
            }
        });
        ui.add_space(GAP - 8.0);
        ui.label(small_dim(
            "Built with Rust and egui. Hardware access through the PawnIO driver. With thanks to the LibreHardwareMonitor and OpenRGB projects.",
        ));
    });
}