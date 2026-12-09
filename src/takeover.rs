// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Finds other programs that drive the same fans or LEDs and takes the
//! hardware away from them (stopping their services / processes), with a way
//! to hand it back.

use crate::hw::win::{from_wide, wide};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW,
    QueryServiceConfigW, QueryServiceStatus, StartServiceW, QUERY_SERVICE_CONFIGW, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_CHANGE_CONFIG, SERVICE_CONTROL_STOP, SERVICE_NO_CHANGE,
    SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    SERVICE_STOP, SERVICE_STOPPED, SERVICE_STOP_PENDING,
};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

pub const START_AUTO: u32 = 2;
pub const START_MANUAL: u32 = 3;
pub const START_DISABLED: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Claims {
    Fans,
    Lighting,
    Both,
}

impl Claims {
    pub fn label(self) -> &'static str {
        match self {
            Claims::Fans => "Fans",
            Claims::Lighting => "Lighting",
            Claims::Both => "Fans + lighting",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Service,
    Process,
}

struct Known {
    kind: Kind,
    /// Service name, or process image name (compared case-insensitively;
    /// a trailing `*` matches any suffix).
    name: &'static str,
    label: &'static str,
    claims: Claims,
}

const KNOWN: &[Known] = &[
    Known { kind: Kind::Service, name: "AsusFanControlService", label: "ASUS Fan Xpert service", claims: Claims::Fans },
    Known { kind: Kind::Service, name: "LightingService", label: "ASUS Aura Sync lighting service", claims: Claims::Lighting },
    Known { kind: Kind::Service, name: "ArmouryCrateService", label: "Armoury Crate service", claims: Claims::Both },
    Known { kind: Kind::Service, name: "asComSvc", label: "ASUS Com Service (hardware bridge)", claims: Claims::Fans },
    Known { kind: Kind::Service, name: "SONiXDDRService", label: "SONiX memory lighting service", claims: Claims::Lighting },
    Known { kind: Kind::Service, name: "CorsairService", label: "Corsair iCUE service", claims: Claims::Both },
    Known { kind: Kind::Service, name: "CorsairLLAService", label: "Corsair iCUE hardware service", claims: Claims::Both },
    Known { kind: Kind::Service, name: "Mystic_Light_Service", label: "MSI Mystic Light service", claims: Claims::Lighting },
    Known { kind: Kind::Service, name: "MSI_Center_Service", label: "MSI Center service", claims: Claims::Both },
    Known { kind: Kind::Process, name: "AacAmbientLighting.exe", label: "ASUS Aura ambient lighting", claims: Claims::Lighting },
    Known { kind: Kind::Process, name: "Aac*Hal_x64.exe", label: "ASUS Aura device bridge", claims: Claims::Lighting },
    Known { kind: Kind::Process, name: "Aac*Hal_x86.exe", label: "ASUS Aura device bridge", claims: Claims::Lighting },
    Known { kind: Kind::Process, name: "ArmouryCrate.exe", label: "Armoury Crate", claims: Claims::Both },
    Known { kind: Kind::Process, name: "ArmourySocketServer.exe", label: "Armoury Crate socket server", claims: Claims::Both },
    Known { kind: Kind::Process, name: "SignalRgb.exe", label: "SignalRGB", claims: Claims::Both },
    Known { kind: Kind::Process, name: "OpenRGB.exe", label: "OpenRGB", claims: Claims::Lighting },
    Known { kind: Kind::Process, name: "FanControl.exe", label: "FanControl", claims: Claims::Fans },
    Known { kind: Kind::Process, name: "iCUE.exe", label: "Corsair iCUE", claims: Claims::Both },
    Known { kind: Kind::Process, name: "NZXT CAM.exe", label: "NZXT CAM", claims: Claims::Both },
    Known { kind: Kind::Process, name: "MSIAfterburner.exe", label: "MSI Afterburner (GPU fan curve)", claims: Claims::Fans },
    Known { kind: Kind::Process, name: "ArgusMonitor.exe", label: "Argus Monitor", claims: Claims::Fans },
    Known { kind: Kind::Process, name: "speedfan.exe", label: "SpeedFan", claims: Claims::Fans },
];

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub kind: Kind,
    /// Service name or exact process image name.
    pub name: String,
    pub label: String,
    pub claims: Claims,
    pub running: bool,
    /// Services only: 2 = automatic, 3 = manual, 4 = disabled.
    pub start_type: Option<u32>,
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseServiceHandle(self.0) };
        }
    }
}

