// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! NVIDIA's NvAPI, used for one thing only: reading and writing single bytes on
//! a graphics card's I2C bus, where MSI puts its Mystic Light controller.
//!
//! NvAPI is not documented in public headers. The entry points are reached
//! through `nvapi_QueryInterface` by their numeric ids, and the `NV_I2C_INFO`
//! structure below follows the layout used by the OpenRGB project (GPL-2.0-or-
//! later, see NOTICE.md). Nothing from NVIDIA is bundled: the library is the
//! one the graphics driver installs in the Windows system folder.

use super::mystic_gpu::I2cBus;
use super::win::wide;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
const ID_GET_PCI_IDENTIFIERS: u32 = 0x2DDF_B66E;
const ID_I2C_WRITE_EX: u32 = 0x283A_C65A;
const ID_I2C_READ_EX: u32 = 0x4D7B_0709;

const MAX_GPUS: usize = 64;
/// NVAPI_OK
const OK: i32 = 0;
/// The graphics card's RGB controllers hang off I2C port 1.
const RGB_PORT: u8 = 1;
const SPEED_DEFAULT: u32 = 0;
/// Marker the API expects in the (otherwise unused) `i2c_speed` field.
const SPEED_UNSET: u32 = 0xFFFF;

type Handle = *mut c_void;
type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
type Initialize = unsafe extern "C" fn() -> i32;
type EnumPhysicalGpus = unsafe extern "C" fn(*mut Handle, *mut i32) -> i32;
type GetPciIdentifiers = unsafe extern "C" fn(Handle, *mut u32, *mut u32, *mut u32, *mut u32) -> i32;
type I2cTransfer = unsafe extern "C" fn(Handle, *mut I2cInfo, *mut u32) -> i32;

/// NV_I2C_INFO_V3.
#[repr(C)]
struct I2cInfo {
    version: u32,
    display_mask: u32,
    is_ddc_port: u8,
    device_address: u8,
    register_address: *mut u8,
    register_address_size: u32,
    data: *mut u8,
    size: u32,
    speed: u32,
    speed_khz: u32,
    port_id: u8,
    is_port_id_set: u32,
}

/// NV_STRUCT_VERSION(NV_I2C_INFO_V3, 3)
const fn i2c_info_version() -> u32 {
    (3 << 16) | std::mem::size_of::<I2cInfo>() as u32
}

#[derive(Clone, Copy)]
struct Api {
    read: I2cTransfer,
    write: I2cTransfer,
    enumerate: EnumPhysicalGpus,
    pci: GetPciIdentifiers,
}

// The function pointers are plain code addresses inside a library that stays
// loaded for the life of the process.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

unsafe fn entry<T: Copy>(query: QueryInterface, id: u32, name: &str) -> Result<T, String> {
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
    let p = query(id);
    if p.is_null() {
        return Err(format!("this NVIDIA driver does not provide {name}"));
    }
    Ok(std::mem::transmute_copy(&p))
}

fn load() -> Result<Api, String> {
    let path = wide("nvapi64.dll");
    let lib = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if lib.is_null() {
        return Err("no NVIDIA graphics driver found (nvapi64.dll missing)".into());
    }
    unsafe {
        let Some(p) = GetProcAddress(lib, b"nvapi_QueryInterface\0".as_ptr()) else {
            return Err("the NVIDIA driver library has no nvapi_QueryInterface".into());
        };
        let query: QueryInterface = std::mem::transmute_copy(&p);
        let initialize: Initialize = entry(query, ID_INITIALIZE, "NvAPI_Initialize")?;
        let api = Api {
            read: entry(query, ID_I2C_READ_EX, "NvAPI_I2CReadEx")?,
            write: entry(query, ID_I2C_WRITE_EX, "NvAPI_I2CWriteEx")?,
            enumerate: entry(query, ID_ENUM_PHYSICAL_GPUS, "NvAPI_EnumPhysicalGPUs")?,
            pci: entry(query, ID_GET_PCI_IDENTIFIERS, "NvAPI_GPU_GetPCIIdentifiers")?,
        };
        let status = initialize();
        if status != OK {
            return Err(format!("NvAPI could not start (status {status})"));
        }
        Ok(api)
    }
}

