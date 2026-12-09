// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! The window: navigation, header and the pages.

mod pages;
pub mod theme;
pub mod widgets;

use crate::autostart;
use crate::config::Profile;
use crate::engine::{Shared, Snapshot};
use crate::shell;
use eframe::egui::{self, vec2, Align, Align2, CursorIcon, Layout, Margin, RichText, Sense, StrokeKind};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Cooling,
    Lighting,
    Devices,
    Settings,
    About,
}

const NAV: [(Page, char, &str, &str); 6] = [
    (Page::Dashboard, icon::HOME, "Dashboard", "Temperatures and fans at a glance"),
    (Page::Cooling, icon::COOLING, "Cooling", "Fan modes and temperature curves"),
    (Page::Lighting, icon::LIGHTING, "Lighting", "Effects, palettes and LED zones"),
    (Page::Devices, icon::DEVICES, "Devices", "Detected hardware and other control software"),
    (Page::Settings, icon::SETTINGS, "Settings", "Startup and behaviour"),
    (Page::About, icon::INFO, "About", "Version, license and project links"),
];

const HISTORY: usize = 120;

pub const WINDOW_SIZE: [f32; 2] = [1180.0, 780.0];

/// The two tabs of the Cooling page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CoolingTab {
    Fans,
    Profiles,
}

/// What a new custom profile starts from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProfileBase {
    /// Whatever the fans are doing right now.
    Current,
    /// One of the built-in optimized setups.
    Preset(Profile),
}

pub struct UiState {
    pub page: Page,
    pub cooling_tab: CoolingTab,
    /// Name typed into the "create a profile" box.
    pub profile_name: String,
    pub profile_base: ProfileBase,
    /// Profile whose Delete button has been clicked once.
    pub confirm_delete: Option<usize>,
    pub selected_fan: Option<String>,
    history: HashMap<String, VecDeque<f32>>,
    last_tick: u64,
    toast: Option<(String, Instant)>,
    last_message: u64,
    /// `None` while the scheduled task is being queried.
    pub autostart: Arc<Mutex<Option<autostart::State>>>,
    pub autostart_error: Arc<Mutex<Option<String>>>,
    pub show_empty_headers: bool,
    pub setup_profile: Profile,
    pub epoch: Instant,
    /// The app logo, shown in the sidebar.
    logo: egui::TextureHandle,
    /// Text typed into the "add a program to watch" box (Settings).
    pub watch_input: String,
}

impl UiState {
    fn new(logo: egui::TextureHandle) -> Self {
        let s = Self {
            page: Page::Dashboard,
            cooling_tab: CoolingTab::Fans,
            profile_name: String::new(),
            profile_base: ProfileBase::Current,
            confirm_delete: None,
            selected_fan: None,
            history: HashMap::new(),
            last_tick: 0,
            toast: None,
            last_message: 0,
            autostart: Arc::new(Mutex::new(None)),
            autostart_error: Arc::new(Mutex::new(None)),
            show_empty_headers: false,
            setup_profile: Profile::Balanced,
            epoch: Instant::now(),
            logo,
            watch_input: String::new(),
        };
        s.refresh_autostart();
        s
    }

    pub fn series(&self, key: &str) -> Vec<f32> {
        self.history.get(key).map(|d| d.iter().copied().collect()).unwrap_or_default()
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// Queries Task Scheduler off the UI thread (it takes a moment).
    pub fn refresh_autostart(&self) {
        let slot = self.autostart.clone();
        std::thread::spawn(move || {
            let state = autostart::state();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
        });
    }

    pub fn set_autostart(&self, on: bool, repaint: impl Fn() + Send + 'static) {
        let (slot, error) = (self.autostart.clone(), self.autostart_error.clone());
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
        std::thread::spawn(move || {
            let result = if on { autostart::enable() } else { autostart::disable() };
            *error.lock().unwrap_or_else(|e| e.into_inner()) = result.err();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(autostart::state());
            repaint();
        });
    }

    fn absorb(&mut self, snap: &Snapshot) {
        if snap.tick != self.last_tick {
            self.last_tick = snap.tick;
            let mut push = |key: String, value: f32| {
                let d = self.history.entry(key).or_default();
                if d.len() >= HISTORY {
                    d.pop_front();
                }
                d.push_back(value);
            };
            for t in &snap.temps {
                if let Some(v) = t.value {
                    push(format!("t:{}", t.id), v);
                }
            }
            for f in &snap.fans {
                if let Some(v) = f.rpm {
                    push(format!("r:{}", f.id), v as f32);
                }
            }
        }
        if let Some((serial, text)) = &snap.message {
            if *serial != self.last_message {
                self.last_message = *serial;
                self.toast = Some((text.clone(), Instant::now()));
            }
        }
    }
}

/// One open window. It is created each time the window is opened and dropped
/// when it closes; everything that must outlive the window lives in `Shared`.
pub struct App {
    shared: Arc<Shared>,
    state: UiState,
    dirty_since: Option<Instant>,
    has_tray: bool,
    tooltip_tick: u64,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shared: Arc<Shared>, has_tray: bool) -> Self {
        theme::install(&cc.egui_ctx);

        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let mut hwnd = 0;
        if let Ok(handle) = cc.window_handle() {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                hwnd = h.hwnd.get();
            }
        }
        shell::window_opened(hwnd, cc.egui_ctx.clone());

