# Changelog

All notable changes to CFUC are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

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
