// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! AMD's legacy ADL library, used for one thing only: reading and writing single
//! bytes on a Radeon card's "OEM" I2C line, where MSI puts its Mystic Light
//! controller. (The newer ADLX interface that CFUC uses for fans and sensors
//! has no I2C access.)
//!
//! The calls and the way the OpenRGB project (GPL-2.0-or-later, see NOTICE.md)
//! uses them are followed here: `ADL2_Main_Control_Create`, the adapter list
//! with each adapter's PCI identity inside its PNP string, and
//! `ADL2_Display_WriteAndReadI2C` on line 1 with the address shifted left by one
//! bit. The structure layouts are those of AMD's public ADL SDK headers.
//! Nothing from AMD is bundled: `atiadlxx.dll` is the one the graphics driver
//! installs in the Windows system folder.
//!
//! **Never run on a real Radeon card by the author** (there is none in the test
//! PC): only the layouts and the parsing are checked by unit tests.

use super::mystic_gpu::{I2cBus, ADDRESS};
use super::win::wide;
use std::alloc::{alloc, dealloc, Layout};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const ADL_OK: i32 = 0;
const MAX_PATH: usize = 256;
/// ADL_DL_I2C_LINE_OEM: the line board makers wire their lighting chips to.
const LINE_OEM: i32 = 1;
const SPEED_KHZ: i32 = 100;
const ACTION_READ: i32 = 1;
const ACTION_WRITE: i32 = 2;
const AMD_VENDOR: u16 = 0x1002;

type Context = *mut c_void;
type Malloc = unsafe extern "system" fn(i32) -> *mut c_void;
type Create = unsafe extern "system" fn(Malloc, i32, *mut Context) -> i32;
type Adapters = unsafe extern "system" fn(Context, i32, *mut i32, *mut *mut AdapterInfo) -> i32;
type Transfer = unsafe extern "system" fn(Context, i32, *mut I2cData) -> i32;

/// AdapterInfoX2 of the ADL SDK (Windows layout).
#[repr(C)]
struct AdapterInfo {
    size: i32,
    adapter_index: i32,
    udid: [u8; MAX_PATH],
    bus: i32,
    device: i32,
    function: i32,
    vendor: i32,
    adapter_name: [u8; MAX_PATH],
    display_name: [u8; MAX_PATH],
    present: i32,
    exist: i32,
    driver_path: [u8; MAX_PATH],
    driver_path_ext: [u8; MAX_PATH],
    pnp: [u8; MAX_PATH],
    os_display_index: i32,
    info_mask: i32,
    info_value: i32,
}

/// ADLI2C of the ADL SDK.
#[repr(C)]
struct I2cData {
    size: i32,
    line: i32,
    address: i32,
    offset: i32,
    action: i32,
    speed: i32,
    data_size: i32,
    data: *mut u8,
}

#[derive(Clone, Copy)]
struct Api {
    context: Context,
    adapters: Adapters,
    transfer: Transfer,
}

// The context and the function pointers belong to a library that stays loaded
// for the life of the process; transfers are serialised by `BUS` below.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// One transfer at a time, whichever card or thread.
static BUS: Mutex<()> = Mutex::new(());

const HEADER: usize = 16;

/// The allocator ADL asks for: it hands out the adapter list through it.
unsafe extern "system" fn adl_alloc(size: i32) -> *mut c_void {
    let total = size.max(0) as usize + HEADER;
    let Ok(layout) = Layout::from_size_align(total, HEADER) else { return null_mut() };
    let base = alloc(layout);
    if base.is_null() {
        return null_mut();
    }
    *(base as *mut usize) = total;
    base.add(HEADER) as *mut c_void
}

unsafe fn adl_free(p: *mut c_void) {
    if p.is_null() {
        return;
    }
    let base = (p as *mut u8).sub(HEADER);
    let total = *(base as *mut usize);
    dealloc(base, Layout::from_size_align_unchecked(total, HEADER));
}

fn load() -> Result<Api, String> {
    let path = wide("atiadlxx.dll");
    let lib = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if lib.is_null() {
        return Err("no AMD graphics driver found (atiadlxx.dll missing)".into());
    }
    unsafe {
        let get = |name: &[u8]| GetProcAddress(lib, name.as_ptr()).ok_or_else(|| {
            format!("the AMD driver library has no {}", String::from_utf8_lossy(&name[..name.len() - 1]))
        });
        let create: Create = std::mem::transmute_copy(&get(b"ADL2_Main_Control_Create\0")?);
        let adapters: Adapters = std::mem::transmute_copy(&get(b"ADL2_Adapter_AdapterInfoX4_Get\0")?);
        let transfer: Transfer = std::mem::transmute_copy(&get(b"ADL2_Display_WriteAndReadI2C\0")?);
        let mut context: Context = null_mut();
        let status = create(adl_alloc, 1, &mut context);
        if status != ADL_OK || context.is_null() {
            return Err(format!("the AMD driver library could not start (status {status})"));
        }
        Ok(Api { context, adapters, transfer })
    }
}

