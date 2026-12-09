// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Lighting workers: one thread per device family so a slow bus (memory
//! modules on SMBus) can never stall a fast one (the USB controller).

use crate::config::ZoneConfig;
use crate::engine::{RgbDevice, RgbZone, Shared};
use crate::hw::{adl_i2c, aura, hid, mystic, mystic_gpu, nvapi, smbus, sysinfo};
use crate::rgb;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

type Rgb = [u8; 3];

pub fn start(shared: &Arc<Shared>) {
    let s = shared.clone();
    let h = std::thread::Builder::new().name("aura".into()).spawn(move || aura_thread(s)).expect("aura thread");
    shared.add_thread(h);
    let s = shared.clone();
    let h = std::thread::Builder::new().name("memory-rgb".into()).spawn(move || fury_thread(s)).expect("memory thread");
    shared.add_thread(h);
    let s = shared.clone();
    let h = std::thread::Builder::new().name("mystic".into()).spawn(move || mystic_thread(s)).expect("mystic thread");
    shared.add_thread(h);
    let s = shared.clone();
    let h = std::thread::Builder::new().name("mystic-gpu".into()).spawn(move || mystic_gpu_thread(s)).expect("mystic gpu thread");
    shared.add_thread(h);
}

fn publish(shared: &Shared, device: RgbDevice) {
    let mut list = shared.rgb.lock().unwrap_or_else(|e| e.into_inner());
    match list.iter_mut().find(|d| d.id == device.id) {
        Some(slot) => *slot = device,
        None => list.push(device),
    }
    drop(list);
    shared.request_repaint();
}

fn unpublish(shared: &Shared, id: &str) {
    shared.rgb.lock().unwrap_or_else(|e| e.into_inner()).retain(|d| d.id != id);
}

/// Adds default settings for zones the configuration has not seen before.
fn ensure_zone_configs(shared: &Shared, zones: &[RgbZone]) {
    let missing = {
        let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner());
        zones.iter().any(|z| !cfg.lighting.zones.contains_key(&z.id))
    };
    if missing {
        {
            let mut cfg = shared.config.write().unwrap_or_else(|e| e.into_inner());
            for z in zones {
                cfg.lighting.zones.entry(z.id.clone()).or_insert(ZoneConfig { enabled: true, leds: z.fixed_leds.unwrap_or(60) });
            }
        }
        shared.save_config();
    }
}

