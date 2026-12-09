// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Fan curve math: evaluation, response shaping and the curve optimizer.

use crate::config::{Calibration, Category, Curve, Profile};

/// Linear interpolation through `points` ([temperature, duty]), clamped at
/// both ends. The points do not need to be sorted.
pub fn eval(points: &[[f32; 2]], t: f32) -> f32 {
    let mut sorted: Vec<[f32; 2]> = points.iter().copied().filter(|p| p[0].is_finite() && p[1].is_finite()).collect();
    if sorted.is_empty() {
        return 100.0;
    }
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if t <= sorted[0][0] {
        return sorted[0][1];
    }
    for w in sorted.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b[0] {
            let span = b[0] - a[0];
            if span <= f32::EPSILON {
                return b[1];
            }
            return a[1] + (b[1] - a[1]) * (t - a[0]) / span;
        }
    }
    sorted[sorted.len() - 1][1]
}

/// Per-fan state that turns a raw temperature into a calm duty command.
#[derive(Clone, Debug, Default)]
pub struct Shaper {
    smoothed: Option<f32>,
    effective: Option<f32>,
    output: Option<f32>,
}

impl Shaper {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The temperature the curve is currently being read at.
    pub fn effective_temp(&self) -> Option<f32> {
        self.effective
    }

    /// Seeds the ramp with the duty the fan is running at right now, so
    /// taking over control does not cause a jump.
    pub fn seed(&mut self, duty: f32) {
        if self.output.is_none() {
            self.output = Some(duty);
        }
    }

    /// `dt` is the time since the previous call in seconds.
    pub fn step(&mut self, curve: &Curve, temp: f32, dt: f32) -> f32 {
        // 1. Average out short spikes (Ryzen cores jump 10+ C for a blink).
        let tau = curve.smoothing_s.max(0.0);
        let smoothed = match self.smoothed {
            Some(prev) if tau > 0.0 => prev + (temp - prev) * (dt / (tau + dt)),
            _ => temp,
        };
        self.smoothed = Some(smoothed);

        // 2. Hysteresis: follow rising temperatures at once, falling ones
        //    only after they dropped by the hysteresis band.
        let h = curve.hysteresis.max(0.0);
        let effective = match self.effective {
            Some(prev) => prev.clamp(smoothed, smoothed + h),
            None => smoothed,
        };
        self.effective = Some(effective);

        // 3. Read the curve and limit how fast the duty may move.
        let wanted = eval(&curve.points, effective).clamp(0.0, 100.0);
        let out = match self.output {
            Some(prev) => {
                let up = if curve.step_up > 0.0 { curve.step_up * dt } else { 100.0 };
                let down = if curve.step_down > 0.0 { curve.step_down * dt } else { 100.0 };
                prev + (wanted - prev).clamp(-down, up)
            }
            None => wanted,
        };
        self.output = Some(out);
        out
    }
}

/// Duty needed for a given RPM according to a calibration sweep.
fn duty_for_rpm(samples: &[[f32; 2]], rpm: f32) -> Option<f32> {
    let mut s: Vec<[f32; 2]> = samples.iter().copied().filter(|p| p[1] > 0.0).collect();
    if s.len() < 2 {
        return None;
    }
    s.sort_by(|a, b| a[1].total_cmp(&b[1]));
    if rpm <= s[0][1] {
        return Some(s[0][0]);
    }
    for w in s.windows(2) {
        if rpm <= w[1][1] {
            let span = w[1][1] - w[0][1];
            if span <= 1.0 {
                return Some(w[1][0]);
            }
            return Some(w[0][0] + (w[1][0] - w[0][0]) * (rpm - w[0][1]) / span);
        }
    }
    Some(s[s.len() - 1][0])
}

/// What kind of component a curve reacts to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Thermal {
    Cpu { limit: f32 },
    Gpu,
    Mixed { cpu_limit: f32 },
}