fn api() -> Result<Api, String> {
    API.get_or_init(load).clone()
}

/// One Radeon card as ADL lists it.
#[derive(Clone, Debug)]
pub struct AdlGpu {
    adapter_index: i32,
    pub name: String,
    pub vendor: u16,
    pub device: u16,
    pub subsystem_vendor: u16,
    pub subsystem_device: u16,
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

/// PCI identity out of a Windows PNP string such as
/// `PCI\VEN_1002&DEV_731F&SUBSYS_C8101462&REV_C1\...`:
/// (vendor, device, subsystem vendor, subsystem device).
pub fn parse_pnp(pnp: &str) -> Option<(u16, u16, u16, u16)> {
    let upper = pnp.to_ascii_uppercase();
    let field = |tag: &str, len: usize| -> Option<u32> {
        let at = upper.find(tag)? + tag.len();
        u32::from_str_radix(upper.get(at..at + len)?, 16).ok()
    };
    let vendor = field("VEN_", 4)? as u16;
    let device = field("DEV_", 4)? as u16;
    let subsystem = field("SUBSYS_", 8)?;
    Some((vendor, device, (subsystem & 0xFFFF) as u16, (subsystem >> 16) as u16))
}

/// Every Radeon card ADL lists (one entry per card, however many displays it
/// drives), with its PCI identity. Reads nothing from the cards' I2C lines.
pub fn gpus() -> Result<Vec<AdlGpu>, String> {
    let api = api()?;
    let mut count: i32 = 0;
    let mut list: *mut AdapterInfo = null_mut();
    let status = unsafe { (api.adapters)(api.context, -1, &mut count, &mut list) };
    if status != ADL_OK {
        return Err(format!("ADL could not list the graphics cards (status {status})"));
    }
    let mut out: Vec<AdlGpu> = Vec::new();
    if !list.is_null() {
        let mut last_bus = -1;
        for i in 0..count.clamp(0, 256) as usize {
            let a = unsafe { &*list.add(i) };
            // The list has one entry per display output: take the first of each card.
            if a.bus == last_bus {
                continue;
            }
            last_bus = a.bus;
            let Some((vendor, device, subsystem_vendor, subsystem_device)) = parse_pnp(&text(&a.pnp)) else { continue };
            if vendor != AMD_VENDOR || out.iter().any(|g| g.device == device && g.subsystem_device == subsystem_device && g.adapter_index == a.adapter_index) {
                continue;
            }
            out.push(AdlGpu { adapter_index: a.adapter_index, name: text(&a.adapter_name), vendor, device, subsystem_vendor, subsystem_device });
        }
        unsafe { adl_free(list as *mut c_void) };
    }
    Ok(out)
}

impl AdlGpu {
    /// The card's lighting I2C line. Only the lighting controller's address
    /// can be reached through it.
    pub fn bus(&self) -> AdlI2c {
        AdlI2c { api: api().expect("ADL was loaded to find this card"), adapter_index: self.adapter_index }
    }
}

/// Byte-wide register access to one Radeon card's lighting I2C line.
pub struct AdlI2c {
    api: Api,
    adapter_index: i32,
}

unsafe impl Send for AdlI2c {}

impl AdlI2c {
    fn transfer(&mut self, write: bool, address: u8, register: u8, value: &mut u8) -> bool {
        // The one device this is ever used for. Anything else on the line
        // (a monitor's EDID chip, a fan controller) is never addressed.
        if address != ADDRESS {
            return false;
        }
        let mut buffer = [register, *value];
        let mut info = I2cData {
            size: std::mem::size_of::<I2cData>() as i32,
            line: LINE_OEM,
            address: (address as i32) << 1,
            offset: if write { 0 } else { register as i32 },
            action: if write { ACTION_WRITE } else { ACTION_READ },
            speed: SPEED_KHZ,
            data_size: if write { 2 } else { 1 },
            data: if write { buffer.as_mut_ptr() } else { value as *mut u8 },
        };
        let _one_at_a_time = BUS.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { (self.api.transfer)(self.api.context, self.adapter_index, &mut info) == ADL_OK }
    }
}

impl I2cBus for AdlI2c {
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
    fn structures_have_the_layout_the_driver_expects() {
        // AdapterInfoX2 on Windows: 1580 bytes, entries one after the other.
        assert_eq!(std::mem::size_of::<AdapterInfo>(), 1580);
        assert_eq!(std::mem::offset_of!(AdapterInfo, bus), 264);
        assert_eq!(std::mem::offset_of!(AdapterInfo, adapter_name), 280);
        assert_eq!(std::mem::offset_of!(AdapterInfo, pnp), 1312);
        // ADLI2C on 64-bit Windows: seven ints, then the pointer at 32.
        assert_eq!(std::mem::size_of::<I2cData>(), 40);
        assert_eq!(std::mem::offset_of!(I2cData, data), 32);
    }

