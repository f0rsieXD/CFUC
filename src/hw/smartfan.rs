// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! The chip's own fan curve ("SmartFan IV" on Nuvoton NCT679x).
//!
//! A software curve only exists while CFUC runs. The Super I/O chip that owns
//! the motherboard's fan headers can run a four-point curve by itself, which
//! keeps working after CFUC has quit. This module holds the register layout
//! (the same one the Linux `nct6775` driver uses, see NOTICE.md), reads what the
//! firmware has set, and plans the writes that replace it, always in an order
//! that never leaves a fan without a safe curve.

/// Temperature/duty points per fan.
pub const POINTS: usize = 4;

/// Register offsets inside a fan's block (`base` is 0x100, 0x200, 0x300, 0x800,
/// 0x900, 0xA00 or 0xB00 for fan 1 to 7).
pub mod off {
    /// Bits 0..=4: temperature source. Bit 7: the fan may stop.
    pub const SOURCE: u16 = 0x00;
    /// Bits 4..=6: control mode (0 manual, 4 = SmartFan IV). Bits 0..=2: tolerance.
    pub const MODE: u16 = 0x02;
    pub const STEP_UP: u16 = 0x03;
    pub const STEP_DOWN: u16 = 0x04;
    pub const STOP_OUTPUT: u16 = 0x05;
    pub const START_OUTPUT: u16 = 0x06;
    pub const STOP_TIME: u16 = 0x07;
    pub const PWM: u16 = 0x09;
    pub const POINT_TEMP: u16 = 0x21;
    pub const POINT_PWM: u16 = 0x27;
    pub const CRIT_TEMP: u16 = 0x35;
    pub const CRIT_PWM_ENABLE: u16 = 0x36;
    pub const CRIT_PWM: u16 = 0x37;
    pub const CRIT_TOLERANCE: u16 = 0x38;
}

pub const MODE_SHIFT: u8 = 4;
pub const MODE_MASK: u8 = 0x70;
pub const MODE_SMARTFAN_IV: u8 = 4;
pub const SOURCE_MASK: u8 = 0x1F;
pub const SOURCE_CAN_STOP: u8 = 0x80;

/// Byte access to the chip's registers (16-bit addresses: bank in the high byte).
pub trait Regs {
    fn get(&mut self, address: u16) -> Option<u8>;
    fn set(&mut self, address: u16, value: u8) -> bool;
}

/// Everything the firmware (or CFUC) has programmed for one fan's own logic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Native {
    pub mode: u8,
    pub source: u8,
    pub step_up: u8,
    pub step_down: u8,
    pub stop_output: u8,
    pub start_output: u8,
    pub stop_time: u8,
    pub pwm: u8,
    /// (temperature in degrees, duty 0..=255)
    pub points: [(u8, u8); POINTS],
    pub crit_temp: u8,
    pub crit_pwm_enable: u8,
    pub crit_pwm: u8,
    pub crit_tolerance: u8,
    /// What the chip currently reads on source, whole degrees, when the
    /// register for that input is known.
    pub source_temp: Option<i8>,
}

impl Native {
    pub fn control_mode(&self) -> u8 {
        (self.mode & MODE_MASK) >> MODE_SHIFT
    }

    pub fn source_id(&self) -> u8 {
        self.source & SOURCE_MASK
    }

    pub fn can_stop(&self) -> bool {
        self.source & SOURCE_CAN_STOP != 0
    }
}

/// Reads one fan's block. `None` if any register would not read.
pub fn read_fan(regs: &mut dyn Regs, base: u16) -> Option<Native> {
    let source = regs.get(base + off::SOURCE)?;
    let source_temp = source_temperature_register(source & SOURCE_MASK).and_then(|a| regs.get(a)).map(|v| v as i8);
    let mut r = |o: u16| regs.get(base + o);
    let mut points = [(0u8, 0u8); POINTS];
    for (i, p) in points.iter_mut().enumerate() {
        *p = (r(off::POINT_TEMP + i as u16)?, r(off::POINT_PWM + i as u16)?);
    }
    Some(Native {
        mode: r(off::MODE)?,
        source: r(off::SOURCE)?,
        step_up: r(off::STEP_UP)?,
        step_down: r(off::STEP_DOWN)?,
        stop_output: r(off::STOP_OUTPUT)?,
        start_output: r(off::START_OUTPUT)?,
        stop_time: r(off::STOP_TIME)?,
        pwm: r(off::PWM)?,
        points,
        crit_temp: r(off::CRIT_TEMP)?,
        crit_pwm_enable: r(off::CRIT_PWM_ENABLE)?,
        crit_pwm: r(off::CRIT_PWM)?,
        crit_tolerance: r(off::CRIT_TOLERANCE)?,
        source_temp,
    })
}

