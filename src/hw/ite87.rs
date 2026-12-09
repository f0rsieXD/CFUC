// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! ITE IT86xx hardware monitor: fan tachometers, fan outputs and temperatures.
//!
//! The register addresses, the per-chip differences, the way a fan's output is
//! switched to manual and the order of the writes that hand it back follow
//! LibreHardwareMonitor's IT87XX driver (MPL-2.0, see NOTICE.md), which in turn
//! follows the Linux `it87` driver. They are facts about the chips, not code
//! taken from there.
//!
//! The modern members of the family share one layout (16-bit tachometers,
//! extended PWM registers) and are described in [`SPECS`]: IT8613E, IT8620E,
//! IT8625E, IT8628E, IT8631E, IT8638E, IT8655E, IT8665E, IT8686E, IT8688E,
//! IT8689E and IT8696E. **None of them has run on real hardware by the author.**
//! Reading is always on. Taking over a fan is on for the IT8655E, which a
//! tester asked for, and is off for the others until the user switches on the
//! experimental option. The embedded-controller kind of ITE chip (IT8790E,
//! IT8792E, IT87952E, the one that often shows up as 0x8883) and the older
//! IT870x to IT872x parts use other schemes and are not covered.

use super::superio::{FanChip, Io, LpcPort, SioReadings, MAX_FANS};
use super::win::{GlobalMutex, MUTEX_ISA};
use std::thread::sleep;
use std::time::Duration;

/// Logical device of the environment controller (the hardware monitor).
pub const ENVIRONMENT_CONTROLLER_LDN: u8 = 0x04;

const ADDRESS_REGISTER_OFFSET: u16 = 0x05;
const DATA_REGISTER_OFFSET: u16 = 0x06;

const CONFIGURATION_REGISTER: u8 = 0x00;
/// Bit 4 of the configuration register reads 1 on a healthy chip.
const CONFIGURATION_OK: u8 = 0x10;
/// Bits 5 and 6 select the register bank that 0x10..=0xAF show.
const BANK_REGISTER: u8 = 0x06;
const BANK_MASK: u8 = 0x60;
const VENDOR_ID_REGISTER: u8 = 0x58;
const ITE_VENDOR_IDS: [u8; 2] = [0x90, 0x7F];
const TEMPERATURE_BASE_REG: u8 = 0x29;
/// Bit n switches fan n's output to PWM; only the first three fans have one.
const FAN_MAIN_CTRL_REG: u8 = 0x13;
const MAIN_CTRL_FANS: usize = 3;

/// Which of the fans 4 to 6 have a 16-bit counter switched on.
const FAN_16BIT_REGISTER: u8 = 0x0C;
const FAN_16BIT_REGISTER_ALT: u8 = 0x0B;

const FAN_TACH_REG: [u8; 6] = [0x0D, 0x0E, 0x0F, 0x80, 0x82, 0x4C];
const FAN_TACH_EXT_REG: [u8; 6] = [0x18, 0x19, 0x1A, 0x81, 0x83, 0x4D];
/// The IT8625E and IT8665E keep their sixth fan elsewhere.
const FAN_TACH_REG_ALT6: u8 = 0x93;
const FAN_TACH_EXT_REG_ALT6: u8 = 0x94;
/// Bit 7 set = the chip's own (automatic) logic drives the fan.
const FAN_PWM_CTRL_REG: [u8; 6] = [0x15, 0x16, 0x17, 0x7F, 0xA7, 0xAF];
const FAN_PWM_CTRL_REG_ALT: [u8; 6] = [0x15, 0x16, 0x17, 0x1E, 0x1F, 0x92];
const FAN_PWM_EXT_REG: [u8; 6] = [0x63, 0x6B, 0x73, 0x7B, 0xA3, 0xAB];
const AUTOMATIC: u8 = 0x80;

/// Names of the chip's fan pins, in channel order.
const PIN_NAMES: [&str; 6] = ["FAN1", "FAN2", "FAN3", "FAN4", "FAN5", "FAN6"];
const TEMP_LABELS: [(&str, &str); 7] = [
    ("ite1", "Temperature input 1"),
    ("ite2", "Temperature input 2"),
    ("ite3", "Temperature input 3"),
    ("ite4", "Temperature input 4"),
    ("ite5", "Temperature input 5"),
    ("ite6", "Temperature input 6"),
    ("ite7", "Temperature input 7"),
];

