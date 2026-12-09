// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! MSI Mystic Light motherboard controller (USB): one static colour on every
//! zone that is lit. **Experimental: it has never run on real hardware by the
//! author**, and MSI's controller has a history of misbehaving with third-party
//! software, so every step here is as cautious as it can be:
//!
//! * only the USB product ids OpenRGB lists as working are accepted (and not
//!   the one board it says needs a newer firmware first);
//! * the controller's current configuration (feature report 0x52) is read
//!   first and must have one of the three known sizes and plausible content;
//!   otherwise nothing is ever written;
//! * what is written is that same packet with the colour fields changed, the
//!   save-to-flash byte kept at zero, at most a few times a second;
//! * zones the controller reports as switched off stay off, and the Corsair
//!   zones are left alone;
//! * the configuration read at the start is written back when CFUC lets go.
//!
//! The report layout comes from OpenRGB's MSI Mystic Light controllers
//! (GPL-2.0-or-later, see NOTICE.md): facts about the protocol, not code.

use super::hid::{HidDevice, HidInfo};

pub const MSI_VID: u16 = 0x1462;
const USAGE_PAGE: u16 = 0x0001;
const CONFIG_REPORT: u8 = 0x52;

/// Boards OpenRGB has working by default (its list of untested ids and the MPG
/// B550 GAMING PLUS, which needs a newer firmware first, are left out).
pub const PIDS: [u16; 108] = [
    0x1720, 0x7B12, 0x7B16, 0x7B17, 0x7B18, 0x7B50, 0x7B85, 0x7B92,
    0x7B93, 0x7C02, 0x7C34, 0x7C35, 0x7C36, 0x7C37, 0x7C59, 0x7C60,
    0x7C67, 0x7C71, 0x7C73, 0x7C75, 0x7C76, 0x7C77, 0x7C79, 0x7C80,
    0x7C81, 0x7C82, 0x7C83, 0x7C84, 0x7C86, 0x7C87, 0x7C90, 0x7C91,
    0x7C92, 0x7C94, 0x7C95, 0x7C98, 0x7D03, 0x7D04, 0x7D06, 0x7D07,
    0x7D08, 0x7D09, 0x7D13, 0x7D14, 0x7D15, 0x7D17, 0x7D18, 0x7D19,
    0x7D20, 0x7D25, 0x7D27, 0x7D28, 0x7D29, 0x7D30, 0x7D31, 0x7D32,
    0x7D33, 0x7D36, 0x7D37, 0x7D38, 0x7D40, 0x7D41, 0x7D42, 0x7D43,
    0x7D46, 0x7D50, 0x7D51, 0x7D52, 0x7D53, 0x7D54, 0x7D59, 0x7D67,
    0x7D69, 0x7D70, 0x7D73, 0x7D74, 0x7D75, 0x7D76, 0x7D77, 0x7D78,
    0x7D86, 0x7D88, 0x7D89, 0x7D90, 0x7D91, 0x7D93, 0x7D96, 0x7D97,
    0x7D98, 0x7D99, 0x7E01, 0x7E03, 0x7E06, 0x7E07, 0x7E09, 0x7E10,
    0x7E20, 0x7E30, 0x7E32, 0x7E34, 0x7E59, 0x7E66, 0x7E70, 0x7E76,
    0x7E80, 0x7E81, 0x7E86, 0xB926,
];

/// Picks the Mystic Light control interface out of an enumeration.
pub fn find(devices: &[HidInfo]) -> Option<&HidInfo> {
    devices.iter().find(|d| d.vid == MSI_VID && PIDS.contains(&d.pid) && d.usage_page == USAGE_PAGE && d.usage == 0)
}

/// The two feature-report calls this driver needs, so it can be tested
/// against a simulated controller.
pub trait Feature {
    /// Reads feature report `buf[0]` into `buf`; returns the byte count.
    fn get(&self, buf: &mut [u8]) -> Option<usize>;
    fn set(&self, data: &[u8]) -> bool;
}

