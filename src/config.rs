// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Everything the user can configure, stored as JSON in %APPDATA%\CFUC.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Category {
    Gpu,
    CpuCooler,
    Pump,
    Radiator,
    Front,
    Rear,
    Top,
    Bottom,
    Case,
    Unassigned,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::CpuCooler,
        Category::Pump,
        Category::Radiator,
        Category::Gpu,
        Category::Front,
        Category::Rear,
        Category::Top,
        Category::Bottom,
        Category::Case,
        Category::Unassigned,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Gpu => "Graphics card",
            Category::CpuCooler => "CPU cooler",
            Category::Pump => "AIO pump",
            Category::Radiator => "Radiator",
            Category::Front => "Front intake",
            Category::Rear => "Rear exhaust",
            Category::Top => "Top",
            Category::Bottom => "Bottom",
            Category::Case => "Case",
            Category::Unassigned => "Unassigned",
        }
    }

    /// Parts that must keep moving whenever we are in control.
    pub fn never_stop(self) -> bool {
        matches!(self, Category::CpuCooler | Category::Pump | Category::Radiator)
    }

    /// Lowest duty we will ever command for this kind of part.
    pub fn safety_floor(self) -> f32 {
        match self {
            Category::Pump => 50.0,
            Category::CpuCooler | Category::Radiator => 20.0,
            _ => 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Profile {
    Silent,
    Balanced,
    Performance,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Silent, Profile::Balanced, Profile::Performance];
    pub fn label(self) -> &'static str {
        match self {
            Profile::Silent => "Silent",
            Profile::Balanced => "Balanced",
            Profile::Performance => "Performance",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum FanMode {
    /// Leave the fan to the motherboard / graphics card.
    Auto,
    Fixed,
    Curve,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curve {
    /// [temperature C, duty %]
    pub points: Vec<[f32; 2]>,
    /// Sensor ids; the hottest one drives the curve.
    pub sources: Vec<String>,
    /// Degrees the temperature must fall before the fan slows down.
    pub hysteresis: f32,
    /// Averaging window for the temperature, seconds.
    pub smoothing_s: f32,
    /// Maximum speed-up / slow-down, % per second (0 = unlimited).
    pub step_up: f32,
    pub step_down: f32,
}

impl Default for Curve {
    fn default() -> Self {
        Self {
            points: vec![[45.0, 30.0], [60.0, 45.0], [75.0, 75.0], [85.0, 100.0]],
            sources: Vec::new(),
            hysteresis: 3.0,
            smoothing_s: 4.0,
            step_up: 15.0,
            step_down: 5.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Calibration {
    /// [duty %, rpm] measured during the sweep.
    pub samples: Vec<[f32; 2]>,
    /// The fan actually changed speed when the duty changed.
    pub responds: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FanConfig {
    pub name: String,
    pub category: Category,
    pub mode: FanMode,
    pub fixed: f32,
    pub curve: Curve,
    /// Let the fan stop when the curve reads 0 %.
    pub allow_stop: bool,
    pub calibration: Option<Calibration>,
    /// Name or category were set by hand; automatic naming keeps off.
    pub edited: bool,
    /// A tachometer signal has been seen on this header at some point.
    pub seen: bool,
}

impl Default for FanConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            category: Category::Unassigned,
            mode: FanMode::Auto,
            fixed: 60.0,
            curve: Curve::default(),
            allow_stop: false,
            calibration: None,
            edited: false,
            seen: false,
        }
    }
}

/// How one fan is driven, without anything that says what the fan is (its
/// name, category and calibration stay with the fan). This is what a custom
/// profile remembers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FanSetting {
    pub mode: FanMode,
    pub fixed: f32,
    pub curve: Curve,
    pub allow_stop: bool,
}

impl Default for FanSetting {
    fn default() -> Self {
        FanSetting::of(&FanConfig::default())
    }
}

impl FanSetting {
    pub fn of(f: &FanConfig) -> Self {
        Self { mode: f.mode, fixed: f.fixed, curve: f.curve.clone(), allow_stop: f.allow_stop }
    }

    pub fn apply_to(&self, f: &mut FanConfig) {
        f.mode = self.mode;
        f.fixed = self.fixed;
        f.curve = self.curve.clone();
        f.allow_stop = self.allow_stop;
    }

    fn matches(&self, f: &FanConfig) -> bool {
        *self == FanSetting::of(f)
    }
}

pub const MAX_PROFILES: usize = 24;
pub const MAX_PROFILE_NAME: usize = 32;

/// A named set of fan settings the user saved and can bring back with one click.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomProfile {
    pub name: String,
    /// Fan id (as in [`Config::fans`]) to how that fan was driven.
    pub fans: BTreeMap<String, FanSetting>,
}

impl CustomProfile {
    /// The profile is what the fans are doing right now: every fan it covers
    /// that exists on this machine is set exactly as saved.
    pub fn is_active(&self, cfg: &Config) -> bool {
        let mut covered = 0;
        for (id, setting) in &self.fans {
            if let Some(f) = cfg.fans.get(id) {
                if !setting.matches(f) {
                    return false;
                }
                covered += 1;
            }
        }
        covered > 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Effect {
    Static,
    Gradient,
    Wave,
    Breathing,
    Cycle,
    Comet,
    Temperature,
}

impl Effect {
    pub const ALL: [Effect; 7] = [
        Effect::Static,
        Effect::Gradient,
        Effect::Wave,
        Effect::Breathing,
        Effect::Cycle,
        Effect::Comet,
        Effect::Temperature,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Effect::Static => "Static",
            Effect::Gradient => "Gradient",
            Effect::Wave => "Wave",
            Effect::Breathing => "Breathing",
            Effect::Cycle => "Color cycle",
            Effect::Comet => "Comet",
            Effect::Temperature => "Temperature",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Effect::Static => "One solid color",
            Effect::Gradient => "Palette spread along the strip",
            Effect::Wave => "Palette flowing along the strip",
            Effect::Breathing => "Fades through each color",
            Effect::Cycle => "Smoothly blends between colors",
            Effect::Comet => "A light chasing along the strip",
            Effect::Temperature => "Color follows a temperature",
        }
    }

    pub fn animated(self) -> bool {
        matches!(self, Effect::Wave | Effect::Breathing | Effect::Cycle | Effect::Comet)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    pub name: String,
    pub colors: Vec<[u8; 3]>,
}

pub fn builtin_palettes() -> Vec<Palette> {
    let p = |name: &str, colors: &[[u8; 3]]| Palette { name: name.to_string(), colors: colors.to_vec() };
    vec![
        p("Aurora", &[[0, 255, 170], [0, 190, 255], [120, 80, 255], [255, 60, 200]]),
        p("Sunset", &[[255, 110, 40], [255, 40, 100], [170, 40, 210], [50, 30, 140]]),
        p("Ocean", &[[0, 40, 140], [0, 120, 255], [0, 220, 255], [170, 255, 245]]),
        p("Ember", &[[255, 30, 0], [255, 110, 0], [255, 200, 40]]),
        p("Cyber", &[[255, 0, 160], [0, 240, 255], [250, 235, 0]]),
        p("Forest", &[[10, 120, 40], [80, 220, 60], [215, 255, 120]]),
        p("Ice", &[[255, 255, 255], [150, 215, 255], [40, 120, 255]]),
        p("Spectrum", &[[255, 0, 0], [255, 220, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255]]),
        p("Thermal", &[[0, 120, 255], [0, 255, 160], [255, 220, 0], [255, 40, 0]]),
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneConfig {
    pub enabled: bool,
    /// LED count for resizable zones (ARGB headers).
    pub leds: usize,
}

impl Default for ZoneConfig {
    fn default() -> Self {
        Self { enabled: true, leds: 60 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lighting {
    pub enabled: bool,
    pub effect: Effect,
    pub palette: usize,
    pub palettes: Vec<Palette>,
    /// 0.1 ..= 3.0
    pub speed: f32,
    /// 0.0 ..= 1.0
    pub brightness: f32,
    pub reverse: bool,
    pub fps: u32,
    pub zones: BTreeMap<String, ZoneConfig>,
    pub temp_source: String,
    pub temp_min: f32,
    pub temp_max: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            enabled: false,
            effect: Effect::Wave,
            palette: 0,
            palettes: builtin_palettes(),
            speed: 1.0,
            brightness: 0.8,
            reverse: false,
            fps: 30,
            zones: BTreeMap::new(),
            temp_source: "cpu".into(),
            temp_min: 40.0,
            temp_max: 85.0,
        }
    }
}

impl Lighting {
    pub fn active_palette(&self) -> &[[u8; 3]] {
        const FALLBACK: [[u8; 3]; 1] = [[255, 255, 255]];
        match self.palettes.get(self.palette) {
            Some(p) if !p.colors.is_empty() => &p.colors,
            _ => &FALLBACK,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// Sensor/control period in milliseconds.
    pub poll_ms: u64,
    /// Step aside while an anti-cheat is running: hand the fans back to the
    /// BIOS and close hardware access until the game is over.
    pub anticheat_pause: bool,
    /// Extra program names (e.g. "game.exe") that also trigger the pause.
    pub anticheat_watch: Vec<String>,
    /// Experimental: allow fan control on motherboard chips nobody has tested
    /// yet (ITE chips other than the IT8655E). Off unless the user switches it on.
    pub experimental_ite_control: bool,
    /// Experimental: drive the lighting of a supported MSI Mystic Light
    /// motherboard (one colour for all lit zones). Off unless the user switches it on.
    pub experimental_mystic_light: bool,
    /// Experimental: drive the lighting of a supported MSI graphics card (one
    /// colour). Off unless the user switches it on.
    pub experimental_mystic_gpu: bool,
    /// Experimental, on top of `experimental_mystic_gpu`: also try Radeon cards
    /// made by MSI that are not on the built-in list, after the lighting
    /// controller has answered like the known one. Off unless the user
    /// switches it on.
    pub experimental_mystic_gpu_unlisted: bool,
    /// Before CFUC closes (or steps aside for an anti-cheat), set up the fan
    /// chip's own curve for the motherboard fans CFUC drives, so they keep
    /// following temperature while CFUC is not running. Off by default.
    pub keep_curves_on_exit: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            start_minimized: false,
            close_to_tray: true,
            poll_ms: 1000,
            anticheat_pause: true,
            anticheat_watch: Vec::new(),
            experimental_ite_control: false,
            experimental_mystic_light: false,
            experimental_mystic_gpu: false,
            experimental_mystic_gpu_unlisted: false,
            keep_curves_on_exit: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Takeover {
    /// Services/processes (by name) that are stopped while CFUC runs.
    pub targets: Vec<String>,
    /// Stop them again if something restarts them.
    pub guard: bool,
    /// Start the stopped services again when CFUC exits.
    pub restore_on_exit: bool,
    /// Original start type of services we switched to manual start.
    pub start_types: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub fans: BTreeMap<String, FanConfig>,
    pub lighting: Lighting,
    pub takeover: Takeover,
    /// The first-run setup has been completed or dismissed.
    pub onboarded: bool,
    /// Fan setups the user saved under a name (Cooling, Profiles).
    pub profiles: Vec<CustomProfile>,
}

/// Pulls a hand-edited duty and curve back into range.
fn sanitize_drive(fixed: &mut f32, curve: &mut Curve) {
    *fixed = if fixed.is_finite() { fixed.clamp(0.0, 100.0) } else { 60.0 };
    curve.points.retain(|p| p[0].is_finite() && p[1].is_finite());
    for p in &mut curve.points {
        p[0] = p[0].clamp(0.0, 110.0);
        p[1] = p[1].clamp(0.0, 100.0);
    }
    if curve.points.is_empty() {
        curve.points = Curve::default().points;
    }
    curve.points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    curve.hysteresis = if curve.hysteresis.is_finite() { curve.hysteresis.clamp(0.0, 20.0) } else { 3.0 };
    curve.smoothing_s = if curve.smoothing_s.is_finite() { curve.smoothing_s.clamp(0.0, 60.0) } else { 4.0 };
    curve.step_up = if curve.step_up.is_finite() { curve.step_up.clamp(0.0, 100.0) } else { 15.0 };
    curve.step_down = if curve.step_down.is_finite() { curve.step_down.clamp(0.0, 100.0) } else { 5.0 };
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("CFUC")
}

fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::fresh();
        };
        // Editors on Windows like to prepend a byte order mark.
        match serde_json::from_str::<Config>(text.trim_start_matches('\u{feff}')) {
            Ok(mut c) => {
                c.sanitize();
                c
            }
            Err(_) => {
                // Keep the unreadable file for inspection instead of
                // silently overwriting it.
                let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                Self::fresh()
            }
        }
    }

    fn fresh() -> Self {
        let mut c = Self::default();
        c.takeover.guard = true;
        c.takeover.restore_on_exit = true;
        c
    }

    /// Clamps values that a hand-edited file could have pushed out of range.
    pub fn sanitize(&mut self) {
        self.general.poll_ms = self.general.poll_ms.clamp(250, 5000);
        // Program names only: no paths, no empties, no duplicates.
        let watch = &mut self.general.anticheat_watch;
        for n in watch.iter_mut() {
            *n = n.trim().to_ascii_lowercase();
        }
        watch.retain(|n| !n.is_empty() && n.len() <= 64 && !n.contains(['\\', '/', ':']));
        watch.sort();
        watch.dedup();
        watch.truncate(32);
        let l = &mut self.lighting;
        if l.palettes.is_empty() {
            l.palettes = builtin_palettes();
        }
        l.palettes.iter_mut().for_each(|p| p.colors.truncate(16));
        l.palette = l.palette.min(l.palettes.len() - 1);
        l.speed = if l.speed.is_finite() { l.speed.clamp(0.1, 3.0) } else { 1.0 };
        l.brightness = if l.brightness.is_finite() { l.brightness.clamp(0.0, 1.0) } else { 0.8 };
        l.fps = l.fps.clamp(5, 60);
        if !(l.temp_max > l.temp_min) {
            l.temp_min = 40.0;
            l.temp_max = 85.0;
        }
        l.zones.values_mut().for_each(|z| z.leds = z.leds.min(120));
        for f in self.fans.values_mut() {
            sanitize_drive(&mut f.fixed, &mut f.curve);
        }
        for p in &mut self.profiles {
            p.name = p.name.trim().chars().take(MAX_PROFILE_NAME).collect();
            for s in p.fans.values_mut() {
                sanitize_drive(&mut s.fixed, &mut s.curve);
            }
        }
        let mut seen = std::collections::HashSet::new();
        self.profiles.retain(|p| !p.name.is_empty() && seen.insert(p.name.to_lowercase()));
        self.profiles.truncate(MAX_PROFILES);
    }

    /// Why `name` cannot be used for a profile, if it cannot. `except` is the
    /// profile being renamed, which may keep its own name.
    pub fn profile_name_problem(&self, name: &str, except: Option<usize>) -> Option<&'static str> {
        let name = name.trim();
        if name.is_empty() {
            Some("Give the profile a name")
        } else if name.chars().count() > MAX_PROFILE_NAME {
            Some("That name is too long")
        } else if self.profiles.iter().enumerate().any(|(i, p)| Some(i) != except && p.name.eq_ignore_ascii_case(name)) {
            Some("A profile with that name already exists")
        } else {
            None
        }
    }

    /// Everything the fans are doing right now, under `name`.
    pub fn capture_profile(&self, name: &str) -> CustomProfile {
        CustomProfile {
            name: name.trim().to_string(),
            fans: self.fans.iter().map(|(id, f)| (id.clone(), FanSetting::of(f))).collect(),
        }
    }

    /// Stores a new profile. Returns its position.
    pub fn add_profile(&mut self, mut profile: CustomProfile) -> Result<usize, &'static str> {
        profile.name = profile.name.trim().to_string();
        if let Some(problem) = self.profile_name_problem(&profile.name, None) {
            return Err(problem);
        }
        if self.profiles.len() >= MAX_PROFILES {
            return Err("There is room for 24 profiles; delete one first");
        }
        self.profiles.push(profile);
        Ok(self.profiles.len() - 1)
    }

    /// Sets every fan the profile covers (and that exists on this machine) as
    /// saved. Returns how many fans were set. Fans the profile does not know are left alone.
    pub fn apply_profile(&mut self, index: usize) -> usize {
        let Some(profile) = self.profiles.get(index).cloned() else { return 0 };
        let mut n = 0;
        for (id, setting) in &profile.fans {
            if let Some(f) = self.fans.get_mut(id) {
                setting.apply_to(f);
                n += 1;
            }
        }
        n
    }

    /// Writes the file through a temporary so a crash mid-write cannot
    /// leave a truncated configuration behind.
    pub fn save(&self) -> std::io::Result<()> {
        let dir = config_dir();
        std::fs::create_dir_all(&dir)?;
        let path = config_path();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fan(mode: FanMode, fixed: f32) -> FanConfig {
        FanConfig { name: "fan".into(), mode, fixed, ..FanConfig::default() }
    }

    fn config() -> Config {
        let mut c = Config::default();
        c.fans.insert("mb:1".into(), fan(FanMode::Curve, 60.0));
        c.fans.insert("mb:2".into(), fan(FanMode::Fixed, 35.0));
        c
    }

    #[test]
    fn a_profile_brings_back_exactly_what_was_saved() {
        let mut c = config();
        let saved = c.capture_profile("  Quiet  ");
        assert_eq!(saved.name, "Quiet");
        c.add_profile(saved).unwrap();
        assert!(c.profiles[0].is_active(&c));

        // The user changes a fan: the profile is no longer what is running.
        c.fans.get_mut("mb:1").unwrap().mode = FanMode::Fixed;
        c.fans.get_mut("mb:2").unwrap().curve.points[0][1] = 77.0;
        assert!(!c.profiles[0].is_active(&c));

        assert_eq!(c.apply_profile(0), 2);
        assert_eq!(c.fans["mb:1"].mode, FanMode::Curve);
        assert_eq!(c.fans["mb:2"].curve, Curve::default());
        assert!(c.profiles[0].is_active(&c));
    }

    #[test]
    fn a_profile_does_not_touch_what_a_fan_is() {
        let mut c = config();
        c.add_profile(c.capture_profile("A")).unwrap();
        let f = c.fans.get_mut("mb:1").unwrap();
        f.name = "Rear exhaust".into();
        f.category = Category::Case;
        f.seen = true;
        f.mode = FanMode::Auto;
        c.apply_profile(0);
        let f = &c.fans["mb:1"];
        assert_eq!((f.name.as_str(), f.category, f.seen), ("Rear exhaust", Category::Case, true));
        assert_eq!(f.mode, FanMode::Curve);
    }

    #[test]
    fn fans_missing_from_this_machine_or_from_the_profile_are_left_alone() {
        let mut c = config();
        let mut p = c.capture_profile("Other PC");
        p.fans.insert("gpu9:0".into(), FanSetting::default()); // a card this PC does not have
        p.fans.remove("mb:2");
        c.add_profile(p).unwrap();
        c.fans.get_mut("mb:2").unwrap().fixed = 99.0;
        assert_eq!(c.apply_profile(0), 1, "only the one fan that exists here and is covered");
        assert_eq!(c.fans["mb:2"].fixed, 99.0);
        assert_eq!(c.apply_profile(5), 0, "no such profile");

        let empty = CustomProfile { name: "Nothing here".into(), fans: BTreeMap::new() };
        assert!(!empty.is_active(&c), "a profile that covers no fan here is never 'active'");
    }

    #[test]
    fn names_are_checked() {
        let mut c = config();
        c.add_profile(c.capture_profile("Silent night")).unwrap();
        assert_eq!(c.profile_name_problem("   ", None), Some("Give the profile a name"));
        assert_eq!(c.profile_name_problem(&"x".repeat(MAX_PROFILE_NAME + 1), None), Some("That name is too long"));
        assert!(c.profile_name_problem(&"x".repeat(MAX_PROFILE_NAME), None).is_none());
        assert_eq!(c.profile_name_problem("SILENT NIGHT", None), Some("A profile with that name already exists"));
        assert!(c.profile_name_problem("SILENT NIGHT", Some(0)).is_none(), "a profile may keep its own name");
        assert!(c.add_profile(c.capture_profile("silent night")).is_err());
    }

    #[test]
    fn there_is_a_limit() {
        let mut c = config();
        for i in 0..MAX_PROFILES {
            c.add_profile(c.capture_profile(&format!("p{i}"))).unwrap();
        }
        assert!(c.add_profile(c.capture_profile("one too many")).is_err());
        assert_eq!(c.profiles.len(), MAX_PROFILES);
    }

    #[test]
    fn a_hand_edited_file_is_pulled_back_into_range() {
        let mut c = config();
        let mut bad = c.capture_profile("ok");
        let s = bad.fans.get_mut("mb:1").unwrap();
        s.fixed = f32::NAN;
        s.curve.points = vec![[200.0, 500.0], [f32::NAN, 3.0], [20.0, -4.0]];
        s.curve.hysteresis = 99.0;
        c.profiles.push(bad);
        c.profiles.push(CustomProfile { name: "   ".into(), fans: BTreeMap::new() });
        c.profiles.push(CustomProfile { name: "OK".into(), fans: BTreeMap::new() }); // duplicate of "ok"
        c.profiles.push(CustomProfile { name: "n".repeat(200), fans: BTreeMap::new() });
        c.sanitize();
        assert_eq!(c.profiles.len(), 2, "blank and duplicate names are dropped");
        assert_eq!(c.profiles[1].name.chars().count(), MAX_PROFILE_NAME);
        let s = &c.profiles[0].fans["mb:1"];
        assert_eq!(s.fixed, 60.0);
        assert_eq!(s.curve.points, vec![[20.0, 0.0], [110.0, 100.0]]);
        assert_eq!(s.curve.hysteresis, 20.0);
    }

    #[test]
    fn profiles_survive_a_save_and_an_old_file_still_loads() {
        let mut c = config();
        c.add_profile(c.capture_profile("Keep me")).unwrap();
        let text = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.profiles, c.profiles);

        // A configuration written before profiles existed.
        let old: Config = serde_json::from_str(r#"{"onboarded": true, "fans": {}}"#).unwrap();
        assert!(old.profiles.is_empty() && old.onboarded);
    }
}