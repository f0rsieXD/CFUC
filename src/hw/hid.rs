// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Minimal HID access: enumerate every present HID interface and talk to one.

use super::win::{from_wide, wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetManufacturerString,
    HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIo, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

#[derive(Clone, Debug)]
pub struct HidInfo {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub product: String,
    pub manufacturer: String,
}

fn open_raw(path: &str, access: u32, flags: u32) -> Option<HANDLE> {
    let w = wide(path);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

fn describe(path: &str) -> Option<HidInfo> {
    // Access 0 is enough for descriptors and works on keyboards/mice that
    // Windows keeps exclusively open.
    let h = open_raw(path, 0, 0)?;
    let mut info = None;
    unsafe {
        let mut attr: HIDD_ATTRIBUTES = std::mem::zeroed();
        attr.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
        if HidD_GetAttributes(h, &mut attr) != 0 {
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            let mut pre = 0;
            if HidD_GetPreparsedData(h, &mut pre) != 0 {
                if HidP_GetCaps(pre, &mut caps) != HIDP_STATUS_SUCCESS {
                    caps = std::mem::zeroed();
                }
                HidD_FreePreparsedData(pre);
            }
            let mut buf = [0u16; 127];
            let bytes = (buf.len() * 2) as u32;
            let product = if HidD_GetProductString(h, buf.as_mut_ptr().cast(), bytes) != 0 {
                from_wide(&buf)
            } else {
                String::new()
            };
            buf = [0u16; 127];
            let manufacturer = if HidD_GetManufacturerString(h, buf.as_mut_ptr().cast(), bytes) != 0 {
                from_wide(&buf)
            } else {
                String::new()
            };
            info = Some(HidInfo {
                path: path.to_string(),
                vid: attr.VendorID,
                pid: attr.ProductID,
                usage_page: caps.UsagePage,
                usage: caps.Usage,
                input_len: caps.InputReportByteLength,
                output_len: caps.OutputReportByteLength,
                product,
                manufacturer,
            });
        }
        CloseHandle(h);
    }
    info
}

/// Lists every HID interface that is currently plugged in.
pub fn enumerate() -> Vec<HidInfo> {
    let mut out = Vec::new();
    unsafe {
        let mut guid = std::mem::zeroed();
        HidD_GetHidGuid(&mut guid);
        let set = SetupDiGetClassDevsW(&guid, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set == -1 {
            return out;
        }
        let mut index = 0;
        loop {
            let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(set, null(), &guid, index, &mut iface) == 0 {
                break;
            }
            index += 1;

            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &iface, null_mut(), 0, &mut needed, null_mut());
            if needed == 0 {
                continue;
            }
            // u32-aligned backing store for the variable sized detail struct.
            let mut store = vec![0u32; (needed as usize).div_ceil(4) + 1];
            let detail = store.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &iface, detail, needed, null_mut(), null_mut()) == 0 {
                continue;
            }
            let chars = (needed as usize - 4) / 2;
            let ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let path = from_wide(std::slice::from_raw_parts(ptr, chars));
            if let Some(info) = describe(&path) {
                out.push(info);
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

pub struct HidDevice {
    h: HANDLE,
    event: HANDLE,
    pub output_len: usize,
    pub input_len: usize,
}

unsafe impl Send for HidDevice {}

impl HidDevice {
    pub fn open(info: &HidInfo) -> Result<Self, String> {
        let h = open_raw(&info.path, GENERIC_READ | GENERIC_WRITE, FILE_FLAG_OVERLAPPED)
            .ok_or_else(|| format!("could not open the device (error {})", unsafe { GetLastError() }))?;
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            unsafe { CloseHandle(h) };
            return Err("could not create an I/O event".into());
        }
        Ok(Self { h, event, output_len: info.output_len as usize, input_len: info.input_len as usize })
    }

    fn finish(&self, started: i32, ov: &mut OVERLAPPED, timeout_ms: u32) -> Option<usize> {
        unsafe {
            if started == 0 {
                if GetLastError() != ERROR_IO_PENDING {
                    return None;
                }
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 {
                    CancelIo(self.h);
                    // Wait for the cancellation so `ov` is no longer in use.
                    let mut n = 0u32;
                    GetOverlappedResult(self.h, ov, &mut n, 1);
                    return None;
                }
            }
            let mut n = 0u32;
            (GetOverlappedResult(self.h, ov, &mut n, 0) != 0).then_some(n as usize)
        }
    }

    /// Sends one output report. `data[0]` is the report id; the buffer is
    /// padded to the device's report length.
    pub fn write(&self, data: &[u8]) -> bool {
        let mut buf = [0u8; 128];
        let len = self.output_len.clamp(1, buf.len());
        let n = data.len().min(len);
        buf[..n].copy_from_slice(&data[..n]);
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.event;
            let started = WriteFile(self.h, buf.as_ptr(), len as u32, null_mut(), &mut ov);
            self.finish(started, &mut ov, 250).is_some()
        }
    }

    /// Asks the device for one feature report and returns how many bytes it
    /// sent. This only reads: the device answers with its current state and
    /// nothing is changed. `buf[0]` is the report id.
    pub fn get_feature(&self, buf: &mut [u8]) -> Option<usize> {
        /// CTL_CODE(FILE_DEVICE_KEYBOARD, 100, METHOD_OUT_DIRECT, FILE_ANY_ACCESS)
        const IOCTL_HID_GET_FEATURE: u32 = 0x000B_0192;
        let data = buf.as_mut_ptr();
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.event;
            let started =
                DeviceIoControl(self.h, IOCTL_HID_GET_FEATURE, data.cast(), buf.len() as u32, data.cast(), buf.len() as u32, null_mut(), &mut ov);
            self.finish(started, &mut ov, 500)
        }
    }

    /// Sends one feature report. `data[0]` is the report id and the whole slice
    /// is sent as given.
    pub fn set_feature(&self, data: &[u8]) -> bool {
        /// CTL_CODE(FILE_DEVICE_KEYBOARD, 100, METHOD_IN_DIRECT, FILE_ANY_ACCESS)
        const IOCTL_HID_SET_FEATURE: u32 = 0x000B_0191;
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.event;
            let started =
                DeviceIoControl(self.h, IOCTL_HID_SET_FEATURE, data.as_ptr().cast(), data.len() as u32, null_mut(), 0, null_mut(), &mut ov);
            self.finish(started, &mut ov, 500).is_some()
        }
    }

    /// Reads one input report into `buf`, or `None` on timeout.
    pub fn read(&self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        let mut tmp = [0u8; 128];
        let len = self.input_len.clamp(1, tmp.len());
        let n = unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.event;
            let started = ReadFile(self.h, tmp.as_mut_ptr(), len as u32, null_mut(), &mut ov);
            self.finish(started, &mut ov, timeout_ms)?
        };
        let n = n.min(buf.len());
        buf[..n].copy_from_slice(&tmp[..n]);
        Some(n)
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        unsafe {
            CancelIo(self.h);
            CloseHandle(self.h);
            CloseHandle(self.event);
        }
    }
}

/// What a USB vendor id tells us about a device, for the scan report.
pub fn vendor_name(vid: u16) -> Option<&'static str> {
    Some(match vid {
        0x0B05 => "ASUS",
        0x1B1C => "Corsair",
        0x1E71 => "NZXT",
        0x0CF2 => "Lian Li",
        0x2516 => "Cooler Master",
        0x264A => "Thermaltake",
        0x0C70 => "Aqua Computer",
        0x048D => "ITE (Gigabyte RGB Fusion)",
        0x1462 | 0x0DB0 => "MSI",
        0x1044 => "Gigabyte",
        0x1532 => "Razer",
        0x046D => "Logitech",
        0x1038 => "SteelSeries",
        0x3633 => "DeepCool",
        0x2433 => "Asetek",
        0x0951 | 0x03F0 => "HyperX",
        0x1E7D => "Roccat",
        0x1A86 | 0x1A2C => "Generic controller",
        0x3142 => "Fifine",
        _ => return None,
    })
}
