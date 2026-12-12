// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Tests for the AMD backend. There is no Radeon card to run against, so:
//!
//! * the fan logic is tested against a mock `FanTuner`, and
//! * the ADLX bindings are tested against a simulated driver built from the
//!   same vtable layouts (a reference-counting fake of IADLXSystem and friends),
//!   which also proves that every interface is released before ADLX terminates.
//!
//! Neither proves that AMD's real driver behaves the same way; the vtable
//! order itself is checked against AMD's headers by `tools/check-adlx.ps1`.

use super::*;
use std::cell::RefCell;
use std::ffi::CString;
use std::sync::{Arc, Mutex};

fn lim() -> Limits {
    Limits { speed: (0, 100), temp: (25, 100) }
}

fn pts(v: &[(i32, i32)]) -> Vec<Point> {
    v.iter().map(|&(temp, speed)| Point { temp, speed }).collect()
}

fn stock() -> Vec<Point> {
    pts(&[(40, 30), (55, 40), (70, 60), (80, 80), (90, 100)])
}

// ---------------------------------------------------------------------------------------------
// curve maths
// ---------------------------------------------------------------------------------------------

#[test]
fn only_the_model_a_tester_ran_counts_as_tested() {
    assert!(tested_note("AMD Radeon RX 5700 XT").is_some());
    assert!(tested_note("AMD Radeon(TM) RX 5700 XT 50th Anniversary").is_some());
    // Same family, different card: not tested.
    assert!(tested_note("AMD Radeon RX 5700").is_none());
    assert!(tested_note("AMD Radeon RX 9060 XT").is_none());
    assert!(tested_note("AMD Radeon(TM) Graphics").is_none());
}

#[test]
fn flat_curve_is_valid_for_many_ranges() {
    let mut built = 0;
    for n in 2..=8usize {
        for tmin in [0, 20, 25, 30] {
            for tmax in [60, 90, 95, 100, 110, 127] {
                for smin in [0, 15, 25] {
                    for smax in [100, 255] {
                        for duty in [-5, 0, 7, 30, 49, 100, 300] {
                            let limits = Limits { speed: (smin, smax), temp: (tmin, tmax) };
                            let c = flat_curve(n, limits, duty).unwrap_or_else(|| panic!("no curve for {limits:?} n={n}"));
                            built += 1;
                            assert_eq!(c.len(), n);
                            assert!(c.windows(2).all(|w| w[0].temp < w[1].temp), "temps must increase: {c:?}");
                            assert!(c.iter().all(|p| p.temp >= tmin && p.temp <= tmax), "temps out of range: {c:?}");
                            assert!(c.iter().all(|p| p.speed >= smin && p.speed <= smax), "speeds out of range: {c:?}");
                            let held = duty.clamp(smin, smax);
                            assert!(c[..n - 1].iter().all(|p| p.speed == held), "flat part: {c:?}");
                            assert_eq!(c[n - 1], Point { temp: tmax.min(RAMP_END), speed: smax });
                            assert!(looks_like_ours(&c, limits), "{c:?}");
                        }
                    }
                }
            }
        }
    }
    assert!(built > 1000);
}

#[test]
fn flat_curve_ramps_before_the_end() {
    // With the usual range the flat part ends 20 degrees before the top.
    let c = flat_curve(5, lim(), 40).unwrap();
    assert_eq!(c[0], Point { temp: 25, speed: 40 });
    assert_eq!(c[3].temp, 75);
    assert_eq!(c[4], Point { temp: 95, speed: 100 });
}

#[test]
fn flat_curve_refuses_unusable_input() {
    assert!(flat_curve(1, lim(), 40).is_none());
    assert!(flat_curve(0, lim(), 40).is_none());
    assert!(flat_curve(5, Limits { speed: (0, 100), temp: (90, 91) }, 40).is_none()); // no room for 5 points
    assert!(flat_curve(5, Limits { speed: (50, 40), temp: (25, 100) }, 40).is_none());
    assert!(flat_curve(5, Limits { speed: (0, 0), temp: (25, 100) }, 40).is_none());
}

#[test]
fn only_our_own_shape_is_recognised() {
    assert!(!looks_like_ours(&stock(), lim()));
    assert!(!looks_like_ours(&[], lim()));
    let ours = flat_curve(5, lim(), 33).unwrap();
    assert!(looks_like_ours(&ours, lim()));
    let mut changed = ours.clone();
    changed[2].speed = 50;
    assert!(!looks_like_ours(&changed, lim()));
}

#[test]
fn duties_are_rounded_to_steps_and_clamped() {
    assert_eq!(quantize(40.0, lim()), 40);
    assert_eq!(quantize(40.9, lim()), 40);
    assert_eq!(quantize(41.0, lim()), 42);
    assert_eq!(quantize(-3.0, lim()), 0);
    assert_eq!(quantize(250.0, lim()), 100);
    assert_eq!(quantize(5.0, Limits { speed: (20, 100), temp: (25, 100) }), 20);
}

#[test]
fn generic_curve_is_a_plain_rising_curve() {
    for n in 2..=8 {
        let c = generic_curve(n, lim()).unwrap();
        assert_eq!(c.len(), n);
        assert!(c.windows(2).all(|w| w[0].temp < w[1].temp && w[0].speed <= w[1].speed), "{c:?}");
        assert_eq!(c.first().unwrap().speed, 0);
        assert_eq!(c.last().unwrap().speed, 100);
        assert!(c.last().unwrap().temp <= 100);
    }
    assert!(generic_curve(1, lim()).is_none());
}

// ---------------------------------------------------------------------------------------------
// FanControl against a mock tuner
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct MockState {
    points: Vec<Point>,
    zero: Option<bool>,
    defaults: Option<Vec<Point>>,
    default_zero: Option<bool>,
    /// 0 = works, 1 = fails, 2 = "reset needed"
    fail: u8,
    writes: Vec<Vec<Point>>,
    attempts: usize,
    zero_sets: Vec<bool>,
    /// The next write is stored with every speed at 0 (a driver that changed it on the way).
    mangle_next: bool,
}

#[derive(Clone)]
struct Mock(Arc<Mutex<MockState>>);

impl Mock {
    fn new() -> Self {
        Mock(Arc::new(Mutex::new(MockState { points: stock(), zero: Some(true), ..Default::default() })))
    }
    fn st(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.0.lock().unwrap()
    }
}