/// A chip of the family and how it differs from the common layout.
#[derive(Debug)]
pub struct Spec {
    pub id: u16,
    pub name: &'static str,
    pub fans: usize,
    pub temps: usize,
    /// Fans with a PWM output (the rest can only be read).
    pub controls: usize,
    /// Control is on without the experimental option.
    pub control_by_default: bool,
    /// Registers 0x10..=0xAF are banked and bank 0 must be selected.
    bank_select: bool,
    /// The configuration register does not read the usual bit on this chip.
    skip_config_check: bool,
    /// Alternate control registers and sixth fan (IT8625E, IT8665E).
    alt_layout: bool,
    /// The sixth fan's counter is enabled in register 0x0B instead (IT8665E).
    fan6_enable_alt: bool,
    /// Value written to the control register when taking a fan over, instead
    /// of the saved value with bit 7 cleared (IT8689E).
    takeover_control: Option<u8>,
}

const fn chip(id: u16, name: &'static str, fans: usize, temps: usize, controls: usize) -> Spec {
    Spec {
        id,
        name,
        fans,
        temps,
        controls,
        control_by_default: false,
        bank_select: false,
        skip_config_check: false,
        alt_layout: false,
        fan6_enable_alt: false,
        takeover_control: None,
    }
}

const SPECS: [Spec; 12] = [
    chip(0x8613, "ITE IT8613E", 5, 4, 4),
    chip(0x8620, "ITE IT8620E", 5, 3, 5),
    Spec { alt_layout: true, ..chip(0x8625, "ITE IT8625E", 6, 3, 6) },
    chip(0x8628, "ITE IT8628E", 6, 6, 6),
    chip(0x8631, "ITE IT8631E", 2, 2, 2),
    chip(0x8638, "ITE IT8638E", 2, 2, 2),
    Spec {
        control_by_default: true,
        bank_select: true,
        skip_config_check: true,
        ..chip(0x8655, "ITE IT8655E", 3, 6, 3)
    },
    Spec {
        alt_layout: true,
        fan6_enable_alt: true,
        bank_select: true,
        skip_config_check: true,
        ..chip(0x8665, "ITE IT8665E", 6, 6, 6)
    },
    chip(0x8686, "ITE IT8686E", 6, 7, 5),
    chip(0x8688, "ITE IT8688E", 6, 6, 5),
    Spec { takeover_control: Some(0x7F), ..chip(0x8689, "ITE IT8689E", 6, 6, 6) },
    chip(0x8696, "ITE IT8696E", 6, 6, 6),
];

pub fn spec(id: u16) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.id == id)
}

/// Register access to the hardware monitor, so the driver can be tested
/// against a simulated chip.
pub trait Bus {
    fn read(&self, register: u8) -> Io<u8>;
    fn write(&self, register: u8, value: u8) -> Io<()>;
}

/// The real thing: the chip's index/data port pair behind PawnIO.
pub struct PortBus {
    port: LpcPort,
    base: u16,
}

impl PortBus {
    pub(super) fn new(port: LpcPort, base: u16) -> Self {
        Self { port, base }
    }
}

impl Bus for PortBus {
    fn read(&self, register: u8) -> Io<u8> {
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, register)?;
        self.port.inb(self.base + DATA_REGISTER_OFFSET)
    }

    fn write(&self, register: u8, value: u8) -> Io<()> {
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, register)?;
        self.port.outb(self.base + DATA_REGISTER_OFFSET, value)
    }
}

/// What the chip had set for a fan before CFUC touched it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Saved {
    control: u8,
    extended: u8,
    /// Whether the fan's bit of the main control register was already set.
    pwm_mode: bool,
}

pub struct Ite87xx<B: Bus = PortBus> {
    bus: B,
    spec: &'static Spec,
    isa: GlobalMutex,
    saved: [Option<Saved>; MAX_FANS],
    /// Fans whose 16-bit counter is switched off; read once, on first use.
    fans_disabled: Option<[bool; 6]>,
    experimental: bool,
}

