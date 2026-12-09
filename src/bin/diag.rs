// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Command line diagnostics.
//!
//!   cfuc-diag scan                     full hardware report (read-only)
//!   cfuc-diag gpu                      graphics cards only: NVIDIA and AMD (read-only)
//!   cfuc-diag mystic                   MSI Mystic Light motherboard controller: reads its configuration (read-only)
//!   cfuc-diag gpulight [write] [unlisted]
//!                                      MSI graphics card lighting controller (NVIDIA and Radeon): lists the cards
//!                                      with their PCI ids and reads its state (read-only); with `write`, shows
//!                                      red/green/blue on it and puts the card's lighting back; a card that is
//!                                      not on the list is written to only with `write unlisted`
//!   cfuc-diag smartfan [seconds]       the fan curve each motherboard fan header runs by itself (read-only;
//!                                      Nuvoton and ITE chips); repeats once a second for the given time
//!   cfuc-diag watch [seconds]          raw readings once a second (read-only)
//!   cfuc-diag engine [seconds]         run the engine without controlling anything
//!   cfuc-diag fan <id> <duty> [secs]   hold one fan at a fixed duty, then hand it back
//!   cfuc-diag calibrate                run the fan detection sweep and print the result
//!   cfuc-diag recommend [profile]      detection sweep, then run the optimized curves for 20 s
//!   cfuc-diag light <effect> [secs]    run a lighting effect
//!   cfuc-diag conflicts                list other fan/RGB software
//!   cfuc-diag takeover <name>...       stop the named conflicting services/programs
//!   cfuc-diag release <name>...        start the named services again
//!
//! None of these touch the saved settings.