/// Where the NCT6798/NCT6799 keeps the current reading of each temperature
/// input, whole degrees (the Linux driver's REG_TEMP_ALTERNATE, indexed by
/// input number minus one). Inputs with no entry have no such register.
const SOURCE_TEMP_REG: [u16; 29] = [
    0x490, 0x491, 0x492, 0x493, 0x494, 0x495, 0x496, 0, //
    0, 0, 0, 0, 0x4A2, 0, 0, 0, //
    0, 0x400, 0x401, 0x402, 0x404, 0x405, 0x406, 0x407, //
    0x408, 0x419, 0x41A, 0x4F4, 0x4F5,
];

pub fn source_temperature_register(source: u8) -> Option<u16> {
    let r = *SOURCE_TEMP_REG.get((source as usize).checked_sub(1)?)?;
    (r != 0).then_some(r)
}

/// One line of text for the diagnostics tool.
pub fn describe(n: &Native) -> String {
    let pts: Vec<String> = n.points.iter().map(|(t, p)| format!("{t}C->{:.0}%", *p as f32 / 2.55)).collect();
    format!(
        "mode 0x{:02X} (control {}) | source {} {}{}| points {} | critical {}C {} {:.0}% | step up/down {}/{} | stop out {} start out {} stop time {} | manual pwm {}",
        n.mode,
        n.control_mode(),
        n.source_id(),
        n.source_temp.map_or(String::new(), |t| format!("reads {t}C ")),
        if n.can_stop() { "(may stop) " } else { "" },
        pts.join(" "),
        n.crit_temp,
        if n.crit_pwm_enable & 1 != 0 { "enabled" } else { "disabled" },
        n.crit_pwm as f32 / 2.55,
        n.step_up,
        n.step_down,
        n.stop_output,
        n.start_output,
        n.stop_time,
        n.pwm
    )
}

// ---------------------------------------------------------------------------
// Turning a CFUC fan setup into the chip's four points
// ---------------------------------------------------------------------------

use crate::config::FanMode;
use serde::{Deserialize, Serialize};

/// Temperature sources that are the processor's: PECI/TSI and the SMBus readings.
const CPU_SOURCES: [u8; 5] = [28, 8, 16, 17, 29];

/// The chip number of a board sensor, from the key CFUC publishes it under.
fn board_source(key: &str) -> Option<u8> {
    Some(match key {
        "systin" => 1,
        "cputin" => 2,
        "auxtin0" => 3,
        "auxtin1" => 4,
        "auxtin2" => 5,
        "auxtin3" => 6,
        "auxtin4" => 7,
        "tsi" => 8,
        "tsensor" => 10,
        _ => return None,
    })
}

/// Which of the chip's own temperature inputs can stand in for what a curve
/// listens to. The chip follows exactly one input and cannot see the graphics
/// card at all, so a curve that follows the CPU (alone or together with the
/// card) uses the processor's input, a curve that follows a board sensor uses
/// that sensor, and a curve that follows only the card cannot be kept.
/// `own` is the input the firmware set for this header, `all` the ones it set
/// for every header: the firmware's idea of "the CPU" is reused instead of
/// guessing which input that is on this board.
pub fn pick_source(sources: &[String], own: u8, all: &[u8]) -> Option<u8> {
    if sources.iter().any(|s| s == "cpu") {
        if CPU_SOURCES.contains(&own) {
            return Some(own);
        }
        return CPU_SOURCES.iter().copied().find(|c| all.contains(c));
    }
    sources.iter().find_map(|s| s.strip_prefix("mb:").and_then(board_source))
}

/// What goes into the chip for one fan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub source: u8,
    pub points: [(u8, u8); POINTS],
    /// At or above this temperature the fan runs at full speed regardless of the curve.
    pub crit_temp: u8,
}

fn pct_to_duty(p: f32) -> u8 {
    (p.clamp(0.0, 100.0) * 2.55).round() as u8
}

