// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! NVIDIA GPU sensors and fan control through NVML (ships with the driver).

use super::gpu::{GpuBackend, GpuDesc, GpuReadings, Vendor};
use super::win::wide;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

type Dev = *mut c_void;
type Ret = u32;
const NVML_SUCCESS: Ret = 0;

#[repr(C)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
struct FanSpeedInfo {
    version: u32,
    fan: u32,
    speed: u32,
}
const FAN_SPEED_INFO_V1: u32 = (std::mem::size_of::<FanSpeedInfo>() as u32) | (1 << 24);

struct Api {
    lib: HMODULE,
    shutdown: unsafe extern "C" fn() -> Ret,
    count: unsafe extern "C" fn(*mut u32) -> Ret,
    handle: unsafe extern "C" fn(u32, *mut Dev) -> Ret,
    name: unsafe extern "C" fn(Dev, *mut c_char, u32) -> Ret,
    temperature: unsafe extern "C" fn(Dev, u32, *mut u32) -> Ret,
    num_fans: unsafe extern "C" fn(Dev, *mut u32) -> Ret,
    fan_speed: unsafe extern "C" fn(Dev, u32, *mut u32) -> Ret,
    set_fan_speed: Option<unsafe extern "C" fn(Dev, u32, u32) -> Ret>,
    set_default: Option<unsafe extern "C" fn(Dev, u32) -> Ret>,
    min_max: Option<unsafe extern "C" fn(Dev, *mut u32, *mut u32) -> Ret>,
    fan_rpm: Option<unsafe extern "C" fn(Dev, *mut FanSpeedInfo) -> Ret>,
    utilization: Option<unsafe extern "C" fn(Dev, *mut Utilization) -> Ret>,
    power: Option<unsafe extern "C" fn(Dev, *mut u32) -> Ret>,
}

unsafe fn sym<T>(lib: HMODULE, name: &[u8]) -> Option<T> {
    debug_assert_eq!(name.last(), Some(&0));
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
    let p = GetProcAddress(lib, name.as_ptr())?;
    Some(std::mem::transmute_copy(&p))
}

pub struct Gpu {
    dev: Dev,
    pub name: String,
    pub fan_count: u32,
    /// Lowest and highest duty the card's firmware accepts.
    pub duty_range: (f32, f32),
    controlled: Vec<bool>,
}

pub struct Nvml {
    api: Api,
    pub gpus: Vec<Gpu>,
    descs: Vec<GpuDesc>,
}

// NVML is thread safe; the device pointers are opaque tokens.
unsafe impl Send for Nvml {}