fn api() -> Result<Api, String> {
    API.get_or_init(load).clone()
}

/// One NVIDIA graphics card, as NvAPI sees it.
#[derive(Clone, Copy)]
pub struct NvGpu {
    handle: Handle,
    pub vendor: u16,
    pub device: u16,
    pub subsystem_vendor: u16,
    pub subsystem_device: u16,
}

unsafe impl Send for NvGpu {}

impl NvGpu {
    /// The card's RGB I2C bus.
    pub fn bus(&self) -> NvI2c {
        NvI2c { api: api().expect("NvAPI was loaded to find this card"), handle: self.handle }
    }
}

/// Every NVIDIA card with its PCI identity. Reads nothing from the cards' I2C
/// buses.
pub fn gpus() -> Result<Vec<NvGpu>, String> {
    let api = api()?;
    let mut handles: [Handle; MAX_GPUS] = [null_mut(); MAX_GPUS];
    let mut count: i32 = 0;
    let status = unsafe { (api.enumerate)(handles.as_mut_ptr(), &mut count) };
    if status != OK {
        return Err(format!("NvAPI could not list the graphics cards (status {status})"));
    }
    let mut out = Vec::new();
    for &handle in handles.iter().take((count.max(0) as usize).min(MAX_GPUS)) {
        let (mut device, mut subsystem, mut revision, mut ext) = (0u32, 0u32, 0u32, 0u32);
        let status = unsafe { (api.pci)(handle, &mut device, &mut subsystem, &mut revision, &mut ext) };
        if status != OK {
            continue;
        }
        out.push(NvGpu {
            handle,
            vendor: (device & 0xFFFF) as u16,
            device: (device >> 16) as u16,
            subsystem_vendor: (subsystem & 0xFFFF) as u16,
            subsystem_device: (subsystem >> 16) as u16,
        });
    }
    Ok(out)
}

/// Byte-wide register access to one card's I2C bus.
pub struct NvI2c {
    api: Api,
    handle: Handle,
}

unsafe impl Send for NvI2c {}

impl NvI2c {
    fn transfer(&mut self, write: bool, address: u8, register: u8, value: &mut u8) -> bool {
        let mut register = register;
        let mut info = I2cInfo {
            version: i2c_info_version(),
            display_mask: 0,
            is_ddc_port: 0,
            device_address: address << 1,
            register_address: &mut register,
            register_address_size: 1,
            data: value,
            size: 1,
            speed: SPEED_UNSET,
            speed_khz: SPEED_DEFAULT,
            port_id: RGB_PORT,
            is_port_id_set: 1,
        };
        let mut unknown = 0u32;
        let f = if write { self.api.write } else { self.api.read };
        unsafe { f(self.handle, &mut info, &mut unknown) == OK }
    }
}

impl I2cBus for NvI2c {
    fn read(&mut self, address: u8, register: u8) -> Option<u8> {
        let mut v = 0u8;
        self.transfer(false, address, register, &mut v).then_some(v)
    }

    fn write(&mut self, address: u8, register: u8, value: u8) -> bool {
        let mut v = value;
        self.transfer(true, address, register, &mut v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i2c_info_has_the_layout_the_driver_expects() {
        // 64-bit layout of NV_I2C_INFO_V3: two pointers, 8-byte aligned.
        assert_eq!(std::mem::size_of::<I2cInfo>(), 64);
        assert_eq!(i2c_info_version(), 0x0003_0040);
        assert_eq!(std::mem::offset_of!(I2cInfo, register_address), 16);
        assert_eq!(std::mem::offset_of!(I2cInfo, data), 32);
        assert_eq!(std::mem::offset_of!(I2cInfo, port_id), 52);
        assert_eq!(std::mem::offset_of!(I2cInfo, is_port_id_set), 56);
    }
}
