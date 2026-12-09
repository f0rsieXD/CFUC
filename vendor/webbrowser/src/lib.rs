// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Local stand-in for the `webbrowser` crate.
//!
//! egui only ever calls `webbrowser::open(url)` (when a hyperlink is
//! clicked). The real crate is replaced for two reasons:
//!
//! * its Windows backend needs `shlwapi` import libraries that the
//!   self-contained GNU toolchain cannot provide, and
//! * CFUC runs elevated, and the real crate would start the browser with
//!   administrator rights. Handing the link to the already-running Explorer
//!   shell opens it at the user's normal privilege level instead.

use std::io;
use std::path::PathBuf;
use std::process::Command;

/// Opens an `http://` or `https://` link in the default browser.
pub fn open(url: &str) -> io::Result<()> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let is_web = lower.starts_with("https://") || lower.starts_with("http://");
    // Anything else (files, shell verbs, other schemes) is refused: an
    // elevated program must not launch arbitrary targets from link text.
    if !is_web || url.chars().any(|c| c.is_control() || c == '"') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "only web links can be opened"));
    }
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "SystemRoot is not set"))?;
    Command::new(PathBuf::from(root).join("explorer.exe")).arg(url).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn refuses_everything_but_web_links() {
        for bad in ["", "file:///C:/Windows/System32/cmd.exe", "C:\\Windows\\notepad.exe", "ms-settings:", "https://a\"b", "javascript:alert(1)"] {
            assert!(super::open(bad).is_err(), "{bad}");
        }
    }
}
