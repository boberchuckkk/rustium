//! `rustium-network` — resource loading.
//!
//! This crate fetches resources over the network for the engine: an
//! HTTP(S) fetch pipeline, cache interaction hooks and load balancing of
//! requests across the engine's async runtime.
//!
//! **Owns**
//! - The fetch pipeline, request/response representation, cache hooks,
//!   connection management policy.
//!
//! **Privacy constraints**
//! - No telemetry, no analytics, no background requests of any kind.
//!   Network traffic happens only in direct service of an explicit
//!   navigation or resource load requested by the document in the active
//!   session (see SECURITY.md).
//!
//! **Non-goals**
//! - Decoding of fetched content into DOM/CSS structures.
//! - Persistent storage itself (that is `rustium-storage`).
//!
//! Phase 0 scaffold. Candidate dependencies: `hyper`, `rustls` — to be
//! evaluated before adoption per docs/dependencies.md.

/// Version of the `rustium-network` crate (equal to the workspace version).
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
