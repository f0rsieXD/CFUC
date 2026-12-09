// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! MSI Mystic Light on MSI graphics cards (experimental, opt-in).
//!
//! The lighting chip of these cards sits on the graphics card's own I2C bus at
//! address 0x68 and is programmed through plain byte registers. The register
//! map and the list of cards come from the OpenRGB project (GPL-2.0-or-later,
//! see NOTICE.md); this code has been run on exactly one card (an RTX 3080
//! Suprim X) and nothing else.
//!
//! Care taken, since a wrong write to a graphics card's I2C bus is not a
//! harmless thing:
//! * only cards on the built-in list (PCI device and MSI subsystem id) are
//!   ever contacted, and only the one address 0x68;
//! * before anything is written, the controller must answer with sensible
//!   values (a known effect number, a brightness in range);
//! * the register that saves a setting permanently (0x3F) is never written, so
//!   a power cycle always brings the card's own lighting back;
//! * the original effect, speed, brightness and colours are put back when
//!   control ends.

use super::mystic_gpu_cards::CARDS;

/// I2C address of the lighting controller.
pub const ADDRESS: u8 = 0x68;
pub const MSI_SUBSYSTEM_VENDOR: u16 = 0x1462;

const REG_MODE: u8 = 0x22;
/// MSI's own software writes 0 here before every colour change.
const REG_PREPARE: u8 = 0x26;
const REG_BRIGHTNESS: u8 = 0x36;
const REG_SPEED: u8 = 0x38;
/// Three colours of three bytes (red, green, blue). The first is the one used
/// by the static effect.
const COLOR_REGS: [[u8; 3]; 3] = [[0x30, 0x31, 0x32], [0x27, 0x28, 0x29], [0x2A, 0x2B, 0x2C]];

const MODE_STATIC: u8 = 0x13;
const BRIGHTNESS_MAX: u8 = 100;
/// Effect numbers the controller is documented to use, plus 0x00, which a real
/// card was seen showing while another lighting program (ASUS Armoury Crate's
/// Aura service) was driving it. Anything else means that whatever answered at
/// 0x68 is not this controller.
const KNOWN_MODES: [u8; 21] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0B, 0x0D, 0x0F, 0x11, 0x13, 0x14, 0x15, 0x16, 0x1A, 0x1D,
    0x1F,
];
/// Brightness is stored in steps of 20 (0..=5 steps).
const BRIGHTNESS_STEP: u8 = 20;

/// Byte-wide register access to an I2C bus.
pub trait I2cBus {
    fn read(&mut self, address: u8, register: u8) -> Option<u8>;
    fn write(&mut self, address: u8, register: u8, value: u8) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// GTX 10/16, RTX 20/30 and the Radeon cards on the list.
    V1,
    /// RTX 40/50 ("ITE9" controller). Its colours cannot be read back, so the
    /// card's own settings cannot be restored; not driven by CFUC.
    V2,
}

#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub vendor: u16,
    pub device: u16,
    pub subsystem: u16,
    pub name: &'static str,
    pub protocol: Protocol,
}

/// The listed card with this PCI identity, if any.
pub fn find_card(vendor: u16, device: u16, subsystem_vendor: u16, subsystem: u16) -> Option<&'static Card> {
    if subsystem_vendor != MSI_SUBSYSTEM_VENDOR {
        return None;
    }
    CARDS.iter().find(|c| c.vendor == vendor && c.device == device && c.subsystem == subsystem)
}

