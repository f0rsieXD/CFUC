// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! AMD Radeon sensors and fan control through ADLX, AMD's current driver
//! interface (`amdadlx64.dll`, installed with the Radeon driver).
//!
//! The interface declarations below were written from the headers of AMD's
//! MIT-licensed ADLX SDK (see NOTICE.md). Nothing from AMD is bundled; the
//! driver's own DLL is loaded at run time, exactly like NVML on NVIDIA.
//!
//! ## How fan control works
//!
//! Current Radeon drivers have no "set the fan to 40 %" call. They only accept
//! a fan *curve* (usually five temperature/speed points), and once that
//! feature exists the older percent-based calls are switched off. So a fixed
//! duty is emulated with a flat curve at that duty, plus a safety ramp at the
//! hot end: if CFUC ever stops writing (crash, kill, power loss to the app),
//! the driver still ramps the fan up on its own as the card heats.
//!
//! CFUC also switches the card's Zero-RPM mode off while it holds the fan
//! (otherwise the card would ignore the requested speed at low temperatures),
//! and puts the original curve and Zero-RPM state back when it lets go. The
//! original is written to `fan-restore-amd.json` first, so a crashed session
//! can be undone on the next start. `ResetToFactory` is never called: it
//! would also wipe the user's overclock and undervolt.
//!
//! This backend has been tested against a simulated driver only; it has not
//! yet run on a real Radeon card (the author has none).

use super::gpu::{GpuBackend, GpuDesc, GpuKeep, GpuReadings, Vendor};
use super::smartfan::fit_count;
use super::win::wide;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const API_NAME: &str = "AMD driver interface (ADLX)";

/// Models a tester has run fan control on, with what they confirmed. A card
/// that is not listed here is still supported, just not yet tested.
const TESTED_MODELS: &[(&str, &str)] =
    &[("RX 5700 XT", "a tester confirmed a fixed 100 % fan speed and the return to automatic on this model")];

fn tested_note(card_name: &str) -> Option<&'static str> {
    let name = card_name.to_ascii_uppercase();
    TESTED_MODELS.iter().find(|(model, _)| name.contains(model)).map(|(_, note)| *note)
}

// ---------------------------------------------------------------------------------------------
// Fan curve logic (pure, independent of the driver)
// ---------------------------------------------------------------------------------------------

/// One point of a fan curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    /// Degrees Celsius.
    pub temp: i32,
    /// Fan speed in percent.
    pub speed: i32,
}

/// What the card accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub speed: (i32, i32),
    pub temp: (i32, i32),
}

/// The safety ramp reaches full speed at this temperature (or the card's
/// highest accepted one, if lower) ...
const RAMP_END: i32 = 95;
/// ... and starts this many degrees before.
const RAMP_SPAN: i32 = 20;
/// Requested duties are rounded to this step, so a drifting target does not
/// reprogram the driver every second.
const DUTY_STEP: f32 = 2.0;
/// How often the curve in the driver is compared with what was written.
const VERIFY_EVERY: Duration = Duration::from_secs(10);
/// After a failed write, wait this long before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(30);

impl Limits {
    pub fn valid(&self) -> bool {
        self.speed.0 <= self.speed.1 && self.temp.0 < self.temp.1 && self.speed.1 > 0
    }
}

/// A curve that holds `duty` percent up to the start of the safety ramp, then
/// climbs to the card's maximum. `n` is the number of points the driver uses.
/// Temperatures strictly increase, as the driver requires.
pub fn flat_curve(n: usize, limits: Limits, duty: i32) -> Option<Vec<Point>> {
    if n < 2 || !limits.valid() {
        return None;
    }
    let (smin, smax) = limits.speed;
    let (tmin, tmax) = limits.temp;
    let duty = duty.clamp(smin, smax);
    let hot_end = tmax.min(RAMP_END);
    let points = n as i32;
    if hot_end - tmin < points - 1 {
        return None; // not enough whole degrees for strictly increasing points
    }
    let hot_start = (hot_end - RAMP_SPAN).max(tmin + points - 2).min(hot_end - 1);
    let mut out = Vec::with_capacity(n);
    for i in 0..n - 1 {
        let temp = if n == 2 {
            tmin
        } else {
            let span = (hot_start - tmin) as f32;
            tmin + (span * i as f32 / (n - 2) as f32).round() as i32
        };
        out.push(Point { temp, speed: duty });
    }
    out.push(Point { temp: hot_end, speed: smax });
    debug_assert!(out.windows(2).all(|w| w[0].temp < w[1].temp));
    Some(out)
}

/// True when `points` has the shape `flat_curve` produces, which means a
/// previous CFUC session left it behind.
pub fn looks_like_ours(points: &[Point], limits: Limits) -> bool {
    let Some((last, rest)) = points.split_last() else { return false };
    if rest.is_empty() {
        return false;
    }
    last.speed == limits.speed.1
        && last.temp == limits.temp.1.min(RAMP_END)
        && rest.iter().all(|p| p.speed == rest[0].speed)
        && rest[0].temp == limits.temp.0
}

/// A plain curve for when a card's real default cannot be found: quiet at the
/// bottom, full speed at the top.
pub fn generic_curve(n: usize, limits: Limits) -> Option<Vec<Point>> {
    if n < 2 || !limits.valid() {
        return None;
    }
    let (smin, smax) = limits.speed;
    let (tmin, tmax) = limits.temp;
    let lo = tmin.max(40).min(tmax - 1);
    let hi = tmax.min(RAMP_END).max(lo + 1);
    let steps = (n - 1) as f32;
    let mut out: Vec<Point> = (0..n)
        .map(|i| {
            let f = i as f32 / steps;
            Point {
                temp: lo + ((hi - lo) as f32 * f).round() as i32,
                speed: smin + ((smax - smin) as f32 * f).round() as i32,
            }
        })
        .collect();
    // Rounding must not produce equal temperatures.
    for i in 1..out.len() {
        if out[i].temp <= out[i - 1].temp {
            out[i].temp = out[i - 1].temp + 1;
        }
    }
    (out.last()?.temp <= tmax).then_some(out)
}

