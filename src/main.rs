// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

// No console window in release builds; debug builds keep one for diagnostics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cfuc::config::Config;
use cfuc::engine::Shared;
use cfuc::{engine, lighting, shell, ui};
use eframe::egui;
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn main() {
    // Used by the installer and uninstaller (and available to anyone): switch
    // the "Start with Windows" entry on or off without opening the program.
    // The exit code says whether it worked.
    let wants = |flag: &str| std::env::args().any(|a| a == flag);
    if wants("--enable-autostart") || wants("--disable-autostart") {
        let result = if wants("--enable-autostart") { cfuc::autostart::enable() } else { cfuc::autostart::disable() };
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }

    shell::init_main_thread();
    // A second launch brings the running copy to the front; `--quit` asks
    // it to exit cleanly instead (useful before replacing the executable).
    let quit = std::env::args().any(|a| a == "--quit");
    if !shell::single_instance(quit) || quit {
        return;
    }

    let config = Config::load();
    let start_hidden = config.general.start_minimized || std::env::args().any(|a| a == "--minimized");
    let shared = engine::start(config, true);
    lighting::start(&shared);
    shell::listen_for_quit(shared.clone());

    // Whatever goes wrong, the fans must end up back under automatic control.
    let hook_shared = shared.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() != Some("engine") {
            hook_shared.emergency_stop();
        }
        default_hook(info);
    }));

    // The engine runs for the whole life of the process. The window comes
    // and goes: open, then (if there is a tray icon to come back from) wait
    // in the tray until it is wanted again.
    let has_tray = shell::create_tray(shared.clone());
    let mut open = !start_hidden || !has_tray;
    loop {
        if open {
            let result = run_window(&shared, has_tray);
            // Normally done by the window itself; repeated in case it
            // never got as far as running.
            shared.clear_repaint();
            shell::window_closed();
            if let Err(e) = result {
                shell::error_box(&format!("CFUC could not open its window:\n{e}"));
                break;
            }
        }
        if shell::QUITTING.load(Ordering::SeqCst) || !has_tray {
            break;
        }
        if !shell::wait_in_tray(&shared) {
            break;
        }
        open = true;
    }

    shell::remove_tray();
    shared.save_config();
    shared.shutdown();
}

/// Opens the window and returns once it has been closed.
fn run_window(shared: &Arc<Shared>, has_tray: bool) -> eframe::Result {
    let icon = egui::IconData { rgba: shell::icon_rgba(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CFUC")
            .with_inner_size(ui::WINDOW_SIZE)
            .with_min_inner_size([980.0, 640.0])
            .with_icon(Arc::new(icon)),
        // Return when the window closes instead of ending the process, so it
        // can be opened again from the tray.
        run_and_return: true,
        ..Default::default()
    };
    let shared = shared.clone();
    eframe::run_native("CFUC", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, shared, has_tray)))))
}
