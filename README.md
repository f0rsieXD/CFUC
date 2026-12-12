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
| **Profiles** | *Cooling -> Profiles*: save how every fan is set up (mode, fixed speed, curve) under a name, start a new profile from "what the fans do now" or from Silent / Balanced / Performance, and bring any of them back with one click. Up to 24 profiles. |
| **Curves that outlive CFUC** | Optional (*Cooling* tab or *Settings*): when CFUC quits, or steps aside for an anti-cheat, the motherboard's fan chip is given a copy of each curve (four points on a Nuvoton chip, one straight ramp on an ITE chip) and keeps following the temperature by itself, so you can close CFUC before a game and keep your fan setup. Motherboard fans only, off by default. **Verified on one Nuvoton NCT6799D board; written for ITE chips in 0.1.4 but never run on one.** See [Keeping your curves after CFUC closes](#keeping-your-curves-after-cfuc-closes). |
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
2. *Optional but recommended:* check the download. In PowerShell run `Get-FileHash .\CFUC-Setup-0.1.5.exe -Algorithm SHA256` and compare the result with `SHA256SUMS.txt` on the release page.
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

*Supported* means the project contains a driver for it. *Verified* means it has been run against real hardware, by the project or by a tester whose report is credited in the [changelog](CHANGELOG.md). Everything else is the same code path on a different chip and may or may not work: **please report your results.**

