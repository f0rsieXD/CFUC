// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! The fan curve that ITE chips run by themselves ("Smart Guardian"), as far as
//! it is known, and how a CFUC fan setup is turned into it.
//!
//! **Nobody has run this on a real ITE chip, the author included.** The register
//! layout is the one the Linux `it87` driver uses for the chips it calls "newer
//! auto-PWM" (see NOTICE.md). The driver does not say exactly how the chip turns
//! the numbers into a duty, and the chip does not show the duty it drives (the
//! register that holds a fan's manual duty is the same one that holds its start
//! PWM), so the plan below is built to be wrong on the loud side: see [`SAFETY`].
//!
//! What one fan has (`base` is 0x60, 0x68, 0x70, 0x78, 0xA0 or 0xA8):
//!
//! | register | meaning |
//! |---|---|
//! | `base`     | fan off temperature |
//! | `base`+1   | fan start temperature |
//! | `base`+2   | full speed temperature |
//! | `base`+3   | start PWM, 0..=255 (also the manual duty) |
//! | `base`+4   | slope, bits 0..=6, in 1/8 PWM step per degree |
//! | `base`+5   | bits 0..=4: hysteresis below the off temperature |
//!
//! The chip follows one temperature input (selected in the fan's control
//! register) along a single ramp: the start PWM from the start temperature, a
//! straight line up to full speed, full speed from there. That is much less than
//! the four points of a CFUC curve, so the ramp is picked to lie on or above
//! every point of the curve and as close to it as one line can get.

use super::smartfan::{self, FanInput, POINTS};
use crate::config::FanMode;

/// Registers of fan `index`'s block.
pub const BLOCK: [u8; 6] = [0x60, 0x68, 0x70, 0x78, 0xA0, 0xA8];
pub const OFF: usize = 0;
pub const START: usize = 1;
pub const FULL: usize = 2;
pub const START_PWM: usize = 3;
pub const SLOPE: usize = 4;
pub const HYSTERESIS: usize = 5;
/// The bits of the hysteresis register that hold the hysteresis; the rest are left as found.
pub const HYSTERESIS_MASK: u8 = 0x1F;
pub const SLOPE_MAX: u8 = 127;
/// When the chip is found not to hold the start duty below the start
/// temperature, the ramp is started this many degrees under what its input
/// reads now.
pub const LOW_START_LEAD: i32 = 10;

/// Degrees a curve that follows the processor is moved down on top of what the
/// chip is seen to read below it: the chip's inputs are board sensors, which lag
/// behind the processor more the harder it works.
pub const CPU_MARGIN: f32 = 5.0;

/// How much steeper the slope is made than the unit the Linux driver names
/// (1/8 PWM step per degree) calls for. The chip's own duty cannot be read, so a
/// slope that means half of that on real hardware must still not leave the fan
/// slower than the curve: with the factor, the ramp is at least as fast as the
/// curve under either reading, and twice as fast under the documented one.
pub const SAFETY: u32 = 2;

/// The ramp the chip is given for one fan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Temperature input (0-based, as the control register numbers them).
    pub map: u8,
    /// Below this the fan would stop. Always 0: CFUC's fans never stop through this.
    pub off: u8,
    pub start: u8,
    pub full: u8,
    pub start_pwm: u8,
    pub slope: u8,
}

impl Plan {
    /// What the chip drives at `temp` (whole degrees) if a slope of 8 means
    /// `unit` PWM steps per degree: 1.0 is the documented reading.
    pub fn duty_at(&self, temp: i32, unit: f32) -> u8 {
        if temp >= self.full as i32 {
            return 255;
        }
        if temp <= self.start as i32 {
            return self.start_pwm;
        }
        let rise = (temp - self.start as i32) as f32 * self.slope as f32 / 8.0 * unit;
        (self.start_pwm as f32 + rise).floor().clamp(0.0, 255.0) as u8
    }

    /// The documented reading, [`Plan::duty_at`] with a unit of 1.
    pub fn expected(&self, temp: i32) -> u8 {
        self.duty_at(temp, 1.0)
    }

    /// The six register values, in block order.
    pub fn block(&self, original_hysteresis: u8) -> [u8; 6] {
        [self.off, self.start, self.full, self.start_pwm, self.slope, original_hysteresis & !HYSTERESIS_MASK]
    }
}

/// How the control register numbers the temperature inputs: the bits that hold
/// the input and where they sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapBits {
    pub shift: u8,
    pub mask: u8,
    /// Inputs the chip has; a value at or past this means input 0 (as the Linux driver reads it).
    pub count: u8,
}