use cfuc::config::{Config, Effect, FanMode, Profile};
use cfuc::engine::{self, Cmd, Snapshot};
use cfuc::hw::mystic_gpu;
use cfuc::hw::{adl_i2c, amdcpu, aura, gpu::Gpus, hid, mystic, nvapi, pawnio::PawnIo, smbus, superio, sysinfo};
use cfuc::{lighting, takeover};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, default: u64| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(default);
    match args.first().map(String::as_str) {
        Some("scan") | None => scan(),
        Some("gpu") => graphics(),
        Some("mystic") => mystic_report(),
        Some("gpulight") => match args.get(1).map(String::as_str) {
            Some("watch") => gpu_light_watch(num(2, 30)),
            _ => gpu_light(args[1..].iter().any(|a| a == "write"), args[1..].iter().any(|a| a == "unlisted")),
        },
        Some("smartfan") => smartfan_report(num(1, 1)),
        Some("watch") => watch(num(1, 5) as u32),
        Some("engine") => run_engine(Config::default(), num(1, 5), |_, _| {}),
        Some("fan") => {
            let (Some(id), Some(duty)) = (args.get(1).cloned(), args.get(2).and_then(|s| s.parse::<f32>().ok())) else {
                return eprintln!("usage: fan <id> <duty> [seconds]");
            };
            let secs = num(3, 8);
            let mut applied = false;
            run_engine(Config::default(), secs + 4, move |shared, snap| {
                if !applied && snap.tick >= 2 {
                    let mut cfg = shared.config.write().unwrap();
                    match cfg.fans.get_mut(&id) {
                        Some(f) => {
                            f.mode = FanMode::Fixed;
                            f.fixed = duty;
                            println!(">>> {id} fixed at {duty} %");
                        }
                        None => println!(">>> no fan with id {id}"),
                    }
                    applied = true;
                }
                if applied && snap.tick == secs + 2 {
                    let mut cfg = shared.config.write().unwrap();
                    cfg.fans.values_mut().for_each(|f| f.mode = FanMode::Auto);
                    println!(">>> back to automatic");
                }
            });
        }
        Some("calibrate") => calibrate(None),
        Some("recommend") => calibrate(Some(match args.get(1).map(String::as_str) {
            Some("silent") => Profile::Silent,
            Some("performance") => Profile::Performance,
            _ => Profile::Balanced,
        })),
        Some("light") => {
            let effect = match args.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("static") => Effect::Static,
                Some("gradient") => Effect::Gradient,
                Some("breathing") => Effect::Breathing,
                Some("cycle") => Effect::Cycle,
                Some("comet") => Effect::Comet,
                Some("temperature") => Effect::Temperature,
                _ => Effect::Wave,
            };
            let mut cfg = Config::default();
            cfg.lighting.enabled = true;
            cfg.lighting.effect = effect;
            run_engine(cfg, num(2, 8), |shared, snap| {
                if snap.tick % 3 == 1 {
                    for d in shared.rgb.lock().unwrap().iter() {
                        println!(
                            "    rgb {} | {} | zones {:?} | error {:?}",
                            d.name,
                            d.detail,
                            d.zones.iter().map(|z| (z.id.as_str(), z.fixed_leds)).collect::<Vec<_>>(),
                            d.error
                        );
                    }
                }
            });
        }
        Some("autostart") => {
            // Registers THIS executable, so only use it to check that Task
            // Scheduler accepts the definition, then switch it off again.
            use cfuc::autostart;
            match args.get(1).map(String::as_str) {
                Some("on") => println!("enable: {:?}", autostart::enable()),
                Some("off") => println!("disable: {:?}", autostart::disable()),
                _ => {}
            }
            println!("state: {:?}", autostart::state());
        }
        Some("guard") => {
            // Runs the engine with the named programs as takeover targets and
            // lighting on: they are stopped at start, kept stopped, and the
            // services are started again on exit.
            let secs = num(1, 12);
            let mut cfg = Config::default();
            cfg.takeover.targets = args[2.min(args.len())..].to_vec();
            cfg.takeover.guard = true;
            cfg.lighting.enabled = true;
            run_engine(cfg, secs, |shared, snap| {
                if snap.tick % 2 == 0 {
                    let running: Vec<&str> = snap.conflicts.iter().filter(|c| c.running).map(|c| c.name.as_str()).collect();
                    println!("    still running: {running:?} busy={}", snap.busy);
                    for d in shared.rgb.lock().unwrap().iter() {
                        println!("    rgb {} error {:?}", d.name, d.error);
                    }
                }
            });
        }
        Some("identify") => {
            let Some(id) = args.get(1).cloned() else { return eprintln!("usage: identify <id>") };
            let mut sent = false;
            run_engine(Config::default(), 14, move |shared, snap| {
                if !sent && snap.tick >= 2 {
                    shared.send(Cmd::Identify(id.clone()));
                    sent = true;
                }
            });
        }
        Some("reset-header") => {
            // Recovery tool: put one motherboard header back into a firmware
            // control mode by hand, e.g. `reset-header 1 0x40`.
            let index = args.get(1).and_then(|s| s.parse::<usize>().ok());
            let mode = args.get(2).and_then(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16).ok());
            let (Some(index), Some(mode)) = (index, mode) else {
                return eprintln!("usage: reset-header <header index from 0> <mode register in hex>");
            };
            match superio::detect().driver {
                Some(mut drv) => println!("header {index} mode -> 0x{mode:02X}: {}", drv.force_restore(index, mode, None)),
                None => println!("no supported fan controller"),
            }
        }
        Some("smbus-probe") => {
            // Read-only look at the memory slots' SMBus addresses.
            match smbus::Piix4::open() {
                Ok(bus) => {
                    let Some(_guard) = bus.lock(2000) else { return println!("SMBus is held by another program") };
                    let previous = bus.select_primary_port();
                    println!("io base 0x{:04X}, selected port before: {previous:?}", bus.io_base);
                    let present: Vec<String> =
                        (0x08u8..0x78).filter(|&a| bus.probe(a)).map(|a| format!("0x{a:02X}")).collect();
                    println!("addresses that answer: {}", present.join(" "));
                    for base in [0x50u8, 0x60] {
                        for slot in 0..8u8 {
                            let a = base + slot;
                            let ack = bus.probe(a);
                            let w1 = bus.read_word_data(a, 0x01);
                            let w6 = bus.read_word_data(a, 0x06);
                            if ack || w1.is_ok() {
                                println!("0x{a:02X}: receive-byte ack={ack} word[1]={w1:04X?} word[6]={w6:04X?}");
                            }
                        }
                    }
                    if let Ok(p) = previous {
                        bus.restore_port(p);
                    }
                }
                Err(e) => println!("unavailable: {e}"),
            }
        }
        Some("conflicts") => {
            for c in takeover::scan() {
                println!(
                    "{:?} {:32} running={} start={:?} claims={:?} | {}",
                    c.kind, c.name, c.running, c.start_type, c.claims, c.label
                );
            }
        }
        Some("takeover") => {
            for name in &args[1..] {
                println!("{name}: {:?}", takeover::stop(name));
            }
        }
        Some("release") => {
            for name in &args[1..] {
                println!("{name}: {:?}", takeover::start_service(name));
            }
        }
        Some(other) => eprintln!("unknown command: {other}"),
    }
}

