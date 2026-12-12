// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! The control engine: one background thread that reads every sensor,
//! decides what each fan should do and writes it to the hardware.

use crate::config::{Calibration, Category, Config, FanConfig, FanMode, Profile};
use crate::curve::{self, Shaper, Thermal};
use crate::anticheat;
use crate::hw::pawnio::{self, PawnIo};
use crate::hw::gpu::{GpuDesc, GpuKeep, GpuReadings, Gpus, Vendor};
use crate::hw::{amdcpu, hid, smartfan, superio, sysinfo};
use crate::takeover::{self, Conflict, Kind};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    /// Header index on the Super I/O chip.
    Motherboard(usize),
    Gpu { gpu: usize, fan: u32 },
}

#[derive(Clone, Debug)]
pub struct FanState {
    pub id: String,
    pub origin: Origin,
    /// Where the fan physically is ("Header 2 · CPUFAN", "RTX 3080 fan 1").
    pub hw_label: String,
    pub rpm: Option<u32>,
    /// Output currently applied, %.
    pub duty: Option<f32>,
    /// What CFUC is asking for, when it is in control.
    pub target: Option<f32>,
    pub controlled: bool,
    /// Lowest duty the hardware accepts.
    pub duty_min: f32,
    /// Temperature the fan's curve is being read at.
    pub curve_temp: Option<f32>,
    /// Times another program changed this fan while we controlled it.
    pub contention: u32,
    /// Why the graphics driver refused the last speed request, in plain words.
    pub problem: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TempKind {
    Cpu,
    Gpu,
    Board,
}

#[derive(Clone, Debug)]
pub struct TempState {
    pub id: String,
    pub label: String,
    pub kind: TempKind,
    pub value: Option<f32>,
    /// Shown on the dashboard (the rest are still usable as curve inputs).
    pub primary: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSummary {
    pub board: String,
    pub bios: String,
    pub cpu: String,
    pub cpu_limit: f32,
    pub memory: Vec<String>,
    pub driver_ok: bool,
    /// Installed PawnIO version, when it can be read.
    pub pawnio_version: Option<String>,
    pub chips: Vec<superio::ChipInfo>,
    /// The fan chip can run a curve of its own that survives CFUC closing.
    pub native_curves: bool,
    /// Which kind of chip that is (the settings page explains each differently).
    pub curve_kind: superio::KeepKind,
    /// Every graphics card found, whoever made it (discrete cards first).
    pub gpus: Vec<GpuDesc>,
    pub hid: Vec<hid::HidInfo>,
    /// Problems found while scanning, in plain words.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub fraction: f32,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub tick: u64,
    pub system: Arc<SystemSummary>,
    pub fans: Vec<FanState>,
    pub temps: Vec<TempState>,
    pub gpu_load: Option<f32>,
    pub gpu_power: Option<f32>,
    pub conflicts: Vec<Conflict>,
    pub calibration: Option<Progress>,
    pub identify: Option<String>,
    /// Set while a safety override is forcing fans to full speed.
    pub failsafe: Option<String>,
    /// Outcome of the most recent command, with a serial for change detection.
    pub message: Option<(u64, String)>,
    pub busy: bool,
    /// Why CFUC has stepped aside (anti-cheat running, or paused by the user).
    pub paused: Option<String>,
    pub paused_by_user: bool,
    /// Anti-cheat components detected right now, even when pausing is switched off.
    pub anticheat: Vec<String>,
    /// What became of the fans the last time CFUC closed or paused.
    pub last_close: Option<Arc<LastClose>>,
}

impl Snapshot {
    pub fn temp(&self, id: &str) -> Option<f32> {
        self.temps.iter().find(|t| t.id == id).and_then(|t| t.value)
    }
}

#[derive(Clone, Debug)]
pub struct RgbZone {
    pub id: String,
    pub name: String,
    pub fixed_leds: Option<usize>,
    pub max_leds: usize,
}

#[derive(Clone, Debug)]
pub struct RgbDevice {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub zones: Vec<RgbZone>,
    pub error: Option<String>,
}

pub enum Cmd {
    Rescan,
    Calibrate,
    CancelCalibration,
    Identify(String),
    StopIdentify,
    /// Stop these conflicting services/processes now.
    TakeControl(Vec<String>),
    /// Start these services again.
    Release(Vec<String>),
    TakeoverDone(String),
    /// Pause (true) or resume (false) on the user's request.
    SetManualPause(bool),
    Wake,
}

pub struct Shared {
    pub config: RwLock<Config>,
    snapshot: Mutex<Arc<Snapshot>>,
    pub rgb: Mutex<Vec<RgbDevice>>,
    tx: Mutex<mpsc::Sender<Cmd>>,
    pub quit: AtomicBool,
    repaint: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// Bumped whenever lighting devices should be rediscovered.
    pub rgb_generation: AtomicU32,
    /// True while CFUC has stepped aside: every worker must let go of the
    /// PawnIO driver and stay away from it.
    pub hw_paused: AtomicBool,
    threads: Mutex<Vec<JoinHandle<()>>>,
    engine_done: AtomicBool,
    /// False for diagnostic runs that must not touch the saved settings.
    persist: bool,
    /// Set when the stop was an emergency (a panic): everything goes back to
    /// the BIOS and nothing is left running on the fan chip's own curve.
    emergency: AtomicBool,
}

impl Shared {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(cmd);
    }

    pub fn set_repaint(&self, f: impl Fn() + Send + 'static) {
        *self.repaint.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
    }

    /// Called when the window closes: there is nothing left to repaint.
    pub fn clear_repaint(&self) {
        *self.repaint.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn request_repaint(&self) {
        if let Some(f) = self.repaint.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            f();
        }
    }

    pub fn save_config(&self) {
        if !self.persist {
            return;
        }
        let cfg = self.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        let _ = cfg.save();
    }

    pub fn add_thread(&self, handle: JoinHandle<()>) {
        self.threads.lock().unwrap_or_else(|e| e.into_inner()).push(handle);
    }

    /// Stops every worker and waits until the hardware has been handed back.
    pub fn shutdown(&self) {
        self.quit.store(true, Ordering::SeqCst);
        self.send(Cmd::Wake);
        let handles: Vec<_> = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for h in handles {
            let _ = h.join();
        }
    }

    /// For the panic hook: ask the engine to stop and give it a moment to
    /// restore the fans, without joining (the panicking thread may be it).
    pub fn emergency_stop(&self) {
        self.emergency.store(true, Ordering::SeqCst);
        self.quit.store(true, Ordering::SeqCst);
        self.send(Cmd::Wake);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.engine_done.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Starts the engine thread and returns the handle shared with the UI.
/// With `persist` off nothing is ever written to the settings file.
pub fn start(config: Config, persist: bool) -> Arc<Shared> {
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared {
        config: RwLock::new(config),
        snapshot: Mutex::new(Arc::new(Snapshot::default())),
        rgb: Mutex::new(Vec::new()),
        tx: Mutex::new(tx.clone()),
        quit: AtomicBool::new(false),
        repaint: Mutex::new(None),
        rgb_generation: AtomicU32::new(0),
        hw_paused: AtomicBool::new(false),
        threads: Mutex::new(Vec::new()),
        engine_done: AtomicBool::new(false),
        persist,
        emergency: AtomicBool::new(false),
    });
    let s = shared.clone();
    let handle = std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            raise_thread_priority();
            let mut engine = Engine::new(s.clone(), rx, tx);
            engine.run();
            drop(engine); // hands every fan back
            s.engine_done.store(true, Ordering::SeqCst);
        })
        .expect("engine thread");
    shared.add_thread(handle);
    shared
}

fn raise_thread_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
}

// ---------------------------------------------------------------------------

const CAL_STEPS: [f32; 7] = [100.0, 85.0, 70.0, 55.0, 40.0, 30.0, 20.0];
const CAL_SETTLE_FIRST: Duration = Duration::from_secs(7);
const CAL_SETTLE: Duration = Duration::from_secs(5);
const CAL_SAMPLES: u32 = 2;
const SENSOR_HOLD_TICKS: u32 = 5;
const GPU_CRITICAL: f32 = 88.0;
/// How often the engine looks for anti-cheat software.
/// (A pass costs about 4 ms, nearly all of it listing the running programs.)
const AC_CHECK_EVERY: Duration = Duration::from_millis(1000);
/// How long no anti-cheat must have been seen before CFUC resumes.
const AC_RESUME_AFTER: Duration = Duration::from_secs(10);

/// What must be undone if this session ends without cleaning up (crash,
/// forced close): written to disk whenever the set of controlled fans
/// changes, applied and deleted by the next start.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Journal {
    chip: String,
    /// (header index, firmware control mode, firmware PWM command)
    headers: Vec<(usize, u8, u8)>,
    /// (gpu index, fan index)
    gpu_fans: Vec<(usize, u32)>,
    /// The part of `gpu_fans` that was left on a curve of its own in the card
    /// on purpose ("keep fan curves"): the next start gives the card's own curve
    /// back, and does not take that for the trace of a crash.
    kept_gpu: Vec<(usize, u32)>,
}

fn journal_path() -> std::path::PathBuf {
    crate::config::config_dir().join("fan-restore.json")
}

/// What became of every fan CFUC was driving the last time it closed or paused,
/// in plain words: kept running on a curve of its own, or handed back, and why.
/// Saved on disk so the next start can show it ("why does my fan not do what I
/// set after I close CFUC?") and so a tester can send it along.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LastClose {
    /// Seconds since 1970, 0 when unknown.
    pub when: u64,
    /// "closed" or "paused".
    pub how: String,
    pub lines: Vec<String>,
}

fn last_close_path() -> std::path::PathBuf {
    crate::config::config_dir().join("last-close.json")
}

fn load_last_close() -> Option<Arc<LastClose>> {
    let text = std::fs::read_to_string(last_close_path()).ok()?;
    serde_json::from_str::<LastClose>(text.trim_start_matches('\u{feff}')).ok().filter(|l| !l.lines.is_empty()).map(Arc::new)
}

