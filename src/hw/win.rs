// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Small Win32 helpers shared by the hardware layer.

use std::ptr::null;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject,
};

/// UTF-16, NUL terminated.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Bus mutexes that hardware monitoring tools (HWiNFO, LibreHardwareMonitor,
/// FanControl, OpenRGB, ...) agree on, so two programs never interleave a
/// multi-step register access.
pub const MUTEX_ISA: &str = "Global\\Access_ISABUS.HTP.Method";
pub const MUTEX_SMBUS: &str = "Global\\Access_SMBUS.HTP.Method";
pub const MUTEX_PCI: &str = "Global\\Access_PCI";

const SYNCHRONIZE: u32 = 0x0010_0000;
const MUTEX_MODIFY_STATE: u32 = 0x0001;

pub struct GlobalMutex {
    h: HANDLE,
}

// The handle is only ever used through the thread-safe wait/release calls.
unsafe impl Send for GlobalMutex {}
unsafe impl Sync for GlobalMutex {}

impl GlobalMutex {
    pub fn new(name: &str) -> Self {
        let w = wide(name);
        let mut h = unsafe { CreateMutexW(null(), 0, w.as_ptr()) };
        if h.is_null() {
            h = unsafe { OpenMutexW(SYNCHRONIZE | MUTEX_MODIFY_STATE, 0, w.as_ptr()) };
        }
        Self { h }
    }

    /// Returns `None` when another program held the bus for longer than
    /// `timeout_ms`; the caller should skip this cycle.
    pub fn lock(&self, timeout_ms: u32) -> Option<MutexGuard> {
        if self.h.is_null() {
            // The mutex could not be created at all; run unguarded rather
            // than lose hardware access entirely.
            return Some(MutexGuard { h: std::ptr::null_mut() });
        }
        let r = unsafe { WaitForSingleObject(self.h, timeout_ms) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            Some(MutexGuard { h: self.h })
        } else {
            None
        }
    }
}

impl Drop for GlobalMutex {
    fn drop(&mut self) {
        if !self.h.is_null() {
            unsafe { CloseHandle(self.h) };
        }
    }
}

/// Releases the bus on drop. It must be dropped on the thread that took it
/// and before the `GlobalMutex` it came from; every use is a local binding
/// inside one function, which guarantees both.
pub struct MutexGuard {
    h: HANDLE,
}

impl Drop for MutexGuard {
    fn drop(&mut self) {
        if !self.h.is_null() {
            unsafe { ReleaseMutex(self.h) };
        }
    }
}