        let ctx = cc.egui_ctx.clone();
        shared.set_repaint(move || ctx.request_repaint());
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([64, 64], &shell::icon_rgba(64)),
            egui::TextureOptions::LINEAR,
        );
        #[allow(unused_mut)] // only the debug-build page override below changes it
        let mut state = UiState::new(logo);
        // Development aid (debug builds only): open on a given page.
        #[cfg(debug_assertions)]
        if let Ok(page) = std::env::var("CFUC_PAGE") {
            state.page = match page.as_str() {
                "cooling" => Page::Cooling,
                "lighting" => Page::Lighting,
                "devices" => Page::Devices,
                "settings" => Page::Settings,
                "about" => Page::About,
                _ => Page::Dashboard,
            };
        }
        #[cfg(debug_assertions)]
        if std::env::var("CFUC_COOLING_TAB").is_ok_and(|t| t == "profiles") {
            state.cooling_tab = CoolingTab::Profiles;
        }
        Self { shared, state, dirty_since: None, has_tray, tooltip_tick: 0 }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let shared = self.shared.clone();

        // Development aids (debug builds only), each after N seconds:
        // quit, close the window like the close button, quit like the tray.
        #[cfg(debug_assertions)]
        {
            let due = |name: &str| {
                std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok()).map(|secs| self.state.epoch.elapsed().as_secs() >= secs)
            };
            let (exit, close, tray) = (due("CFUC_EXIT_AFTER"), due("CFUC_CLOSE_AFTER"), due("CFUC_TRAY_QUIT_AFTER"));
            if exit == Some(true) && !shell::QUITTING.swap(true, Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if close == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if tray == Some(true) {
                shell::request_quit(&shared);
            }
            if exit.is_some() || close.is_some() || tray.is_some() {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        // Closing the window either leaves CFUC running in the tray or
        // ends it, depending on the setting. Either way the window itself
        // goes away, so nothing is drawn or kept in memory while hidden.
        if ctx.input(|i| i.viewport().close_requested()) {
            let to_tray = self.has_tray && shared.config.read().unwrap_or_else(|e| e.into_inner()).general.close_to_tray;
            if !to_tray {
                shell::QUITTING.store(true, Ordering::SeqCst);
            }
        }

        let snap = shared.snapshot();
        self.state.absorb(&snap);
        if self.has_tray && snap.tick >= self.tooltip_tick + 5 {
            self.tooltip_tick = snap.tick;
            shell::refresh_tooltip(&snap);
        }

        let changed;
        {
            let mut cfg = shared.config.write().unwrap_or_else(|e| e.into_inner());
            let before = cfg.clone();
            let state = &mut self.state;

            egui::SidePanel::left("nav")
                .exact_width(212.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(12, 16)))
                .show(ctx, |ui| sidebar(ui, state, &snap, cfg.lighting.enabled));

            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 24, right: 12, top: 18, bottom: 12 }))
                .show(ctx, |ui| {
                    header(ui, state.page, &snap);
                    match state.page {
                        Page::Dashboard => pages::dashboard(ui, state, &mut cfg, &snap, &shared),
                        Page::Cooling => pages::cooling(ui, state, &mut cfg, &snap, &shared),
                        Page::Lighting => pages::lighting(ui, state, &mut cfg, &snap, &shared),
                        Page::Devices => pages::devices(ui, state, &mut cfg, &snap, &shared),
                        Page::Settings => pages::settings(ui, state, &mut cfg, &snap, &shared),
                        Page::About => pages::about(ui, state, &snap),
                    }
                });
            changed = *cfg != before;
        }

        // Save a moment after the last change rather than on every drag step.
        if changed {
            self.dirty_since = Some(Instant::now());
        }
        if let Some(since) = self.dirty_since {
            if since.elapsed() >= Duration::from_millis(600) {
                shared.save_config();
                self.dirty_since = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(650));
            }
        }

        if let Some((text, at)) = &self.state.toast {
            let age = at.elapsed();
            if age < Duration::from_secs(5) {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
                    .order(egui::Order::Foreground)
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(MUTED_HI)
                            .stroke(stroke(1.0, BORDER_STRONG))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(16, 10))
                            .show(ui, |ui| ui.label(RichText::new(text).color(TEXT)));
                    });
                ctx.request_repaint_after(Duration::from_secs(5) - age);
            } else {
                self.state.toast = None;
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // The engine keeps running; only the window is going away.
        self.shared.clear_repaint();
        shell::window_closed();
        self.shared.save_config();
    }
}