    #[test]
    fn the_pci_identity_comes_out_of_the_pnp_string() {
        assert_eq!(
            parse_pnp(r"PCI\VEN_1002&DEV_731F&SUBSYS_C8101462&REV_C1\6&2A4B1C3D&0&00000019"),
            Some((0x1002, 0x731F, 0x1462, 0xC810))
        );
        // Case does not matter; a string without the parts is not guessed at.
        assert_eq!(parse_pnp(r"pci\ven_1002&dev_73bf&subsys_39511462&rev_c1"), Some((0x1002, 0x73BF, 0x1462, 0x3951)));
        assert_eq!(parse_pnp(r"PCI\VEN_1002&DEV_731F"), None);
        assert_eq!(parse_pnp(r"PCI\VEN_1002&DEV_731F&SUBSYS_C81"), None);
        assert_eq!(parse_pnp(""), None);
    }

    #[test]
    fn text_stops_at_the_first_zero() {
        let mut raw = [0u8; 16];
        raw[..9].copy_from_slice(b" Radeon X");
        assert_eq!(text(&raw), "Radeon X");
    }

    #[test]
    fn nothing_but_the_lighting_controller_is_ever_addressed() {
        // No driver is needed: the address check comes before any call.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        unsafe extern "system" fn counting(_: Context, _: i32, _: *mut I2cData) -> i32 {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            0
        }
        let mut bus = AdlI2c { api: Api { context: null_mut(), adapters: dummy_adapters, transfer: counting }, adapter_index: 0 };
        for other in [0x50u8, 0x37, 0x08, 0x69, 0x00, 0x7F] {
            assert_eq!(bus.read(other, 0x22), None);
            assert!(!bus.write(other, 0x22, 1));
        }
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 0, "the library must not be called for another address");
        assert!(bus.write(0x68, 0x22, 1), "the lighting controller's own address goes through");
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    unsafe extern "system" fn dummy_adapters(_: Context, _: i32, _: *mut i32, _: *mut *mut AdapterInfo) -> i32 {
        -1
    }

    #[test]
    fn a_read_and_a_write_are_built_the_way_the_library_wants() {
        use std::sync::atomic::{AtomicI32, Ordering};
        static LAST: [AtomicI32; 6] = [const { AtomicI32::new(-1) }; 6];
        unsafe extern "system" fn record(_: Context, adapter: i32, info: *mut I2cData) -> i32 {
            let i = &*info;
            LAST[0].store(adapter, Ordering::SeqCst);
            LAST[1].store(i.line, Ordering::SeqCst);
            LAST[2].store(i.address, Ordering::SeqCst);
            LAST[3].store(i.offset, Ordering::SeqCst);
            LAST[4].store(i.action * 100 + i.data_size, Ordering::SeqCst);
            if i.action == ACTION_READ {
                *i.data = 0x13;
            } else {
                LAST[5].store(*i.data as i32 * 256 + *i.data.add(1) as i32, Ordering::SeqCst);
            }
            0
        }
        let mut bus = AdlI2c { api: Api { context: null_mut(), adapters: dummy_adapters, transfer: record }, adapter_index: 7 };
        assert_eq!(ADDRESS, 0x68);
        assert_eq!(bus.read(0x68, 0x22), Some(0x13));
        let got: Vec<i32> = LAST.iter().map(|a| a.load(Ordering::SeqCst)).collect();
        // adapter 7, line 1, address 0x68 shifted left, offset = register, read of 1 byte
        assert_eq!(&got[..5], &[7, 1, 0xD0, 0x22, 101]);
        assert!(bus.write(0x68, 0x30, 0xAB));
        let got: Vec<i32> = LAST.iter().map(|a| a.load(Ordering::SeqCst)).collect();
        // write of 2 bytes (register, value), offset 0
        assert_eq!(&got[..5], &[7, 1, 0xD0, 0, 202]);
        assert_eq!(got[5], 0x30 * 256 + 0xAB);
    }
}