impl<B: Bus> Ite87xx<B> {
    pub fn new(bus: B, spec: &'static Spec) -> Self {
        Self {
            bus,
            spec,
            isa: GlobalMutex::new(MUTEX_ISA),
            saved: [None; MAX_FANS],
            fans_disabled: None,
            experimental: false,
        }
    }

    /// The chip answers like an ITE hardware monitor.
    pub fn vendor_ok(&self) -> bool {
        self.sane().unwrap_or(false)
    }

    fn sane(&self) -> Io<bool> {
        if self.spec.bank_select {
            self.select_bank_zero()?;
        }
        if !ITE_VENDOR_IDS.contains(&self.bus.read(VENDOR_ID_REGISTER)?) {
            return Ok(false);
        }
        if !self.spec.skip_config_check && self.bus.read(CONFIGURATION_REGISTER)? & CONFIGURATION_OK == 0 {
            return Ok(false);
        }
        Ok(true)
    }

    /// Registers 0x10..=0xAF show whichever bank was selected last. Something
    /// else (or a resume from sleep) may have left another one selected, which
    /// makes every reading below nonsense, so bank 0 is selected each time on
    /// the chips that have banks. (Register 0x06 means something else on the
    /// others and is never written.)
    fn select_bank_zero(&self) -> Io<()> {
        let value = self.bus.read(BANK_REGISTER)?;
        if value & BANK_MASK != 0 {
            self.bus.write(BANK_REGISTER, value & !BANK_MASK)?;
        }
        Ok(())
    }

    fn control_reg(&self, index: usize) -> u8 {
        if self.spec.alt_layout { FAN_PWM_CTRL_REG_ALT[index] } else { FAN_PWM_CTRL_REG[index] }
    }

    fn tach_regs(&self, index: usize) -> (u8, u8) {
        if self.spec.alt_layout && index == 5 {
            (FAN_TACH_REG_ALT6, FAN_TACH_EXT_REG_ALT6)
        } else {
            (FAN_TACH_REG[index], FAN_TACH_EXT_REG[index])
        }
    }

    fn read_fans_disabled(&self) -> Io<[bool; 6]> {
        let mut disabled = [false; 6];
        let modes = self.bus.read(FAN_16BIT_REGISTER)?;
        if self.spec.fans >= 5 {
            disabled[3] = modes & (1 << 4) == 0;
            disabled[4] = modes & (1 << 5) == 0;
        }
        if self.spec.fans >= 6 {
            disabled[5] = if self.spec.fan6_enable_alt {
                self.bus.read(FAN_16BIT_REGISTER_ALT)? & (1 << 3) == 0
            } else {
                modes & (1 << 2) == 0
            };
        }
        Ok(disabled)
    }

    fn controllable_fan(&self, index: usize) -> bool {
        index < self.spec.controls && (self.spec.control_by_default || self.experimental)
    }

    fn update_locked(&mut self) -> Io<Option<SioReadings>> {
        if !self.sane()? {
            return Ok(None);
        }
        let disabled = match self.fans_disabled {
            Some(d) => d,
            None => {
                let d = self.read_fans_disabled()?;
                self.fans_disabled = Some(d);
                d
            }
        };
        let mut r = SioReadings::default();

        for i in 0..self.spec.fans {
            if !disabled[i] {
                let (low_reg, high_reg) = self.tach_regs(i);
                let count = self.bus.read(low_reg)? as u32 | (self.bus.read(high_reg)? as u32) << 8;
                // 16-bit counter: 0xFFFF means the fan is not turning, small values
                // mean no tachometer signal at all.
                r.rpm[i] = if count > 0x3F {
                    Some(if count < 0xFFFF { (1.35e6 / (count as f64 * 2.0)).round() as u32 } else { 0 })
                } else {
                    None
                };
            }

            if i >= self.spec.controls {
                // No output to read: a fan that can only be watched.
                r.mode[i] = AUTOMATIC;
                continue;
            }
            let control = self.bus.read(self.control_reg(i))?;
            if control & AUTOMATIC != 0 {
                // The chip's own logic is in charge; the output cannot be read.
                r.mode[i] = control;
                r.duty[i] = None;
            } else {
                r.mode[i] = 0;
                r.duty[i] = Some(self.bus.read(FAN_PWM_EXT_REG[i])? as f32 * 100.0 / 255.0);
            }
        }

        for (i, &(key, label)) in TEMP_LABELS.iter().enumerate().take(self.spec.temps) {
            let value = self.bus.read(TEMPERATURE_BASE_REG + i as u8)? as i8;
            // Unconnected inputs float to implausible values; hide those.
            if (5..=110).contains(&value) {
                r.temps.push((key, label, value as f32));
            }
        }

        // Selecting a bank behind our back would have corrupted the values
        // above; the vendor id tells us if that happened.
        if !ITE_VENDOR_IDS.contains(&self.bus.read(VENDOR_ID_REGISTER)?) {
            return Ok(None);
        }
        Ok(Some(r))
    }