/// A Radeon card made by MSI that is not on the list. Only discrete cards
/// ("Radeon RX ...") qualify: the integrated graphics of an MSI board carry the
/// same subsystem vendor and must never be probed. The caller has to treat the
/// card as unknown: the controller is read first and refused unless it answers
/// like the known one.
pub fn unlisted_msi_radeon(
    vendor: u16,
    device: u16,
    subsystem_vendor: u16,
    subsystem: u16,
    adapter_name: &str,
) -> Option<&'static Card> {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<&'static Card>> = Mutex::new(Vec::new());
    if vendor != 0x1002
        || subsystem_vendor != MSI_SUBSYSTEM_VENDOR
        || find_card(vendor, device, subsystem_vendor, subsystem).is_some()
        || !adapter_name.to_ascii_uppercase().contains("RADEON RX")
    {
        return None;
    }
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(card) = seen.iter().find(|c| c.device == device && c.subsystem == subsystem) {
        return Some(*card);
    }
    // One small allocation per distinct card for the life of the process.
    let name: &'static str = Box::leak(format!("{} (MSI, not on the list)", adapter_name.trim()).into_boxed_str());
    let card: &'static Card = Box::leak(Box::new(Card { vendor, device, subsystem, name, protocol: Protocol::V1 }));
    seen.push(card);
    Some(card)
}

/// What the controller was doing before CFUC touched it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Saved {
    mode: u8,
    brightness: u8,
    speed: u8,
    colors: [[u8; 3]; 3],
}

const OPEN_ATTEMPTS: u32 = 6;
#[cfg(not(test))]
const OPEN_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(60);
#[cfg(test)]
const OPEN_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);
/// A single transfer on the card's bus occasionally fails (the graphics driver
/// and other lighting programs use it too); a few quick retries cover that.
const TRANSFER_ATTEMPTS: u32 = 4;
#[cfg(not(test))]
const TRANSFER_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(8);
#[cfg(test)]
const TRANSFER_RETRY_DELAY: std::time::Duration = std::time::Duration::ZERO;

fn read_retrying(bus: &mut dyn I2cBus, register: u8) -> Option<u8> {
    for attempt in 0..TRANSFER_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(TRANSFER_RETRY_DELAY);
        }
        if let Some(v) = bus.read(ADDRESS, register) {
            return Some(v);
        }
    }
    None
}

/// Reads one register of the controller, with the same retries as every write.
pub fn read_register(bus: &mut dyn I2cBus, register: u8) -> Option<u8> {
    read_retrying(bus, register)
}

/// Reads the whole state once and checks that it looks like this controller.
fn snapshot(bus: &mut dyn I2cBus, card: &Card) -> Result<Saved, String> {
    let mut read = |register: u8| {
        read_retrying(bus, register).ok_or_else(|| {
            format!("the lighting controller of {} did not answer on the card's I2C bus (address 0x68)", card.name)
        })
    };
    let mode = read(REG_MODE)?;
    let brightness = read(REG_BRIGHTNESS)?;
    let speed = read(REG_SPEED)?;
    let mut colors = [[0u8; 3]; 3];
    for (set, regs) in colors.iter_mut().zip(COLOR_REGS) {
        for (value, reg) in set.iter_mut().zip(regs) {
            *value = read(reg)?;
        }
    }
    if !KNOWN_MODES.contains(&mode) || brightness > BRIGHTNESS_MAX || brightness % BRIGHTNESS_STEP != 0 {
        return Err(format!(
            "something answered at I2C address 0x68 on {}, but not like an MSI lighting controller \
             (effect 0x{mode:02X}, brightness {brightness}); left alone",
            card.name
        ));
    }
    Ok(Saved { mode, brightness, speed, colors })
}

pub struct MysticGpu {
    bus: Box<dyn I2cBus + Send>,
    pub card: &'static Card,
    saved: Saved,
    /// CFUC has changed the card's lighting and has to put it back.
    active: bool,
}

