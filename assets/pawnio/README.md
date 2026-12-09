# PawnIO modules

These three files are **signed binary modules for the [PawnIO](https://pawnio.eu) kernel driver**. They are embedded into `CFUC.exe` (see `src/hw/pawnio.rs`) and loaded into the driver at run time. They are not built by this project: they are the signed binaries published by the PawnIO.Modules project, unmodified.

| File | Upstream source file | Copyright (from the source header) | SHA-256 |
| --- | --- | --- | --- |
| `LpcIO.bin` (18,076 bytes) | `LpcIO.p` | 2023 namazso | `b3896a1cab0d808fca31fe2ebcae045d59dac690da87b17c858bb8da357eb45e` |
| `AMDFamily17.bin` (10,652 bytes) | `AMDFamily17.p` | 2025 namazso | `dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91` |
| `SmbusPIIX4.bin` (42,404 bytes) | `SmbusPIIX4.p` | 2025 Steve-Tech | `91f9b4b1c39e3d399ce48477a89d8f6bd3e58a2241064a4daec3a1513dff56e5` |

- **Version:** PawnIO.Modules release **0.2.11** (`release_0_2_11.zip`).
- **Release page:** <https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.11>
- **Complete corresponding source code:** <https://github.com/namazso/PawnIO.Modules/tree/0.2.11> (the `.p` files named above and the shared `include` directory).
- **License:** GNU Lesser General Public License, version 2.1 or (at your option) any later version (`SPDX: LGPL-2.1-or-later`). The license text is in [`COPYING`](COPYING), the same file the upstream project ships.

CFUC as a whole is distributed under GPL-3.0-or-later. The LGPL allows a copy of the library to be distributed under the GPL's terms instead (LGPL-2.1, section 3), so the combination is consistent with both licenses. You can verify the files against the checksums above, or replace them with a newer signed release from the upstream project and rebuild.

The PawnIO **driver** itself is a separate, proprietary freeware program that is *not* part of CFUC; see `NOTICE.md`.
