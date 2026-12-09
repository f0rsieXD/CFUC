// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Hardware access layer. Everything in here talks to real devices.

pub mod adl_i2c;
pub mod amdcpu;
pub mod amdgpu;
pub mod aura;
pub mod gpu;
pub mod hid;
pub mod ite87;
pub mod itecurve;
pub mod mystic;
pub mod mystic_gpu;
mod mystic_gpu_cards;
pub mod nvapi;
pub mod nvml;
pub mod pawnio;
pub mod smartfan;
pub mod smbus;
pub mod superio;
pub mod sysinfo;
pub mod win;
