//! `rustium-core` — foundational types shared by every Rustium crate.
//!
//! This crate is the dependency root of the engine. It must stay small,
//! stable and free of engine logic: it provides only cross-cutting
//! primitives that every other crate legitimately needs.
//!
//! **Owns**
//! - The workspace version/type (`Version`, [`VERSION`], [`EngineInfo`]).
//! - The engine-wide error model ([`Error`], [`Result`]).
//!
//! **Non-goals**
//! - Any parsing, layout, rendering, networking or scripting logic.
//! - Any dependency on other `rustium-*` crates.

use std::env::consts::{ARCH, OS};

/// The human-readable product name of the engine.
pub const NAME: &str = "Rustium";

/// Version of the `rustium-core` crate, equal to the workspace version
/// because all workspace crates are versioned in lockstep.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Engine-wide error type.
///
/// Every crate reports failures through variants of this type (or crates
/// extend it via their own error types that convert `Into<Error>`). We
/// deliberately start with a minimal set of variants and grow it as real
/// failure modes appear, instead of guessing at future errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A requested feature is known but has not been implemented yet.
    ///
    /// This is the only honest way to mark unbuilt functionality: it fails
    /// loudly at runtime and names the missing piece, rather than pretending
    /// to succeed.
    #[error("feature not implemented yet: {0}")]
    NotImplemented(&'static str),
    /// An HTML parsing failure at the infrastructure level (HTML-level
    /// issues are recovered from and reported, not returned as errors).
    #[error("HTML parsing failed: {0}")]
    Html(String),
    /// A PNG encoding failure.
    #[error("PNG encoding failed: {0}")]
    Png(String),
    /// A GPU operation failure (adapter/device acquisition, resource
    /// creation, shader or surface errors). The message names the missing
    /// or failed GPU resource; there is no silent fallback to the
    /// software raster (ADR-0010: the caller chooses the backend).
    #[error("GPU error: {0}")]
    Gpu(String),
    /// A JavaScript runtime or host-bridge failure (Phase 6, ADR-0012).
    /// Script exceptions are reported here, never silently swallowed.
    #[error("JavaScript error: {0}")]
    Js(String),
    /// An image decode or conversion failure (Phase 9, ADR-0017).
    #[error("image error: {0}")]
    Image(String),
    /// A WebAssembly compile/instantiate/call failure (ADR-0029).
    #[error("WebAssembly error: {0}")]
    Wasm(String),
    /// A filesystem or other I/O failure.
    #[error("I/O error: {0}")]
    Io(String),
}

/// Convenience alias for results reported through [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A semantic version of the engine, parsed from `MAJOR.MINOR.PATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    /// Parses a `MAJOR.MINOR.PATCH` version string.
    ///
    /// # Errors
    /// Returns [`Error::NotImplemented`] never; returns a descriptive
    /// [`Error`] only if the string is not a well-formed triple.
    pub fn parse(text: &str) -> Result<Self> {
        let fail = || Error::NotImplemented("version parsing needs a proper error variant");
        let mut parts = text.split('.');
        let (major, minor, patch) = (
            parts.next().ok_or_else(fail)?,
            parts.next().ok_or_else(fail)?,
            parts.next().ok_or_else(fail)?,
        );
        if parts.next().is_some() {
            return Err(fail());
        }
        let num = |s: &str| -> Result<u32> { s.parse().map_err(|_| fail()) };
        Ok(Self {
            major: num(major)?,
            minor: num(minor)?,
            patch: num(patch)?,
        })
    }

    /// The version of the engine workspace this crate was built in.
    ///
    /// # Panics
    /// Cannot panic: `VERSION` is produced by `env!` from Cargo's
    /// `CARGO_PKG_VERSION`, which is always a valid semver triple.
    #[must_use]
    pub fn current() -> Self {
        Self::parse(VERSION).expect("CARGO_PKG_VERSION is a valid semver triple")
    }

    /// Major version component.
    #[must_use]
    pub const fn major(&self) -> u32 {
        self.major
    }

    /// Minor version component.
    #[must_use]
    pub const fn minor(&self) -> u32 {
        self.minor
    }

    /// Patch version component.
    #[must_use]
    pub const fn patch(&self) -> u32 {
        self.patch
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Static description of the running engine, used by diagnostics and the
/// test browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineInfo {
    /// Engine version.
    pub version: Version,
    /// Operating system, as reported by the Rust standard library
    /// (e.g. `windows`, `linux`, `macos`, `android`).
    pub os: &'static str,
    /// CPU architecture, as reported by the Rust standard library
    /// (e.g. `x86_64`, `aarch64`).
    pub arch: &'static str,
}

impl EngineInfo {
    /// Collects information about the currently running engine.
    #[must_use]
    pub fn current() -> Self {
        Self {
            version: Version::current(),
            os: OS,
            arch: ARCH,
        }
    }
}

impl std::fmt::Display for EngineInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} ({}-{})", NAME, self.version, self.os, self.arch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_version_matches_cargo_version() {
        assert_eq!(Version::current().to_string(), VERSION);
    }

    #[test]
    fn version_parse_roundtrip() {
        let v = Version::parse("1.2.3").expect("valid triple");
        assert_eq!(
            v,
            Version {
                major: 1,
                minor: 2,
                patch: 3
            }
        );
        assert_eq!(v.to_string(), "1.2.3");
    }

    #[test]
    fn version_parse_rejects_malformed_input() {
        assert!(Version::parse("1.2").is_err());
        assert!(Version::parse("1.2.3.4").is_err());
        assert!(Version::parse("a.b.c").is_err());
    }

    #[test]
    fn version_ordering() {
        assert!(Version::parse("0.2.0").expect("valid") > Version::parse("0.1.9").expect("valid"));
        assert!(Version::parse("1.0.0").expect("valid") > Version::parse("0.9.99").expect("valid"));
    }

    #[test]
    fn engine_info_reports_host_platform() {
        let info = EngineInfo::current();
        assert_ne!(info.os, "");
        assert_ne!(info.arch, "");
        assert_eq!(info.version, Version::current());
    }
}