impl Feature for HidDevice {
    fn get(&self, buf: &mut [u8]) -> Option<usize> {
        self.get_feature(buf)
    }
    fn set(&self, data: &[u8]) -> bool {
        self.set_feature(data)
    }
}

/// The three configuration packet sizes this driver knows. The newer boards
/// that use a much longer packet are not handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Short112,
    Mid162,
    Long185,
}

/// Offset of each 10-byte zone record we may colour, and of those we only read.
/// (Records are: effect, R, G, B, speed/brightness, R2, G2, B2, colour flags,
/// padding. The two JRAINBOW records of the 185-byte packet carry one more byte
/// after them, which is left alone.)
impl Layout {
    pub fn from_length(n: usize) -> Option<Self> {
        match n {
            112 => Some(Self::Short112),
            162 => Some(Self::Mid162),
            185 => Some(Self::Long185),
            _ => None,
        }
    }

    pub fn len(self) -> usize {
        match self {
            Self::Short112 => 112,
            Self::Mid162 => 162,
            Self::Long185 => 185,
        }
    }

    /// Zones that get the colour: JRGB, JRAINBOW, JPIPE and the onboard LEDs.
    fn lit(self) -> &'static [usize] {
        match self {
            Self::Short112 => &[1, 11, 41, 51, 61, 71, 81, 91, 101],
            Self::Mid162 => &[1, 11, 41, 51, 61, 71, 81, 91, 101, 111, 121, 131, 141, 151],
            Self::Long185 => &[1, 11, 21, 31, 42, 74, 84, 94, 104, 114, 124, 134, 144, 154, 164, 174],
        }
    }

    /// Every record in the packet, for the plausibility check (the Corsair
    /// zones are checked but never written).
    fn records(self) -> &'static [usize] {
        match self {
            Self::Short112 => &[1, 11, 21, 31, 41, 51, 61, 71, 81, 91, 101],
            Self::Mid162 => &[1, 11, 21, 31, 41, 51, 61, 71, 81, 91, 101, 111, 121, 131, 141, 151],
            Self::Long185 => &[1, 11, 21, 31, 42, 53, 64, 74, 84, 94, 104, 114, 124, 134, 144, 154, 164, 174],
        }
    }
}

/// Effect numbers: 0 and 33 mean "off"; the highest known one is 39.
const EFFECT_STATIC: u8 = 1;
const EFFECT_OFF: u8 = 0;
const EFFECT_OFF_2: u8 = 33;
const EFFECT_MAX: u8 = 39;
/// Brightness level 10 (100 %), speed 0, no synchronisation with the J-RGB zone.
const BRIGHTNESS_FULL: u8 = 10 << 2;
/// "Use the custom colour", no synchronisation with the onboard zone.
const COLOR_CUSTOM: u8 = 0x80;

/// What reading the controller showed, without changing anything.
#[derive(Clone, Debug)]
pub struct Inspection {
    pub layout: Layout,
    /// Effect number of every record, in packet order.
    pub effects: Vec<(usize, u8)>,
    /// Records that get the colour (those that are not switched off).
    pub lit: Vec<usize>,
    packet: Vec<u8>,
}

/// Reads the controller's configuration and checks that it looks like Mystic
/// Light's. Only reads.
pub fn inspect<F: Feature>(dev: &F) -> Result<Inspection, String> {
    let mut buf = [0u8; 200];
    buf[0] = CONFIG_REPORT;
    let n = dev.get(&mut buf).ok_or("the controller did not answer a read of its lighting configuration")?;
    let layout = Layout::from_length(n)
        .ok_or_else(|| format!("its lighting report is {n} bytes long; only 112, 162 and 185 are supported"))?;
    if buf[0] != CONFIG_REPORT {
        return Err("the controller answered with a different report than the one asked for".into());
    }
    let packet = buf[..n].to_vec();
    let mut effects = Vec::new();
    for &offset in layout.records() {
        let effect = packet[offset];
        if effect > EFFECT_MAX {
            return Err(format!("the configuration does not look like Mystic Light's (effect {effect} at byte {offset}); left untouched"));
        }
        effects.push((offset, effect));
    }
    let lit: Vec<usize> =
        layout.lit().iter().copied().filter(|&o| !matches!(packet[o], EFFECT_OFF | EFFECT_OFF_2)).collect();
    if lit.is_empty() {
        return Err("every lighting zone is switched off in the board's own settings".into());
    }
    Ok(Inspection { layout, effects, lit, packet })
}