impl FanTuner for Mock {
    fn limits(&mut self) -> Result<Limits, String> {
        Ok(lim())
    }
    fn read_points(&mut self) -> Result<Vec<Point>, String> {
        Ok(self.st().points.clone())
    }
    fn write_points(&mut self, points: &[Point]) -> Result<(), TuneError> {
        let mut s = self.st();
        s.attempts += 1;
        match s.fail {
            1 => Err(TuneError::Failed("mock failure".into())),
            2 => Err(TuneError::ResetNeeded),
            _ => {
                s.points = points.to_vec();
                if std::mem::take(&mut s.mangle_next) {
                    s.points.iter_mut().for_each(|p| p.speed = 0);
                }
                s.writes.push(points.to_vec());
                Ok(())
            }
        }
    }
    fn zero_rpm(&mut self) -> Option<bool> {
        self.st().zero
    }
    fn set_zero_rpm(&mut self, on: bool) -> Result<(), String> {
        let mut s = self.st();
        s.zero = Some(on);
        s.zero_sets.push(on);
        Ok(())
    }
    fn default_points(&mut self) -> Option<Vec<Point>> {
        self.st().defaults.clone()
    }
    fn default_zero_rpm(&mut self) -> Option<bool> {
        self.st().default_zero
    }
}

fn control(mock: &Mock, path: Option<PathBuf>) -> FanControl {
    FanControl::new(Box::new(mock.clone()), "card-1".into(), path).unwrap()
}

fn temp_file(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfuc-amd-test-{}-{name}.json", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

#[test]
fn a_fixed_duty_is_a_flat_curve_with_zero_rpm_off() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    assert!(!ctl.is_controlled());
    ctl.set_duty_at(Instant::now(), 41.0).unwrap();
    assert!(ctl.is_controlled());
    assert_eq!(ctl.duty(), Some(42.0));
    let s = mock.st();
    assert_eq!(s.writes, vec![flat_curve(5, lim(), 42).unwrap()]);
    assert_eq!(s.zero_sets, vec![false]);
}

#[test]
fn zero_rpm_is_left_alone_on_cards_without_it() {
    let mock = Mock::new();
    mock.st().zero = None;
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    assert!(mock.st().zero_sets.is_empty());
    assert!(ctl.restore());
    assert!(mock.st().zero_sets.is_empty());
}

#[test]
fn an_unchanged_duty_does_not_reprogram_the_driver() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    let t0 = Instant::now();
    ctl.set_duty_at(t0, 40.0).unwrap();
    ctl.set_duty_at(t0 + Duration::from_secs(1), 40.9).unwrap(); // same 2 % step
    ctl.set_duty_at(t0 + Duration::from_secs(2), 39.2).unwrap(); // still the same step
    assert_eq!(mock.st().writes.len(), 1);
    ctl.set_duty_at(t0 + Duration::from_secs(3), 44.0).unwrap();
    assert_eq!(mock.st().writes.len(), 2);
}

#[test]
fn the_curve_is_checked_now_and_then_and_repaired() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    let t0 = Instant::now();
    ctl.set_duty_at(t0, 40.0).unwrap();
    // Later, the driver still has our curve: nothing is written.
    ctl.set_duty_at(t0 + Duration::from_secs(11), 40.0).unwrap();
    assert_eq!(mock.st().writes.len(), 1);
    // Something (AMD Software, a driver reset) put the old curve back.
    mock.st().points = stock();
    ctl.set_duty_at(t0 + Duration::from_secs(22), 40.0).unwrap();
    assert_eq!(mock.st().writes.len(), 2);
    assert_eq!(mock.st().points, flat_curve(5, lim(), 40).unwrap());
}

#[test]
fn failed_writes_back_off_and_do_not_keep_the_card() {
    let mock = Mock::new();
    mock.st().fail = 1;
    let mut ctl = control(&mock, None);
    let t0 = Instant::now();
    assert_eq!(ctl.set_duty_at(t0, 40.0), Err("mock failure".into()));
    // The first write never worked, so the card is back as it was (zero-RPM on again).
    assert!(!ctl.is_controlled());
    assert_eq!(mock.st().zero_sets, vec![false, true]);
    assert_eq!(mock.st().attempts, 1);
    // Retries within the back-off do not touch the driver.
    assert!(ctl.set_duty_at(t0 + Duration::from_secs(5), 40.0).is_err());
    assert_eq!(mock.st().attempts, 1);
    // After it, they do.
    assert!(ctl.set_duty_at(t0 + Duration::from_secs(31), 40.0).is_err());
    assert_eq!(mock.st().attempts, 2);
    mock.st().fail = 0;
    ctl.set_duty_at(t0 + Duration::from_secs(70), 40.0).unwrap();
    assert!(ctl.is_controlled());
}

#[test]
fn automatic_tuning_in_the_driver_gets_a_plain_explanation() {
    let mock = Mock::new();
    mock.st().fail = 2;
    let mut ctl = control(&mock, None);
    let e = ctl.set_duty_at(Instant::now(), 40.0).unwrap_err();
    assert!(e.contains("AMD Software") && e.contains("reset"), "{e}");
}

#[test]
fn letting_go_restores_the_original_curve_and_zero_rpm() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 60.0).unwrap();
    assert!(ctl.restore());
    assert!(!ctl.is_controlled());
    assert_eq!(ctl.duty(), None);
    let s = mock.st();
    assert_eq!(s.points, stock());
    assert_eq!(s.zero_sets, vec![false, true]);
}

#[test]
fn restoring_without_having_taken_over_is_a_no_op() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    assert!(ctl.restore());
    assert_eq!(mock.st().attempts, 0);
}

#[test]
fn a_failed_restore_keeps_control_so_it_can_be_retried() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 60.0).unwrap();
    mock.st().fail = 1;
    assert!(!ctl.restore());
    assert!(ctl.is_controlled());
    mock.st().fail = 0;
    assert!(ctl.restore());
    assert_eq!(mock.st().points, stock());
}

#[test]
fn the_original_is_recorded_on_disk_while_we_hold_the_fan() {
    let path = temp_file("record");
    let mock = Mock::new();
    let mut ctl = control(&mock, Some(path.clone()));
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    let saved = read_saved(&path);
    assert_eq!(saved.get("card-1"), Some(&Saved { points: stock(), zero_rpm: Some(true), kept: None }));
    assert!(ctl.restore());
    assert!(!path.exists(), "the record is removed once the fan is handed back");
}