/// Sleeps in short slices so shutdown and rescans are noticed quickly.
fn nap(shared: &Shared, total: Duration, generation: u32) -> bool {
    let end = Instant::now() + total;
    loop {
        if shared.quit.load(Ordering::SeqCst) {
            return false;
        }
        if shared.rgb_generation.load(Ordering::SeqCst) != generation {
            return true;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

// ---------------------------------------------------------------------------

const AURA_ID: &str = "aura";

/// Stable configuration keys: "aura:mb" for the fixed zone, "aura:argb1",
/// "aura:argb2", ... for the addressable headers in controller order.
fn aura_zone_ids(zones: &[aura::AuraZone]) -> Vec<String> {
    let mut header = 0;
    zones
        .iter()
        .map(|z| {
            if z.fixed_leds.is_some() {
                "aura:mb".to_string()
            } else {
                header += 1;
                format!("aura:argb{header}")
            }
        })
        .collect()
}

fn open_aura(shared: &Shared) -> Option<(aura::AuraUsb, Vec<RgbZone>)> {
    let devices = hid::enumerate();
    let Some(info) = aura::find(&devices) else {
        unpublish(shared, AURA_ID);
        return None;
    };
    match aura::AuraUsb::open(info) {
        Ok(dev) => {
            let zones: Vec<RgbZone> = dev
                .zones
                .iter()
                .zip(aura_zone_ids(&dev.zones))
                .map(|(z, id)| RgbZone {
                    id,
                    name: z.name.clone(),
                    fixed_leds: z.fixed_leds,
                    max_leds: aura::ARGB_MAX_LEDS,
                })
                .collect();
            ensure_zone_configs(shared, &zones);
            publish(
                shared,
                RgbDevice {
                    id: AURA_ID.into(),
                    name: "ASUS Aura motherboard controller".into(),
                    detail: format!("USB · firmware {}", dev.firmware),
                    zones: zones.clone(),
                    error: None,
                },
            );
            Some((dev, zones))
        }
        Err(e) => {
            publish(
                shared,
                RgbDevice {
                    id: AURA_ID.into(),
                    name: "ASUS Aura motherboard controller".into(),
                    detail: "USB".into(),
                    zones: Vec::new(),
                    error: Some(e),
                },
            );
            None
        }
    }
}

fn aura_thread(shared: Arc<Shared>) {
    let epoch = Instant::now();
    let mut generation = shared.rgb_generation.load(Ordering::SeqCst);
    let mut device = open_aura(&shared);
    let mut last: Vec<Vec<Rgb>> = Vec::new();
    let mut frames: Vec<Option<Vec<Rgb>>> = Vec::new();
    let mut reassert_at = Instant::now();
    let mut retry_at = Instant::now() + Duration::from_secs(10);

    loop {
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        let g = shared.rgb_generation.load(Ordering::SeqCst);
        if g != generation || (device.is_none() && Instant::now() >= retry_at) {
            generation = g;
            device = open_aura(&shared);
            last.clear();
            retry_at = Instant::now() + Duration::from_secs(10);
        }

        let mut pause = Duration::from_millis(200);
        if let Some((dev, zones)) = device.as_mut() {
            let temp_snapshot = shared.snapshot();
            let enabled;
            {
                let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner());
                let l = &cfg.lighting;
                enabled = l.enabled;
                frames.clear();
                if enabled {
                    let t = epoch.elapsed().as_secs_f64();
                    let temp = temp_snapshot.temp(&l.temp_source);
                    for z in zones.iter() {
                        let zc = l.zones.get(&z.id).cloned().unwrap_or_default();
                        if !zc.enabled {
                            frames.push(None);
                            continue;
                        }
                        let n = z.fixed_leds.unwrap_or(zc.leds).min(z.max_leds);
                        let mut buf = Vec::with_capacity(n);
                        rgb::render(l, t, n, temp, &mut buf);
                        frames.push(Some(buf));
                    }
                    if l.effect.animated() {
                        pause = Duration::from_millis(1000 / l.fps.clamp(5, 60) as u64);
                    }
                }
            }

            if enabled {
                // Every few seconds claim the controller again, in case
                // another program switched it back to its own effects.
                let reassert = Instant::now() >= reassert_at;
                if reassert {
                    dev.invalidate();
                    reassert_at = Instant::now() + Duration::from_secs(3);
                }
                last.resize(frames.len(), Vec::new());
                let mut failed = false;
                for (i, frame) in frames.iter().enumerate() {
                    let Some(frame) = frame else { continue };
                    if !reassert && last[i] == *frame {
                        continue;
                    }
                    if dev.set_zone(i, frame) {
                        last[i].clone_from(frame);
                    } else {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    // Unplugged or grabbed exclusively; look for it again later.
                    device = None;
                    last.clear();
                    retry_at = Instant::now() + Duration::from_secs(3);
                    publish(
                        &shared,
                        RgbDevice {
                            id: AURA_ID.into(),
                            name: "ASUS Aura motherboard controller".into(),
                            detail: "USB".into(),
                            zones: Vec::new(),
                            error: Some("the controller stopped accepting data".into()),
                        },
                    );
                }
            } else {
                last.clear();
            }
        }
        if !nap(&shared, pause, generation) {
            break;
        }
    }
}

// ---------------------------------------------------------------------------

const FURY_ID: &str = "fury";
const FURY_ZONE: &str = "fury:dimms";

enum Fury {
    Found(smbus::FuryRam),
    /// The modules have no lighting controller; nothing to retry.
    Absent,
    /// The bus could not be used right now; worth trying again later.
    Busy,
}

fn open_fury(shared: &Shared) -> Fury {
    let busy = |e: String| {
        publish(
            shared,
            RgbDevice {
                id: FURY_ID.into(),
                name: "Kingston FURY DDR5 RGB memory".into(),
                detail: "SMBus".into(),
                zones: Vec::new(),
                error: Some(e),
            },
        );
        Fury::Busy
    };
    let bus = match smbus::Piix4::open() {
        Ok(b) => b,
        Err(_) => {
            unpublish(shared, FURY_ID);
            return Fury::Absent;
        }
    };
    match smbus::FuryRam::detect(bus) {
        Ok(Some(ram)) => {
            let zones = vec![RgbZone {
                id: FURY_ZONE.into(),
                name: format!("{} memory modules", ram.addresses.len()),
                fixed_leds: Some(ram.led_count()),
                max_leds: ram.led_count(),
            }];
            ensure_zone_configs(shared, &zones);
            publish(
                shared,
                RgbDevice {
                    id: FURY_ID.into(),
                    name: "Kingston FURY DDR5 RGB memory".into(),
                    detail: format!("SMBus · {} modules · experimental", ram.addresses.len()),
                    zones,
                    error: None,
                },
            );
            Fury::Found(ram)
        }
        Ok(None) => {
            // Plain (non-RGB) FURY modules: nothing to show.
            unpublish(shared, FURY_ID);
            Fury::Absent
        }
        Err(e) => busy(e),
    }
}

fn fury_thread(shared: Arc<Shared>) {
    // The SMBus is only touched when the firmware tables say this exact kind
    // of memory is installed.
    let present = sysinfo::read().has_fury_ddr5();
    if !present {
        return;
    }
    let epoch = Instant::now();
    let mut generation = shared.rgb_generation.load(Ordering::SeqCst);
    let mut retry_at: Option<Instant> = None;
    let open = |retry_at: &mut Option<Instant>| match open_fury(&shared) {
        Fury::Found(ram) => {
            *retry_at = None;
            Some(ram)
        }
        Fury::Absent => {
            *retry_at = None;
            None
        }
        Fury::Busy => {
            *retry_at = Some(Instant::now() + Duration::from_secs(20));
            None
        }
    };
    let mut device = open(&mut retry_at);
    let mut one = Vec::new();
    let mut all: Vec<Rgb> = Vec::new();

    loop {
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        if shared.hw_paused.load(Ordering::SeqCst) {
            // An anti-cheat is running: let go of the driver and stay away from
            // it. The engine bumps the generation when it resumes, which
            // reopens the device below.
            device = None;
            retry_at = None;
            generation = shared.rgb_generation.load(Ordering::SeqCst);
            if !nap(&shared, Duration::from_millis(250), generation) {
                break;
            }
            continue;
        }
        let g = shared.rgb_generation.load(Ordering::SeqCst);
        if g != generation || (device.is_none() && retry_at.is_some_and(|at| Instant::now() >= at)) {
            generation = g;
            device = open(&mut retry_at);
        }

        let mut pause = Duration::from_millis(300);
        if let Some(ram) = device.as_mut() {
            let snapshot = shared.snapshot();
            let mut go = false;
            {
                let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner());
                let l = &cfg.lighting;
                let zone_on = l.zones.get(FURY_ZONE).map(|z| z.enabled).unwrap_or(true);
                if l.enabled && zone_on {
                    go = true;
                    let t = epoch.elapsed().as_secs_f64();
                    rgb::render(l, t, smbus::FURY_LEDS_PER_DIMM, snapshot.temp(&l.temp_source), &mut one);
                    all.clear();
                    for _ in 0..ram.addresses.len() {
                        all.extend_from_slice(&one);
                    }
                    if l.effect.animated() {
                        pause = Duration::from_millis(80);
                    }
                }
            }
            // The modules take the color at full scale; brightness is
            // already folded into the rendered colors.
            if go && !ram.apply(&all, 100) {
                pause = Duration::from_millis(1000);
            }
        }
        if !nap(&shared, pause, generation) {
            break;
        }
    }
}

// ---------------------------------------------------------------------------

const MYSTIC_ID: &str = "mystic";
const MYSTIC_ZONE: &str = "mystic:board";
const MYSTIC_NAME: &str = "MSI Mystic Light motherboard controller";
/// Colour changes go out at most this often. MSI's controller firmware has had
/// trouble with third-party programs, so it is never hammered.
const MYSTIC_MIN_INTERVAL: Duration = Duration::from_millis(400);

fn mystic_problem(shared: &Shared, error: String) -> Option<mystic::MysticLight> {
    publish(
        shared,
        RgbDevice {
            id: MYSTIC_ID.into(),
            name: MYSTIC_NAME.into(),
            detail: "USB · experimental".into(),
            zones: Vec::new(),
            error: Some(error),
        },
    );
    None
}

fn open_mystic(shared: &Shared) -> Option<mystic::MysticLight> {
    let devices = hid::enumerate();
    let Some(info) = mystic::find(&devices) else {
        unpublish(shared, MYSTIC_ID);
        return None;
    };
    let dev = match hid::HidDevice::open(info) {
        Ok(d) => d,
        Err(e) => return mystic_problem(shared, e),
    };
    match mystic::MysticLight::open(dev) {
        Ok(light) => {
            let zones = vec![RgbZone {
                id: MYSTIC_ZONE.into(),
                name: format!("All lit board zones ({}), one colour", light.zones()),
                fixed_leds: Some(1),
                max_leds: 1,
            }];
            ensure_zone_configs(shared, &zones);
            publish(
                shared,
                RgbDevice {
                    id: MYSTIC_ID.into(),
                    name: MYSTIC_NAME.into(),
                    detail: format!("USB · {:?} report · experimental, untested", light.layout()),
                    zones,
                    error: None,
                },
            );
            Some(light)
        }
        Err(e) => mystic_problem(shared, e),
    }
}

/// A lighting controller that shows one colour for everything and can give the
/// device its own settings back.
trait OneColor {
    fn set_color(&mut self, color: Rgb) -> bool;
    fn restore(&mut self);
}

impl OneColor for mystic::MysticLight {
    fn set_color(&mut self, color: Rgb) -> bool {
        mystic::MysticLight::set_color(self, color)
    }
    fn restore(&mut self) {
        let _ = mystic::MysticLight::restore(self);
    }
}

impl OneColor for mystic_gpu::MysticGpu {
    fn set_color(&mut self, color: Rgb) -> bool {
        mystic_gpu::MysticGpu::set_color(self, color)
    }
    fn restore(&mut self) {
        mystic_gpu::MysticGpu::restore(self)
    }
}

/// What distinguishes one experimental one-colour device from another.
struct OneColorSpec<D> {
    id: &'static str,
    zone: &'static str,
    /// The experimental switch in the settings.
    wanted: fn(&crate::config::Config) -> bool,
    /// A setting that changes which devices `open` may pick: when it changes,
    /// the device is looked for again at once instead of after the retry wait.
    search_key: fn(&crate::config::Config) -> bool,
    open: fn(&Shared) -> Option<D>,
    /// Reports that the device stopped answering.
    problem: fn(&Shared, String),
    min_interval: Duration,
    /// Let go of the device while an anti-cheat has CFUC paused.
    stop_while_paused: bool,
}

/// Drives an experimental one-colour controller. Does nothing at all (not even
/// looking for the device) until the user switches the experimental option on,
/// and gives the device its own settings back when it is switched off, when
/// lighting control is turned off and when CFUC quits. Colour changes go out
/// at most every `min_interval`, so a controller whose firmware has trouble
/// with third-party programs is never hammered.
fn one_color_thread<D: OneColor>(shared: Arc<Shared>, spec: OneColorSpec<D>) {
    let epoch = Instant::now();
    let mut generation = shared.rgb_generation.load(Ordering::SeqCst);
    let mut device: Option<D> = None;
    let mut shown = false;
    let mut retry_at = Instant::now();
    let mut sent: Option<(Rgb, Instant)> = None;
    let mut frame: Vec<Rgb> = Vec::new();
    let mut search_key = (spec.search_key)(&shared.config.read().unwrap_or_else(|e| e.into_inner()));

    loop {
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        let (wanted, key) = {
            let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner());
            ((spec.wanted)(&cfg), (spec.search_key)(&cfg))
        };
        if key != search_key {
            search_key = key;
            // A different set of devices may qualify now: look again, and give
            // back the one in use so the new search starts from a clean state.
            device = None;
            sent = None;
            retry_at = Instant::now();
        }
        if !wanted {
            if device.is_some() || shown {
                device = None; // gives the device its own settings back
                unpublish(&shared, spec.id);
                shown = false;
                sent = None;
            }
            generation = shared.rgb_generation.load(Ordering::SeqCst);
            retry_at = Instant::now();
            if !nap(&shared, Duration::from_millis(500), generation) {
                break;
            }
            continue;
        }
        if spec.stop_while_paused && shared.hw_paused.load(Ordering::SeqCst) {
            // An anti-cheat is running: hand the device back and stay away.
            // The engine bumps the generation when it resumes.
            device = None;
            sent = None;
            retry_at = Instant::now();
            generation = shared.rgb_generation.load(Ordering::SeqCst);
            if !nap(&shared, Duration::from_millis(250), generation) {
                break;
            }
            continue;
        }

        let g = shared.rgb_generation.load(Ordering::SeqCst);
        if g != generation {
            generation = g;
            device = None;
            sent = None;
            retry_at = Instant::now();
        }
        if device.is_none() && Instant::now() >= retry_at {
            device = (spec.open)(&shared);
            shown = true;
            sent = None;
            retry_at = Instant::now() + Duration::from_secs(30);
        }

        let mut pause = Duration::from_millis(500);
        if let Some(light) = device.as_mut() {
            let snapshot = shared.snapshot();
            let mut color = None;
            {
                let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner());
                let l = &cfg.lighting;
                let zone_on = l.zones.get(spec.zone).map(|z| z.enabled).unwrap_or(true);
                if l.enabled && zone_on {
                    rgb::render(l, epoch.elapsed().as_secs_f64(), 1, snapshot.temp(&l.temp_source), &mut frame);
                    color = frame.first().copied();
                    if l.effect.animated() {
                        pause = Duration::from_millis(250);
                    }
                }
            }
            match color {
                Some(c) => {
                    let due = sent.is_none_or(|(last, at)| last != c && at.elapsed() >= spec.min_interval);
                    if due {
                        if light.set_color(c) {
                            sent = Some((c, Instant::now()));
                        } else {
                            device = None;
                            sent = None;
                            retry_at = Instant::now() + Duration::from_secs(10);
                            (spec.problem)(&shared, "the controller stopped accepting data".into());
                        }
                    }
                }
                None => {
                    // Lighting control or this zone is off: the device shows its own settings again.
                    if sent.take().is_some() {
                        light.restore();
                    }
                }
            }
        }
        if !nap(&shared, pause, generation) {
            break;
        }
    }
}

