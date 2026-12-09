// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Super I/O chip detection and the Nuvoton NCT679x fan/temperature driver.
//!
//! The Super I/O chip is the motherboard component that owns the fan
//! headers. It is reached through two legacy port pairs (0x2E/0x2F and
//! 0x4E/0x4F) for configuration and through a small I/O window for the
//! hardware monitor itself.

use super::ite87;
use super::pawnio::{PawnIo, MODULE_LPCIO};
use super::smartfan;
use super::win::{GlobalMutex, MUTEX_ISA};
use std::thread::sleep;
use std::time::Duration;

const CHIP_ID_REGISTER: u8 = 0x20;
const CHIP_REVISION_REGISTER: u8 = 0x21;
const DEVICE_SELECT_REGISTER: u8 = 0x07;
const BASE_ADDRESS_REGISTER: u8 = 0x60;
const NUVOTON_HWMON_LDN: u8 = 0x0B;
const NUVOTON_IO_SPACE_LOCK: u8 = 0x28;
const NUVOTON_VENDOR_ID: u16 = 0x5CA3;

pub const MAX_FANS: usize = 7;

/// One configuration port pair, backed by its own PawnIO module instance.
pub(super) struct LpcPort {
    io: PawnIo,
    register_port: u16,
}

pub(super) type Io<T> = Result<T, u32>;

impl LpcPort {
    fn open(slot: u8) -> Result<Self, String> {
        let io = PawnIo::load(MODULE_LPCIO)?;
        io.call0("ioctl_select_slot", &[slot as u64])
            .map_err(|e| format!("LpcIO slot select failed (error {e})"))?;
        Ok(Self { io, register_port: if slot == 0 { 0x2E } else { 0x4E } })
    }

    pub(super) fn outb(&self, port: u16, value: u8) -> Io<()> {
        self.io.call0("ioctl_pio_outb", &[port as u64, value as u64])
    }

    pub(super) fn inb(&self, port: u16) -> Io<u8> {
        self.io.call1("ioctl_pio_inb", &[port as u64]).map(|v| v as u8)
    }

    fn cfg_read(&self, reg: u8) -> Io<u8> {
        self.io.call1("ioctl_superio_inb", &[reg as u64]).map(|v| v as u8)
    }

    fn cfg_read_word(&self, reg: u8) -> Io<u16> {
        self.io.call1("ioctl_superio_inw", &[reg as u64]).map(|v| v as u16)
    }

    fn cfg_write(&self, reg: u8, value: u8) -> Io<()> {
        self.io.call0("ioctl_superio_outb", &[reg as u64, value as u64])
    }

    fn find_bars(&self) -> Io<()> {
        self.io.call0("ioctl_find_bars", &[])
    }

    fn nuvoton_enter(&self) -> Io<()> {
        self.outb(self.register_port, 0x87)?;
        self.outb(self.register_port, 0x87)
    }

    fn nuvoton_exit(&self) -> Io<()> {
        self.outb(self.register_port, 0xAA)
    }

    fn nuvoton_disable_io_space_lock(&self) -> Io<()> {
        let options = self.cfg_read(NUVOTON_IO_SPACE_LOCK)?;
        if options & 0x10 != 0 {
            self.cfg_write(NUVOTON_IO_SPACE_LOCK, options & !0x10)?;
        }
        Ok(())
    }

    fn ite_enter(&self) -> Io<()> {
        self.outb(self.register_port, 0x87)?;
        self.outb(self.register_port, 0x01)?;
        self.outb(self.register_port, 0x55)?;
        self.outb(self.register_port, if self.register_port == 0x4E { 0xAA } else { 0x55 })
    }