impl Nvml {
    pub fn open() -> Result<Self, String> {
        let path = wide("nvml.dll");
        let lib = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if lib.is_null() {
            return Err("no NVIDIA driver found (nvml.dll missing)".into());
        }
        let api = unsafe {
            let init: Option<unsafe extern "C" fn() -> Ret> = sym(lib, b"nvmlInit_v2\0");
            let req = || -> Option<Api> {
                Some(Api {
                    lib,
                    shutdown: sym(lib, b"nvmlShutdown\0")?,
                    count: sym(lib, b"nvmlDeviceGetCount_v2\0")?,
                    handle: sym(lib, b"nvmlDeviceGetHandleByIndex_v2\0")?,
                    name: sym(lib, b"nvmlDeviceGetName\0")?,
                    temperature: sym(lib, b"nvmlDeviceGetTemperature\0")?,
                    num_fans: sym(lib, b"nvmlDeviceGetNumFans\0")?,
                    fan_speed: sym(lib, b"nvmlDeviceGetFanSpeed_v2\0")?,
                    set_fan_speed: sym(lib, b"nvmlDeviceSetFanSpeed_v2\0"),
                    set_default: sym(lib, b"nvmlDeviceSetDefaultFanSpeed_v2\0"),
                    min_max: sym(lib, b"nvmlDeviceGetMinMaxFanSpeed\0"),
                    fan_rpm: sym(lib, b"nvmlDeviceGetFanSpeedRPM\0"),
                    utilization: sym(lib, b"nvmlDeviceGetUtilizationRates\0"),
                    power: sym(lib, b"nvmlDeviceGetPowerUsage\0"),
                })
            };
            match (init, req()) {
                (Some(init), Some(api)) => {
                    let r = init();
                    if r != NVML_SUCCESS {
                        FreeLibrary(lib);
                        return Err(format!("NVML failed to initialise (code {r})"));
                    }
                    api
                }
                _ => {
                    FreeLibrary(lib);
                    return Err("the installed NVIDIA driver is too old for fan control".into());
                }
            }
        };

        let mut gpus = Vec::new();
        let mut n = 0u32;
        unsafe {
            if (api.count)(&mut n) == NVML_SUCCESS {
                for i in 0..n {
                    let mut dev: Dev = null_mut();
                    if (api.handle)(i, &mut dev) != NVML_SUCCESS {
                        continue;
                    }
                    let mut buf = [0 as c_char; 96];
                    let name = if (api.name)(dev, buf.as_mut_ptr(), buf.len() as u32) == NVML_SUCCESS {
                        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
                    } else {
                        format!("NVIDIA GPU {i}")
                    };
                    let mut fans = 0u32;
                    if (api.num_fans)(dev, &mut fans) != NVML_SUCCESS {
                        fans = 0;
                    }
                    let mut range = (0.0, 100.0);
                    if let Some(f) = api.min_max {
                        let (mut lo, mut hi) = (0u32, 0u32);
                        if f(dev, &mut lo, &mut hi) == NVML_SUCCESS && hi > lo {
                            range = (lo as f32, hi as f32);
                        }
                    }
                    gpus.push(Gpu {
                        dev,
                        name,
                        fan_count: fans,
                        duty_range: range,
                        controlled: vec![false; fans as usize],
                    });
                }
            }
        }
        let can_control = api.set_fan_speed.is_some() && api.set_default.is_some();
        let descs = gpus
            .iter()
            .map(|g| GpuDesc {
                name: g.name.clone(),
                vendor: Vendor::Nvidia,
                api: "NVIDIA driver interface (NVML)",
                fan_count: g.fan_count,
                duty_range: g.duty_range,
                integrated: false,
                can_control: can_control && g.fan_count > 0,
                verified: true,
                note: String::new(),
            })
            .collect();
        Ok(Self { api, gpus, descs })
    }

    pub fn can_control(&self) -> bool {
        self.api.set_fan_speed.is_some() && self.api.set_default.is_some()
    }

    pub fn read(&self, gpu: usize) -> GpuReadings {
        let mut r = GpuReadings::default();
        let Some(g) = self.gpus.get(gpu) else { return r };
        unsafe {
            let mut v = 0u32;
            if (self.api.temperature)(g.dev, 0, &mut v) == NVML_SUCCESS {
                r.temp = Some(v as f32);
            }
            if let Some(f) = self.api.utilization {
                let mut u = Utilization { gpu: 0, memory: 0 };
                if f(g.dev, &mut u) == NVML_SUCCESS {
                    r.load = Some(u.gpu as f32);
                }
            }
            if let Some(f) = self.api.power {
                let mut mw = 0u32;
                if f(g.dev, &mut mw) == NVML_SUCCESS {
                    r.power_w = Some(mw as f32 / 1000.0);
                }
            }
            for fan in 0..g.fan_count {
                let mut duty = 0u32;
                let d = ((self.api.fan_speed)(g.dev, fan, &mut duty) == NVML_SUCCESS).then_some(duty as f32);
                let rpm = self.api.fan_rpm.and_then(|f| {
                    let mut info = FanSpeedInfo { version: FAN_SPEED_INFO_V1, fan, speed: 0 };
                    (f(g.dev, &mut info) == NVML_SUCCESS).then_some(info.speed)
                });
                r.fans.push((d, rpm));
            }
        }
        r
    }

    /// Sets a manual fan duty. The firmware's own limits are respected.
    pub fn set_duty(&mut self, gpu: usize, fan: u32, duty: f32) -> Result<(), u32> {
        let f = self.api.set_fan_speed.ok_or(u32::MAX)?;
        let g = self.gpus.get_mut(gpu).ok_or(u32::MAX)?;
        let duty = duty.clamp(g.duty_range.0, g.duty_range.1).round() as u32;
        let r = unsafe { f(g.dev, fan, duty) };
        if r == NVML_SUCCESS {
            if let Some(c) = g.controlled.get_mut(fan as usize) {
                *c = true;
            }
            Ok(())
        } else {
            Err(r)
        }
    }