fn sidebar(ui: &mut egui::Ui, state: &mut UiState, snap: &Snapshot, lighting_on: bool) {
    // Brand
    ui.horizontal(|ui| {
        ui.image(egui::load::SizedTexture::new(state.logo.id(), vec2(30.0, 30.0)));
        ui.add_space(2.0);
        ui.label(RichText::new("CFUC").font(semibold(20.0)).color(TEXT)).on_hover_text("Computer Fan Universal Controller");
    });
    ui.add_space(18.0);

    for (page, glyph, label, _) in NAV {
        let selected = state.page == page;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            if selected {
                p.rect_filled(rect, 8.0, CARD);
                p.rect_filled(
                    egui::Rect::from_min_size(rect.left_center() - vec2(0.0, 9.0), vec2(3.0, 18.0)),
                    1.5,
                    ACCENT,
                );
            } else if resp.hovered() {
                p.rect_filled(rect, 8.0, CARD.gamma_multiply(0.6));
            }
            if resp.has_focus() {
                p.rect_stroke(rect, 8.0, stroke(1.5, TEXT), StrokeKind::Inside);
            }
            let ink = if selected || resp.hovered() { TEXT } else { TEXT_DIM };
            let font = icon_font(16.0);
            let mut x = rect.left() + 14.0;
            if ui.fonts(|f| f.has_glyph(&font, glyph)) {
                p.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, glyph, font, ink);
                x += 28.0;
            }
            p.text(
                egui::pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                if selected { semibold(14.0) } else { regular(14.0) },
                ink,
            );
        }
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            state.page = page;
        }
        ui.add_space(-4.0);
    }

    // Status, pinned to the bottom.
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        ui.label(widgets::small_dim(format!("Version {}", env!("CARGO_PKG_VERSION"))));
        ui.add_space(4.0);
        let controlled = snap.fans.iter().filter(|f| f.controlled).count();
        widgets::pill(ui, if lighting_on { "Lighting on" } else { "Lighting off" }, if lighting_on { ACCENT } else { TEXT_DIM });
        if snap.paused.is_some() {
            widgets::pill(ui, "Paused", WARN);
        } else if controlled > 0 {
            widgets::pill(ui, &format!("Controlling {controlled} fan{}", if controlled == 1 { "" } else { "s" }), ACCENT);
        } else {
            widgets::pill(ui, "Monitoring only", TEXT_DIM);
        }
    });
}

fn header(ui: &mut egui::Ui, page: Page, snap: &Snapshot) {
    let (_, _, title, subtitle) = NAV.iter().find(|n| n.0 == page).copied().unwrap_or(NAV[0]);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(semibold(22.0)).color(TEXT));
            ui.label(widgets::dim(subtitle));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            if let Some(reason) = &snap.paused {
                widgets::pill(ui, "Paused", WARN).on_hover_text(format!("CFUC is paused ({reason}). Your fans are under BIOS control."));
            }
            if snap.failsafe.is_some() {
                widgets::pill(ui, "Safety override active", DANGER);
            }
            if snap.busy {
                widgets::pill(ui, "Working…", WARN);
            }
            if snap.tick > 0 && !snap.system.driver_ok {
                widgets::pill(ui, "Hardware driver missing", DANGER);
            }
        });
    });
    ui.add_space(GAP);
}
