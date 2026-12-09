# License overrides

Some crates (the egui family, clipboard-win, profiling, winapi-x86_64-pc-windows-gnu) do not ship their license files inside the package published on crates.io. `tools/gen-third-party.ps1` uses the copies here instead. They were downloaded verbatim from the upstream repositories on 2026-12-09:

- `egui/LICENSE-MIT`: https://raw.githubusercontent.com/emilk/egui/0.31.1/LICENSE-MIT
- `egui/LICENSE-APACHE`: https://raw.githubusercontent.com/emilk/egui/0.31.1/LICENSE-APACHE
- `clipboard-win/LICENSE`: https://raw.githubusercontent.com/DoumanAsh/clipboard-win/HEAD/LICENSE
- `profiling/LICENSE-MIT`: https://raw.githubusercontent.com/aclysma/profiling/HEAD/LICENSE-MIT
- `profiling/LICENSE-APACHE`: https://raw.githubusercontent.com/aclysma/profiling/HEAD/LICENSE-APACHE
- `winapi-x86_64-pc-windows-gnu/LICENSE-MIT`: https://raw.githubusercontent.com/retep998/winapi-rs/HEAD/LICENSE-MIT
- `winapi-x86_64-pc-windows-gnu/LICENSE-APACHE`: https://raw.githubusercontent.com/retep998/winapi-rs/HEAD/LICENSE-APACHE

Mapping (crate -> folder): ecolor, eframe, egui, egui_glow, egui-winit, emath, epaint -> `egui`; the others use their own name.