    pub fn is_controlled(&self, gpu: usize, fan: u32) -> bool {
        self.gpus.get(gpu).and_then(|g| g.controlled.get(fan as usize)).copied().unwrap_or(false)
    }

    /// Returns a fan to the card's built-in curve (including zero-RPM mode).
    pub fn restore(&mut self, gpu: usize, fan: u32) -> bool {
        let Some(f) = self.api.set_default else { return false };
        let Some(g) = self.gpus.get_mut(gpu) else { return false };
        if !g.controlled.get(fan as usize).copied().unwrap_or(false) {
            return true;
        }
        let ok = unsafe { f(g.dev, fan) } == NVML_SUCCESS;
        if ok {
            g.controlled[fan as usize] = false;
        }
        ok
    }

    /// Fans currently under manual control: (gpu index, fan index).
    pub fn controlled(&self) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        for (g, gpu) in self.gpus.iter().enumerate() {
            for (f, on) in gpu.controlled.iter().enumerate() {
                if *on {
                    out.push((g, f as u32));
                }
            }
        }
        out
    }

    /// Returns a fan to the card's own curve even if this session never
    /// touched it (used to clean up after a session that ended abruptly).
    pub fn force_default(&mut self, gpu: usize, fan: u32) -> bool {
        let Some(f) = self.api.set_default else { return false };
        let Some(g) = self.gpus.get_mut(gpu) else { return false };
        if fan >= g.fan_count {
            return false;
        }
        let ok = unsafe { f(g.dev, fan) } == NVML_SUCCESS;
        if ok {
            g.controlled[fan as usize] = false;
        }
        ok
    }

    pub fn restore_all(&mut self) {
        for gpu in 0..self.gpus.len() {
            for fan in 0..self.gpus[gpu].fan_count {
                self.restore(gpu, fan);
            }
        }
    }
}

impl GpuBackend for Nvml {
    fn gpus(&self) -> &[GpuDesc] {
        &self.descs
    }
    fn read(&self, gpu: usize) -> GpuReadings {
        Nvml::read(self, gpu)
    }
    fn set_duty(&mut self, gpu: usize, fan: u32, duty: f32) -> Result<(), String> {
        Nvml::set_duty(self, gpu, fan, duty).map_err(|code| match code {
            // Not an NVML answer: the entry point or the card is missing.
            u32::MAX => "the NVIDIA driver does not offer fan control for this card".to_string(),
            code => format!("the NVIDIA driver refused the fan speed (code {code})"),
        })
    }
    fn is_controlled(&self, gpu: usize, fan: u32) -> bool {
        Nvml::is_controlled(self, gpu, fan)
    }
    fn restore(&mut self, gpu: usize, fan: u32) -> bool {
        Nvml::restore(self, gpu, fan)
    }
    fn force_default(&mut self, gpu: usize, fan: u32) -> bool {
        Nvml::force_default(self, gpu, fan)
    }
    fn controlled(&self) -> Vec<(usize, u32)> {
        Nvml::controlled(self)
    }
    fn restore_all(&mut self) {
        Nvml::restore_all(self)
    }
    fn report(&self) -> Vec<String> {
        let mut out = vec![format!("NVIDIA driver interface (NVML): fan control available: {}", self.can_control())];
        for (i, g) in self.gpus.iter().enumerate() {
            let r = Nvml::read(self, i);
            out.push(format!(
                "  gpu {i}: {} | fans {} | duty range {:?} | temp {:?} load {:?} power {:?}",
                g.name, g.fan_count, g.duty_range, r.temp, r.load, r.power_w
            ));
            for (f, (duty, rpm)) in r.fans.iter().enumerate() {
                out.push(format!("    fan {f}: duty {duty:?} rpm {rpm:?}"));
            }
        }
        out
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        self.restore_all();
        unsafe {
            (self.api.shutdown)();
            FreeLibrary(self.api.lib);
        }
    }
}