    fn set_duty_locked(&mut self, index: usize, value: u8) -> Io<()> {
        if !self.sane()? {
            return Err(0);
        }
        let control_reg = self.control_reg(index);
        if self.saved[index].is_none() {
            let control = self.bus.read(control_reg)?;
            let extended = self.bus.read(FAN_PWM_EXT_REG[index])?;
            let pwm_mode = index < MAIN_CTRL_FANS && self.bus.read(FAN_MAIN_CTRL_REG)? & (1 << index) != 0;
            self.saved[index] = Some(Saved { control, extended, pwm_mode });
        }
        let saved = self.saved[index].expect("recorded above");

        if index < MAIN_CTRL_FANS && !saved.pwm_mode {
            let main = self.bus.read(FAN_MAIN_CTRL_REG)?;
            self.bus.write(FAN_MAIN_CTRL_REG, main | (1 << index))?;
        }
        // Clearing bit 7 hands the output to the extended register.
        self.bus.write(control_reg, self.spec.takeover_control.unwrap_or(saved.control & !AUTOMATIC))?;
        self.bus.write(FAN_PWM_EXT_REG[index], value)
    }

    fn restore_locked(&mut self, index: usize) -> Io<()> {
        let Some(saved) = self.saved[index] else { return Ok(()) };
        if self.spec.bank_select {
            self.select_bank_zero()?;
        }
        self.bus.write(self.control_reg(index), saved.control)?;
        if index < MAIN_CTRL_FANS {
            let main = self.bus.read(FAN_MAIN_CTRL_REG)?;
            let set = main & (1 << index) != 0;
            if set != saved.pwm_mode {
                self.bus.write(FAN_MAIN_CTRL_REG, main ^ (1 << index))?;
            }
        }
        self.bus.write(FAN_PWM_EXT_REG[index], saved.extended)?;
        self.saved[index] = None;
        Ok(())
    }
}

impl<B: Bus> FanChip for Ite87xx<B> {
    fn chip(&self) -> &str {
        self.spec.name
    }

    fn fan_count(&self) -> usize {
        self.spec.fans
    }