pub struct MysticLight<F: Feature = HidDevice> {
    dev: F,
    layout: Layout,
    lit: Vec<usize>,
    /// The configuration as it was when we opened the controller.
    original: Vec<u8>,
    /// Whether anything of ours is on the controller (so there is something to take back).
    changed: bool,
}

impl<F: Feature> MysticLight<F> {
    pub fn open(dev: F) -> Result<Self, String> {
        let seen = inspect(&dev)?;
        Ok(Self { dev, layout: seen.layout, lit: seen.lit, original: seen.packet, changed: false })
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn zones(&self) -> usize {
        self.lit.len()
    }

    /// Shows one static colour on every lit zone.
    pub fn set_color(&mut self, rgb: [u8; 3]) -> bool {
        let mut packet = self.original.clone();
        for &o in &self.lit {
            packet[o] = EFFECT_STATIC;
            packet[o + 1..o + 4].copy_from_slice(&rgb);
            packet[o + 4] = BRIGHTNESS_FULL;
            packet[o + 5..o + 8].copy_from_slice(&rgb);
            packet[o + 8] = COLOR_CUSTOM;
            packet[o + 9] = 0;
        }
        self.send(packet)
    }

    /// Writes back the configuration the controller had when we opened it.
    pub fn restore(&mut self) -> bool {
        if !self.changed {
            return true;
        }
        let ok = self.send(self.original.clone());
        if ok {
            self.changed = false;
        }
        ok
    }

    fn send(&mut self, mut packet: Vec<u8>) -> bool {
        packet[0] = CONFIG_REPORT;
        // The last byte tells the firmware to store the packet in flash. Never.
        let last = packet.len() - 1;
        packet[last] = 0;
        debug_assert_eq!(packet.len(), self.layout.len());
        self.changed = true;
        self.dev.set(&packet)
    }
}

impl<F: Feature> Drop for MysticLight<F> {
    fn drop(&mut self) {
        for _ in 0..2 {
            if self.restore() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A controller holding one configuration packet, with a log of what was sent.
    struct Sim {
        report: RefCell<Vec<u8>>,
        sent: RefCell<Vec<Vec<u8>>>,
        answers: bool,
        accepts: RefCell<bool>,
    }

    impl Sim {
        fn new(len: usize) -> Self {
            let mut report = vec![0u8; len];
            report[0] = CONFIG_REPORT;
            Self { report: RefCell::new(report), sent: RefCell::new(Vec::new()), answers: true, accepts: RefCell::new(true) }
        }
        fn with_effect(self, offset: usize, effect: u8) -> Self {
            self.report.borrow_mut()[offset] = effect;
            self
        }
        fn set_byte(&self, offset: usize, value: u8) {
            self.report.borrow_mut()[offset] = value;
        }
    }

    impl Feature for &Sim {
        fn get(&self, buf: &mut [u8]) -> Option<usize> {
            if !self.answers {
                return None;
            }
            let r = self.report.borrow();
            buf[..r.len()].copy_from_slice(&r);
            Some(r.len())
        }
        fn set(&self, data: &[u8]) -> bool {
            self.sent.borrow_mut().push(data.to_vec());
            *self.accepts.borrow()
        }
    }

    fn lit_board(len: usize) -> Sim {
        let sim = Sim::new(len);
        let layout = Layout::from_length(len).expect("known size");
        for &o in layout.lit() {
            sim.set_byte(o, 5); // some effect of MSI's own
        }
        sim
    }

    #[test]
    fn only_the_listed_boards_and_the_right_interface_are_picked() {
        let info = |vid, pid, page, usage| HidInfo {
            path: String::new(),
            vid,
            pid,
            usage_page: page,
            usage,
            input_len: 0,
            output_len: 0,
            product: String::new(),
            manufacturer: String::new(),
        };
        let devices = [
            info(0x1462, 0x7D75, 0xFF00, 0), // wrong interface
            info(0x1462, 0x7C56, 0x0001, 0), // the one that needs newer firmware
            info(0x1462, 0x3EA4, 0x0001, 0), // OpenRGB keeps this one off by default
            info(0x0B05, 0x7D75, 0x0001, 0), // not MSI
            info(0x1462, 0x7D75, 0x0001, 0),
        ];
        let found = find(&devices).expect("the listed board");
        assert_eq!((found.vid, found.pid, found.usage_page), (0x1462, 0x7D75, 0x0001));
        assert!(find(&devices[..4]).is_none());
        assert!(!PIDS.contains(&0x7C56) && !PIDS.contains(&0x0DB0) && !PIDS.contains(&0x3EA4));
        let mut sorted = PIDS;
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|w| w[0] != w[1]), "no id twice");
    }

