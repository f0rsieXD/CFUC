// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! ASUS Aura USB motherboard controller: onboard LEDs, 12 V RGB headers and
//! the addressable (ARGB) headers, driven in direct mode.

use super::hid::{HidDevice, HidInfo};

pub const ASUS_VID: u16 = 0x0B05;
/// Product ids of the motherboard controller generations.
pub const MAINBOARD_PIDS: [u16; 5] = [0x18F3, 0x1939, 0x19AF, 0x1AA6, 0x1BED];
const AURA_USAGE_PAGE: u16 = 0xFF72;

const REPORT_ID: u8 = 0xEC;
const REQUEST_FIRMWARE: u8 = 0x82;
const REQUEST_CONFIG: u8 = 0xB0;
const REPLY_FIRMWARE: u8 = 0x02;
const REPLY_CONFIG: u8 = 0x30;
const CMD_EFFECT: u8 = 0x35;
const CMD_DIRECT: u8 = 0x40;
const DIRECT_APPLY: u8 = 0x80;
const MODE_DIRECT: u8 = 0xFF;
const LEDS_PER_PACKET: usize = 20;
pub const ARGB_MAX_LEDS: usize = 120;
const PACKET: usize = 65;

#[derive(Clone, Debug)]
pub struct AuraZone {
    pub name: String,
    /// Fixed zones have a known LED count; ARGB headers are user sized.
    pub fixed_leds: Option<usize>,
    effect_channel: u8,
    direct_channel: u8,
}

pub struct AuraUsb {
    dev: HidDevice,
    pub firmware: String,
    pub zones: Vec<AuraZone>,
    pub config: [u8; 60],
    direct: bool,
}

/// Picks the Aura control interface out of an enumeration.
pub fn find(devices: &[HidInfo]) -> Option<&HidInfo> {
    let ours = |d: &&HidInfo| d.vid == ASUS_VID && MAINBOARD_PIDS.contains(&d.pid);
    devices
        .iter()
        .filter(ours)
        .find(|d| d.usage_page == AURA_USAGE_PAGE)
        .or_else(|| devices.iter().filter(ours).find(|d| d.output_len as usize == PACKET))
}

impl AuraUsb {
    pub fn open(info: &HidInfo) -> Result<Self, String> {
        if info.output_len as usize != PACKET {
            return Err(format!("unexpected report size {}", info.output_len));
        }
        let dev = HidDevice::open(info)?;
        let fw = Self::request(&dev, REQUEST_FIRMWARE, REPLY_FIRMWARE)
            .ok_or("the controller did not report its firmware version")?;
        let firmware: String =
            fw[2..18].iter().take_while(|&&b| b != 0).map(|&b| b as char).filter(|c| c.is_ascii_graphic()).collect();
        let cfg = Self::request(&dev, REQUEST_CONFIG, REPLY_CONFIG)
            .ok_or("the controller did not report its configuration table")?;
        let mut config = [0u8; 60];
        config.copy_from_slice(&cfg[4..64]);

        let total_leds = config[0x1B] as usize;
        let mut rgb_headers = config[0x1D] as usize;
        let argb_headers = (config[0x02] as usize).min(8);
        if total_leds < rgb_headers {
            rgb_headers = 0;
        }

        let mut zones = Vec::new();
        // One firmware family numbers its ARGB effect channels from zero.
        let argb_from_zero = firmware.starts_with("AULA3-AR32");
        let mut effect_channel = 0u8;
        if total_leds > 0 {
            let name = if rgb_headers > 0 {
                format!("Motherboard LEDs + {rgb_headers} RGB header{}", if rgb_headers == 1 { "" } else { "s" })
            } else {
                "Motherboard LEDs".to_string()
            };
            zones.push(AuraZone {
                name,
                fixed_leds: Some(total_leds.min(ARGB_MAX_LEDS)),
                effect_channel: if argb_from_zero { argb_headers as u8 } else { effect_channel },
                direct_channel: 0x04,
            });
            if !argb_from_zero {
                effect_channel += 1;
            }
        }
        for i in 0..argb_headers {
            zones.push(AuraZone {
                name: format!("ARGB header {}", i + 1),
                fixed_leds: None,
                effect_channel,
                direct_channel: i as u8,
            });
            effect_channel += 1;
        }

        let me = Self { dev, firmware, zones, config, direct: false };
        // Put the ARGB headers into plain (generation 1) addressing so that
        // a fixed LED count can be driven directly.
        me.send(&[REPORT_ID, 0x52, 0x53, 0x00, 0x01]);
        Ok(me)
    }

    fn request(dev: &HidDevice, command: u8, reply: u8) -> Option<[u8; PACKET]> {
        if !dev.write(&[REPORT_ID, command]) {
            return None;
        }
        // Skip unrelated reports that may already be queued.
        for _ in 0..4 {
            let mut buf = [0u8; PACKET];
            dev.read(&mut buf, 300)?;
            if buf[0] == REPORT_ID && buf[1] == reply {
                return Some(buf);
            }
        }
        None
    }

    fn send(&self, data: &[u8]) -> bool {
        self.dev.write(data)
    }

    /// Switches every zone to direct mode (colors come from us, not from the
    /// controller's built-in effects).
    pub fn enter_direct(&mut self) -> bool {
        let mut ok = true;
        for z in &self.zones {
            ok &= self.send(&[REPORT_ID, CMD_EFFECT, z.effect_channel, 0x00, 0x00, MODE_DIRECT]);
        }
        self.direct = ok;
        ok
    }

    /// Forces the next frame to re-enter direct mode, used when another
    /// program may have changed the controller's mode behind our back.
    pub fn invalidate(&mut self) {
        self.direct = false;
    }

    /// Writes one frame for a zone.
    pub fn set_zone(&mut self, zone: usize, colors: &[[u8; 3]]) -> bool {
        if !self.direct && !self.enter_direct() {
            return false;
        }
        let Some(z) = self.zones.get(zone) else { return false };
        let count = colors.len().min(z.fixed_leds.unwrap_or(ARGB_MAX_LEDS));
        if count == 0 {
            return true;
        }
        let mut offset = 0usize;
        while offset < count {
            let n = (count - offset).min(LEDS_PER_PACKET);
            let last = offset + n >= count;
            let mut buf = [0u8; PACKET];
            buf[0] = REPORT_ID;
            buf[1] = CMD_DIRECT;
            buf[2] = z.direct_channel | if last { DIRECT_APPLY } else { 0 };
            buf[3] = offset as u8;
            buf[4] = n as u8;
            for (i, c) in colors[offset..offset + n].iter().enumerate() {
                buf[5 + i * 3..8 + i * 3].copy_from_slice(c);
            }
            if !self.send(&buf) {
                self.direct = false;
                return false;
            }
            offset += n;
        }
        true
    }
}