fn save_last_close(report: &LastClose) {
    let path = last_close_path();
    let tmp = path.with_extension("json.tmp");
    if std::fs::create_dir_all(crate::config::config_dir()).is_ok()
        && serde_json::to_string(report).is_ok_and(|text| std::fs::write(&tmp, text).is_ok())
    {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// What CFUC left programmed in the fan chip's own curve logic when it closed
/// (the setting "keep fan curves after CFUC closes"): every register it
/// changed, with what the firmware had there. The next start takes it back
/// before it drives anything, so the firmware's curve is never lost.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct KeptCurves {
    chip: String,
    changes: Vec<smartfan::RegChange>,
}

/// One fan's setup in the terms the fan chip's own curve is planned from.
fn keep_input(fc: &FanConfig) -> smartfan::FanInput<'_> {
    let may_stop = fc.allow_stop && !fc.category.never_stop();
    let floor = if may_stop { 0.0 } else { fc.category.safety_floor().max(1.0) };
    smartfan::FanInput { mode: fc.mode, fixed: fc.fixed, curve: &fc.curve.points, sources: &fc.curve.sources, floor }
}

/// What a fan is called in the report of its last close: the name the user gave it.
fn fan_name(f: &FanRt, fc: &FanConfig) -> String {
    match fc.name.trim() {
        "" => f.hw_label.clone(),
        name => name.to_string(),
    }
}

fn kept_path() -> std::path::PathBuf {
    crate::config::config_dir().join("kept-curves.json")
}

fn write_kept(kept: &KeptCurves) -> bool {
    let path = kept_path();
    let tmp = path.with_extension("json.tmp");
    std::fs::create_dir_all(crate::config::config_dir()).is_ok()
        && serde_json::to_string(kept).is_ok_and(|text| std::fs::write(&tmp, text).is_ok())
        && std::fs::rename(&tmp, &path).is_ok()
}

struct FanRt {
    id: String,
    origin: Origin,
    hw_label: String,
    duty_min: f32,
    shaper: Shaper,
    /// Last value written (raw PWM for headers, % for GPU fans).
    last_cmd: Option<u8>,
    last_write: Instant,
    contention: u32,
    /// Duty the motherboard chose on its own before we touched anything.
    bios_duty: Option<f32>,
    kick_until: Option<Instant>,
    /// The graphics driver's refusal of the last speed request, shown on the fan's tile.
    problem: Option<String>,
}

struct Calib {
    step: usize,
    since: Instant,
    sum: [f32; superio::MAX_FANS],
    n: [u32; superio::MAX_FANS],
    samples: [Vec<[f32; 2]>; superio::MAX_FANS],
}

struct Engine {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Cmd>,
    tx: mpsc::Sender<Cmd>,
    sio: Option<Box<dyn superio::FanChip>>,
    cpu: Option<amdcpu::AmdCpu>,
    gpu: Option<Gpus>,
    system: Arc<SystemSummary>,
    fans: Vec<FanRt>,
    last_sio: Option<superio::SioReadings>,
    sio_misses: u32,
    /// Whether the experimental-chip switch from the settings has been applied.
    experimental: bool,
    held: HashMap<String, (f32, u32)>,
    calib: Option<Calib>,
    identify: Option<(String, Instant)>,
    conflicts: Vec<Conflict>,
    conflicts_at: Instant,
    takeover_busy: bool,
    guard_at: Instant,
    /// Services this session stopped, to start again on exit.
    stopped_services: Vec<String>,
    message: Option<(u64, String)>,
    message_serial: u64,
    journal: Journal,
    /// Some(reason) while CFUC has stepped aside for an anti-cheat or the user.
    pause: Option<String>,
    manual_pause: bool,
    /// Anti-cheat components seen at the last check.
    detected: Vec<String>,
    /// When an anti-cheat (or a manual pause) was last in effect.
    ac_seen_at: Instant,
    last_tick: Instant,
    tick: u64,
    /// Graphics card fans left on a curve of their own in the card (see [`Journal::kept_gpu`]).
    kept_gpu: Vec<(usize, u32)>,
    /// What happened to the fans when CFUC last closed or paused.
    last_close: Option<Arc<LastClose>>,
}

impl Engine {
    fn new(shared: Arc<Shared>, rx: mpsc::Receiver<Cmd>, tx: mpsc::Sender<Cmd>) -> Self {
        let now = Instant::now();
        Self {
            shared,
            rx,
            tx,
            sio: None,
            cpu: None,
            gpu: None,
            system: Arc::new(SystemSummary::default()),
            fans: Vec::new(),
            last_sio: None,
            sio_misses: 0,
            experimental: false,
            held: HashMap::new(),
            calib: None,
            identify: None,
            conflicts: Vec::new(),
            conflicts_at: now - Duration::from_secs(60),
            takeover_busy: false,
            guard_at: now - Duration::from_secs(60),
            stopped_services: Vec::new(),
            message: None,
            message_serial: 0,
            journal: Journal::default(),
            pause: None,
            manual_pause: false,
            detected: Vec::new(),
            ac_seen_at: now,
            last_tick: now,
            tick: 0,
            kept_gpu: Vec::new(),
            last_close: load_last_close(),
        }
    }

    /// Keeps the on-disk record of controlled fans in step with reality.
    fn write_journal(&mut self) {
        let current = Journal {
            chip: self.sio.as_ref().map(|s| s.chip().to_string()).unwrap_or_default(),
            headers: self.sio.as_ref().map(|s| s.saved_state()).unwrap_or_default(),
            gpu_fans: self.gpu.as_ref().map(|g| g.controlled()).unwrap_or_default(),
            kept_gpu: self.kept_gpu.clone(),
        };
        if current == self.journal {
            return;
        }
        let path = journal_path();
        let written = if current.headers.is_empty() && current.gpu_fans.is_empty() {
            std::fs::remove_file(&path).is_ok() || !path.exists()
        } else {
            let tmp = path.with_extension("json.tmp");
            std::fs::create_dir_all(crate::config::config_dir()).is_ok()
                && serde_json::to_string(&current).is_ok_and(|text| std::fs::write(&tmp, text).is_ok())
                && std::fs::rename(&tmp, &path).is_ok()
        };
        if written {
            self.journal = current;
        }
    }

    /// Undoes what a previous session left behind when it ended without
    /// handing its fans back. Returns true when something was restored.
    fn recover(&mut self) -> bool {
        let path = journal_path();
        let Ok(text) = std::fs::read_to_string(&path) else { return false };
        let Ok(journal) = serde_json::from_str::<Journal>(&text) else {
            let _ = std::fs::remove_file(&path);
            return false;
        };
        let mut all_ok = true;
        let mut restored = false;
        if !journal.headers.is_empty() {
            match self.sio.as_mut().filter(|s| s.chip() == journal.chip) {
                Some(sio) => {
                    for (index, mode, command) in &journal.headers {
                        // A header recorded as "manual" is given full speed
                        // rather than a stored duty: the safe reading of a
                        // file that anyone could have edited.
                        let command = if *mode == 0 { 255 } else { *command };
                        let ok = sio.force_restore(*index, *mode, Some(command));
                        restored |= ok;
                        all_ok &= ok;
                    }
                }
                None => all_ok = false, // chip not reachable right now; try again next start
            }
        }
        if !journal.gpu_fans.is_empty() {
            match self.gpu.as_mut() {
                Some(gpu) => {
                    for (g, fan) in &journal.gpu_fans {
                        // While an anti-cheat has CFUC stepped aside, a card left on
                        // purpose is left as it is; it is given back on the next scan.
                        let on_purpose = journal.kept_gpu.contains(&(*g, *fan));
                        if on_purpose && self.pause.is_some() {
                            all_ok = false;
                            continue;
                        }
                        let ok = gpu.force_default(*g, *fan);
                        // A card left on purpose is no sign of a session that crashed.
                        restored |= ok && !on_purpose;
                        all_ok &= ok;
                    }
                }
                None => all_ok = false,
            }
        }
        if all_ok {
            let _ = std::fs::remove_file(&path);
        }
        restored
    }