/// The curve a card is left running when CFUC closes with "keep fan curves"
/// on: the user's own points, cleaned up for the driver (inside its ranges,
/// temperatures strictly rising, speeds never falling, never below `floor`),
/// plus the rail that CFUC's own thermal limit would have supplied: full speed
/// from `critical` on. A curve that ends below that keeps its last speed up to
/// just before it, as CFUC's own curve does. Cut down to `n` points (the number
/// the driver takes) by dropping the bends that matter least. `None` when the
/// curve has no usable point or the card's temperature range is too narrow.
pub fn kept_curve(n: usize, limits: Limits, curve: &[[f32; 2]], floor: f32, critical: f32) -> Option<Vec<Point>> {
    if n < 2 || !limits.valid() {
        return None;
    }
    let (smin, smax) = limits.speed;
    let (tmin, tmax) = limits.temp;
    if tmax - tmin < n as i32 {
        return None;
    }
    let lo = (floor.max(0.0).ceil() as i32).clamp(smin, smax);
    let crit = (critical.floor() as i32).clamp(tmin + 2, tmax);
    let mut pts: Vec<(f32, f32)> = curve
        .iter()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .map(|p| (p[0].clamp(tmin as f32, tmax as f32), p[1].clamp(lo as f32, smax as f32)))
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut clean: Vec<(f32, f32)> = Vec::new();
    for (t, d) in pts {
        match clean.last_mut() {
            Some(last) if (last.0 - t).abs() < 0.5 => last.1 = last.1.max(d),
            _ => clean.push((t, d)),
        }
    }
    let mut peak = lo as f32;
    for p in &mut clean {
        peak = peak.max(p.1);
        p.1 = peak;
    }
    let first = *clean.first()?;
    // Below the first point its speed holds; say so at the card's lowest temperature.
    if first.0 > tmin as f32 + 0.5 {
        clean.insert(0, (tmin as f32, first.1));
    }
    // Full speed from the critical temperature on, and until just before it the
    // speed the curve has there (its last speed, if it ends sooner).
    let rail = crit as f32 - 1.0;
    let hold = clean
        .windows(2)
        .find(|w| rail <= w[1].0)
        .map(|w| if rail <= w[0].0 { w[0].1 } else { w[0].1 + (w[1].1 - w[0].1) * (rail - w[0].0) / (w[1].0 - w[0].0) })
        .unwrap_or_else(|| clean.last().map_or(lo as f32, |p| p.1));
    clean.retain(|p| p.0 < rail);
    clean.push((rail, hold));
    clean.push((crit as f32, smax as f32));
    let fitted = fit_count(clean, n);
    // Whole degrees, strictly rising, inside what the card accepts.
    let mut temps: Vec<i32> = fitted.iter().map(|p| p.0.round() as i32).collect();
    temps[0] = temps[0].max(tmin);
    for i in 1..n {
        temps[i] = temps[i].max(temps[i - 1] + 1);
    }
    if temps[n - 1] > tmax {
        temps[n - 1] = tmax;
        for i in (0..n - 1).rev() {
            temps[i] = temps[i].min(temps[i + 1] - 1);
        }
    }
    if temps[0] < tmin {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut speed = lo;
    for (t, p) in temps.iter().zip(&fitted) {
        speed = speed.max((p.1.round() as i32).clamp(lo, smax));
        out.push(Point { temp: *t, speed });
    }
    debug_assert!(out.windows(2).all(|w| w[0].temp < w[1].temp));
    Some(out)
}

pub fn quantize(duty: f32, limits: Limits) -> i32 {
    let q = ((duty / DUTY_STEP).round() * DUTY_STEP) as i32;
    q.clamp(limits.speed.0, limits.speed.1)
}

/// Why the driver refused a curve.
#[derive(Debug, PartialEq, Eq)]
pub enum TuneError {
    /// The driver's one-click tuning is active and has to be reset in AMD
    /// Software before manual fan curves are accepted.
    ResetNeeded,
    Failed(String),
}

impl std::fmt::Display for TuneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TuneError::ResetNeeded => f.write_str(
                "AMD Software has automatic tuning switched on; reset tuning in AMD Software (Performance > Tuning) to allow fan control",
            ),
            TuneError::Failed(s) => f.write_str(s),
        }
    }
}

/// The few things CFUC needs from a card's fan tuning interface.
pub trait FanTuner: Send {
    fn limits(&mut self) -> Result<Limits, String>;
    fn read_points(&mut self) -> Result<Vec<Point>, String>;
    fn write_points(&mut self, points: &[Point]) -> Result<(), TuneError>;
    /// `None` when the card has no Zero-RPM mode.
    fn zero_rpm(&mut self) -> Option<bool>;
    fn set_zero_rpm(&mut self, on: bool) -> Result<(), String>;
    /// The driver's own factory curve and Zero-RPM setting, when it can tell.
    fn default_points(&mut self) -> Option<Vec<Point>>;
    fn default_zero_rpm(&mut self) -> Option<bool>;
}

/// What a card was doing before CFUC took over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    points: Vec<Point>,
    zero_rpm: Option<bool>,
    /// The curve CFUC left in the card when it closed with "keep fan curves"
    /// on. A later start that finds exactly this curve there knows it is not the
    /// user's own and keeps the original above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<Vec<Point>>,
}

type SavedFile = BTreeMap<String, Saved>;