#[test]
fn records_of_several_cards_share_one_file() {
    let path = temp_file("several");
    let a = Saved { points: stock(), zero_rpm: Some(true), kept: None };
    let b = Saved { points: pts(&[(30, 20), (90, 90)]), zero_rpm: None, kept: None };
    update_saved(&path, "a", Some(&a));
    update_saved(&path, "b", Some(&b));
    assert_eq!(read_saved(&path).len(), 2);
    update_saved(&path, "a", None);
    assert_eq!(read_saved(&path).get("b"), Some(&b));
    update_saved(&path, "b", None);
    assert!(!path.exists());
    // A damaged file reads as empty instead of failing.
    std::fs::write(&path, "{not json").unwrap();
    assert!(read_saved(&path).is_empty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_crashed_session_is_undone_from_its_record() {
    let path = temp_file("crash");
    update_saved(&path, "card-1", Some(&Saved { points: stock(), zero_rpm: Some(true), kept: None }));
    let mock = Mock::new();
    mock.st().points = flat_curve(5, lim(), 30).unwrap(); // what the dead session left
    mock.st().zero = Some(false);
    let mut ctl = control(&mock, Some(path.clone()));
    assert!(ctl.force_default());
    assert_eq!(mock.st().points, stock());
    assert_eq!(mock.st().zero, Some(true));
    assert!(!path.exists());
}

#[test]
fn without_a_record_the_drivers_factory_curve_is_used() {
    let mock = Mock::new();
    mock.st().points = flat_curve(5, lim(), 30).unwrap();
    mock.st().defaults = Some(pts(&[(30, 0), (50, 25), (70, 50), (85, 80), (95, 100)]));
    mock.st().default_zero = Some(true);
    let mut ctl = control(&mock, None);
    assert!(ctl.force_default());
    assert_eq!(mock.st().points, pts(&[(30, 0), (50, 25), (70, 50), (85, 80), (95, 100)]));
    assert_eq!(mock.st().zero, Some(true));
}

#[test]
fn with_nothing_to_go_by_a_plain_curve_replaces_the_flat_one() {
    let mock = Mock::new();
    mock.st().points = flat_curve(5, lim(), 30).unwrap();
    let mut ctl = control(&mock, None);
    assert!(ctl.force_default());
    assert_eq!(mock.st().points, generic_curve(5, lim()).unwrap());
}

#[test]
fn a_leftover_curve_of_ours_is_never_taken_for_the_users_setting() {
    let mock = Mock::new();
    mock.st().points = flat_curve(5, lim(), 30).unwrap(); // left by a crash, no record
    mock.st().defaults = Some(stock());
    mock.st().default_zero = Some(true);
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    assert!(ctl.restore());
    assert_eq!(mock.st().points, stock());
}

// ---------------------------------------------------------------------------------------------
// leaving a curve on the card for after CFUC closes
// ---------------------------------------------------------------------------------------------

fn users_curve() -> Vec<[f32; 2]> {
    vec![[40.0, 30.0], [55.0, 40.0], [70.0, 60.0], [80.0, 80.0], [90.0, 100.0]]
}

fn keep_it() -> GpuKeep {
    GpuKeep::Curve { points: users_curve(), floor: 20.0, may_stop: false, critical: 88.0 }
}

fn assert_valid(curve: &[Point], l: Limits, n: usize) {
    assert_eq!(curve.len(), n);
    assert!(curve.windows(2).all(|w| w[0].temp < w[1].temp), "temperatures strictly rise: {curve:?}");
    assert!(curve.windows(2).all(|w| w[0].speed <= w[1].speed), "speeds never fall: {curve:?}");
    assert!(curve.iter().all(|p| (l.temp.0..=l.temp.1).contains(&p.temp)), "inside the temperature range: {curve:?}");
    assert!(curve.iter().all(|p| (l.speed.0..=l.speed.1).contains(&p.speed)), "inside the speed range: {curve:?}");
}

#[test]
fn the_kept_curve_follows_the_users_points_and_ends_in_the_thermal_rail() {
    let c = kept_curve(5, lim(), &users_curve(), 20.0, 88.0).unwrap();
    assert_valid(&c, lim(), 5);
    assert_eq!(c[0].temp, 25, "the first speed is held down to the card's lowest temperature");
    assert_eq!(*c.last().unwrap(), Point { temp: 88, speed: 100 }, "full speed from the critical temperature");
    // The curve the user drew is what the card follows in the middle.
    let at = |t: i32| {
        let w = c.windows(2).find(|w| t <= w[1].temp).unwrap();
        w[0].speed as f32 + (w[1].speed - w[0].speed) as f32 * (t - w[0].temp) as f32 / (w[1].temp - w[0].temp) as f32
    };
    for (t, want) in [(55, 40.0), (70, 60.0), (80, 80.0)] {
        assert!((at(t) - want).abs() <= 6.0, "{t} C: the card runs {} %, the curve says {want} %", at(t));
    }
    assert!(at(40) >= 30.0 - 1.0 && at(40) <= 30.0 + 6.0);
}

#[test]
fn a_curve_that_ends_early_holds_its_last_speed_until_the_rail() {
    let c = kept_curve(5, lim(), &[[40.0, 30.0], [60.0, 50.0]], 20.0, 88.0).unwrap();
    assert_eq!(c, pts(&[(25, 30), (40, 30), (60, 50), (87, 50), (88, 100)]));
}

#[test]
fn the_kept_curve_stays_inside_what_the_card_accepts_whatever_it_is_given() {
    let l = Limits { speed: (20, 100), temp: (30, 95) };
    let nan = f32::NAN;
    let odd: Vec<Vec<[f32; 2]>> = vec![
        vec![[50.0, 0.0]],
        vec![[200.0, 500.0], [-40.0, -5.0]],
        vec![[60.0, 70.0], [60.0, 30.0], [60.2, 90.0]],
        vec![[nan, 50.0], [70.0, nan], [80.0, 90.0]],
        vec![[70.0, 90.0], [50.0, 20.0], [90.0, 40.0], [30.0, 100.0]],
        (0..40).map(|i| [30.0 + i as f32 * 1.7, 20.0 + i as f32 * 2.0]).collect(),
    ];
    for curve in &odd {
        for n in [2usize, 3, 5, 8] {
            for crit in [60.0, 88.0, 150.0] {
                let c = kept_curve(n, l, curve, 25.0, crit).unwrap_or_else(|| panic!("{curve:?} n={n} crit={crit}"));
                assert_valid(&c, l, n);
                assert!(c.iter().all(|p| p.speed >= 25), "never below the floor: {c:?}");
                assert_eq!(c.last().unwrap().speed, 100, "full speed at the end: {c:?}");
            }
        }
    }
    assert_eq!(kept_curve(5, lim(), &[], 20.0, 88.0), None, "no curve, nothing to keep");
    assert_eq!(kept_curve(5, lim(), &[[f32::NAN, 5.0]], 20.0, 88.0), None);
    assert_eq!(kept_curve(1, lim(), &users_curve(), 20.0, 88.0), None);
    assert_eq!(kept_curve(5, Limits { speed: (0, 100), temp: (50, 53) }, &users_curve(), 20.0, 88.0), None, "too few degrees");
}

#[test]
fn the_card_keeps_the_curve_after_cfuc_lets_go_and_the_original_stays_on_record() {
    let path = temp_file("keep");
    let mock = Mock::new();
    let mut ctl = control(&mock, Some(path.clone()));
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    let n = ctl.keep(Instant::now(), &keep_it()).unwrap();
    let want = kept_curve(5, lim(), &users_curve(), 20.0, 88.0).unwrap();
    assert_eq!(n, 5);
    assert_eq!(mock.st().points, want);
    assert!(ctl.is_kept() && ctl.is_controlled(), "still on record as taken over");
    let attempts = mock.st().attempts;
    assert!(ctl.finish(), "closing does not undo it");
    assert_eq!(mock.st().attempts, attempts);
    assert_eq!(mock.st().points, want);
    let record = read_saved(&path).remove("card-1").expect("the original stays on record");
    assert_eq!(record.points, stock());
    assert_eq!(record.kept, Some(want));

    // An explicit hand-back (the pause, a changed setting) still works.
    assert!(ctl.restore());
    assert!(!ctl.is_kept());
    assert_eq!(mock.st().points, stock());
    assert!(!path.exists());
}

#[test]
fn the_next_start_gives_back_the_cards_own_curve() {
    let path = temp_file("keep-next");
    let mock = Mock::new();
    let mut ctl = control(&mock, Some(path.clone()));
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    ctl.keep(Instant::now(), &keep_it()).unwrap();
    assert!(ctl.finish());
    drop(ctl);
    assert_ne!(mock.st().points, stock());

    let mut next = control(&mock, Some(path.clone()));
    assert!(next.force_default());
    assert_eq!(mock.st().points, stock());
    assert_eq!(mock.st().zero, Some(true));
    assert!(!path.exists());
}

#[test]
fn a_kept_curve_found_later_is_never_taken_for_the_users_setting() {
    // Whatever happens before the old record is used (here: the card is simply
    // taken over again), the kept curve must not end up as "the original".
    let path = temp_file("keep-again");
    let mock = Mock::new();
    let mut ctl = control(&mock, Some(path.clone()));
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    ctl.keep(Instant::now(), &keep_it()).unwrap();
    drop(ctl);

    let mut next = control(&mock, Some(path.clone()));
    next.set_duty_at(Instant::now(), 60.0).unwrap();
    assert!(next.restore());
    assert_eq!(mock.st().points, stock(), "the card's own curve, not ours");
    assert_eq!(mock.st().zero, Some(true));
}

#[test]
fn a_fixed_speed_is_kept_as_the_flat_curve_that_holds_it() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    ctl.keep(Instant::now(), &GpuKeep::Fixed { duty: 52.0 }).unwrap();
    assert_eq!(mock.st().points, flat_curve(5, lim(), 52).unwrap());
    assert_eq!(mock.st().zero, Some(false), "Zero-RPM stays off so the speed is the speed");
    assert!(ctl.is_kept());
    assert!(ctl.finish());
    assert_eq!(mock.st().points, flat_curve(5, lim(), 52).unwrap());
}

#[test]
fn a_fan_that_may_stop_gets_zero_rpm_back_with_the_kept_curve() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    assert_eq!(mock.st().zero, Some(false));
    let stop = GpuKeep::Curve { points: users_curve(), floor: 0.0, may_stop: true, critical: 88.0 };
    ctl.keep(Instant::now(), &stop).unwrap();
    assert_eq!(mock.st().zero, Some(true));
}