    fn ite_exit(&self) -> Io<()> {
        // The secondary chip must stay in configuration mode.
        if self.register_port != 0x4E {
            self.outb(self.register_port, 0x02)?;
            self.outb(self.register_port + 1, 0x02)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// NCT6791D..NCT6796D: six fans, classic PWM read-back registers.
    Nct679xSix,
    /// NCT6796D-R: seven fans, classic PWM read-back registers.
    Nct679xSevenClassic,
    /// NCT6797D/6798D/6799D: seven fans, relocated PWM read-back registers.
    Nct679xSeven,
}

#[derive(Clone, Debug)]
pub struct ChipInfo {
    pub name: String,
    pub id: u16,
    pub port: u16,
    pub base: Option<u16>,
    /// Fan control is implemented for this chip.
    pub supported: bool,
    /// The register map was verified on real hardware by this project.
    pub verified: bool,
    pub note: String,
}

fn nuvoton_chip(id: u8, rev: u8) -> Option<(&'static str, Option<Layout>, bool)> {
    Some(match (id, rev) {
        (0xC8, 0x03) => ("Nuvoton NCT6791D", Some(Layout::Nct679xSix), false),
        (0xC9, 0x11) => ("Nuvoton NCT6792D", Some(Layout::Nct679xSix), false),
        (0xC9, 0x13) => ("Nuvoton NCT6792D-A", Some(Layout::Nct679xSix), false),
        (0xD1, 0x21) => ("Nuvoton NCT6793D", Some(Layout::Nct679xSix), false),
        (0xD3, 0x52) => ("Nuvoton NCT6795D", Some(Layout::Nct679xSix), false),
        (0xD4, 0x23) => ("Nuvoton NCT6796D", Some(Layout::Nct679xSix), false),
        (0xD4, 0x2A) => ("Nuvoton NCT6796D-R", Some(Layout::Nct679xSevenClassic), false),
        (0xD4, 0x51) => ("Nuvoton NCT6797D", Some(Layout::Nct679xSeven), false),
        (0xD4, 0x2B) => ("Nuvoton NCT6798D", Some(Layout::Nct679xSeven), false),
        (0xD8, 0x02) => ("Nuvoton NCT6799D", Some(Layout::Nct679xSeven), true),
        // Recognised, but they use a different register map.
        (0xB4, r) if r & 0xF0 == 0x70 => ("Nuvoton NCT6771F", None, false),
        (0xC3, r) if r & 0xF0 == 0x30 => ("Nuvoton NCT6776F", None, false),
        (0xC4, r) if r & 0xF0 == 0x50 => ("Nuvoton NCT610XD", None, false),
        (0xC5, r) if r & 0xF0 == 0x60 => ("Nuvoton NCT6779D", None, false),
        (0xC7, 0x32) => ("Nuvoton NCT6683D", None, false),
        (0xD4, 0x40) | (0xD4, 0x41) => ("Nuvoton NCT6686D", None, false),
        (0xD5, 0x92) => ("Nuvoton NCT6687D", None, false),
        (0xD8, 0x06) => ("Nuvoton NCT6701D", None, false),
        _ => return None,
    })
}

fn valid_runtime_base(address: u16) -> bool {
    address >= 0x100 && address & 0xF007 == 0
}

/// What the engine needs from the chip that owns the motherboard's fan
/// headers, whichever make it is.
pub trait FanChip {
    /// Chip name, as recorded in the crash-recovery journal.
    fn chip(&self) -> &str;
    fn fan_count(&self) -> usize;
    /// Name of the chip pin behind fan `index`, for the header's label.
    fn pin_name(&self, index: usize) -> &'static str;
    /// Whether fan `index` may be written to at all. Some chips have fans that
    /// can only be read, and untested chips stay read-only until the user
    /// switches on the experimental option.
    fn controllable(&self, _index: usize) -> bool {
        true
    }
    /// Switches the experimental option on or off for this chip.
    fn allow_experimental(&mut self, _allow: bool) {}
    /// Reads every fan, output and temperature. `None` when the bus was busy
    /// or the chip did not answer sanely; nothing should be acted on then.
    fn update(&mut self) -> Option<SioReadings>;
    /// Takes manual control of a header and applies `duty` (0..=100 %).
    fn set_duty(&mut self, index: usize, duty: f32) -> bool;
    fn is_controlled(&self, index: usize) -> bool;
    /// Hands a header back to the motherboard's own fan logic.
    fn restore(&mut self, index: usize) -> bool;
    /// Headers currently under manual control, with the firmware settings to
    /// put back: (index, control mode, PWM command).
    fn saved_state(&self) -> Vec<(usize, u8, u8)>;
    /// Writes firmware settings recorded by an earlier session that ended
    /// without handing the header back (crash, forced close).
    fn force_restore(&mut self, index: usize, mode: u8, command: Option<u8>) -> bool;
    fn restore_all(&mut self);
    /// The fan logic the chip itself runs for fan `index` (SmartFan IV on
    /// Nuvoton chips). `None` for chips where CFUC cannot read it.
    fn read_native(&mut self, _index: usize) -> Option<smartfan::Native> {
        None
    }
    /// Whether the chip can run a fan curve of its own that CFUC can set up
    /// before it closes (see [`smartfan`]).
    fn supports_native_curves(&self) -> bool {
        false
    }
    /// Programs the chip's own curve for fan `index`, which must be under CFUC's
    /// control. Returns what was changed, so it can be taken back.
    fn keep_curve(&mut self, _index: usize, _plan: &smartfan::Plan) -> Result<Vec<smartfan::RegChange>, String> {
        Err("this fan chip has no curve of its own that CFUC can set".into())
    }
    /// Takes back what [`FanChip::keep_curve`] or [`FanChip::keep_fan`] changed.
    /// False if a write failed.
    fn undo_kept(&mut self, _changes: &[smartfan::RegChange]) -> bool {
        true
    }
    /// How this chip keeps a curve running after CFUC closes, if it can.
    fn keep_kind(&self) -> KeepKind {
        KeepKind::None
    }
    /// What the firmware has set for each header's own curve, in plain words,
    /// for the diagnostics tool (read-only). Empty for chips read another way.
    fn describe_curves(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// For [`KeepKind::Ite`] chips: turns CFUC's setup for each of the given fans
    /// (header index, setup), which must be under CFUC's control, into the chip's
    /// own curve and hands the headers to it. The chip's duty cannot be read, so
    /// the fan's own tachometer is what shows the chip took the curve: a header
    /// whose fan slows down or stops is put back under CFUC's control. Takes a
    /// few seconds. Returns, per header, what was changed (so it can be taken
    /// back) or why nothing was. `record` is handed the registers of every header
    /// as soon as they are written, before the wait, so that a record exists even
    /// if CFUC is killed meanwhile (entries for headers that are then put back are
    /// harmless: only registers still holding the programmed value are touched).
    fn keep_fans(
        &mut self,
        _items: &[(usize, smartfan::FanInput<'_>)],
        _ctx: &smartfan::KeepContext,
        _record: &mut dyn FnMut(&[smartfan::RegChange]),
    ) -> Vec<(usize, Result<Vec<smartfan::RegChange>, String>)> {
        Vec::new()
    }
}

/// The two ways a fan chip can keep following a curve with CFUC closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepKind {
    #[default]
    None,
    /// Nuvoton NCT6798D/NCT6799D: four-point SmartFan IV, which CFUC has read and checked.
    Nuvoton,
    /// ITE Smart Guardian: a single ramp, tested on the chip when it is set up. Never tried on real hardware.
    Ite,
}

pub struct Detection {
    pub chips: Vec<ChipInfo>,
    pub driver: Option<Box<dyn FanChip>>,
    pub error: Option<String>,
}

/// Probes both Super I/O configuration ports.
pub fn detect() -> Detection {
    let mut out = Detection { chips: Vec::new(), driver: None, error: None };
    let isa = GlobalMutex::new(MUTEX_ISA);
    let Some(_guard) = isa.lock(500) else {
        out.error = Some("another program is holding the ISA bus".into());
        return out;
    };

    for slot in 0..2u8 {
        let port = match LpcPort::open(slot) {
            Ok(p) => p,
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        };
        let probe = match probe_nuvoton(port) {
            Ok(Probe::Nothing(port)) => probe_ite(port),
            other => other,
        };
        match probe {
            Ok(Probe::Driver(info, drv)) => {
                out.chips.push(info);
                if out.driver.is_none() {
                    out.driver = Some(drv);
                }
            }
            Ok(Probe::Info(info)) => out.chips.push(info),
            Ok(Probe::Nothing(_)) => {}
            Err(e) => out.error = Some(format!("Super I/O probe failed (error {e})")),
        }
    }
    out
}

enum Probe {
    Driver(ChipInfo, Box<dyn FanChip>),
    Info(ChipInfo),
    Nothing(LpcPort),
}

fn probe_nuvoton(port: LpcPort) -> Io<Probe> {
    port.nuvoton_enter()?;
    let id = port.cfg_read(CHIP_ID_REGISTER)?;
    let rev = port.cfg_read(CHIP_REVISION_REGISTER)?;
    let full_id = ((id as u16) << 8) | rev as u16;

    let Some((name, layout, verified)) = nuvoton_chip(id, rev) else {
        if id != 0 && id != 0xFF {
            port.nuvoton_exit()?;
            return Ok(Probe::Info(unknown_chip(full_id, port.register_port)));
        }
        return Ok(Probe::Nothing(port));
    };

    let mut info = ChipInfo {
        name: name.to_string(),
        id: full_id,
        port: port.register_port,
        base: None,
        supported: false,
        verified,
        note: String::new(),
    };

    let Some(layout) = layout else {
        port.nuvoton_exit()?;
        info.note = "recognised, but fan control for this chip is not implemented".into();
        return Ok(Probe::Info(info));
    };

    port.find_bars()?;
    port.cfg_write(DEVICE_SELECT_REGISTER, NUVOTON_HWMON_LDN)?;
    let address = port.cfg_read_word(BASE_ADDRESS_REGISTER)?;
    sleep(Duration::from_millis(1));
    let verify = port.cfg_read_word(BASE_ADDRESS_REGISTER)?;
    if address == verify {
        port.nuvoton_disable_io_space_lock()?;
    }
    port.nuvoton_exit()?;

    if address != verify || !valid_runtime_base(address) {
        info.note = format!("hardware monitor address 0x{address:04X} is not valid");
        return Ok(Probe::Info(info));
    }
    info.base = Some(address);

    let drv = Nct67xx::new(port, address, name, layout);
    if !drv.vendor_ok() {
        info.note = "hardware monitor did not answer with the Nuvoton vendor id".into();
        return Ok(Probe::Info(info));
    }
    info.supported = true;
    Ok(Probe::Driver(info, Box::new(drv)))
}

fn probe_ite(port: LpcPort) -> Io<Probe> {
    // On 0x4E a chip that is already in configuration mode must be left
    // alone, entering it again confuses the IT8792E.
    let mut id = if port.register_port == 0x4E { port.cfg_read_word(CHIP_ID_REGISTER)? } else { 0xFFFF };
    if id == 0xFFFF {
        port.ite_enter()?;
        id = port.cfg_read_word(CHIP_ID_REGISTER)?;
    }
    if id == 0 || id == 0xFFFF {
        return Ok(Probe::Nothing(port));
    }
    let Some(spec) = ite87::spec(id) else {
        port.ite_exit()?;
        return Ok(Probe::Info(unknown_chip(id, port.register_port)));
    };

    let mut info = ChipInfo {
        name: spec.name.to_string(),
        id,
        port: port.register_port,
        base: None,
        supported: false,
        verified: false,
        note: String::new(),
    };
    // The environment controller's I/O window has to be declared to PawnIO
    // before it can be touched, as for the Nuvoton chips.
    let _ = port.find_bars();
    port.cfg_write(DEVICE_SELECT_REGISTER, ite87::ENVIRONMENT_CONTROLLER_LDN)?;
    let address = port.cfg_read_word(BASE_ADDRESS_REGISTER)?;
    sleep(Duration::from_millis(1));
    let verify = port.cfg_read_word(BASE_ADDRESS_REGISTER)?;
    port.ite_exit()?;

    if address != verify || !valid_runtime_base(address) {
        info.note = format!("hardware monitor address 0x{address:04X} is not valid");
        return Ok(Probe::Info(info));
    }
    info.base = Some(address);

    let drv = ite87::Ite87xx::new(ite87::PortBus::new(port, address), spec);
    if !drv.vendor_ok() {
        info.note = "hardware monitor did not answer with the ITE vendor id".into();
        return Ok(Probe::Info(info));
    }
    if !spec.control_by_default {
        info.note = "fan speeds are read; fan control is experimental and off (Settings > Experimental hardware support)".into();
    }
    info.supported = true;
    Ok(Probe::Driver(info, Box::new(drv)))
}

/// Describes a chip that answered but that we have no driver for. ITE
/// parts identify themselves with ids like 0x8689 or 0x8883.
fn unknown_chip(id: u16, port: u16) -> ChipInfo {
    let (name, note) = match id >> 8 {
        0x86 | 0x87 => (format!("ITE IT{id:04X}"), "a fan controller, but this ITE model is not supported yet"),
        0x85 | 0x88 | 0x89 => (format!("ITE IT{id:04X}"), "an embedded controller (extra sensors); it does not drive the fan headers"),
        _ => (format!("Unidentified chip 0x{id:04X}"), "not supported"),
    };
    ChipInfo { name, id, port, base: None, supported: false, verified: false, note: note.into() }
}

// ---------------------------------------------------------------------------
// Nuvoton NCT679x hardware monitor
// ---------------------------------------------------------------------------

const ADDRESS_REGISTER_OFFSET: u16 = 0x05;
const DATA_REGISTER_OFFSET: u16 = 0x06;
const BANK_SELECT_REGISTER: u8 = 0x4E;
const VENDOR_ID_HIGH: u16 = 0x804F;
const VENDOR_ID_LOW: u16 = 0x004F;

const FAN_COUNT_REG: [u16; MAX_FANS] = [0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA, 0x4CC];
const FAN_PWM_COMMAND_REG: [u16; MAX_FANS] = [0x109, 0x209, 0x309, 0x809, 0x909, 0xA09, 0xB09];
const FAN_CONTROL_MODE_REG: [u16; MAX_FANS] = [0x102, 0x202, 0x302, 0x802, 0x902, 0xA02, 0xB02];
const FAN_PWM_OUT_CLASSIC: [u16; MAX_FANS] = [0x001, 0x003, 0x011, 0x013, 0x015, 0x017, 0x029];
const FAN_PWM_OUT_NEW: [u16; MAX_FANS] = [0x001, 0x003, 0x011, 0x013, 0x015, 0xA09, 0xB09];

/// Names of the chip's fan input pins, in channel order.
pub const FAN_PIN_NAMES: [&str; MAX_FANS] =
    ["SYSFAN", "CPUFAN", "AUXFAN0", "AUXFAN1", "AUXFAN2", "AUXFAN3", "AUXFAN4"];

const MAX_FAN_COUNT: u32 = 0x1FFF;
const MIN_FAN_COUNT: u32 = 0x15;

/// Temperature source selector values used by the chip.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
enum Src {
    Systin = 1,
    Cputin = 2,
    Auxtin0 = 3,
    Auxtin1 = 4,
    Auxtin2 = 5,
    Auxtin3 = 6,
    Auxtin4 = 7,
    SmbusMaster0 = 8,
    SmbusMaster1 = 9,
    Tsensor = 10,
    Peci0 = 16,
    Peci1 = 17,
    PchChipCpuMax = 18,
    PchChip = 19,
    PchCpu = 20,
    PchMch = 21,
}

/// Name of a temperature source id as the chip numbers them, for diagnostics.
pub fn source_name(id: u8) -> String {
    match id {
        1 => "SYSTIN".into(),
        2 => "CPUTIN".into(),
        3..=7 => format!("AUXTIN{}", id - 3),
        8 => "SMBUSMASTER0 (CPU, board reading)".into(),
        9 => "SMBUSMASTER1".into(),
        10 => "T-Sensor".into(),
        16 => "PECI0".into(),
        17 => "PECI1".into(),
        18 => "PCH_CHIP_CPU_MAX".into(),
        19 => "PCH_CHIP".into(),
        20 => "PCH_CPU".into(),
        21 => "PCH_MCH".into(),
        other => format!("source {other}"),
    }
}

struct TempSlot {
    source: Src,
    register: u16,
    half_register: u16,
    half_bit: i8,
    source_register: u16,
    alternate: Option<u16>,
}

const fn slot(
    source: Src,
    register: u16,
    half_register: u16,
    half_bit: i8,
    source_register: u16,
    alternate: Option<u16>,
) -> TempSlot {
    TempSlot { source, register, half_register, half_bit, source_register, alternate }
}

/// Monitor slots of the NCT6798D/NCT6799D. Each slot holds a reading plus a
/// register that says which physical input the firmware routed into it.
const TEMP_SLOTS: [TempSlot; 16] = [
    slot(Src::Peci0, 0x073, 0x074, 7, 0x100, None),
    slot(Src::Cputin, 0x075, 0x076, 7, 0x200, Some(0x491)),
    slot(Src::Systin, 0x077, 0x078, 7, 0x300, Some(0x490)),
    slot(Src::Auxtin0, 0x079, 0x07A, 7, 0x800, Some(0x492)),
    slot(Src::Auxtin1, 0x07B, 0x07C, 7, 0x900, Some(0x493)),
    slot(Src::Auxtin2, 0x07D, 0x07E, 7, 0xA00, Some(0x494)),
    slot(Src::Auxtin3, 0x4A0, 0x49E, 6, 0xB00, Some(0x495)),
    slot(Src::Auxtin4, 0x027, 0, -1, 0x621, None),
    slot(Src::Tsensor, 0x4A2, 0x4A1, 7, 0xC00, Some(0x496)),
    slot(Src::SmbusMaster0, 0x150, 0x151, 7, 0x622, None),
    slot(Src::SmbusMaster1, 0x670, 0, -1, 0xC26, None),
    slot(Src::Peci1, 0x672, 0, -1, 0xC27, None),
    slot(Src::PchChipCpuMax, 0x674, 0, -1, 0xC28, Some(0x400)),
    slot(Src::PchChip, 0x676, 0, -1, 0xC29, Some(0x401)),
    slot(Src::PchCpu, 0x678, 0, -1, 0xC2A, Some(0x402)),
    slot(Src::PchMch, 0x67A, 0, -1, 0xC2B, Some(0x404)),
];

/// The inputs worth showing to a user, with a stable key and a label.
const PUBLISHED_TEMPS: [(Src, &str, &str); 9] = [
    (Src::Systin, "systin", "Motherboard"),
    (Src::Cputin, "cputin", "CPU socket"),
    (Src::Auxtin0, "auxtin0", "Aux 1"),
    (Src::Auxtin1, "auxtin1", "Aux 2"),
    (Src::Auxtin2, "auxtin2", "Aux 3"),
    (Src::Auxtin3, "auxtin3", "Aux 4"),
    (Src::Auxtin4, "auxtin4", "Aux 5"),
    (Src::Tsensor, "tsensor", "T-Sensor header"),
    (Src::SmbusMaster0, "tsi", "CPU (board reading)"),
];

#[derive(Clone, Debug, Default)]
pub struct SioReadings {
    /// `None` = no tachometer signal at all, `Some(0)` = stopped.
    pub rpm: [Option<u32>; MAX_FANS],
    /// Output currently applied to the header, 0..=100 %. `None` when the chip
    /// does not let it be read (ITE chips in their automatic mode).
    pub duty: [Option<f32>; MAX_FANS],
    /// Raw control mode register (0 = manual).
    pub mode: [u8; MAX_FANS],
    /// (key, label, degrees C)
    pub temps: Vec<(&'static str, &'static str, f32)>,
}

pub struct Nct67xx {
    port: LpcPort,
    base: u16,
    pub chip: &'static str,
    layout: Layout,
    isa: GlobalMutex,
    /// Control mode and PWM command captured before the first manual write.
    saved: [Option<(u8, u8)>; MAX_FANS],
}

impl Nct67xx {
    fn new(port: LpcPort, base: u16, chip: &'static str, layout: Layout) -> Self {
        Self { port, base, chip, layout, isa: GlobalMutex::new(MUTEX_ISA), saved: [None; MAX_FANS] }
    }

    pub fn fan_count(&self) -> usize {
        match self.layout {
            Layout::Nct679xSix => 6,
            _ => 7,
        }
    }

    fn has_full_temp_map(&self) -> bool {
        matches!(self.chip, "Nuvoton NCT6798D" | "Nuvoton NCT6799D")
    }

    fn pwm_out_reg(&self, i: usize) -> u16 {
        match self.layout {
            Layout::Nct679xSeven => FAN_PWM_OUT_NEW[i],
            _ => FAN_PWM_OUT_CLASSIC[i],
        }
    }

    fn read(&self, address: u16) -> Io<u8> {
        let (bank, register) = ((address >> 8) as u8, address as u8);
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, BANK_SELECT_REGISTER)?;
        self.port.outb(self.base + DATA_REGISTER_OFFSET, bank)?;
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, register)?;
        self.port.inb(self.base + DATA_REGISTER_OFFSET)
    }

    fn write(&self, address: u16, value: u8) -> Io<()> {
        let (bank, register) = ((address >> 8) as u8, address as u8);
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, BANK_SELECT_REGISTER)?;
        self.port.outb(self.base + DATA_REGISTER_OFFSET, bank)?;
        self.port.outb(self.base + ADDRESS_REGISTER_OFFSET, register)?;
        self.port.outb(self.base + DATA_REGISTER_OFFSET, value)
    }

    fn vendor_id(&self) -> Io<u16> {
        Ok(((self.read(VENDOR_ID_HIGH)? as u16) << 8) | self.read(VENDOR_ID_LOW)? as u16)
    }

    fn vendor_ok(&self) -> bool {
        self.vendor_id() == Ok(NUVOTON_VENDOR_ID)
    }

    /// Firmware (or a vendor tool) can re-arm the I/O space lock. When the
    /// vendor id stops reading back, unlock it again.
    fn ensure_unlocked(&self) -> Io<bool> {
        if self.vendor_id()? == NUVOTON_VENDOR_ID {
            return Ok(true);
        }
        self.port.nuvoton_enter()?;
        let r = self.port.nuvoton_disable_io_space_lock();
        self.port.nuvoton_exit()?;
        r?;
        Ok(self.vendor_id()? == NUVOTON_VENDOR_ID)
    }

    /// Reads every fan, PWM output and temperature. `None` when the bus was
    /// busy or the chip did not answer sanely; nothing should be acted on then.
    pub fn update(&mut self) -> Option<SioReadings> {
        let _guard = self.isa.lock(20)?;
        self.update_locked().ok().flatten()
    }

    fn update_locked(&mut self) -> Io<Option<SioReadings>> {
        if !self.ensure_unlocked()? {
            return Ok(None);
        }
        let mut r = SioReadings::default();
        let n = self.fan_count();

        for i in 0..n {
            let high = self.read(FAN_COUNT_REG[i])? as u32;
            let low = self.read(FAN_COUNT_REG[i] + 1)? as u32;
            let count = (high << 5) | (low & 0x1F);
            r.rpm[i] = if count >= MAX_FAN_COUNT {
                Some(0)
            } else if count >= MIN_FAN_COUNT {
                Some((1.35e6 / count as f64).round() as u32)
            } else {
                None
            };
            r.duty[i] = Some(self.read(self.pwm_out_reg(i))? as f32 / 2.55);
            r.mode[i] = self.read(FAN_CONTROL_MODE_REG[i])?;
        }

        if self.has_full_temp_map() {
            self.read_temps(&mut r)?;
        }

        // A bank switch by a program that ignores the bus mutex would have
        // corrupted the values above; the vendor id tells us if that happened.
        if self.vendor_id()? != NUVOTON_VENDOR_ID {
            return Ok(None);
        }
        Ok(Some(r))
    }

    fn read_temps(&self, r: &mut SioReadings) -> Io<()> {
        let mut by_source: [Option<f32>; 32] = [None; 32];
        let mut seen: u32 = 0;

        for s in TEMP_SLOTS.iter() {
            let mut value = ((self.read(s.register)? as i8) as i32) << 1;
            if s.half_bit > 0 {
                value |= ((self.read(s.half_register)? >> s.half_bit) & 1) as i32;
            }
            let source = (self.read(s.source_register)? & 0x1F) as usize;
            if seen & (1 << source) != 0 {
                continue; // later slots carry the same input without the half degree
            }
            let t = 0.5 * value as f32;
            if (-55.0..=125.0).contains(&t) {
                seen |= 1 << source;
                by_source[source] = Some(t);
            }
        }
        for s in TEMP_SLOTS.iter() {
            let source = s.source as usize;
            if let (Some(alt), true) = (s.alternate, seen & (1 << source) == 0) {
                let t = (self.read(alt)? as i8) as f32;
                if t > 0.0 && t <= 125.0 {
                    by_source[source] = Some(t);
                }
            }
        }
        for (src, key, label) in PUBLISHED_TEMPS.iter() {
            // Unconnected inputs float to implausible values; hide those.
            if let Some(t) = by_source[*src as usize].filter(|t| (5.0..=110.0).contains(t)) {
                r.temps.push((key, label, t));
            }
        }
        Ok(())
    }

    /// Takes manual control of a header and applies `duty` (0..=100 %).
    pub fn set_duty(&mut self, index: usize, duty: f32) -> bool {
        if index >= self.fan_count() {
            return false;
        }
        let value = (duty.clamp(0.0, 100.0) * 2.55).round() as u8;
        let Some(_guard) = self.isa.lock(50) else { return false };
        self.set_duty_locked(index, value).is_ok()
    }

    fn set_duty_locked(&mut self, index: usize, value: u8) -> Io<()> {
        if !self.ensure_unlocked()? {
            return Err(0);
        }
        if self.saved[index].is_none() {
            let mode = self.read(FAN_CONTROL_MODE_REG[index])?;
            let command = self.read(FAN_PWM_COMMAND_REG[index])?;
            self.saved[index] = Some((mode, command));
        }
        self.write(FAN_CONTROL_MODE_REG[index], 0)?;
        self.write(FAN_PWM_COMMAND_REG[index], value)
    }

    pub fn is_controlled(&self, index: usize) -> bool {
        self.saved.get(index).is_some_and(|s| s.is_some())
    }

    /// Hands a header back to the motherboard's own fan logic.
    pub fn restore(&mut self, index: usize) -> bool {
        let Some((mode, command)) = self.saved.get(index).copied().flatten() else { return true };
        let Some(_guard) = self.isa.lock(250) else { return false };
        let ok = self.ensure_unlocked().unwrap_or(false)
            && self.write(FAN_CONTROL_MODE_REG[index], mode).is_ok()
            && self.write(FAN_PWM_COMMAND_REG[index], command).is_ok();
        if ok {
            self.saved[index] = None;
        }
        ok
    }

    /// Headers currently under manual control, with the firmware settings
    /// to put back: (index, control mode, PWM command).
    pub fn saved_state(&self) -> Vec<(usize, u8, u8)> {
        self.saved.iter().enumerate().filter_map(|(i, s)| s.map(|(mode, command)| (i, mode, command))).collect()
    }

    /// Writes firmware settings recorded by an earlier session that ended
    /// without handing the header back (crash, forced close).
    pub fn force_restore(&mut self, index: usize, mode: u8, command: Option<u8>) -> bool {
        if index >= self.fan_count() {
            return false;
        }
        let Some(_guard) = self.isa.lock(250) else { return false };
        let ok = self.ensure_unlocked().unwrap_or(false)
            && self.write(FAN_CONTROL_MODE_REG[index], mode).is_ok()
            && command.is_none_or(|c| self.write(FAN_PWM_COMMAND_REG[index], c).is_ok());
        if ok {
            self.saved[index] = None;
        }
        ok
    }

    pub fn restore_all(&mut self) {
        for i in 0..self.fan_count() {
            for _ in 0..3 {
                if self.restore(i) {
                    break;
                }
                sleep(Duration::from_millis(20));
            }
        }
    }

    /// What the chip's own fan logic is set to for fan `index`.
    pub fn read_native(&mut self, index: usize) -> Option<smartfan::Native> {
        if index >= self.fan_count() {
            return None;
        }
        let _guard = self.isa.lock(50)?;
        if !self.ensure_unlocked().ok()? {
            return None;
        }
        smartfan::read_fan(self, FAN_CONTROL_MODE_REG[index] - smartfan::off::MODE)
    }

    /// The chips whose fan-curve registers have been read back and found
    /// plausible on real hardware (see NOTICE.md for where the layout comes from).
    pub fn supports_native_curves(&self) -> bool {
        self.has_full_temp_map()
    }

    /// Writes the chip's own four-point curve for a header that CFUC is
    /// driving, and hands the header to it. From then on the chip follows the
    /// curve by itself, with or without CFUC.
    pub fn keep_curve(&mut self, index: usize, plan: &smartfan::Plan) -> Result<Vec<smartfan::RegChange>, String> {
        if !self.supports_native_curves() || index >= self.fan_count() {
            return Err("this fan chip is not supported".into());
        }
        let Some((original_mode, command)) = self.saved.get(index).copied().flatten() else {
            return Err("the header is not under CFUC's control".into());
        };
        let Some(_guard) = self.isa.lock(250) else { return Err("the fan chip is busy".into()) };
        if !self.ensure_unlocked().unwrap_or(false) {
            return Err("the fan chip did not answer".into());
        }
        let base = FAN_CONTROL_MODE_REG[index] - smartfan::off::MODE;
        let changes = smartfan::program(self, base, original_mode, plan)?;
        // The header now runs the curve: handing it back must not undo that.
        let mode = self.read(FAN_CONTROL_MODE_REG[index]).unwrap_or(original_mode);
        self.saved[index] = Some((mode, command));
        Ok(changes)
    }

    pub fn undo_kept(&mut self, changes: &[smartfan::RegChange]) -> bool {
        let Some(_guard) = self.isa.lock(250) else { return false };
        self.ensure_unlocked().unwrap_or(false) && smartfan::undo(self, changes)
    }
}

impl smartfan::Regs for Nct67xx {
    fn get(&mut self, address: u16) -> Option<u8> {
        self.read(address).ok()
    }
    fn set(&mut self, address: u16, value: u8) -> bool {
        self.write(address, value).is_ok()
    }
}

impl FanChip for Nct67xx {
    fn chip(&self) -> &str {
        self.chip
    }
    fn fan_count(&self) -> usize {
        Nct67xx::fan_count(self)
    }
    fn pin_name(&self, index: usize) -> &'static str {
        FAN_PIN_NAMES.get(index).copied().unwrap_or("FAN")
    }
    fn update(&mut self) -> Option<SioReadings> {
        Nct67xx::update(self)
    }
    fn set_duty(&mut self, index: usize, duty: f32) -> bool {
        Nct67xx::set_duty(self, index, duty)
    }
    fn is_controlled(&self, index: usize) -> bool {
        Nct67xx::is_controlled(self, index)
    }
    fn restore(&mut self, index: usize) -> bool {
        Nct67xx::restore(self, index)
    }
    fn saved_state(&self) -> Vec<(usize, u8, u8)> {
        Nct67xx::saved_state(self)
    }
    fn force_restore(&mut self, index: usize, mode: u8, command: Option<u8>) -> bool {
        Nct67xx::force_restore(self, index, mode, command)
    }
    fn restore_all(&mut self) {
        Nct67xx::restore_all(self)
    }
    fn read_native(&mut self, index: usize) -> Option<smartfan::Native> {
        Nct67xx::read_native(self, index)
    }
    fn supports_native_curves(&self) -> bool {
        Nct67xx::supports_native_curves(self)
    }
    fn keep_curve(&mut self, index: usize, plan: &smartfan::Plan) -> Result<Vec<smartfan::RegChange>, String> {
        Nct67xx::keep_curve(self, index, plan)
    }
    fn undo_kept(&mut self, changes: &[smartfan::RegChange]) -> bool {
        Nct67xx::undo_kept(self, changes)
    }
    fn keep_kind(&self) -> KeepKind {
        if Nct67xx::supports_native_curves(self) { KeepKind::Nuvoton } else { KeepKind::None }
    }
}

impl Drop for Nct67xx {
    fn drop(&mut self) {
        self.restore_all();
    }
}
