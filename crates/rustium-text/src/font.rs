//! Font access: the embedded font, scaled metrics, measurement and
//! glyph rasterization.
//!
//! Coordinates are CSS pixels. Rasterization is deterministic: the same
//! character at the same size always yields the same coverage buffer
//! (no hinting is applied; `ab_glyph` rasterizes the raw outlines).
//!
//! Missing-glyph detection: `ab_glyph`'s [`ab_glyph::Font::glyph_id`]
//! maps characters the font does not cover to a fixed sentinel glyph
//! (the `.notdef` id). The sentinel is discovered by probing an
//! unmapped codepoint at load time and stored, so coverage checks are a
//! single comparison and never depend on the probe point afterwards.

// Pixel math here converts between scaled f32 geometry and pixel-grid
// integers. Values are bounded by the canvas size (well within f32's
// exact-integer range), so casting is the honest primitive; determinism
// is pinned by unit tests and the golden-image tests.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::sync::OnceLock;

use ab_glyph::{Font as _, FontVec, Glyph, GlyphId, PxScale, ScaleFont as _, point};

/// A loaded font. Construction validates the font file and discovers
/// the missing-glyph sentinel; measurement and rasterization are
/// infallible afterwards.
pub struct Font {
    inner: FontVec,
    /// The glyph id `glyph_id` reports for characters the font does not
    /// cover. Real glyphs never compare equal to it (see the tests).
    missing_id: GlyphId,
}

static FONT: OnceLock<Font> = OnceLock::new();

/// The embedded system font (loaded once, shared).
///
/// # Panics
/// Panics if the embedded font bytes are invalid — impossible for the
/// committed asset (its SHA-256 is pinned in `docs/dependencies.md` and
/// the load is exercised by the unit tests).
#[must_use]
pub fn font() -> &'static Font {
    FONT.get_or_init(|| {
        Font::from_bytes(crate::FONT_BYTES).expect("embedded font is valid (pinned by SHA-256)")
    })
}

/// A private-use noncharacter codepoint: unmapped by every real font,
/// so `glyph_id`'s answer for it is the missing-glyph sentinel
/// (typically the `.notdef` glyph 0).
const UNMAPPED_PROBE: char = '\u{10FFFF}';

impl Font {
    /// Loads a font from its file bytes.
    ///
    /// # Errors
    /// Returns an error when the bytes are not a parseable TrueType or
    /// OpenType font.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let inner = FontVec::try_from_vec(bytes.to_vec())
            .map_err(|error| format!("invalid font data: {error}"))?;
        let missing_id = inner.glyph_id(UNMAPPED_PROBE);
        Ok(Self { inner, missing_id })
    }

    /// The font's design units per em (Go Regular: 2048).
    #[must_use]
    pub fn units_per_em(&self) -> f32 {
        self.inner.units_per_em().unwrap_or(0.0)
    }

    /// Whether the font covers `c` with a real glyph.
    #[must_use]
    pub fn is_covered(&self, c: char) -> bool {
        self.inner.glyph_id(c) != self.missing_id
    }

    /// Scaled accessor at `font_size` (CSS pixels per em).
    fn scaled(&self, font_size: f32) -> ab_glyph::PxScaleFont<&FontVec> {
        self.inner.as_scaled(PxScale::from(font_size))
    }
}

/// Vertical line metrics at a given font size, in CSS pixels.
///
/// `descent` is reported as a positive magnitude (distance below the
/// baseline); the CSS `normal` line height is `ascent + descent +
/// line_gap`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineMetrics {
    /// Distance above the baseline.
    pub ascent: f32,
    /// Distance below the baseline (positive).
    pub descent: f32,
    /// Extra inter-line distance.
    pub line_gap: f32,
}

impl LineMetrics {
    /// The CSS `normal` line height for these metrics.
    #[must_use]
    pub fn line_height(&self) -> f32 {
        self.ascent + self.descent + self.line_gap
    }
}

/// Scaled line metrics for the system font at `font_size`.
///
/// Non-finite or non-positive sizes clamp to a minimal usable size
/// (layout never feeds one, but measurement must be total).
#[must_use]
pub fn metrics(font_size: f32) -> LineMetrics {
    let font = font();
    let scale = font.scaled(sane_size(font_size));
    LineMetrics {
        ascent: scale.ascent(),
        descent: -scale.descent(),
        line_gap: scale.line_gap(),
    }
}

/// The CSS `normal` line height at `font_size` (convenience for layout).
#[must_use]
pub fn line_height(font_size: f32) -> f32 {
    metrics(font_size).line_height()
}

/// The horizontal advance of one character at `font_size`.
///
/// Characters without a glyph (outside the font's coverage) advance
/// zero: content is never synthesized.
#[must_use]
pub fn advance(c: char, font_size: f32) -> f32 {
    let font = font();
    if !font.is_covered(c) {
        return 0.0;
    }
    let size = sane_size(font_size);
    let id = font.inner.glyph_id(c);
    font.scaled(size).h_advance(id)
}

/// The width of a run of text at `font_size`: the sum of per-character
/// advances (no kerning, no shaping; see the crate docs).
#[must_use]
pub fn measure(text: &str, font_size: f32) -> f32 {
    let font = font();
    let scaled = font.scaled(sane_size(font_size));
    text.chars()
        .filter(|&c| font.is_covered(c))
        .map(|c| scaled.h_advance(font.inner.glyph_id(c)))
        .sum()
}

