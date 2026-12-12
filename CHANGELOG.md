# Changelog

All notable changes to CFUC are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [0.1.5] - 2026-12-12

A tester reported that fans did not follow the curves set in the app after quitting CFUC from the tray. The main cause found is that **graphics card fans were never kept**: with *Keep my fan curves running after CFUC closes* on, only motherboard fans were handled, and a card's fans always went back to the card's own curve. Radeon cards are now handled too, and CFUC now tells you what became of every fan. **The Radeon part has not run on a real Radeon card** (this PC has none): it was tested against a simulated driver only.

### Added
- **Keep my fan curves running after CFUC closes now covers Radeon graphics cards.** When CFUC quits or steps aside it writes your curve (or fixed speed) into the card's own fan curve (cut down to the card's number of points, inside its ranges, with full speed from 88 degrees on), and the card goes on following it until the PC restarts or the graphics driver resets. The card's original curve and Zero-RPM setting stay on record, and the next start gives them back first (a card left like this is not mistaken for a crash). The card applies the curve to its own temperature reading, so it follows the card alone and may run a little faster than your curve. NVIDIA cards cannot do this (their driver takes a fixed speed only) and still go back to the card.
- **What became of each fan** the last time CFUC closed or paused: kept (and how), or handed back and why not. It is shown in *Settings -> Fan curves after CFUC closes*, included in *Copy system info* and stored in `last-close.json`. Before this, a fan that could not be kept simply went back to the BIOS without a word.
- The pause message now counts graphics card fans that stay on a curve of their own, and the *Keep my fan curves* switch also appears on PCs whose fan chip cannot do it but that have a Radeon card.

### Changed
- The tray menu item is now "Quit CFUC" (it said "fans return to automatic", which is not true with curve keeping on), and the Safety list in Settings no longer claims every fan is always handed back.

### Known limitations
- Whether a Radeon driver holds the curve after CFUC has exited is not known yet (RX 5700 XT included).
- A kept curve on an ITE chip is still one straight ramp, built to be at least as fast as your curve, driven by a board sensor that can lag behind the processor under heavy load; it can differ from your curve. Nothing about that was changed in this release because it cannot be measured without a board that has the chip.
- A curve that follows only the graphics card cannot be kept by the motherboard's fan chip, and a header whose speed cannot be read is not kept either; both go back to the BIOS (the new report says which).

## [0.1.4] - 2026-12-10

MSI graphics-card lighting now also covers Radeon cards, and *Keep my fan curves running after CFUC closes* now also works, in theory, on ITE fan chips. **Neither has run on real hardware**: this PC has no Radeon card and no ITE fan chip, so both were tested against simulated hardware only.

### Added
- **MSI Radeon graphics-card lighting** (the same switch as the GeForce one, *Settings -> Experimental hardware support -> Control MSI graphics card lighting*, now named "(GeForce and Radeon)"; off by default). AMD's driver library (ADL, `atiadlxx.dll`, installed with the Radeon driver and not bundled) offers an I2C call; CFUC uses it to reach the same MSI lighting chip (address 0x68) the GeForce cards have, with the same protocol and the same safety rules: the card's PCI and MSI subsystem ids are checked, the chip's state is read twice and must agree and look valid, nothing is saved to the card's memory, and the card's own effect, colours, speed and brightness are written back when you switch it off, when an anti-cheat pauses CFUC and when you quit.
  - The 14 Radeon models on OpenRGB's list of working cards (RX 5600 XT, RX 6600 XT to RX 6950 XT, RX 7900 XT / XTX) are recognised by their ids.
  - **A second switch, "Also try MSI Radeon cards that are not on the list"** (needs the first, off by default), is for an MSI Radeon RX card whose model is not on the list, such as an **RX 5700 XT**. CFUC then goes by what the card says it is (AMD graphics chip, MSI as card maker, a name with "Radeon RX": integrated graphics never qualify), reads address 0x68, and only continues if the answers look exactly like MSI's lighting chip; anything else is left alone. That is still a guess about a card nobody has tried: a card that answers there without being an MSI lighting chip is the risk.
  - **Never run on a Radeon.** ADL's I2C call and the card's layout come from OpenRGB's published code; the ADL calls and the unlisted-card rules were tested against a simulated driver, and on this PC (an NVIDIA card) ADL is absent and the GeForce path was re-checked unchanged. As for GeForce, nobody has looked at the LEDs by eye. Other lighting software (MSI Center, Afterburner, Armoury Crate) shares the bus: close it first.