| Hardware | Status |
| --- | --- |
| Nuvoton **NCT6799D** Super I/O (many ASUS, ASRock and MSI AM5 boards) | Supported, **verified** on an ASUS ROG STRIX B650E-E |
| Nuvoton NCT6791D, 6792D, 6793D, 6795D, 6796D, 6796D-R, 6797D, 6798D | Supported with the same register map, **not verified**; shown as "untested model" |
| ITE **IT8655E** Super I/O (reported by a tester on an AMD AM4 board) | Three fan headers (speed and control) and six temperature inputs. **Not verified**: written from LibreHardwareMonitor's published register map and tested against a simulated chip, because the author has no such board; the tester's board is the first real test. The three fan inputs are listed as FAN1 to FAN3: CFUC cannot tell which motherboard header is which, so use the fan detection and rename them. |
| Other modern ITE Super I/O chips: IT8613E, 8620E, 8625E, 8628E, 8631E, 8638E, 8665E, 8686E, 8688E, 8689E, 8696E (many Gigabyte and other boards) | Fan speeds and temperatures are read. Fan control is **experimental and off**: switch it on in *Settings -> Experimental hardware support*. **Not verified** on any of them. Keeping your curves after CFUC closes (new in 0.1.4) is written for all of these except the IT8631E and IT8638E and is **untested on every chip**. |
| Older ITE chips (IT870x to IT872x), the embedded-controller kind (IT8790E, IT8792E, IT87952E), Fintek, other Nuvoton families | Detected and named, but fans are **not** controlled |
| **NVIDIA** graphics cards | Supported through the driver's NVML interface, **verified** on an RTX 3080 |
| **AMD Radeon** graphics cards | Temperature, hotspot, load, power and fan speed, plus fan control, through the ADLX interface of current Radeon drivers. **Fan control confirmed by a tester on an RX 5700 XT** (fixed 100 % and back to automatic); every other Radeon model is **not verified**. The author has no Radeon card; the code was written from AMD's public SDK. See [AMD graphics cards](#amd-graphics-cards-possible-detection-and-function-support) and please report your results. |
| Intel graphics cards | Not supported |
| **AMD Ryzen** CPU temperature (family 17h and newer) | Supported, **verified** on a Ryzen 9 7900X |
| Intel CPU temperature | Not supported |
| **ASUS Aura** USB motherboard controller (onboard LEDs, 12 V RGB and ARGB headers) | Supported. Implemented from OpenRGB's published protocol; the controller accepts the commands on the author's board. Reports from other boards are very welcome. |
| **MSI Mystic Light** motherboard lighting (USB) | Experimental and **off by default** (*Settings -> Experimental hardware support*). One colour on every lit zone, for boards on OpenRGB's list of working boards. **Never run on a real board.** See [Experimental options](#experimental-options-off-by-default). Graphics cards have their own switch (next row). |
| **MSI graphics-card lighting** (GeForce and, new in 0.1.4, Radeon; older MSI controller) | Experimental and **off by default**. One colour, for the 68 MSI GeForce models and the 14 MSI Radeon models on OpenRGB's list of working cards (GTX 10 and 16, RTX 20 and RTX 30 generations; RX 5600 XT, RX 6600 XT to RX 6950 XT, RX 7900 XT / XTX), plus an extra switch for MSI Radeon cards that are not on the list (an RX 5700 XT, for example). **No Radeon has ever been tried**: it goes through AMD's ADL I2C call and is tested against a simulated driver only. **Register-level check done on one RTX 3080 SUPRIM X**: CFUC wrote red, green and blue, read each colour back, and put the card's own lighting back exactly every time it touched the card; the LEDs themselves were not looked at, and other software on that PC kept changing some of the card's registers by itself (the effect register often did not stay on "static"), so it is **not confirmed** that the LEDs actually show the colour. RTX 40 / 50 cards use a different controller and are not driven. |
| Kingston FURY DDR5 RGB memory | A driver is included but has **never run on real modules** (the author's memory is the non-RGB kit). Marked experimental. |
| USB fan hubs, AIO controllers, keyboards, mice, other RGB devices | Listed by the scan, no drivers yet |

The Devices page shows exactly what CFUC found on your PC and why something is not controllable.

## Experimental options (off by default)

Four switches in *Settings -> Experimental hardware support* decide whether CFUC may **write** to hardware nobody has tested yet. Reading is never affected.

- **Allow fan control on untested ITE chips.** Without it, a board with one of the modern ITE chips listed above shows its fan speeds and temperatures and nothing more. With it, CFUC can set those fans like any other. Fans are handed back to the BIOS the moment you switch it off, when CFUC quits and (through the crash record) when it next starts after a crash. If a fan behaves oddly, switch it off and please report the chip and what happened.
- **Control MSI Mystic Light motherboard lighting.** CFUC looks for an MSI lighting controller on OpenRGB's list of working boards, reads its configuration, and continues only if that has one of the three known sizes and plausible content. It then shows one colour on every zone that is lit (zones switched off in MSI's software stay off; per-LED effects, Corsair headers and the graphics card are not touched). It never asks the controller to store anything in its flash memory, sends at most a few updates a second, and writes the board's original settings back when you switch it off, turn lighting control off or quit. MSI's lighting controllers have a history of misbehaving with third-party software, and this has **never run on a real board**: use it at your own risk and close MSI Center / Dragon Center first. `cfuc-diag mystic` shows what CFUC would do without writing anything.
- **Control MSI graphics card lighting (GeForce and Radeon).** For the 68 MSI GeForce models of the GTX 10 / 16 and RTX 20 / 30 generations that are on OpenRGB's list of working cards (CFUC checks the card's PCI id and MSI subsystem id and never writes to any other device or address). It reaches the card's lighting chip over the I2C bus that NVIDIA's own driver library (NvAPI) exposes, reads the chip's state twice and only continues if both reads agree and look like a valid state. It shows one static colour (no per-LED effects), never saves anything to the card's memory, and writes the card's own effect, colours, speed and brightness back when you switch it off, when an anti-cheat pauses CFUC and when you quit. Armoury Crate / Aura Sync, MSI Center and Afterburner share that bus and overwrite each other's settings: close them first (on the author's PC, Armoury Crate's lighting service changed the card's registers on its own while CFUC was only reading). **Checked at the register level on one RTX 3080 SUPRIM X** (colours read back, the card's own state restored exactly each time; CFUC refuses to touch the card when a read looks wrong, which happened in one of three test runs); nobody has looked at the LEDs, and on that PC something other than CFUC kept changing the card's effect register, so whether the LEDs show the colour is not confirmed. The 47 RTX 40 / 50 models on the list use another controller and are recognised but refused. **Radeon cards (new in 0.1.4):** the 14 MSI Radeon models on the list (RX 5600 XT, RX 6600 XT to RX 6950 XT, RX 7900 XT / XTX) are driven the same way through the I2C call of AMD's driver library (ADL, `atiadlxx.dll`, which comes with the Radeon driver and is not bundled), using the same lighting chip, address and register layout as the GeForce cards. **No Radeon has ever been tried**; the ADL code is written from OpenRGB's published source and was tested against a simulated driver only. `cfuc-diag gpulight` lists the NVIDIA and Radeon cards and shows what CFUC would do; `cfuc-diag gpulight write` tries red, green and blue and puts the card back.
- **Also try MSI Radeon cards that are not on the list.** Needs the switch above. For an MSI Radeon RX card whose model is not on OpenRGB's list (an RX 5700 XT, for example), CFUC goes by what the card says it is (an AMD graphics chip, MSI as the card's maker, a name with "Radeon RX"; integrated graphics are never touched), reads address 0x68 on the card's I2C line twice and goes on only if both answers look exactly like MSI's lighting chip; otherwise the card is left alone. That is a guess about a card nobody has tested, and a card that answers at that address without being an MSI lighting chip is the risk, so it is a separate switch. `cfuc-diag gpulight unlisted` shows what it would do without writing; please report the result in an issue, with the line it prints for your card.

