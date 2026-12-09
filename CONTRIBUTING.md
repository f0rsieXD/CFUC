# Contributing to CFUC

Thank you for helping! CFUC controls real hardware, so changes are held to a careful standard. Small, well-tested pull requests are the easiest to review.

## Ways to help

- **Test on your hardware** and report what works. The README lists which chips are *verified* (run on real hardware by the project) and which are only *supported* (same register map, never tested). Confirmation reports for other boards are very valuable. Use the *Hardware report* issue form and paste the text from **About -> Copy system info**.
- **Report bugs** and **suggest features** with the issue forms.
- **Add hardware support** (new Super I/O chips, other USB RGB controllers, other GPUs). See below.
- **Improve the documentation.**

## Building

You need Rust. The project is built and tested with the GNU toolchain (no Visual Studio needed):

```
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo build --release
cargo test
```

The MSVC toolchain also works. **Do not run `cargo update` blindly**: some dependencies are pinned on purpose (see the comment in `Cargo.toml` and the "Building" section of the README).

CFUC needs administrator rights and the [PawnIO](https://pawnio.eu) driver to reach motherboard hardware. `cfuc-diag.exe` (built next to the app) can check hardware without the interface; see the README.

Run the installer build with `tools/build-installer.ps1` (needs Inno Setup 6).

## Rules for changes that touch hardware

1. **Never write to a register or send a command you cannot undo.** Save the previous state and restore it on exit, like the existing fan code does.
2. **Detect first, write second.** Identify the chip or device with read-only access, and refuse to write when it does not match exactly.
3. **Keep the safety rails** (minimum speeds, full speed near thermal limits, fail-safe when a sensor stops answering, hand-back on exit and after a crash).
4. **Say what was verified.** In the pull request, state which hardware you tested on. Untested support must be labelled as such in the interface and the README.
5. **Add tests** for pure logic (curves, parsing, protocol encoding). Hardware itself cannot be unit-tested; describe your manual test instead.
6. **No anti-cheat evasion.** CFUC deals with anti-cheat software only by detecting it and stepping aside. Contributions that hide CFUC or its driver from an anti-cheat, spoof process or service names, tamper with an anti-cheat, or otherwise get around one will not be accepted. Additions to the detection lists (`src/anticheat.rs`) are welcome.

## Where code may come from

CFUC is licensed under **GPL-3.0-or-later**. By submitting a pull request you confirm that:

- you wrote the contribution yourself, or you have the right to submit it under GPL-3.0-or-later; and
- your contribution is licensed under GPL-3.0-or-later, the same as the rest of the project (no separate agreement is needed).

Do **not** copy code from sources whose license is incompatible with GPL-3.0-or-later: proprietary or decompiled code, code with no license, or GPL-2.0-*only* code. Register maps and protocol details taken from other open-source projects are fine as *facts*, but name the project in the pull request and in `NOTICE.md`, and write the code yourself.

Every source file starts with an SPDX line (`SPDX-License-Identifier: GPL-3.0-or-later`) and a copyright line. Keep that in new files; add your name to the copyright line of files you substantially write.

## Style

- `cargo fmt`-style formatting is welcome but the project does not enforce it yet.
- Comments should explain *why*, especially around hardware behaviour and workarounds.
- Keep the interface simple: few choices, clear words, no jargon without an explanation.

## Pull request checklist

- [ ] It builds with `cargo build --release` and `cargo test` passes.
- [ ] I tested it, and the pull request says on what hardware.
- [ ] No new network access (CFUC deliberately has none; see `PRIVACY.md`).
- [ ] New dependencies are permissively licensed. Run `tools/gen-third-party.ps1` and commit the updated `THIRD_PARTY_LICENSES.md`.
- [ ] I updated the README or `CHANGELOG.md` if behaviour changed.