fn read_saved(path: &Path) -> SavedFile {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn update_saved(path: &Path, key: &str, value: Option<&Saved>) {
    let mut all = read_saved(path);
    match value {
        Some(v) => {
            all.insert(key.to_string(), v.clone());
        }
        None => {
            all.remove(key);
        }
    }
    if all.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if serde_json::to_string(&all).is_ok_and(|t| std::fs::write(&tmp, t).is_ok()) {
        let _ = std::fs::rename(&tmp, path);
    }
}

struct Held {
    duty: i32,
    /// When the curve in the driver was last confirmed to be ours.
    checked: Instant,
}

/// Takes one card's fan over, holds it at a duty, and hands it back.
pub struct FanControl {
    tuner: Box<dyn FanTuner>,
    key: String,
    limits: Limits,
    saved_path: Option<PathBuf>,
    original: Option<Saved>,
    held: Option<Held>,
    retry_at: Option<(Instant, String)>,
    /// The card was left on a curve of its own for after CFUC closes: it is
    /// not handed back by [`FanControl::finish`], only by an explicit restore
    /// (or, after a restart, by the record in `saved_path`).
    kept: bool,
}

impl FanControl {
    pub fn new(mut tuner: Box<dyn FanTuner>, key: String, saved_path: Option<PathBuf>) -> Result<Self, String> {
        let limits = tuner.limits()?;
        if !limits.valid() {
            return Err("the driver reported an unusable fan speed range".into());
        }
        Ok(Self { tuner, key, limits, saved_path, original: None, held: None, retry_at: None, kept: false })
    }

    pub fn is_kept(&self) -> bool {
        self.kept
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn is_controlled(&self) -> bool {
        self.original.is_some()
    }

    /// The duty CFUC is holding, if it is holding one.
    pub fn duty(&self) -> Option<f32> {
        self.held.as_ref().map(|h| h.duty as f32)
    }

    fn take_over(&mut self) -> Result<(), String> {
        let mut points = self.tuner.read_points()?;
        let mut zero_rpm = self.tuner.zero_rpm();
        if points.len() < 2 {
            return Err("the driver returned no fan curve".into());
        }
        // A curve of our own shape means an earlier session ended without
        // cleaning up; do not treat it as the user's setting. (A factory curve
        // with a different number of points could not be written back.)
        // The curve a previous session left on purpose (it is on record): the
        // record still holds the user's own curve, which is what counts.
        let left_on_purpose = self
            .saved_path
            .as_deref()
            .and_then(|p| read_saved(p).remove(&self.key))
            .filter(|r| r.kept.as_deref() == Some(points.as_slice()));
        if let Some(record) = left_on_purpose {
            points = record.points;
            zero_rpm = record.zero_rpm;
        } else if looks_like_ours(&points, self.limits) {
            if let Some(stock) = self.tuner.default_points().filter(|s| s.len() == points.len()) {
                points = stock;
                zero_rpm = self.tuner.default_zero_rpm().or(zero_rpm);
            }
        }
        let saved = Saved { points, zero_rpm, kept: None };
        // Written before anything is changed, so a crash cannot lose it.
        if let Some(path) = &self.saved_path {
            update_saved(path, &self.key, Some(&saved));
        }
        if saved.zero_rpm == Some(true) {
            // Without this the card keeps the fan stopped at low temperatures no
            // matter what curve is set.
            let _ = self.tuner.set_zero_rpm(false);
        }
        self.original = Some(saved);
        Ok(())
    }

    /// Holds the fan at `duty` percent.
    pub fn set_duty_at(&mut self, now: Instant, duty: f32) -> Result<(), String> {
        if let Some((until, why)) = &self.retry_at {
            if now < *until {
                return Err(why.clone());
            }
            self.retry_at = None;
        }
        let result = self.hold(now, duty);
        if let Err(why) = &result {
            self.retry_at = Some((now + RETRY_AFTER, why.clone()));
            if self.held.is_none() {
                // Nothing was ever written, so the card still has its own curve:
                // give back what was taken (Zero-RPM mode) instead of half holding it.
                self.abandon();
            }
        }
        result
    }

    /// Undoes `take_over` when no curve of ours was ever written.
    fn abandon(&mut self) {
        let Some(original) = self.original.take() else { return };
        if let Some(zero_rpm) = original.zero_rpm {
            let _ = self.tuner.set_zero_rpm(zero_rpm);
        }
        if let Some(path) = &self.saved_path {
            update_saved(path, &self.key, None);
        }
    }

    fn hold(&mut self, now: Instant, duty: f32) -> Result<(), String> {
        let q = quantize(duty, self.limits);
        if self.original.is_none() {
            self.take_over()?;
        }
        let n = self.original.as_ref().map_or(0, |o| o.points.len());
        let want = flat_curve(n, self.limits, q).ok_or("the driver's fan curve cannot hold a fixed speed")?;
        if let Some(h) = &mut self.held {
            if h.duty == q && now.duration_since(h.checked) < VERIFY_EVERY {
                return Ok(());
            }
            // Due for a check: has anything (AMD Software, a driver reset, resume
            // from sleep) changed the curve behind our back?
            if h.duty == q && self.tuner.read_points().is_ok_and(|p| p == want) {
                h.checked = now;
                return Ok(());
            }
        }
        self.tuner.write_points(&want).map_err(|e| e.to_string())?;
        self.held = Some(Held { duty: q, checked: now });
        self.kept = false;
        Ok(())
    }

    /// Leaves the card running the fan setup on a curve of its own after CFUC
    /// closes: a fixed speed as the flat curve that holds it, or the user's
    /// curve cut down to the points the driver takes. The card's original curve
    /// stays on record, so the next start (or [`FanControl::restore`]) can give
    /// it back. Returns the number of points the card's curve has. On failure the
    /// card is left as it was before the attempt (still held, if it was held).
    pub fn keep(&mut self, now: Instant, keep: &GpuKeep) -> Result<usize, String> {
        let was_held = self.held.is_some();
        let result = self.keep_inner(now, keep);
        if result.is_err() && !was_held && self.original.is_some() && !self.kept {
            // Nothing of ours was ever written: hand back what was taken (Zero-RPM mode).
            self.abandon();
        }
        result
    }

    fn keep_inner(&mut self, now: Instant, keep: &GpuKeep) -> Result<usize, String> {
        if self.original.is_none() {
            self.take_over()?;
        }
        let original = self.original.clone().ok_or("the card is not under CFUC's control")?;
        let n = original.points.len();
        let (want, may_stop) = match keep {
            GpuKeep::Fixed { duty } => {
                // Held already, normally; this also writes it if it is not.
                self.hold(now, *duty)?;
                let q = quantize(*duty, self.limits);
                (flat_curve(n, self.limits, q).ok_or("the driver's fan curve cannot hold a fixed speed")?, false)
            }
            GpuKeep::Curve { points, floor, may_stop, critical } => {
                let want = kept_curve(n, self.limits, points, *floor, *critical)
                    .ok_or("the card's fan curve cannot take this curve (not enough usable points)")?;
                self.tuner.write_points(&want).map_err(|e| e.to_string())?;
                (want, *may_stop)
            }
        };
        // The card must show what was written, or the driver changed it on the way.
        let near = |a: &Point, b: &Point| (a.temp - b.temp).abs() <= 2 && (a.speed - b.speed).abs() <= 2;
        let stuck = self.tuner.read_points().is_ok_and(|p| p.len() == want.len() && p.iter().zip(&want).all(|(a, b)| near(a, b)));
        if !stuck {
            self.restore();
            return Err("the driver did not keep the curve written to it".into());
        }
        if may_stop && original.zero_rpm == Some(true) {
            // The fan may stop at low temperatures again, as the card does on its own.
            let _ = self.tuner.set_zero_rpm(true);
        }
        if let Some(path) = &self.saved_path {
            update_saved(path, &self.key, Some(&Saved { kept: Some(want.clone()), ..original }));
        }
        self.held = None;
        self.kept = true;
        Ok(want.len())
    }

    /// What is done to a fan when CFUC ends: handed back, unless it was left
    /// on a curve of its own on purpose.
    pub fn finish(&mut self) -> bool {
        if self.kept { true } else { self.restore() }
    }

    /// Gives the fan back: the original curve and Zero-RPM mode.
    pub fn restore(&mut self) -> bool {
        let Some(original) = self.original.clone() else { return true };
        if self.tuner.write_points(&original.points).is_err() {
            return false; // keep what we know; the next attempt (or the next start) retries
        }
        if let Some(zr) = original.zero_rpm {
            let _ = self.tuner.set_zero_rpm(zr);
        }
        self.original = None;
        self.held = None;
        self.retry_at = None;
        self.kept = false;
        if let Some(path) = &self.saved_path {
            update_saved(path, &self.key, None);
        }
        true
    }

    /// Gives the fan back after a session that never got to. Uses what that
    /// session recorded, else the driver's factory curve, else a plain curve.
    pub fn force_default(&mut self) -> bool {
        if self.original.is_some() {
            return self.restore();
        }
        let recorded = self.saved_path.as_deref().and_then(|p| read_saved(p).remove(&self.key));
        let (points, zero_rpm) = match recorded {
            Some(s) => (Some(s.points), s.zero_rpm),
            None => (self.tuner.default_points(), self.tuner.default_zero_rpm()),
        };
        let n = match self.tuner.read_points() {
            Ok(p) if p.len() >= 2 => p.len(),
            _ => points.as_ref().map_or(0, Vec::len),
        };
        let points = match points.filter(|p| p.len() == n) {
            Some(p) => p,
            None => match generic_curve(n, self.limits) {
                Some(p) => p,
                None => return false,
            },
        };
        if self.tuner.write_points(&points).is_err() {
            return false;
        }
        if let Some(zr) = zero_rpm {
            let _ = self.tuner.set_zero_rpm(zr);
        }
        self.held = None;
        self.kept = false;
        if let Some(path) = &self.saved_path {
            update_saved(path, &self.key, None);
        }
        true
    }
}

// ---------------------------------------------------------------------------------------------
// ADLX bindings
// ---------------------------------------------------------------------------------------------

type P = *mut c_void;
/// ADLX_RESULT
type R = i32;
type Pad = *const c_void;
type Sys<T> = unsafe extern "system" fn(P, T) -> R;

const ADLX_OK: R = 0;
const ADLX_ALREADY_ENABLED: R = 1;
const ADLX_ALREADY_INITIALIZED: R = 2;
const ADLX_FAIL: R = 3;
const ADLX_BAD_VER: R = 5;
const ADLX_ADL_INIT_ERROR: R = 8;
const ADLX_NOT_FOUND: R = 9;
const ADLX_RESET_NEEDED: R = 18;
/// ADLX_GPU_TYPE: GPUTYPE_INTEGRATED
const GPUTYPE_INTEGRATED: i32 = 1;
/// ADLX_FULL_VERSION of the SDK these declarations come from: 2.0.0.125.
const ADLX_FULL_VERSION: u64 = (2u64 << 48) | 125;

fn ok(r: R) -> bool {
    matches!(r, ADLX_OK | ADLX_ALREADY_ENABLED | ADLX_ALREADY_INITIALIZED)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct IntRange {
    min: i32,
    max: i32,
    step: i32,
}

// Every interface except IADLXSystem starts with these three methods.
#[repr(C)]
#[allow(dead_code)]
struct BaseVtbl {
    acquire: unsafe extern "system" fn(P) -> i32,
    release: unsafe extern "system" fn(P) -> i32,
    query_interface: unsafe extern "system" fn(P, *const u16, *mut P) -> R,
}

// Slots are listed in the exact order of the SDK's C vtables (adlx_*.h);
// slots this program does not call are `Pad` placeholders. `tools/check-adlx.ps1`
// compares this file with the headers.

#[repr(C)]
#[allow(dead_code)]
struct SystemVtbl {
    get_hybrid_graphics_type: Pad,
    get_gpus: Sys<*mut P>,
    query_interface: Pad,
    get_displays_services: Pad,
    get_desktops_services: Pad,
    get_gpus_changed_handling: Pad,
    enable_log: Pad,
    get_3d_settings_services: Pad,
    get_gpu_tuning_services: Sys<*mut P>,
    get_performance_monitoring_services: Sys<*mut P>,
}

#[repr(C)]
#[allow(dead_code)]
struct ListVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    size: unsafe extern "system" fn(P) -> u32,
    empty: Pad,
    begin: Pad,
    end: Pad,
    at: Pad,
    clear: Pad,
    remove_back: Pad,
    add_back: Pad,
    /// At_GPUList / At_ManualFanTuningStateList
    at_typed: unsafe extern "system" fn(P, u32, *mut P) -> R,
}

#[repr(C)]
#[allow(dead_code)]
struct GpuVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    vendor_id: Pad,
    asic_family_type: Pad,
    gpu_type: Sys<*mut i32>,
    is_external: Pad,
    name: Sys<*mut *const c_char>,
    driver_path: Pad,
    pnp_string: Sys<*mut *const c_char>,
    has_desktops: Pad,
    total_vram: Sys<*mut u32>,
    vram_type: Pad,
    bios_info: Pad,
    device_id: Pad,
    revision_id: Pad,
    sub_system_id: Pad,
    sub_system_vendor_id: Pad,
    unique_id: Sys<*mut i32>,
}

#[repr(C)]
#[allow(dead_code)]
struct TuningServicesVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    get_gpu_tuning_changed_handling: Pad,
    is_at_factory: Pad,
    reset_to_factory: Pad,
    is_supported_auto_tuning: Pad,
    is_supported_preset_tuning: Pad,
    is_supported_manual_gfx_tuning: Pad,
    is_supported_manual_vram_tuning: Pad,
    is_supported_manual_fan_tuning: unsafe extern "system" fn(P, P, *mut u8) -> R,
    is_supported_manual_power_tuning: Pad,
    get_auto_tuning: Pad,
    get_preset_tuning: Pad,
    get_manual_gfx_tuning: Pad,
    get_manual_vram_tuning: Pad,
    get_manual_fan_tuning: unsafe extern "system" fn(P, P, *mut P) -> R,
    get_manual_power_tuning: Pad,
}