impl MapBits {
    pub fn read(&self, control: u8) -> u8 {
        let m = (control >> self.shift) & self.mask;
        if m >= self.count {
            0
        } else {
            m
        }
    }

    /// `control` with the input replaced.
    pub fn write(&self, control: u8, map: u8) -> u8 {
        (control & !(self.mask << self.shift)) | ((map & self.mask) << self.shift)
    }
}

/// The input to follow, and whether it stands in for the processor. The firmware's
/// own choice for the header is used for a curve that follows the processor (the
/// chip cannot see the processor's own sensor; it is the firmware that knows which
/// input is nearest); a curve that follows one of the chip's own inputs
/// ("mb:ite3") gets that one. A curve that follows only the graphics card cannot
/// be kept.
pub fn pick_map(sources: &[String], own: u8, count: u8) -> Option<(u8, bool)> {
    if sources.is_empty() || sources.iter().any(|s| s == "cpu") {
        return Some((own, true));
    }
    sources.iter().find_map(|s| {
        let n: u8 = s.strip_prefix("mb:ite")?.parse().ok()?;
        // Lazily: `n - 1` must not be evaluated for n == 0 (it overflows in debug builds).
        (n >= 1 && n <= count).then(|| (n - 1, false))
    })
}

/// The temperature, in whole degrees, that a curve is moved down by: what the
/// chip reads below the processor right now (at most [`smartfan::MAX_CPU_GAP`]),
/// plus [`CPU_MARGIN`].
pub fn shift(cpu_temp: Option<f32>, chip_temp: Option<i32>) -> f32 {
    let gap = match (cpu_temp.filter(|t| t.is_finite()), chip_temp.filter(|t| (0..=120).contains(t))) {
        (Some(cpu), Some(chip)) => (cpu - chip as f32).clamp(0.0, smartfan::MAX_CPU_GAP).round(),
        _ => 0.0,
    };
    gap + CPU_MARGIN
}

/// The curve as a function: the first duty below the first point, the last one
/// above the last, straight lines between.
fn curve_at(points: &[(u8, u8); POINTS], t: f32) -> f32 {
    if t <= points[0].0 as f32 {
        return points[0].1 as f32;
    }
    for w in points.windows(2) {
        let ((t0, d0), (t1, d1)) = (w[0], w[1]);
        if t <= t1 as f32 {
            return d0 as f32 + (d1 as f32 - d0 as f32) * (t - t0 as f32) / (t1 as f32 - t0 as f32).max(1.0);
        }
    }
    points[POINTS - 1].1 as f32
}

/// The ramp that starts at `start`, holds the curve's duty there, and is at
/// least as fast as every later point asks for (with [`SAFETY`]). `None` if no
/// slope the chip has is steep enough.
fn ramp_from(points: &[(u8, u8); POINTS], start: u8, crit: u8) -> Option<Plan> {
    let start_pwm = curve_at(points, start as f32).ceil() as u32;
    let mut slope = 0u32;
    for &(t, d) in points.iter().filter(|p| p.0 > start) {
        if d as u32 <= start_pwm {
            continue;
        }
        slope = slope.max(((d as u32 - start_pwm) * 8 * SAFETY).div_ceil((t - start) as u32));
    }
    if slope > SLOPE_MAX as u32 {
        return None;
    }
    // Where the line reaches full scale if it were only half as steep as it is
    // read here, so full speed is never later than the chip's own say.
    let reaches = if slope == 0 { crit as u32 } else { start as u32 + ((255 - start_pwm) * 8 * SAFETY).div_ceil(slope) };
    let full = reaches.min(crit as u32).max(start as u32 + 1).min(125) as u8;
    Some(Plan { map: 0, off: 0, start, full, start_pwm: start_pwm.min(255) as u8, slope: slope as u8 })
}

/// How much louder than the curve a plan is, summed over the degrees from 0 to
/// its full speed temperature (counts of 255), with the documented slope unit.
fn excess(points: &[(u8, u8); POINTS], plan: &Plan) -> f32 {
    (0..=plan.full as i32).map(|t| (plan.expected(t) as f32 - curve_at(points, t as f32)).max(0.0)).sum()
}