fn print_snapshot(snap: &Snapshot) {
    let temps: Vec<String> = snap
        .temps
        .iter()
        .filter(|t| t.primary)
        .map(|t| format!("{} {}", t.label, t.value.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into())))
        .collect();
    println!("[{:>3}] {}", snap.tick, temps.join(" | "));
    for f in &snap.fans {
        if f.rpm.unwrap_or(0) == 0 && !f.controlled && f.target.is_none() {
            continue;
        }
        println!(
            "      {:7} {:22} rpm {:>5} duty {:>5} target {:>5} ctl={} contention={}",
            f.id,
            f.hw_label,
            f.rpm.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
            f.duty.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".into()),
            f.target.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".into()),
            f.controlled,
            f.contention
        );
    }
    if let Some(p) = &snap.calibration {
        println!("      calibration {:.0} % · {}", p.fraction * 100.0, p.text);
    }
    if let Some(f) = &snap.failsafe {
        println!("      FAILSAFE: {f}");
    }
}

/// Runs the real engine with an in-memory configuration for `seconds`,
/// calling `each` after every new snapshot. Always hands the hardware back.
fn run_engine(mut config: Config, seconds: u64, mut each: impl FnMut(&Arc<engine::Shared>, &Snapshot)) {
    config.sanitize();
    config.takeover.restore_on_exit = true;
    let lights = config.lighting.enabled;
    let shared = engine::start(config, false);
    if lights {
        lighting::start(&shared);
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut last_tick = 0;
    let mut last_message = 0;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        let snap = shared.snapshot();
        if snap.tick == last_tick {
            continue;
        }
        last_tick = snap.tick;
        if snap.tick == 1 {
            println!("board {} | cpu {} (limit {} C)", snap.system.board, snap.system.cpu, snap.system.cpu_limit);
            for n in &snap.system.notes {
                println!("note: {n}");
            }
        }
        print_snapshot(&snap);
        if let Some((serial, text)) = &snap.message {
            if *serial != last_message {
                last_message = *serial;
                println!(">>> {text}");
            }
        }
        each(&shared, &snap);
    }
    shared.shutdown();
    println!("engine stopped, hardware handed back");
}

fn calibrate(then: Option<Profile>) {
    let mut started = false;
    let mut finished_at: Option<u64> = None;
    let mut applied = false;
    let tail = if then.is_some() { 22 } else { 3 };
    run_engine(Config::default(), 75 + tail, move |shared, snap| {
        if !started && snap.tick >= 2 {
            shared.send(Cmd::Calibrate);
            started = true;
            return;
        }
        if started && finished_at.is_none() && snap.calibration.is_none() && snap.tick > 4 {
            finished_at = Some(snap.tick);
            let cfg = shared.config.read().unwrap();
            for (id, f) in &cfg.fans {
                if let Some(c) = &f.calibration {
                    println!("    {id} \"{}\" {:?} responds={} samples {:?}", f.name, f.category, c.responds, c.samples);
                } else {
                    println!("    {id} \"{}\" {:?} seen={} (no measurement)", f.name, f.category, f.seen);
                }
            }
        }
        if let (Some(profile), Some(_), false) = (then, finished_at, applied) {
            applied = true;
            let mut cfg = shared.config.write().unwrap();
            let n = engine::apply_recommended(&mut cfg, snap, profile);
            println!(">>> applied {profile:?} curves to {n} fans");
            for (id, f) in &cfg.fans {
                if f.mode == FanMode::Curve {
                    println!("    {id} \"{}\" sources {:?} points {:?} stop={}", f.name, f.curve.sources, f.curve.points, f.allow_stop);
                }
            }
        }
    });
}