    /// Passes the settings' experimental switch on to the fan chip. Switching it
    /// off hands every fan back at once, so nothing is left at a manual speed
    /// that CFUC is no longer allowed to maintain.
    fn apply_experimental(&mut self) {
        let on = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).general.experimental_ite_control;
        if on != self.experimental {
            if let Some(sio) = self.sio.as_mut() {
                sio.allow_experimental(on);
                if !on {
                    sio.restore_all();
                }
            }
            self.experimental = on;
        }
    }

    /// Name shown for a graphics card's temperature: plain "GPU" when there is
    /// only one, otherwise the card's own short name.
    fn gpu_label(&self, i: usize) -> String {
        match self.gpu.as_ref() {
            Some(g) if g.gpus.len() > 1 => g.gpus.get(i).map_or_else(|| format!("GPU {}", i + 1), GpuDesc::short_name),
            _ => "GPU".into(),
        }
    }

    fn gpu_is_integrated(&self, i: usize) -> bool {
        self.gpu.as_ref().and_then(|g| g.gpus.get(i)).is_some_and(|d| d.integrated)
    }

    /// The processor's own graphics stay out of the dashboard tiles when a real
    /// card is present (they remain available as a curve input).
    fn gpu_is_primary(&self, i: usize) -> bool {
        !self.gpu_is_integrated(i) || self.gpu.as_ref().is_some_and(|g| g.gpus.iter().all(|d| d.integrated))
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message_serial += 1;
        self.message = Some((self.message_serial, text.into()));
    }

    fn run(&mut self) {
        // If an anti-cheat is already running when CFUC starts, the driver is
        // not touched at all.
        if let Some(reason) = self.anticheat_wants_pause() {
            self.pause = Some(reason);
            self.shared.hw_paused.store(true, Ordering::SeqCst);
            self.scan_hardware(false);
            self.say("Paused: an anti-cheat is running, so CFUC has not touched the hardware");
        } else {
            self.scan_hardware(true);
        }
        self.startup_takeover();
        let mut next_check = Instant::now() + AC_CHECK_EVERY;
        loop {
            let poll = Duration::from_millis(self.shared.config.read().unwrap_or_else(|e| e.into_inner()).general.poll_ms);
            let deadline = self.last_tick + poll;
            loop {
                let wait = deadline.min(next_check).saturating_duration_since(Instant::now());
                match self.rx.recv_timeout(wait) {
                    Ok(cmd) => {
                        if self.handle(cmd) {
                            break; // act on it right away
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
                let now = Instant::now();
                if now >= next_check {
                    self.check_anticheat();
                    next_check = now + AC_CHECK_EVERY;
                }
                if self.shared.quit.load(Ordering::SeqCst) || now >= deadline {
                    break;
                }
            }
            if self.shared.quit.load(Ordering::SeqCst) {
                break;
            }
            self.tick();
        }
        // Hand the fans back before the vendor services come up again, and
        // clear the crash record once that has demonstrably worked. With the
        // "keep curves" setting on, the motherboard fans first get the chip's
        // own copy of their curve, which keeps running after this.
        self.keep_curves("closed");
        if let Some(sio) = self.sio.as_mut() {
            sio.restore_all();
        }
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.restore_all();
        }
        self.write_journal();
        self.sio = None;
        self.gpu = None;
        self.exit_takeover();
    }

    /// Returns true when the command should trigger an immediate tick.
    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Wake => true,
            Cmd::Rescan => {
                self.scan_hardware(self.pause.is_none());
                self.shared.rgb_generation.fetch_add(1, Ordering::SeqCst);
                self.say("Hardware scan finished");
                true
            }
            Cmd::Calibrate => {
                if self.pause.is_some() {
                    self.say("CFUC is paused, so fan detection is unavailable right now");
                } else {
                    self.start_calibration();
                }
                true
            }
            Cmd::CancelCalibration => {
                if self.calib.take().is_some() {
                    self.release_after_override();
                    self.say("Fan detection cancelled");
                }
                true
            }
            Cmd::Identify(id) => {
                if self.pause.is_some() {
                    self.say("CFUC is paused, so it cannot spin a fan up right now");
                } else {
                    self.identify = Some((id, Instant::now() + Duration::from_secs(8)));
                }
                true
            }
            Cmd::SetManualPause(on) => {
                self.manual_pause = on;
                if !on {
                    // Resuming on request must not wait for the usual delay.
                    self.ac_seen_at = Instant::now() - AC_RESUME_AFTER;
                }
                self.check_anticheat();
                true
            }
            Cmd::StopIdentify => {
                self.identify = None;
                true
            }
            Cmd::TakeControl(names) => {
                self.spawn_takeover(names, true, true);
                false
            }
            Cmd::Release(names) => {
                self.spawn_takeover(names, false, true);
                false
            }
            Cmd::TakeoverDone(text) => {
                self.takeover_busy = false;
                self.conflicts_at = Instant::now() - Duration::from_secs(60);
                self.shared.rgb_generation.fetch_add(1, Ordering::SeqCst);
                if !text.is_empty() {
                    self.say(text);
                }
                true
            }
        }
    }

    // ---- hardware discovery ------------------------------------------------

    /// `with_driver` false looks at everything except the PawnIO driver,
    /// which is not even started (used while an anti-cheat is running).
    fn scan_hardware(&mut self, with_driver: bool) {
        // Dropping the old drivers hands every fan back first.
        self.sio = None;
        self.gpu = None;
        self.cpu = None;
        self.calib = None;
        self.identify = None;
        self.last_sio = None;
        self.held.clear();

        let sys = sysinfo::read();
        let cpu_id = amdcpu::cpuid();
        let mut summary = SystemSummary {
            board: format!("{} {}", sys.board_vendor, sys.board_model).trim().to_string(),
            bios: sys.bios_version.clone(),
            cpu: cpu_id.brand.clone(),
            cpu_limit: amdcpu::thermal_limit(&cpu_id),
            memory: sys.memory.iter().map(|m| format!("{} {} ({} GB)", m.manufacturer, m.part_number, m.size_mb / 1024)).collect(),
            driver_ok: if with_driver { PawnIo::ensure_running() } else { PawnIo::available() },
            pawnio_version: pawnio::installed_version(),
            hid: hid::enumerate(),
            ..Default::default()
        };

        if let Some(v) = &summary.pawnio_version {
            if pawnio::parse_version(v).is_some_and(|p| p < pawnio::MIN_ANTICHEAT_SAFE_VERSION) {
                summary.notes.push(format!(
                    "Your PawnIO driver ({v}) is older than 2.1.0. FACEIT's anti-cheat blocks older versions: update it with `winget upgrade namazso.PawnIO`."
                ));
            }
        }

        // While paused the driver is left completely alone; the pause banner explains why.
        if with_driver && summary.driver_ok {
            match amdcpu::AmdCpu::open(&cpu_id) {
                Ok(c) => self.cpu = Some(c),
                Err(e) => summary.notes.push(e),
            }
            let det = superio::detect();
            summary.chips = det.chips;
            if let Some(e) = det.error {
                summary.notes.push(e);
            }
            self.sio = det.driver;
            summary.native_curves = self.sio.as_ref().is_some_and(|s| s.supports_native_curves());
            summary.curve_kind = self.sio.as_ref().map_or(superio::KeepKind::None, |s| s.keep_kind());
            self.experimental = false; // a new chip object starts with the switch off
            self.apply_experimental();
            if self.sio.is_none() {
                let reason = summary
                    .chips
                    .iter()
                    .find(|c| !c.note.is_empty())
                    .map(|c| format!("{}: {}", c.name, c.note))
                    .unwrap_or_else(|| "No supported fan controller chip was found on the motherboard".into());
                summary.notes.push(reason);
            }
        } else if with_driver {
            summary.notes.push(
                "The PawnIO driver is not available, so motherboard fans and the CPU temperature cannot be reached".into(),
            );
        }

        // Graphics cards: NVIDIA through NVML, AMD through ADLX. Both are read-only
        // sensors until a fan is told otherwise.
        let (gpus, gpu_notes) = Gpus::open();
        summary.notes.extend(gpu_notes);
        if !gpus.is_empty() {
            summary.gpus = gpus.gpus.clone();
            self.gpu = Some(gpus);
        }

        // Build the fan list.
        let now = Instant::now();
        let mut fans = Vec::new();
        if let Some(sio) = &self.sio {
            for i in 0..sio.fan_count() {
                fans.push(FanRt {
                    id: format!("mb:{i}"),
                    origin: Origin::Motherboard(i),
                    hw_label: format!("Header {} · {}", i + 1, sio.pin_name(i)),
                    duty_min: 0.0,
                    shaper: Shaper::default(),
                    last_cmd: None,
                    last_write: now,
                    contention: 0,
                    bios_duty: None,
                    kick_until: None,
                    problem: None,
                });
            }
        }
        if let Some(gpu) = &self.gpu {
            for (g, card) in gpu.gpus.iter().enumerate() {
                let short = card.short_name();
                for f in 0..card.fan_count {
                    fans.push(FanRt {
                        id: format!("gpu{g}:{f}"),
                        origin: Origin::Gpu { gpu: g, fan: f },
                        hw_label: if card.can_control {
                            format!("{short} fan {}", f + 1)
                        } else {
                            format!("{short} fan {} · monitor only", f + 1)
                        },
                        duty_min: card.duty_range.0,
                        shaper: Shaper::default(),
                        last_cmd: None,
                        last_write: now,
                        contention: 0,
                        bios_duty: None,
                        kick_until: None,
                        problem: None,
                    });
                }
            }
        }
        self.fans = fans;
        self.system = Arc::new(summary);
        self.ensure_fan_configs();

        // If the last session was killed while it controlled fans, put the
        // firmware's own settings back before doing anything else.
        if self.recover() {
            self.say("Restored fan settings left over from a session that ended abruptly");
        }
        self.journal = Journal::default();
        self.kept_gpu.clear();
        // Curves the last session left in the fan chip go back to the
        // firmware's own before CFUC records "the firmware's settings".
        self.take_back_kept_curves();
    }

    /// When the user switched "keep fan curves after CFUC closes" on, leaves every
    /// fan CFUC drives with a curve or a fixed speed on a curve of its own that
    /// keeps running with CFUC closed: motherboard fans on the fan chip's own
    /// curve, Radeon fans on the card's. Returns how many motherboard fans and how
    /// many graphics card fans were kept, and saves what became of every fan (and
    /// why, for those that went back to the firmware) for the next start to show.
    fn keep_curves(&mut self, how: &str) -> (usize, usize) {
        // Diagnostic runs (which keep no settings) and emergency stops leave
        // nothing behind: everything goes straight back to the firmware.
        if !self.shared.persist || self.shared.emergency.load(Ordering::SeqCst) {
            return (0, 0);
        }
        let (on, fans) = {
            let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
            (cfg.general.keep_curves_on_exit, cfg.fans.clone())
        };
        self.kept_gpu.clear();
        let mut lines = Vec::new();
        let kept = if on {
            let board = self.keep_board_curves(&fans, &mut lines);
            let gpu = self.keep_gpu_curves(&fans, &mut lines);
            (board, gpu)
        } else {
            lines.push(
                "\"Keep fan curves after CFUC closes\" was off, so every fan went back to automatic control.".to_string(),
            );
            (0, 0)
        };
        if on && lines.is_empty() {
            lines.push("No fan was set to a curve or a fixed speed, so there was nothing to keep.".to_string());
        }
        let report = LastClose {
            when: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            how: how.to_string(),
            lines,
        };
        save_last_close(&report);
        self.last_close = Some(Arc::new(report));
        kept
    }

    /// The motherboard half of [`Engine::keep_curves`]: the fan chip's own curve
    /// for every header CFUC drives. Fans that follow only a graphics card and
    /// fans left on Auto go back to the firmware.
    fn keep_board_curves(&mut self, fans: &BTreeMap<String, FanConfig>, lines: &mut Vec<String>) -> usize {
        let cpu_limit = self.system.cpu_limit;
        let cpu_temp = self.cpu.as_ref().and_then(|c| c.temperature());
        // The motherboard fans CFUC was driving: (header, name, mode, fixed speed).
        let managed: Vec<(usize, String, FanMode, f32)> = self
            .fans
            .iter()
            .filter_map(|f| {
                let Origin::Motherboard(i) = f.origin else { return None };
                let fc = fans.get(&f.id)?;
                (fc.mode != FanMode::Auto).then(|| (i, fan_name(f, fc), fc.mode, fc.fixed))
            })
            .collect();
        if managed.is_empty() {
            return 0;
        }
        let back = |lines: &mut Vec<String>, why: &str| {
            for (_, name, ..) in &managed {
                lines.push(format!("{name}: back under the BIOS' control, because {why}."));
            }
        };
        let Some(sio) = self.sio.as_mut() else {
            back(lines, "the fan chip was not available");
            return 0;
        };
        if !sio.supports_native_curves() {
            back(lines, "this fan chip has no curve of its own that CFUC can set");
            return 0;
        }
        // Per header: what the chip was left running, or why not.
        let mut outcome: HashMap<usize, Result<String, String>> = HashMap::new();
        let mut n = 0;
        if sio.keep_kind() == superio::KeepKind::Ite {
            // These chips plan for themselves (and test what they were given).
            let ctx = smartfan::KeepContext { cpu_limit, cpu_temp };
            let mut kept = KeptCurves { chip: sio.chip().to_string(), changes: Vec::new() };
            let mut items: Vec<(usize, smartfan::FanInput)> = Vec::new();
            for f in &self.fans {
                let Origin::Motherboard(i) = f.origin else { continue };
                let Some(fc) = fans.get(&f.id) else { continue };
                if sio.is_controlled(i) {
                    items.push((i, keep_input(fc)));
                }
            }
            // Every header is on record as soon as it is written, then the record is
            // replaced by what was kept in the end.
            let mut provisional = kept.clone();
            let results = sio.keep_fans(&items, &ctx, &mut |changes| {
                provisional.changes.extend_from_slice(changes);
                let _ = write_kept(&provisional);
            });
            for (index, result) in results {
                match result {
                    Ok(changes) => {
                        kept.changes.extend(changes);
                        n += 1;
                        outcome.insert(index, Ok("the fan chip keeps running a straight ramp that follows your curve".to_string()));
                    }
                    Err(e) => {
                        outcome.insert(index, Err(e));
                    }
                }
            }
            if !kept.changes.is_empty() {
                let _ = write_kept(&kept);
            } else {
                let _ = std::fs::remove_file(kept_path());
            }
        } else {
            // What the firmware has set for each header: the temperature input it
            // follows is reused so CFUC does not have to guess which one is the CPU.
            let natives: Vec<Option<smartfan::Native>> = (0..sio.fan_count()).map(|i| sio.read_native(i)).collect();
            let all_sources: Vec<u8> = natives.iter().flatten().map(|n| n.source_id()).collect();
            let mut chip_temps: [Option<i8>; 32] = [None; 32];
            for n in natives.iter().flatten() {
                chip_temps[n.source_id() as usize] = n.source_temp;
            }
            let mut kept = KeptCurves { chip: sio.chip().to_string(), changes: Vec::new() };
            for f in &self.fans {
                let Origin::Motherboard(i) = f.origin else { continue };
                let Some(fc) = fans.get(&f.id) else { continue };
                if fc.mode == FanMode::Auto {
                    continue;
                }
                let Some(Some(native)) = natives.get(i) else {
                    outcome.insert(i, Err("the BIOS's own curve for this header could not be read".to_string()));
                    continue;
                };
                if !sio.is_controlled(i) {
                    outcome.insert(i, Err("CFUC was not driving this header".to_string()));
                    continue;
                }
                if native.source_id() > smartfan::SOURCE_MASK {
                    outcome.insert(i, Err("the BIOS runs this header from a temperature source CFUC does not touch".to_string()));
                    continue;
                }
                let input = keep_input(fc);
                let machine = smartfan::Machine {
                    own_source: native.source_id(),
                    all_sources: &all_sources,
                    cpu_limit,
                    cpu_temp,
                    chip_temps: &chip_temps,
                };
                let Some(plan) = smartfan::make_plan(&input, &machine) else {
                    outcome.insert(i, Err("this fan follows only the graphics card, which the fan chip cannot see".to_string()));
                    continue;
                };
                // A failed attempt has already been undone by the chip driver, so
                // that header simply goes back to the firmware like the others.
                match sio.keep_curve(i, &plan) {
                    Ok(changes) => {
                        kept.changes.extend(changes);
                        n += 1;
                        outcome.insert(i, Ok("the fan chip keeps following your curve (four points)".to_string()));
                        // On record right away, one header at a time.
                        let _ = write_kept(&kept);
                    }
                    Err(e) => {
                        outcome.insert(i, Err(e));
                    }
                }
            }
            if kept.changes.is_empty() {
                let _ = std::fs::remove_file(kept_path());
            }
        }
        for (i, name, mode, fixed) in &managed {
            match outcome.remove(i) {
                Some(Ok(how)) if *mode == FanMode::Fixed => lines.push(format!("{name}: kept at a fixed {fixed:.0} % ({how}).")),
                Some(Ok(how)) => lines.push(format!("{name}: kept ({how}).")),
                Some(Err(why)) => lines.push(format!("{name}: back under the BIOS' control, because {why}.")),
                None => lines.push(format!("{name}: back under the BIOS' control, because CFUC was not driving this header.")),
            }
        }
        n
    }

    /// The graphics card half of [`Engine::keep_curves`]: Radeon cards take a fan
    /// curve of their own, which stays in the card after CFUC has closed. NVIDIA's
    /// driver takes a fixed speed only, so those fans go back to the card.
    fn keep_gpu_curves(&mut self, fans: &BTreeMap<String, FanConfig>, lines: &mut Vec<String>) -> usize {
        let Some(gpu) = self.gpu.as_mut() else { return 0 };
        let mut n = 0;
        for f in &self.fans {
            let Origin::Gpu { gpu: g, fan } = f.origin else { continue };
            let Some(fc) = fans.get(&f.id) else { continue };
            if fc.mode == FanMode::Auto {
                continue;
            }
            let Some(desc) = gpu.gpus.get(g).cloned() else { continue };
            if !desc.can_control {
                continue;
            }
            let name = fan_name(f, fc);
            let input = keep_input(fc);
            let own = format!("gpu{g}");
            let spec = match fc.mode {
                FanMode::Fixed => Ok(GpuKeep::Fixed { duty: fc.fixed.max(input.floor) }),
                _ if fc.curve.sources.is_empty() || fc.curve.sources.contains(&own) => Ok(GpuKeep::Curve {
                    points: fc.curve.points.clone(),
                    floor: input.floor,
                    may_stop: fc.allow_stop && !fc.category.never_stop(),
                    critical: GPU_CRITICAL,
                }),
                _ => Err("this curve follows other sensors than the card's own, and the card cannot see those".to_string()),
            };
            let result = match spec {
                _ if desc.vendor == Vendor::Nvidia => Err(
                    "NVIDIA's driver takes a fixed fan speed only, no curve, so nothing can be left running on the card".to_string(),
                ),
                Err(why) => Err(why),
                Ok(spec) => gpu.keep_curve(g, fan, &spec).map(|points| (spec, points)),
            };
            match result {
                Ok((spec, points)) => {
                    n += 1;
                    self.kept_gpu.push((g, fan));
                    let until = "until Windows restarts or the graphics driver resets";
                    lines.push(match spec {
                        GpuKeep::Fixed { duty } => format!("{name}: kept at a fixed {duty:.0} % on the card {until}."),
                        GpuKeep::Curve { .. } => {
                            let alone = if fc.curve.sources.iter().any(|s| *s != own) {
                                " It follows the card's own temperature only; the card cannot see the other sensors."
                            } else {
                                ""
                            };
                            format!("{name}: kept. The card keeps running your curve ({points} points) {until}.{alone}")
                        }
                    });
                }
                Err(why) => lines.push(format!("{name}: back under the card's own control, because {why}.")),
            }
        }
        n
    }

    /// Gives the firmware's own curve back for every register the last
    /// session set. A register that no longer holds what CFUC wrote (the
    /// firmware re-initialised it after a restart) is left alone.
    fn take_back_kept_curves(&mut self) {
        let path = kept_path();
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        let Ok(kept) = serde_json::from_str::<KeptCurves>(&text) else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        let Some(sio) = self.sio.as_mut() else { return }; // chip not reachable now: try again next time
        if sio.chip() != kept.chip {
            let _ = std::fs::remove_file(&path); // a different board: the record means nothing here
            return;
        }
        if sio.undo_kept(&kept.changes) {
            let _ = std::fs::remove_file(&path);
            self.say("The fan curves CFUC left in the fan chip were handed back to the BIOS");
        }
    }

    /// Creates a configuration entry (name, category, sensible curve) for
    /// every fan that does not have one yet.
    fn ensure_fan_configs(&mut self) {
        let limit = self.system.cpu_limit;
        let mut cfg = self.shared.config.write().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        for f in &self.fans {
            if cfg.fans.contains_key(&f.id) {
                continue;
            }
            let mut fc = FanConfig::default();
            match f.origin {
                Origin::Gpu { gpu, fan } => {
                    fc.name = format!("GPU fan {}", fan + 1);
                    fc.category = Category::Gpu;
                    fc.seen = true;
                    fc.curve = curve::recommend(Profile::Balanced, Category::Gpu, Thermal::Gpu, f.duty_min, None);
                    fc.curve.sources = vec![format!("gpu{gpu}")];
                }
                Origin::Motherboard(i) => {
                    fc.name = format!("Fan header {}", i + 1);
                    fc.curve = curve::recommend(Profile::Balanced, Category::Case, Thermal::Cpu { limit }, 0.0, None);
                    fc.curve.sources = vec!["cpu".into()];
                }
            }
            cfg.fans.insert(f.id.clone(), fc);
            changed = true;
        }
        drop(cfg);
        if changed {
            self.shared.save_config();
        }
    }

    // ---- takeover -----------------------------------------------------------

    /// `announce` reports success to the user; the background guard stays
    /// quiet unless something fails.
    fn spawn_takeover(&mut self, names: Vec<String>, stop: bool, announce: bool) {
        if self.takeover_busy || names.is_empty() {
            return;
        }
        self.takeover_busy = true;
        if stop {
            for n in &names {
                if takeover::kind_of(n) == Some(Kind::Service) && !self.stopped_services.contains(n) {
                    self.stopped_services.push(n.clone());
                }
            }
        } else {
            self.stopped_services.retain(|s| !names.contains(s));
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut failed = Vec::new();
            // Services first: stopping them usually ends their helper
            // processes too, so fewer need to be closed by force.
            let (services, processes): (Vec<_>, Vec<_>) =
                names.iter().partition(|n| takeover::kind_of(n) == Some(Kind::Service));
            for n in services {
                let r = if stop { takeover::stop_service(n) } else { takeover::start_service(n) };
                if let Err(e) = r {
                    failed.push(e);
                }
            }
            if stop {
                std::thread::sleep(Duration::from_millis(400));
                for n in processes {
                    if let Err(e) = takeover::kill_process(n) {
                        failed.push(e);
                    }
                }
            }
            let text = if !failed.is_empty() {
                failed.join("; ")
            } else if !announce {
                String::new()
            } else if stop {
                "Took control of the hardware".to_string()
            } else {
                "Handed control back".to_string()
            };
            let _ = tx.send(Cmd::TakeoverDone(text));
        });
    }

    fn running_targets(&self) -> Vec<String> {
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
        self.conflicts
            .iter()
            .filter(|c| c.running && cfg.takeover.targets.iter().any(|t| t.eq_ignore_ascii_case(&c.name)))
            .map(|c| c.name.clone())
            .collect()
    }

    fn startup_takeover(&mut self) {
        self.conflicts = takeover::scan();
        self.conflicts_at = Instant::now();
        let names = self.running_targets();
        if !names.is_empty() && self.pause.is_none() {
            self.guard_at = Instant::now();
            self.spawn_takeover(names, true, false);
        }
    }

    fn exit_takeover(&mut self) {
        let restore = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).takeover.restore_on_exit;
        if restore {
            for name in std::mem::take(&mut self.stopped_services) {
                let _ = takeover::start_service(&name);
            }
        }
    }

    fn refresh_conflicts(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.conflicts_at) < Duration::from_secs(5) {
            return;
        }
        self.conflicts = takeover::scan();
        self.conflicts_at = now;
        let guard = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).takeover.guard;
        if guard && self.pause.is_none() && !self.takeover_busy && now.duration_since(self.guard_at) >= Duration::from_secs(15) {
            let names = self.running_targets();
            if !names.is_empty() {
                self.guard_at = now;
                self.spawn_takeover(names, true, false);
            }
        }
    }

    // ---- calibration ----------------------------------------------------------

    fn start_calibration(&mut self) {
        if self.calib.is_some() {
            return;
        }
        if self.sio.is_none() {
            self.say("No motherboard fan controller to test");
            return;
        }
        if self.cpu.as_ref().and_then(|c| c.temperature()).is_none() {
            self.say("Fan detection needs a working CPU temperature reading to run safely");
            return;
        }
        self.identify = None;
        self.calib = Some(Calib {
            step: 0,
            since: Instant::now(),
            sum: [0.0; superio::MAX_FANS],
            n: [0; superio::MAX_FANS],
            samples: Default::default(),
        });
    }

    /// After calibration/identify: forget what we wrote so the normal logic
    /// re-applies each fan's configured mode on the next tick.
    fn release_after_override(&mut self) {
        for f in &mut self.fans {
            f.last_cmd = None;
            f.shaper.reset();
        }
    }

    fn finish_calibration(&mut self, calib: Calib) {
        let mut found = 0;
        {
            let mut cfg = self.shared.config.write().unwrap_or_else(|e| e.into_inner());
            for f in &self.fans {
                let Origin::Motherboard(i) = f.origin else { continue };
                let samples = &calib.samples[i];
                let max = samples.iter().map(|s| s[1]).fold(0.0, f32::max);
                let min = samples.iter().map(|s| s[1]).fold(f32::MAX, f32::min);
                let entry = cfg.fans.entry(f.id.clone()).or_default();
                if max < 100.0 || samples.len() < CAL_STEPS.len() {
                    entry.calibration = None;
                    continue;
                }
                found += 1;
                entry.seen = true;
                entry.calibration =
                    Some(Calibration { samples: samples.clone(), responds: max - min > (0.15 * max).max(150.0) });
            }
        }
        self.auto_name();
        self.shared.save_config();
        self.release_after_override();
        self.say(match found {
            0 => "Fan detection finished: no motherboard fan reported a speed".to_string(),
            1 => "Fan detection finished: 1 motherboard fan measured".to_string(),
            n => format!("Fan detection finished: {n} motherboard fans measured"),
        });
    }

    /// Names and categorizes fans the user has not edited, from what the
    /// hardware reveals about them.
    fn auto_name(&mut self) {
        let is_asus = self.system.board.to_ascii_uppercase().contains("ASUS");
        let cpu_fan = self.fans.iter().find(|f| f.origin == Origin::Motherboard(1));
        let cpu_bios = cpu_fan.and_then(|f| f.bios_duty);
        let cpu_max = {
            let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
            cfg.fans.get("mb:1").and_then(|f| f.calibration.as_ref()).map(|c| c.samples.iter().map(|s| s[1]).fold(0.0, f32::max))
        };
        let mut cfg = self.shared.config.write().unwrap_or_else(|e| e.into_inner());
        let mut case_n = 0;
        let mut cpu_n = 1;
        for f in &self.fans {
            let Origin::Motherboard(i) = f.origin else { continue };
            let Some(fc) = cfg.fans.get_mut(&f.id) else { continue };
            if fc.edited || !fc.seen {
                continue;
            }
            let max = fc.calibration.as_ref().map(|c| c.samples.iter().map(|s| s[1]).fold(0.0, f32::max));
            let responds = fc.calibration.as_ref().map(|c| c.responds);
            let twin_of_cpu = i != 1
                && matches!((f.bios_duty, cpu_bios), (Some(a), Some(b)) if (a - b).abs() <= 1.5)
                && matches!((max, cpu_max), (Some(a), Some(b)) if b > 0.0 && (a - b).abs() / b <= 0.2);
            let (name, category) = if i == 1 {
                ("CPU fan".to_string(), Category::CpuCooler)
            } else if twin_of_cpu {
                // Same firmware duty and same speed range as the CPU fan:
                // the second fan of the CPU cooler (CPU_OPT header).
                cpu_n += 1;
                (format!("CPU fan {cpu_n}"), Category::CpuCooler)
            } else if responds == Some(false) && max.is_some_and(|m| m >= 1500.0) {
                ("Pump".to_string(), Category::Pump)
            } else if is_asus && i == 6 {
                // ASUS wires the chip's last channel to the AIO_PUMP header.
                ("AIO pump".to_string(), Category::Pump)
            } else {
                case_n += 1;
                (format!("Case fan {case_n}"), Category::Case)
            };
            let limit = self.system.cpu_limit;
            if fc.category != category || fc.name != name {
                fc.name = name;
                fc.category = category;
            }
            // Refresh the stored curve only while the fan is still unused.
            if fc.mode == FanMode::Auto {
                let sources = std::mem::take(&mut fc.curve.sources);
                fc.curve = curve::recommend(Profile::Balanced, category, Thermal::Cpu { limit }, 0.0, fc.calibration.as_ref());
                fc.curve.sources = if sources.is_empty() { vec!["cpu".into()] } else { sources };
            }
        }
    }

    // ---- the control cycle ---------------------------------------------------------

    fn hold(&mut self, id: &str, value: Option<f32>) -> Option<f32> {
        match value {
            Some(v) => {
                self.held.insert(id.to_string(), (v, 0));
                Some(v)
            }
            None => {
                let e = self.held.get_mut(id)?;
                e.1 += 1;
                (e.1 <= SENSOR_HOLD_TICKS).then_some(e.0)
            }
        }
    }

    // ---- stepping aside for anti-cheat software ----------------------------------

    /// Looks for anti-cheat software and returns why CFUC should be paused,
    /// if it should be.
    fn anticheat_wants_pause(&mut self) -> Option<String> {
        let (enabled, extra) = {
            let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
            (cfg.general.anticheat_pause, cfg.general.anticheat_watch.clone())
        };
        self.detected = anticheat::detect(&extra);
        if self.manual_pause {
            Some("paused by you".to_string())
        } else if enabled && !self.detected.is_empty() {
            Some(format!("anti-cheat active: {}", self.detected.join(", ")))
        } else {
            None
        }
    }

    /// Pauses or resumes as needed. Called once a second.
    fn check_anticheat(&mut self) {
        match self.anticheat_wants_pause() {
            Some(reason) => {
                self.ac_seen_at = Instant::now();
                if self.pause.is_none() {
                    self.enter_pause(reason);
                } else {
                    self.pause = Some(reason);
                }
            }
            None => {
                if self.pause.is_some() && self.ac_seen_at.elapsed() >= AC_RESUME_AFTER {
                    self.leave_pause();
                }
            }
        }
    }

    /// Hands every fan back first, then closes every connection to the PawnIO
    /// driver. Nothing here hides anything: it simply gets CFUC out of the
    /// anti-cheat's way. (PawnIO is a Plug and Play driver, so Windows keeps it
    /// loaded; `sc stop` is refused with error 1052.)
    fn enter_pause(&mut self, reason: String) {
        let (kept_board, kept_gpu) = self.keep_curves("paused");
        if let Some(sio) = self.sio.as_mut() {
            sio.restore_all();
        }
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.restore_all();
        }
        self.write_journal();
        self.calib = None;
        self.identify = None;
        for f in &mut self.fans {
            f.last_cmd = None;
            f.kick_until = None;
            f.problem = None;
            f.shaper.reset();
        }
        self.sio = None;
        self.cpu = None;
        self.last_sio = None;
        self.sio_misses = 0;
        self.held.clear();
        self.shared.hw_paused.store(true, Ordering::SeqCst);

        let plural = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        self.say(match (kept_board, kept_gpu) {
            (0, 0) => format!("Paused ({reason}). Your fans are back under BIOS control."),
            (b, 0) => format!(
                "Paused ({reason}). {} follow{} the curve inside the fan chip; the rest are back under BIOS control.",
                plural(b, "motherboard fan"),
                if b == 1 { "s" } else { "" }
            ),
            (0, g) => format!(
                "Paused ({reason}). {} follow{} the curve inside the card; the rest are back under BIOS control.",
                plural(g, "graphics card fan"),
                if g == 1 { "s" } else { "" }
            ),
            (b, g) => format!(
                "Paused ({reason}). {} and {} keep following their curves on the fan chip and the card; the rest are back under BIOS control.",
                plural(b, "motherboard fan"),
                plural(g, "graphics card fan")
            ),
        });
        self.pause = Some(reason);
        self.tick_paused();
    }

    /// Takes control again: scans the hardware from scratch, which reopens the
    /// driver connections and also restores any fan left behind.
    fn leave_pause(&mut self) {
        self.pause = None;
        self.shared.hw_paused.store(false, Ordering::SeqCst);
        self.scan_hardware(true);
        self.shared.rgb_generation.fetch_add(1, Ordering::SeqCst);
        self.say("Resumed: fan control is back on");
        self.tick_paused_done();
    }

    /// Publishes the "just resumed" state immediately instead of at the next cycle.
    fn tick_paused_done(&mut self) {
        self.last_tick = Instant::now() - Duration::from_secs(60);
    }

    /// The cheap cycle used while paused: the graphics card is read (read-only,
    /// through NVIDIA's own library) and nothing else. No fan is written and no
    /// PawnIO call is made.
    fn tick_paused(&mut self) {
        let gpu_r: Vec<GpuReadings> =
            self.gpu.as_ref().map(|g| (0..g.gpus.len()).map(|i| g.read(i)).collect()).unwrap_or_default();
        let mut temps = Vec::new();
        for (i, r) in gpu_r.iter().enumerate() {
            temps.push(TempState {
                id: format!("gpu{i}"),
                label: self.gpu_label(i),
                kind: TempKind::Gpu,
                value: r.temp,
                primary: self.gpu_is_primary(i),
            });
        }
        let fans: Vec<FanState> = self
            .fans
            .iter()
            .map(|f| {
                let (rpm, duty) = match f.origin {
                    Origin::Motherboard(_) => (None, None),
                    Origin::Gpu { gpu, fan } => gpu_r
                        .get(gpu)
                        .and_then(|r| r.fans.get(fan as usize))
                        .map(|x| (x.1, x.0))
                        .unwrap_or((None, None)),
                };
                FanState {
                    id: f.id.clone(),
                    origin: f.origin,
                    hw_label: f.hw_label.clone(),
                    rpm,
                    duty,
                    target: None,
                    controlled: false,
                    duty_min: f.duty_min,
                    curve_temp: None,
                    contention: f.contention,
                    problem: None,
                }
            })
            .collect();
        self.refresh_conflicts();
        let snap = Snapshot {
            tick: self.tick,
            system: self.system.clone(),
            fans,
            temps,
            gpu_load: gpu_r.first().and_then(|r| r.load),
            gpu_power: gpu_r.first().and_then(|r| r.power_w),
            conflicts: self.conflicts.clone(),
            calibration: None,
            identify: None,
            failsafe: None,
            message: self.message.clone(),
            busy: self.takeover_busy,
            paused: self.pause.clone(),
            paused_by_user: self.manual_pause,
            anticheat: self.detected.clone(),
            last_close: self.last_close.clone(),
        };
        *self.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        self.shared.request_repaint();
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().clamp(0.05, 5.0);
        self.last_tick = now;
        self.tick += 1;
        if self.pause.is_some() {
            self.tick_paused();
            return;
        }

        // ---- read everything -------------------------------------------------
        let cpu_raw = self.cpu.as_ref().and_then(|c| c.temperature());
        let cpu_temp = self.hold("cpu", cpu_raw);
        let gpu_r: Vec<GpuReadings> =
            self.gpu.as_ref().map(|g| (0..g.gpus.len()).map(|i| g.read(i)).collect()).unwrap_or_default();
        self.apply_experimental();
        let sio_fresh = self.sio.as_mut().and_then(|s| s.update());
        let sio_ok = sio_fresh.is_some();
        if self.sio.is_some() {
            if sio_ok {
                self.sio_misses = 0;
                self.last_sio = sio_fresh;
            } else {
                self.sio_misses += 1;
                if self.sio_misses > SENSOR_HOLD_TICKS {
                    self.last_sio = None;
                }
            }
        }

        let is_asus = self.system.board.to_ascii_uppercase().contains("ASUS");
        let mut temps = Vec::with_capacity(12);
        if self.cpu.is_some() {
            temps.push(TempState { id: "cpu".into(), label: "CPU".into(), kind: TempKind::Cpu, value: cpu_temp, primary: true });
        }
        for (i, r) in gpu_r.iter().enumerate() {
            let id = format!("gpu{i}");
            let value = self.hold(&id, r.temp);
            let label = self.gpu_label(i);
            let primary = self.gpu_is_primary(i);
            temps.push(TempState { id, label, kind: TempKind::Gpu, value, primary });
        }
        if let Some(r) = &self.last_sio {
            for (key, label, t) in &r.temps {
                let label = if is_asus && *key == "cputin" { "VRM" } else { label };
                temps.push(TempState {
                    id: format!("mb:{key}"),
                    label: label.to_string(),
                    kind: TempKind::Board,
                    value: Some(*t),
                    primary: matches!(*key, "systin" | "cputin"),
                });
            }
        }

        // Remember what the firmware does on its own, and note live headers.
        let mut spinning = Vec::new();
        if let Some(r) = &self.last_sio {
            for f in &mut self.fans {
                if let Origin::Motherboard(i) = f.origin {
                    if f.bios_duty.is_none() && r.mode[i] != 0 {
                        f.bios_duty = r.duty[i];
                    }
                    if r.rpm[i].is_some_and(|v| v > 0) {
                        spinning.push(f.id.clone());
                    }
                }
            }
        }
        if !spinning.is_empty() {
            let need = {
                let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
                spinning.iter().any(|id| cfg.fans.get(id).is_some_and(|f| !f.seen))
            };
            if need {
                {
                    let mut cfg = self.shared.config.write().unwrap_or_else(|e| e.into_inner());
                    for id in &spinning {
                        if let Some(f) = cfg.fans.get_mut(id) {
                            f.seen = true;
                        }
                    }
                }
                self.auto_name();
                self.shared.save_config();
            }
        }

        // ---- calibration / identify bookkeeping -------------------------------------
        let limit = self.system.cpu_limit;
        let mut calib_progress = None;
        if let Some(mut c) = self.calib.take() {
            let too_hot = cpu_temp.is_none_or(|t| t >= limit - 8.0);
            if too_hot {
                self.release_after_override();
                self.say("Fan detection stopped: the CPU got too warm to continue safely");
            } else {
                let settle = if c.step == 0 { CAL_SETTLE_FIRST } else { CAL_SETTLE };
                let elapsed = now.duration_since(c.since);
                let mut done = false;
                if elapsed >= settle && sio_ok {
                    if let Some(r) = &self.last_sio {
                        for i in 0..superio::MAX_FANS {
                            c.sum[i] += r.rpm[i].unwrap_or(0) as f32;
                            c.n[i] += 1;
                        }
                    }
                    if c.n[0] >= CAL_SAMPLES {
                        for i in 0..superio::MAX_FANS {
                            c.samples[i].push([CAL_STEPS[c.step], c.sum[i] / c.n[i] as f32]);
                        }
                        c.sum = [0.0; superio::MAX_FANS];
                        c.n = [0; superio::MAX_FANS];
                        c.step += 1;
                        c.since = now;
                        done = c.step >= CAL_STEPS.len();
                    }
                }
                if done {
                    self.finish_calibration(c);
                } else {
                    let per_step = CAL_SETTLE.as_secs_f32() + CAL_SAMPLES as f32;
                    let within = (now.duration_since(c.since).as_secs_f32() / per_step).min(1.0);
                    calib_progress = Some(Progress {
                        fraction: ((c.step as f32 + within) / CAL_STEPS.len() as f32).min(1.0),
                        text: format!("Measuring every fan at {:.0} %", CAL_STEPS[c.step]),
                    });
                    self.calib = Some(c);
                }
            }
        }
        if self.identify.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.identify = None;
            self.release_after_override();
        }

        // ---- decide ------------------------------------------------------------------
        // The processor's own graphics report their temperature too; it follows the
        // CPU and must not push the graphics card's fans to full speed.
        let gpu_hot = gpu_r
            .iter()
            .enumerate()
            .any(|(i, r)| !self.gpu_is_integrated(i) && r.temp.is_some_and(|t| t >= GPU_CRITICAL));
        let cpu_hot = cpu_temp.is_some_and(|t| t >= limit - 2.0);
        let mut failsafe: Option<String> = None;
        let calib_duty = self.calib.as_ref().map(|c| CAL_STEPS[c.step]);
        let identify_id = self.identify.as_ref().map(|(id, _)| id.clone());

        let mut decisions: Vec<(Option<f32>, Option<f32>)> = Vec::with_capacity(self.fans.len());
        {
            let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner());
            for f in &mut self.fans {
                let is_mb = matches!(f.origin, Origin::Motherboard(_));
                let fc = cfg.fans.get(&f.id);
                let mut curve_temp = None;

                let mut target = if let (true, Some(d)) = (is_mb, calib_duty) {
                    Some(d)
                } else if identify_id.as_deref() == Some(f.id.as_str()) {
                    Some(100.0)
                } else {
                    match fc.map(|c| c.mode) {
                        None | Some(FanMode::Auto) => {
                            f.shaper.reset();
                            None
                        }
                        Some(FanMode::Fixed) => {
                            f.shaper.reset();
                            fc.map(|c| c.fixed)
                        }
                        Some(FanMode::Curve) => {
                            let fc = fc.expect("checked above");
                            let default_source = match f.origin {
                                Origin::Gpu { gpu, .. } => format!("gpu{gpu}"),
                                Origin::Motherboard(_) => "cpu".to_string(),
                            };
                            let reading = if fc.curve.sources.is_empty() {
                                temps.iter().find(|t| t.id == default_source).and_then(|t| t.value)
                            } else {
                                // The hottest listed sensor drives the fan; if
                                // any of them is missing we cannot know that
                                // it is not the hottest.
                                let mut hottest: Option<f32> = Some(f32::MIN);
                                for s in &fc.curve.sources {
                                    let v = temps.iter().find(|t| &t.id == s).and_then(|t| t.value);
                                    hottest = match (hottest, v) {
                                        (Some(h), Some(v)) => Some(h.max(v)),
                                        _ => None,
                                    };
                                }
                                hottest
                            };
                            match reading {
                                Some(t) => {
                                    // Start the ramp from where the fan is
                                    // now, so taking over never jolts it.
                                    let current = match f.origin {
                                        Origin::Motherboard(i) => self.last_sio.as_ref().and_then(|r| r.duty[i]),
                                        Origin::Gpu { gpu, fan } => {
                                            gpu_r.get(gpu).and_then(|r| r.fans.get(fan as usize)).and_then(|x| x.0)
                                        }
                                    };
                                    if let Some(current) = current {
                                        f.shaper.seed(current);
                                    }
                                    let duty = f.shaper.step(&fc.curve, t, dt);
                                    curve_temp = f.shaper.effective_temp();
                                    Some(duty)
                                }
                                None => {
                                    f.shaper.reset();
                                    failsafe = Some("A temperature sensor stopped answering: its fans run at full speed".into());
                                    Some(100.0)
                                }
                            }
                        }
                    }
                };

                // Safety rails, only for fans we are responsible for.
                if let (Some(t), Some(fc)) = (target.as_mut(), fc) {
                    let hot = if is_mb { cpu_hot } else { gpu_hot };
                    if hot && calib_duty.is_none() {
                        *t = 100.0;
                        failsafe = Some(if is_mb {
                            "CPU is at its thermal limit: motherboard fans run at full speed".into()
                        } else {
                            "GPU is very hot: its fans run at full speed".into()
                        });
                    }
                    let floor = fc.category.safety_floor().max(f.duty_min);
                    let may_stop = fc.allow_stop && !fc.category.never_stop();
                    if *t < 0.5 && may_stop {
                        *t = 0.0;
                    } else if *t < floor.max(1.0) {
                        *t = if may_stop && floor < 1.0 { 0.0 } else { floor.max(1.0) };
                    }
                    *t = t.clamp(0.0, 100.0);
                }
                decisions.push((target, curve_temp));
            }
        }

        // ---- write --------------------------------------------------------------------
        for (f, (target, _)) in self.fans.iter_mut().zip(&decisions) {
            match f.origin {
                Origin::Motherboard(i) => {
                    let Some(sio) = self.sio.as_mut() else { continue };
                    if !sio_ok {
                        continue; // bus busy this cycle; keep what is applied
                    }
                    // A fan that can only be read (or that sits behind the switched-off
                    // experimental option) is never written to.
                    if !sio.controllable(i) {
                        continue;
                    }
                    let r = self.last_sio.as_ref().expect("fresh reading");
                    match *target {
                        Some(mut duty) => {
                            // A stopped fan may not start at a low duty:
                            // give it a short push first.
                            let stopped = r.rpm[i] == Some(0) && r.duty[i].is_none_or(|d| d < 1.0);
                            if duty > 0.0 && duty < 35.0 && stopped && f.kick_until.is_none() {
                                f.kick_until = Some(now + Duration::from_secs(2));
                            }
                            match f.kick_until {
                                Some(until) if now < until && duty > 0.0 => duty = duty.max(35.0),
                                Some(_) => f.kick_until = None,
                                None => {}
                            }
                            let raw = (duty * 2.55).round() as u8;
                            // Someone put the header back into an automatic
                            // mode, or the output drifted from what we set.
                            let overridden = f.last_cmd.is_some() && r.mode[i] != 0;
                            let drifted = f
                                .last_cmd
                                .is_some_and(|c| r.duty[i].is_some_and(|d| (d - c as f32 / 2.55).abs() > 1.5));
                            if overridden {
                                f.contention += 1;
                            }
                            if (f.last_cmd != Some(raw) || overridden || drifted) && sio.set_duty(i, duty) {
                                f.last_cmd = Some(raw);
                                f.last_write = now;
                            }
                        }
                        None => {
                            if sio.is_controlled(i) && sio.restore(i) {
                                f.last_cmd = None;
                            }
                        }
                    }
                }
                Origin::Gpu { gpu, fan } => {
                    let Some(nv) = self.gpu.as_mut() else { continue };
                    // A card whose driver only reports (no fan control) is never written to.
                    if nv.gpus.get(gpu).is_some_and(|d| !d.can_control) {
                        continue;
                    }
                    match *target {
                        // 0 % means "let the card use its own zero-RPM mode".
                        Some(duty) if duty >= 1.0 => {
                            let raw = duty.round() as u8;
                            let stale = now.duration_since(f.last_write) >= Duration::from_secs(5);
                            if f.last_cmd != Some(raw) || stale {
                                match nv.set_duty(gpu, fan, duty) {
                                    Ok(()) => {
                                        f.last_cmd = Some(raw);
                                        f.last_write = now;
                                        f.problem = None;
                                    }
                                    // The backend waits before it tries again; the reason
                                    // stays on the fan's tile until a request works.
                                    Err(why) => f.problem = Some(why),
                                }
                            }
                        }
                        _ => {
                            f.problem = None;
                            if nv.is_controlled(gpu, fan) && nv.restore(gpu, fan) {
                                f.last_cmd = None;
                            }
                        }
                    }
                }
            }
        }

        self.write_journal();
        self.refresh_conflicts();

        // ---- publish ------------------------------------------------------------------
        let fans = self
            .fans
            .iter()
            .zip(&decisions)
            .map(|(f, (target, curve_temp))| {
                let (rpm, duty, controlled) = match f.origin {
                    Origin::Motherboard(i) => (
                        self.last_sio.as_ref().and_then(|r| r.rpm[i]),
                        self.last_sio.as_ref().and_then(|r| r.duty[i]),
                        self.sio.as_ref().is_some_and(|s| s.is_controlled(i)),
                    ),
                    Origin::Gpu { gpu, fan } => {
                        let r = gpu_r.get(gpu).and_then(|r| r.fans.get(fan as usize));
                        (
                            r.and_then(|x| x.1),
                            r.and_then(|x| x.0),
                            self.gpu.as_ref().is_some_and(|n| n.is_controlled(gpu, fan)),
                        )
                    }
                };
                // A motherboard fan that can only be read says so on its tile.
                let read_only = matches!(f.origin, Origin::Motherboard(i) if self.sio.as_ref().is_some_and(|s| !s.controllable(i)));
                FanState {
                    id: f.id.clone(),
                    origin: f.origin,
                    hw_label: if read_only { format!("{} · monitor only", f.hw_label) } else { f.hw_label.clone() },
                    rpm,
                    duty,
                    target: *target,
                    controlled,
                    duty_min: f.duty_min,
                    curve_temp: *curve_temp,
                    contention: f.contention,
                    problem: f.problem.clone(),
                }
            })
            .collect();

        if self.sio.is_some() && self.sio_misses > SENSOR_HOLD_TICKS && failsafe.is_none() {
            failsafe = Some("The motherboard fan chip is not answering (another program may be using it)".into());
        }

        let snap = Snapshot {
            tick: self.tick,
            system: self.system.clone(),
            fans,
            temps,
            gpu_load: gpu_r.first().and_then(|r| r.load),
            gpu_power: gpu_r.first().and_then(|r| r.power_w),
            conflicts: self.conflicts.clone(),
            calibration: calib_progress,
            identify: self.identify.as_ref().map(|(id, _)| id.clone()),
            failsafe,
            message: self.message.clone(),
            busy: self.takeover_busy,
            paused: None,
            paused_by_user: false,
            anticheat: self.detected.clone(),
            last_close: self.last_close.clone(),
        };
        *self.shared.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        self.shared.request_repaint();
    }
}

