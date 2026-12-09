// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Anti-cheat awareness.
//!
//! Kernel anti-cheats (Riot Vanguard, FACEIT, Easy Anti-Cheat, BattlEye, ...)
//! are suspicious of third-party hardware drivers, and some of them block
//! specific ones. CFUC does **not** try to hide from them, and nothing here
//! evades anything. It only answers one question, "is an anti-cheat running
//! right now?", so that the engine can step aside: hand the fans back and
//! close every connection to the PawnIO driver until the game is over. (The
//! driver itself is a Plug and Play driver that Windows keeps loaded; CFUC
//! cannot and does not unload it.)
//!
//! Detection looks at the names of running programs and the state of a few
//! Windows services, all locally; nothing is recorded or sent anywhere. The
//! lists are best-effort: users can add their own program names in Settings.

use crate::hw::win::wide;
use crate::takeover;
use std::collections::{BTreeSet, HashSet};
use std::ptr::null;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS,
};

/// Services that are stopped (demand start) until a protected game launches.
const SERVICES: &[(&str, &str)] = &[
    ("vgc", "Riot Vanguard"),
    ("EasyAntiCheat_EOS", "Easy Anti-Cheat"),
    ("EasyAntiCheat", "Easy Anti-Cheat"),
    ("BEService", "BattlEye"),
    ("FACEITService", "FACEIT Anti-Cheat"),
];

/// Programs that exist only while a protected game or its anti-cheat runs.
/// Launchers and tray helpers are left out on purpose: they stay open for
/// hours without a game, and pausing for them would make CFUC useless.
const PROCESSES: &[(&str, &str)] = &[
    ("vgc.exe", "Riot Vanguard"),
    ("VALORANT-Win64-Shipping.exe", "VALORANT"),
    ("League of Legends.exe", "League of Legends"),
    ("EasyAntiCheat_EOS.exe", "Easy Anti-Cheat"),
    ("EasyAntiCheat.exe", "Easy Anti-Cheat"),
    ("BEService.exe", "BattlEye"),
    ("BEService_x64.exe", "BattlEye"),
    ("EAAntiCheat.GameService.exe", "EA anti-cheat"),
];

/// The anti-cheats CFUC recognises by itself, for display.
pub fn known_labels() -> Vec<&'static str> {
    let mut v: Vec<&str> = SERVICES.iter().chain(PROCESSES.iter()).map(|(_, label)| *label).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Pure matching, separate from the Windows calls so it can be tested.
/// Inputs are lower-case. Returns the distinct labels that are active.
pub fn match_active(processes: &HashSet<String>, services: &HashSet<String>, extra: &[String]) -> Vec<String> {
    let mut found = BTreeSet::new();
    for (image, label) in PROCESSES {
        if processes.contains(&image.to_ascii_lowercase()) {
            found.insert((*label).to_string());
        }
    }
    for (service, label) in SERVICES {
        if services.contains(&service.to_ascii_lowercase()) {
            found.insert((*label).to_string());
        }
    }
    for name in extra {
        let name = name.trim().to_ascii_lowercase();
        if !name.is_empty() && processes.contains(&name) {
            found.insert(format!("{name} (added by you)"));
        }
    }
    found.into_iter().collect()
}

/// Which anti-cheat components are running right now (empty = none).
pub fn detect(extra: &[String]) -> Vec<String> {
    let processes: HashSet<String> = takeover::processes().into_iter().map(|(_, name)| name.to_ascii_lowercase()).collect();
    match_active(&processes, &running_services(), extra)
}

/// Lower-case names of the watched services that are running or starting.
fn running_services() -> HashSet<String> {
    let mut out = HashSet::new();
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return out;
        }
        for (name, _) in SERVICES {
            let w = wide(name);
            let svc = OpenServiceW(scm, w.as_ptr(), SERVICE_QUERY_STATUS);
            if svc.is_null() {
                continue; // not installed
            }
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            if QueryServiceStatus(svc, &mut status) != 0
                && matches!(status.dwCurrentState, SERVICE_RUNNING | SERVICE_START_PENDING)
            {
                out.insert(name.to_ascii_lowercase());
            }
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_ascii_lowercase()).collect()
    }

    #[test]
    fn nothing_running_means_nothing_detected() {
        assert!(match_active(&set(&["explorer.exe", "chrome.exe"]), &set(&[]), &[]).is_empty());
    }

    #[test]
    fn recognises_services_and_programs_and_merges_duplicates() {
        let found = match_active(&set(&["VALORANT-Win64-Shipping.exe", "EasyAntiCheat_EOS.exe"]), &set(&["EasyAntiCheat_EOS", "BEService"]), &[]);
        assert_eq!(found, vec!["BattlEye", "Easy Anti-Cheat", "VALORANT"]);
    }

    #[test]
    fn launchers_alone_do_not_count() {
        for launcher in ["RiotClientServices.exe", "EpicGamesLauncher.exe", "vgtray.exe", "LeagueClient.exe", "faceit.exe"] {
            assert!(match_active(&set(&[launcher]), &set(&[]), &[]).is_empty(), "{launcher}");
        }
    }

    #[test]
    fn user_added_programs_match_ignoring_case_and_spaces() {
        let found = match_active(&set(&["notepad.exe"]), &set(&[]), &[" Notepad.EXE ".to_string(), "".to_string(), "other.exe".to_string()]);
        assert_eq!(found, vec!["notepad.exe (added by you)"]);
    }

    #[test]
    fn known_labels_are_unique_and_sorted() {
        let l = known_labels();
        assert!(l.windows(2).all(|w| w[0] < w[1]));
        assert!(l.contains(&"Riot Vanguard") && l.contains(&"BattlEye"));
    }

    #[test]
    fn detection_runs_against_the_real_system_without_failing() {
        // Whatever is running on the machine running the tests, this must not panic.
        let _ = detect(&["definitely-not-a-running-program.exe".to_string()]);
    }

    /// Run with `cargo test --release -- --ignored --nocapture detection_cost`.
    #[test]
    #[ignore]
    fn detection_cost() {
        let extra = vec!["a.exe".to_string()];
        let t = std::time::Instant::now();
        for _ in 0..200 {
            let _ = detect(&extra);
        }
        println!("detect(): {:?} per call", t.elapsed() / 200);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            let _ = takeover::processes();
        }
        println!("process list alone: {:?} per call", t.elapsed() / 200);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            let _ = running_services();
        }
        println!("service states alone: {:?} per call", t.elapsed() / 200);
    }
}
