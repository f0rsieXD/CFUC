// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! "Start with Windows" through a Task Scheduler entry.
//!
//! A scheduled task (rather than the Run registry key) is used because it can
//! launch an elevated program at sign-in without a UAC prompt.

use std::os::windows::process::CommandExt;
use std::process::Command;

const TASK_NAME: &str = "CFUC";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    let system = std::env::var_os("SystemRoot")?;
    let exe = std::path::Path::new(&system).join("System32").join("schtasks.exe");
    Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).output().ok()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn decode(bytes: &[u8]) -> String {
    // schtasks prints task XML as UTF-16 when it has a BOM, else ANSI.
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Off,
    On,
    /// A task exists but points at a different executable (the program was
    /// moved); enabling it again repairs the path.
    Stale,
}

pub fn state() -> State {
    let Some(out) = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"]) else { return State::Off };
    if !out.status.success() {
        return State::Off;
    }
    let xml = decode(&out.stdout).to_lowercase();
    match std::env::current_exe() {
        Ok(exe) if xml.contains(&xml_escape(&exe.to_string_lossy()).to_lowercase()) => State::On,
        _ => State::Stale,
    }
}

pub fn enable() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) if !d.is_empty() => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => return Err("could not determine the current user".into()),
    };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts CFUC fan and lighting control at sign-in.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT3S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>--minimized</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = xml_escape(&user),
        exe = xml_escape(&exe.to_string_lossy()),
    );

    // Task Scheduler wants the definition as UTF-16 with a byte order mark.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let dir = crate::config::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("autostart-task.xml");
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;

    let result = schtasks(&["/Create", "/TN", TASK_NAME, "/XML", &file.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&file);
    match result {
        Some(out) if out.status.success() => Ok(()),
        Some(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        None => Err("schtasks.exe could not be started".into()),
    }
}

pub fn disable() -> Result<(), String> {
    if state() == State::Off {
        return Ok(());
    }
    match schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]) {
        Some(out) if out.status.success() => Ok(()),
        Some(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        None => Err("schtasks.exe could not be started".into()),
    }
}