#[test]
fn a_keep_that_fails_hands_back_what_was_taken() {
    let path = temp_file("keep-fail");
    let mock = Mock::new();
    mock.st().fail = 1;
    let mut ctl = control(&mock, Some(path.clone()));
    assert!(ctl.keep(Instant::now(), &keep_it()).is_err());
    assert!(!ctl.is_controlled() && !ctl.is_kept());
    assert_eq!(mock.st().points, stock());
    assert_eq!(mock.st().zero, Some(true), "Zero-RPM mode is back");
    assert!(!path.exists());

    // A fan that was held stays held: the normal hand-back still applies to it.
    mock.st().fail = 0;
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    mock.st().fail = 1;
    assert!(ctl.keep(Instant::now(), &keep_it()).is_err());
    assert!(ctl.is_controlled() && !ctl.is_kept());
    mock.st().fail = 0;
    assert!(ctl.finish());
    assert_eq!(mock.st().points, stock());
}

#[test]
fn a_driver_that_does_not_keep_what_was_written_is_not_trusted() {
    let mock = Mock::new();
    let mut ctl = control(&mock, None);
    ctl.set_duty_at(Instant::now(), 50.0).unwrap();
    mock.st().mangle_next = true;
    let e = ctl.keep(Instant::now(), &keep_it()).unwrap_err();
    assert!(e.contains("did not keep"), "{e}");
    assert!(!ctl.is_kept());
    assert_eq!(mock.st().points, stock(), "the card's own curve was put back");
}

#[test]
fn a_duty_below_the_cards_minimum_is_raised_to_it() {
    let mock = Mock::new();
    let mut ctl = FanControl::new(
        Box::new(mock.clone()),
        "k".into(),
        None,
    )
    .unwrap();
    ctl.limits = Limits { speed: (20, 100), temp: (25, 100) };
    ctl.set_duty_at(Instant::now(), 5.0).unwrap();
    let w = mock.st().writes[0].clone();
    assert!(w[..4].iter().all(|p| p.speed == 20), "{w:?}");
}

// ---------------------------------------------------------------------------------------------
// The ADLX bindings against a simulated driver
// ---------------------------------------------------------------------------------------------

struct FakeGpu {
    name: CString,
    pnp: CString,
    integrated: bool,
    vram_mb: u32,
    uid: i32,
    fan_tuning: bool,
    edge: f64,
    hotspot: f64,
    usage: f64,
    power: f64,
    rpm: i32,
    max_rpm: i32,
}

struct World {
    gpus: Vec<FakeGpu>,
    states: Vec<(i32, i32)>,
    defaults: Vec<(i32, i32)>,
    has_v1: bool,
    zero: bool,
    zero_supported: bool,
    reset_needed: bool,
    lists: Vec<Vec<(i32, i32)>>,
    /// Every reference handed out and not yet released.
    live: i32,
    terminated: bool,
    commits: usize,
}

fn stock_tuples() -> Vec<(i32, i32)> {
    stock().iter().map(|p| (p.temp, p.speed)).collect()
}

