// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! SMBus access on AMD chipsets (PIIX4-compatible controller) and the
//! Kingston FURY DDR5 RGB memory driver that sits on top of it.

use super::pawnio::{PawnIo, MODULE_PIIX4};
use super::win::{GlobalMutex, MutexGuard, MUTEX_SMBUS};
use std::thread::sleep;
use std::time::Duration;

const READ: u64 = 1;
const WRITE: u64 = 0;
const PROTO_BYTE: u64 = 1;
const PROTO_BYTE_DATA: u64 = 2;
const PROTO_WORD_DATA: u64 = 3;

pub struct Piix4 {
    io: PawnIo,
    mutex: GlobalMutex,
    pub io_base: u16,
}

impl Piix4 {
    pub fn open() -> Result<Self, String> {
        let io = PawnIo::load(MODULE_PIIX4).map_err(|e| format!("{e} (no AMD SMBus controller?)"))?;
        let mut id = [0u64; 3];
        io.execute("ioctl_identity", &[], &mut id)
            .map_err(|e| format!("SMBus controller did not identify (error {e})"))?;
        Ok(Self { io, mutex: GlobalMutex::new(MUTEX_SMBUS), io_base: id[1] as u16 })
    }

    pub fn lock(&self, timeout_ms: u32) -> Option<MutexGuard> {
        self.mutex.lock(timeout_ms)
    }

    /// Makes sure the primary port (the one the memory slots hang off) is
    /// selected. Returns the previously selected port.
    pub fn select_primary_port(&self) -> Result<u64, u32> {
        let current = self.io.call1("ioctl_piix4_port_sel", &[u64::MAX])?;
        if current != 0 {
            self.io.call1("ioctl_piix4_port_sel", &[0])?;
        }
        Ok(current)
    }

    pub fn restore_port(&self, previous: u64) {
        if previous != 0 {
            let _ = self.io.call1("ioctl_piix4_port_sel", &[previous]);
        }
    }

    /// "Receive byte": the gentlest way to see whether an address answers.
    pub fn probe(&self, address: u8) -> bool {
        let mut out = [0u64; 1];
        self.io.execute("ioctl_smbus_xfer", &[address as u64, READ, 0, PROTO_BYTE], &mut out).is_ok()
    }

    pub fn write_byte_data(&self, address: u8, command: u8, value: u8) -> Result<(), u32> {
        self.io
            .execute("ioctl_smbus_xfer", &[address as u64, WRITE, command as u64, PROTO_BYTE_DATA, value as u64], &mut [])
            .map(|_| ())
    }

    pub fn read_word_data(&self, address: u8, command: u8) -> Result<u16, u32> {
        let mut out = [0u64; 1];
        self.io.execute("ioctl_smbus_xfer", &[address as u64, READ, command as u64, PROTO_WORD_DATA], &mut out)?;
        Ok(out[0] as u16)
    }
}

// ---------------------------------------------------------------------------
// Kingston FURY DDR5 RGB
// ---------------------------------------------------------------------------

const FURY_BASE_ADDR: u8 = 0x60;
const FURY_SLOTS: u8 = 4;
pub const FURY_LEDS_PER_DIMM: usize = 12;
const FURY_DELAY: Duration = Duration::from_millis(10);

const REG_MODEL: u8 = 0x06;
const REG_APPLY: u8 = 0x08;
const REG_MODE: u8 = 0x09;
const REG_INDEX: u8 = 0x0B;
const REG_BRIGHTNESS: u8 = 0x20;
const REG_NUM_SLOTS: u8 = 0x27;
const REG_LED_BASE: u8 = 0x50;
const BEGIN_TRANSFER: u8 = 0x53;
const END_TRANSFER: u8 = 0x44;
const MODE_DIRECT: u8 = 0x10;
const KNOWN_MODELS: [u8; 4] = [0x10, 0x11, 0x12, 0x15];

pub struct FuryRam {
    bus: Piix4,
    /// SMBus addresses of the detected modules, in slot order.
    pub addresses: Vec<u8>,
    /// Last value written to each register of each module.
    cache: Vec<[Option<u8>; 256]>,
}

fn word_high(bus: &Piix4, address: u8, register: u8) -> Option<u8> {
    for attempt in 0..3 {
        if let Ok(w) = bus.read_word_data(address, register) {
            if w != 0xFFFF {
                return Some((w >> 8) as u8);
            }
        }
        sleep(FURY_DELAY * (attempt + 1));
    }
    None
}

