//! `rustium-webapi` — the browser-facing Web API surface.
//!
//! This crate implements the Web-platform APIs exposed to scripts: the
//! spec-shaped object model (window, document, nodes, events, and later
//! fetch, storage, timers, etc.) bridged onto engine crates.
//!
//! **Owns**
//! - The public-to-scripts API objects and their binding layer on top of
//!   `rustium-js`, including their observable behavior per specifications.
//!
//! **Non-goals**
//! - Owning the script runtime (that is `rustium-js`).
//! - Engine internals: this crate orchestrates engine crates from the
//!   outside, per what specifications require it to expose.
//!
//! Phase 0 scaffold: no API objects are defined yet.

/// Version of the `rustium-webapi` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(
            crate::VERSION,
            rustium_core::VERSION,
            "workspace version lockstep"
        );
    }
}
