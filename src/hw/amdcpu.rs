// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! CPU temperature for AMD Ryzen (family 17h and newer) through the SMN bus.

use super::pawnio::{PawnIo, MODULE_AMD17};
use super::win::{GlobalMutex, MUTEX_PCI};
use std::arch::x86_64::__cpuid;

const THM_TCON_CUR_TMP: u64 = 0x0005_9800;
const TEMP_RANGE_FLAG: u32 = 0x0008_0000;

#[derive(Clone, Debug)]
pub struct CpuId {
    pub vendor: String,
    pub brand: String,
    pub family: u32,
    pub model: u32,
}

pub fn cpuid() -> CpuId {
    let v = __cpuid(0);
    let mut vendor = Vec::with_capacity(12);
    for r in [v.ebx, v.edx, v.ecx] {
        vendor.extend_from_slice(&r.to_le_bytes());
    }
    let f = __cpuid(1).eax;
    let base_family = (f >> 8) & 0xF;
    let family = if base_family == 0xF { base_family + ((f >> 20) & 0xFF) } else { base_family };
    let model = ((f >> 4) & 0xF) | (((f >> 16) & 0xF) << 4);

    let mut brand = Vec::with_capacity(48);
    if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            let r = __cpuid(leaf);
            for reg in [r.eax, r.ebx, r.ecx, r.edx] {
                brand.extend_from_slice(&reg.to_le_bytes());
            }
        }
    }
    let brand = String::from_utf8_lossy(&brand).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    CpuId { vendor: String::from_utf8_lossy(&vendor).to_string(), brand, family, model }
}

/// Highest die temperature the manufacturer allows for sustained operation.
pub fn thermal_limit(id: &CpuId) -> f32 {
    let b = &id.brand;
    if id.vendor == "AuthenticAMD" {
        if b.contains("X3D") {
            89.0
        } else if id.family >= 0x19 && id.model >= 0x60 {
            95.0 // Ryzen 7000 and newer are designed to sit at 95 C under load
        } else if b.contains("Threadripper") {
            95.0
        } else {
            90.0
        }
    } else {
        100.0
    }
}

pub struct AmdCpu {
    io: PawnIo,
    pci: GlobalMutex,
    offset: f32,
}

impl AmdCpu {
    pub fn open(id: &CpuId) -> Result<Self, String> {
        if id.vendor != "AuthenticAMD" || id.family < 0x17 {
            return Err(format!(
                "CPU temperature reading is implemented for AMD Ryzen only (found {})",
                if id.brand.is_empty() { &id.vendor } else { &id.brand }
            ));
        }
        // Early Ryzen models report a control temperature that is shifted up.
        let b = &id.brand;
        let offset = if b.contains("1600X") || b.contains("1700X") || b.contains("1800X") {
            -20.0
        } else if b.contains("2700X") {
            -10.0
        } else if b.contains("Threadripper 19") || b.contains("Threadripper 29") {
            -27.0
        } else {
            0.0
        };
        let me = Self { io: PawnIo::load(MODULE_AMD17)?, pci: GlobalMutex::new(MUTEX_PCI), offset };
        match me.temperature() {
            Some(_) => Ok(me),
            None => Err("the CPU did not return a plausible temperature".into()),
        }
    }

    pub fn temperature(&self) -> Option<f32> {
        let _guard = self.pci.lock(20)?;
        let raw = self.io.call1("ioctl_read_smn", &[THM_TCON_CUR_TMP]).ok()? as u32;
        let mut t = (raw >> 21) as f32 * 0.125 + self.offset;
        if raw & TEMP_RANGE_FLAG != 0 {
            t -= 49.0;
        }
        (t > 0.0 && t < 130.0).then_some(t)
    }
}