fn mystic_thread(shared: Arc<Shared>) {
    one_color_thread(
        shared,
        OneColorSpec {
            id: MYSTIC_ID,
            zone: MYSTIC_ZONE,
            wanted: |c| c.general.experimental_mystic_light,
            search_key: |_| false,
            open: open_mystic,
            problem: |s, e| {
                mystic_problem(s, e);
            },
            min_interval: MYSTIC_MIN_INTERVAL,
            stop_while_paused: false,
        },
    );
}

// ---------------------------------------------------------------------------

const MYSTIC_GPU_ID: &str = "mystic-gpu";
const MYSTIC_GPU_ZONE: &str = "mystic:gpu";
const MYSTIC_GPU_NAME: &str = "MSI Mystic Light graphics card";
/// Every colour change is several separate I2C transfers on the card's own bus.
const MYSTIC_GPU_MIN_INTERVAL: Duration = Duration::from_millis(300);

fn mystic_gpu_problem(shared: &Shared, name: &str, error: String) -> Option<mystic_gpu::MysticGpu> {
    publish(
        shared,
        RgbDevice {
            id: MYSTIC_GPU_ID.into(),
            name: name.into(),
            detail: "graphics card I2C · experimental".into(),
            zones: Vec::new(),
            error: Some(error),
        },
    );
    None
}