    fn pin_name(&self, index: usize) -> &'static str {
        PIN_NAMES.get(index).copied().unwrap_or("FAN")
    }

    fn controllable(&self, index: usize) -> bool {
        self.controllable_fan(index)
    }

    fn allow_experimental(&mut self, allow: bool) {
        self.experimental = allow;
    }

    fn update(&mut self) -> Option<SioReadings> {
        let _guard = self.isa.lock(20)?;
        self.update_locked().ok().flatten()
    }

    fn set_duty(&mut self, index: usize, duty: f32) -> bool {
        if !self.controllable_fan(index) {
            return false;
        }
        let value = (duty.clamp(0.0, 100.0) * 2.55).round() as u8;
        let Some(_guard) = self.isa.lock(50) else { return false };
        self.set_duty_locked(index, value).is_ok()
    }

    fn is_controlled(&self, index: usize) -> bool {
        self.saved.get(index).is_some_and(|s| s.is_some())
    }

    fn restore(&mut self, index: usize) -> bool {
        if self.saved.get(index).copied().flatten().is_none() {
            return true;
        }
        let Some(_guard) = self.isa.lock(250) else { return false };
        self.restore_locked(index).is_ok()
    }

    /// The journal keeps (index, control register, extended register). The
    /// main-control bit is not part of it: it is set on almost every board
    /// already, and leaving it set puts a restored fan back under the chip's
    /// automatic logic all the same.
    fn saved_state(&self) -> Vec<(usize, u8, u8)> {
        self.saved
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.map(|s| (i, s.control, s.extended)))
            .collect()
    }

    fn force_restore(&mut self, index: usize, mode: u8, command: Option<u8>) -> bool {
        if index >= self.spec.controls {
            return false;
        }
        let Some(_guard) = self.isa.lock(250) else { return false };
        let ok = (!self.spec.bank_select || self.select_bank_zero().is_ok())
            && self.bus.write(self.control_reg(index), mode).is_ok()
            && command.is_none_or(|c| self.bus.write(FAN_PWM_EXT_REG[index], c).is_ok());
        if ok {
            self.saved[index] = None;
        }
        ok
    }

    fn restore_all(&mut self) {
        for i in 0..self.spec.controls {
            for _ in 0..3 {
                if self.restore(i) {
                    break;
                }
                sleep(Duration::from_millis(20));
            }
        }
    }
}

