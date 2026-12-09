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
            f.fixed = if f.fixed.is_finite() { f.fixed.clamp(0.0, 100.0) } else { 60.0 };
            f.curve.points.retain(|p| p[0].is_finite() && p[1].is_finite());
            for p in &mut f.curve.points {
                p[0] = p[0].clamp(0.0, 110.0);
                p[1] = p[1].clamp(0.0, 100.0);
            }
            if f.curve.points.is_empty() {
                f.curve.points = Curve::default().points;
            }
            f.curve.points.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let c = &mut f.curve;
            c.hysteresis = if c.hysteresis.is_finite() { c.hysteresis.clamp(0.0, 20.0) } else { 3.0 };
            c.smoothing_s = if c.smoothing_s.is_finite() { c.smoothing_s.clamp(0.0, 60.0) } else { 4.0 };
            c.step_up = if c.step_up.is_finite() { c.step_up.clamp(0.0, 100.0) } else { 15.0 };
            c.step_down = if c.step_down.is_finite() { c.step_down.clamp(0.0, 100.0) } else { 5.0 };
        }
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