/// Brings a cleaned curve (temperatures rising, at least one point) to exactly
/// `n` points: too few and the widest gap is split (a single point becomes a
/// flat line); too many and the interior point that sits closest to the line
/// through its neighbours is dropped, so the ends stay and the bends that matter
/// least go first.
pub fn fit_count(mut clean: Vec<(f32, f32)>, n: usize) -> Vec<(f32, f32)> {
    while clean.len() < n {
        if clean.len() == 1 {
            let (t, d) = clean[0];
            clean = vec![(t - 20.0, d), (t, d), (t + 20.0, d)];
            continue;
        }
        let (i, _) = clean.windows(2).enumerate().max_by(|a, b| (a.1[1].0 - a.1[0].0).total_cmp(&(b.1[1].0 - b.1[0].0))).unwrap();
        let mid = ((clean[i].0 + clean[i + 1].0) / 2.0, (clean[i].1 + clean[i + 1].1) / 2.0);
        clean.insert(i + 1, mid);
    }
    while clean.len() > n.max(2) {
        let mut best = (1, f32::MAX);
        for i in 1..clean.len() - 1 {
            let (a, b, c) = (clean[i - 1], clean[i], clean[i + 1]);
            let line = a.1 + (c.1 - a.1) * (b.0 - a.0) / (c.0 - a.0);
            let off = (b.1 - line).abs();
            if off < best.1 {
                best = (i, off);
            }
        }
        clean.remove(best.0);
    }
    clean
}

/// Reduces a curve of any length to the chip's four points: the ends stay, and
/// the points that bend the line least are dropped first. Duty never falls
/// below `floor` (the fan's stall threshold) and never decreases with
/// temperature, which the chip requires.
pub fn reduce_curve(curve: &[[f32; 2]], floor: f32) -> [(u8, u8); POINTS] {
    let floor = floor.clamp(0.0, 100.0);
    let mut pts: Vec<(f32, f32)> =
        curve.iter().filter(|p| p[0].is_finite() && p[1].is_finite()).map(|p| (p[0].clamp(0.0, 120.0), p[1].clamp(floor, 100.0))).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // One duty per temperature, rising with it.
    let mut clean: Vec<(f32, f32)> = Vec::new();
    for (t, d) in pts {
        match clean.last_mut() {
            Some(last) if (last.0 - t).abs() < 0.5 => last.1 = last.1.max(d),
            _ => clean.push((t, d)),
        }
    }
    let mut peak = floor;
    for p in &mut clean {
        peak = peak.max(p.1);
        p.1 = peak;
    }
    if clean.is_empty() {
        clean.push((50.0, 100.0));
    }
    let clean = fit_count(clean, POINTS);
    // Whole degrees, strictly rising, inside what the chip stores.
    let mut temps: Vec<i32> = clean.iter().map(|p| p.0.round() as i32).collect();
    for i in 1..POINTS {
        temps[i] = temps[i].max(temps[i - 1] + 1);
    }
    let over = temps[POINTS - 1] - 120;
    if over > 0 {
        temps.iter_mut().for_each(|t| *t -= over);
    }
    let mut out = [(0u8, 0u8); POINTS];
    let mut duty = pct_to_duty(floor);
    for i in 0..POINTS {
        duty = duty.max(pct_to_duty(clean[i].1));
        out[i] = (temps[i].clamp(0, 120) as u8, duty);
    }
    out
}

/// A fixed speed, as a flat line with the critical point as its safety net.
pub fn flat_curve(duty: f32, floor: f32) -> [(u8, u8); POINTS] {
    let d = pct_to_duty(duty.max(floor));
    [(30, d), (50, d), (70, d), (90, d)]
}

/// The setup of one fan, in the terms CFUC keeps it.
pub struct FanInput<'a> {
    pub mode: FanMode,
    pub fixed: f32,
    pub curve: &'a [[f32; 2]],
    pub sources: &'a [String],
    /// The lowest duty the fan is known to keep spinning at.
    pub floor: f32,
}

/// Where the critical point sits: full speed from here on, whatever the curve
/// says. It stands in for CFUC's own thermal-limit rail, which cannot run once
/// CFUC is closed: ten degrees under the processor's limit for a processor
/// input, and out of the way (100 C) for board sensors, some of which read
/// high in normal use.
pub fn critical_temp(source: u8, cpu_limit: f32) -> u8 {
    if CPU_SOURCES.contains(&source) {
        (cpu_limit - 10.0).clamp(70.0, 90.0).round() as u8
    } else {
        100
    }
}

/// Whether a fan's temperature sources include one the chip can follow (the
/// processor or a board sensor). A fan that follows only a graphics card
/// cannot be kept. No sources at all means the processor, as everywhere else.
pub fn can_follow(sources: &[String]) -> bool {
    sources.is_empty()
        || sources.iter().any(|s| {
            s == "cpu"
                || s.strip_prefix("mb:").and_then(board_source).is_some()
                // An ITE chip's own inputs ("mb:ite3").
                || s.strip_prefix("mb:ite").is_some_and(|n| n.parse::<u8>().is_ok())
        })
}

/// What a chip that plans for itself needs to know about the machine at the
/// moment CFUC closes.
pub struct KeepContext {
    /// The processor's thermal limit, degrees.
    pub cpu_limit: f32,
    /// The processor temperature as CFUC reads it.
    pub cpu_temp: Option<f32>,
}