fn new_world() -> World {
    World {
        gpus: vec![
            FakeGpu {
                name: CString::new("AMD Radeon RX 9060 XT").unwrap(),
                pnp: CString::new("PCI\\VEN_1002&DEV_7590").unwrap(),
                integrated: false,
                vram_mb: 16384,
                uid: 1,
                fan_tuning: true,
                edge: 45.0,
                hotspot: 55.0,
                usage: 12.0,
                power: 30.0,
                rpm: 1200,
                max_rpm: 3000,
            },
            FakeGpu {
                name: CString::new("AMD Radeon(TM) Graphics").unwrap(),
                pnp: CString::new("PCI\\VEN_1002&DEV_164E").unwrap(),
                integrated: true,
                vram_mb: 512,
                uid: 2,
                fan_tuning: false,
                edge: 40.0,
                hotspot: 0.0,
                usage: 1.0,
                power: 5.0,
                rpm: -1,
                max_rpm: 0,
            },
        ],
        states: stock_tuples(),
        defaults: vec![(30, 0), (50, 25), (70, 50), (85, 80), (95, 100)],
        has_v1: true,
        zero: true,
        zero_supported: true,
        reset_needed: false,
        lists: Vec::new(),
        live: 0,
        terminated: false,
        commits: 0,
    }
}

thread_local! {
    static W: RefCell<World> = RefCell::new(new_world());
}

fn w<T>(f: impl FnOnce(&mut World) -> T) -> T {
    W.with(|x| f(&mut x.borrow_mut()))
}

/// One fake interface instance. The vtable pointer must come first.
#[repr(C)]
struct Obj {
    vtbl: *const c_void,
    refs: i32,
    a: usize,
    b: usize,
}

fn new_obj(vtbl: *const c_void, a: usize, b: usize) -> P {
    w(|w| w.live += 1);
    Box::into_raw(Box::new(Obj { vtbl, refs: 1, a, b })) as P
}

unsafe fn data(p: P) -> (usize, usize) {
    let o = &*(p as *const Obj);
    (o.a, o.b)
}

const N: Pad = std::ptr::null();

extern "system" fn acquire(p: P) -> i32 {
    unsafe {
        (*(p as *mut Obj)).refs += 1;
    }
    w(|w| w.live += 1);
    0
}

extern "system" fn release(p: P) -> i32 {
    w(|w| w.live -= 1);
    unsafe {
        let o = p as *mut Obj;
        (*o).refs -= 1;
        let left = (*o).refs;
        if left == 0 {
            drop(Box::from_raw(o));
        }
        left
    }
}

extern "system" fn no_interface(_: P, _: *const u16, out: *mut P) -> R {
    unsafe { *out = null_mut() };
    6 // ADLX_UNKNOWN_INTERFACE
}

extern "system" fn tuning_qi(p: P, iid: *const u16, out: *mut P) -> R {
    let mut name = String::new();
    unsafe {
        let mut i = 0;
        while *iid.add(i) != 0 {
            name.push(char::from_u32(*iid.add(i) as u32).unwrap());
            i += 1;
        }
    }
    let known = name == "IADLXManualFanTuning" || (name == "IADLXManualFanTuning1" && w(|w| w.has_v1));
    if known {
        acquire(p);
        unsafe { *out = p };
        0
    } else {
        no_interface(p, iid, out)
    }
}

fn leak<V>(v: V) -> *const c_void {
    Box::leak(Box::new(v)) as *const V as *const c_void
}

fn a() -> Pad {
    acquire as Pad
}
fn r() -> Pad {
    release as Pad
}
fn q() -> Pad {
    no_interface as Pad
}

// ---- IADLXSystem ----
extern "system" fn sys_get_gpus(_: P, out: *mut P) -> R {
    unsafe { *out = new_obj(gpu_list_vt(), 0, 0) };
    0
}
extern "system" fn sys_get_tuning(_: P, out: *mut P) -> R {
    unsafe { *out = new_obj(tuning_services_vt(), 0, 0) };
    0
}
extern "system" fn sys_get_perf(_: P, out: *mut P) -> R {
    unsafe { *out = new_obj(perf_vt(), 0, 0) };
    0
}
fn system_vt() -> *const c_void {
    leak(SystemVtbl {
        get_hybrid_graphics_type: N,
        get_gpus: sys_get_gpus,
        query_interface: N,
        get_displays_services: N,
        get_desktops_services: N,
        get_gpus_changed_handling: N,
        enable_log: N,
        get_3d_settings_services: N,
        get_gpu_tuning_services: sys_get_tuning,
        get_performance_monitoring_services: sys_get_perf,
    })
}

// ---- lists ----
extern "system" fn gl_size(_: P) -> u32 {
    w(|w| w.gpus.len() as u32)
}
extern "system" fn gl_at(_: P, i: u32, out: *mut P) -> R {
    unsafe { *out = new_obj(gpu_vt(), i as usize, 0) };
    0
}
fn gpu_list_vt() -> *const c_void {
    leak(ListVtbl { acquire: a(), release: r(), query_interface: q(), size: gl_size, empty: N, begin: N, end: N, at: N, clear: N, remove_back: N, add_back: N, at_typed: gl_at })
}
extern "system" fn sl_size(p: P) -> u32 {
    let id = unsafe { data(p).0 };
    w(|w| w.lists[id].len() as u32)
}
extern "system" fn sl_at(p: P, i: u32, out: *mut P) -> R {
    let id = unsafe { data(p).0 };
    if w(|w| i as usize >= w.lists[id].len()) {
        return 4; // ADLX_INVALID_ARGS
    }
    unsafe { *out = new_obj(state_vt(), id, i as usize) };
    0
}
fn state_list_vt() -> *const c_void {
    leak(ListVtbl { acquire: a(), release: r(), query_interface: q(), size: sl_size, empty: N, begin: N, end: N, at: N, clear: N, remove_back: N, add_back: N, at_typed: sl_at })
}

// ---- IADLXGPU ----
extern "system" fn gpu_type(p: P, out: *mut i32) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = if w(|w| w.gpus[i].integrated) { 1 } else { 2 } };
    0
}
extern "system" fn gpu_name(p: P, out: *mut *const c_char) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = w(|w| w.gpus[i].name.as_ptr()) };
    0
}
extern "system" fn gpu_pnp(p: P, out: *mut *const c_char) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = w(|w| w.gpus[i].pnp.as_ptr()) };
    0
}
extern "system" fn gpu_vram(p: P, out: *mut u32) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = w(|w| w.gpus[i].vram_mb) };
    0
}
extern "system" fn gpu_uid(p: P, out: *mut i32) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = w(|w| w.gpus[i].uid) };
    0
}
fn gpu_vt() -> *const c_void {
    leak(GpuVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        vendor_id: N,
        asic_family_type: N,
        gpu_type,
        is_external: N,
        name: gpu_name,
        driver_path: N,
        pnp_string: gpu_pnp,
        has_desktops: N,
        total_vram: gpu_vram,
        vram_type: N,
        bios_info: N,
        device_id: N,
        revision_id: N,
        sub_system_id: N,
        sub_system_vendor_id: N,
        unique_id: gpu_uid,
    })
}