impl<B: Bus> Drop for Ite87xx<B> {
    fn drop(&mut self) {
        self.restore_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A chip's register file with a log of everything written to it.
    struct Sim {
        regs: RefCell<[u8; 256]>,
        writes: RefCell<Vec<(u8, u8)>>,
        fail_writes: RefCell<bool>,
    }

    impl Sim {
        fn new() -> Self {
            let mut regs = [0u8; 256];
            regs[VENDOR_ID_REGISTER as usize] = 0x90;
            regs[CONFIGURATION_REGISTER as usize] = CONFIGURATION_OK;
            // Every fan's 16-bit counter is switched on.
            regs[FAN_16BIT_REGISTER as usize] = 0xFF;
            regs[FAN_16BIT_REGISTER_ALT as usize] = 0xFF;
            Self { regs: RefCell::new(regs), writes: RefCell::new(Vec::new()), fail_writes: RefCell::new(false) }
        }
        fn set(&self, register: u8, value: u8) {
            self.regs.borrow_mut()[register as usize] = value;
        }
        fn get(&self, register: u8) -> u8 {
            self.regs.borrow()[register as usize]
        }
        fn tach(&self, fan: usize, count: u16) {
            self.set(FAN_TACH_REG[fan], count as u8);
            self.set(FAN_TACH_EXT_REG[fan], (count >> 8) as u8);
        }
        fn wrote(&self, register: u8) -> bool {
            self.writes.borrow().iter().any(|(r, _)| *r == register)
        }
    }

    impl Bus for &Sim {
        fn read(&self, register: u8) -> Io<u8> {
            Ok(self.get(register))
        }
        fn write(&self, register: u8, value: u8) -> Io<()> {
            if *self.fail_writes.borrow() {
                return Err(7);
            }
            self.writes.borrow_mut().push((register, value));
            self.set(register, value);
            Ok(())
        }
    }

    fn chip_for(sim: &Sim, id: u16) -> Ite87xx<&Sim> {
        Ite87xx::new(sim, spec(id).expect("described"))
    }

    fn chip(sim: &Sim) -> Ite87xx<&Sim> {
        chip_for(sim, 0x8655)
    }

    #[test]
    fn the_modern_family_is_recognised_and_the_rest_is_not() {
        for id in [0x8613, 0x8620, 0x8625, 0x8628, 0x8631, 0x8638, 0x8655, 0x8665, 0x8686, 0x8688, 0x8689, 0x8696] {
            let s = spec(id).expect("in the family");
            assert_eq!(s.id, id);
            assert!(s.name.starts_with("ITE IT"), "{}", s.name);
            assert!(s.controls <= s.fans && s.fans <= 6 && s.temps <= TEMP_LABELS.len(), "{}", s.name);
        }
        // Embedded-controller parts and the old generation need other code.
        for id in [0x8790, 0x8733, 0x8695, 0x8883, 0x8705, 0x8712, 0x8721, 0x8728, 0x8771, 0x8772] {
            assert!(spec(id).is_none(), "{id:04X}");
        }
        // Only the IT8655E may be controlled without the experimental option.
        let by_default: Vec<_> = SPECS.iter().filter(|s| s.control_by_default).map(|s| s.name).collect();
        assert_eq!(by_default, vec!["ITE IT8655E"]);
    }

    #[test]
    fn a_tachometer_count_becomes_rpm() {
        let sim = Sim::new();
        sim.tach(0, 1350); // 1.35e6 / (2 * 1350)
        sim.tach(1, 0xFFFF); // stopped
        sim.tach(2, 0x10); // no signal
        let r = chip(&sim).update().expect("answers");
        assert_eq!(r.rpm[0], Some(500));
        assert_eq!(r.rpm[1], Some(0));
        assert_eq!(r.rpm[2], None);
        assert_eq!(r.rpm[3], None, "the chip only has three fans");
    }

    #[test]
    fn automatic_mode_hides_the_duty_and_manual_mode_shows_it() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[0], 0x82); // automatic
        sim.set(FAN_PWM_CTRL_REG[1], 0x00); // manual
        sim.set(FAN_PWM_EXT_REG[1], 0x80);
        let r = chip(&sim).update().expect("answers");
        assert_ne!(r.mode[0], 0);
        assert_eq!(r.duty[0], None);
        assert_eq!(r.mode[1], 0);
        let duty = r.duty[1].expect("manual output is readable");
        assert!((duty - 50.2).abs() < 0.1, "{duty}");
    }

    #[test]
    fn temperatures_keep_plausible_values_only() {
        let sim = Sim::new();
        sim.set(TEMPERATURE_BASE_REG, 41);
        sim.set(TEMPERATURE_BASE_REG + 1, 0); // not connected
        sim.set(TEMPERATURE_BASE_REG + 2, 127); // floating input
        sim.set(TEMPERATURE_BASE_REG + 3, 0xF0); // negative
        sim.set(TEMPERATURE_BASE_REG + 4, 65);
        let r = chip(&sim).update().expect("answers");
        let keys: Vec<_> = r.temps.iter().map(|t| (t.0, t.2)).collect();
        assert_eq!(keys, vec![("ite1", 41.0), ("ite5", 65.0)]);
    }

    #[test]
    fn a_chip_with_seven_temperature_inputs_shows_all_of_them() {
        let sim = Sim::new();
        for i in 0..7 {
            sim.set(TEMPERATURE_BASE_REG + i, 30 + i);
        }
        let r = chip_for(&sim, 0x8686).update().expect("answers");
        assert_eq!(r.temps.len(), 7);
        assert_eq!(r.temps[6].0, "ite7");
    }

    #[test]
    fn a_chip_that_does_not_answer_is_not_believed() {
        let sim = Sim::new();
        sim.set(VENDOR_ID_REGISTER, 0xFF);
        let mut c = chip(&sim);
        assert!(c.update().is_none());
        assert!(!c.vendor_ok());
        assert!(!c.set_duty(0, 50.0));
        assert!(sim.writes.borrow().is_empty(), "nothing is written to a chip that is not the right one");
    }

    #[test]
    fn the_configuration_bit_is_required_except_where_the_chip_never_sets_it() {
        let sim = Sim::new();
        sim.set(CONFIGURATION_REGISTER, 0x00);
        assert!(chip_for(&sim, 0x8655).vendor_ok(), "IT8655E is exempt");
        assert!(chip_for(&sim, 0x8665).vendor_ok(), "IT8665E is exempt");
        assert!(!chip_for(&sim, 0x8686).vendor_ok());
        assert!(chip_for(&sim, 0x8686).update().is_none());
    }

    #[test]
    fn another_register_bank_is_switched_back_only_on_chips_that_have_banks() {
        let sim = Sim::new();
        sim.set(BANK_REGISTER, 0x20 | 0x01); // bank 1, plus a low bit that must survive
        let _ = chip(&sim).update().expect("answers");
        assert_eq!(sim.get(BANK_REGISTER), 0x01);

        // On the other chips register 0x06 is something else: never touched.
        let sim = Sim::new();
        sim.set(BANK_REGISTER, 0x20 | 0x01);
        let _ = chip_for(&sim, 0x8688).update().expect("answers");
        assert_eq!(sim.get(BANK_REGISTER), 0x21);
        assert!(!sim.wrote(BANK_REGISTER));
    }

    #[test]
    fn taking_a_fan_over_saves_its_state_and_hands_back_exactly_that() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[1], 0x83); // automatic, temperature input 3
        sim.set(FAN_PWM_EXT_REG[1], 0x55);
        sim.set(FAN_MAIN_CTRL_REG, 0x00); // PWM mode not enabled yet
        {
            let mut c = chip(&sim);
            assert!(c.set_duty(1, 50.0));
            assert!(c.is_controlled(1));
            assert_eq!(sim.get(FAN_PWM_CTRL_REG[1]), 0x03, "bit 7 cleared: manual");
            assert_eq!(sim.get(FAN_PWM_EXT_REG[1]), 128);
            assert_eq!(sim.get(FAN_MAIN_CTRL_REG), 0b010, "the fan's PWM bit is switched on");
            assert_eq!(c.saved_state(), vec![(1, 0x83, 0x55)]);

            // A second write keeps the first state, not the manual one.
            assert!(c.set_duty(1, 80.0));
            assert_eq!(sim.get(FAN_PWM_EXT_REG[1]), 204);
            assert_eq!(c.saved_state(), vec![(1, 0x83, 0x55)]);

            assert!(c.restore(1));
            assert!(!c.is_controlled(1));
        }
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[1]), 0x83);
        assert_eq!(sim.get(FAN_PWM_EXT_REG[1]), 0x55);
        assert_eq!(sim.get(FAN_MAIN_CTRL_REG), 0x00, "the PWM bit goes back to how it was");
    }

    #[test]
    fn a_pwm_bit_that_was_already_set_is_left_alone() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[0], 0x80);
        sim.set(FAN_MAIN_CTRL_REG, 0b101);
        let mut c = chip(&sim);
        assert!(c.set_duty(0, 30.0));
        assert!(c.restore(0));
        assert_eq!(sim.get(FAN_MAIN_CTRL_REG), 0b101);
        assert!(!sim.wrote(FAN_MAIN_CTRL_REG), "register 0x13 was never written");
    }

    #[test]
    fn dropping_the_chip_hands_every_fan_back() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[0], 0x81);
        sim.set(FAN_PWM_CTRL_REG[2], 0x84);
        sim.set(FAN_MAIN_CTRL_REG, 0b111);
        {
            let mut c = chip(&sim);
            assert!(c.set_duty(0, 40.0));
            assert!(c.set_duty(2, 60.0));
        }
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[0]), 0x81);
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[2]), 0x84);
    }

    #[test]
    fn a_failed_hand_back_keeps_the_record_so_it_can_be_retried() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[0], 0x81);
        sim.set(FAN_MAIN_CTRL_REG, 0b001);
        let mut c = chip(&sim);
        assert!(c.set_duty(0, 40.0));
        *sim.fail_writes.borrow_mut() = true;
        assert!(!c.restore(0));
        assert!(c.is_controlled(0), "still recorded as ours");
        *sim.fail_writes.borrow_mut() = false;
        assert!(c.restore(0));
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[0]), 0x81);
    }

    #[test]
    fn a_crash_record_is_written_back_without_the_saved_state() {
        let sim = Sim::new();
        let mut c = chip(&sim);
        assert!(c.force_restore(2, 0x82, Some(0x40)));
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[2]), 0x82);
        assert_eq!(sim.get(FAN_PWM_EXT_REG[2]), 0x40);
        assert!(!c.force_restore(3, 0x80, None), "the chip has no fourth fan");
    }

    #[test]
    fn fans_the_chip_does_not_have_are_refused() {
        let sim = Sim::new();
        let mut c = chip(&sim);
        assert!(!c.set_duty(3, 50.0));
        assert!(c.restore(5), "nothing to restore is success");
        assert_eq!(c.fan_count(), 3);
        assert_eq!(c.pin_name(0), "FAN1");
        assert_eq!(c.chip(), "ITE IT8655E");
    }

    #[test]
    fn untested_chips_are_read_only_until_the_experimental_option_is_on() {
        let sim = Sim::new();
        let mut c = chip_for(&sim, 0x8688);
        assert!(!c.controllable(0));
        assert!(!c.set_duty(0, 50.0));
        assert!(sim.writes.borrow().is_empty(), "no write without the option");
        assert!(c.update().is_some(), "reading is always on");

        c.allow_experimental(true);
        assert!(c.controllable(0));
        assert!(c.set_duty(0, 50.0));
        assert!(c.is_controlled(0));
        assert!(c.restore(0));

        c.allow_experimental(false);
        assert!(!c.set_duty(0, 50.0), "switching the option off takes effect at once");
    }

    #[test]
    fn a_fan_without_an_output_can_be_read_but_never_written() {
        // IT8686E: six fans, five outputs.
        let sim = Sim::new();
        sim.tach(5, 2700);
        let mut c = chip_for(&sim, 0x8686);
        c.allow_experimental(true);
        let r = c.update().expect("answers");
        assert_eq!(r.rpm[5], Some(250));
        assert_ne!(r.mode[5], 0);
        assert_eq!(r.duty[5], None);
        assert!(c.controllable(4));
        assert!(!c.controllable(5));
        assert!(!c.set_duty(5, 50.0));
    }

    #[test]
    fn a_fan_whose_counter_is_switched_off_reads_as_no_signal() {
        let sim = Sim::new();
        sim.set(FAN_16BIT_REGISTER, 0xFF & !(1 << 4)); // fan 4 off
        sim.tach(3, 1350);
        sim.tach(4, 1350);
        let r = chip_for(&sim, 0x8613).update().expect("answers"); // five fans
        assert_eq!(r.rpm[3], None);
        assert_eq!(r.rpm[4], Some(500));
    }

    #[test]
    fn the_it8665e_keeps_its_sixth_fan_and_its_controls_elsewhere() {
        let sim = Sim::new();
        sim.set(FAN_TACH_REG_ALT6 as u8, 0x46);
        sim.set(FAN_TACH_EXT_REG_ALT6, 0x05); // 1350
        sim.set(FAN_PWM_CTRL_REG_ALT[3], 0x84);
        let mut c = chip_for(&sim, 0x8665);
        c.allow_experimental(true);
        let r = c.update().expect("answers");
        assert_eq!(r.rpm[5], Some(500));
        assert_ne!(r.mode[3], 0, "read from 0x1E, not 0x7F");

        assert!(c.set_duty(3, 50.0));
        assert!(sim.wrote(0x1E), "the alternate control register is used");
        assert!(!sim.wrote(FAN_PWM_CTRL_REG[3]));
        assert!(c.restore(3));
        assert_eq!(sim.get(0x1E), 0x84);
    }

    #[test]
    fn the_it8665e_enables_its_sixth_counter_in_another_register() {
        let sim = Sim::new();
        sim.set(FAN_16BIT_REGISTER_ALT, 0x00); // fan 6 off there
        sim.set(FAN_TACH_REG_ALT6, 0x46);
        sim.set(FAN_TACH_EXT_REG_ALT6, 0x05);
        let r = chip_for(&sim, 0x8665).update().expect("answers");
        assert_eq!(r.rpm[5], None);
    }

    #[test]
    fn the_it8689e_is_taken_over_with_a_fixed_control_value() {
        let sim = Sim::new();
        sim.set(FAN_PWM_CTRL_REG[0], 0x81);
        sim.set(FAN_MAIN_CTRL_REG, 0b001);
        let mut c = chip_for(&sim, 0x8689);
        c.allow_experimental(true);
        assert!(c.set_duty(0, 50.0));
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[0]), 0x7F);
        assert!(c.restore(0));
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[0]), 0x81);
    }
}