#[repr(C)]
#[allow(dead_code)]
struct FanTuningVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    get_fan_tuning_ranges: unsafe extern "system" fn(P, *mut IntRange, *mut IntRange) -> R,
    get_fan_tuning_states: Sys<*mut P>,
    get_empty_fan_tuning_states: Pad,
    is_valid_fan_tuning_states: unsafe extern "system" fn(P, P, *mut i32) -> R,
    set_fan_tuning_states: Sys<P>,
    is_supported_zero_rpm: Sys<*mut u8>,
    get_zero_rpm_state: Sys<*mut u8>,
    set_zero_rpm_state: unsafe extern "system" fn(P, u8) -> R,
    is_supported_min_acoustic_limit: Pad,
    get_min_acoustic_limit_range: Pad,
    get_min_acoustic_limit: Pad,
    set_min_acoustic_limit: Pad,
    is_supported_min_fan_speed: Pad,
    get_min_fan_speed_range: Pad,
    get_min_fan_speed: Pad,
    set_min_fan_speed: Pad,
    is_supported_target_fan_speed: Pad,
    get_target_fan_speed_range: Pad,
    get_target_fan_speed: Pad,
    set_target_fan_speed: Pad,
    // IADLXManualFanTuning1 only:
    get_default_fan_tuning_states: Sys<*mut P>,
    get_min_acoustic_limit_default: Pad,
    get_min_fan_speed_default: Pad,
    get_target_fan_speed_default: Pad,
    get_default_zero_rpm_state: Sys<*mut u8>,
}

#[repr(C)]
#[allow(dead_code)]
struct FanStateVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    get_fan_speed: Sys<*mut i32>,
    set_fan_speed: unsafe extern "system" fn(P, i32) -> R,
    get_temperature: Sys<*mut i32>,
    set_temperature: unsafe extern "system" fn(P, i32) -> R,
}

#[repr(C)]
#[allow(dead_code)]
struct PerfVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    get_sampling_interval_range: Pad,
    set_sampling_interval: Pad,
    get_sampling_interval: Pad,
    get_max_performance_metrics_history_size_range: Pad,
    set_max_performance_metrics_history_size: Pad,
    get_max_performance_metrics_history_size: Pad,
    clear_performance_metrics_history: Pad,
    get_current_performance_metrics_history_size: Pad,
    start_performance_metrics_tracking: Pad,
    stop_performance_metrics_tracking: Pad,
    get_all_metrics_history: Pad,
    get_gpu_metrics_history: Pad,
    get_system_metrics_history: Pad,
    get_fps_history: Pad,
    get_current_all_metrics: Pad,
    get_current_gpu_metrics: unsafe extern "system" fn(P, P, *mut P) -> R,
    get_current_system_metrics: Pad,
    get_current_fps: Pad,
    get_supported_gpu_metrics: unsafe extern "system" fn(P, P, *mut P) -> R,
}