/// What the plan needs to know about the machine at the moment CFUC closes.
pub struct Machine<'a> {
    /// The input the firmware chose for this header, and for every header.
    pub own_source: u8,
    pub all_sources: &'a [u8],
    /// The processor's thermal limit, degrees.
    pub cpu_limit: f32,
    /// The processor temperature as CFUC reads it, and what the chip reads on
    /// each of its inputs right now (indexed by input number).
    pub cpu_temp: Option<f32>,
    pub chip_temps: &'a [Option<i8>; 32],
}

/// The most the curve is moved down to match the chip's own processor reading.
pub const MAX_CPU_GAP: f32 = 10.0;

/// The chip reads the processor temperature from its own input, which on the
/// tested board sits several degrees below the figure CFUC works with. The
/// difference seen right now is taken off the curve's temperatures, so that
/// the chip reacts at the temperature CFUC would have. Only ever downwards
/// (never a slower fan than the curve asks for) and by at most
/// [`MAX_CPU_GAP`]; zero when either reading is missing.
pub fn cpu_gap(m: &Machine, source: u8) -> f32 {
    if !CPU_SOURCES.contains(&source) {
        return 0.0;
    }
    let chip = m.chip_temps.get(source as usize).copied().flatten().filter(|t| (0..=120).contains(t));
    match (m.cpu_temp.filter(|t| t.is_finite()), chip) {
        (Some(cfuc), Some(chip)) => (cfuc - chip as f32).clamp(0.0, MAX_CPU_GAP).round(),
        _ => 0.0,
    }
}

/// `None` when the fan is not to be driven by the chip: it is left to the
/// firmware, or it follows only the graphics card.
pub fn make_plan(input: &FanInput, m: &Machine) -> Option<Plan> {
    let default = ["cpu".to_string()];
    let sources = if input.sources.is_empty() { &default[..] } else { input.sources };
    let (own, all) = (m.own_source, m.all_sources);
    let source = match input.mode {
        FanMode::Auto => return None,
        // A flat line has no use for a sensor: the input the firmware chose stays.
        FanMode::Fixed => own,
        FanMode::Curve => pick_source(sources, own, all)?,
    };
    if source == 0 || source > SOURCE_MASK {
        return None; // the firmware left this header without a usable input
    }
    let gap = cpu_gap(m, source);
    let points = match input.mode {
        FanMode::Fixed => flat_curve(input.fixed, input.floor),
        _ => {
            let moved: Vec<[f32; 2]> = input.curve.iter().map(|p| [p[0] - gap, p[1]]).collect();
            reduce_curve(&moved, input.floor)
        }
    };
    let crit = critical_temp(source, m.cpu_limit) as f32 - gap;
    Some(Plan { source, points, crit_temp: crit.clamp(40.0, 125.0).round() as u8 })
}

// ---------------------------------------------------------------------------
// Writing it, and taking it back
// ---------------------------------------------------------------------------

/// One register CFUC changed: what the firmware had and what CFUC put there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegChange {
    pub address: u16,
    pub original: u8,
    pub programmed: u8,
}

fn registers_for(base: u16, orig: &Native, orig_mode: u8, plan: &Plan) -> Vec<(u16, u8, u8)> {
    let mut v = Vec::with_capacity(16);
    for (i, (t, d)) in plan.points.iter().enumerate() {
        v.push((base + off::POINT_TEMP + i as u16, orig.points[i].0, *t));
        v.push((base + off::POINT_PWM + i as u16, orig.points[i].1, *d));
    }
    v.push((base + off::CRIT_TEMP, orig.crit_temp, plan.crit_temp));
    v.push((base + off::CRIT_PWM, orig.crit_pwm, 255));
    v.push((base + off::CRIT_PWM_ENABLE, orig.crit_pwm_enable, orig.crit_pwm_enable | 1));
    // The firmware's "may stop" flag stays as it was.
    v.push((base + off::SOURCE, orig.source, (orig.source & SOURCE_CAN_STOP) | (plan.source & SOURCE_MASK)));
    // Last: the switch to the chip's own curve.
    v.push((base + off::MODE, orig_mode, (orig_mode & !MODE_MASK) | (MODE_SMARTFAN_IV << MODE_SHIFT)));
    v
}

