//! `rustium-platform` — the platform abstraction layer.
//!
//! This crate isolates operating-system differences behind engine-neutral
//! traits: threads, timers, filesystem access, environment information and
//! (later) windowing/surface integration for the renderer.
//!
//! **Owns**
//! - Platform traits and their per-OS implementations, chosen at compile
//!   time (`cfg`-gated modules) or runtime.
//!
//! **Non-goals**
//! - Any web-platform behavior. This crate knows nothing about HTML, CSS
//!   or JavaScript.
//! - Embedding GUI toolkits; windowing is exposed through narrow traits
//!   only.
//!
//! **Portability rules**
//! - Shared engine code must not contain `cfg`-gated OS assumptions; all
//!   such differences are funneled into this crate.
//! - Targets: Windows 10/11 x64, Linux x64, macOS, Android (Android backends
//!   land in a later phase; the trait surface is designed for it).
//!
//! Phase 5 status: the [`window::WindowHost`] trait is the engine's only
//! windowing boundary (ADR-0010) — `rustium-renderer` consumes it to
//! create a GPU surface, without ever seeing a GUI toolkit. The
//! winit-backed implementation is feature-gated (`winit` feature) and
//! used by the test browser.

pub mod window;

pub use window::WindowHost;
#[cfg(feature = "winit")]
pub use window::WinitWindow;

/// Version of the `rustium-platform` crate (equal to the workspace version).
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
