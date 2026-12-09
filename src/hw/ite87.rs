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

use super::itecurve::{self, MapBits};
use super::smartfan::{self, FanInput, KeepContext, RegChange};
use super::superio::{FanChip, Io, KeepKind, LpcPort, SioReadings, MAX_FANS};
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
    /// The chip's own curve ("Smart Guardian", the Linux driver's "newer
    /// auto-PWM") has the register layout of [`itecurve`], so CFUC can set it up
    /// for the time it is closed. Not known for the IT8631E and IT8638E.
    smart_guardian: bool,
    /// The temperature input of a fan is in bits 3..=5 of its control register
    /// (the Linux driver's "new temperature map") rather than in bits 0..=1.
    new_tempmap: bool,
    /// How many temperature inputs a fan can be pointed at.
    map_count: u8,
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
        smart_guardian: false,
        new_tempmap: false,
        map_count: 0,
    }
}

/// A chip with the curve registers of [`itecurve`] and the old temperature-input bits.
const fn guardian_old(id: u16, name: &'static str, fans: usize, temps: usize, controls: usize, map_count: u8) -> Spec {
    Spec { smart_guardian: true, map_count, ..chip(id, name, fans, temps, controls) }
}

const SPECS: [Spec; 12] = [
    Spec { new_tempmap: true, ..guardian_old(0x8613, "ITE IT8613E", 5, 4, 4, 6) },
    guardian_old(0x8620, "ITE IT8620E", 5, 3, 5, 3),
    Spec { alt_layout: true, new_tempmap: true, ..guardian_old(0x8625, "ITE IT8625E", 6, 3, 6, 6) },
    guardian_old(0x8628, "ITE IT8628E", 6, 6, 6, 3),
    chip(0x8631, "ITE IT8631E", 2, 2, 2),
    chip(0x8638, "ITE IT8638E", 2, 2, 2),
    Spec {
        control_by_default: true,
        bank_select: true,
        skip_config_check: true,
        new_tempmap: true,
        ..guardian_old(0x8655, "ITE IT8655E", 3, 6, 3, 6)
    },
    Spec {
        alt_layout: true,
        fan6_enable_alt: true,
        bank_select: true,
        skip_config_check: true,
        new_tempmap: true,
        ..guardian_old(0x8665, "ITE IT8665E", 6, 6, 6, 6)
    },
    Spec { new_tempmap: true, ..guardian_old(0x8686, "ITE IT8686E", 6, 7, 5, 7) },
    Spec { new_tempmap: true, ..guardian_old(0x8688, "ITE IT8688E", 6, 6, 5, 7) },
    Spec { takeover_control: Some(0x7F), new_tempmap: true, ..guardian_old(0x8689, "ITE IT8689E", 6, 6, 6, 7) },
    Spec { new_tempmap: true, ..guardian_old(0x8696, "ITE IT8696E", 6, 6, 6, 7) },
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

/// How long a fan is given to show what the chip does with its curve.
#[derive(Clone, Copy, Debug)]
struct Timing {
    /// Between the fan's speed readings when it is checked.
    poll: Duration,
    /// After the chip's own curve is switched on, before the fan is looked at.
    wait: Duration,
}

const REAL_TIMING: Timing = Timing { poll: Duration::from_millis(120), wait: Duration::from_millis(3000) };

pub struct Ite87xx<B: Bus = PortBus> {
    bus: B,
    spec: &'static Spec,
    isa: GlobalMutex,
    saved: [Option<Saved>; MAX_FANS],
    /// Fans whose 16-bit counter is switched off; read once, on first use.
    fans_disabled: Option<[bool; 6]>,
    experimental: bool,
    /// The chip would not take or hold curve values earlier in this session: nothing more is tried.
    refused: bool,
    /// `Some(true)`: the chip does not hold the start PWM below the start
    /// temperature, so ramps are started low. `Some(false)`: it does.
    low_start: Option<bool>,
    timing: Timing,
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
            refused: false,
            low_start: None,
            timing: REAL_TIMING,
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
                r.rpm[i] = rpm_from_count(count);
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

    // ---- the chip's own curve, kept after CFUC closes -------------------------

    fn map_bits(&self) -> MapBits {
        let (shift, mask) = if self.spec.new_tempmap { (3, 0x07) } else { (0, 0x03) };
        MapBits { shift, mask, count: self.spec.map_count }
    }

    /// What temperature input `map` reads, whole degrees, when it reads a usable value.
    fn temp_input(&self, map: u8) -> Option<i32> {
        let v = self.bus.read(TEMPERATURE_BASE_REG.checked_add(map)?).ok()? as i8 as i32;
        (5..=110).contains(&v).then_some(v)
    }

    /// The speed of fan `index` right now; `None` when there is no tachometer signal.
    fn rpm_now(&self, index: usize) -> Io<Option<u32>> {
        if self.fans_disabled.is_some_and(|d| d.get(index).copied().unwrap_or(true)) {
            return Ok(None);
        }
        let (low_reg, high_reg) = self.tach_regs(index);
        let count = self.bus.read(low_reg)? as u32 | (self.bus.read(high_reg)? as u32) << 8;
        Ok(rpm_from_count(count))
    }

    fn plan_for(&self, input: &FanInput, own: u8, ctx: &KeepContext, start_at_most: Option<u8>) -> Option<itecurve::Plan> {
        itecurve::make_plan(input, own, self.map_bits().count, ctx.cpu_limit, ctx.cpu_temp, |m| self.temp_input(m), start_at_most)
    }

    /// Reads what is needed to set up fan `index`, and refuses what cannot be.
    fn prepare(&mut self, index: usize, input: &FanInput, ctx: &KeepContext) -> Result<Job, String> {
        let lost = |_| "the fan chip stopped answering".to_string();
        if !self.spec.smart_guardian || index >= self.spec.controls {
            return Err("this fan has no curve of its own that CFUC can set".into());
        }
        if self.refused {
            return Err("this chip did not take its own curve earlier in this session".into());
        }
        let Some(saved) = self.saved.get(index).copied().flatten() else {
            return Err("the header is not under CFUC's control".into());
        };
        if index < MAIN_CTRL_FANS && !saved.pwm_mode {
            // Its output is not in PWM mode on this board: not CFUC's to change.
            return Err("the BIOS runs this header in a mode CFUC does not touch".into());
        }
        if !self.sane().map_err(lost)? {
            return Err("the fan chip did not answer like an ITE chip".into());
        }
        let own = self.map_bits().read(saved.control);
        let Some(plan) = self.plan_for(input, own, ctx, None) else {
            return Err("this fan follows only the graphics card, or is left to the BIOS".into());
        };
        let t_now = self.temp_input(plan.map).ok_or("the chip's temperature input for this fan reads nothing usable")?;
        // A chip that has shown it does not hold the start duty below the start
        // temperature gets the low ramp from the beginning.
        let plan = match self.low_start {
            Some(true) => self.plan_for(input, own, ctx, Some(low_start_limit(t_now))).unwrap_or(plan),
            _ => plan,
        };
        let rpm_before = self.rpm_now(index).map_err(lost)?.filter(|r| *r >= MIN_CHECK_RPM);
        let Some(rpm_before) = rpm_before else {
            return Err("the fan's speed cannot be read, so there is nothing to check the chip's curve against".into());
        };
        // The register that holds the manual duty is the start PWM of the curve:
        // the firmware's own value is the one saved when CFUC took the header over.
        let mut original = self.read_block(index).map_err(lost)?;
        let duty = original[itecurve::START_PWM];
        original[itecurve::START_PWM] = saved.extended;
        Ok(Job { index, saved, own, original, duty, rpm_before, t_now, plan })
    }

    fn read_block(&self, index: usize) -> Io<[u8; 6]> {
        let mut block = [0u8; 6];
        for (k, b) in block.iter_mut().enumerate() {
            *b = self.bus.read(itecurve::BLOCK[index] + k as u8)?;
        }
        Ok(block)
    }

    /// Writes the plan's values, checks they stuck, and only then switches the
    /// fan to its own curve (on the temperature input the plan chose).
    fn program(&mut self, job: &Job, plan: &itecurve::Plan) -> Result<(), String> {
        let lost = |_| "the fan chip stopped answering".to_string();
        let base = itecurve::BLOCK[job.index];
        let block = plan.block(job.original[itecurve::HYSTERESIS]);
        for (k, v) in block.iter().enumerate() {
            self.bus.write(base + k as u8, *v).map_err(lost)?;
        }
        for (k, v) in block.iter().enumerate() {
            if self.bus.read(base + k as u8).map_err(lost)? != *v {
                return Err("the chip did not keep the curve values written to it".into());
            }
        }
        let control = self.map_bits().write(job.saved.control, plan.map) | AUTOMATIC;
        let reg = self.control_reg(job.index);
        self.bus.write(reg, control).map_err(lost)?;
        if self.bus.read(reg).map_err(lost)? != control {
            return Err("the chip did not accept its own curve".into());
        }
        Ok(())
    }

    /// Puts the fan back under CFUC's manual control at the duty it had, with the
    /// firmware's curve values in place.
    fn rollback(&mut self, job: &Job) {
        let manual = self.spec.takeover_control.unwrap_or(job.saved.control & !AUTOMATIC);
        let _ = self.bus.write(self.control_reg(job.index), manual);
        for (k, v) in job.original.iter().enumerate() {
            let v = if k == itecurve::START_PWM { job.duty } else { *v };
            let _ = self.bus.write(itecurve::BLOCK[job.index] + k as u8, v);
        }
    }

    /// Whether the fan is still turning at something like the speed it had: a chip
    /// that stopped it, or drove it far slower than it was going, did not do what
    /// the curve was meant to.
    fn still_turning(&self, job: &Job) -> bool {
        let mut best = 0;
        for _ in 0..3 {
            if let Ok(Some(r)) = self.rpm_now(job.index) {
                best = best.max(r);
            }
            sleep(self.timing.poll);
        }
        best as u64 * 10 >= job.rpm_before as u64 * 4
    }

    /// The registers `plan` changes for one fan, for the record that lets the
    /// firmware's values be put back later.
    fn changes_for(&self, job: &Job, plan: &itecurve::Plan) -> Vec<RegChange> {
        let block = plan.block(job.original[itecurve::HYSTERESIS]);
        let base = itecurve::BLOCK[job.index] as u16;
        let mut changes: Vec<RegChange> = block
            .iter()
            .zip(job.original.iter())
            .enumerate()
            .filter(|(_, (p, o))| p != o)
            .map(|(k, (p, o))| RegChange { address: base + k as u16, original: *o, programmed: *p })
            .collect();
        let control = self.map_bits().write(job.saved.control, plan.map) | AUTOMATIC;
        if control != job.saved.control {
            changes.push(RegChange { address: self.control_reg(job.index) as u16, original: job.saved.control, programmed: control });
        }
        changes
    }

    /// The fan passed: its header now runs the curve, and handing it back must not undo that.
    fn finish(&mut self, job: &Job, plan: &itecurve::Plan) -> Vec<RegChange> {
        self.saved[job.index] = None;
        self.changes_for(job, plan)
    }

    fn keep_fans_inner(
        &mut self,
        items: &[(usize, FanInput)],
        ctx: &KeepContext,
        record: &mut dyn FnMut(&[RegChange]),
    ) -> Vec<Option<Result<Vec<RegChange>, String>>> {
        let busy = || Err("the fan chip is busy".to_string());
        let mut results: Vec<Option<Result<Vec<RegChange>, String>>> = items.iter().map(|_| None).collect();
        let mut jobs: Vec<(usize, Job)> = Vec::new();
        let mut structural = 0;

        // Round one: every fan gets the ramp that holds its start duty below the start temperature.
        {
            let Some(_guard) = self.isa.lock(250) else {
                return items.iter().map(|_| Some(busy())).collect();
            };
            for (n, (index, input)) in items.iter().enumerate() {
                match self.prepare(*index, input, ctx) {
                    Err(e) => results[n] = Some(Err(e)),
                    Ok(job) => {
                        let plan = job.plan;
                        match self.program(&job, &plan) {
                            Ok(()) => {
                                // On record before the wait: if CFUC is killed meanwhile, the next start still knows.
                                record(&self.changes_for(&job, &plan));
                                jobs.push((n, job));
                            }
                            Err(e) => {
                                self.rollback(&job);
                                structural += 1;
                                results[n] = Some(Err(format!("{e}; nothing was kept")));
                            }
                        }
                    }
                }
            }
        }
        if jobs.is_empty() {
            self.refused |= structural > 0;
            return results;
        }

        // The fans need time to show what the chip does with them.
        sleep(self.timing.wait);
        let mut weak: Vec<(usize, Job)> = Vec::new();
        {
            let Some(_guard) = self.isa.lock(250) else {
                // Cannot even look: leave nothing to chance.
                for (n, job) in &jobs {
                    results[*n] = Some(busy());
                    let _ = job;
                }
                return self.give_up(jobs, results);
            };
            let _ = self.sane();
            for (n, job) in jobs {
                if self.still_turning(&job) {
                    if job.t_now < job.plan.start as i32 {
                        self.low_start = Some(false); // it held the start duty below the start temperature
                    }
                    let plan = job.plan;
                    results[n] = Some(Ok(self.finish(&job, &plan)));
                } else {
                    weak.push((n, job));
                }
            }
        }
        if weak.is_empty() {
            return results;
        }

        // Round two: for the fans that slowed down (the chip may not hold the start
        // duty below the start temperature), a ramp that is already running at the
        // temperature the input reads now.
        let mut second: Vec<(usize, Job)> = Vec::new();
        {
            let Some(_guard) = self.isa.lock(250) else { return self.give_up(weak, results) };
            let _ = self.sane();
            for (n, mut job) in weak {
                let retry = self.low_start != Some(false);
                let plan = if retry { self.plan_for(&items[n].1, job.own, ctx, Some(low_start_limit(job.t_now))) } else { None };
                match plan {
                    Some(plan) if self.program(&job, &plan).is_ok() => {
                        record(&self.changes_for(&job, &plan));
                        job.plan = plan;
                        second.push((n, job));
                    }
                    _ => {
                        self.rollback(&job);
                        results[n] = Some(Err("the fan slowed down once the chip ran its own curve; nothing was kept".into()));
                    }
                }
            }
        }
        if second.is_empty() {
            return results;
        }
        sleep(self.timing.wait);
        let Some(_guard) = self.isa.lock(250) else { return self.give_up(second, results) };
        let _ = self.sane();
        for (n, job) in second {
            if self.still_turning(&job) {
                self.low_start = Some(true);
                let plan = job.plan;
                results[n] = Some(Ok(self.finish(&job, &plan)));
            } else {
                self.rollback(&job);
                results[n] = Some(Err("the fan slowed down once the chip ran its own curve; nothing was kept".into()));
            }
        }
        results
    }

    /// Everything still pending goes back to CFUC's manual control.
    fn give_up(&mut self, jobs: Vec<(usize, Job)>, mut results: Vec<Option<Result<Vec<RegChange>, String>>>) -> Vec<Option<Result<Vec<RegChange>, String>>> {
        let _ = self.isa.lock(1000).map(|_| {
            let _ = self.sane();
            for (n, job) in &jobs {
                self.rollback(job);
                results[*n].get_or_insert(Err("the fan chip is busy".into()));
            }
        });
        results
    }
}

/// A fan fitted with a tachometer turns at this speed or more when it is on.
const MIN_CHECK_RPM: u32 = 200;

/// One fan being set up.
struct Job {
    index: usize,
    saved: Saved,
    /// The input the firmware pointed this header at.
    own: u8,
    /// The firmware's six values, the start PWM being the one it had before CFUC took the header over.
    original: [u8; 6],
    /// The duty CFUC was driving the fan at.
    duty: u8,
    rpm_before: u32,
    t_now: i32,
    plan: itecurve::Plan,
}

/// The highest start temperature of a ramp that is already running at `t_now`.
fn low_start_limit(t_now: i32) -> u8 {
    t_now.saturating_sub(itecurve::LOW_START_LEAD).max(0) as u8
}

fn rpm_from_count(count: u32) -> Option<u32> {
    // 16-bit counter: 0xFFFF means the fan is not turning, small values mean no
    // tachometer signal at all.
    (count > 0x3F).then(|| if count < 0xFFFF { (1.35e6 / (count as f64 * 2.0)).round() as u32 } else { 0 })
}
impl<B: Bus> smartfan::Regs for Ite87xx<B> {
    fn get(&mut self, address: u16) -> Option<u8> {
        self.bus.read(u8::try_from(address).ok()?).ok()
    }
    fn set(&mut self, address: u16, value: u8) -> bool {
        u8::try_from(address).is_ok_and(|a| self.bus.write(a, value).is_ok())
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

    fn supports_native_curves(&self) -> bool {
        self.spec.smart_guardian
    }

    fn keep_kind(&self) -> KeepKind {
        if self.spec.smart_guardian { KeepKind::Ite } else { KeepKind::None }
    }

    fn keep_fans(
        &mut self,
        items: &[(usize, FanInput)],
        ctx: &KeepContext,
        record: &mut dyn FnMut(&[RegChange]),
    ) -> Vec<(usize, Result<Vec<RegChange>, String>)> {
        let results = self.keep_fans_inner(items, ctx, record);
        items
            .iter()
            .zip(results)
            .map(|((index, _), r)| (*index, r.unwrap_or_else(|| Err("not tried".to_string()))))
            .collect()
    }

    fn undo_kept(&mut self, changes: &[RegChange]) -> bool {
        let Some(_guard) = self.isa.lock(250) else { return false };
        if self.spec.bank_select && self.select_bank_zero().is_err() {
            return false;
        }
        smartfan::undo(self, changes)
    }

    fn describe_curves(&mut self) -> Vec<String> {
        let Some(_guard) = self.isa.lock(250) else { return vec!["the fan chip is busy".into()] };
        if !self.sane().unwrap_or(false) {
            return vec!["the fan chip did not answer like an ITE chip".into()];
        }
        let bits = self.map_bits();
        let main = self.bus.read(FAN_MAIN_CTRL_REG).unwrap_or(0);
        let mut out = Vec::new();
        if !self.spec.smart_guardian {
            out.push("this chip's own curve registers are not known: CFUC cannot keep a curve on it".into());
        }
        for i in 0..self.spec.controls {
            let (Ok(control), Ok(block)) = (self.bus.read(self.control_reg(i)), self.read_block(i)) else {
                out.push(format!("  {} (index {i}): not readable", PIN_NAMES[i]));
                continue;
            };
            let map = bits.read(control);
            let temp = self.temp_input(map).map_or("nothing usable".to_string(), |t| format!("{t} C"));
            let rpm = self.rpm_now(i).ok().flatten().map_or("-".to_string(), |r| r.to_string());
            let pwm_bit = if i < MAIN_CTRL_FANS { if main & (1 << i) != 0 { ", PWM mode on" } else { ", PWM mode OFF" } } else { "" };
            let hex: Vec<String> = block.iter().map(|b| format!("{b:02X}")).collect();
            out.push(format!(
                "  {} (index {i}): {} rpm | control 0x{control:02X} ({}, temperature input {} reads {temp}{pwm_bit})\n      curve registers {:02X}..: {} = off {} C, start {} C, full speed {} C, start PWM {} ({:.0} %), slope {} (1/8 step per degree), hysteresis {}{}",
                PIN_NAMES[i],
                rpm,
                if control & AUTOMATIC != 0 { "automatic" } else { "manual" },
                map + 1,
                itecurve::BLOCK[i],
                hex.join(" "),
                block[itecurve::OFF] as i8,
                block[itecurve::START] as i8,
                block[itecurve::FULL] as i8,
                block[itecurve::START_PWM],
                block[itecurve::START_PWM] as f32 / 2.55,
                block[itecurve::SLOPE] & 0x7F,
                block[itecurve::HYSTERESIS] & itecurve::HYSTERESIS_MASK,
                if control & AUTOMATIC != 0 { "" } else { " (the start PWM register is also the manual duty while the fan is manual)" },
            ));
        }
        out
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
    // ---- the chip's own curve ------------------------------------------------

    use crate::config::FanMode;
    use std::cell::Cell;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Behaviour {
        /// What `itecurve::Plan::expected` says.
        Follows,
        /// Takes the switch and the values, and goes on driving the last manual duty.
        IgnoresSwitch,
        /// Reads the slope as half of what is documented.
        HalfSlope,
        DoubleSlope,
        /// Turns the fan off below the start temperature.
        StopsBelowStart,
        /// Does not keep what is written to the curve registers.
        IgnoresBlock,
    }

    /// A chip that runs a curve of its own the way the model says (or in one of
    /// the ways it might not), for the first three fans. A fan's manual duty and
    /// the curve's start PWM are the same register, as on the real chips, and the
    /// duty it drives can only be seen through the fan's tachometer.
    struct Guardian {
        regs: RefCell<[u8; 256]>,
        behaviour: Cell<Behaviour>,
        writes: RefCell<Vec<(u8, u8)>>,
        no_tach: Cell<bool>,
    }

    impl Guardian {
        fn new() -> Self {
            let mut regs = [0u8; 256];
            regs[VENDOR_ID_REGISTER as usize] = 0x90;
            regs[CONFIGURATION_REGISTER as usize] = CONFIGURATION_OK;
            regs[FAN_16BIT_REGISTER as usize] = 0xFF;
            regs[FAN_MAIN_CTRL_REG as usize] = 0b111;
            // The firmware's own setup: automatic, on temperature input 2, 0 and 2.
            regs[FAN_PWM_CTRL_REG[0] as usize] = 0x80 | (2 << 3);
            regs[FAN_PWM_CTRL_REG[1] as usize] = 0x80;
            regs[FAN_PWM_CTRL_REG[2] as usize] = 0x80 | (2 << 3);
            for fan in 0..3 {
                let base = itecurve::BLOCK[fan] as usize;
                regs[base..base + 6].copy_from_slice(&FIRMWARE_BLOCK);
            }
            // Temperature inputs 0..=2.
            regs[TEMPERATURE_BASE_REG as usize] = 34;
            regs[TEMPERATURE_BASE_REG as usize + 1] = 41;
            regs[TEMPERATURE_BASE_REG as usize + 2] = 36;
            Self { regs: RefCell::new(regs), behaviour: Cell::new(Behaviour::Follows), writes: RefCell::new(Vec::new()), no_tach: Cell::new(false) }
        }
        fn get(&self, r: u8) -> u8 {
            self.regs.borrow()[r as usize]
        }
        fn set(&self, r: u8, v: u8) {
            self.regs.borrow_mut()[r as usize] = v;
        }
        fn block(&self, fan: usize) -> Vec<u8> {
            (0..6).map(|k| self.get(itecurve::BLOCK[fan] + k)).collect()
        }
        fn fan_with_block(r: u8) -> Option<usize> {
            (0..3).find(|&f| (itecurve::BLOCK[f]..itecurve::BLOCK[f] + 6).contains(&r))
        }
        fn automatic(&self, fan: usize) -> bool {
            self.get(FAN_PWM_CTRL_REG[fan]) & AUTOMATIC != 0
        }
        /// The duty the chip drives the fan at (not visible through any register).
        fn output(&self, fan: usize) -> u8 {
            let b = itecurve::BLOCK[fan];
            let pwm = self.get(b + 3);
            if !self.automatic(fan) || self.behaviour.get() == Behaviour::IgnoresSwitch {
                return pwm; // manual: the start PWM register is the duty
            }
            let ctrl = self.get(FAN_PWM_CTRL_REG[fan]);
            let t = self.get(TEMPERATURE_BASE_REG + ((ctrl >> 3) & 7)) as i8 as i32;
            let (start, full, slope) = (self.get(b + 1) as i32, self.get(b + 2) as i32, self.get(b + 4) as f32);
            let unit = match self.behaviour.get() {
                Behaviour::HalfSlope => 0.5,
                Behaviour::DoubleSlope => 2.0,
                _ => 1.0,
            };
            if t >= full {
                255
            } else if t < start {
                if self.behaviour.get() == Behaviour::StopsBelowStart { 0 } else { pwm }
            } else {
                (pwm as f32 + (t - start) as f32 * slope / 8.0 * unit).floor().min(255.0) as u8
            }
        }
        fn at_input_temp(&self, input: u8, degrees: i8) {
            self.set(TEMPERATURE_BASE_REG + input, degrees as u8);
        }
        fn tach_count(&self, fan: usize) -> u16 {
            let rpm = self.output(fan) as u32 * 10;
            if self.no_tach.get() {
                0
            } else if rpm == 0 {
                0xFFFF
            } else {
                (675_000 / rpm) as u16
            }
        }
        fn wrote_block(&self) -> bool {
            self.writes.borrow().iter().any(|(r, _)| Self::fan_with_block(*r).is_some())
        }
    }

    impl Bus for &Guardian {
        fn read(&self, register: u8) -> Io<u8> {
            for fan in 0..3 {
                if register == FAN_TACH_REG[fan] {
                    return Ok(self.tach_count(fan) as u8);
                }
                if register == FAN_TACH_EXT_REG[fan] {
                    return Ok((self.tach_count(fan) >> 8) as u8);
                }
            }
            Ok(self.get(register))
        }
        fn write(&self, register: u8, value: u8) -> Io<()> {
            self.writes.borrow_mut().push((register, value));
            if self.behaviour.get() == Behaviour::IgnoresBlock && Guardian::fan_with_block(register).is_some_and(|f| register != FAN_PWM_EXT_REG[f]) {
                return Ok(());
            }
            self.set(register, value);
            Ok(())
        }
    }

    fn quick(sim: &Guardian) -> Ite87xx<&Guardian> {
        let mut c = Ite87xx::new(sim, spec(0x8655).expect("described"));
        c.timing = Timing { poll: Duration::ZERO, wait: Duration::ZERO };
        c
    }

    fn curve_input<'a>(curve: &'a [[f32; 2]], sources: &'a [String]) -> FanInput<'a> {
        FanInput { mode: FanMode::Curve, fixed: 40.0, curve, sources, floor: 20.0 }
    }

    fn cpu() -> Vec<String> {
        vec!["cpu".to_string()]
    }

    const CTX: KeepContext = KeepContext { cpu_limit: 95.0, cpu_temp: Some(48.0) };
    const CURVE: [[f32; 2]; 4] = [[30.0, 30.0], [50.0, 40.0], [70.0, 70.0], [85.0, 100.0]];
    /// A curve that stays quiet until the processor is hot.
    const LATE: [[f32; 2]; 3] = [[70.0, 30.0], [80.0, 60.0], [90.0, 100.0]];
    /// The firmware's block for each fan, as `Guardian::new` sets it: the start PWM is 0x66.
    const FIRMWARE_BLOCK: [u8; 6] = [0x14, 0x1E, 0x50, 0x66, 0x14, 0xE3];

    fn keep(c: &mut Ite87xx<&Guardian>, items: &[(usize, FanInput)]) -> Vec<(usize, Result<Vec<RegChange>, String>)> {
        c.keep_fans(items, &CTX, &mut |_| {})
    }

    #[test]
    fn only_chips_with_the_known_curve_registers_can_keep_one() {
        let known: Vec<_> = SPECS.iter().filter(|s| s.smart_guardian).map(|s| s.id).collect();
        assert_eq!(known, vec![0x8613, 0x8620, 0x8625, 0x8628, 0x8655, 0x8665, 0x8686, 0x8688, 0x8689, 0x8696]);
        for s in SPECS.iter().filter(|s| s.smart_guardian) {
            assert!((3..=7).contains(&s.map_count), "{}", s.name);
        }
        let sim = Guardian::new();
        let mut c = Ite87xx::new(&sim, spec(0x8631).unwrap());
        assert!(!c.supports_native_curves());
        assert_eq!(c.keep_kind(), KeepKind::None);
        let cpu = cpu();
        let r = keep(&mut c, &[(0, curve_input(&CURVE, &cpu))]);
        assert!(r[0].1.is_err());
        assert!(sim.writes.borrow().is_empty());
        assert_eq!(quick(&sim).keep_kind(), KeepKind::Ite);
    }

    #[test]
    fn a_chip_that_follows_its_own_curve_keeps_it_and_gives_the_firmware_back_on_request() {
        let sim = Guardian::new();
        let cpu = cpu();
        let mut recorded: Vec<RegChange> = Vec::new();
        let changes = {
            let mut c = quick(&sim);
            assert!(c.set_duty(2, 30.0));
            assert!(c.set_duty(0, 30.0));
            let items = [(2, curve_input(&CURVE, &cpu)), (0, curve_input(&CURVE, &cpu))];
            let r = c.keep_fans(&items, &CTX, &mut |ch| recorded.extend_from_slice(ch));
            assert_eq!(r.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![2, 0]);
            assert!(r.iter().all(|(_, res)| res.is_ok()), "{r:?}");
            assert!(!c.is_controlled(2) && !c.is_controlled(0), "the headers now run the curve and are not CFUC's to hand back");
            assert!(!c.refused);
            r.into_iter().flat_map(|(_, res)| res.unwrap()).collect::<Vec<_>>()
        }; // the chip object is dropped here: nothing is undone
        for fan in [2, 0] {
            assert!(sim.automatic(fan), "left on the chip's own curve");
            assert_eq!((sim.get(FAN_PWM_CTRL_REG[fan]) >> 3) & 7, 2, "still follows the input the firmware chose");
            let b = sim.block(fan);
            assert_eq!(b[0], 0, "never switches off");
            assert!(b[1] < b[2], "start below full speed: {b:?}");
            assert_eq!(b[5] & 0xE0, 0xE0, "the unrelated hysteresis bits are as they were");
            // The firmware's control register already said "automatic, input 2": nothing to record there.
            assert!(!changes.iter().any(|c| c.address == FAN_PWM_CTRL_REG[fan] as u16), "{fan}");
        }
        // The record made before the wait covers everything that was kept.
        for c in &changes {
            assert!(recorded.contains(c), "{c:?} was not on record in time");
        }
        // The one fan that was not given to the chip is untouched.
        assert_eq!(sim.block(1), FIRMWARE_BLOCK);
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[1]), 0x80);

        // The next start takes the firmware's values back.
        let mut c = quick(&sim);
        assert!(c.undo_kept(&changes));
        for fan in [2, 0] {
            assert_eq!(sim.block(fan), FIRMWARE_BLOCK, "fan {fan}, start PWM included");
            assert_eq!(sim.get(FAN_PWM_CTRL_REG[fan]), 0x90);
        }
    }

    #[test]
    fn the_firmwares_start_pwm_is_what_is_recorded_not_the_duty_cfuc_was_driving() {
        let sim = Guardian::new();
        let cpu = cpu();
        sim.set(itecurve::BLOCK[2] + 3, 0x33); // the firmware's own start PWM
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 80.0)); // the same register now holds the manual duty, 204
        assert_eq!(sim.get(FAN_PWM_EXT_REG[2]), 204);
        let r = keep(&mut c, &[(2, curve_input(&CURVE, &cpu))]);
        let changes = r[0].1.clone().expect("kept");
        let start_pwm = changes.iter().find(|c| c.address == (itecurve::BLOCK[2] + 3) as u16).expect("the start pwm changed");
        assert_eq!(start_pwm.original, 0x33, "what the firmware had, not 204");
        assert!(c.undo_kept(&changes));
        let mut expected = FIRMWARE_BLOCK;
        expected[3] = 0x33;
        assert_eq!(sim.block(2), expected);
    }

    #[test]
    fn a_register_changed_since_is_not_taken_back() {
        let sim = Guardian::new();
        let cpu = cpu();
        let mut c = quick(&sim);
        assert!(c.set_duty(0, 30.0));
        let changes = keep(&mut c, &[(0, curve_input(&CURVE, &cpu))])[0].1.clone().unwrap();
        // The firmware starts over and writes its own start temperature again.
        let b = itecurve::BLOCK[0];
        sim.set(b + 1, 0x2A);
        assert!(c.undo_kept(&changes));
        assert_eq!(sim.get(b + 1), 0x2A, "not CFUC's to overwrite");
        assert_eq!(sim.get(b + 2), FIRMWARE_BLOCK[2], "the ones still holding CFUC's value go back");
    }

    #[test]
    fn a_chip_that_drops_the_curve_values_is_caught_and_not_tried_again() {
        let sim = Guardian::new();
        sim.behaviour.set(Behaviour::IgnoresBlock);
        let cpu = cpu();
        let mut c = quick(&sim);
        assert!(c.set_duty(0, 30.0));
        assert!(c.set_duty(2, 30.0));
        let r = keep(&mut c, &[(0, curve_input(&CURVE, &cpu))]);
        let err = r[0].1.clone().err().expect("refused");
        assert!(err.contains("nothing was kept"), "{err}");
        assert!(!sim.automatic(0), "never switched to a curve it does not hold");
        assert!(c.is_controlled(0));
        assert!(c.refused);
        assert_eq!(sim.get(FAN_PWM_EXT_REG[0]), 77, "the duty CFUC had set is back");
        let before = sim.writes.borrow().len();
        let r = keep(&mut c, &[(2, curve_input(&CURVE, &cpu))]);
        assert!(r[0].1.is_err());
        assert_eq!(sim.writes.borrow().len(), before, "no second attempt");
        // Handing everything back still works.
        c.restore_all();
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[0]), 0x90);
        assert_eq!(sim.block(0), FIRMWARE_BLOCK);
    }

    #[test]
    fn a_slope_read_at_half_value_still_never_leaves_the_fan_slower_than_the_curve() {
        for behaviour in [Behaviour::Follows, Behaviour::HalfSlope, Behaviour::DoubleSlope] {
            let sim = Guardian::new();
            sim.behaviour.set(behaviour);
            let cpu = cpu();
            let mut c = quick(&sim);
            assert!(c.set_duty(2, 30.0));
            let r = keep(&mut c, &[(2, curve_input(&CURVE, &cpu))]);
            assert!(r[0].1.is_ok(), "{behaviour:?}: {r:?}");
            // CFUC's curve with the input reading 36 C against the processor's 48: moved down by 10 + 5.
            let shifted: Vec<[f32; 2]> = CURVE.iter().map(|p| [p[0] - 15.0, p[1]]).collect();
            for (t, d) in smartfan::reduce_curve(&shifted, 20.0) {
                sim.at_input_temp(2, t as i8);
                assert!(sim.output(2) >= d, "{behaviour:?}: at {t} C the chip drives {} but the curve asks {d}", sim.output(2));
            }
        }
    }

    #[test]
    fn a_chip_that_turns_the_fan_off_below_the_start_gets_a_ramp_that_is_already_running() {
        let sim = Guardian::new();
        sim.behaviour.set(Behaviour::StopsBelowStart);
        let cpu = cpu();
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 30.0));
        assert!(c.set_duty(0, 30.0));
        let changes = keep(&mut c, &[(2, curve_input(&LATE, &cpu))])[0].1.clone().expect("the low ramp passes");
        assert!(!changes.is_empty());
        assert_eq!(c.low_start, Some(true));
        assert!(sim.get(itecurve::BLOCK[2] + 1) <= 26, "starts under where the input reads (36 C): {}", sim.get(itecurve::BLOCK[2] + 1));
        assert!(sim.output(2) >= 77, "the fan is on at idle: {}", sim.output(2));
        // The next fan goes straight to the low ramp: one write of its start temperature.
        let before = sim.writes.borrow().len();
        assert!(keep(&mut c, &[(0, curve_input(&LATE, &cpu))])[0].1.is_ok());
        let starts = sim.writes.borrow()[before..].iter().filter(|(r, _)| *r == itecurve::BLOCK[0] + 1).count();
        assert_eq!(starts, 1, "one attempt");
    }

    #[test]
    fn a_chip_that_holds_the_start_duty_below_the_start_keeps_the_quiet_ramp() {
        let sim = Guardian::new();
        let cpu = cpu();
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 30.0));
        assert!(keep(&mut c, &[(2, curve_input(&LATE, &cpu))])[0].1.is_ok());
        assert_eq!(c.low_start, Some(false));
        assert!(sim.get(itecurve::BLOCK[2] + 1) > 36, "starts above where the input reads: {}", sim.get(itecurve::BLOCK[2] + 1));
        assert_eq!(sim.output(2), 77, "30 % at idle");
    }

    #[test]
    fn a_fixed_speed_is_kept_as_a_flat_line() {
        let sim = Guardian::new();
        let cpu = cpu();
        let mut c = quick(&sim);
        assert!(c.set_duty(1, 20.0));
        let input = FanInput { mode: FanMode::Fixed, fixed: 60.0, curve: &[], sources: &cpu, floor: 20.0 };
        assert!(keep(&mut c, &[(1, input)])[0].1.is_ok());
        let b = sim.block(1);
        assert_eq!((b[1], b[3], b[4]), (0, 153, 0));
        assert_eq!(sim.output(1), 153);
        assert_eq!(sim.get(FAN_PWM_CTRL_REG[1]) & !AUTOMATIC, 0, "the firmware's input 0 stays");
    }

    #[test]
    fn what_cannot_be_kept_is_left_alone_without_a_single_curve_write() {
        let sim = Guardian::new();
        let mut c = quick(&sim);
        assert!(c.set_duty(0, 30.0));
        sim.writes.borrow_mut().clear();
        let card = vec!["gpu0".to_string()];
        let cpu = cpu();
        let auto = FanInput { mode: FanMode::Auto, fixed: 0.0, curve: &CURVE, sources: &card, floor: 0.0 };
        let r = keep(
            &mut c,
            &[
                (0, curve_input(&CURVE, &card)), // a card-only curve
                (0, auto),                       // left to the BIOS
                (1, curve_input(&CURVE, &cpu)),  // not under CFUC's control
                (5, curve_input(&CURVE, &cpu)),  // no such fan
            ],
        );
        assert_eq!(r.len(), 4);
        assert!(r.iter().all(|(_, res)| res.is_err()), "{r:?}");
        assert!(!sim.wrote_block());
        assert!(!c.refused, "none of this says anything about the chip");
    }

    #[test]
    fn a_header_the_bios_runs_without_pwm_is_not_changed() {
        let sim = Guardian::new();
        sim.set(FAN_MAIN_CTRL_REG, 0b101); // fan 2 is in on/off mode
        let mut c = quick(&sim);
        assert!(c.set_duty(1, 30.0));
        sim.writes.borrow_mut().clear();
        let cpu = cpu();
        let err = keep(&mut c, &[(1, curve_input(&CURVE, &cpu))])[0].1.clone().err().unwrap();
        assert!(err.contains("mode"), "{err}");
        assert!(!sim.wrote_block());
    }

    #[test]
    fn an_input_that_reads_nothing_usable_is_not_trusted_with_a_curve() {
        let sim = Guardian::new();
        sim.at_input_temp(2, 0); // not connected
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 30.0));
        sim.writes.borrow_mut().clear();
        let cpu = cpu();
        assert!(keep(&mut c, &[(2, curve_input(&CURVE, &cpu))])[0].1.is_err());
        assert!(!sim.wrote_block());
    }

    #[test]
    fn a_fan_whose_speed_cannot_be_read_is_not_kept() {
        let sim = Guardian::new();
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 30.0));
        sim.no_tach.set(true);
        sim.writes.borrow_mut().clear();
        let cpu = cpu();
        let err = keep(&mut c, &[(2, curve_input(&CURVE, &cpu))])[0].1.clone().err().unwrap();
        assert!(err.contains("speed"), "{err}");
        assert!(!sim.wrote_block());
    }

    #[test]
    fn a_chip_that_stops_answering_leaves_the_fan_with_cfuc() {
        let sim = Guardian::new();
        let mut c = quick(&sim);
        assert!(c.set_duty(2, 30.0));
        sim.set(VENDOR_ID_REGISTER, 0x00);
        sim.writes.borrow_mut().clear();
        let cpu = cpu();
        assert!(keep(&mut c, &[(2, curve_input(&CURVE, &cpu))])[0].1.is_err());
        assert!(c.is_controlled(2));
        assert!(!sim.wrote_block());
    }

    #[test]
    fn the_older_temperature_bits_are_used_where_the_chip_has_them() {
        // IT8628E: the input is in bits 0..=1 of the control register.
        let sim = Guardian::new();
        sim.set(FAN_PWM_CTRL_REG[2], 0x80 | 2);
        let mut c = Ite87xx::new(&sim, spec(0x8628).unwrap());
        c.timing = Timing { poll: Duration::ZERO, wait: Duration::ZERO };
        c.allow_experimental(true);
        assert!(c.set_duty(2, 30.0));
        sim.writes.borrow_mut().clear();
        let cpu = cpu();
        let _ = keep(&mut c, &[(2, curve_input(&CURVE, &cpu))]);
        let written: Vec<u8> = sim.writes.borrow().iter().filter(|(r, _)| *r == FAN_PWM_CTRL_REG[2]).map(|w| w.1).collect();
        assert!(written.iter().any(|v| v & AUTOMATIC != 0 && v & 0x03 == 2), "{written:?}");
        assert!(written.iter().all(|v| v & 0x38 == 0), "the other bits are left as the firmware had them: {written:?}");
    }
}