// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Facts about the project itself. Everything that can be read from
//! `Cargo.toml` is read from there, so the repository address (for example)
//! lives in exactly one place.

pub const NAME: &str = "CFUC";
pub const FULL_NAME: &str = "Computer Fan Universal Controller";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub const ISSUES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");
pub const NEW_ISSUE_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new/choose");
pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
pub const SECURITY_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/security/advisories/new");
pub const CONTRIBUTING_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/CONTRIBUTING.md");
pub const LICENSE_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/LICENSE");
pub const NOTICE_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/NOTICE.md");
pub const THIRD_PARTY_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/THIRD_PARTY_LICENSES.md");
pub const PRIVACY_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/PRIVACY.md");
pub const ANTICHEAT_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "#anti-cheat-compatibility");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_comes_from_cargo_toml_and_links_are_well_formed() {
        assert_eq!(LICENSE, "GPL-3.0-or-later");
        assert!(REPOSITORY.starts_with("https://github.com/"), "{REPOSITORY}");
        assert!(!REPOSITORY.ends_with('/'));
        for url in [ISSUES_URL, NEW_ISSUE_URL, RELEASES_URL, SECURITY_URL, CONTRIBUTING_URL, LICENSE_URL, NOTICE_URL, THIRD_PARTY_URL, PRIVACY_URL, ANTICHEAT_URL] {
            assert!(url.starts_with(REPOSITORY), "{url}");
            assert!(!url["https://".len()..].contains("//"), "double slash in {url}");
        }
        assert!(!VERSION.is_empty() && !AUTHORS.is_empty());
    }
}