## Keeping your curves after CFUC closes

CFUC's curves are software: they only run while CFUC runs. To use a game with an anti-cheat you should close CFUC (see [Anti-cheat compatibility](#anti-cheat-compatibility)), and your fans would then go back to the BIOS curve. The option **Keep my fan curves running after CFUC closes** (*Cooling* tab, or *Settings -> Fan curves after CFUC closes*; off by default) changes that for motherboard fans and, new in 0.1.5, for Radeon graphics cards.

- **Chips.** Nuvoton NCT6798D and NCT6799D (the only chip checked on real hardware, see below) and, new in 0.1.4 and **untested on every one of them**, the ITE IT8613E, IT8620E, IT8625E, IT8628E, IT8655E, IT8665E, IT8686E, IT8688E, IT8689E and IT8696E (details in the next point). On any other chip the option says so and does nothing.
- **How (Nuvoton).** A Nuvoton NCT6798D or NCT6799D can run a four-point temperature curve by itself (the same mechanism the BIOS uses). When CFUC quits, or steps aside for an anti-cheat, it reduces each curve or fixed speed it is running to four points, writes them into the chip, and hands the fan to the chip. The chip then follows the temperature with nothing running on your PC. The next time CFUC starts it first writes the BIOS's own points back, and only then takes over; if the PC was restarted in between, the BIOS has already put its own curve back.
- **How (ITE, untested).** An ITE chip's own curve ("Smart Guardian") has one temperature input, a start temperature, a start speed, a slope and a full-speed temperature, so a kept curve there is **one straight ramp** instead of four points. CFUC builds the ramp to be at least as fast as your curve (the slope is deliberately steeper than the documentation says it needs to be, because the chip's real output cannot be read back and the slope unit is uncertain) and never lets the fan stop, so a fan can be louder than your curve and is not meant to be quieter. The chip follows the temperature input the BIOS chose for that header, usually a board sensor and not the processor, so a curve that follows the processor is moved down by the difference CFUC sees plus 5 degrees, and the full-speed temperature is set 10 degrees under the processor's limit. After switching a fan over, CFUC watches its tachometer for a few seconds (so closing takes a few seconds longer) and hands a fan back that slowed down or stopped; every register it changed is recorded before that wait, and the next start puts the BIOS values back. Fans on an ITE chip other than the IT8655E need *Allow fan control on untested ITE chips* first, and a header the BIOS runs in on/off mode is skipped. It was written from the Linux `it87` driver's register layout and tested against a simulated chip: **nobody has run it on a real ITE chip**, the check by tachometer is coarse, and the fan's real behaviour with a kept curve is unknown, so watch your temperatures the first time. `cfuc-diag smartfan` prints each header's own curve registers (read-only) and is what to attach to a report.
- **Radeon graphics cards (new in 0.1.5, tested against a simulated driver only).** Before 0.1.5 a graphics card's fans always went back to the card's own curve when CFUC closed, so the curve you set for them stopped applying. A Radeon driver takes a fan curve of its own (usually five points), and CFUC now writes yours there when it quits or steps aside: your points cut down to the card's number of points (the bends that matter least are dropped), kept inside the card's temperature and speed ranges, never below the fan's minimum speed, with full speed from 88 degrees on (where CFUC's own GPU safety would take over while it runs). A fixed speed stays as the flat curve that already holds it. A fan that may stop at low temperatures gets the card's Zero-RPM mode back. The card's original curve and Zero-RPM setting stay on record in `fan-restore-amd.json`, and the next time CFUC starts it gives them back before it takes over. The card keeps the curve until the PC restarts or the graphics driver resets, and then the card's own curve is back. The card applies the curve to **its own** temperature reading (which may be the hot spot, higher than the edge temperature CFUC shows, so the fan can run faster than your curve) and cannot see the processor: a curve that follows the card and other sensors is followed on the card's temperature alone, and a curve that follows only other sensors is not kept. **Nobody has run this on a real Radeon card**, so whether the card's driver really holds the curve after CFUC has gone is not known yet; if you try it, the *Settings* page says what happened to each fan, and a report is welcome.
- **What became of each fan.** Whenever CFUC closes or pauses it writes down, for each fan that was on a curve or a fixed speed, whether it was kept or handed back, and why not (for example a graphics card that cannot do it, a fan that follows only a sensor the chip cannot see, a header whose speed cannot be read, or a chip that did not take the curve). *Settings -> Fan curves after CFUC closes* shows it the next time CFUC starts and *Copy system info* includes it. It is stored in `last-close.json`.
- **Limits.** NVIDIA cards cannot be handled this way (their driver takes a fixed speed only) and go back to the card's own control. On the motherboard the chip follows **one** temperature input, so a fan that follows the CPU and the graphics card follows the CPU alone, and a fan that follows only the graphics card is not kept. A curve with more than four points is simplified. Fans left on *Automatic* are not touched.
- **Uninstalling.** The kept curve stays in the chip until the PC restarts or CFUC runs again. If you uninstall CFUC with the option on, restart the PC afterwards (or start CFUC once and switch the option off before you remove it).
- **Safety while CFUC is closed.** CFUC's own protections (full speed near the CPU's thermal limit, full speed when a sensor stops answering) cannot run, so CFUC sets the chip's critical temperature to 10 degrees under the processor's limit (full speed above it) and keeps the fan's minimum speed. Keep your motherboard's own temperature protections enabled.
- **A temperature offset.** The chip reads the processor's temperature from its own input, which read about 8 degrees below CFUC's figure on the author's board. CFUC measures the difference when it closes and moves the curve down by that much (never more than 10 degrees, never upwards), so the chip reacts at about the temperature CFUC's curve would have. The difference is not exactly constant (about 7 degrees at idle and 10 under a light load here), so expect the kept curve to be a few degrees off.
- **Checked on one board** (ASUS ROG STRIX B650E-E, NCT6799D): with CFUC closed the fan's output followed the temperature along the written curve, starting CFUC again returned the BIOS curve exactly (all seven headers compared register by register before and after), and the anti-cheat pause kept and handed back the curve. Not tried: other chips, heavy load for long periods, a power loss while the curve is kept, and any real anti-cheat. `cfuc-diag smartfan [seconds]` prints what each header's own curve is set to (read-only), which is what to attach to a report.

