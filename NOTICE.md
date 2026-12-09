# Notices

**Computer Fan Universal Controller (CFUC)**
Copyright (C) 2026 f0rsieXD

CFUC is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.

CFUC is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License (the [`LICENSE`](LICENSE) file) for more details.

This file explains what else is in the box, what CFUC depends on but does not ship, and the legal housekeeping around the project. It is a plain-language summary written by the project's maintainer, not legal advice.

## 1. Use at your own risk

CFUC reads and writes hardware registers through a kernel driver and changes fan speeds and lighting. Wrong settings, bugs, or incompatible hardware can cause overheating, unstable behaviour, data loss or hardware damage. The software is provided **"as is", with no warranty of any kind** (GPL-3.0, sections 15 and 16). The authors and contributors are not liable for any damage.

- Do not rely on CFUC as the only protection of your hardware. Keep your motherboard's own temperature protections enabled.
- CFUC's safety rules (minimum speeds, full speed near thermal limits, hand-back on exit) reduce risk but cannot cover every system.
- Changing fan or lighting control may affect warranty terms set by your hardware vendor. Check them if that matters to you.
- **Games with anti-cheat.** Anti-cheat software (Riot Vanguard, Easy Anti-Cheat, BattlEye, FACEIT and others) may object to programs that use hardware drivers, and the vendors do not publish their rules. CFUC cannot guarantee that any anti-cheat will accept it or the PawnIO driver, and no one affiliated with the project can promise that your game account will not be affected. The project's advice is to close CFUC before you play games with anti-cheat, above all kernel anti-cheats and anti-cheats that constantly check your running programs. CFUC also steps aside when it detects an anti-cheat, but that reduces the risk; it does not remove it. You use CFUC in games at your own risk and must follow the rules of every game, service and tournament you take part in. CFUC contains no feature to hide itself from, or evade, any anti-cheat, and contributions adding one will not be accepted. See the README, "Anti-cheat compatibility".
- CFUC can stop other vendors' background services and programs (for example Armoury Crate, Aura Sync, iCUE) so that they stop competing for the same hardware. It does this only for the entries you switch on, and starts the services again when it exits. That is your decision for your own PC.

## 2. Third-party components that ship with CFUC

### Rust libraries

