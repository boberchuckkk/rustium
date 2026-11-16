//! `rustium-js` — JavaScript integration behind an abstraction layer.
//!
//! This crate owns the script runtime of the engine. It hides the chosen
//! JavaScript engine (primary candidate: `SpiderMonkey` via maintained Rust
//! bindings) behind an in-crate abstraction, so the rest of Rustium
//! depends only on `rustium-js` types.
//!
//! **Owns**
//! - Runtime/realm lifecycle, value representation, host object and host
//!   function registration, job queue integration.
//!
//! **Non-goals**
//! - Implementing a JavaScript interpreter from scratch.
//! - Defining the Web API surface itself (that is `rustium-webapi`); this
//!   crate only provides the mechanism to expose host objects.
//!
//! Phase 0 scaffold. The integration strategy, candidate evaluation and
//! risk register live in `docs/js-integration.md` and ADR-0003.

/// Version of the `rustium-js` crate (equal to the workspace version).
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
