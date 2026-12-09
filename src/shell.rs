// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Windows shell glue: single instance, the tray icon, and the hand-over
//! between "window open" and "running in the tray".
//!
//! While the window is open the UI framework pumps the thread's messages.
//! When it is closed the window is destroyed completely and `wait_in_tray`
//! pumps them instead, which costs nothing until the user asks for the
//! window again. (Merely hiding the window would leave the UI framework
//! polling for a repaint that never comes.)

use crate::engine::{Cmd, Shared, Snapshot};
use crate::hw::win::wide;
use eframe::egui;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentThreadId, OpenEventW, SetEvent,
    SetProcessWorkingSetSize, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IsIconic, KillTimer, MessageBoxW, PostMessageW, PostThreadMessageW,
    SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, MB_ICONERROR, MB_OK, MSG, SW_RESTORE, SW_SHOW,
    WM_APP, WM_CLOSE, WM_TIMER,
};

const INSTANCE_MUTEX: &str = "Local\\CFUC.Instance";
const SHOW_EVENT: &str = "Local\\CFUC.Show";
const QUIT_EVENT: &str = "Local\\CFUC.Quit";
const EVENT_MODIFY_STATE: u32 = 0x0002;
/// Thread message that wakes `wait_in_tray` so it re-checks the flags.
const WM_WAKE: u32 = WM_APP + 1;

/// Set once the user asked to quit; the window then closes for good.
pub static QUITTING: AtomicBool = AtomicBool::new(false);
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
/// Native handle of the open window, 0 while there is none.
static HWND: AtomicIsize = AtomicIsize::new(0);
static SHOW_REQUEST: AtomicBool = AtomicBool::new(false);
static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);

thread_local! {
    /// The tray icon lives on the main thread, where its callbacks run.
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

/// Must be called first thing on the main thread.
pub fn init_main_thread() {
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
}

fn wake_main() {
    let thread = MAIN_THREAD.load(Ordering::SeqCst);
    if thread != 0 {
        unsafe { PostThreadMessageW(thread, WM_WAKE, 0, 0) };
    }
}

pub fn window_opened(hwnd: isize, ctx: egui::Context) {
    HWND.store(hwnd, Ordering::SeqCst);
    *CONTEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
}

pub fn window_closed() {
    HWND.store(0, Ordering::SeqCst);
    *CONTEXT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn window_is_open() -> bool {
    HWND.load(Ordering::SeqCst) != 0
}

fn repaint() {
    if let Some(ctx) = CONTEXT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}

/// Brings the window to the front, opening it first if CFUC is only
/// in the tray. Safe to call from any thread.
pub fn request_show() {
    let h = HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let h = h as HANDLE;
            ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        }
        repaint();
    } else {
        SHOW_REQUEST.store(true, Ordering::SeqCst);
        wake_main();
    }
}

/// Ends the program: the window (if any) closes, the main loop stops, and
/// `main` hands the hardware back. Safe to call from any thread.
pub fn request_quit(shared: &Arc<Shared>) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let h = HWND.load(Ordering::SeqCst);
    if h == 0 {
        wake_main();
        return;
    }
    if let Some(ctx) = CONTEXT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }
    unsafe { PostMessageW(h as HANDLE, WM_CLOSE, 0, 0) };

    // A minimized window may never draw the frame that completes the close.
    // The fans must be handed back regardless, so do not wait on it forever.
    let shared = shared.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        if window_is_open() {
            shared.save_config();
            shared.shutdown();
            std::process::exit(0);
        }
    });
}

/// Runs while CFUC has no window. Returns true when the window should
/// be opened and false when the program should end.
pub fn wait_in_tray(shared: &Arc<Shared>) -> bool {
    unsafe {
        // The window's memory (fonts, textures, GL driver) is no longer
        // needed; let Windows take the pages back while we sit in the tray.
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        let timer = SetTimer(null_mut(), 0, 5000, None);
        let mut msg: MSG = std::mem::zeroed();
        let open = loop {
            if QUITTING.load(Ordering::SeqCst) {
                break false;
            }
            if SHOW_REQUEST.swap(false, Ordering::SeqCst) {
                break true;
            }
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                QUITTING.store(true, Ordering::SeqCst);
                break false;
            }
            if msg.hwnd.is_null() && msg.message == WM_WAKE {
                continue;
            }
            if msg.hwnd.is_null() && msg.message == WM_TIMER {
                refresh_tooltip(&shared.snapshot());
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        };
        KillTimer(null_mut(), timer);
        open
    }
}