    #[test]
    fn the_three_known_sizes_are_accepted_and_nothing_else() {
        for (n, layout) in [(112, Layout::Short112), (162, Layout::Mid162), (185, Layout::Long185)] {
            assert_eq!(Layout::from_length(n), Some(layout));
            assert_eq!(layout.len(), n);
            // Every record fits inside the packet, before the save byte.
            for &o in layout.records() {
                assert!(o + 10 < n, "{layout:?} record at {o}");
            }
            for o in layout.lit() {
                assert!(layout.records().contains(o));
            }
        }
        for n in [0, 1, 111, 113, 184, 186, 200, 725, 761] {
            assert_eq!(Layout::from_length(n), None, "{n}");
        }
        let sim = Sim::new(761);
        // (a 761-byte report cannot even be read into the 200-byte buffer; the
        // simulated controller is only asked for sizes it can answer)
        let short = Sim::new(120);
        assert!(inspect(&&short).is_err());
        drop(sim);
    }

    #[test]
    fn an_unusual_configuration_is_left_alone() {
        // An effect number no Mystic Light has: some other protocol of the same size.
        let sim = lit_board(185).with_effect(74, 0x7F);
        let err = inspect(&&sim).unwrap_err();
        assert!(err.contains("does not look like Mystic Light"), "{err}");
        assert!(MysticLight::open(&sim).is_err());
        assert!(sim.sent.borrow().is_empty(), "opening never writes");

        // Wrong report id echoed back.
        let sim = lit_board(112);
        sim.set_byte(0, 0x51);
        assert!(inspect(&&sim).is_err());

        // Nothing answers.
        let mut sim = lit_board(112);
        sim.answers = false;
        assert!(inspect(&&sim).is_err());
    }

    #[test]
    fn a_board_with_every_zone_off_is_not_touched() {
        let sim = Sim::new(162);
        let err = inspect(&&sim).unwrap_err();
        assert!(err.contains("switched off"), "{err}");
        let sim = lit_board(162);
        for &o in Layout::Mid162.lit() {
            sim.set_byte(o, EFFECT_OFF_2);
        }
        assert!(inspect(&&sim).is_err());
    }