/// Programs the chip's curve for the fan whose block starts at `base`.
///
/// The fan must already be under manual control (control mode 0), so none of
/// the point registers matter until the final write flips it to its own curve;
/// `original_mode` is the control mode the firmware had before CFUC took over.
/// On success returns every register that changed; on any failure everything
/// written is put back and nothing is kept.
pub fn program(regs: &mut dyn Regs, base: u16, original_mode: u8, plan: &Plan) -> Result<Vec<RegChange>, String> {
    let orig = read_fan(regs, base).ok_or("the fan chip's registers could not be read")?;
    let wanted = registers_for(base, &orig, original_mode, plan);
    let changes: Vec<RegChange> =
        wanted.iter().filter(|(_, o, p)| o != p).map(|&(address, original, programmed)| RegChange { address, original, programmed }).collect();
    let mut done = Vec::new();
    for (address, original, programmed) in wanted {
        // Registers that already hold the right value are left alone, except
        // the mode, which is what switches the fan over.
        if original == programmed && address != base + off::MODE {
            continue;
        }
        if !regs.set(address, programmed) {
            undo(regs, &done);
            return Err("a register write was refused".into());
        }
        done.push(RegChange { address, original, programmed });
    }
    // Read it all back before trusting it.
    let ok = changes.iter().all(|c| regs.get(c.address) == Some(c.programmed));
    if !ok {
        undo(regs, &done);
        return Err("the chip did not keep the values written to it".into());
    }
    Ok(changes)
}