impl FuryRam {
    /// Looks for FURY RGB modules. Only call this when the SMBIOS memory
    /// table says Kingston FURY DDR5 is installed: the handshake starts with
    /// a write, which must not be sent to an unknown device.
    ///
    /// `Ok(None)` means the bus worked and no module has a lighting
    /// controller (a plain, non-RGB kit); `Err` means the bus was unusable.
    pub fn detect(bus: Piix4) -> Result<Option<Self>, String> {
        let mut addresses = Vec::new();
        {
            let _guard = bus.lock(1000).ok_or("another program is holding the SMBus")?;
            let previous = bus.select_primary_port().map_err(|e| format!("SMBus port select failed (error {e})"))?;
            for slot in 0..FURY_SLOTS {
                let address = FURY_BASE_ADDR + slot;
                if !bus.probe(address) {
                    continue;
                }
                if bus.write_byte_data(address, REG_APPLY, BEGIN_TRANSFER).is_err() {
                    continue;
                }
                sleep(FURY_DELAY);
                let signature = (1..=4u8).all(|i| word_high(&bus, address, i) == Some(b"FURY"[i as usize - 1]));
                let model = if signature { word_high(&bus, address, REG_MODEL) } else { None };
                let _ = bus.write_byte_data(address, REG_APPLY, END_TRANSFER);
                sleep(FURY_DELAY);
                if signature && model.is_some_and(|m| KNOWN_MODELS.contains(&m)) {
                    addresses.push(address);
                }
            }
            bus.restore_port(previous);
        }
        if addresses.is_empty() {
            return Ok(None);
        }
        let cache = vec![[None; 256]; addresses.len()];
        Ok(Some(Self { bus, addresses, cache }))
    }

    pub fn led_count(&self) -> usize {
        self.addresses.len() * FURY_LEDS_PER_DIMM
    }

    /// Raw write to every module, bypassing the cache.
    fn write_all(&self, register: u8, value: u8) -> bool {
        let Some(_guard) = self.bus.lock(200) else { return false };
        let Ok(previous) = self.bus.select_primary_port() else { return false };
        let mut ok = true;
        for &a in &self.addresses {
            let mut done = false;
            for attempt in 1..=3u32 {
                if self.bus.write_byte_data(a, register, value).is_ok() {
                    done = true;
                    break;
                }
                sleep(FURY_DELAY * attempt);
            }
            ok &= done;
        }
        self.bus.restore_port(previous);
        ok
    }

    /// Cached per-module write; returns (any write happened, all succeeded).
    fn set_register(&mut self, register: u8, values: &[u8]) -> (bool, bool) {
        let pending: Vec<usize> = (0..self.addresses.len())
            .filter(|&i| self.cache[i][register as usize] != Some(values[i]))
            .collect();
        if pending.is_empty() {
            return (false, true);
        }
        let Some(_guard) = self.bus.lock(200) else { return (false, false) };
        let Ok(previous) = self.bus.select_primary_port() else { return (false, false) };
        let mut ok = true;
        for i in pending {
            if self.bus.write_byte_data(self.addresses[i], register, values[i]).is_ok() {
                self.cache[i][register as usize] = Some(values[i]);
            } else {
                ok = false;
            }
        }
        self.bus.restore_port(previous);
        (true, ok)
    }

    fn needs_update(&self, register: u8, values: &[u8]) -> bool {
        (0..self.addresses.len()).any(|i| self.cache[i][register as usize] != Some(values[i]))
    }

    /// Applies one color per LED (`led_count()` entries, module by module).
    /// Registers that already hold the right value are skipped, so a static
    /// frame costs nothing after the first write.
    pub fn apply(&mut self, colors: &[[u8; 3]], brightness_percent: u8) -> bool {
        let n = self.addresses.len();
        if colors.len() < self.led_count() {
            return false;
        }
        let brightness = vec![brightness_percent.min(100); n];
        let mode = vec![MODE_DIRECT; n];
        let slots = vec![n.min(4) as u8; n];

        let mut plan: Vec<(u8, Vec<u8>)> = vec![(REG_MODE, mode)];
        for led in 0..FURY_LEDS_PER_DIMM {
            for channel in 0..3 {
                let values = (0..n).map(|d| colors[d * FURY_LEDS_PER_DIMM + led][channel]).collect();
                plan.push((REG_LED_BASE + (led * 3 + channel) as u8, values));
            }
        }
        plan.push((REG_BRIGHTNESS, brightness));
        plan.push((REG_NUM_SLOTS, slots));

        if !plan.iter().any(|(r, v)| self.needs_update(*r, v)) {
            return true;
        }
        let mut ok = true;
        // Changing the lighting mode needs a short preamble transaction that
        // resets each module's position index.
        if self.cache.iter().any(|c| c[REG_MODE as usize] != Some(MODE_DIRECT)) {
            ok &= self.write_all(REG_APPLY, BEGIN_TRANSFER);
            sleep(FURY_DELAY);
            ok &= self.write_all(REG_INDEX, 0);
            sleep(FURY_DELAY);
            ok &= self.write_all(REG_APPLY, END_TRANSFER);
            sleep(FURY_DELAY);
            if !ok {
                return false;
            }
        }
        if !self.write_all(REG_APPLY, BEGIN_TRANSFER) {
            return false;
        }
        sleep(FURY_DELAY);
        for (register, values) in &plan {
            let (wrote, good) = self.set_register(*register, values);
            ok &= good;
            if wrote {
                // The lighting controller on the module is slow; give it
                // time to latch each register (the bus is released meanwhile).
                sleep(FURY_DELAY);
            }
        }
        ok &= self.write_all(REG_APPLY, END_TRANSFER);
        sleep(FURY_DELAY);
        if !ok {
            // Unknown device state: forget the cache so the next frame
            // rewrites everything.
            self.cache.iter_mut().for_each(|c| *c = [None; 256]);
        }
        ok
    }
}