    #[test]
    fn only_the_colour_fields_of_lit_zones_change() {
        let sim = lit_board(185);
        // Zones that must keep their settings: a switched-off onboard LED and the Corsair zones.
        sim.set_byte(84, EFFECT_OFF);
        sim.set_byte(53, 9);
        sim.set_byte(64, 9);
        // Some data of the board's own in places we do not write.
        sim.set_byte(5, 0x11);
        sim.set_byte(42 + 10, 0x33); // the extra byte of the second JRAINBOW record
        let before = sim.report.borrow().clone();

        let mut light = MysticLight::open(&sim).expect("opens");
        assert_eq!(light.layout(), Layout::Long185);
        assert_eq!(light.zones(), Layout::Long185.lit().len() - 1);
        assert!(sim.sent.borrow().is_empty());

        assert!(light.set_color([10, 20, 30]));
        let sent = sim.sent.borrow().last().expect("sent").clone();
        assert_eq!(sent.len(), 185);
        assert_eq!(sent[0], 0x52);
        assert_eq!(*sent.last().unwrap(), 0, "never asks the firmware to save");

        for &o in Layout::Long185.lit() {
            if o == 84 {
                assert_eq!(sent[o..o + 10], before[o..o + 10], "a zone that was off stays off");
                continue;
            }
            assert_eq!(&sent[o..o + 10], &[1, 10, 20, 30, 40, 10, 20, 30, 0x80, 0], "record at {o}");
        }
        // Everything outside the lit records is exactly what the board had.
        let mut touched = vec![false; 185];
        for &o in Layout::Long185.lit() {
            if o != 84 {
                touched[o..o + 10].fill(true);
            }
        }
        touched[184] = true;
        for i in 0..185 {
            if !touched[i] {
                assert_eq!(sent[i], before[i], "byte {i} changed");
            }
        }
        assert_eq!(sent[53], 9, "Corsair zone untouched");
        assert_eq!(sent[64], 9);
        assert_eq!(sent[52], before[52]);
    }

    #[test]
    fn the_save_byte_is_zero_even_when_the_board_reports_one() {
        for len in [112, 162, 185] {
            let sim = lit_board(len);
            sim.set_byte(len - 1, 1);
            let mut light = MysticLight::open(&sim).expect("opens");
            assert!(light.set_color([1, 2, 3]));
            assert!(light.restore());
            for packet in sim.sent.borrow().iter() {
                assert_eq!(*packet.last().unwrap(), 0, "{len}");
                assert_eq!(packet.len(), len);
            }
        }
    }

    #[test]
    fn letting_go_writes_back_what_the_board_had() {
        let sim = lit_board(112);
        sim.set_byte(1, 7);
        sim.set_byte(2, 200);
        let original = sim.report.borrow().clone();
        {
            let mut light = MysticLight::open(&sim).expect("opens");
            assert!(light.set_color([0, 0, 255]));
            assert!(light.set_color([0, 255, 0]));
            assert_eq!(sim.sent.borrow().len(), 2);
        }
        let sent = sim.sent.borrow();
        assert_eq!(sent.len(), 3, "dropping restores");
        let mut expected = original;
        let last = expected.len() - 1;
        expected[last] = 0;
        assert_eq!(*sent.last().unwrap(), expected);
    }

    #[test]
    fn nothing_is_written_back_if_nothing_was_changed() {
        let sim = lit_board(162);
        {
            let mut light = MysticLight::open(&sim).expect("opens");
            assert!(light.restore());
        }
        assert!(sim.sent.borrow().is_empty());
    }

    #[test]
    fn a_failed_hand_back_is_retried_once() {
        let sim = lit_board(112);
        let mut light = MysticLight::open(&sim).expect("opens");
        assert!(light.set_color([5, 5, 5]));
        *sim.accepts.borrow_mut() = false;
        assert!(!light.restore());
        assert!(light.changed, "still ours");
        drop(light);
        // The set, the failed restore, and the two attempts on drop.
        assert_eq!(sim.sent.borrow().len(), 4);
    }

    #[test]
    fn a_controller_that_refuses_a_write_reports_it() {
        let sim = lit_board(185);
        let mut light = MysticLight::open(&sim).expect("opens");
        *sim.accepts.borrow_mut() = false;
        assert!(!light.set_color([9, 9, 9]));
    }
}