// ---- IADLXGPUTuningServices ----
extern "system" fn ts_supported(_: P, gpu: P, out: *mut u8) -> R {
    let i = unsafe { data(gpu).0 };
    unsafe { *out = w(|w| w.gpus[i].fan_tuning) as u8 };
    0
}
extern "system" fn ts_get(_: P, gpu: P, out: *mut P) -> R {
    let i = unsafe { data(gpu).0 };
    unsafe { *out = new_obj(tuning_vt(), i, 0) };
    0
}
fn tuning_services_vt() -> *const c_void {
    leak(TuningServicesVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        get_gpu_tuning_changed_handling: N,
        is_at_factory: N,
        reset_to_factory: N,
        is_supported_auto_tuning: N,
        is_supported_preset_tuning: N,
        is_supported_manual_gfx_tuning: N,
        is_supported_manual_vram_tuning: N,
        is_supported_manual_fan_tuning: ts_supported,
        is_supported_manual_power_tuning: N,
        get_auto_tuning: N,
        get_preset_tuning: N,
        get_manual_gfx_tuning: N,
        get_manual_vram_tuning: N,
        get_manual_fan_tuning: ts_get,
        get_manual_power_tuning: N,
    })
}

// ---- IADLXManualFanTuning(1) ----
extern "system" fn ft_ranges(_: P, speed: *mut IntRange, temp: *mut IntRange) -> R {
    unsafe {
        *speed = IntRange { min: 0, max: 100, step: 1 };
        *temp = IntRange { min: 25, max: 100, step: 1 };
    }
    0
}
fn new_list(points: Vec<(i32, i32)>) -> P {
    let id = w(|w| {
        w.lists.push(points);
        w.lists.len() - 1
    });
    new_obj(state_list_vt(), id, 0)
}
extern "system" fn ft_states(_: P, out: *mut P) -> R {
    let pts = w(|w| w.states.clone());
    unsafe { *out = new_list(pts) };
    0
}
extern "system" fn ft_default_states(_: P, out: *mut P) -> R {
    let pts = w(|w| w.defaults.clone());
    unsafe { *out = new_list(pts) };
    0
}
extern "system" fn ft_valid(_: P, list: P, bad: *mut i32) -> R {
    let id = unsafe { data(list).0 };
    let verdict = w(|w| {
        let l = &w.lists[id];
        for i in 0..l.len() {
            let (t, s) = l[i];
            if !(25..=100).contains(&t) || !(0..=100).contains(&s) || (i > 0 && l[i - 1].0 >= t) {
                return i as i32;
            }
        }
        -1
    });
    unsafe { *bad = verdict };
    0
}
extern "system" fn ft_set(_: P, list: P) -> R {
    if w(|w| w.reset_needed) {
        return ADLX_RESET_NEEDED;
    }
    let id = unsafe { data(list).0 };
    w(|w| {
        w.states = w.lists[id].clone();
        w.commits += 1;
    });
    0
}
extern "system" fn ft_zero_supported(_: P, out: *mut u8) -> R {
    unsafe { *out = w(|w| w.zero_supported) as u8 };
    0
}
extern "system" fn ft_zero_get(_: P, out: *mut u8) -> R {
    unsafe { *out = w(|w| w.zero) as u8 };
    0
}
extern "system" fn ft_zero_set(_: P, on: u8) -> R {
    w(|w| w.zero = on != 0);
    0
}
extern "system" fn ft_zero_default(_: P, out: *mut u8) -> R {
    unsafe { *out = 1 };
    0
}
fn tuning_vt() -> *const c_void {
    leak(FanTuningVtbl {
        acquire: a(),
        release: r(),
        query_interface: tuning_qi as Pad,
        get_fan_tuning_ranges: ft_ranges,
        get_fan_tuning_states: ft_states,
        get_empty_fan_tuning_states: N,
        is_valid_fan_tuning_states: ft_valid,
        set_fan_tuning_states: ft_set,
        is_supported_zero_rpm: ft_zero_supported,
        get_zero_rpm_state: ft_zero_get,
        set_zero_rpm_state: ft_zero_set,
        is_supported_min_acoustic_limit: N,
        get_min_acoustic_limit_range: N,
        get_min_acoustic_limit: N,
        set_min_acoustic_limit: N,
        is_supported_min_fan_speed: N,
        get_min_fan_speed_range: N,
        get_min_fan_speed: N,
        set_min_fan_speed: N,
        is_supported_target_fan_speed: N,
        get_target_fan_speed_range: N,
        get_target_fan_speed: N,
        set_target_fan_speed: N,
        get_default_fan_tuning_states: ft_default_states,
        get_min_acoustic_limit_default: N,
        get_min_fan_speed_default: N,
        get_target_fan_speed_default: N,
        get_default_zero_rpm_state: ft_zero_default,
    })
}

// ---- IADLXManualFanTuningState ----
extern "system" fn st_get_speed(p: P, out: *mut i32) -> R {
    let (id, i) = unsafe { data(p) };
    unsafe { *out = w(|w| w.lists[id][i].1) };
    0
}
extern "system" fn st_set_speed(p: P, v: i32) -> R {
    let (id, i) = unsafe { data(p) };
    w(|w| w.lists[id][i].1 = v);
    0
}
extern "system" fn st_get_temp(p: P, out: *mut i32) -> R {
    let (id, i) = unsafe { data(p) };
    unsafe { *out = w(|w| w.lists[id][i].0) };
    0
}
extern "system" fn st_set_temp(p: P, v: i32) -> R {
    let (id, i) = unsafe { data(p) };
    w(|w| w.lists[id][i].0 = v);
    0
}
fn state_vt() -> *const c_void {
    leak(FanStateVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        get_fan_speed: st_get_speed,
        set_fan_speed: st_set_speed,
        get_temperature: st_get_temp,
        set_temperature: st_set_temp,
    })
}

// ---- IADLXPerformanceMonitoringServices ----
extern "system" fn pm_current(_: P, gpu: P, out: *mut P) -> R {
    let i = unsafe { data(gpu).0 };
    unsafe { *out = new_obj(metrics_vt(), i, 0) };
    0
}
extern "system" fn pm_supported(_: P, gpu: P, out: *mut P) -> R {
    let i = unsafe { data(gpu).0 };
    unsafe { *out = new_obj(metrics_support_vt(), i, 0) };
    0
}
fn perf_vt() -> *const c_void {
    leak(PerfVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        get_sampling_interval_range: N,
        set_sampling_interval: N,
        get_sampling_interval: N,
        get_max_performance_metrics_history_size_range: N,
        set_max_performance_metrics_history_size: N,
        get_max_performance_metrics_history_size: N,
        clear_performance_metrics_history: N,
        get_current_performance_metrics_history_size: N,
        start_performance_metrics_tracking: N,
        stop_performance_metrics_tracking: N,
        get_all_metrics_history: N,
        get_gpu_metrics_history: N,
        get_system_metrics_history: N,
        get_fps_history: N,
        get_current_all_metrics: N,
        get_current_gpu_metrics: pm_current,
        get_current_system_metrics: N,
        get_current_fps: N,
        get_supported_gpu_metrics: pm_supported,
    })
}

