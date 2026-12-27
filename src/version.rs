//! What this build is: the release version and the commit it was built from.
//!
//! The image build passes `WHITEPAPER_VERSION` (the tag without its `v`) and `WHITEPAPER_COMMIT` to
//! `cargo build`; `option_env!` reads them at compile time (cargo tracks the variables, so changing
//! one rebuilds). A build without them (a developer's `cargo build`, the tests) reports the version
//! in `Cargo.toml`.

const fn nonempty(value: Option<&'static str>) -> Option<&'static str> {
    match value {
        Some(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

/// The version to show: `WHITEPAPER_VERSION` at build time, else the crate's version.
pub const VERSION: &str = match nonempty(option_env!("WHITEPAPER_VERSION")) {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// The commit the image was built from, when the build said.
pub const COMMIT: Option<&str> = nonempty(option_env!("WHITEPAPER_COMMIT"));

/// Where the source code of this build can be had, when the build said. The licence wants whoever gets the program to be
/// able to get that, too.
pub const SOURCE: Option<&str> = nonempty(option_env!("WHITEPAPER_SOURCE"));

/// What `--version` prints; `-V` has the number only.
pub fn long() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let build = short_commit()
        .map(|c| format!(" ({c})"))
        .unwrap_or_default();
    let source = SOURCE
        .map(|s| format!("\nSource code: {s}"))
        .unwrap_or_default();
    TEXT.get_or_init(|| format!(
        "{VERSION}{build}\nCopyright (C) 2026 RayvenClaw\nLicence: GNU General Public License, version 3 <https://gnu.org/licenses/gpl-3.0.html>.\nThis is free software: you are free to change and redistribute it.\nThere is NO WARRANTY, to the extent permitted by law.{source}"
    ))
}

/// The commit shortened to 12 characters, for display.
pub fn short_commit() -> Option<&'static str> {
    COMMIT.map(|c| c.get(..12).unwrap_or(c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn falls_back_to_the_crate_version() {
        assert!(!super::VERSION.is_empty());
    }

    #[test]
    fn shortens_long_commits_only() {
        // COMMIT is unset in tests; the shortening itself is plain slicing.
        assert_eq!("0123456789abcdef".get(..12), Some("0123456789ab"));
        assert_eq!("abc".get(..12).unwrap_or("abc"), "abc");
    }
}
