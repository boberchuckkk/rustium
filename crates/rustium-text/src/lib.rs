//! `rustium-text` — the text stage: font data, metrics and measurement.
//!
//! This crate owns the embedded font and everything both layout and the
//! renderer must agree on: scaled font metrics, per-character advances,
//! run measurement, whitespace processing, character-level
//! bidirectional groundwork and glyph rasterization primitives.
//!
//! **Owns**
//! - The embedded font (see `fonts/` for provenance and license),
//!   measurement ([`measure`]), line metrics ([`metrics`]),
//!   whitespace processing ([`collapse_whitespace`]), bidi groundwork
//!   ([`bidi`]) and glyph rasterization ([`RasterizedGlyph`]).
//!
//! **Non-goals**
//! - Line breaking policy (that is `rustium-layout`: break
//!   opportunities are a layout concern).
//! - Text shaping: no kerning, no complex scripts, no ligatures —
//!   per-character advances only (ADR-0009 documents this limit and its
//!   re-evaluation trigger).
//! - Painting: the renderer consumes [`RasterizedGlyph`] coverage; this
//!   crate never touches a canvas.
//!
//! Phase 4 status: proportional metrics from the embedded Go Regular
//! font via `ab_glyph`; characters without glyphs advance zero and
//! paint nothing (never synthesized).

/// Version of the `rustium-text` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The embedded system font: Go Regular, version 2.010, vendored from
/// `golang/image@41969df76e82aeec85fa3821b1e24955ea993001` (BSD-3; see
/// `fonts/LICENSE` and `docs/dependencies.md` for provenance).
static FONT_BYTES: &[u8] = include_bytes!("fonts/Go-Regular.ttf");

pub mod bidi;
mod font;
mod whitespace;

pub use bidi::{BidiClass, class_of, resolve_visual};
pub use font::{Font, LineMetrics, RasterizedGlyph, advance, font, line_height, measure, metrics};
pub use whitespace::collapse_whitespace;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_api_smoke() {
        // The re-exports of every submodule compose: measure via `font`,
        // visual order via `resolve_visual`, processing via
        // `collapse_whitespace`.
        assert!(measure("Hi", 16.0) > 0.0);
        assert!(line_height(16.0) > 0.0);
        assert_eq!(collapse_whitespace(" a\n b "), "a b");
        assert_eq!(class_of(' '), BidiClass::Neutral);
        assert_eq!(resolve_visual("ab"), "ab");
    }
}