fn open_service(name: &str, access: u32) -> Option<(Handle, Handle)> {
    let scm = Handle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) });
    if scm.0.is_null() {
        return None;
    }
    let w = wide(name);
    let svc = Handle(unsafe { OpenServiceW(scm.0, w.as_ptr(), access) });
    if svc.0.is_null() {
        return None;
    }
    Some((scm, svc))
}

fn service_state(svc: &Handle) -> Option<u32> {
    let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    (unsafe { QueryServiceStatus(svc.0, &mut status) } != 0).then_some(status.dwCurrentState)
}

fn service_start_type(svc: &Handle) -> Option<u32> {
    // QUERY_SERVICE_CONFIGW is followed by its strings; 8 KiB is the
    // documented maximum. u64 storage keeps the struct aligned.
    let mut buf = vec![0u64; 1024];
    let mut needed = 0u32;
    let ok = unsafe {
        QueryServiceConfigW(svc.0, buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW, (buf.len() * 8) as u32, &mut needed)
    };
    (ok != 0).then(|| unsafe { (*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW)).dwStartType })
}

pub(crate) fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                out.push((entry.th32ProcessID, from_wide(&entry.szExeFile)));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

fn matches_pattern(pattern: &str, image: &str) -> bool {
    let (p, i) = (pattern.to_ascii_lowercase(), image.to_ascii_lowercase());
    match p.split_once('*') {
        Some((prefix, suffix)) => i.len() >= prefix.len() + suffix.len() && i.starts_with(prefix) && i.ends_with(suffix),
        None => p == i,
    }
}

/// Lists the known conflicting software that is installed or running.
pub fn scan() -> Vec<Conflict> {
    let procs = processes();
    let mut out: Vec<Conflict> = Vec::new();
    for k in KNOWN {
        match k.kind {
            Kind::Service => {
                let Some((_scm, svc)) = open_service(k.name, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG) else { continue };
                let state = service_state(&svc).unwrap_or(SERVICE_STOPPED);
                out.push(Conflict {
                    kind: Kind::Service,
                    name: k.name.to_string(),
                    label: k.label.to_string(),
                    claims: k.claims,
                    running: state != SERVICE_STOPPED,
                    start_type: service_start_type(&svc),
                });
            }
            Kind::Process => {
                for (_, image) in procs.iter().filter(|(_, image)| matches_pattern(k.name, image)) {
                    if out.iter().any(|c| c.kind == Kind::Process && c.name.eq_ignore_ascii_case(image)) {
                        continue;
                    }
                    out.push(Conflict {
                        kind: Kind::Process,
                        name: image.clone(),
                        label: k.label.to_string(),
                        claims: k.claims,
                        running: true,
                        start_type: None,
                    });
                }
            }
        }
    }
    out
}

/// Only names from the built-in list may be acted on, so a tampered
/// configuration file cannot make an elevated CFUC stop arbitrary
/// services or processes.
pub fn is_known(kind: Kind, name: &str) -> bool {
    KNOWN.iter().any(|k| {
        k.kind == kind
            && match kind {
                Kind::Service => k.name.eq_ignore_ascii_case(name),
                Kind::Process => matches_pattern(k.name, name),
            }
    })
}

pub fn kind_of(name: &str) -> Option<Kind> {
    if is_known(Kind::Service, name) {
        Some(Kind::Service)
    } else if is_known(Kind::Process, name) {
        Some(Kind::Process)
    } else {
        None
    }
}