#[repr(C)]
#[allow(dead_code)]
struct MetricsVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    time_stamp: Pad,
    gpu_usage: Sys<*mut f64>,
    gpu_clock_speed: Pad,
    gpu_vram_clock_speed: Pad,
    gpu_temperature: Sys<*mut f64>,
    gpu_hotspot_temperature: Sys<*mut f64>,
    gpu_power: Sys<*mut f64>,
    gpu_total_board_power: Sys<*mut f64>,
    gpu_fan_speed: Sys<*mut i32>,
    gpu_vram: Pad,
    gpu_voltage: Pad,
    gpu_intake_temperature: Pad,
}

#[repr(C)]
#[allow(dead_code)]
struct MetricsSupportVtbl {
    acquire: Pad,
    release: Pad,
    query_interface: Pad,
    is_supported_gpu_usage: Sys<*mut u8>,
    is_supported_gpu_clock_speed: Pad,
    is_supported_gpu_vram_clock_speed: Pad,
    is_supported_gpu_temperature: Sys<*mut u8>,
    is_supported_gpu_hotspot_temperature: Sys<*mut u8>,
    is_supported_gpu_power: Sys<*mut u8>,
    is_supported_gpu_total_board_power: Sys<*mut u8>,
    is_supported_gpu_fan_speed: Sys<*mut u8>,
    is_supported_gpu_vram: Pad,
    is_supported_gpu_voltage: Pad,
    get_gpu_usage_range: Pad,
    get_gpu_clock_speed_range: Pad,
    get_gpu_vram_clock_speed_range: Pad,
    get_gpu_temperature_range: Pad,
    get_gpu_hotspot_temperature_range: Pad,
    get_gpu_power_range: Pad,
    get_gpu_fan_speed_range: unsafe extern "system" fn(P, *mut i32, *mut i32) -> R,
}

/// The vtable of an interface pointer.
unsafe fn vt<'a, V>(p: P) -> &'a V {
    &**(p as *const *const V)
}

/// An ADLX interface pointer this program owns one reference to.
struct Iface(P);

// ADLX interfaces are used from the engine thread only; the pointers are opaque tokens.
unsafe impl Send for Iface {}

impl Iface {
    fn new(p: P) -> Option<Self> {
        (!p.is_null()).then_some(Self(p))
    }
    unsafe fn query(&self, iid: &str) -> Option<Iface> {
        let id = wide(iid);
        let mut out: P = null_mut();
        let r = (vt::<BaseVtbl>(self.0).query_interface)(self.0, id.as_ptr(), &mut out);
        if ok(r) { Iface::new(out) } else { None }
    }
}

impl Drop for Iface {
    fn drop(&mut self) {
        unsafe {
            (vt::<BaseVtbl>(self.0).release)(self.0);
        }
    }
}

/// Calls a getter `fn(this, *mut T) -> ADLX_RESULT`; `None` unless it succeeded.
macro_rules! get {
    ($p:expr, $vtbl:ty, $method:ident, $ty:ty) => {{
        let mut v: $ty = Default::default();
        #[allow(unused_unsafe)]
        let r = unsafe { (vt::<$vtbl>($p).$method)($p, &mut v) };
        if ok(r) { Some(v) } else { None }
    }};
}

fn flag(p: P, f: impl FnOnce(P, *mut u8) -> R) -> bool {
    let mut v = 0u8;
    ok(f(p, &mut v)) && v != 0
}

unsafe fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = CStr::from_ptr(p).to_string_lossy().trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// ADLX connection: the loaded DLL and the services every card shares.
pub struct Session {
    lib: HMODULE,
    terminate: Option<unsafe extern "system" fn() -> R>,
    system: P,
    tuning: Option<Iface>,
    perf: Option<Iface>,
    /// Initialised although the driver is older than the SDK these
    /// declarations come from; some features may be missing.
    pub incompatible: bool,
    pub version: String,
}

unsafe impl Send for Session {}

type InitFn = unsafe extern "system" fn(u64, *mut P) -> R;

unsafe fn sym<T: Copy>(lib: HMODULE, name: &[u8]) -> Option<T> {
    debug_assert_eq!(name.last(), Some(&0));
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
    let p = GetProcAddress(lib, name.as_ptr())?;
    Some(std::mem::transmute_copy(&p))
}

impl Session {
    pub fn open() -> Result<Self, String> {
        let path = wide("amdadlx64.dll");
        let lib = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if lib.is_null() {
            return Err("no AMD graphics driver found (amdadlx64.dll missing)".into());
        }
        unsafe {
            let init: Option<InitFn> = sym(lib, b"ADLXInitialize\0");
            let init_old: Option<InitFn> = sym(lib, b"ADLXInitializeWithIncompatibleDriver\0");
            let terminate: Option<unsafe extern "system" fn() -> R> = sym(lib, b"ADLXTerminate\0");
            let query_version: Option<unsafe extern "system" fn(*mut *const c_char) -> R> = sym(lib, b"ADLXQueryVersion\0");
            let (Some(init), Some(terminate)) = (init, terminate) else {
                FreeLibrary(lib);
                return Err("the installed AMD driver does not provide ADLX".into());
            };
            let mut version = String::new();
            if let Some(q) = query_version {
                let mut s: *const c_char = std::ptr::null();
                if ok(q(&mut s)) {
                    version = cstr(s).unwrap_or_default();
                }
            }
            let mut system: P = null_mut();
            let mut incompatible = false;
            let mut r = init(ADLX_FULL_VERSION, &mut system);
            if r == ADLX_BAD_VER {
                if let Some(old) = init_old {
                    system = null_mut();
                    r = old(ADLX_FULL_VERSION, &mut system);
                    incompatible = true;
                }
            }
            if !ok(r) || system.is_null() {
                FreeLibrary(lib);
                return Err(match r {
                    // What ADLX answers when no Radeon is installed at all.
                    ADLX_FAIL | ADLX_ADL_INIT_ERROR | ADLX_NOT_FOUND => "no AMD graphics card found".to_string(),
                    _ => format!("the AMD driver interface (ADLX) failed to start (code {r})"),
                });
            }
            Ok(Self::attach(lib, Some(terminate), system, incompatible, version))
        }
    }

    /// Wraps an initialised IADLXSystem. Also used to test against a simulated driver.
    unsafe fn attach(lib: HMODULE, terminate: Option<unsafe extern "system" fn() -> R>, system: P, incompatible: bool, version: String) -> Self {
        let sys = vt::<SystemVtbl>(system);
        let mut tuning: P = null_mut();
        let mut perf: P = null_mut();
        let tuning = if ok((sys.get_gpu_tuning_services)(system, &mut tuning)) { Iface::new(tuning) } else { None };
        let perf = if ok((sys.get_performance_monitoring_services)(system, &mut perf)) { Iface::new(perf) } else { None };
        Self { lib, terminate, system, tuning, perf, incompatible, version }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Every interface must be released before ADLX is terminated.
        self.tuning = None;
        self.perf = None;
        unsafe {
            if let Some(t) = self.terminate {
                t();
            }
            if !self.lib.is_null() {
                FreeLibrary(self.lib);
            }
        }
    }
}