The executable contains 90 Rust crates (egui/eframe for the interface, winit and glutin for the window, tray-icon, serde and others). Every one is under a permissive license (MIT, Apache-2.0, BSD, Zlib, ISC, Unlicense, BSL-1.0, SIL OFL 1.1, Ubuntu Font Licence 1.0 or combinations of these). Their names, versions and complete license texts are in [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

The default fonts compiled in by egui are covered by the SIL Open Font License 1.1 and the Ubuntu Font Licence 1.0, whose texts are in the same file.

### PawnIO modules

Three signed binary modules for the PawnIO driver are embedded in the executable: `LpcIO.bin`, `AMDFamily17.bin` and `SmbusPIIX4.bin` (release 0.2.11 of PawnIO.Modules). They are licensed under the **GNU Lesser General Public License, version 2.1 or later**. The license text is `assets/pawnio/COPYING`; their provenance, checksums and the location of their complete source code are in [`assets/pawnio/README.md`](assets/pawnio/README.md). Source: <https://github.com/namazso/PawnIO.Modules>.

### AMD ADLX interface declarations

`src/hw/amdgpu.rs` declares, in Rust, the layout of the COM-style interfaces of AMD's ADLX library so that CFUC can call the user's own AMD driver. The declarations (names, order and argument types of the interface methods) follow the headers of the ADLX SDK, <https://github.com/GPUOpen-LibrariesAndSDKs/ADLX>, which AMD publishes under the MIT License. No SDK source file is copied into CFUC. The SDK's notice, which applies to those declarations:

> Copyright Advanced Micro Devices, Inc. All rights reserved.
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The ADLX library itself (`amdadlx64.dll`) is part of AMD's graphics driver and is not distributed with CFUC.

### Logo

The CFUC logo in `assets/logo` was drawn for this project (it is generated by `tools/make-logo.ps1`). It is part of the project and is covered by the same license as the code.

## 3. Software CFUC uses but does not distribute

- **PawnIO driver** (<https://pawnio.eu>, by namazso): a signed kernel driver, installed separately by the user (for example `winget install namazso.PawnIO`). It is proprietary freeware and is **not** included in CFUC or its installer. Its use is subject to its own terms.
- **NVIDIA driver (`nvml.dll`, `nvapi64.dll`)**: CFUC loads the management library that comes with the user's NVIDIA graphics driver to read GPU sensors and set fan speeds, and, only if the user switches on MSI graphics-card lighting, NVIDIA's NvAPI library to reach the card's lighting chip over I2C. Neither is bundled.
- **AMD driver (`amdadlx64.dll`)**: CFUC loads ADLX, the library that comes with the user's AMD Radeon graphics driver, to read GPU sensors and set fan curves. It is not bundled. The interface declarations in `src/hw/amdgpu.rs` follow AMD's ADLX SDK headers (see section 2); no SDK source file is included in CFUC. `tools/check-adlx.ps1` compares those declarations with the SDK headers when you point it at a copy of them.
- **AMD driver, legacy library (`atiadlxx.dll`)**: only if the user switches on MSI graphics-card lighting, CFUC loads AMD Display Library (ADL), also part of the user's Radeon graphics driver and not bundled, for its I2C call (`src/hw/adl_i2c.rs`). ADL's function names and structure layouts are taken from the way OpenRGB (GPL-2.0-or-later, see the table below) calls it; no AMD source file is included in CFUC.
- **Windows**: CFUC uses Windows APIs and, if present, the Windows system fonts (Segoe UI, Segoe Fluent Icons) from the user's own installation. No Microsoft fonts are bundled.

## 4. Acknowledgements and provenance

CFUC is an independent implementation written in Rust. It does not include or link code from the projects below. The hardware it controls has no public documentation, so register addresses, chip identifiers and packet layouts were taken from these projects' published source code, and the maintainer credits them gratefully:

| Project | License | What CFUC learned from it |
| --- | --- | --- |
| [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) | MPL-2.0 | Super I/O detection, Nuvoton NCT679x fan and temperature registers, ITE IT87xx fan, output and temperature registers (the order of the control writes included), AMD SMN temperature access, the PawnIO call conventions |
| [Linux `it87` hardware-monitoring driver](https://github.com/frankcrawford/it87) (the out-of-tree version by Frank Crawford, from the Linux kernel driver) | GPL-2.0-or-later | The register layout of the ITE chips' own fan curve ("Smart Guardian"): the per-fan block (temperature thresholds, start PWM, slope, hysteresis), the control registers and their temperature-input bits (`src/hw/itecurve.rs`, `src/hw/ite87.rs`) |
| [AMD ADLX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/ADLX) | MIT | The ADLX interface layout and call sequences used for Radeon sensors and fan curves |
| [OpenRGB](https://openrgb.org/) | GPL-2.0-or-later | ASUS Aura USB controller protocol, Kingston FURY memory lighting protocol, MSI Mystic Light motherboard USB report layouts and the list of board product ids, the MSI graphics-card lighting register layout over I2C and the list of supported cards (PCI and subsystem ids, `src/hw/mystic_gpu_cards.rs`), the layout of the NvAPI I2C call, and the layout of AMD's ADL I2C call and adapter-information structures (`src/hw/adl_i2c.rs`) |
| [Linux kernel `nct6775` driver](https://github.com/torvalds/linux/blob/master/drivers/hwmon/nct6775-core.c) | GPL-2.0-or-later | The register layout of the Nuvoton chip's own fan curve (SmartFan IV: temperature input, mode, four points, critical temperature), the numbering of the chip's temperature inputs and where each input's reading is kept |
| [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules) | LGPL-2.1-or-later | The embedded modules and the function interface of each |
| Linux kernel `i2c-piix4` (through PawnIO's SMBus module) | GPL-2.0 | SMBus controller behaviour |

Because some of this knowledge comes from GPL-licensed projects, CFUC is released under GPL-3.0-or-later, which is compatible with them. If you believe an attribution is missing or wrong, please open an issue.

## 5. Trademarks

All product names, logos and brands mentioned in CFUC and its documentation are the property of their respective owners. This includes, without limitation: ASUS, ROG, Armoury Crate, Aura and Aura Sync (ASUSTeK Computer Inc.); NVIDIA, GeForce and RTX (NVIDIA Corporation); AMD, Ryzen, Radeon and ADLX (Advanced Micro Devices, Inc.); Intel; Windows (Microsoft Corporation); Kingston and FURY (Kingston Technology Company); Nuvoton; ITE; Corsair and iCUE (Corsair); NZXT and CAM (NZXT); MSI, MSI Center and Afterburner (Micro-Star International); Gigabyte; SignalRGB; OpenRGB; FanControl; Argus Monitor; SpeedFan; Riot Games, Riot Vanguard, VALORANT and League of Legends (Riot Games, Inc.); Easy Anti-Cheat, Epic Games and Fortnite (Epic Games, Inc.); BattlEye (BattlEye Innovations e.K.); FACEIT (FACEIT Ltd); EA and EA anti-cheat (Electronic Arts Inc.).

CFUC is **not affiliated with, endorsed by or sponsored by** any of them. Their names are used only to identify compatible hardware or software, which is what the lists in the application and the documentation are for.

"CFUC" and "Computer Fan Universal Controller" are not registered trademarks.