/// The ramp that follows the curve most closely without ever being below it:
/// every start temperature up to `limit` is tried and the one that is the least
/// louder than the curve wins (the lowest one on a tie, so a flat curve does not
/// depend on how the chip treats temperatures under the start).
fn best_ramp(points: &[(u8, u8); POINTS], crit: u8, limit: u8) -> Option<Plan> {
    let top = limit.min(crit.saturating_sub(1)).min(points[POINTS - 1].0);
    (0..=top)
        .filter_map(|s| ramp_from(points, s, crit))
        .map(|p| (excess(points, &p), p))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

/// What a CFUC fan setup becomes. `own` is the input the firmware set for this
/// header, `count` how many inputs the chip numbers, `chip_temp` what the chip
/// reads on an input right now. `start_at_most` keeps the ramp's start
/// temperature at or below that (used when the chip does not hold the start duty
/// below the start temperature). `None` when the fan is not to be driven by the
/// chip: it is left to the firmware, or it follows only the graphics card.
pub fn make_plan(
    input: &FanInput,
    own: u8,
    count: u8,
    cpu_limit: f32,
    cpu_temp: Option<f32>,
    chip_temp: impl Fn(u8) -> Option<i32>,
    start_at_most: Option<u8>,
) -> Option<Plan> {
    let (map, follows_cpu) = match input.mode {
        FanMode::Auto => return None,
        // A flat line has no use for a sensor: the input the firmware chose stays.
        FanMode::Fixed => (own, false),
        FanMode::Curve => pick_map(input.sources, own, count)?,
    };
    let moved_by = if follows_cpu { shift(cpu_temp, chip_temp(map)) } else { 0.0 };
    // Full speed from here on, whatever the ramp says. It stands in for CFUC's
    // own thermal-limit rail, which cannot run once CFUC is closed. Out of the
    // way (100 C) for a board sensor, which can read high in normal use; for
    // everything else (the processor, and the input the firmware picked for a
    // fixed speed, which may well be one) ten degrees under the limit, moved down
    // like the curve.
    let crit = if input.mode == FanMode::Curve && !follows_cpu {
        100
    } else {
        let guard = shift(cpu_temp, chip_temp(map));
        ((cpu_limit - 10.0).clamp(70.0, 90.0) - guard).clamp(40.0, 125.0).round() as u8
    };
    let plan = match input.mode {
        FanMode::Fixed => {
            // Never anything but the one duty, from the lowest temperature the chip knows.
            let d = smartfan::flat_curve(input.fixed, input.floor)[0].1;
            Plan { map, off: 0, start: 0, full: crit.max(2), start_pwm: d, slope: 0 }
        }
        _ => {
            let curve: Vec<[f32; 2]> = input.curve.iter().map(|p| [p[0] - moved_by, p[1]]).collect();
            let points = smartfan::reduce_curve(&curve, input.floor);
            best_ramp(&points, crit, start_at_most.unwrap_or(u8::MAX))?
        }
    };
    Some(Plan { map, ..plan })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(mode: FanMode, curve: &'a [[f32; 2]], sources: &'a [String]) -> FanInput<'a> {
        FanInput { mode, fixed: 40.0, curve, sources, floor: 20.0 }
    }

    fn cpu() -> Vec<String> {
        vec!["cpu".to_string()]
    }

    #[test]
    fn the_ramp_follows_the_model_and_never_drops_below_the_start_pwm() {
        let p = Plan { map: 0, off: 0, start: 40, full: 80, start_pwm: 60, slope: 40 };
        assert_eq!(p.expected(10), 60, "below the start the start pwm holds");
        assert_eq!(p.expected(40), 60);
        assert_eq!(p.expected(50), 60 + 50); // 10 degrees at 5 steps each
        assert_eq!(p.expected(79) as i32, (60 + 39 * 40 / 8).min(255));
        assert_eq!(p.expected(80), 255);
        assert_eq!(p.expected(110), 255);
        // A chip that reads the slope as half what is documented.
        assert_eq!(p.duty_at(50, 0.5), 60 + 25);
        let steep = Plan { slope: 127, full: 120, ..p };
        assert_eq!(steep.expected(70), 255, "never past full scale");
    }

    #[test]
    fn the_block_leaves_the_unrelated_hysteresis_bits_alone() {
        let p = Plan { map: 2, off: 0, start: 35, full: 90, start_pwm: 51, slope: 24 };
        assert_eq!(p.block(0xE7), [0, 35, 90, 51, 24, 0xE0]);
        assert_eq!(p.block(0x05), [0, 35, 90, 51, 24, 0x00]);
    }

    #[test]
    fn temperature_input_bits() {
        let new = MapBits { shift: 3, mask: 0x07, count: 6 };
        let old = MapBits { shift: 0, mask: 0x03, count: 3 };
        assert_eq!(new.read(0x80 | (4 << 3)), 4);
        assert_eq!(new.read(0x80 | (7 << 3)), 0, "past the last input means the first, as the Linux driver reads it");
        assert_eq!(old.read(0x80 | 2), 2);
        assert_eq!(old.read(0x83), 0);
        assert_eq!(new.write(0xFF, 1), (0xFF & !0x38) | (1 << 3));
        assert_eq!(new.write(0x80, 5), 0x80 | (5 << 3));
        assert_eq!(old.write(0x84, 2), (0x84 & !0x03) | 2);
    }

    #[test]
    fn inputs_are_picked_like_the_nuvoton_ones() {
        let cpu = cpu();
        assert_eq!(pick_map(&cpu, 3, 6), Some((3, true)), "the firmware's own input stands in for the processor");
        assert_eq!(pick_map(&[], 1, 6), Some((1, true)));
        assert_eq!(pick_map(&["mb:ite2".to_string()], 3, 6), Some((1, false)));
        assert_eq!(pick_map(&["gpu0".to_string(), "mb:ite5".to_string()], 0, 6), Some((4, false)));
        assert_eq!(pick_map(&["mb:ite7".to_string()], 0, 6), None, "the chip has no input 7");
        assert_eq!(pick_map(&["mb:ite0".to_string()], 0, 6), None);
        assert_eq!(pick_map(&["gpu0".to_string()], 0, 6), None, "a card-only curve cannot be kept");
        assert_eq!(pick_map(&["mb:systin".to_string()], 0, 6), None, "that is another chip's name");
        assert_eq!(pick_map(&["gpu0".to_string(), "cpu".to_string()], 2, 6), Some((2, true)));
        assert!(smartfan::can_follow(&["mb:ite3".to_string()]));
        assert!(!smartfan::can_follow(&["gpu0".to_string()]) && !smartfan::can_follow(&["mb:iteX".to_string()]));
    }

    #[test]
    fn a_curve_following_the_processor_is_moved_down_never_up() {
        assert_eq!(shift(Some(50.0), Some(42)), 8.0 + CPU_MARGIN);
        assert_eq!(shift(Some(90.0), Some(30)), smartfan::MAX_CPU_GAP + CPU_MARGIN, "capped");
        assert_eq!(shift(Some(40.0), Some(45)), CPU_MARGIN, "a chip reading above the processor does not move it up");
        assert_eq!(shift(None, Some(45)), CPU_MARGIN);
        assert_eq!(shift(Some(f32::NAN), Some(45)), CPU_MARGIN);
        assert_eq!(shift(Some(60.0), Some(-3)), CPU_MARGIN);
    }

    const CURVES: [&[[f32; 2]]; 6] = [
        &[[30.0, 30.0], [50.0, 35.0], [65.0, 60.0], [80.0, 100.0]],
        &[[20.0, 20.0], [60.0, 20.0], [61.0, 100.0]],
        &[[35.0, 25.0], [45.0, 40.0], [55.0, 55.0], [65.0, 75.0], [75.0, 90.0], [85.0, 100.0]],
        &[[40.0, 50.0], [70.0, 50.0]],
        &[[25.0, 30.0], [90.0, 100.0]],
        &[[30.0, 30.0], [50.0, 40.0], [70.0, 70.0], [85.0, 100.0]],
    ];

    #[test]
    fn the_ramp_is_never_below_the_curve_even_if_the_chip_reads_its_slope_at_half_value() {
        for curve in CURVES {
            let sources = cpu();
            let inp = input(FanMode::Curve, curve, &sources);
            let plan = make_plan(&inp, 1, 6, 95.0, Some(40.0), |_| Some(34), None).expect("a plan");
            let shifted: Vec<[f32; 2]> = curve.iter().map(|p| [p[0] - 11.0, p[1]]).collect();
            for (t, d) in smartfan::reduce_curve(&shifted, 20.0) {
                for unit in [1.0, 0.5] {
                    assert!(plan.duty_at(t as i32, unit) >= d, "{curve:?}: at {t} C (unit {unit}) the ramp gives {} but the curve asks {d}", plan.duty_at(t as i32, unit));
                }
            }
            assert!(plan.start < plan.full && plan.slope <= SLOPE_MAX, "{plan:?}");
            assert_eq!(plan.off, 0);
            assert_eq!(plan.map, 1);
        }
    }

    #[test]
    fn the_ramp_starts_at_the_knee_so_idle_stays_quiet() {
        // Flat at 30 % until 50 C, then up: the ramp must not start at the bottom.
        let sources = vec!["mb:ite1".to_string()];
        let curve = [[30.0f32, 30.0], [50.0, 30.0], [70.0, 100.0]];
        let plan = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, None, |_| None, None).unwrap();
        assert!(plan.start >= 45, "{plan:?}");
        assert_eq!(plan.expected(35) as f32, (30.0f32 * 2.55).round(), "idle is the curve's own duty: {plan:?}");
        assert_eq!(plan.expected(30), plan.expected(10));
    }

    #[test]
    fn a_curve_too_steep_for_the_chip_starts_earlier_instead_of_being_dropped() {
        // 20 % to 100 % within two degrees: the chip's steepest slope is 127/8 steps per degree.
        let curve = [[60.0f32, 20.0], [61.0, 30.0], [62.0, 100.0]];
        let sources = vec!["mb:ite1".to_string()];
        let plan = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, None, |_| None, None).unwrap();
        assert!(plan.start < 60, "{plan:?}");
        for (t, d) in smartfan::reduce_curve(&curve, 20.0) {
            assert!(plan.duty_at(t as i32, 0.5) >= d, "at {t}: {plan:?}");
        }
    }

    #[test]
    fn a_fixed_speed_is_a_flat_line_from_the_lowest_temperature() {
        let sources = cpu();
        let plan = make_plan(&input(FanMode::Fixed, &[], &sources), 3, 6, 95.0, Some(40.0), |_| Some(35), None).unwrap();
        assert_eq!((plan.map, plan.start, plan.slope), (3, 0, 0), "the firmware's input stays");
        assert_eq!(plan.start_pwm, smartfan::flat_curve(40.0, 20.0)[0].1);
        for t in [0, 20, 60, 74] {
            assert_eq!(plan.expected(t), plan.start_pwm, "at {t}");
        }
        // Full speed ten degrees under the limit, moved down by the gap and the margin.
        assert_eq!(plan.full, 75);
        assert_eq!(plan.expected(plan.full as i32), 255);
    }

    #[test]
    fn what_is_left_to_the_firmware_gets_no_plan() {
        let sources = cpu();
        assert!(make_plan(&input(FanMode::Auto, &[], &sources), 0, 6, 95.0, None, |_| None, None).is_none());
        let card = vec!["gpu0".to_string()];
        let curve = [[30.0f32, 30.0], [80.0, 100.0]];
        assert!(make_plan(&input(FanMode::Curve, &curve, &card), 0, 6, 95.0, None, |_| None, None).is_none());
    }

    #[test]
    fn a_board_sensor_curve_is_taken_as_it_is() {
        let sources = vec!["mb:ite3".to_string()];
        let curve = [[40.0f32, 30.0], [60.0, 60.0], [75.0, 100.0]];
        let plan = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, Some(70.0), |_| Some(30), None).unwrap();
        assert_eq!(plan.map, 2);
        assert!(plan.start >= 35, "not moved by the processor's reading: {plan:?}");
        assert!(plan.full <= 100);
    }

    #[test]
    fn a_lower_start_is_honoured_and_keeps_the_ramp_above_the_curve() {
        let sources = cpu();
        let curve = [[45.0f32, 30.0], [60.0, 50.0], [75.0, 100.0]];
        let free = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, Some(40.0), |_| Some(34), None).unwrap();
        let low = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, Some(40.0), |_| Some(34), Some(10)).unwrap();
        assert!(low.start <= 10 && low.start < free.start, "{low:?} {free:?}");
        let shifted: Vec<[f32; 2]> = curve.iter().map(|p| [p[0] - 11.0, p[1]]).collect();
        for (t, d) in smartfan::reduce_curve(&shifted, 20.0) {
            assert!(low.duty_at(t as i32, 0.5) >= d, "at {t}");
        }
    }

    #[test]
    fn a_ramp_that_would_start_after_full_speed_is_pulled_back() {
        // A curve that only starts at 95 C, with full speed at 74: the start must not be past it.
        let sources = cpu();
        let curve = [[95.0f32, 30.0], [100.0, 60.0], [105.0, 100.0]];
        let plan = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, Some(40.0), |_| Some(34), None).unwrap();
        assert!(plan.start < plan.full, "{plan:?}");
        assert_eq!(plan.full, 74);
    }

    #[test]
    fn a_flat_curve_does_not_depend_on_what_the_chip_does_under_the_start() {
        let sources = vec!["mb:ite1".to_string()];
        let curve = [[30.0f32, 40.0], [80.0, 40.0]];
        let plan = make_plan(&input(FanMode::Curve, &curve, &sources), 0, 6, 95.0, None, |_| None, None).unwrap();
        assert_eq!((plan.start, plan.slope), (0, 0), "{plan:?}");
        assert_eq!(plan.start_pwm, (40.0f32 * 2.55).round() as u8);
    }
}
