# Changelog

All notable changes to CFUC are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [0.1.1] - 2026-12-09

AMD graphics card support. It is new and **unverified on real hardware**; see the README section "AMD graphics cards".

### Added
- **AMD Radeon graphics cards.** CFUC now finds Radeon cards through AMD's ADLX interface (installed with the Radeon driver) and shows their temperature, hotspot temperature, load, power and fan speed next to NVIDIA cards. A card's fan can be put on Automatic, a fixed speed or a temperature curve like any other fan. Because current Radeon drivers only accept fan curves, a fixed speed is a flat curve with a safety ramp to full speed at the hot end; Zero-RPM mode is switched off while CFUC holds the fan, and the original curve and Zero-RPM setting are put back afterwards (and recorded in `fan-restore-amd.json` in case CFUC is killed). The processor's integrated graphics are listed but have no fan to control.
- `cfuc-diag gpu` prints everything the NVIDIA and AMD drivers report about each card (read-only), for bug reports.
- `tools/check-adlx.ps1` compares the ADLX interface declarations with AMD's SDK headers.
- When a graphics driver refuses a fan speed, the reason is now shown on the fan's tile and in the copied system information, instead of the fan silently staying where it was.
- A README section, "AMD graphics cards", describing what CFUC tries on a Radeon card, what can stop it, and how to report results.

### Changed
- Graphics cards of every make are handled by one shared layer; the NVIDIA code path is unchanged. With more than one graphics card, temperature tiles are named after the card instead of "GPU 1", "GPU 2", and when a discrete card is present the processor's integrated graphics are kept off the dashboard (they stay available as a curve input and no longer count toward the graphics card's full-speed safety rule).
- A graphics card whose driver offers no fan control is never written to.
- The "no NVIDIA driver found (nvml.dll missing)" note is no longer shown when an AMD card was found; if no graphics driver is found at all, one note says so.

### Known limitations
- AMD support has **not been run on a real Radeon card yet**. It was written from AMD's public SDK and tested against a simulated driver. Reports are welcome.
- Drivers that predate ADLX are not covered.

## [0.1.0] - 2026-12-09

First public release.

### Added
- Fan control for Nuvoton NCT679x motherboard fan headers and NVIDIA graphics-card fans: automatic, fixed speed or temperature curve, with hysteresis, smoothing and speed-ramp limits.
- Curve editor with draggable points, several temperature sensors per fan, and a Silent / Balanced / Performance optimizer that uses each fan's measured speed range.
- Fan detection sweep, automatic fan naming and categories, and "Identify" to find a fan in the case.
- RGB lighting for the ASUS Aura USB motherboard controller (onboard LEDs, RGB and ARGB headers) with seven effects and editable palettes; experimental Kingston FURY DDR5 memory driver.
- Detection and takeover of other fan and lighting software (Armoury Crate, Aura Sync, iCUE and others), with hand-back on exit.
- Start with Windows through a scheduled task, tray icon, single-instance behaviour, close-to-tray.
- Safety rails: fan minimums, full speed near thermal limits and on sensor loss, hand-back on exit, crash-recovery record restored on next start.
- About page with version, license, repository links and a "Copy system info" button.
- Anti-cheat awareness: CFUC detects Riot Vanguard, Easy Anti-Cheat, BattlEye, FACEIT and EA anti-cheat (plus program names you add) and steps aside: it hands all fans back, closes its connections to the PawnIO driver and stops touching hardware until about 10 seconds after the anti-cheat closes. Manual *Pause now / Resume* in Settings and the tray menu. It does not hide from or evade anti-cheat software.
- A permanent safety notice at the top of the Dashboard, in the README and in the installer: close CFUC before you play games with anti-cheat, above all kernel anti-cheats and anti-cheats that constantly check your running programs.
- A warning (and an installer offer to update it) when the installed PawnIO driver is older than 2.1.0, which FACEIT's anti-cheat blocks.
- Windows installer (Inno Setup) and a portable zip, with SHA-256 checksums.
- License (GPL-3.0-or-later), notices, third-party licenses, privacy statement, security policy and contribution guide.

### Known limitations
- Verified on one system only (ASUS ROG STRIX B650E-E, Ryzen 9 7900X, RTX 3080). Other chips are supported but untested.
- The installer and executable are not code-signed.
- The program file itself shows Windows' default icon in Explorer (the window, taskbar, tray and shortcuts use the logo).
- ITE (Gigabyte) boards, AMD and Intel graphics cards and Intel CPU temperatures are not supported yet.
- The anti-cheat pause was tested with a stand-in program, not with a real anti-cheat. The PawnIO driver stays loaded by Windows while CFUC is paused, and no compatibility with any anti-cheat can be guaranteed (see the README).