Both are built from other projects' published protocol notes (see [NOTICE.md](NOTICE.md)) and tested only against simulated hardware.

## AMD graphics cards: possible detection and function support

> **Status: confirmed on one card, not verified on the rest.** This support (new in 0.1.1) was written from AMD's public ADLX SDK and tested against a simulated driver, because the project has no Radeon card. A tester then ran it on a **Radeon RX 5700 XT**: setting the fan to a fixed 100 % worked, and setting it back to automatic returned it to normal. Nothing else has been reported yet, so other models, other speeds and curves are unconfirmed. *Possible* here means what CFUC will try on a Radeon card; it is not a promise that it works on yours. **Please report what you see** (see the end of this section).

### What CFUC tries to detect

- **Radeon graphics cards**, discrete and integrated (the graphics of a Ryzen processor), through `amdadlx64.dll`. That library is part of the **AMD Software: Adrenalin Edition** driver and sits in `C:\Windows\System32`; CFUC does not ship it and needs nothing else installed. Only if you switch on the optional MSI graphics-card lighting, CFUC also loads the same driver's older ADL library (`atiadlxx.dll`) for its I2C call.
- NVIDIA and AMD cards can be present together; each is named on the Devices page, the dashboard and in the system information.
- With no AMD driver, CFUC stays quiet about AMD. If it finds no graphics driver of either make, one note on the Devices page says so.

### What CFUC tries to do with it