- **Keep my fan curves running after CFUC closes, for ITE fan chips** (IT8613E, IT8620E, IT8625E, IT8628E, IT8655E, IT8665E, IT8686E, IT8688E, IT8689E, IT8696E; off by default, same switch as before). The chip's own curve ("Smart Guardian") has one temperature input, a start temperature, a start speed, a slope and a full-speed temperature. When CFUC quits or steps aside for an anti-cheat it fits one straight ramp to each curve or fixed speed it runs and hands the fan over. IT8631E and IT8638E are not included (their curve registers are not known). **Nobody has tried this on a real ITE chip.**
  - Because the chip's real output cannot be read back and its slope unit is uncertain, the ramp is built to be **at least as fast as the curve** (the slope is steeper than the documentation says it needs to be, so the fan may be louder than your curve; it is not meant to be quieter) and the fan is meant never to stop. The chip follows the temperature input the BIOS chose for that header, a board sensor rather than the processor, so a curve that follows the processor is moved down by the difference CFUC sees plus 5 degrees; the full-speed temperature is 10 degrees under the processor's limit.
  - Closing takes a few seconds longer: CFUC watches each fan's tachometer after switching it over, and a fan that slows down or stops is handed straight back (to CFUC's manual speed first, then to the BIOS values). Every changed register is recorded in `kept-curves.json` before that wait, so a kill in the middle is still undone at the next start; at start CFUC puts the BIOS values back, and a register that no longer holds what CFUC wrote is left alone.
  - Fans on an ITE chip other than the IT8655E count only when *Allow fan control on untested ITE chips* is on, because only a fan CFUC controls can be kept. Fans left on *Automatic* are not touched, and a header the BIOS runs in on/off mode is skipped.
  - Built from the Linux `it87` driver's register layout and its documentation. Where those leave something open (the slope unit, whether the chip keeps the start speed below the start temperature) CFUC tries the safe reading first and checks the fan's tachometer afterwards, but a check by tachometer is coarse: **watch your temperatures the first time**, and run `cfuc-diag smartfan` and report what it prints.
- `cfuc-diag smartfan [seconds]` now also prints each header's own curve registers on ITE chips (read-only). `cfuc-diag gpulight [write] [unlisted]` lists NVIDIA cards and Radeon cards, with `unlisted` it also shows what the "not on the list" option would do.

### Changed
- The *Fan curves after CFUC closes* card in Settings says which chip family you have and how the kept curve differs (the ITE text says plainly that it is untested).

### Known limitations
- Radeon lighting and ITE curve keeping have not run on real hardware (see above); GeForce lighting was checked at the register level on one card.
- A kept ITE curve is a straight ramp, a simplified and deliberately steeper version of your curve.
- RTX 40 / 50 cards use another controller and are still refused.
## [0.1.3] - 2026-12-09

Your fan curves can outlive CFUC, the Cooling tab gets custom profiles, and the experimental Mystic Light option now also covers MSI graphics cards (NVIDIA). The first two were checked on real hardware (below); the lighting was checked at the register level only.