impl MysticGpu {
    /// Reads the controller's current state without changing anything.
    pub fn open(mut bus: Box<dyn I2cBus + Send>, card: &'static Card) -> Result<Self, String> {
        if card.protocol != Protocol::V1 {
            return Err(format!(
                "{} uses MSI's newer lighting controller (RTX 40/50 series), which CFUC does not drive yet",
                card.name
            ));
        }
        // The card's I2C bus is shared with the graphics driver and with any
        // other lighting program, so a single read can come back as garbage.
        // What gets stored (and later written back) must be a state that two
        // reads in a row agree on.
        let mut last = String::new();
        for attempt in 0..OPEN_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(OPEN_RETRY_DELAY);
            }
            let first = match snapshot(bus.as_mut(), card) {
                Ok(s) => s,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            match snapshot(bus.as_mut(), card) {
                Ok(second) if second == first => {
                    return Ok(Self { bus, card, saved: first, active: false });
                }
                Ok(_) => {
                    last = format!(
                        "the lighting controller of {} kept changing its own settings (another lighting program is \
                         probably driving it: close MSI Center, Armoury Crate or similar)",
                        card.name
                    )
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn put(&mut self, register: u8, value: u8) -> bool {
        // The one place a byte is written. Saving to the card's flash is
        // deliberately impossible from here.
        debug_assert_ne!(register, 0x3F);
        for attempt in 0..TRANSFER_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(TRANSFER_RETRY_DELAY);
            }
            if self.bus.write(ADDRESS, register, value) {
                return true;
            }
        }
        false
    }

    /// Shows one static colour. Colours are sent at full card brightness; CFUC
    /// scales them itself.
    pub fn set_color(&mut self, color: [u8; 3]) -> bool {
        if !self.active {
            self.active = true; // from here on the card has to be handed back
            if !(self.put(REG_BRIGHTNESS, BRIGHTNESS_MAX) && self.put(REG_MODE, MODE_STATIC)) {
                return false;
            }
        }
        self.put(REG_PREPARE, 0x00) && COLOR_REGS[0].iter().zip(color).all(|(&reg, v)| self.put(reg, v))
    }

    /// Gives the card back the lighting it had.
    pub fn restore(&mut self) {
        if !self.active {
            return;
        }
        let s = self.saved;
        let mut ok = true;
        for (set, regs) in s.colors.iter().zip(COLOR_REGS) {
            for (&value, reg) in set.iter().zip(regs) {
                ok &= self.put(reg, value);
            }
        }
        ok &= self.put(REG_SPEED, s.speed);
        ok &= self.put(REG_BRIGHTNESS, s.brightness);
        ok &= self.put(REG_MODE, s.mode);
        if ok {
            self.active = false;
        }
    }
}

impl Drop for MysticGpu {
    fn drop(&mut self) {
        for _ in 0..3 {
            self.restore();
            if !self.active {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Sim {
        regs: HashMap<u8, u8>,
        /// (address, register, value) of every write, in order.
        writes: Vec<(u8, u8, u8)>,
        silent: bool,
        fail_writes_after: Option<usize>,
        /// The next this-many reads come back as 0xFF, like a busy bus.
        glitch_reads: usize,
        /// The speed register answers differently every time it is read.
        drift: u8,
        /// The next this-many transfers (reads or writes) are refused once each.
        refusals: usize,
    }

    #[derive(Clone)]
    struct SimBus(Arc<Mutex<Sim>>);

    impl I2cBus for SimBus {
        fn read(&mut self, address: u8, register: u8) -> Option<u8> {
            let mut s = self.0.lock().unwrap();
            if s.silent || address != ADDRESS {
                return None;
            }
            if s.refusals > 0 {
                s.refusals -= 1;
                return None;
            }
            if s.glitch_reads > 0 {
                s.glitch_reads -= 1;
                return Some(0xFF);
            }
            if s.drift > 0 && register == REG_SPEED {
                s.drift = s.drift.wrapping_add(1).max(1);
                return Some(s.drift);
            }
            s.regs.get(&register).copied()
        }
        fn write(&mut self, address: u8, register: u8, value: u8) -> bool {
            let mut s = self.0.lock().unwrap();
            if s.silent || s.fail_writes_after.is_some_and(|n| s.writes.len() >= n) {
                return false;
            }
            if s.refusals > 0 {
                s.refusals -= 1;
                return false;
            }
            s.writes.push((address, register, value));
            s.regs.insert(register, value);
            true
        }
    }

    fn card() -> &'static Card {
        find_card(0x10DE, 0x2206, 0x1462, 0x3897).expect("RTX 3080 Suprim X is listed")
    }

    /// A card that is showing a rainbow at a middle speed and 80 % brightness.
    fn controller() -> (Arc<Mutex<Sim>>, SimBus) {
        let mut sim = Sim::default();
        for (reg, v) in [(REG_MODE, 0x08), (REG_BRIGHTNESS, 80), (REG_SPEED, 2), (0x30, 10), (0x31, 20), (0x32, 30)] {
            sim.regs.insert(reg, v);
        }
        for (i, reg) in [0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C].into_iter().enumerate() {
            sim.regs.insert(reg, 100 + i as u8);
        }
        let shared = Arc::new(Mutex::new(sim));
        (shared.clone(), SimBus(shared))
    }

    #[test]
    fn the_list_is_clean() {
        assert_eq!(CARDS.len(), 130);
        for (i, a) in CARDS.iter().enumerate() {
            assert!(a.vendor == 0x10DE || a.vendor == 0x1002, "{}", a.name);
            assert!(a.name.starts_with("MSI "), "{}", a.name);
            for b in &CARDS[i + 1..] {
                assert!(
                    (a.vendor, a.device, a.subsystem) != (b.vendor, b.device, b.subsystem),
                    "{} and {} share an id",
                    a.name,
                    b.name
                );
            }
        }
    }

    #[test]
    fn finds_listed_cards_only() {
        let c = find_card(0x10DE, 0x2206, 0x1462, 0x3897).unwrap();
        assert_eq!(c.name, "MSI GeForce RTX 3080 Suprim X");
        assert_eq!(c.protocol, Protocol::V1);
        // The same chip on another maker's board, or an unlisted MSI board.
        assert!(find_card(0x10DE, 0x2206, 0x1043, 0x3897).is_none());
        assert!(find_card(0x10DE, 0x2206, 0x1462, 0x0001).is_none());
        // A card of the newer family is listed, but marked as such.
        let new = CARDS.iter().find(|c| c.protocol == Protocol::V2).unwrap();
        assert!(new.name.contains("RTX 4") || new.name.contains("RTX 5"));
    }

    #[test]
    fn an_msi_radeon_that_is_not_listed_is_recognised_but_never_an_integrated_one() {
        // A Navi 10 card of MSI that is not one of the listed subsystems.
        let c = unlisted_msi_radeon(0x1002, 0x731F, 0x1462, 0x1234, "AMD Radeon RX 5700 XT").expect("an MSI Radeon RX is a candidate");
        assert_eq!((c.vendor, c.device, c.subsystem, c.protocol), (0x1002, 0x731F, 0x1234, Protocol::V1));
        assert!(c.name.contains("RX 5700 XT") && c.name.contains("not on the list"), "{}", c.name);
        // The same card asked for twice is the same card (nothing is allocated again).
        let again = unlisted_msi_radeon(0x1002, 0x731F, 0x1462, 0x1234, "AMD Radeon RX 5700 XT").unwrap();
        assert!(std::ptr::eq(c, again));
        // Listed cards are the list's business, not this function's.
        assert!(unlisted_msi_radeon(0x1002, 0x731F, 0x1462, 0xC810, "AMD Radeon RX 5600 XT").is_none());
        // Other makers, other vendors and integrated graphics are never probed.
        assert!(unlisted_msi_radeon(0x1002, 0x731F, 0x1043, 0x1234, "AMD Radeon RX 5700 XT").is_none());
        assert!(unlisted_msi_radeon(0x10DE, 0x2206, 0x1462, 0x1234, "NVIDIA GeForce RTX 3080").is_none());
        assert!(unlisted_msi_radeon(0x1002, 0x164E, 0x1462, 0x7D25, "AMD Radeon(TM) Graphics").is_none());
        assert!(unlisted_msi_radeon(0x1002, 0x164E, 0x1462, 0x7D25, "AMD Radeon Graphics").is_none());
    }

    #[test]
    fn a_card_that_is_not_the_known_controller_is_left_alone_even_when_asked_for() {
        // A card whose address 0x68 holds something else (an effect number the
        // controller does not use, a brightness in odd steps): never written to.
        let c = unlisted_msi_radeon(0x1002, 0x73BF, 0x1462, 0x4321, "AMD Radeon RX 6800 XT").unwrap();
        for (reg, bad) in [(REG_MODE, 0x7F), (REG_BRIGHTNESS, 55)] {
            let (sim, bus) = controller();
            sim.lock().unwrap().regs.insert(reg, bad);
            let err = MysticGpu::open(Box::new(bus), c).err().unwrap();
            assert!(err.contains("not like an MSI lighting controller"), "{err}");
            assert!(sim.lock().unwrap().writes.is_empty());
        }
        // One that does answer like it is opened, and handed back afterwards.
        let (sim, bus) = controller();
        let mut gpu = MysticGpu::open(Box::new(bus), c).expect("a card that answers like the controller opens");
        assert!(gpu.set_color([9, 8, 7]));
        drop(gpu);
        assert_eq!(sim.lock().unwrap().regs[&REG_MODE], 0x08);
    }

    #[test]
    fn opening_changes_nothing() {
        let (sim, bus) = controller();
        let gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        assert!(sim.lock().unwrap().writes.is_empty());
        drop(gpu);
        assert!(sim.lock().unwrap().writes.is_empty(), "nothing to give back when nothing was changed");
    }

    #[test]
    fn newer_cards_are_refused_before_any_i2c_traffic() {
        let (sim, bus) = controller();
        let newer = CARDS.iter().find(|c| c.protocol == Protocol::V2).unwrap();
        let err = MysticGpu::open(Box::new(bus), newer).err().unwrap();
        assert!(err.contains("does not drive yet"), "{err}");
        assert!(sim.lock().unwrap().writes.is_empty());
    }

    #[test]
    fn a_silent_bus_is_not_used() {
        let (sim, bus) = controller();
        sim.lock().unwrap().silent = true;
        let err = MysticGpu::open(Box::new(bus), card()).err().unwrap();
        assert!(err.contains("did not answer"), "{err}");
    }

    #[test]
    fn a_glitch_on_a_shared_bus_is_retried() {
        // The same garbage read that stopped a real card from opening once.
        let (sim, bus) = controller();
        sim.lock().unwrap().glitch_reads = 5;
        let gpu = MysticGpu::open(Box::new(bus), card()).expect("a later attempt reads cleanly");
        assert_eq!(gpu.saved.mode, 0x08);
        assert_eq!(gpu.saved.brightness, 80);
        assert!(sim.lock().unwrap().writes.is_empty());
    }

    #[test]
    fn the_state_another_lighting_program_leaves_is_accepted() {
        // Seen on a real card while Armoury Crate was running: effect 0, brightness 80.
        let (sim, bus) = controller();
        sim.lock().unwrap().regs.insert(REG_MODE, 0x00);
        let mut gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        assert!(gpu.set_color([1, 2, 3]));
        gpu.restore();
        assert_eq!(sim.lock().unwrap().regs[&REG_MODE], 0x00);
    }

    #[test]
    fn a_single_refused_transfer_is_absorbed() {
        // Reads while opening ...
        let (sim, bus) = controller();
        sim.lock().unwrap().refusals = 2;
        let mut gpu = MysticGpu::open(Box::new(bus), card()).expect("two refusals are retried");
        // ... and writes while showing a colour.
        sim.lock().unwrap().refusals = 3;
        assert!(gpu.set_color([5, 6, 7]), "three refused writes in a row are retried");
        let s = sim.lock().unwrap();
        assert_eq!((s.regs[&0x30], s.regs[&0x31], s.regs[&0x32]), (5, 6, 7));
    }

    #[test]
    fn answers_that_keep_changing_are_not_trusted() {
        let (sim, bus) = controller();
        sim.lock().unwrap().drift = 1;
        let err = MysticGpu::open(Box::new(bus), card()).err().unwrap();
        assert!(err.contains("kept changing its own settings"), "{err}");
        assert!(sim.lock().unwrap().writes.is_empty());
    }

    #[test]
    fn permanent_garbage_is_not_used() {
        let (sim, bus) = controller();
        sim.lock().unwrap().glitch_reads = usize::MAX;
        let err = MysticGpu::open(Box::new(bus), card()).err().unwrap();
        assert!(err.contains("not like an MSI lighting controller"), "{err}");
    }

    #[test]
    fn something_else_at_0x68_is_left_alone() {
        for (reg, bad) in [(REG_MODE, 0x7F), (REG_MODE, 0xFF), (REG_MODE, 0x1C), (REG_BRIGHTNESS, 0xFF), (REG_BRIGHTNESS, 51)] {
            let (sim, bus) = controller();
            sim.lock().unwrap().regs.insert(reg, bad);
            let err = MysticGpu::open(Box::new(bus), card()).err().unwrap();
            assert!(err.contains("not like an MSI lighting controller"), "{err}");
            assert!(sim.lock().unwrap().writes.is_empty());
        }
    }

    #[test]
    fn shows_a_colour_and_hands_the_card_back() {
        let (sim, bus) = controller();
        let before = sim.lock().unwrap().regs.clone();
        let mut gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        assert!(gpu.set_color([200, 100, 50]));
        {
            let s = sim.lock().unwrap();
            assert_eq!(s.regs[&REG_MODE], MODE_STATIC);
            assert_eq!(s.regs[&REG_BRIGHTNESS], 100);
            assert_eq!((s.regs[&0x30], s.regs[&0x31], s.regs[&0x32]), (200, 100, 50));
        }
        // A second colour only touches the colour registers.
        let n = sim.lock().unwrap().writes.len();
        assert!(gpu.set_color([1, 2, 3]));
        {
            let s = sim.lock().unwrap();
            let new: Vec<u8> = s.writes[n..].iter().map(|w| w.1).collect();
            assert_eq!(new, vec![REG_PREPARE, 0x30, 0x31, 0x32]);
        }
        drop(gpu);
        assert_eq!(sim.lock().unwrap().regs.iter().filter(|(k, _)| **k != REG_PREPARE).count(), before.len());
        for (reg, value) in before {
            assert_eq!(sim.lock().unwrap().regs[&reg], value, "register 0x{reg:02X} was not restored");
        }
    }

    #[test]
    fn only_the_known_address_and_never_the_save_register() {
        let (sim, bus) = controller();
        let mut gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        for c in [[255, 0, 0], [0, 255, 0], [0, 0, 255]] {
            assert!(gpu.set_color(c));
        }
        gpu.restore();
        let s = sim.lock().unwrap();
        assert!(!s.writes.is_empty());
        for (address, register, _) in &s.writes {
            assert_eq!(*address, ADDRESS);
            assert_ne!(*register, 0x3F, "the permanent-save register must never be written");
        }
    }

    #[test]
    fn a_failed_write_is_reported_and_the_card_is_still_handed_back() {
        let (sim, bus) = controller();
        let mut gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        assert!(gpu.set_color([9, 9, 9]));
        let n = sim.lock().unwrap().writes.len();
        sim.lock().unwrap().fail_writes_after = Some(n);
        assert!(!gpu.set_color([8, 8, 8]), "a refused write must be reported");
        sim.lock().unwrap().fail_writes_after = None;
        drop(gpu);
        assert_eq!(sim.lock().unwrap().regs[&REG_MODE], 0x08);
    }

    #[test]
    fn a_first_write_that_fails_still_counts_as_taken() {
        // The mode write may have been half-applied; the card must be handed back.
        let (sim, bus) = controller();
        let mut gpu = MysticGpu::open(Box::new(bus), card()).unwrap();
        sim.lock().unwrap().fail_writes_after = Some(1);
        assert!(!gpu.set_color([1, 1, 1]));
        sim.lock().unwrap().fail_writes_after = None;
        drop(gpu);
        let s = sim.lock().unwrap();
        assert_eq!((s.regs[&REG_MODE], s.regs[&REG_BRIGHTNESS]), (0x08, 80));
    }
}
