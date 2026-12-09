// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Lighting workers: one thread per device family so a slow bus (memory
//! modules on SMBus) can never stall a fast one (the USB controller).

use crate::config::ZoneConfig;
use crate::engine::{RgbDevice, RgbZone, Shared};
use crate::hw::{aura, hid, smbus, sysinfo};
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