### Added
- **Keep my fan curves running after CFUC closes** (off by default; *Cooling* tab and *Settings -> Fan curves after CFUC closes*). On a Nuvoton NCT6798D / NCT6799D, when CFUC quits or steps aside for an anti-cheat it writes a four-point copy of every curve or fixed speed it is running into the fan chip's own curve engine (SmartFan IV) and hands the fan to it, so the fan keeps following the temperature while CFUC is not running: close CFUC before a game with anti-cheat and keep your fan setup. The next start takes the BIOS's own points back first (a record of every register changed, with its original value, is kept in `kept-curves.json` meanwhile); a register that no longer holds what CFUC wrote (after a restart, for example) is left alone.
  - Motherboard fans only. A graphics card's fans cannot be handled this way and go back to the card. The chip follows one temperature input, so a fan that follows the CPU and the graphics card follows the CPU alone, and a fan that follows only the graphics card is not kept. Curves with more than four points are simplified (the points that bend the line least go first). Fans on *Automatic* are not touched.
  - While CFUC is closed its own protections cannot run, so the chip's critical temperature is set to 10 degrees under the processor's limit (full speed above it) and the fan's minimum speed is kept.
  - The chip's processor temperature read about 8 degrees below CFUC's on the test board. CFUC measures the difference when it closes and moves the curve (and the critical temperature) down by it, never by more than 10 degrees and never upwards.
  - **Checked on one board** (ASUS ROG STRIX B650E-E, NCT6799D): with CFUC closed, the fan's output followed the temperature along the written curve and matched CFUC's own output at the same temperature; starting CFUC again restored the BIOS curve (every register of all seven headers identical before and after); the anti-cheat pause kept the curve while CFUC stayed open and handed it back on resume. Not tried: other chips, long heavy load, power loss while a curve is kept, a real anti-cheat.
  - Not done on diagnostic runs or after an emergency stop (a crash handler): everything goes straight back to the BIOS.
  - If you uninstall CFUC while a curve is kept, the curve stays in the chip until the PC restarts (or CFUC runs once more): restart afterwards.
- **Custom profiles** (*Cooling -> Profiles*). Save how every fan is set up (mode, fixed speed, curve, may-stop) under a name, start from what the fans do now or from Silent / Balanced / Performance, apply a profile with one click, overwrite it with the current settings, delete it (two clicks). Up to 24 profiles, names up to 32 characters. A profile never changes a fan's name, category or measurements, and fans the profile does not know (another PC) are left alone. The Cooling page shows which profile is in use.
- **MSI graphics-card lighting for NVIDIA cards** (the third switch in *Settings -> Experimental hardware support*, off by default): one static colour on MSI GeForce cards of the GTX 10 / 16 and RTX 20 / 30 generations that are on OpenRGB's list of working cards (68 models), through the I2C bus NVIDIA's NvAPI exposes. CFUC checks the card's PCI and MSI subsystem ids, reads the lighting chip's state twice and refuses anything that does not look right, never saves anything to the card's memory, and writes the card's own effect, colours, speed and brightness back when you switch it off, pause or quit. The 47 RTX 40 / 50 models on the list use a different controller and are recognised but refused.
  - **Checked at the register level on one RTX 3080 SUPRIM X**: red, green and blue were written and read back, and the card's own lighting came back exactly after every run that touched the card; in one of three diagnostic runs CFUC refused to open the card because a read looked wrong, which is what it is meant to do. Nobody has looked at the LEDs, and **it is not confirmed that they show the colour**: on the test PC something other than CFUC kept changing the card's effect register (the "static" setting did not stay) and its brightness register, also with Armoury Crate's lighting service stopped. Armoury Crate / Aura Sync, MSI Center and Afterburner share that bus, so CFUC retries reads and writes, and you should close those programs first.
  - **Radeon cards (MSI or any other make, including the RX 5700 XT) are not covered**: they need AMD's I2C interface, which CFUC does not implement.
- `cfuc-diag smartfan [seconds]` prints each motherboard fan header's own curve (control mode, temperature input and its reading, four points, critical point, timings), read-only. `cfuc-diag gpulight [write]` lists MSI cards and shows what CFUC would do; with `write` it tries a colour and puts the card back.

### Changed
- The anti-cheat pause message says which fans stayed on the chip's curve when *Keep my fan curves* is on.
- The documentation now says that quitting CFUC leaves motherboard fans on the chip's copy of your curve when that option is on.

### Known limitations
- Keeping curves works on Nuvoton NCT6798D / NCT6799D only, and has been run on one board.
- The chip's own curve follows one temperature input and has four points, so a kept curve is a simplified, slightly offset version of the one CFUC runs.
- MSI graphics-card lighting is unconfirmed on the LEDs themselves (see above), and does not cover Radeon cards or RTX 40 / 50 cards.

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