| Function | What to expect |
| --- | --- |
| **Readings** | Temperature, hotspot temperature, load, power (board power when the card reports it) and fan speed in RPM. |
| **Fan control** | Automatic, a fixed speed, or a temperature curve, like any other fan, **if the card and its driver allow manual fan tuning**. Not every card or driver does; those fans are shown as "monitor only". |
| **Safety** | The same rules as for NVIDIA: a discrete card's fans go to full speed at 88 °C whatever the curve says, and everything is handed back when CFUC quits or pauses for an anti-cheat. |
| **Integrated Radeon graphics** | Listed with the readings the driver gives, but they have no fan to control. When a discrete card is present they are not used as the dashboard's graphics card and do not trigger the 88 °C rule. |

### How Radeon fan control works

Current Radeon drivers do not take "40 %" as a fan speed; they only take a fan *curve* (about five temperature and speed points). CFUC therefore holds a fixed speed with a **flat curve** at that speed, ending in a ramp to full fan speed at the hot end, so the card still speeds its fan up on its own if it gets hot, even if CFUC is force-closed. In detail:

- While CFUC holds a fan it switches the card's **Zero-RPM** mode off (the card would otherwise keep the fan stopped at low temperatures), and when it lets go it puts back the original curve and the original Zero-RPM setting.
- The original is written to `%APPDATA%\CFUC\fan-restore-amd.json` *before* anything is changed, so a force-closed CFUC is undone on its next start. If that record is missing, CFUC falls back to the driver's own default curve.
- CFUC **never resets the card to factory settings**, so your overclock and undervolt stay.
- Fan speeds are rounded to steps of 2 %. CFUC checks the curve every 10 seconds and writes it again if another program changed it; if the driver keeps refusing, it backs off for 30 seconds and shows the reason on the fan's tile.

### What can stop it from working

- **No ADLX in the driver.** Drivers older than ADLX, and PCs without AMD's driver, are not covered. CFUC then reports no AMD graphics card.
- **Automatic tuning is on in AMD Software.** The driver then refuses manual curves and CFUC says: reset tuning in AMD Software (*Performance > Tuning*) to allow fan control.
- **Another tuning program** (AMD Software itself, MSI Afterburner and the like) editing the same fan. Use only one of them on the card's fan.
- **The card does not offer manual fan tuning.** Readings still work.

### Helping to verify it

If you have a Radeon card, a short report is the most useful thing you can send:

