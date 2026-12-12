# Privacy

**CFUC collects no data, and it does not connect to the internet.**

## What CFUC does and does not do

- No telemetry, analytics, crash reporting, accounts or advertising.
- No network connections. While running with its window open, CFUC holds no TCP or UDP connections or listeners (checked on 2026-12-12 for release 0.1.5 with `Get-NetTCPConnection` and `Get-NetUDPEndpoint`: no TCP connections and no UDP endpoints owned by the process after 12 seconds with the window open), and none of its 90 Rust dependencies is an HTTP, TLS or socket library.
- To step aside for anti-cheat software, CFUC looks once a second at the names of the programs running on your PC and at the state of a few Windows services (for example Riot Vanguard's). The check happens entirely on your computer; the names are compared with a built-in list and your own additions, are not stored and are not sent anywhere.
- Nothing is sent anywhere automatically. Links in the program (for example "Open on GitHub") open in your own web browser only when you click them.
- The "Copy system info" button in the About page puts a text block (CFUC version, motherboard, CPU, graphics card, detected chips) on your clipboard so that you can paste it into a bug report. It does not send it anywhere.

## What CFUC stores on your PC

| File | Content |
| --- | --- |
| `%APPDATA%\CFUC\config.json` | Your settings: fan modes and curves, fan names, the profiles you saved, lighting settings, the other programs you chose to stop, the extra program names you added for the anti-cheat pause, the measurements from fan detection |
| `%APPDATA%\CFUC\fan-restore.json` | Exists only while CFUC controls a fan: the original fan settings to put back if CFUC is ever killed. Deleted on normal exit. |
| `%APPDATA%\CFUC\kept-curves.json` | Exists only while CFUC has left a fan curve running in the motherboard's fan chip (the option "Keep my fan curves running after CFUC closes"): the fan chip's registers CFUC changed and the values they had, so the next start can put them back. Deleted when it has. |
| `%APPDATA%\CFUC\fan-restore-amd.json` | Exists only while CFUC controls an AMD Radeon graphics card's fan, or has left a curve in the card for after CFUC closes: that card's original fan curve and Zero-RPM setting, to put back if CFUC is ever killed or the next time it starts. Deleted when it has. |
| `%APPDATA%\CFUC\last-close.json` | What became of each fan (kept on a curve of its own, or handed back, and why) the last time CFUC closed or paused, with the time. Overwritten the next time. Shown in Settings and copied by "Copy system info". |

All of them stay on your computer. Delete the folder to remove them. The uninstaller asks whether to remove them too.

## Third parties

- The **PawnIO** driver and the **NVIDIA** and **AMD** graphics drivers are separate software with their own terms; CFUC does not control what they do.
- If you install the PawnIO driver through the option in the installer, `winget` downloads it from its publisher. That is a decision you make in the installer.
- GitHub (where the source code and the releases live) has its own privacy policy, which applies when you visit the repository.

## Changes

If a future version ever adds a network feature (for example an update check), it will be off by default, documented here and listed in the release notes.
