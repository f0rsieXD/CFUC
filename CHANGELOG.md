# Changelog

All notable changes to CFUC are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [0.1.2] - 2026-12-09

Fan control for the modern ITE fan-chip family, and an experimental option for MSI Mystic Light motherboard lighting. Both are **unverified on real hardware**; the README says exactly what that means.

### Tester reports
- **AMD Radeon RX 5700 XT** (anonymous contributor, AMD AM4 platform): fan control works. A fixed 100 % fan speed was applied, and switching back to automatic returned the fan to its normal speed. Other speeds and curves were not reported.
- **FACEIT anti-cheat:** the automatic pause worked as intended while FACEIT's anti-cheat was running (same contributor).
- The same system has an **ITE IT8655E** fan chip, which 0.1.1 reported as "not supported yet" with no fan headers, and an MSI graphics card whose lighting is controlled by MSI's own software. The first led to the ITE support below. The second is not covered yet (see Known limitations).

### Added
- **ITE fan-chip family.** CFUC now reads the fan tachometers and temperature inputs of the ITE IT8613E, IT8620E, IT8625E, IT8628E, IT8631E, IT8638E, IT8655E, IT8665E, IT8686E, IT8688E, IT8689E and IT8696E, and can take over and hand back their fan outputs. Per-chip differences (fan and temperature counts, alternate control registers, register banks, the IT8689E's control value) are in one table. **None of them has run on real hardware**; they were written from LibreHardwareMonitor's published register map and tested against simulated chips.
  - The IT8655E (the chip the tester reported) can be controlled straight away. The other chips are **read-only until you switch on** *Settings -> Experimental hardware support -> Allow fan control on untested ITE chips*. Switching it off hands those fans back to the BIOS at once.
  - A fan a chip can only read is labelled "monitor only" on its tile and is never written to.
- **Experimental MSI Mystic Light motherboard lighting** (off by default, *Settings -> Experimental hardware support*). For MSI boards whose lighting controller is on OpenRGB's list of working boards, CFUC reads the controller's settings first and refuses anything that does not look like Mystic Light's, shows one colour on every zone that is lit (no per-LED effects), never writes to the controller's flash memory, changes colour at most a few times a second, and puts the board's own lighting back when you switch it off, turn lighting control off or quit. **Untested on a real board**, and MSI's controllers have misbehaved with third-party software before: use it at your own risk and close MSI Center / Dragon Center first.
- `cfuc-diag mystic` reads a Mystic Light controller's configuration and says what CFUC would do with it. It writes nothing.
- A *Settings -> Experimental hardware support* card for these two switches.

### Changed
- The RX 5700 XT is now shown as tested ("verified") in the app. Every other Radeon model is still shown as "not yet tested on this model".
- Motherboard fan chips now share one interface (`FanChip`), so another chip family needs no engine changes. A header whose output cannot be read (an ITE fan in its automatic mode) shows no duty percentage instead of a made-up one. Behaviour on the Nuvoton NCT6799D, the only verified chip, was re-checked and is unchanged.
- A lighting zone that shows one colour is listed as "1 colour" instead of "1 LEDs", and the Devices page recognises Mystic Light controllers.

### Known limitations
- **ITE support is the modern family only.** The embedded-controller kind (IT8790E, IT8792E, IT87952E, which often shows up as 0x8883), the older IT870x to IT872x chips and ITE's F-series use other schemes and are still only detected and named.
- **Mystic Light covers motherboards only**, with one colour for all lit zones. Graphics-card lighting (including MSI cards) is not covered: it runs over a card-specific I2C connection that Radeon drivers do not expose through ADLX. Boards that use the newer, much longer lighting report, and one board OpenRGB says needs newer firmware first, are left out.
- Neither feature has been run on real hardware by the author. Reports are welcome.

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