/// Builds a curve for one fan.
///
/// The curve starts ramping a comfortable distance above idle and reaches
/// full speed a safety margin below the component's thermal limit. When a
/// calibration sweep is available the points are placed so that airflow
/// (RPM), not the PWM number, rises evenly, because most fans barely change
/// speed over the top third of their PWM range.
pub fn recommend(
    profile: Profile,
    category: Category,
    thermal: Thermal,
    duty_floor_hw: f32,
    calibration: Option<&Calibration>,
) -> Curve {
    // Temperature window: (start of ramp, full speed).
    let (mut t_low, mut t_high) = match thermal {
        Thermal::Cpu { limit } | Thermal::Mixed { cpu_limit: limit } => (limit - 40.0, limit - 10.0),
        Thermal::Gpu => (50.0, 80.0),
    };
    let (gamma, floor_shift, window_shift) = match profile {
        Profile::Silent => (2.0, -5.0, 3.0),
        Profile::Balanced => (1.4, 0.0, 0.0),
        Profile::Performance => (0.9, 12.0, -6.0),
    };
    t_low += window_shift;
    t_high += window_shift;

    // Slowest speed the fan should ever settle at.
    let base_floor: f32 = match category {
        Category::Pump => 70.0,
        Category::CpuCooler | Category::Radiator => 32.0,
        Category::Gpu => 30.0,
        _ => 28.0,
    };
    let mut floor = (base_floor + floor_shift).max(duty_floor_hw).clamp(15.0, 100.0);
    if category == Category::Pump {
        floor = floor.max(60.0);
    }

    let usable = calibration.filter(|c| c.responds && c.samples.iter().filter(|s| s[1] > 0.0).count() >= 3);
    let max_rpm = usable.map(|c| c.samples.iter().map(|s| s[1]).fold(0.0, f32::max)).unwrap_or(0.0);
    let floor_rpm = usable
        .and_then(|c| {
            let mut s = c.samples.clone();
            s.sort_by(|a, b| a[0].total_cmp(&b[0]));
            // RPM at the floor duty, read off the sweep.
            let mut prev = s[0];
            for p in &s {
                if p[0] >= floor {
                    let span = p[0] - prev[0];
                    return Some(if span <= 0.0 { p[1] } else { prev[1] + (p[1] - prev[1]) * (floor - prev[0]) / span });
                }
                prev = *p;
            }
            Some(prev[1])
        })
        .unwrap_or(0.0);

    const STEPS: usize = 5;
    let mut points = Vec::with_capacity(STEPS);
    for i in 0..STEPS {
        let x = i as f32 / (STEPS - 1) as f32;
        let shape = x.powf(gamma);
        let duty = match usable {
            Some(c) if max_rpm > floor_rpm && floor_rpm > 0.0 => {
                let rpm = floor_rpm + (max_rpm - floor_rpm) * shape;
                duty_for_rpm(&c.samples, rpm).unwrap_or(floor + (100.0 - floor) * shape)
            }
            _ => floor + (100.0 - floor) * shape,
        };
        let duty = if i == STEPS - 1 { 100.0 } else { duty.clamp(floor, 100.0) };
        points.push([(t_low + (t_high - t_low) * x).round(), duty.round()]);
    }
    // Keep the curve monotonic even if the sweep was noisy.
    for i in 1..points.len() {
        if points[i][1] < points[i - 1][1] {
            points[i][1] = points[i - 1][1];
        }
    }

    let cpu_driven = !matches!(thermal, Thermal::Gpu);
    Curve {
        points,
        sources: Vec::new(),
        hysteresis: if cpu_driven { 3.0 } else { 2.0 },
        smoothing_s: match (cpu_driven, profile) {
            (true, Profile::Silent) => 8.0,
            (true, Profile::Balanced) => 5.0,
            (true, Profile::Performance) => 2.0,
            (false, _) => 2.0,
        },
        step_up: match profile {
            Profile::Silent => 8.0,
            Profile::Balanced => 15.0,
            Profile::Performance => 30.0,
        },
        step_down: match profile {
            Profile::Silent => 3.0,
            Profile::Balanced => 5.0,
            Profile::Performance => 8.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_interpolates_and_clamps() {
        let p = [[40.0, 20.0], [80.0, 100.0]];
        assert_eq!(eval(&p, 30.0), 20.0);
        assert_eq!(eval(&p, 60.0), 60.0);
        assert_eq!(eval(&p, 95.0), 100.0);
        assert_eq!(eval(&[], 50.0), 100.0);
    }

    #[test]
    fn eval_handles_unsorted_and_duplicate_points() {
        let p = [[80.0, 100.0], [40.0, 20.0], [40.0, 30.0]];
        assert!(eval(&p, 60.0) > 20.0);
        assert_eq!(eval(&p, 80.0), 100.0);
    }

    #[test]
    fn hysteresis_holds_on_the_way_down() {
        let curve = Curve {
            points: vec![[40.0, 20.0], [80.0, 100.0]],
            sources: vec![],
            hysteresis: 5.0,
            smoothing_s: 0.0,
            step_up: 0.0,
            step_down: 0.0,
        };
        let mut s = Shaper::default();
        assert_eq!(s.step(&curve, 60.0, 1.0), 60.0);
        // Dropping 3 C stays inside the 5 C band: no change.
        assert_eq!(s.step(&curve, 57.0, 1.0), 60.0);
        // Dropping 10 C follows, lagging by the band.
        assert_eq!(s.step(&curve, 50.0, 1.0), 50.0);
        // Rising is followed immediately.
        assert_eq!(s.step(&curve, 70.0, 1.0), 80.0);
    }

    #[test]
    fn ramp_limits_rate() {
        let curve = Curve {
            points: vec![[40.0, 20.0], [80.0, 100.0]],
            sources: vec![],
            hysteresis: 0.0,
            smoothing_s: 0.0,
            step_up: 10.0,
            step_down: 5.0,
        };
        let mut s = Shaper::default();
        s.seed(20.0);
        assert_eq!(s.step(&curve, 80.0, 1.0), 30.0);
        assert_eq!(s.step(&curve, 80.0, 2.0), 50.0);
        assert_eq!(s.step(&curve, 40.0, 1.0), 45.0);
    }

    #[test]
    fn recommended_curves_are_monotonic_and_end_at_full_speed() {
        let calib = Calibration {
            samples: vec![[100.0, 1800.0], [85.0, 1750.0], [70.0, 1500.0], [55.0, 1200.0], [40.0, 900.0], [30.0, 700.0], [20.0, 500.0]],
            responds: true,
        };
        for profile in [Profile::Silent, Profile::Balanced, Profile::Performance] {
            for cat in [Category::Pump, Category::CpuCooler, Category::Front, Category::Gpu] {
                for calibration in [None, Some(&calib)] {
                    let c = recommend(profile, cat, Thermal::Cpu { limit: 95.0 }, 0.0, calibration);
                    assert_eq!(c.points.last().unwrap()[1], 100.0);
                    assert!(c.points.windows(2).all(|w| w[0][0] < w[1][0] && w[0][1] <= w[1][1]), "{c:?}");
                    assert!(c.points[0][1] >= 15.0);
                    assert!(c.points.last().unwrap()[0] <= 95.0 - 5.0);
                }
            }
        }
    }

    #[test]
    fn calibrated_curve_spreads_airflow_evenly() {
        // This fan gains almost nothing above 70 % PWM.
        let calib = Calibration {
            samples: vec![[100.0, 1800.0], [85.0, 1790.0], [70.0, 1750.0], [55.0, 1300.0], [40.0, 900.0], [30.0, 700.0], [20.0, 500.0]],
            responds: true,
        };
        let c = recommend(Profile::Balanced, Category::Front, Thermal::Cpu { limit: 95.0 }, 0.0, Some(&calib));
        // The second to last point should already be near the PWM value
        // where the fan tops out, not wasted on the flat part.
        assert!(c.points[3][1] <= 72.0, "{:?}", c.points);
    }
}
