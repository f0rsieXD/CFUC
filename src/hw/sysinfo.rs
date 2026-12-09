// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Machine description from the firmware's SMBIOS tables.

use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;

#[derive(Clone, Debug, Default)]
pub struct MemoryModule {
    pub locator: String,
    pub manufacturer: String,
    pub part_number: String,
    pub size_mb: u32,
    pub ddr5: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub board_vendor: String,
    pub board_model: String,
    pub bios_version: String,
    pub memory: Vec<MemoryModule>,
}

impl SystemInfo {
    pub fn is_asus(&self) -> bool {
        self.board_vendor.to_ascii_uppercase().contains("ASUS")
    }

    /// Kingston FURY DDR5 kits use part numbers starting with "KF5".
    pub fn has_fury_ddr5(&self) -> bool {
        self.memory.iter().any(|m| {
            m.ddr5 && m.manufacturer.to_ascii_lowercase().contains("kingston") && m.part_number.starts_with("KF5")
        })
    }
}

const RSMB: u32 = u32::from_be_bytes(*b"RSMB");

fn string_at(strings: &[&[u8]], index: u8) -> String {
    if index == 0 {
        return String::new();
    }
    strings.get(index as usize - 1).map(|s| String::from_utf8_lossy(s).trim().to_string()).unwrap_or_default()
}

pub fn read() -> SystemInfo {
    let mut info = SystemInfo::default();
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if size < 8 {
        return info;
    }
    let mut raw = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, raw.as_mut_ptr().cast(), size) } as usize;
    if got < 8 || got > raw.len() {
        return info;
    }
    let table_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let data = &raw[8..(8 + table_len).min(got)];

    let mut pos = 0;
    while pos + 4 <= data.len() {
        let kind = data[pos];
        let len = data[pos + 1] as usize;
        if len < 4 || pos + len > data.len() {
            break;
        }
        let body = &data[pos..pos + len];

        // The string area follows the formatted area and ends with a double NUL.
        let mut strings: Vec<&[u8]> = Vec::new();
        let mut s = pos + len;
        loop {
            let Some(rel) = data.get(s..).and_then(|d| d.iter().position(|&b| b == 0)) else {
                s = data.len();
                break;
            };
            if rel == 0 {
                // An empty string list is terminated by two NULs.
                s += if strings.is_empty() { 2 } else { 1 };
                break;
            }
            strings.push(&data[s..s + rel]);
            s += rel + 1;
        }

        let byte = |o: usize| body.get(o).copied().unwrap_or(0);
        match kind {
            0 => info.bios_version = string_at(&strings, byte(0x05)),
            2 => {
                info.board_vendor = string_at(&strings, byte(0x04));
                info.board_model = string_at(&strings, byte(0x05));
            }
            17 if len >= 0x1B => {
                let size_raw = u16::from_le_bytes([byte(0x0C), byte(0x0D)]);
                if size_raw != 0 && size_raw != 0xFFFF {
                    let size_mb = if size_raw == 0x7FFF && len >= 0x20 {
                        u32::from_le_bytes([byte(0x1C), byte(0x1D), byte(0x1E), byte(0x1F)]) & 0x7FFF_FFFF
                    } else if size_raw & 0x8000 != 0 {
                        ((size_raw & 0x7FFF) as u32) / 1024
                    } else {
                        size_raw as u32
                    };
                    info.memory.push(MemoryModule {
                        locator: string_at(&strings, byte(0x10)),
                        manufacturer: string_at(&strings, byte(0x17)),
                        part_number: string_at(&strings, byte(0x1A)),
                        size_mb,
                        ddr5: byte(0x12) == 0x22,
                    });
                }
            }
            127 => break,
            _ => {}
        }
        pos = s;
    }
    info
}
