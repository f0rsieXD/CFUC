// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Bridge to the PawnIO kernel driver.
//!
//! PawnIO exposes one device; every open handle hosts exactly one signed
//! module (a small program that runs in the kernel and offers a handful of
//! named functions). We load a module blob and then call its functions with
//! arrays of 64-bit cells.

use super::win::wide;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

const DEVICE_TYPE: u32 = 41394 << 16;
const IOCTL_LOAD_BINARY: u32 = DEVICE_TYPE | (0x821 << 2);
const IOCTL_EXECUTE_FN: u32 = DEVICE_TYPE | (0x841 << 2);
const FN_NAME_LENGTH: usize = 32;
const MAX_IN_CELLS: usize = 16;

pub const MODULE_LPCIO: &[u8] = include_bytes!("../../assets/pawnio/LpcIO.bin");
pub const MODULE_AMD17: &[u8] = include_bytes!("../../assets/pawnio/AMDFamily17.bin");
pub const MODULE_PIIX4: &[u8] = include_bytes!("../../assets/pawnio/SmbusPIIX4.bin");

pub struct PawnIo {
    handle: HANDLE,
}

// A device handle may be used from any thread; calls are serialized by the
// owner (each handle lives inside one driver object).
unsafe impl Send for PawnIo {}

fn open_device() -> Result<HANDLE, u32> {
    let path = wide(r"\\?\GLOBALROOT\Device\PawnIO");
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        Err(unsafe { GetLastError() })
    } else {
        Ok(h)
    }
}

impl PawnIo {
    /// True when the driver is installed, running and reachable.
    pub fn available() -> bool {
        match open_device() {
            Ok(h) => {
                unsafe { CloseHandle(h) };
                true
            }
            Err(_) => false,
        }
    }

    /// Like `available`, but first tries to start the driver's service when
    /// it is installed and merely not loaded yet (it is a demand-start
    /// driver, so that can happen early after boot).
    pub fn ensure_running() -> bool {
        if Self::available() {
            return true;
        }
        use windows_sys::Win32::System::Services::{
            CloseServiceHandle, OpenSCManagerW, OpenServiceW, StartServiceW, SC_MANAGER_CONNECT, SERVICE_START,
        };
        unsafe {
            let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
            if scm.is_null() {
                return false;
            }
            let name = wide("PawnIO");
            let service = OpenServiceW(scm, name.as_ptr(), SERVICE_START);
            if !service.is_null() {
                StartServiceW(service, 0, null());
                CloseServiceHandle(service);
            }
            CloseServiceHandle(scm);
        }
        // Give the driver a moment to create its device.
        for _ in 0..30 {
            if Self::available() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }

    pub fn load(blob: &[u8]) -> Result<Self, String> {
        let handle = open_device().map_err(|e| match e {
            2 | 3 => "PawnIO driver is not installed".to_string(),
            5 => "access to the PawnIO driver was denied (not elevated?)".to_string(),
            e => format!("PawnIO driver could not be opened (error {e})"),
        })?;
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_LOAD_BINARY,
                blob.as_ptr().cast(),
                blob.len() as u32,
                null_mut(),
                0,
                &mut returned,
                null_mut(),
            )
        };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            unsafe { CloseHandle(handle) };
            return Err(format!("PawnIO rejected the module (error {e})"));
        }
        Ok(Self { handle })
    }

    /// Calls a module function. Returns the number of output cells written.
    pub fn execute(&self, name: &str, input: &[u64], output: &mut [u64]) -> Result<usize, u32> {
        debug_assert!(input.len() <= MAX_IN_CELLS && name.len() < FN_NAME_LENGTH);
        let mut buf = [0u8; FN_NAME_LENGTH + MAX_IN_CELLS * 8];
        let n = name.len().min(FN_NAME_LENGTH - 1);
        buf[..n].copy_from_slice(&name.as_bytes()[..n]);
        let cells = input.len().min(MAX_IN_CELLS);
        for (i, v) in input.iter().take(cells).enumerate() {
            let o = FN_NAME_LENGTH + i * 8;
            buf[o..o + 8].copy_from_slice(&v.to_le_bytes());
        }
        let in_len = (FN_NAME_LENGTH + cells * 8) as u32;
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_EXECUTE_FN,
                buf.as_ptr().cast(),
                in_len,
                if output.is_empty() { null_mut() } else { output.as_mut_ptr().cast() },
                (output.len() * 8) as u32,
                &mut returned,
                null_mut(),
            )
        };
        if ok == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(returned as usize / 8)
        }
    }

    /// Convenience for functions returning a single cell.
    pub fn call1(&self, name: &str, input: &[u64]) -> Result<u64, u32> {
        let mut out = [0u64; 1];
        let n = self.execute(name, input, &mut out)?;
        if n < 1 {
            return Err(0);
        }
        Ok(out[0])
    }

    /// Convenience for functions returning nothing.
    pub fn call0(&self, name: &str, input: &[u64]) -> Result<(), u32> {
        self.execute(name, input, &mut []).map(|_| ())
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

/// Oldest PawnIO release that FACEIT's anti-cheat accepts. Before 2.1.0 the
/// driver was signed with a certificate that cheat software also used, and
/// FACEIT blocks it; 2.1.0 introduced a new signature.
pub const MIN_ANTICHEAT_SAFE_VERSION: (u32, u32, u32) = (2, 1, 0);

/// Reads "2.2.0", "2.1", "v3" and the like.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('.');
    let mut next = || parts.next().and_then(|p| p.trim().parse::<u32>().ok());
    let major = next()?;
    let minor = next().unwrap_or(0);
    let patch = next().unwrap_or(0);
    Some((major, minor, patch))
}

/// The installed PawnIO version, from its uninstall entry (the same place
/// other hardware tools read it). `None` when it cannot be determined.
pub fn installed_version() -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_SZ,
    };
    let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO");
    let value = wide("DisplayVersion");
    unsafe {
        let mut handle: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut handle) != 0 {
            return None;
        }
        let mut kind = 0u32;
        let mut buf = [0u16; 64];
        let mut len = (buf.len() * 2) as u32;
        let status = RegQueryValueExW(handle, value.as_ptr(), null(), &mut kind, buf.as_mut_ptr().cast(), &mut len);
        RegCloseKey(handle);
        if status != 0 || kind != REG_SZ {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]);
        let text = text.trim_end_matches('\0').trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(parse_version("2.2.0"), Some((2, 2, 0)));
        assert_eq!(parse_version(" 2.1 "), Some((2, 1, 0)));
        assert_eq!(parse_version("v3"), Some((3, 0, 0)));
        assert_eq!(parse_version("2.2.0.1"), Some((2, 2, 0)));
        assert_eq!(parse_version("beta"), None);
        assert!(parse_version("2.0.9").unwrap() < MIN_ANTICHEAT_SAFE_VERSION);
        assert!(parse_version("2.1.0").unwrap() >= MIN_ANTICHEAT_SAFE_VERSION);
        assert!(parse_version("2.10.0").unwrap() > parse_version("2.9.9").unwrap());
    }
}
