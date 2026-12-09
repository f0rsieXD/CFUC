## What does this change, and why?

## How did you test it?

Say which hardware you tested on (board / chip / graphics card), or that it is a change that does not touch hardware.

## Checklist

- [ ] `cargo build --release` and `cargo test` pass.
- [ ] Anything that writes to hardware reads and restores the previous state, and refuses to write when the device does not match exactly.
- [ ] The safety rules (fan minimums, full speed near thermal limits, hand-back on exit) are unchanged or still honoured.
- [ ] No new network access (see PRIVACY.md).
- [ ] New dependencies are permissively licensed and `THIRD_PARTY_LICENSES.md` is regenerated (`tools/gen-third-party.ps1`).
- [ ] I wrote this myself or have the right to submit it under GPL-3.0-or-later, and I credited any project the protocol knowledge came from in `NOTICE.md`.
- [ ] README or CHANGELOG updated if behaviour changed.