macro_rules! f64_metric {
    ($name:ident, $field:ident) => {
        extern "system" fn $name(p: P, out: *mut f64) -> R {
            let i = unsafe { data(p).0 };
            unsafe { *out = w(|w| w.gpus[i].$field) };
            0
        }
    };
}
f64_metric!(m_usage, usage);
f64_metric!(m_edge, edge);
f64_metric!(m_hotspot, hotspot);
f64_metric!(m_power, power);
extern "system" fn m_board_power(_: P, _: *mut f64) -> R {
    3 // ADLX_FAIL: this card does not report board power
}
extern "system" fn m_rpm(p: P, out: *mut i32) -> R {
    let i = unsafe { data(p).0 };
    let v = w(|w| w.gpus[i].rpm);
    if v < 0 {
        return 12; // ADLX_NOT_SUPPORTED
    }
    unsafe { *out = v };
    0
}
fn metrics_vt() -> *const c_void {
    leak(MetricsVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        time_stamp: N,
        gpu_usage: m_usage,
        gpu_clock_speed: N,
        gpu_vram_clock_speed: N,
        gpu_temperature: m_edge,
        gpu_hotspot_temperature: m_hotspot,
        gpu_power: m_power,
        gpu_total_board_power: m_board_power,
        gpu_fan_speed: m_rpm,
        gpu_vram: N,
        gpu_voltage: N,
        gpu_intake_temperature: N,
    })
}

extern "system" fn ms_yes(_: P, out: *mut u8) -> R {
    unsafe { *out = 1 };
    0
}
extern "system" fn ms_fan(p: P, out: *mut u8) -> R {
    let i = unsafe { data(p).0 };
    unsafe { *out = (w(|w| w.gpus[i].rpm) >= 0) as u8 };
    0
}
extern "system" fn ms_fan_range(p: P, lo: *mut i32, hi: *mut i32) -> R {
    let i = unsafe { data(p).0 };
    unsafe {
        *lo = 0;
        *hi = w(|w| w.gpus[i].max_rpm);
    }
    0
}
fn metrics_support_vt() -> *const c_void {
    leak(MetricsSupportVtbl {
        acquire: a(),
        release: r(),
        query_interface: q(),
        is_supported_gpu_usage: ms_yes,
        is_supported_gpu_clock_speed: N,
        is_supported_gpu_vram_clock_speed: N,
        is_supported_gpu_temperature: ms_yes,
        is_supported_gpu_hotspot_temperature: ms_yes,
        is_supported_gpu_power: ms_yes,
        is_supported_gpu_total_board_power: ms_fan_off,
        is_supported_gpu_fan_speed: ms_fan,
        is_supported_gpu_vram: N,
        is_supported_gpu_voltage: N,
        get_gpu_usage_range: N,
        get_gpu_clock_speed_range: N,
        get_gpu_vram_clock_speed_range: N,
        get_gpu_temperature_range: N,
        get_gpu_hotspot_temperature_range: N,
        get_gpu_power_range: N,
        get_gpu_fan_speed_range: ms_fan_range,
    })
}
extern "system" fn ms_fan_off(_: P, out: *mut u8) -> R {
    unsafe { *out = 0 };
    0
}

extern "system" fn fake_terminate() -> R {
    w(|w| w.terminated = true);
    0
}

/// A new connection to the simulated driver, keeping whatever state the world is in.
fn attach_session() -> Session {
    let system = Box::into_raw(Box::new(Obj { vtbl: system_vt(), refs: 1, a: 0, b: 0 })) as P;
    unsafe { Session::attach(null_mut(), Some(fake_terminate), system, false, "fake 2.0".into()) }
}

/// A connection to a freshly reset simulated driver.
fn fake_session() -> Session {
    W.with(|x| *x.borrow_mut() = new_world());
    attach_session()
}

fn open_fake(path: Option<PathBuf>) -> Amd {
    Amd::from_session(fake_session(), path).unwrap()
}

#[test]
fn adlx_lists_every_card_with_what_it_can_do() {
    let amd = open_fake(None);
    let d = amd.gpus();
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].name, "AMD Radeon RX 9060 XT");
    assert_eq!(d[0].vendor, Vendor::Amd);
    assert!(!d[0].integrated && d[0].can_control && !d[0].verified);
    assert_eq!(d[0].fan_count, 1);
    assert_eq!(d[0].duty_range, (0.0, 100.0));
    assert!(d[0].note.is_empty());
    // The processor's own graphics: listed, but no fan and nothing to control.
    assert!(d[1].integrated && !d[1].can_control);
    assert_eq!(d[1].fan_count, 0);
    assert!(d[1].note.contains("processor"), "{}", d[1].note);
}

#[test]
fn adlx_readings_come_through_with_sanity_checks() {
    let amd = open_fake(None);
    let r = GpuBackend::read(&amd, 0);
    assert_eq!(r.temp, Some(45.0));
    assert_eq!(r.hotspot, Some(55.0));
    assert_eq!(r.load, Some(12.0));
    assert_eq!(r.power_w, Some(30.0)); // board power failed, chip power is used
    assert_eq!(r.fans, vec![(Some(40.0), Some(1200))]); // 1200 of 3000 RPM
    // Integrated: a hotspot of 0 is "no sensor", and there is no fan.
    let r = GpuBackend::read(&amd, 1);
    assert_eq!(r.temp, Some(40.0));
    assert_eq!(r.hotspot, None);
    assert!(r.fans.is_empty());
    // Unknown card index.
    assert_eq!(GpuBackend::read(&amd, 7).temp, None);
}

#[test]
fn adlx_fan_control_round_trip() {
    let mut amd = open_fake(None);
    assert!(!amd.is_controlled(0, 0));
    amd.set_duty(0, 0, 50.0).unwrap();
    assert!(amd.is_controlled(0, 0));
    assert_eq!(amd.controlled(), vec![(0, 0)]);
    let want: Vec<(i32, i32)> = flat_curve(5, lim(), 50).unwrap().iter().map(|p| (p.temp, p.speed)).collect();
    w(|w| {
        assert_eq!(w.states, want);
        assert!(!w.zero, "zero-RPM is switched off while CFUC holds the fan");
    });
    // The duty shown is the one commanded.
    assert_eq!(GpuBackend::read(&amd, 0).fans[0].0, Some(50.0));
    // Same duty again does not write; a new one does.
    let commits = w(|w| w.commits);
    amd.set_duty(0, 0, 50.4).unwrap();
    assert_eq!(w(|w| w.commits), commits);
    amd.set_duty(0, 0, 70.0).unwrap();
    assert_eq!(w(|w| w.commits), commits + 1);
    // Hand it back.
    assert!(amd.restore(0, 0));
    assert!(!amd.is_controlled(0, 0));
    w(|w| {
        assert_eq!(w.states, stock_tuples());
        assert!(w.zero);
    });
}