fn scan() {
    let sys = sysinfo::read();
    let cpu = amdcpu::cpuid();
    println!("== System ==");
    println!("board   : {} {}", sys.board_vendor, sys.board_model);
    println!("bios    : {}", sys.bios_version);
    println!("cpu     : {} ({} family 0x{:X} model 0x{:X})", cpu.brand, cpu.vendor, cpu.family, cpu.model);
    println!("tj limit: {} C", amdcpu::thermal_limit(&cpu));
    for m in &sys.memory {
        println!(
            "memory  : {} | {} | {} | {} MB | {}",
            m.locator,
            m.manufacturer,
            m.part_number,
            m.size_mb,
            if m.ddr5 { "DDR5" } else { "other" }
        );
    }

    println!("\n== PawnIO ==");
    println!("available: {}", PawnIo::available());

    println!("\n== CPU temperature ==");
    match amdcpu::AmdCpu::open(&cpu) {
        Ok(c) => println!("Tctl: {:?}", c.temperature()),
        Err(e) => println!("unavailable: {e}"),
    }

    println!("\n== Super I/O ==");
    let det = superio::detect();
    if let Some(e) = &det.error {
        println!("error: {e}");
    }
    for c in &det.chips {
        println!(
            "chip {} id 0x{:04X} at port 0x{:02X} base {:?} supported={} verified={} {}",
            c.name,
            c.id,
            c.port,
            c.base.map(|b| format!("0x{b:04X}")),
            c.supported,
            c.verified,
            c.note
        );
    }
    if let Some(mut drv) = det.driver {
        for pass in 0..2 {
            match drv.update() {
                Some(r) => {
                    println!("-- reading {pass} --");
                    for i in 0..drv.fan_count() {
                        println!(
                            "fan {} ({:8}) rpm {:>6} duty {:>5}% mode 0x{:02X}",
                            i + 1,
                            drv.pin_name(i),
                            r.rpm[i].map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                            r.duty[i].map_or_else(|| "-".to_string(), |d| format!("{d:.1}")),
                            r.mode[i]
                        );
                    }
                    for (key, label, t) in &r.temps {
                        println!("temp {key:8} {label:22} {t:.1} C");
                    }
                }
                None => println!("-- reading {pass}: bus busy or invalid --"),
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
    }

    println!("\n== Graphics cards ==");
    graphics();

    println!("\n== HID devices ==");
    let devices = hid::enumerate();
    for d in &devices {
        println!(
            "{:04X}:{:04X} usage {:04X}:{:04X} in {:3} out {:3} | {} | {} | {}",
            d.vid,
            d.pid,
            d.usage_page,
            d.usage,
            d.input_len,
            d.output_len,
            hid::vendor_name(d.vid).unwrap_or("?"),
            d.manufacturer,
            d.product
        );
    }

    println!("\n== ASUS Aura USB ==");
    match aura::find(&devices) {
        Some(info) => match aura::AuraUsb::open(info) {
            Ok(a) => {
                println!("firmware: {}", a.firmware);
                for z in &a.zones {
                    println!("zone: {} fixed_leds={:?}", z.name, z.fixed_leds);
                }
                for row in a.config.chunks(6) {
                    println!("  cfg {}", row.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
                }
            }
            Err(e) => println!("open failed: {e}"),
        },
        None => println!("no controller found"),
    }

    println!("\n== SMBus / memory lighting ==");
    match smbus::Piix4::open() {
        Ok(bus) => {
            println!("controller io base 0x{:04X}", bus.io_base);
            if sys.has_fury_ddr5() {
                match smbus::FuryRam::detect(bus) {
                    Ok(Some(f)) => println!("Kingston FURY RGB modules at {:02X?} ({} LEDs)", f.addresses, f.led_count()),
                    Ok(None) => println!("Kingston FURY modules have no lighting controller (non-RGB kit)"),
                    Err(e) => println!("Kingston FURY: {e}"),
                }
            } else {
                println!("no supported RGB memory in the SMBIOS table; bus left untouched");
            }
        }
        Err(e) => println!("unavailable: {e}"),
    }

    println!("\n== Other fan / RGB software ==");
    for c in takeover::scan() {
        println!("{:?} {:32} running={} start={:?} | {}", c.kind, c.name, c.running, c.start_type, c.label);
    }
}

/// Everything the graphics drivers (NVIDIA's NVML, AMD's ADLX) say about each
/// card. Read-only: no fan is touched.
fn graphics() {
    let (gpus, notes) = Gpus::open();
    for n in &notes {
        println!("note: {n}");
    }
    if gpus.is_empty() {
        println!("no graphics card could be read");
        return;
    }
    for line in gpus.report() {
        println!("{line}");
    }
    println!("\nin CFUC's numbering:");
    for (i, g) in gpus.gpus.iter().enumerate() {
        println!(
            "  gpu{i}: {} | {:?} | {} | fans {} | control {} | verified on real hardware {}",
            g.name,
            g.vendor,
            if g.integrated { "integrated" } else { "discrete" },
            g.fan_count,
            g.can_control,
            g.verified
        );
    }
}

/// What each motherboard fan header's own logic (the chip's SmartFan IV curve)
/// is set to: control mode, temperature source, the four curve points and the
/// critical point, next to the fan's actual speed, output and the source's
/// current temperature. Reads only; repeats once a second for `seconds`.
fn smartfan_report(seconds: u64) {
    let Some(mut sio) = superio::detect().driver else { return println!("no supported fan chip") };
    println!("chip: {}", sio.chip());
    let cpu = amdcpu::AmdCpu::open(&amdcpu::cpuid()).ok();
    for tick in 0..seconds.max(1) {
        let Some(r) = sio.update() else { return println!("the chip did not answer") };
        let temps: Vec<String> = r.temps.iter().map(|(k, _, t)| format!("{k} {t:.1}C")).collect();
        let tctl = cpu.as_ref().and_then(|c| c.temperature()).map_or("-".to_string(), |t| format!("{t:.1}C"));
        println!("[{tick}] Tctl (what CFUC reads as the CPU temperature) {tctl} | board: {}", temps.join(", "));
        let own_way = sio.keep_kind() == superio::KeepKind::Ite;
        for i in 0..if own_way { 0 } else { sio.fan_count() } {
            let Some(n) = sio.read_native(i) else {
                println!("  {} (index {i}): not readable", sio.pin_name(i));
                continue;
            };
            let duty = r.duty[i].map_or("-".to_string(), |d| format!("{d:.0}%"));
            println!(
                "  {} (index {i}): {} rpm, output {duty} | source: {}\n      {}",
                sio.pin_name(i),
                r.rpm[i].map_or("-".to_string(), |v| v.to_string()),
                superio::source_name(n.source_id()),
                cfuc::hw::smartfan::describe(&n)
            );
        }
        for line in sio.describe_curves() {
            println!("{line}");
        }
        if tick + 1 < seconds {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// A graphics card that may carry MSI's lighting controller, with the way to
/// reach its I2C line.
struct LightCard {
    /// "NVIDIA gpu 0", "Radeon gpu 1"
    label: String,
    card: &'static mystic_gpu::Card,
    /// Not on the built-in list: only read unless asked otherwise.
    unlisted: bool,
    open_bus: Box<dyn Fn() -> Box<dyn mystic_gpu::I2cBus + Send>>,
}

/// Lists every NVIDIA card (NvAPI) and every Radeon card (ADL) with its PCI
/// identity and returns the ones that may carry the controller. Reads nothing
/// from any card's I2C line.
fn light_cards() -> Vec<LightCard> {
    let mut out = Vec::new();
    match nvapi::gpus() {
        Ok(gpus) => {
            println!("NVIDIA cards through NvAPI: {}", gpus.len());
            for (i, g) in gpus.into_iter().enumerate() {
                println!("  gpu {i}: {:04X}:{:04X} subsystem {:04X}:{:04X}", g.vendor, g.device, g.subsystem_vendor, g.subsystem_device);
                match mystic_gpu::find_card(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device) {
                    Some(card) => out.push(LightCard {
                        label: format!("NVIDIA gpu {i}"),
                        card,
                        unlisted: false,
                        open_bus: Box::new(move || Box::new(g.bus())),
                    }),
                    None => println!("    not on the list of MSI cards: never touched"),
                }
            }
        }
        Err(e) => println!("NvAPI: {e}"),
    }
    match adl_i2c::gpus() {
        Ok(gpus) => {
            println!("AMD cards through ADL: {}", gpus.len());
            for (i, g) in gpus.into_iter().enumerate() {
                println!(
                    "  gpu {i}: {} | {:04X}:{:04X} subsystem {:04X}:{:04X}",
                    g.name, g.vendor, g.device, g.subsystem_vendor, g.subsystem_device
                );
                let listed = mystic_gpu::find_card(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device);
                let unlisted = || mystic_gpu::unlisted_msi_radeon(g.vendor, g.device, g.subsystem_vendor, g.subsystem_device, &g.name);
                let (card, is_unlisted) = match (listed, unlisted()) {
                    (Some(c), _) => (c, false),
                    (None, Some(c)) => {
                        println!("    an MSI Radeon that is not on the list (please report the line above if its lighting works)");
                        (c, true)
                    }
                    (None, None) => {
                        println!("    not an MSI card on the list (or not a discrete Radeon): never touched");
                        continue;
                    }
                };
                out.push(LightCard {
                    label: format!("Radeon gpu {i}"),
                    card,
                    unlisted: is_unlisted,
                    open_bus: Box::new(move || Box::new(g.bus())),
                });
            }
        }
        Err(e) => println!("ADL: {e}"),
    }
    out
}

/// Prints the effect, brightness, speed and first colour of every listed MSI
/// card twice a second, to show how steady the controller's answers are.
/// Read-only.
fn gpu_light_watch(seconds: u64) {
    let cards: Vec<LightCard> = light_cards().into_iter().filter(|c| !c.unlisted).collect();
    if cards.is_empty() {
        return println!("no listed MSI card");
    }
    let mut buses: Vec<_> = cards.iter().map(|c| (c.open_bus)()).collect();
    for tick in 0..seconds * 2 {
        let mut line = format!("{:5.1}s", tick as f32 / 2.0);
        for bus in buses.iter_mut() {
            let mut one = |r: u8| mystic_gpu::read_register(bus.as_mut(), r).map_or("--".to_string(), |v| format!("{v:02X}"));
            line += &format!(" | mode {} bright {} speed {} rgb1 {}{}{}", one(0x22), one(0x36), one(0x38), one(0x30), one(0x31), one(0x32));
        }
        println!("{line}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// MSI graphics card lighting controller. Lists the NVIDIA and Radeon cards,
/// says which are on the list of known MSI cards and reads the lighting
/// registers of those (and, read-only, of MSI Radeon cards that are not on the
/// list). With `write`, also shows red, green and blue on the card, reads each
/// colour back, and then checks that the card's own lighting came back exactly;
/// a card that is not on the list is only written to when `unlisted` is given
/// as well.
fn gpu_light(write: bool, unlisted_too: bool) {
    const REGS: [u8; 15] = [0x22, 0x36, 0x38, 0x30, 0x31, 0x32, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x26, 0x3F, 0x46];
    for lc in light_cards() {
        println!("  {}: {} ({:?}{})", lc.label, lc.card.name, lc.card.protocol, if lc.unlisted { ", not on the list" } else { "" });
        let mut bus = (lc.open_bus)();
        let read_all = |bus: &mut dyn mystic_gpu::I2cBus| -> Vec<Option<u8>> { REGS.iter().map(|&r| mystic_gpu::read_register(bus, r)).collect() };
        let show = |label: &str, values: &[Option<u8>]| {
            let text: Vec<String> = REGS
                .iter()
                .zip(values)
                .map(|(r, v)| format!("{r:02X}={}", v.map_or("--".to_string(), |v| format!("{v:02X}"))))
                .collect();
            println!("    {label}: {}", text.join(" "));
        };
        // Raw reads first, before anything is judged: shows how steady the bus is.
        for pass in 1..=3 {
            show(&format!("raw read {pass}"), &read_all(bus.as_mut()));
            std::thread::sleep(Duration::from_millis(300));
        }
        if lc.unlisted && !(write && unlisted_too) {
            println!("    read-only: this card is not on the list, so nothing is written to it (`gpulight write unlisted` lets CFUC try)");
            continue;
        }
        let mut light = match mystic_gpu::MysticGpu::open((lc.open_bus)(), lc.card) {
            Ok(l) => l,
            Err(e) => {
                println!("    not usable: {e}");
                continue;
            }
        };
        let before = read_all(bus.as_mut());
        show("registers", &before);
        if !write {
            println!("    read-only: nothing was written (run `gpulight write` to try colours)");
            continue;
        }
        let mut all_ok = true;
        for (name, c) in [("red", [255u8, 0, 0]), ("green", [0, 255, 0]), ("blue", [0, 0, 255])] {
            let sent = light.set_color(c);
            std::thread::sleep(Duration::from_millis(1500));
            let back: Vec<Option<u8>> = [0x30u8, 0x31, 0x32].iter().map(|&r| mystic_gpu::read_register(bus.as_mut(), r)).collect();
            let matches = back == c.iter().map(|&v| Some(v)).collect::<Vec<_>>();
            let effect = mystic_gpu::read_register(bus.as_mut(), 0x22);
            let brightness = mystic_gpu::read_register(bus.as_mut(), 0x36);
            all_ok &= sent && matches && effect == Some(0x13);
            println!(
                "    {name}: write {} | read back {:?} | {} | effect {:?} (static is 0x13), brightness {:?}",
                if sent { "ok" } else { "FAILED" },
                back,
                if matches { "match" } else { "MISMATCH" },
                effect.map(|e| format!("0x{e:02X}")),
                brightness
            );
        }
        drop(light); // gives the card its own lighting back
        std::thread::sleep(Duration::from_millis(300));
        let after = read_all(bus.as_mut());
        show("after restore", &after);
        // 0x26 is a scratch register that is written with 0 before each colour.
        let same = REGS.iter().zip(before.iter().zip(&after)).all(|(r, (b, a))| *r == 0x26 || b == a);
        println!("    card's own lighting restored exactly: {same} | colours shown and read back: {all_ok}");
    }
}

/// MSI Mystic Light motherboard controller. Reads its lighting configuration
/// (one feature report) and says what CFUC's experimental driver would do with
/// it. Nothing is written.
fn mystic_report() {
    let devices = hid::enumerate();
    let msi: Vec<_> = devices.iter().filter(|d| d.vid == mystic::MSI_VID).collect();
    println!("MSI USB interfaces: {}", msi.len());
    for d in &msi {
        println!(
            "  {:04X}:{:04X} usage {:04X}:{:04X} | listed {} | {}",
            d.vid,
            d.pid,
            d.usage_page,
            d.usage,
            if mystic::PIDS.contains(&d.pid) { "yes" } else { "no" },
            d.product
        );
    }
    let Some(info) = mystic::find(&devices) else {
        println!("no supported Mystic Light motherboard controller found");
        return;
    };
    println!("using {:04X}:{:04X}", info.vid, info.pid);
    let dev = match hid::HidDevice::open(info) {
        Ok(d) => d,
        Err(e) => return println!("could not open it: {e}"),
    };
    match mystic::inspect(&dev) {
        Ok(seen) => {
            println!("report size: {} bytes ({:?})", seen.layout.len(), seen.layout);
            for (offset, effect) in &seen.effects {
                println!(
                    "  zone record at byte {offset:3}: effect {effect:2}{}",
                    if seen.lit.contains(offset) { "  <- would be coloured" } else { "" }
                );
            }
            println!("{} zone(s) would be coloured; nothing was written", seen.lit.len());
        }
        Err(e) => println!("not usable: {e}"),
    }
}

fn watch(seconds: u32) {
    let cpu_id = amdcpu::cpuid();
    let cpu = amdcpu::AmdCpu::open(&cpu_id).ok();
    let mut sio = superio::detect().driver;
    let gpu = Some(Gpus::open().0).filter(|g| !g.is_empty());
    for _ in 0..seconds {
        let mut line = String::new();
        if let Some(t) = cpu.as_ref().and_then(|c| c.temperature()) {
            line += &format!("cpu {t:.1}C ");
        }
        if let Some(g) = &gpu {
            let r = g.read(0);
            line += &format!("gpu {:?}C {:?} ", r.temp, r.fans);
        }
        if let Some(r) = sio.as_mut().and_then(|s| s.update()) {
            for i in 0..7 {
                if r.rpm[i].unwrap_or(0) > 0 || r.mode[i] == 0 {
                    let duty = r.duty[i].map_or_else(|| "-".to_string(), |d| format!("{d:.0}"));
                    line += &format!("| f{} {:?}rpm {duty}% m{:02X} ", i + 1, r.rpm[i], r.mode[i]);
                }
            }
        }
        println!("{line}");
        std::thread::sleep(Duration::from_secs(1));
    }
}