/// Puts back every register that still holds the value CFUC wrote. A register
/// that has changed since (the firmware re-initialised after a restart, the
/// user changed it) is not CFUC's to overwrite. Returns false if a write failed.
pub fn undo(regs: &mut dyn Regs, changes: &[RegChange]) -> bool {
    let mut all = true;
    // Back to front: the switch over to the chip's curve is undone first.
    for c in changes.iter().rev() {
        match regs.get(c.address) {
            Some(now) if now == c.programmed && now != c.original => all &= regs.set(c.address, c.original),
            Some(_) => {}
            None => all = false,
        }
    }
    all
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A register file that behaves like the chip: values stay as written.
    #[derive(Default)]
    struct Sim {
        regs: HashMap<u16, u8>,
        /// Writes to these addresses are refused.
        refuse: Vec<u16>,
        /// Writes to these addresses are accepted but silently ignored.
        ignore: Vec<u16>,
        writes: Vec<(u16, u8)>,
    }

    impl Regs for Sim {
        fn get(&mut self, a: u16) -> Option<u8> {
            Some(*self.regs.get(&a).unwrap_or(&0))
        }
        fn set(&mut self, a: u16, v: u8) -> bool {
            if self.refuse.contains(&a) {
                return false;
            }
            self.writes.push((a, v));
            if !self.ignore.contains(&a) {
                self.regs.insert(a, v);
            }
            true
        }
    }

    const BASE: u16 = 0x200;

    /// A header the way a firmware leaves it: its own curve, following source 28.
    fn firmware(sim: &mut Sim) {
        let set = |sim: &mut Sim, o: u16, v: u8| {
            sim.regs.insert(BASE + o, v);
        };
        set(sim, off::SOURCE, 28);
        set(sim, off::MODE, 0x40);
        set(sim, off::STEP_UP, 3);
        set(sim, off::STEP_DOWN, 4);
        set(sim, off::STOP_OUTPUT, 1);
        set(sim, off::START_OUTPUT, 1);
        set(sim, off::STOP_TIME, 60);
        set(sim, off::CRIT_TEMP, 125);
        set(sim, off::CRIT_PWM, 255);
        set(sim, off::CRIT_PWM_ENABLE, 1);
        for (i, (t, d)) in [(20u8, 51u8), (45, 102), (65, 179), (70, 255)].into_iter().enumerate() {
            set(sim, off::POINT_TEMP + i as u16, t);
            set(sim, off::POINT_PWM + i as u16, d);
        }
    }

    fn plan() -> Plan {
        Plan { source: 28, points: [(30, 80), (50, 120), (70, 200), (85, 255)], crit_temp: 85 }
    }

    /// What CFUC sees while it drives the header: manual mode.
    fn under_cfuc_control(sim: &mut Sim) {
        sim.regs.insert(BASE + off::MODE, 0x00);
    }

    #[test]
    fn a_curve_of_any_length_becomes_four_rising_points() {
        // The default curve already has four.
        let four = reduce_curve(&[[45.0, 30.0], [60.0, 45.0], [75.0, 75.0], [85.0, 100.0]], 20.0);
        assert_eq!(four, [(45, 77), (60, 115), (75, 191), (85, 255)]);

        // Seven points: the ends stay, the ones that bend the line least go first.
        let seven = [[30.0, 20.0], [40.0, 25.0], [50.0, 30.0], [60.0, 40.0], [70.0, 60.0], [80.0, 80.0], [90.0, 100.0]];
        let r = reduce_curve(&seven, 20.0);
        // 40, 70 and 80 sit on straight stretches, so they go; the two bends
        // (50 and 60) and both ends stay.
        assert_eq!(r, [(30, 51), (50, 77), (60, 102), (90, 255)]);

        // Never decreasing, never below the floor.
        for w in r.windows(2) {
            assert!(w[0].0 < w[1].0 && w[0].1 <= w[1].1, "{r:?}");
        }
        assert!(r.iter().all(|p| p.1 as f32 >= 20.0 * 2.55 - 1.0));
    }

    #[test]
    fn short_or_odd_curves_still_make_a_valid_curve() {
        for curve in [
            vec![],
            vec![[50.0, 40.0]],
            vec![[50.0, 40.0], [50.0, 90.0]],
            vec![[70.0, 100.0], [30.0, 20.0]],
            vec![[f32::NAN, 10.0], [200.0, 500.0], [-40.0, -3.0]],
        ] {
            let r = reduce_curve(&curve, 25.0);
            for w in r.windows(2) {
                assert!(w[0].0 < w[1].0 && w[0].1 <= w[1].1, "{curve:?} -> {r:?}");
            }
            assert!(r.iter().all(|p| p.0 <= 120 && p.1 >= (25.0f32 * 2.55).round() as u8), "{curve:?} -> {r:?}");
        }
        // The floor wins over a curve that dips under it.
        assert_eq!(reduce_curve(&[[40.0, 5.0], [60.0, 50.0], [80.0, 100.0]], 30.0)[0].1, (30.0f32 * 2.55).round() as u8);
        // A fan that may stop keeps its zero.
        assert_eq!(reduce_curve(&[[40.0, 0.0], [60.0, 50.0], [80.0, 100.0]], 0.0)[0].1, 0);
    }

    #[test]
    fn a_fixed_speed_is_a_flat_line() {
        assert_eq!(flat_curve(60.0, 20.0), [(30, 153), (50, 153), (70, 153), (90, 153)]);
        assert_eq!(flat_curve(10.0, 25.0)[0].1, (25.0f32 * 2.55).round() as u8, "the floor still applies");
    }

    #[test]
    fn the_chip_follows_the_cpu_or_a_board_sensor_never_the_card() {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The firmware's own idea of the CPU is kept.
        assert_eq!(pick_source(&s(&["cpu"]), 28, &[28, 28]), Some(28));
        // A header the firmware tied to a board sensor borrows the CPU input another header uses.
        assert_eq!(pick_source(&s(&["cpu"]), 1, &[1, 8, 1]), Some(8));
        // No header follows a processor input: nothing to borrow, so nothing is kept.
        assert_eq!(pick_source(&s(&["cpu"]), 1, &[1, 2]), None);
        // Card and CPU together: the CPU half is what survives.
        assert_eq!(pick_source(&s(&["gpu0", "cpu"]), 28, &[28]), Some(28));
        // Only the card: cannot be kept.
        assert_eq!(pick_source(&s(&["gpu0"]), 28, &[28]), None);
        assert!(!can_follow(&s(&["gpu0"])));
        assert!(can_follow(&s(&["gpu0", "cpu"])));
        assert!(can_follow(&[]));
        // Board sensors map to the chip's own numbers.
        assert_eq!(pick_source(&s(&["mb:systin"]), 28, &[28]), Some(1));
        assert_eq!(pick_source(&s(&["mb:tsensor"]), 28, &[28]), Some(10));
        assert_eq!(pick_source(&s(&["mb:nonsense"]), 28, &[28]), None);
    }

    const NO_TEMPS: [Option<i8>; 32] = [None; 32];

    fn machine<'a>(own: u8, all: &'a [u8], cpu_temp: Option<f32>, chip: &'a [Option<i8>; 32]) -> Machine<'a> {
        Machine { own_source: own, all_sources: all, cpu_limit: 95.0, cpu_temp, chip_temps: chip }
    }

    #[test]
    fn plans_follow_the_fans_mode() {
        let curve = [[40.0f32, 30.0], [60.0, 50.0], [80.0, 100.0]];
        let sources = vec!["cpu".to_string()];
        let mut input = FanInput { mode: FanMode::Curve, fixed: 50.0, curve: &curve, sources: &sources, floor: 20.0 };

        let p = make_plan(&input, &machine(28, &[28], None, &NO_TEMPS)).unwrap();
        assert_eq!(p.source, 28);
        assert_eq!(p.crit_temp, 85, "ten under the processor's limit");
        assert_eq!(p.points[0].0, 40, "no reading to compare with: the curve is kept as it is");

        input.mode = FanMode::Auto;
        assert!(make_plan(&input, &machine(28, &[28], None, &NO_TEMPS)).is_none(), "a fan left to the firmware stays there");

        input.mode = FanMode::Fixed;
        let p = make_plan(&input, &machine(8, &[8], None, &NO_TEMPS)).unwrap();
        assert_eq!((p.source, p.points[0].1, p.points[3].1), (8, 128, 128));

        // Board sensors: the critical point stays out of the way.
        let mb = vec!["mb:systin".to_string()];
        input.mode = FanMode::Curve;
        input.sources = &mb;
        let p = make_plan(&input, &machine(28, &[28], None, &NO_TEMPS)).unwrap();
        assert_eq!((p.source, p.crit_temp), (1, 100));

        // A header the firmware left without an input cannot be driven.
        input.mode = FanMode::Fixed;
        assert!(make_plan(&input, &machine(0, &[0], None, &NO_TEMPS)).is_none());
    }

    #[test]
    fn the_curve_is_moved_down_by_what_the_chip_reads_lower() {
        let curve = [[40.0f32, 30.0], [60.0, 50.0], [80.0, 100.0], [90.0, 100.0]];
        let sources = vec!["cpu".to_string()];
        let input = FanInput { mode: FanMode::Curve, fixed: 50.0, curve: &curve, sources: &sources, floor: 20.0 };
        let mut chip = NO_TEMPS;
        chip[28] = Some(42);

        // CFUC reads 50, the chip 42: eight degrees lower, so every point (and the critical one) moves down eight.
        let p = make_plan(&input, &machine(28, &[28], Some(50.0), &chip)).unwrap();
        assert_eq!(p.points.map(|x| x.0), [32, 52, 72, 82]);
        assert_eq!(p.crit_temp, 77);
        // The duty at each point is untouched.
        assert_eq!(p.points.map(|x| x.1), [77, 128, 255, 255]);

        // A bigger difference is capped, and a chip that reads higher never moves the curve up.
        let p = make_plan(&input, &machine(28, &[28], Some(70.0), &chip)).unwrap();
        assert_eq!(p.points[0].0, 30);
        let p = make_plan(&input, &machine(28, &[28], Some(40.0), &chip)).unwrap();
        assert_eq!(p.points[0].0, 40);
        assert_eq!(p.crit_temp, 85);

        // Only the processor's input is compared; a board sensor is left alone.
        chip[1] = Some(20);
        let mb = vec!["mb:systin".to_string()];
        let board = FanInput { sources: &mb, ..input };
        let p = make_plan(&board, &machine(28, &[28], Some(60.0), &chip)).unwrap();
        assert_eq!(p.points[0].0, 40);

        // Nonsense readings (a floating input) are not used.
        chip[28] = Some(-128);
        let p = make_plan(&input, &machine(28, &[28], Some(50.0), &chip)).unwrap();
        assert_eq!(p.points[0].0, 40);
        chip[28] = Some(42);
        let p = make_plan(&input, &machine(28, &[28], Some(f32::NAN), &chip)).unwrap();
        assert_eq!(p.points[0].0, 40);
    }

    #[test]
    fn critical_point_tracks_the_processor_limit() {
        assert_eq!(critical_temp(28, 95.0), 85);
        assert_eq!(critical_temp(28, 110.0), 90, "never above 90");
        assert_eq!(critical_temp(28, 70.0), 70, "never below 70");
        assert_eq!(critical_temp(1, 95.0), 100);
    }

    #[test]
    fn programming_writes_the_curve_and_switches_over_last() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        under_cfuc_control(&mut sim);
        let changes = program(&mut sim, BASE, 0x40, &plan()).unwrap();

        let get = |sim: &mut Sim, o: u16| sim.regs[&(BASE + o)];
        assert_eq!(get(&mut sim, off::POINT_TEMP), 30);
        assert_eq!(get(&mut sim, off::POINT_PWM + 3), 255);
        assert_eq!(get(&mut sim, off::CRIT_TEMP), 85);
        assert_eq!(get(&mut sim, off::MODE), 0x40, "back on the chip's own curve");
        assert_eq!(get(&mut sim, off::SOURCE), 28);
        // The firmware's timing and stop settings are untouched.
        assert_eq!(get(&mut sim, off::STEP_UP), 3);
        assert_eq!(get(&mut sim, off::STOP_TIME), 60);
        // The very last write is the switch to the chip's own curve.
        assert_eq!(sim.writes.last(), Some(&(BASE + off::MODE, 0x40)));
        // Everything that changed is on record, with what it was before.
        assert!(changes.contains(&RegChange { address: BASE + off::POINT_TEMP, original: 20, programmed: 30 }));
        assert!(changes.contains(&RegChange { address: BASE + off::CRIT_TEMP, original: 125, programmed: 85 }));
        assert!(changes.iter().all(|c| c.original != c.programmed));
    }

    #[test]
    fn a_header_the_firmware_ran_manually_is_switched_to_the_curve() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        // The firmware had it fixed at a speed (mode 0), may-stop flag set.
        sim.regs.insert(BASE + off::SOURCE, 28 | SOURCE_CAN_STOP);
        under_cfuc_control(&mut sim);
        let changes = program(&mut sim, BASE, 0x00, &plan()).unwrap();
        assert_eq!(sim.regs[&(BASE + off::MODE)], 0x40);
        assert_eq!(sim.regs[&(BASE + off::SOURCE)], 28 | SOURCE_CAN_STOP, "the may-stop flag is the firmware's");
        let mode = changes.iter().find(|c| c.address == BASE + off::MODE).unwrap();
        assert_eq!((mode.original, mode.programmed), (0x00, 0x40));

        assert!(undo(&mut sim, &changes));
        assert_eq!(sim.regs[&(BASE + off::MODE)], 0x00, "back to what the firmware had");
    }

    #[test]
    fn undoing_gives_back_the_firmwares_curve_exactly() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        let before = sim.regs.clone();
        under_cfuc_control(&mut sim);
        let changes = program(&mut sim, BASE, 0x40, &plan()).unwrap();
        assert_ne!(sim.regs, before);
        assert!(undo(&mut sim, &changes));
        assert_eq!(sim.regs, before);
        // Undoing twice does nothing more.
        sim.writes.clear();
        assert!(undo(&mut sim, &changes));
        assert!(sim.writes.is_empty());
    }

    #[test]
    fn a_register_changed_since_is_not_ours_to_overwrite() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        under_cfuc_control(&mut sim);
        let changes = program(&mut sim, BASE, 0x40, &plan()).unwrap();
        // After a restart the firmware set its own value again; another program set another.
        sim.regs.insert(BASE + off::POINT_TEMP, 22);
        sim.regs.insert(BASE + off::CRIT_TEMP, 99);
        sim.writes.clear();
        assert!(undo(&mut sim, &changes));
        assert_eq!(sim.regs[&(BASE + off::POINT_TEMP)], 22);
        assert_eq!(sim.regs[&(BASE + off::CRIT_TEMP)], 99);
        assert!(!sim.writes.iter().any(|w| w.0 == BASE + off::POINT_TEMP || w.0 == BASE + off::CRIT_TEMP));
    }

    #[test]
    fn a_refused_write_leaves_the_firmwares_curve_in_place() {
        for refused in [off::POINT_TEMP + 2, off::POINT_PWM, off::CRIT_TEMP, off::CRIT_PWM_ENABLE - 1, off::MODE] {
            let mut sim = Sim::default();
            firmware(&mut sim);
            let before = sim.regs.clone();
            under_cfuc_control(&mut sim);
            sim.refuse.push(BASE + refused);
            let mut plan = plan();
            plan.crit_temp = 90; // make every candidate register differ
            assert!(program(&mut sim, BASE, 0x40, &plan).is_err(), "write to {refused:#x} refused");
            // Everything but the manual mode (CFUC still holds the header) is as the firmware left it.
            sim.regs.insert(BASE + off::MODE, before[&(BASE + off::MODE)]);
            assert_eq!(sim.regs, before, "refused write at {refused:#x}");
        }
    }

    #[test]
    fn a_chip_that_does_not_keep_the_values_is_not_trusted() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        let before = sim.regs.clone();
        under_cfuc_control(&mut sim);
        sim.ignore.push(BASE + off::POINT_PWM + 1); // accepts the write, forgets it
        assert!(program(&mut sim, BASE, 0x40, &plan()).is_err());
        sim.regs.insert(BASE + off::MODE, 0x40);
        assert_eq!(sim.regs, before);
    }

    #[test]
    fn nothing_is_written_to_a_header_that_cannot_be_read() {
        struct Dead;
        impl Regs for Dead {
            fn get(&mut self, _: u16) -> Option<u8> {
                None
            }
            fn set(&mut self, _: u16, _: u8) -> bool {
                panic!("wrote to a chip that could not be read");
            }
        }
        assert!(program(&mut Dead, BASE, 0x40, &plan()).is_err());
        assert!(read_fan(&mut Dead, BASE).is_none());
    }

    #[test]
    fn reading_a_header_decodes_the_firmwares_curve() {
        let mut sim = Sim::default();
        firmware(&mut sim);
        let n = read_fan(&mut sim, BASE).unwrap();
        assert_eq!((n.control_mode(), n.source_id(), n.can_stop()), (4, 28, false));
        assert_eq!(n.points, [(20, 51), (45, 102), (65, 179), (70, 255)]);
        assert!(describe(&n).contains("20C->20%"));
    }
}