# Computer Fan Universal Controller (CFUC)

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
![Platform: Windows 10/11](https://img.shields.io/badge/platform-Windows%2010%2F11-0078d4.svg)
[![Latest release](https://img.shields.io/github/v/release/f0rsieXD/CFUC)](https://github.com/f0rsieXD/CFUC/releases/latest)

**Free, open-source fan control and RGB lighting for Windows.** One small program that reads your temperatures, runs your motherboard and graphics-card fans from smooth temperature curves, and draws its own lighting effects. No account, no telemetry, no network access.

![CFUC dashboard](docs/screenshots/dashboard.png)

> **Early release.** CFUC is new and has been verified on one machine so far (see [Hardware support](#hardware-support)). It works on much more hardware in theory, but it controls real hardware, so please read [Safety](#safety) and help by [reporting what works on your PC](https://github.com/f0rsieXD/CFUC/issues/new/choose).

> [!WARNING]
> **Playing a game with anti-cheat? Close CFUC first.** For your safety, do not use CFUC and do not leave it running while you play games with anti-cheat, above all **kernel anti-cheats** (Riot Vanguard, FACEIT, Easy Anti-Cheat, BattlEye and similar) and any anti-cheat that **constantly checks your running apps and processes**. Quit CFUC from the tray icon before you start the game (closing the window only hides it); your fans then go back to the BIOS. CFUC pauses itself when it detects an anti-cheat, but that is only a safety net and guarantees nothing. Details: [Anti-cheat compatibility](#anti-cheat-compatibility).

## Features

| | |
| --- | --- |
| **Fans** | Per fan: *Automatic* (BIOS or graphics card), *Fixed speed* or *Curve*. A draggable curve editor, several temperature sensors per fan (the hottest wins), hysteresis, smoothing and speed-up / slow-down limits. |
| **Curve optimizer** | Silent / Balanced / Performance, for one fan or all of them. It uses each fan's *measured* speed range so airflow rises evenly, and reaches full speed a safe margin below the CPU's or GPU's limit. |
| **Fan detection** | A 45-second sweep runs every motherboard fan from 100 % to 20 % to find which headers have a fan and how each one responds. |
| **Categories** | Fans are sorted into CPU cooler, AIO pump, radiator, graphics card, front, rear, top, bottom and case. CFUC guesses from the hardware; **Identify** spins one fan up so you can place the rest. |
| **Lighting** | Static, gradient, wave, breathing, color cycle, comet and temperature-driven effects, with editable palettes, brightness, speed and per-zone LED counts. |
| **Takes control** | Detects other fan and lighting software (Armoury Crate, Aura Sync, iCUE, SignalRGB, OpenRGB, FanControl and more), stops it, keeps it stopped, and hands everything back when CFUC exits. |
| **Steps aside for anti-cheat** | As a safety net, notices Riot Vanguard, Easy Anti-Cheat, BattlEye and FACEIT, hands the fans back and stops using the PawnIO driver while they run. It never tries to hide, and the advice is still to **close CFUC before such games**. See [Anti-cheat compatibility](#anti-cheat-compatibility). |
| **Start with Windows** | A scheduled task starts CFUC elevated at sign-in without a permission prompt, hidden in the tray. |
| **Light on resources** | Measured on a 24-thread Ryzen 9 7900X: hidden in the tray about 30 MB of memory and about 1 % of one CPU core; with the window open about 105 MB and 1-2 % of one core. |
| **About page** | Version, license, links to this repository and a "Copy system info" button for bug reports. |

![Dragging a fan-curve point, then applying the Silent, Performance and Balanced presets](docs/media/cfuc-curve-editor.gif)
![Lighting](docs/screenshots/lighting.png)

## Download and install

1. Open the [**Releases**](https://github.com/f0rsieXD/CFUC/releases) page and download **`CFUC-Setup-<version>.exe`**. (There is also a `portable.zip` with the program and no installer.)
2. *Optional but recommended:* check the download. In PowerShell run `Get-FileHash .\CFUC-Setup-0.1.0.exe -Algorithm SHA256` and compare the result with `SHA256SUMS.txt` on the release page.
3. Run the installer. **Windows SmartScreen may say "unknown publisher"**: CFUC is not code-signed yet (see [the note on antivirus warnings](#antivirus-and-smartscreen-warnings)). Choose *More info -> Run anyway*.
4. For motherboard fans and the CPU temperature CFUC needs the free **[PawnIO](https://pawnio.eu) driver**. It is separate software and is not bundled. The last page of the installer offers to install it for you with `winget`; you can also run `winget install namazso.PawnIO` yourself.
5. Start CFUC. On first start the Dashboard walks you through three steps:
   1. **Take control from other software** (stops Armoury Crate's fan and lighting services and similar; they start again when CFUC exits),
   2. **Detect and measure your fans**,
   3. **Apply optimized curves** (Silent, Balanced or Performance).

   Until you finish them CFUC only watches and changes nothing.

To uninstall, use *Settings -> Apps -> Computer Fan Universal Controller*. The uninstaller hands your fans back, removes the startup entry and asks whether to delete your settings.

**Requirements:** Windows 10 or 11 (64-bit), administrator rights (CFUC asks once, at start), the PawnIO driver for motherboard fans and the CPU temperature.

## Hardware support

*Supported* means the project contains a driver for it. *Verified* means it has been run against real hardware by the project. Everything else is the same code path on a different chip and may or may not work: **please report your results.**

| Hardware | Status |
| --- | --- |
| Nuvoton **NCT6799D** Super I/O (many ASUS, ASRock and MSI AM5 boards) | Supported, **verified** on an ASUS ROG STRIX B650E-E |
| Nuvoton NCT6791D, 6792D, 6793D, 6795D, 6796D, 6796D-R, 6797D, 6798D | Supported with the same register map, **not verified**; shown as "untested model" |
| ITE IT86xx / IT87xx (many Gigabyte boards), Fintek, other Nuvoton families | Detected and named, but fans are **not** controlled |
| **NVIDIA** graphics cards | Supported through the driver's NVML interface, **verified** on an RTX 3080 |
| AMD and Intel graphics cards | Not supported |
| **AMD Ryzen** CPU temperature (family 17h and newer) | Supported, **verified** on a Ryzen 9 7900X |
| Intel CPU temperature | Not supported |
| **ASUS Aura** USB motherboard controller (onboard LEDs, 12 V RGB and ARGB headers) | Supported. Implemented from OpenRGB's published protocol; the controller accepts the commands on the author's board. Reports from other boards are very welcome. |
| Kingston FURY DDR5 RGB memory | A driver is included but has **never run on real modules** (the author's memory is the non-RGB kit). Marked experimental. |
| USB fan hubs, AIO controllers, keyboards, mice, other RGB devices | Listed by the scan, no drivers yet |

The Devices page shows exactly what CFUC found on your PC and why something is not controllable.

## Safety

CFUC writes to hardware registers, so it is built to fail safe:

- Fans you leave on **Automatic** are never touched.
- CPU cooler and pump fans can never be stopped and have a minimum speed.
- If a temperature sensor a curve depends on stops answering, that fan goes to full speed.
- Near the CPU's thermal limit every controlled motherboard fan goes to full speed; likewise the graphics card's fans near its limit.
- On exit, on *Quit* from the tray, on `CFUC.exe --quit` and after a crash, every fan is handed back to the BIOS or the graphics card.
- If CFUC is force-closed (Task Manager) it cannot hand fans back at that moment: they keep their last speed. CFUC keeps a small record of what it changed and restores the original settings first thing on its next start. Restarting the PC also resets them.

**Disclaimer.** CFUC comes with **no warranty** (GPL-3.0, sections 15 and 16). Wrong settings or unsupported hardware can cause overheating or hardware damage. Use it at your own risk, keep your motherboard's own temperature protections enabled, and do not rely on CFUC as the only protection of your PC. See [NOTICE.md](NOTICE.md).

## Anti-cheat compatibility

**Short version:** **close CFUC before you play games with anti-cheat** (quit it from the tray icon). Nobody can promise that an anti-cheat will accept a program that talks to hardware drivers, and the anti-cheat vendors do not publish their rules. CFUC therefore does not try to be clever about it. It does not hide, disguise or evade anything. As a safety net, when it sees an anti-cheat running it steps aside, but that net can fail (see below), so quitting CFUC yourself is the safe choice. The same advice is shown at the top of CFUC's Dashboard.

![CFUC paused while an anti-cheat runs](docs/screenshots/paused.png)
![Anti-cheat settings](docs/screenshots/settings.png)

**What CFUC does**

- It watches (once a second, by program and service name only, all locally) for Riot Vanguard (`vgc`; VALORANT and League of Legends), Easy Anti-Cheat, BattlEye, FACEIT's anti-cheat and EA's anti-cheat service. You can add any other program name in *Settings -> Anti-cheat compatibility*.
- When one is running, CFUC **hands every fan back** to the BIOS or the graphics card, **closes every connection it has to the PawnIO driver** and stops reading or writing hardware. Only the graphics card's temperature and fan speed are still read, through NVIDIA's own NVML library, which is read-only.
- About 10 seconds after the anti-cheat is gone it takes control again. If CFUC itself starts while an anti-cheat is already running, it starts paused and never opens the driver.
- You can pause by hand at any time (*Pause now* in Settings, or *Pause / resume for gaming* in the tray menu). Pausing is on by default and can be switched off.
- CFUC never touches game processes or memory, and it does not inject anything into any program.

**What CFUC cannot do**

- **The PawnIO driver itself stays loaded.** PawnIO is a Plug and Play driver that Windows keeps loaded whether or not any program uses it (Windows refuses to stop it, error 1052). So an anti-cheat that objects to PawnIO being *present* will object whether CFUC is running, paused or closed; the only remedy is to uninstall PawnIO (`winget uninstall namazso.PawnIO`), after which no program, CFUC included, can control motherboard fans. Pausing removes CFUC's activity and open connections, not the driver.
- **A race is possible.** CFUC checks once a second; with a test program it paused within 1.6 to 3.6 seconds (the test's own polling included). A game that checks at the very instant it launches might find CFUC still running. For the strictest safety, press *Pause now* (or quit CFUC) **before** you start a protected game.
- **The lists are best-effort.** Anti-cheat programs are renamed and added over time. If one is missed, add its program name in Settings and please [open an issue](https://github.com/f0rsieXD/CFUC/issues/new/choose).

**What is known** (as of December 2026)

- FACEIT's anti-cheat blocks some drivers and its [list of forbidden drivers](https://support.faceit.com/hc/en-us/articles/360014237259--Forbidden-driver-error-message-and-blocked-drivers) names `PawnIO.sys` and asks players to update PawnIO. PawnIO releases before **2.1.0** were signed with a certificate that cheat software also used; according to PawnIO's author, 2.1.0 and later carry a new signature ([discussion](https://github.com/namazso/PawnIO.Setup/issues/1); this is the author's statement, not something CFUC has verified). CFUC shows a warning and the installer offers an update when your PawnIO is older than 2.1.0.
- I found no published statement that Riot Vanguard, Easy Anti-Cheat or BattlEye block PawnIO, and no report of anyone being banned for running fan-control software. That is the *absence of evidence*, not a guarantee: Vanguard and BattlEye are known to block drivers with known vulnerabilities, and every vendor can change its rules without notice. The usual consequence of a blocked driver is that the game refuses to start or kicks you, but that is not guaranteed either.
- **CFUC has not been tested against any real anti-cheat.** Its pause and resume were tested with a stand-in program, not with Vanguard, EAC, BattlEye or FACEIT themselves.

**Recommendations**

1. **Quit CFUC (tray icon, *Quit*) before you start a game with anti-cheat**, above all kernel anti-cheats and anti-cheats that constantly check your running programs, and start it again afterwards. Quitting hands your fans back to the BIOS. If you do keep CFUC running, press *Pause now* first.
2. If you play such games, leave **Start with Windows off**, so that CFUC is not already running when your anti-cheat starts, which can happen at boot.
3. Keep PawnIO at 2.1.0 or newer.
4. Follow your game's own rules: if a game or tournament forbids third-party hardware-control software, quit CFUC (and uninstall PawnIO if the rules require it).

## Privacy

CFUC collects nothing and makes **no network connections** (checked: no TCP or UDP endpoints while running, and none of its 90 Rust dependencies is a networking library). Settings stay in `%APPDATA%\CFUC`. The anti-cheat check only looks at program and service names on your own PC; nothing is recorded or sent. Details: [PRIVACY.md](PRIVACY.md).

## Antivirus and SmartScreen warnings

CFUC is not code-signed yet, so SmartScreen may warn about an unknown publisher. In addition, CFUC uses a kernel driver (PawnIO) to reach hardware registers and can stop other vendors' services and programs. Some security products are suspicious of programs that do either. This is a known side effect of that kind of software, not a sign of malware, but you do not have to take anyone's word for it: the whole source is in this repository, and you can [build it yourself](#building-from-source) and compare. Download CFUC only from this repository's Releases page.

## Command line

```
CFUC.exe                    start (a second launch brings the running copy to the front)
CFUC.exe --minimized        start hidden in the tray
CFUC.exe --quit             ask the running copy to exit cleanly (fans handed back)
CFUC.exe --enable-autostart / --disable-autostart
                            switch the "Start with Windows" entry on or off
```

`cfuc-diag.exe` (installed next to the program) is a console tool for checking hardware without the interface. It never touches your saved settings. Run it from an administrator prompt.

```
cfuc-diag scan                     full hardware report (read-only)
cfuc-diag watch [seconds]          raw readings once a second
cfuc-diag engine [seconds]         run the engine without controlling anything
cfuc-diag fan <id> <duty> [secs]   hold one fan at a duty, then hand it back
cfuc-diag calibrate                run the fan detection sweep
cfuc-diag recommend [profile]      sweep, then run the optimized curves for 20 s
cfuc-diag light <effect> [secs]    run a lighting effect
cfuc-diag conflicts                list other fan / RGB software
cfuc-diag reset-header <n> <mode>  put a header back into a BIOS mode by hand (e.g. 1 0x40)
```

Fan ids are `mb:0` to `mb:6` for motherboard headers and `gpu0:0`, `gpu0:1` for graphics-card fans.

## Building from source

You need only Rust with the GNU toolchain (no Visual Studio):

```
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo build --release
cargo test
```

The program is `target\release\cfuc.exe`. To build the installer too, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run `tools\build-installer.ps1`; it writes the installer, a portable zip and SHA-256 checksums to `dist\installer`.

**Do not run `cargo update` blindly.** `Cargo.toml` pins `parking_lot`, `parking_lot_core`, `libloading` and `arboard`, and replaces `webbrowser` with a small local crate. Newer releases of those generate their own Windows import libraries at build time ("raw-dylib"), which the self-contained GNU toolchain cannot do: the symptom is either a build error mentioning `dlltool` or an executable that crashes before `main`. The MSVC toolchain does not have this limitation.

Debug builds accept a few environment variables for automated checks: `CFUC_PAGE` (page to open), `CFUC_EXIT_AFTER`, `CFUC_CLOSE_AFTER` and `CFUC_TRAY_QUIT_AFTER` (seconds).

### Project layout

```
src/main.rs         entry point: single instance, window / tray life cycle
src/engine.rs       control loop: sensors, curves, safety, fan detection, crash record
src/curve.rs        curve evaluation, response shaping, the optimizer
src/lighting.rs     lighting worker threads;  src/rgb.rs  effect renderer
src/takeover.rs     other fan / RGB software: detect, stop, restore
src/anticheat.rs    detects running anti-cheat software so the engine can step aside
src/autostart.rs    Task Scheduler entry;  src/shell.rs  tray icon, show / quit requests
src/config.rs       settings file (%APPDATA%\CFUC\config.json)
src/hw/             PawnIO bridge, Super I/O, NVML, CPU, HID, Aura, SMBus
src/ui/             theme, widgets, pages (Dashboard, Cooling, Lighting, Devices, Settings, About)
assets/pawnio/      signed PawnIO modules (LpcIO, AMDFamily17, SmbusPIIX4) and their provenance
assets/logo/        the logo (SVG, PNG, ICO, raw icon pixels);  tools/make-logo.ps1 regenerates it
installer/          Inno Setup script;  tools/  build and licensing scripts
vendor/webbrowser/  stand-in for the webbrowser crate
```

## Contributing

Bug reports, hardware reports, documentation fixes and code are all welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). The most useful thing you can do right now is **tell us what works on your hardware** (use *About -> Copy system info*). Security problems: see [SECURITY.md](SECURITY.md).

## License and credits

CFUC is free software under the **GNU General Public License, version 3 or later** ([LICENSE](LICENSE)). Copyright (C) 2026 f0rsieXD.

It bundles third-party components under their own licenses ([THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), [NOTICE.md](NOTICE.md)) and would not exist without [PawnIO](https://pawnio.eu), [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) and [OpenRGB](https://openrgb.org/), whose published work on hardware protocols made it possible. Product names are trademarks of their owners; CFUC is not affiliated with them.