1. Open **About**, press **Copy system info**, and look at the *Graphics* and *Graphics card fans* lines. Or run `cfuc-diag gpu` from an administrator prompt in `C:\Program Files\CFUC`: it prints everything the AMD driver reports, read-only.
2. Open a [hardware report](https://github.com/f0rsieXD/CFUC/issues/new?template=hardware_report.yml), paste the text, and tick only what you actually saw working. Reports that it works are just as valuable as bug reports.

If you try fan control, watch the card's RPM on the dashboard, and leave the other fans' curves alone until you have seen the card respond and hand its fan back correctly.

## Safety

CFUC writes to hardware registers, so it is built to fail safe:

- Fans you leave on **Automatic** are never touched.
- CPU cooler and pump fans can never be stopped and have a minimum speed.
- If a temperature sensor a curve depends on stops answering, that fan goes to full speed.
- Near the CPU's thermal limit every controlled motherboard fan goes to full speed; likewise the graphics card's fans near its limit.
- On exit, on *Quit* from the tray, on `CFUC.exe --quit` and after a crash, every fan is handed back to the BIOS or the graphics card. (With the optional [curve keeping](#keeping-your-curves-after-cfuc-closes) switched on, motherboard fans are handed to the fan chip's own copy of your curve instead and Radeon fans stay on a copy of it in the card.)
- If CFUC is force-closed (Task Manager) it cannot hand fans back at that moment: they keep their last speed. CFUC keeps a small record of what it changed and restores the original settings first thing on its next start. Restarting the PC also resets them.

**Disclaimer.** CFUC comes with **no warranty** (GPL-3.0, sections 15 and 16). Wrong settings or unsupported hardware can cause overheating or hardware damage. Use it at your own risk, keep your motherboard's own temperature protections enabled, and do not rely on CFUC as the only protection of your PC. See [NOTICE.md](NOTICE.md).

## Anti-cheat compatibility

**Short version:** **close CFUC before you play games with anti-cheat** (quit it from the tray icon). Nobody can promise that an anti-cheat will accept a program that talks to hardware drivers, and the anti-cheat vendors do not publish their rules. CFUC therefore does not try to be clever about it. It does not hide, disguise or evade anything. As a safety net, when it sees an anti-cheat running it steps aside, but that net can fail (see below), so quitting CFUC yourself is the safe choice. The same advice is shown at the top of CFUC's Dashboard.

![CFUC paused while an anti-cheat runs](docs/screenshots/paused.png)
![Anti-cheat settings](docs/screenshots/settings.png)

**What CFUC does**

- It watches (once a second, by program and service name only, all locally) for Riot Vanguard (`vgc`; VALORANT and League of Legends), Easy Anti-Cheat, BattlEye, FACEIT's anti-cheat and EA's anti-cheat service. You can add any other program name in *Settings -> Anti-cheat compatibility*.
- When one is running, CFUC **hands every fan back** to the BIOS or the graphics card (motherboard fans stay on the chip's copy of your curve, and Radeon fans on the card's, if you switched on [curve keeping](#keeping-your-curves-after-cfuc-closes)), **closes every connection it has to the PawnIO driver** and stops reading or writing hardware. Only the graphics card's temperature and fan speed are still read, through the graphics driver's own library (NVIDIA's NVML or AMD's ADLX), which is read-only.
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
- **CFUC has hardly been tested against real anti-cheat.** Its pause and resume were tested by the author with a stand-in program. One tester then reported that the pause worked as intended while FACEIT's anti-cheat was running. That is a single report about a single anti-cheat: nothing is known about Vanguard, EAC or BattlEye, and it does not mean any anti-cheat accepts CFUC or PawnIO.

**Recommendations**

1. **Quit CFUC (tray icon, *Quit*) before you start a game with anti-cheat**, above all kernel anti-cheats and anti-cheats that constantly check your running programs, and start it again afterwards. Quitting hands your fans back to the BIOS, or, if you switched on [curve keeping](#keeping-your-curves-after-cfuc-closes), leaves your motherboard fans on the fan chip's copy of your curve (and Radeon fans on the card's) while CFUC is closed. If you do keep CFUC running, press *Pause now* first.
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
cfuc-diag gpu                      graphics cards only, NVIDIA and AMD (read-only)
cfuc-diag smartfan [seconds]       the curve each motherboard fan header runs by itself (read-only; Nuvoton and ITE)
cfuc-diag gpulight [write] [unlisted]   MSI graphics-card lighting (NVIDIA and Radeon): list cards, read, and with `write` try a colour; `unlisted` adds MSI Radeon cards not on the list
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
src/hw/             PawnIO bridge, Super I/O (Nuvoton, ITE) and the fan chips' own curves (smartfan for Nuvoton, itecurve for ITE), graphics cards (NVML, ADLX), CPU, HID, Aura, Mystic Light (board and graphics card), NvAPI and ADL I2C, SMBus
src/ui/             theme, widgets, pages (Dashboard, Cooling, Lighting, Devices, Settings, About)
assets/pawnio/      signed PawnIO modules (LpcIO, AMDFamily17, SmbusPIIX4) and their provenance
assets/logo/        the logo (SVG, PNG, ICO, raw icon pixels);  tools/make-logo.ps1 regenerates it
installer/          Inno Setup script;  tools/  build and licensing scripts
vendor/webbrowser/  stand-in for the webbrowser crate
```

## Contributing

Bug reports, hardware reports, documentation fixes and code are all welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). The most useful thing you can do right now is **tell us what works on your hardware** (use *About -> Copy system info*). Security problems: see [SECURITY.md](SECURITY.md).

### Contributors

- **Anonymous contributor** tested CFUC 0.1.1 on an AMD AM4 platform with a Radeon RX 5700 XT. They confirmed that the Radeon fan control works (a fixed speed, then back to automatic), that the anti-cheat pause worked while FACEIT's anti-cheat was running, and they reported the ITE fan chip and the MSI card lighting that led to the ITE support and the experimental Mystic Light option in 0.1.2, to the graphics-card lighting in 0.1.3, and to the Radeon card lighting and the ITE curve keeping in 0.1.4. Thank you.

## License and credits

CFUC is free software under the **GNU General Public License, version 3 or later** ([LICENSE](LICENSE)). Copyright (C) 2026 f0rsieXD.

It bundles third-party components under their own licenses ([THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), [NOTICE.md](NOTICE.md)) and would not exist without [PawnIO](https://pawnio.eu), [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) and [OpenRGB](https://openrgb.org/), whose published work on hardware protocols made it possible. Product names are trademarks of their owners; CFUC is not affiliated with them.