/// A rasterized glyph: an axis-aligned coverage buffer and the offset of
/// its top-left corner relative to the glyph's origin (the pen position
/// horizontally, the baseline vertically), in CSS pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct RasterizedGlyph {
    /// Horizontal offset of the coverage grid's left edge.
    pub offset_x: f32,
    /// Vertical offset of the coverage grid's top edge (negative: most
    /// glyphs extend above the baseline).
    pub offset_y: f32,
    /// Coverage grid width in pixels.
    pub width: u32,
    /// Coverage grid height in pixels.
    pub height: u32,
    /// Per-pixel alpha coverage, row-major, 0 (transparent) to 255
    /// (fully covered).
    pub coverage: Vec<u8>,
}

impl Font {
    /// Rasterizes one character at `font_size` against an origin at
    /// (0, 0) (pen x, baseline y). Returns `None` when the font does not
    /// cover the character or the character has no ink (e.g. space).
    #[must_use]
    pub fn rasterize(&self, c: char, font_size: f32) -> Option<RasterizedGlyph> {
        if !self.is_covered(c) {
            return None;
        }
        let size = sane_size(font_size);
        let glyph = Glyph {
            id: self.inner.glyph_id(c),
            scale: PxScale::from(size),
            position: point(0.0, 0.0),
        };
        let outlined = self.inner.outline_glyph(glyph)?;
        let bounds = outlined.px_bounds();
        let width = bounds.width().ceil().max(0.0) as u32;
        let height = bounds.height().ceil().max(0.0) as u32;
        let mut coverage = vec![0u8; (width as usize) * (height as usize)];
        let mut any = false;
        outlined.draw(|x, y, value| {
            if x >= width || y >= height {
                return;
            }
            any = true;
            let index = (y as usize) * (width as usize) + (x as usize);
            let value = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            // Maximum-coverage wins (outline regions may be drawn twice).
            if value > coverage[index] {
                coverage[index] = value;
            }
        });
        if !any {
            return None; // Blank glyph (e.g. space).
        }
        Some(RasterizedGlyph {
            offset_x: bounds.min.x,
            offset_y: bounds.min.y,
            width,
            height,
            coverage,
        })
    }
}

/// Clamps a font size to a finite, positive value (measurement and
/// rasterization must be total functions).
fn sane_size(font_size: f32) -> f32 {
    if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_loads_and_measures() {
        let font = font();
        assert!(font.units_per_em() > 0.0);
        // "Hi" is wider than "i" and non-zero.
        let hi = measure("Hi", 16.0);
        assert!(hi > 0.0);
        assert!(hi > measure("i", 16.0));
        // Missing glyphs advance zero and never panic.
        assert_eq!(advance('\u{4e2d}', 16.0), 0.0); // CJK not in Go Regular
        assert_eq!(measure("a\u{4e2d}b", 16.0), measure("ab", 16.0));
    }

    #[test]
    fn measure_matches_sum_of_advances() {
        for size in [8.0, 16.0, 23.5] {
            for text in ["hello world", "Привет", "a\u{05d0}b"] {
                let expected: f32 = text.chars().map(|c| advance(c, size)).sum();
                let actual = measure(text, size);
                assert!(
                    (actual - expected).abs() < 0.001,
                    "measure({text:?}, {size}) = {actual}, advance sum = {expected}"
                );
            }
        }
    }

    #[test]
    fn metrics_scale_with_font_size() {
        let small = line_height(12.0);
        let large = line_height(24.0);
        assert!(small > 0.0);
        assert!(large > small);
        let m = metrics(16.0);
        assert!(m.ascent > 0.0);
        assert!(m.descent > 0.0);
        assert!((m.line_height() - (m.ascent + m.descent + m.line_gap)).abs() < 1e-3);
    }

    #[test]
    fn glyph_rasterization_is_deterministic() {
        let a = font().rasterize('H', 16.0).expect("H rasterizes");
        let b = font().rasterize('H', 16.0).expect("H rasterizes");
        assert_eq!(a, b);
        assert!(a.width > 0 && a.height > 0);
        assert!(a.coverage.iter().any(|&v| v > 0));
        // Missing glyphs do not rasterize.
        assert!(font().rasterize('\u{4e2d}', 16.0).is_none());
    }

    #[test]
    fn latin_and_cyrillic_have_glyphs() {
        // Go Regular covers Latin and Cyrillic.
        assert!(font().rasterize('A', 16.0).is_some());
        assert!(font().rasterize('Ж', 16.0).is_some());
        // Hebrew is not covered (bidi tests work at the layout level).
        assert!(font().rasterize('\u{05d0}', 16.0).is_none());
    }

    #[test]
    fn space_advances_without_rasterizing() {
        let space = measure(" ", 16.0);
        assert!(space > 0.0, "space has an advance");
        assert!(font().rasterize(' ', 16.0).is_none(), "space has no ink");
    }

    #[test]
    fn glyph_extends_above_the_baseline() {
        // 'H' is a capital letter: its ink starts above the baseline.
        let h = font().rasterize('H', 16.0).expect("H rasterizes");
        assert!(h.offset_y < 0.0);
        // The bottom of the ink reaches (near) the baseline.
        let bottom = h.offset_y + h.height as f32;
        assert!(bottom.abs() < 4.0);
    }
}