/// Rewrites every fan's curve for `profile` and switches the fans that are
/// present to curve control. Returns how many fans were set up.
pub fn apply_recommended(cfg: &mut Config, snap: &Snapshot, profile: Profile) -> usize {
    let limit = snap.system.cpu_limit;
    let has_cpu = snap.temp("cpu").is_some();
    let mut count = 0;
    for f in &snap.fans {
        let Some(fc) = cfg.fans.get_mut(&f.id) else { continue };
        let (thermal, sources) = match f.origin {
            Origin::Gpu { gpu, .. } => (Thermal::Gpu, vec![format!("gpu{gpu}")]),
            Origin::Motherboard(_) => {
                if !fc.seen || !has_cpu {
                    continue;
                }
                // Case fans also help the graphics card, so they listen to both.
                let case_like = !matches!(fc.category, Category::CpuCooler | Category::Pump | Category::Radiator);
                match (case_like, snap.temp("gpu0").is_some()) {
                    (true, true) => (Thermal::Mixed { cpu_limit: limit }, vec!["cpu".to_string(), "gpu0".to_string()]),
                    _ => (Thermal::Cpu { limit }, vec!["cpu".to_string()]),
                }
            }
        };
        fc.curve = curve::recommend(profile, fc.category, thermal, f.duty_min, fc.calibration.as_ref());
        fc.curve.sources = sources;
        fc.allow_stop = fc.category == Category::Gpu && profile != Profile::Performance;
        if fc.allow_stop {
            // Below the ramp the card's own zero-RPM mode takes over.
            let first = fc.curve.points[0];
            fc.curve.points.insert(0, [first[0] - 5.0, 0.0]);
        }
        fc.mode = FanMode::Curve;
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Curve;
    use crate::hw::gpu::{GpuBackend, GpuDesc, GpuReadings};

    type Calls = Arc<Mutex<Vec<(usize, u32, GpuKeep)>>>;

    /// A card that records what it was asked to keep.
    struct Card {
        descs: Vec<GpuDesc>,
        calls: Calls,
        fail: bool,
    }

    impl GpuBackend for Card {
        fn gpus(&self) -> &[GpuDesc] {
            &self.descs
        }
        fn read(&self, _: usize) -> GpuReadings {
            GpuReadings::default()
        }
        fn set_duty(&mut self, _: usize, _: u32, _: f32) -> Result<(), String> {
            Ok(())
        }
        fn is_controlled(&self, _: usize, _: u32) -> bool {
            false
        }
        fn restore(&mut self, _: usize, _: u32) -> bool {
            true
        }
        fn force_default(&mut self, _: usize, _: u32) -> bool {
            true
        }
        fn controlled(&self) -> Vec<(usize, u32)> {
            Vec::new()
        }
        fn restore_all(&mut self) {}
        fn keep_curve(&mut self, gpu: usize, fan: u32, keep: &GpuKeep) -> Result<usize, String> {
            self.calls.lock().unwrap().push((gpu, fan, keep.clone()));
            if self.fail { Err("the driver said no".into()) } else { Ok(5) }
        }
        fn report(&self) -> Vec<String> {
            Vec::new()
        }
    }

    fn desc(name: &str, vendor: Vendor) -> GpuDesc {
        GpuDesc {
            name: name.into(),
            vendor,
            api: "test",
            fan_count: 1,
            duty_range: (0.0, 100.0),
            integrated: false,
            can_control: true,
            verified: false,
            note: String::new(),
        }
    }

    fn engine(descs: Vec<GpuDesc>, fail: bool) -> (Engine, Calls) {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            config: RwLock::new(Config::default()),
            snapshot: Mutex::new(Arc::new(Snapshot::default())),
            rgb: Mutex::new(Vec::new()),
            tx: Mutex::new(tx.clone()),
            quit: AtomicBool::new(false),
            repaint: Mutex::new(None),
            rgb_generation: AtomicU32::new(0),
            hw_paused: AtomicBool::new(false),
            threads: Mutex::new(Vec::new()),
            engine_done: AtomicBool::new(false),
            persist: false,
            emergency: AtomicBool::new(false),
        });
        let mut e = Engine::new(shared, rx, tx);
        let calls: Calls = Arc::default();
        let n = descs.len();
        e.gpu = Some(Gpus::from_backends(vec![Box::new(Card { descs, calls: calls.clone(), fail })]));
        e.fans = (0..n)
            .map(|g| FanRt {
                id: format!("gpu{g}:0"),
                origin: Origin::Gpu { gpu: g, fan: 0 },
                hw_label: format!("Card {g} fan 1"),
                duty_min: 0.0,
                shaper: Shaper::default(),
                last_cmd: None,
                last_write: Instant::now(),
                contention: 0,
                bios_duty: None,
                kick_until: None,
                problem: None,
            })
            .collect();
        (e, calls)
    }

    fn fan(mode: FanMode, sources: &[&str]) -> FanConfig {
        FanConfig {
            name: "Front".into(),
            category: Category::Gpu,
            mode,
            fixed: 55.0,
            curve: Curve { sources: sources.iter().map(|s| s.to_string()).collect(), ..Curve::default() },
            ..FanConfig::default()
        }
    }

    fn configs(items: Vec<(&str, FanConfig)>) -> BTreeMap<String, FanConfig> {
        items.into_iter().map(|(id, fc)| (id.to_string(), fc)).collect()
    }

    #[test]
    fn a_radeon_fan_on_the_cards_own_curve_is_kept_with_the_users_points_and_the_thermal_rail() {
        let (mut e, calls) = engine(vec![desc("AMD Radeon RX 5700 XT", Vendor::Amd)], false);
        let mut lines = Vec::new();
        let n = e.keep_gpu_curves(&configs(vec![("gpu0:0", fan(FanMode::Curve, &["gpu0"]))]), &mut lines);
        assert_eq!(n, 1);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        match &calls[0] {
            (0, 0, GpuKeep::Curve { points, floor, may_stop, critical }) => {
                assert_eq!(points, &Curve::default().points);
                assert_eq!((*floor, *may_stop, *critical), (1.0, false, GPU_CRITICAL));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(e.kept_gpu, vec![(0, 0)]);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("Front: kept.") && lines[0].contains("5 points") && lines[0].contains("restarts"), "{lines:?}");
    }

    #[test]
    fn a_fixed_speed_is_kept_and_a_fan_that_may_stop_gets_its_floor_of_zero() {
        let (mut e, calls) = engine(vec![desc("AMD Radeon RX 7800 XT", Vendor::Amd)], false);
        let mut lines = Vec::new();
        e.keep_gpu_curves(&configs(vec![("gpu0:0", fan(FanMode::Fixed, &[]))]), &mut lines);
        assert_eq!(calls.lock().unwrap()[0].2, GpuKeep::Fixed { duty: 55.0 });
        assert!(lines[0].contains("fixed 55 %"), "{lines:?}");

        let (mut e, calls) = engine(vec![desc("AMD Radeon RX 7800 XT", Vendor::Amd)], false);
        let mut stop = fan(FanMode::Curve, &[]);
        stop.allow_stop = true;
        e.keep_gpu_curves(&configs(vec![("gpu0:0", stop)]), &mut Vec::new());
        let first = calls.lock().unwrap()[0].2.clone();
        match first {
            GpuKeep::Curve { floor, may_stop, .. } => assert_eq!((floor, may_stop), (0.0, true)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_cannot_be_kept_goes_back_and_the_report_says_why() {
        // 0: a Radeon fan that follows only the processor, 1: an NVIDIA fan, 2: one left on Auto,
        // 3: a Radeon fan whose driver refuses.
        let descs = vec![
            desc("AMD Radeon RX 7800 XT", Vendor::Amd),
            desc("NVIDIA GeForce RTX 3080", Vendor::Nvidia),
            desc("AMD Radeon RX 6600", Vendor::Amd),
        ];
        let (mut e, calls) = engine(descs, false);
        let mut lines = Vec::new();
        let n = e.keep_gpu_curves(
            &configs(vec![
                ("gpu0:0", fan(FanMode::Curve, &["cpu"])),
                ("gpu1:0", fan(FanMode::Curve, &["gpu1"])),
                ("gpu2:0", fan(FanMode::Auto, &[])),
            ]),
            &mut lines,
        );
        assert_eq!(n, 0);
        assert!(calls.lock().unwrap().is_empty(), "nothing was asked of a card that cannot do it");
        assert!(e.kept_gpu.is_empty());
        assert_eq!(lines.len(), 2, "fans on Auto are not mentioned: {lines:?}");
        assert!(lines[0].contains("other sensors") && lines[0].contains("card's own control"), "{lines:?}");
        assert!(lines[1].contains("NVIDIA") && lines[1].contains("fixed fan speed only"), "{lines:?}");

        let (mut e, _) = engine(vec![desc("AMD Radeon RX 7800 XT", Vendor::Amd)], true);
        let mut lines = Vec::new();
        assert_eq!(e.keep_gpu_curves(&configs(vec![("gpu0:0", fan(FanMode::Curve, &[]))]), &mut lines), 0);
        assert!(e.kept_gpu.is_empty());
        assert_eq!(lines, vec!["Front: back under the card's own control, because the driver said no.".to_string()]);
    }

    #[test]
    fn a_curve_that_also_follows_other_sensors_is_kept_on_the_cards_temperature_alone() {
        let (mut e, _) = engine(vec![desc("AMD Radeon RX 7800 XT", Vendor::Amd)], false);
        let mut lines = Vec::new();
        e.keep_gpu_curves(&configs(vec![("gpu0:0", fan(FanMode::Curve, &["cpu", "gpu0"]))]), &mut lines);
        assert!(lines[0].contains("card's own temperature only"), "{lines:?}");
    }

    #[test]
    fn the_journal_remembers_which_card_fans_were_left_on_purpose() {
        // The journal of a session that closed with a curve left in the card.
        let journal = Journal { gpu_fans: vec![(0, 0)], kept_gpu: vec![(0, 0)], ..Journal::default() };
        let text = serde_json::to_string(&journal).unwrap();
        assert_eq!(serde_json::from_str::<Journal>(&text).unwrap(), journal);
        // An older journal has no such field and still reads.
        let old: Journal = serde_json::from_str(r#"{"chip":"","headers":[],"gpu_fans":[[0,0]]}"#).unwrap();
        assert!(old.kept_gpu.is_empty());
    }

    #[test]
    fn the_last_close_report_survives_a_round_trip_and_an_old_file_reads() {
        let report = LastClose { when: 1_700_000_000, how: "closed".into(), lines: vec!["Front: kept.".into()] };
        let text = serde_json::to_string(&report).unwrap();
        assert_eq!(serde_json::from_str::<LastClose>(&text).unwrap(), report);
        assert_eq!(serde_json::from_str::<LastClose>("{}").unwrap(), LastClose::default());
    }
}