#[test]
fn adlx_only_the_first_fan_of_a_fan_card_exists() {
    let mut amd = open_fake(None);
    assert!(amd.set_duty(0, 1, 50.0).is_err());
    assert!(amd.set_duty(1, 0, 50.0).is_err()); // integrated: nothing to control
    assert!(amd.set_duty(5, 0, 50.0).is_err());
    assert!(!amd.restore(1, 0));
    assert!(!amd.force_default(1, 0));
}

#[test]
fn adlx_automatic_tuning_is_reported_and_leaves_the_card_alone() {
    let mut amd = open_fake(None);
    w(|w| w.reset_needed = true);
    let e = amd.set_duty(0, 0, 50.0).unwrap_err();
    assert!(e.contains("AMD Software"), "{e}");
    assert!(!amd.is_controlled(0, 0));
    w(|w| {
        assert_eq!(w.states, stock_tuples());
        assert!(w.zero, "zero-RPM is back on after a refused write");
        assert_eq!(w.commits, 0);
    });
}

#[test]
fn adlx_dropping_the_backend_returns_the_fans_and_releases_everything() {
    let mut amd = open_fake(None);
    amd.set_duty(0, 0, 60.0).unwrap();
    assert!(w(|w| w.live) > 0);
    drop(amd);
    w(|w| {
        assert_eq!(w.states, stock_tuples(), "fan handed back on exit");
        assert!(w.zero);
        assert!(w.terminated, "ADLX is terminated");
        assert_eq!(w.live, 0, "every interface reference was released");
    });
}

#[test]
fn adlx_a_kept_curve_outlives_the_backend_and_the_next_start_gives_the_cards_own_back() {
    let path = temp_file("adlx-keep");
    let mut amd = open_fake(Some(path.clone()));
    amd.set_duty(0, 0, 60.0).unwrap();
    assert_eq!(amd.keep_curve(0, 0, &keep_it()), Ok(5));
    assert!(amd.is_controlled(0, 0), "still on record, so a crash or the next start can undo it");
    amd.restore_all();
    w(|w| assert_ne!(w.states, stock_tuples(), "restore_all leaves a kept fan alone"));
    drop(amd);
    w(|w| {
        assert_ne!(w.states, stock_tuples(), "the curve stays on the card after the backend is gone");
        assert!(w.terminated, "ADLX is terminated");
        assert_eq!(w.live, 0, "every interface reference was released");
    });
    assert!(path.exists(), "the card's own curve is still on record");

    let mut next = Amd::from_session(attach_session(), Some(path.clone())).unwrap();
    assert!(!next.is_controlled(0, 0));
    assert!(next.force_default(0, 0));
    w(|w| {
        assert_eq!(w.states, stock_tuples());
        assert!(w.zero);
    });
    assert!(!path.exists());
    drop(next);
}

#[test]
fn adlx_a_card_without_fan_control_has_nothing_to_keep() {
    let mut amd = open_fake(None);
    assert!(amd.keep_curve(0, 3, &keep_it()).is_err(), "no such fan");
    assert!(amd.keep_curve(9, 0, &keep_it()).is_err(), "no such card");
}

#[test]
fn adlx_no_leaks_when_nothing_was_controlled() {
    let amd = open_fake(None);
    let _ = GpuBackend::read(&amd, 0);
    let _ = amd.report();
    drop(amd);
    w(|w| {
        assert_eq!(w.live, 0);
        assert!(w.terminated);
        assert_eq!(w.commits, 0, "reading never writes");
    });
}

#[test]
fn adlx_a_crashed_session_is_undone_on_the_next_start() {
    let path = temp_file("adlx-crash");
    let mut first = open_fake(Some(path.clone()));
    first.set_duty(0, 0, 35.0).unwrap();
    assert!(path.exists());
    // The process dies here: nothing is released or restored.
    std::mem::forget(first);
    w(|w| assert_ne!(w.states, stock_tuples()));

    // A new session on the same card (the world is untouched; only the session is new).
    let mut second = Amd::from_session(attach_session(), Some(path.clone())).unwrap();
    assert!(!second.is_controlled(0, 0));
    assert!(second.force_default(0, 0));
    w(|w| {
        assert_eq!(w.states, stock_tuples());
        assert!(w.zero);
    });
    assert!(!path.exists());
    drop(second);
}

#[test]
fn adlx_without_the_newer_interface_still_works() {
    // Older drivers lack IADLXManualFanTuning1 (factory defaults).
    let mut amd = {
        let session = fake_session();
        w(|w| w.has_v1 = false);
        Amd::from_session(session, None).unwrap()
    };
    amd.set_duty(0, 0, 40.0).unwrap();
    assert!(amd.restore(0, 0));
    w(|w| assert_eq!(w.states, stock_tuples()));
    // A crash with no record on disk and no factory curve from the driver: the
    // next session replaces our flat curve with a plain rising one.
    amd.set_duty(0, 0, 40.0).unwrap();
    std::mem::forget(amd);
    let mut second = Amd::from_session(attach_session(), None).unwrap();
    assert!(second.force_default(0, 0));
    let plain: Vec<(i32, i32)> = generic_curve(5, lim()).unwrap().iter().map(|p| (p.temp, p.speed)).collect();
    w(|w| assert_eq!(w.states, plain));
}

#[test]
fn adlx_a_card_without_fan_tuning_is_sensors_only() {
    let mut amd = {
        let session = fake_session();
        w(|w| w.gpus[0].fan_tuning = false);
        Amd::from_session(session, None).unwrap()
    };
    let d = &amd.gpus()[0];
    assert!(!d.can_control);
    assert_eq!(d.fan_count, 1, "the fan still reports its speed");
    assert!(d.note.contains("does not offer fan control"), "{}", d.note);
    assert!(amd.set_duty(0, 0, 50.0).is_err());
    assert_eq!(GpuBackend::read(&amd, 0).fans[0].1, Some(1200));
}

#[test]
fn adlx_report_has_the_facts_a_tester_needs() {
    let amd = open_fake(None);
    let text = amd.report().join("\n");
    for needle in [
        "version",
        "AMD Radeon RX 9060 XT",
        "manual fan tuning supported: true",
        "fan tuning ranges: speed 0-100 %",
        "current fan curve (5 points)",
        "factory fan curve",
        "zero-RPM mode: supported, on",
        "fan speed range: 0-3000 RPM",
        "video memory: 16384 MB",
    ] {
        assert!(text.contains(needle), "report lacks {needle:?}:\n{text}");
    }
}