/// Fan tuning of one card through IADLXManualFanTuning.
struct AdlxTuner {
    tuning: Iface,
    /// The same object as IADLXManualFanTuning1, when the driver has it (factory defaults).
    tuning1: Option<Iface>,
}

unsafe impl Send for AdlxTuner {}

/// Reads every point of an IADLXManualFanTuningStateList.
fn read_states(list: Iface) -> Result<Vec<Point>, String> {
    unsafe {
        let n = (vt::<ListVtbl>(list.0).size)(list.0);
        if n == 0 || n > 32 {
            return Err(format!("the driver reported {n} fan curve points"));
        }
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let mut p: P = null_mut();
            if !ok((vt::<ListVtbl>(list.0).at_typed)(list.0, i, &mut p)) {
                return Err("could not read the fan curve".into());
            }
            let Some(state) = Iface::new(p) else { return Err("could not read the fan curve".into()) };
            let temp = get!(state.0, FanStateVtbl, get_temperature, i32);
            let speed = get!(state.0, FanStateVtbl, get_fan_speed, i32);
            match (temp, speed) {
                (Some(temp), Some(speed)) => out.push(Point { temp, speed }),
                _ => return Err("could not read a fan curve point".into()),
            }
        }
        Ok(out)
    }
}

impl FanTuner for AdlxTuner {
    fn limits(&mut self) -> Result<Limits, String> {
        let (mut speed, mut temp) = (IntRange::default(), IntRange::default());
        let r = unsafe { (vt::<FanTuningVtbl>(self.tuning.0).get_fan_tuning_ranges)(self.tuning.0, &mut speed, &mut temp) };
        if !ok(r) {
            return Err(format!("could not read the fan tuning ranges (code {r})"));
        }
        Ok(Limits { speed: (speed.min, speed.max), temp: (temp.min, temp.max) })
    }

    fn read_points(&mut self) -> Result<Vec<Point>, String> {
        let mut list: P = null_mut();
        let r = unsafe { (vt::<FanTuningVtbl>(self.tuning.0).get_fan_tuning_states)(self.tuning.0, &mut list) };
        match (ok(r), Iface::new(list)) {
            (true, Some(list)) => read_states(list),
            _ => Err(format!("could not read the fan curve (code {r})")),
        }
    }

    fn write_points(&mut self, points: &[Point]) -> Result<(), TuneError> {
        let fail = |s: &str| TuneError::Failed(s.to_string());
        unsafe {
            let vtbl = vt::<FanTuningVtbl>(self.tuning.0);
            let mut p: P = null_mut();
            let r = (vtbl.get_fan_tuning_states)(self.tuning.0, &mut p);
            let list = match (ok(r), Iface::new(p)) {
                (true, Some(l)) => l,
                _ => return Err(TuneError::Failed(format!("could not read the fan curve (code {r})"))),
            };
            if (vt::<ListVtbl>(list.0).size)(list.0) as usize != points.len() {
                return Err(fail("the fan curve has a different number of points than expected"));
            }
            for (i, pt) in points.iter().enumerate() {
                let mut s: P = null_mut();
                if !ok((vt::<ListVtbl>(list.0).at_typed)(list.0, i as u32, &mut s)) {
                    return Err(fail("could not edit the fan curve"));
                }
                let Some(state) = Iface::new(s) else { return Err(fail("could not edit the fan curve")) };
                let sv = vt::<FanStateVtbl>(state.0);
                if !ok((sv.set_temperature)(state.0, pt.temp)) || !ok((sv.set_fan_speed)(state.0, pt.speed)) {
                    return Err(fail("the driver did not accept a fan curve point"));
                }
            }
            let mut bad = -1i32;
            let r = (vtbl.is_valid_fan_tuning_states)(self.tuning.0, list.0, &mut bad);
            if !ok(r) || bad != -1 {
                return Err(TuneError::Failed(format!("the driver rejected the fan curve (point {bad}, code {r})")));
            }
            match (vtbl.set_fan_tuning_states)(self.tuning.0, list.0) {
                r if ok(r) => Ok(()),
                ADLX_RESET_NEEDED => Err(TuneError::ResetNeeded),
                r => Err(TuneError::Failed(format!("the driver refused the fan curve (code {r})"))),
            }
        }
    }

    fn zero_rpm(&mut self) -> Option<bool> {
        let p = self.tuning.0;
        let v = unsafe { vt::<FanTuningVtbl>(p) };
        if !flag(p, |p, o| unsafe { (v.is_supported_zero_rpm)(p, o) }) {
            return None;
        }
        let mut on = 0u8;
        ok(unsafe { (v.get_zero_rpm_state)(p, &mut on) }).then_some(on != 0)
    }

    fn set_zero_rpm(&mut self, on: bool) -> Result<(), String> {
        let r = unsafe { (vt::<FanTuningVtbl>(self.tuning.0).set_zero_rpm_state)(self.tuning.0, on as u8) };
        if ok(r) { Ok(()) } else { Err(format!("code {r}")) }
    }

    fn default_points(&mut self) -> Option<Vec<Point>> {
        let t1 = self.tuning1.as_ref()?;
        let mut list: P = null_mut();
        let r = unsafe { (vt::<FanTuningVtbl>(t1.0).get_default_fan_tuning_states)(t1.0, &mut list) };
        if !ok(r) {
            return None;
        }
        read_states(Iface::new(list)?).ok()
    }

    fn default_zero_rpm(&mut self) -> Option<bool> {
        let t1 = self.tuning1.as_ref()?;
        get!(t1.0, FanTuningVtbl, get_default_zero_rpm_state, u8).map(|v| v != 0)
    }
}

// ---------------------------------------------------------------------------------------------
// Sensors
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub edge: Option<f32>,
    pub hotspot: Option<f32>,
    pub load: Option<f32>,
    pub power_w: Option<f32>,
    pub rpm: Option<u32>,
}

pub trait Sensors: Send {
    fn read(&self) -> Metrics;
    /// Highest fan speed in RPM, when known (turns RPM into a rough percentage).
    fn max_rpm(&self) -> Option<u32>;
}

fn plausible_temp(t: f64) -> Option<f32> {
    (t > 0.5 && t < 150.0).then_some(t as f32)
}

struct AdlxSensors {
    perf: P,
    gpu: P,
    max_rpm: Option<u32>,
}

unsafe impl Send for AdlxSensors {}

