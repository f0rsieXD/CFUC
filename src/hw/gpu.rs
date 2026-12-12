// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Graphics cards, whatever the vendor.
//!
//! Each driver family (NVIDIA's NVML, AMD's ADLX) is a [`GpuBackend`].
//! [`Gpus`] opens every backend that is present and presents all cards as one
//! numbered list, discrete cards first, so the rest of the program does not
//! care whose card it is.

use super::{amdgpu, nvml};

/// Readings of one graphics card. Everything is optional: a driver only
/// reports what its card has.
#[derive(Clone, Debug, Default)]
pub struct GpuReadings {
    /// Core ("edge") temperature; falls back to the hot spot when a card has no other sensor.
    pub temp: Option<f32>,
    /// Hottest point of the chip, when the driver reports it (AMD).
    pub hotspot: Option<f32>,
    pub load: Option<f32>,
    pub power_w: Option<f32>,
    /// Per fan: (duty %, rpm)
    pub fans: Vec<(Option<f32>, Option<u32>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
}

/// What the program knows about one card.
#[derive(Clone, Debug)]
pub struct GpuDesc {
    pub name: String,
    pub vendor: Vendor,
    /// The driver interface that serves this card, for the Devices page.
    pub api: &'static str,
    pub fan_count: u32,
    /// Lowest and highest duty the card's firmware accepts.
    pub duty_range: (f32, f32),
    /// Built into the processor rather than a separate card.
    pub integrated: bool,
    /// False when the driver offers sensors but no way to set fan speeds.
    pub can_control: bool,
    /// Whether this project has run the code against real hardware of this kind.
    pub verified: bool,
    /// A plain-words remark, shown next to the card (why control is missing, for example).
    pub note: String,
}

impl GpuDesc {
    /// The name without the vendor prefix, for fan labels.
    pub fn short_name(&self) -> String {
        short_name(&self.name)
    }
}

pub fn short_name(name: &str) -> String {
    let mut s = name.trim();
    for prefix in ["NVIDIA GeForce ", "NVIDIA ", "AMD Radeon(TM) ", "AMD Radeon ", "Radeon(TM) ", "AMD "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    if s.is_empty() { name.trim().to_string() } else { s.to_string() }
}

/// What a graphics card's fan should go on doing after CFUC has closed, for the
/// cards whose driver keeps a fan curve of its own (Radeon).
#[derive(Clone, Debug, PartialEq)]
pub enum GpuKeep {
    /// A fixed speed, percent.
    Fixed { duty: f32 },
    /// The user's curve: [temperature C, duty %] points.
    Curve {
        points: Vec<[f32; 2]>,
        /// The lowest speed the curve may ask for, percent (the fan's stall floor).
        floor: f32,
        /// The fan may stop at low temperatures (the card's Zero-RPM mode comes back).
        may_stop: bool,
        /// Full speed from this temperature on, whatever the curve says; it stands
        /// in for CFUC's own thermal rail, which cannot run once CFUC is closed.
        critical: f32,
    },
}

/// One driver family and the cards it serves.
pub trait GpuBackend: Send {
    fn gpus(&self) -> &[GpuDesc];
    fn read(&self, gpu: usize) -> GpuReadings;
    /// Holds a fan at a fixed duty (taking control of it first if needed).
    fn set_duty(&mut self, gpu: usize, fan: u32, duty: f32) -> Result<(), String>;
    fn is_controlled(&self, gpu: usize, fan: u32) -> bool;
    /// Gives a fan back to the card's own control.
    fn restore(&mut self, gpu: usize, fan: u32) -> bool;
    /// Gives a fan back even if this session never touched it (cleanup after a crash).
    fn force_default(&mut self, gpu: usize, fan: u32) -> bool;
    /// Fans currently under manual control: (gpu index, fan index).
    fn controlled(&self) -> Vec<(usize, u32)>;
    fn restore_all(&mut self);
    /// Leaves a fan running on a curve of its own in the card, so it keeps
    /// following it after CFUC has closed, instead of going back to the card's
    /// own curve. Returns how many points the card's curve has. The fan stays on
    /// the record that lets the next start give the card's own curve back, and
    /// [`GpuBackend::restore_all`] leaves it alone. The default is for drivers
    /// that have no curve to keep (NVIDIA's takes a fixed speed only).
    fn keep_curve(&mut self, _gpu: usize, _fan: u32, _keep: &GpuKeep) -> Result<usize, String> {
        Err("this card's driver has no fan curve that CFUC can leave behind".into())
    }
    /// Lines for the diagnostics tool: everything the driver says about each card.
    fn report(&self) -> Vec<String>;
}

pub struct Gpus {
    backends: Vec<Box<dyn GpuBackend>>,
    /// Global index -> (backend, index within that backend).
    index: Vec<(usize, usize)>,
    pub gpus: Vec<GpuDesc>,
}

impl Gpus {
    /// Opens every driver that is present. The second value holds plain-words
    /// problems worth showing to the user.
    pub fn open() -> (Self, Vec<String>) {
        let mut backends: Vec<Box<dyn GpuBackend>> = Vec::new();
        let mut notes = Vec::new();
        let mut errors = Vec::new();

        match nvml::Nvml::open() {
            Ok(n) => {
                if !n.can_control() {
                    notes.push("The NVIDIA driver does not expose fan control".into());
                }
                backends.push(Box::new(n));
            }
            Err(e) => errors.push(e),
        }
        match amdgpu::Amd::open() {
            Ok(a) => backends.push(Box::new(a)),
            Err(e) => errors.push(e),
        }
        let gpus = Self::from_backends(backends);
        if gpus.gpus.is_empty() {
            // Nothing found: say so once, instead of listing every missing driver.
            if errors.iter().all(|e| e.starts_with("no ")) {
                notes.push("No supported graphics card driver was found (looked for NVIDIA's nvml.dll and AMD's amdadlx64.dll)".into());
            } else {
                notes.extend(errors);
            }
        } else {
            // A real failure of one driver is worth a line even when another card works.
            notes.extend(errors.into_iter().filter(|e| !e.starts_with("no ")));
        }
        for g in &gpus.gpus {
            if !g.note.is_empty() {
                notes.push(format!("{}: {}", g.name, g.note));
            }
        }
        (gpus, notes)
    }

    pub fn from_backends(backends: Vec<Box<dyn GpuBackend>>) -> Self {
        let mut all: Vec<(bool, usize, usize, usize, GpuDesc)> = Vec::new();
        for (b, backend) in backends.iter().enumerate() {
            for (l, d) in backend.gpus().iter().enumerate() {
                all.push((d.integrated, b, b, l, d.clone()));
            }
        }
        // Discrete cards first (stable, so the order never changes between runs).
        all.sort_by_key(|(integrated, order, _, local, _)| (*integrated, *order, *local));
        let index = all.iter().map(|(_, _, b, l, _)| (*b, *l)).collect();
        let gpus = all.into_iter().map(|(.., d)| d).collect();
        Self { backends, index, gpus }
    }

    pub fn is_empty(&self) -> bool {
        self.gpus.is_empty()
    }

    fn at(&self, gpu: usize) -> Option<(usize, usize)> {
        self.index.get(gpu).copied()
    }

    pub fn read(&self, gpu: usize) -> GpuReadings {
        match self.at(gpu) {
            Some((b, l)) => self.backends[b].read(l),
            None => GpuReadings::default(),
        }
    }

    pub fn set_duty(&mut self, gpu: usize, fan: u32, duty: f32) -> Result<(), String> {
        let (b, l) = self.at(gpu).ok_or_else(|| "no such graphics card".to_string())?;
        self.backends[b].set_duty(l, fan, duty)
    }

    pub fn is_controlled(&self, gpu: usize, fan: u32) -> bool {
        self.at(gpu).is_some_and(|(b, l)| self.backends[b].is_controlled(l, fan))
    }

    pub fn restore(&mut self, gpu: usize, fan: u32) -> bool {
        match self.at(gpu) {
            Some((b, l)) => self.backends[b].restore(l, fan),
            None => false,
        }
    }

    pub fn force_default(&mut self, gpu: usize, fan: u32) -> bool {
        match self.at(gpu) {
            Some((b, l)) => self.backends[b].force_default(l, fan),
            None => false,
        }
    }

    pub fn controlled(&self) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        for (global, (b, l)) in self.index.iter().enumerate() {
            for (g, f) in self.backends[*b].controlled() {
                if g == *l {
                    out.push((global, f));
                }
            }
        }
        out
    }

    pub fn restore_all(&mut self) {
        for b in &mut self.backends {
            b.restore_all();
        }
    }

    pub fn keep_curve(&mut self, gpu: usize, fan: u32, keep: &GpuKeep) -> Result<usize, String> {
        let (b, l) = self.at(gpu).ok_or_else(|| "no such graphics card".to_string())?;
        self.backends[b].keep_curve(l, fan, keep)
    }

    pub fn report(&self) -> Vec<String> {
        self.backends.iter().flat_map(|b| b.report()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_drop_the_vendor() {
        assert_eq!(short_name("NVIDIA GeForce RTX 3080"), "RTX 3080");
        assert_eq!(short_name("NVIDIA RTX A4000"), "RTX A4000");
        assert_eq!(short_name("AMD Radeon RX 9060 XT"), "RX 9060 XT");
        assert_eq!(short_name("AMD Radeon(TM) Graphics"), "Graphics");
        assert_eq!(short_name("Radeon RX 580"), "Radeon RX 580");
        assert_eq!(short_name("AMD"), "AMD");
    }

    struct Fake {
        descs: Vec<GpuDesc>,
        held: Vec<(usize, u32)>,
    }
    fn desc(name: &str, vendor: Vendor, integrated: bool) -> GpuDesc {
        GpuDesc {
            name: name.into(),
            vendor,
            api: "test",
            fan_count: 1,
            duty_range: (0.0, 100.0),
            integrated,
            can_control: true,
            verified: false,
            note: String::new(),
        }
    }
    impl GpuBackend for Fake {
        fn gpus(&self) -> &[GpuDesc] {
            &self.descs
        }
        fn read(&self, gpu: usize) -> GpuReadings {
            GpuReadings { temp: Some(gpu as f32), ..Default::default() }
        }
        fn set_duty(&mut self, gpu: usize, fan: u32, _: f32) -> Result<(), String> {
            self.held.push((gpu, fan));
            Ok(())
        }
        fn is_controlled(&self, gpu: usize, fan: u32) -> bool {
            self.held.contains(&(gpu, fan))
        }
        fn restore(&mut self, gpu: usize, fan: u32) -> bool {
            self.held.retain(|h| *h != (gpu, fan));
            true
        }
        fn force_default(&mut self, gpu: usize, fan: u32) -> bool {
            self.restore(gpu, fan)
        }
        fn controlled(&self) -> Vec<(usize, u32)> {
            self.held.clone()
        }
        fn restore_all(&mut self) {
            self.held.clear();
        }
        fn report(&self) -> Vec<String> {
            vec!["fake".into()]
        }
    }

    #[test]
    fn discrete_cards_come_before_integrated_ones() {
        // Backend 0 is an AMD list with the integrated GPU first, backend 1 an NVIDIA card.
        let amd = Fake {
            descs: vec![desc("AMD Radeon(TM) Graphics", Vendor::Amd, true), desc("AMD Radeon RX 9060 XT", Vendor::Amd, false)],
            held: vec![],
        };
        let nv = Fake { descs: vec![desc("NVIDIA GeForce RTX 3080", Vendor::Nvidia, false)], held: vec![] };
        let g = Gpus::from_backends(vec![Box::new(nv), Box::new(amd)]);
        let names: Vec<&str> = g.gpus.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["NVIDIA GeForce RTX 3080", "AMD Radeon RX 9060 XT", "AMD Radeon(TM) Graphics"]);
        // Reads reach the right card of the right backend.
        assert_eq!(g.read(0).temp, Some(0.0)); // NVIDIA's only card
        assert_eq!(g.read(1).temp, Some(1.0)); // the discrete AMD card (local index 1)
        assert_eq!(g.read(2).temp, Some(0.0)); // the integrated one (local index 0)
        assert_eq!(g.read(9).temp, None);
    }

    #[test]
    fn control_calls_are_routed_and_reported_with_global_indexes() {
        let amd = Fake {
            descs: vec![desc("AMD Radeon(TM) Graphics", Vendor::Amd, true), desc("AMD Radeon RX 7800 XT", Vendor::Amd, false)],
            held: vec![],
        };
        let mut g = Gpus::from_backends(vec![Box::new(amd)]);
        // Global 0 is the discrete card (local 1), global 1 the integrated one (local 0).
        g.set_duty(0, 0, 40.0).unwrap();
        assert!(g.is_controlled(0, 0));
        assert!(!g.is_controlled(1, 0));
        assert_eq!(g.controlled(), vec![(0, 0)]);
        assert!(g.restore(0, 0));
        assert!(g.controlled().is_empty());
        assert!(g.set_duty(5, 0, 40.0).is_err());
    }
}