/// A card CFUC may try to drive, and the way to reach its lighting chip.
struct GpuCandidate {
    card: &'static mystic_gpu::Card,
    bus: Box<dyn mystic_gpu::I2cBus + Send>,
}

/// The cards on the built-in list (NVIDIA through NvAPI, Radeon through ADL), in
/// that order, then, only if the user asked for it, MSI Radeon cards that are
/// not on the list. Reads nothing from any card's bus.
fn mystic_gpu_candidates(try_unlisted: bool) -> Vec<GpuCandidate> {
    let mut out = Vec::new();
    if let Ok(gpus) = nvapi::gpus() {
        for g in gpus {
            if let Some(card) = mystic_gpu::find_card(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device) {
                out.push(GpuCandidate { card, bus: Box::new(g.bus()) });
            }
        }
    }
    if let Ok(gpus) = adl_i2c::gpus() {
        for g in &gpus {
            if let Some(card) = mystic_gpu::find_card(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device) {
                out.push(GpuCandidate { card, bus: Box::new(g.bus()) });
            }
        }
        if try_unlisted {
            for g in &gpus {
                if let Some(card) =
                    mystic_gpu::unlisted_msi_radeon(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device, &g.name)
                {
                    out.push(GpuCandidate { card, bus: Box::new(g.bus()) });
                }
            }
        }
    }
    out
}