impl Sensors for AdlxSensors {
    fn read(&self) -> Metrics {
        let mut p: P = null_mut();
        let r = unsafe { (vt::<PerfVtbl>(self.perf).get_current_gpu_metrics)(self.perf, self.gpu, &mut p) };
        let Some(m) = (if ok(r) { Iface::new(p) } else { None }) else { return Metrics::default() };
        let power = get!(m.0, MetricsVtbl, gpu_total_board_power, f64)
            .filter(|w| *w > 0.0)
            .or_else(|| get!(m.0, MetricsVtbl, gpu_power, f64).filter(|w| *w > 0.0));
        Metrics {
            edge: get!(m.0, MetricsVtbl, gpu_temperature, f64).and_then(plausible_temp),
            hotspot: get!(m.0, MetricsVtbl, gpu_hotspot_temperature, f64).and_then(plausible_temp),
            load: get!(m.0, MetricsVtbl, gpu_usage, f64).map(|v| v.clamp(0.0, 100.0) as f32),
            power_w: power.map(|w| w as f32),
            rpm: get!(m.0, MetricsVtbl, gpu_fan_speed, i32).filter(|v| *v >= 0).map(|v| v as u32),
        }
    }

    fn max_rpm(&self) -> Option<u32> {
        self.max_rpm
    }
}

// ---------------------------------------------------------------------------------------------
// The backend
// ---------------------------------------------------------------------------------------------

struct Card {
    sensors: Box<dyn Sensors>,
    fan: Option<FanControl>,
    /// Lines for `cfuc-diag`, gathered when the card was opened.
    facts: Vec<String>,
}

pub struct Amd {
    cards: Vec<Card>,
    descs: Vec<GpuDesc>,
    /// Declared last: it must outlive every interface the cards hold.
    session: Option<Session>,
}

impl Amd {
    pub fn open() -> Result<Self, String> {
        let session = Session::open()?;
        let saved = crate::config::config_dir().join("fan-restore-amd.json");
        Self::from_session(session, Some(saved))
    }

    fn from_session(session: Session, saved_path: Option<PathBuf>) -> Result<Self, String> {
        let (cards, descs) = enumerate(&session, saved_path.as_deref());
        if cards.is_empty() {
            return Err("no AMD graphics card found".into());
        }
        Ok(Self { cards, descs, session: Some(session) })
    }
}

/// Opens every AMD card the driver lists.
fn enumerate(session: &Session, saved_path: Option<&Path>) -> (Vec<Card>, Vec<GpuDesc>) {
    let (mut cards, mut descs) = (Vec::new(), Vec::new());
    let mut raw: P = null_mut();
    let r = unsafe { (vt::<SystemVtbl>(session.system).get_gpus)(session.system, &mut raw) };
    let Some(list) = (if ok(r) { Iface::new(raw) } else { None }) else { return (cards, descs) };
    let count = unsafe { (vt::<ListVtbl>(list.0).size)(list.0) };
    for i in 0..count.min(16) {
        let mut g: P = null_mut();
        if !ok(unsafe { (vt::<ListVtbl>(list.0).at_typed)(list.0, i, &mut g) }) {
            continue;
        }
        let Some(gpu) = Iface::new(g) else { continue };
        let (card, desc) = open_card(session, gpu, i, saved_path);
        cards.push(card);
        descs.push(desc);
    }
    (cards, descs)
}

fn open_card(session: &Session, gpu: Iface, index: u32, saved_path: Option<&Path>) -> (Card, GpuDesc) {
    let g = gpu.0;
    let mut facts = Vec::new();
    let name = unsafe {
        let mut s: *const c_char = std::ptr::null();
        if ok((vt::<GpuVtbl>(g).name)(g, &mut s)) { cstr(s) } else { None }
    }
    .unwrap_or_else(|| format!("AMD GPU {index}"));
    let integrated = get!(g, GpuVtbl, gpu_type, i32) == Some(GPUTYPE_INTEGRATED);
    let unique_id = get!(g, GpuVtbl, unique_id, i32).unwrap_or(index as i32);
    facts.push(format!("type: {}", if integrated { "integrated" } else { "discrete" }));
    if let Some(mb) = get!(g, GpuVtbl, total_vram, u32) {
        facts.push(format!("video memory: {mb} MB"));
    }
    unsafe {
        let mut s: *const c_char = std::ptr::null();
        if ok((vt::<GpuVtbl>(g).pnp_string)(g, &mut s)) {
            if let Some(pnp) = cstr(s) {
                facts.push(format!("hardware id: {pnp}"));
            }
        }
    }

    // ---- sensors -------------------------------------------------------------------------
    let perf = session.perf.as_ref().map_or(null_mut(), |p| p.0);
    let mut fan_metric = false;
    let mut max_rpm = None;
    if !perf.is_null() {
        let mut sup: P = null_mut();
        if ok(unsafe { (vt::<PerfVtbl>(perf).get_supported_gpu_metrics)(perf, g, &mut sup) }) {
            if let Some(sup) = Iface::new(sup) {
                let s = sup.0;
                let v = unsafe { vt::<MetricsSupportVtbl>(s) };
                let f = |m: unsafe extern "system" fn(P, *mut u8) -> R| flag(s, |p, o| unsafe { m(p, o) });
                fan_metric = f(v.is_supported_gpu_fan_speed);
                facts.push(format!(
                    "reports: temperature {} | hotspot {} | load {} | power {} | board power {} | fan speed {}",
                    f(v.is_supported_gpu_temperature),
                    f(v.is_supported_gpu_hotspot_temperature),
                    f(v.is_supported_gpu_usage),
                    f(v.is_supported_gpu_power),
                    f(v.is_supported_gpu_total_board_power),
                    fan_metric
                ));
                if fan_metric {
                    let (mut lo, mut hi) = (0i32, 0i32);
                    if ok(unsafe { (v.get_gpu_fan_speed_range)(s, &mut lo, &mut hi) }) && hi > 0 {
                        max_rpm = Some(hi as u32);
                        facts.push(format!("fan speed range: {lo}-{hi} RPM"));
                    }
                }
            }
        }
    }

    // ---- fan control ---------------------------------------------------------------------
    let mut fan = None;
    let mut note = String::new();
    if integrated {
        note = "built into the processor, no fan of its own".into();
    } else if let Some(tuning) = session.tuning.as_ref() {
        let supported = flag(tuning.0, |p, o| unsafe { (vt::<TuningServicesVtbl>(p).is_supported_manual_fan_tuning)(p, g, o) });
        facts.push(format!("manual fan tuning supported: {supported}"));
        if supported {
            let mut raw: P = null_mut();
            let r = unsafe { (vt::<TuningServicesVtbl>(tuning.0).get_manual_fan_tuning)(tuning.0, g, &mut raw) };
            let base = if ok(r) { Iface::new(raw) } else { None };
            match base.and_then(|b| unsafe {
                let ft = b.query("IADLXManualFanTuning")?;
                let ft1 = b.query("IADLXManualFanTuning1");
                Some(AdlxTuner { tuning: ft, tuning1: ft1 })
            }) {
                Some(mut tuner) => {
                    let key = format!("{unique_id}|{name}");
                    facts.extend(describe_tuner(&mut tuner));
                    match FanControl::new(Box::new(tuner), key, saved_path.map(Path::to_path_buf)) {
                        Ok(f) => fan = Some(f),
                        Err(e) => note = format!("fan control unavailable: {e}"),
                    }
                }
                None => note = "fan control unavailable: the driver did not provide the fan tuning interface".into(),
            }
        } else {
            note = "the driver does not offer fan control for this card".into();
        }
    } else {
        note = "the driver does not offer fan control".into();
    }

    let limits = fan.as_ref().map(FanControl::limits);
    let tested = if fan.is_some() { tested_note(&name) } else { None };
    if note.is_empty() {
        note = tested.unwrap_or_default().into();
    }
    let desc = GpuDesc {
        name,
        vendor: Vendor::Amd,
        api: API_NAME,
        fan_count: u32::from(fan.is_some() || fan_metric),
        duty_range: limits.map_or((0.0, 100.0), |l| (l.speed.0 as f32, l.speed.1 as f32)),
        integrated,
        can_control: fan.is_some(),
        verified: tested.is_some(),
        note,
    };
    let sensors = AdlxSensors { perf, gpu: g, max_rpm };
    // `gpu` stays alive inside the card for as long as `sensors` points at it.
    let card = Card { sensors: Box::new(Held_(sensors, gpu)), fan, facts };
    (card, desc)
}

