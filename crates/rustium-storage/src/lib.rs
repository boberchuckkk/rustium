//! `rustium-storage` — persistent storage.
//!
//! This crate owns data that outlives a single engine session: the HTTP
//! cache, cookie storage and future site storage (localStorage,
//! `IndexedDB`), backed by swappable storage implementations.
//!
//! **Owns**
//! - Storage backends and their traits, cache/cookie/site-data stores,
//!   eviction and quota policy.
//!
//! **Non-goals**
//! - Fetching resources (that is `rustium-network`).
//! - Any collection of user behavior data. Storage exists only for data
//!   sites explicitly store and for standard caching semantics.
//!
//! Phase 0 scaffold: no storage types are defined yet.

/// Version of the `rustium-storage` crate (equal to the workspace version).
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