/// Runs `action` every time the named event is signalled by another copy.
fn listen(event_name: &str, action: impl Fn() + Send + 'static) {
    let name = wide(event_name);
    let event = unsafe { CreateEventW(null(), 0, 0, name.as_ptr()) };
    if !event.is_null() {
        let event = event as isize;
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
                action();
            }
        });
    }
}

fn signal(event_name: &str) {
    let name = wide(event_name);
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
        }
    }
}

/// True when this is the only running copy. Otherwise the running copy is
/// asked to show its window (or to quit, with `quit`) and false is returned.
pub fn single_instance(quit: bool) -> bool {
    let name = wide(INSTANCE_MUTEX);
    // Deliberately never closed: the mutex must live as long as the process.
    let mutex = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if mutex.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        signal(if quit { QUIT_EVENT } else { SHOW_EVENT });
        return false;
    }
    listen(SHOW_EVENT, request_show);
    true
}

/// Lets `cfuc.exe --quit` end this copy cleanly (fans handed back).
pub fn listen_for_quit(shared: Arc<Shared>) {
    listen(QUIT_EVENT, move || request_quit(&shared));
}

pub fn error_box(text: &str) {
    let (text, title) = (wide(text), wide("CFUC"));
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// The app logo as raw RGBA (straight alpha) at the sizes that are embedded;
/// the files are produced by `tools/make-logo.ps1`.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    match size {
        32 => include_bytes!("../assets/logo/icon-32.rgba").to_vec(),
        64 => include_bytes!("../assets/logo/icon-64.rgba").to_vec(),
        _ => panic!("no {size} px logo is embedded"),
    }
}

/// Creates the tray icon with its menu. Must be called on the main thread.
/// Returns false when the icon could not be created.
pub fn create_tray(shared: Arc<Shared>) -> bool {
    let menu = Menu::new();
    let open = MenuItem::new("Open CFUC", true, None);
    let pause = MenuItem::new("Pause / resume for gaming", true, None);
    let quit = MenuItem::new("Quit (fans return to automatic)", true, None);
    if menu.append_items(&[&open, &pause, &PredefinedMenuItem::separator(), &quit]).is_err() {
        return false;
    }
    let Ok(icon) = Icon::from_rgba(icon_rgba(32), 32, 32) else { return false };
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("CFUC")
        .with_icon(icon)
        .build();
    let Ok(tray) = tray else { return false };
    TRAY.with(|t| *t.borrow_mut() = Some(tray));

    let (open_id, pause_id, quit_id) = (open.id().clone(), pause.id().clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id {
            request_show();
        } else if e.id == pause_id {
            let on = !shared.snapshot().paused_by_user;
            shared.send(Cmd::SetManualPause(on));
        } else if e.id == quit_id {
            request_quit(&shared);
        }
    }));
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            request_show();
        }
    }));
    true
}

/// Removes the tray icon. Must be called on the main thread before exit so
/// no dead icon is left behind in the notification area.
pub fn remove_tray() {
    TRAY.with(|t| t.borrow_mut().take());
}

/// Shows the main temperatures when hovering the tray icon. Main thread only.
pub fn refresh_tooltip(snap: &Snapshot) {
    let mut tip = String::from("CFUC");
    for t in snap.temps.iter().filter(|t| matches!(t.id.as_str(), "cpu" | "gpu0")) {
        if let Some(v) = t.value {
            tip += &format!("\n{} {v:.0} °C", t.label);
        }
    }
    let controlled = snap.fans.iter().filter(|f| f.controlled).count();
    if let Some(reason) = &snap.paused {
        tip += &format!("\nPaused ({reason})");
    } else if controlled > 0 {
        tip += &format!("\nControlling {controlled} fan{}", if controlled == 1 { "" } else { "s" });
    }
    TRAY.with(|t| {
        if let Some(tray) = t.borrow().as_ref() {
            let _ = tray.set_tooltip(Some(&tip));
        }
    });
}