pub fn stop_service(name: &str) -> Result<(), String> {
    if !is_known(Kind::Service, name) {
        return Err(format!("{name} is not a known conflicting service"));
    }
    let (_scm, svc) =
        open_service(name, SERVICE_QUERY_STATUS | SERVICE_STOP).ok_or_else(|| format!("could not open service {name}"))?;
    if service_state(&svc) == Some(SERVICE_STOPPED) {
        return Ok(());
    }
    let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    if service_state(&svc) != Some(SERVICE_STOP_PENDING) {
        unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) };
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if service_state(&svc) == Some(SERVICE_STOPPED) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{name} did not stop in time"))
}

pub fn start_service(name: &str) -> Result<(), String> {
    if !is_known(Kind::Service, name) {
        return Err(format!("{name} is not a known conflicting service"));
    }
    let (_scm, svc) =
        open_service(name, SERVICE_QUERY_STATUS | SERVICE_START).ok_or_else(|| format!("could not open service {name}"))?;
    if service_state(&svc) == Some(SERVICE_RUNNING) {
        return Ok(());
    }
    if unsafe { StartServiceW(svc.0, 0, null()) } == 0 {
        return Err(format!("{name} could not be started"));
    }
    Ok(())
}

/// Changes when Windows starts a service. Returns the previous start type.
pub fn set_start_type(name: &str, start_type: u32) -> Result<u32, String> {
    if !is_known(Kind::Service, name) {
        return Err(format!("{name} is not a known conflicting service"));
    }
    if !matches!(start_type, START_AUTO | START_MANUAL | START_DISABLED) {
        return Err("invalid start type".into());
    }
    let (_scm, svc) = open_service(name, SERVICE_QUERY_CONFIG | SERVICE_CHANGE_CONFIG)
        .ok_or_else(|| format!("could not open service {name}"))?;
    let previous = service_start_type(&svc).ok_or_else(|| format!("could not read the configuration of {name}"))?;
    let ok = unsafe {
        ChangeServiceConfigW(
            svc.0,
            SERVICE_NO_CHANGE,
            start_type,
            SERVICE_NO_CHANGE,
            null(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
            null(),
        )
    };
    if ok == 0 {
        return Err(format!("could not change the start type of {name}"));
    }
    Ok(previous)
}

pub fn kill_process(image: &str) -> Result<(), String> {
    if !is_known(Kind::Process, image) {
        return Err(format!("{image} is not a known conflicting program"));
    }
    let mut failed = false;
    for (pid, name) in processes() {
        if !name.eq_ignore_ascii_case(image) {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                failed = true;
                continue;
            }
            if TerminateProcess(h, 1) == 0 {
                failed = true;
            }
            CloseHandle(h);
        }
    }
    if failed {
        Err(format!("could not close {image}"))
    } else {
        Ok(())
    }
}

/// Stops one conflict by name, whichever kind it is.
pub fn stop(name: &str) -> Result<(), String> {
    match kind_of(name) {
        Some(Kind::Service) => stop_service(name),
        Some(Kind::Process) => kill_process(name),
        None => Err(format!("{name} is not in the list of known conflicting software")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(matches_pattern("Aac*Hal_x64.exe", "AacKingstonDramHal_x64.exe"));
        assert!(matches_pattern("Aac*Hal_x64.exe", "aackingstondramhal_X64.EXE"));
        assert!(!matches_pattern("Aac*Hal_x64.exe", "AacKingstonDramHal_x86.exe"));
        assert!(!matches_pattern("Aac*Hal_x64.exe", "explorer.exe"));
        assert!(matches_pattern("FanControl.exe", "fancontrol.exe"));
        assert!(!matches_pattern("FanControl.exe", "NotFanControl.exe"));
    }

    #[test]
    fn only_known_names_are_actionable() {
        assert!(is_known(Kind::Service, "LightingService"));
        assert!(is_known(Kind::Process, "AacKingstonDramHal_x86.exe"));
        assert!(!is_known(Kind::Service, "WinDefend"));
        assert!(!is_known(Kind::Process, "explorer.exe"));
        assert!(stop("WinDefend").is_err());
        assert!(stop("lsass.exe").is_err());
        assert!(set_start_type("WinDefend", START_DISABLED).is_err());
    }
}