/// Opens the lighting controller of the first candidate card that answers like
/// the known controller.
fn open_mystic_gpu(shared: &Shared) -> Option<mystic_gpu::MysticGpu> {
    let try_unlisted = shared.config.read().unwrap_or_else(|e| e.into_inner()).general.experimental_mystic_gpu_unlisted;
    let candidates = mystic_gpu_candidates(try_unlisted);
    if candidates.is_empty() {
        unpublish(shared, MYSTIC_GPU_ID);
        return None;
    }
    let mut first_problem: Option<(&'static str, String)> = None;
    for GpuCandidate { card, bus } in candidates {
        match mystic_gpu::MysticGpu::open(bus, card) {
            Ok(light) => {
                let zones = vec![RgbZone {
                    id: MYSTIC_GPU_ZONE.into(),
                    name: "All lights on the card, one colour".into(),
                    fixed_leds: Some(1),
                    max_leds: 1,
                }];
                ensure_zone_configs(shared, &zones);
                publish(
                    shared,
                    RgbDevice {
                        id: MYSTIC_GPU_ID.into(),
                        name: card.name.into(),
                        detail: "graphics card I2C · experimental".into(),
                        zones,
                        error: None,
                    },
                );
                return Some(light);
            }
            Err(e) => {
                first_problem.get_or_insert((card.name, e));
            }
        }
    }
    let (name, error) = first_problem.expect("there was at least one candidate");
    mystic_gpu_problem(shared, name, error)
}

fn mystic_gpu_thread(shared: Arc<Shared>) {
    one_color_thread(
        shared,
        OneColorSpec {
            id: MYSTIC_GPU_ID,
            zone: MYSTIC_GPU_ZONE,
            wanted: |c| c.general.experimental_mystic_gpu,
            search_key: |c| c.general.experimental_mystic_gpu_unlisted,
            open: open_mystic_gpu,
            problem: |s, e| {
                mystic_gpu_problem(s, MYSTIC_GPU_NAME, e);
            },
            min_interval: MYSTIC_GPU_MIN_INTERVAL,
            stop_while_paused: true,
        },
    );
}
