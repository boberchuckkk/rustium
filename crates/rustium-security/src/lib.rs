//! `rustium-security` — the security architecture.
//!
//! This crate owns the security-relevant machinery of the engine: the
//! origin model, policy enforcement points (CSP hooks), sandbox
//! boundaries between engine components, and the security decisions the
//! fetch pipeline consults.
//!
//! **Owns**
//! - Origin/URL security types, enforcement point traits, permission
//!   gating used by other crates.
//!
//! **Non-goals**
//! - Reimplementing crypto primitives; mature audited libraries are
//!   preferred (evaluation per docs/dependencies.md).
//! - Browser-UI-level security UX (prompts, indicators).
//!
//! Phase 0 scaffold: no security types are defined yet. The overall
//! policy lives in SECURITY.md.

/// Version of the `rustium-security` crate (equal to the workspace version).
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