/// Keeps a card's IADLXGPU alive next to the sensor reader that uses it.
#[allow(non_camel_case_types)]
struct Held_<S>(S, #[allow(dead_code)] Iface);

impl<S: Sensors> Sensors for Held_<S> {
    fn read(&self) -> Metrics {
        self.0.read()
    }
    fn max_rpm(&self) -> Option<u32> {
        self.0.max_rpm()
    }
}

/// What the fan tuning interface says, for the diagnostics tool.
fn describe_tuner(t: &mut AdlxTuner) -> Vec<String> {
    let mut out = Vec::new();
    match t.limits() {
        Ok(l) => out.push(format!("fan tuning ranges: speed {}-{} %, temperature {}-{} C", l.speed.0, l.speed.1, l.temp.0, l.temp.1)),
        Err(e) => out.push(format!("fan tuning ranges: {e}")),
    }
    let fmt = |p: &[Point]| p.iter().map(|p| format!("{}C:{}%", p.temp, p.speed)).collect::<Vec<_>>().join(" ");
    match t.read_points() {
        Ok(p) => out.push(format!("current fan curve ({} points): {}", p.len(), fmt(&p))),
        Err(e) => out.push(format!("current fan curve: {e}")),
    }
    match t.default_points() {
        Some(p) => out.push(format!("factory fan curve: {}", fmt(&p))),
        None => out.push("factory fan curve: not available from this driver".into()),
    }
    out.push(format!("zero-RPM mode: {}", match t.zero_rpm() {
        Some(true) => "supported, on",
        Some(false) => "supported, off",
        None => "not supported",
    }));
    out
}

impl GpuBackend for Amd {
    fn gpus(&self) -> &[GpuDesc] {
        &self.descs
    }

    fn read(&self, gpu: usize) -> GpuReadings {
        let (Some(card), Some(desc)) = (self.cards.get(gpu), self.descs.get(gpu)) else { return GpuReadings::default() };
        let m = card.sensors.read();
        let mut fans = Vec::new();
        if desc.fan_count > 0 {
            let duty = card.fan.as_ref().and_then(FanControl::duty).or_else(|| {
                // The driver reports RPM only; a share of the top speed is the
                // closest thing to a duty.
                let (rpm, top) = (m.rpm?, card.sensors.max_rpm()?);
                Some((rpm as f32 / top as f32 * 100.0).clamp(0.0, 100.0))
            });
            fans.push((duty, m.rpm));
        }
        GpuReadings { temp: m.edge.or(m.hotspot), hotspot: m.hotspot, load: m.load, power_w: m.power_w, fans }
    }

    fn set_duty(&mut self, gpu: usize, fan: u32, duty: f32) -> Result<(), String> {
        let card = self.cards.get_mut(gpu).ok_or("no such graphics card")?;
        let ctl = card.fan.as_mut().filter(|_| fan == 0).ok_or("this card has no controllable fan")?;
        ctl.set_duty_at(Instant::now(), duty)
    }

    fn is_controlled(&self, gpu: usize, fan: u32) -> bool {
        fan == 0 && self.cards.get(gpu).and_then(|c| c.fan.as_ref()).is_some_and(FanControl::is_controlled)
    }

    fn restore(&mut self, gpu: usize, fan: u32) -> bool {
        match self.cards.get_mut(gpu).and_then(|c| c.fan.as_mut()) {
            Some(f) if fan == 0 => f.restore(),
            _ => false,
        }
    }

    fn force_default(&mut self, gpu: usize, fan: u32) -> bool {
        match self.cards.get_mut(gpu).and_then(|c| c.fan.as_mut()) {
            Some(f) if fan == 0 => f.force_default(),
            _ => false,
        }
    }

    fn controlled(&self) -> Vec<(usize, u32)> {
        let on = |c: &Card| c.fan.as_ref().is_some_and(FanControl::is_controlled);
        self.cards.iter().enumerate().filter(|(_, c)| on(c)).map(|(i, _)| (i, 0)).collect()
    }

    fn restore_all(&mut self) {
        // A fan left on a curve of its own on purpose stays on it; the record
        // of the card's own curve lets the next start give that back.
        for c in &mut self.cards {
            if let Some(f) = &mut c.fan {
                f.finish();
            }
        }
    }

    fn keep_curve(&mut self, gpu: usize, fan: u32, keep: &GpuKeep) -> Result<usize, String> {
        let card = self.cards.get_mut(gpu).ok_or("no such graphics card")?;
        let ctl = card.fan.as_mut().filter(|_| fan == 0).ok_or("this card has no controllable fan")?;
        ctl.keep(Instant::now(), keep)
    }

    fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(s) = &self.session {
            out.push(format!(
                "{API_NAME}: version {}{}",
                if s.version.is_empty() { "unknown" } else { &s.version },
                if s.incompatible { " (older than this program's SDK; some features may be missing)" } else { "" }
            ));
        }
        for (i, (c, d)) in self.cards.iter().zip(&self.descs).enumerate() {
            out.push(format!(
                "  gpu {i}: {} | fans {} | duty range {:?} | fan control {}",
                d.name, d.fan_count, d.duty_range, if d.can_control { "available" } else { "not available" }
            ));
            if !d.note.is_empty() {
                out.push(format!("    note: {}", d.note));
            }
            out.extend(c.facts.iter().map(|l| format!("    {l}")));
            let r = GpuBackend::read(self, i);
            out.push(format!(
                "    now: temp {:?} hotspot {:?} load {:?} power {:?} fan (duty, rpm) {:?}",
                r.temp, r.hotspot, r.load, r.power_w, r.fans
            ));
        }
        out
    }
}

impl Drop for Amd {
    fn drop(&mut self) {
        GpuBackend::restore_all(self);
        // Drop every interface before the session terminates ADLX.
        self.cards.clear();
        self.session = None;
    }
}

#[cfg(test)]
mod tests;
