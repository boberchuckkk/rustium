# ADR-0009: Phase 4 text pipeline — a `rustium-text` crate, `ab_glyph`, and the embedded Go Regular font

Date: 2026-11-16
Status: Accepted

## Context

Phase 4 (ROADMAP) requires inline boxes, text measurement, line
breaking, character-level bidirectional groundwork, and text rendering
through a real font backend. ADR-0007 documented the Phase 1 embedded
5x7 monospace bitmap font as a temporary stand-in to be replaced here.

The font pipeline is cross-cutting: layout needs *measurements*
(advance widths, ascent/descent, line metrics) and the renderer needs
*rasterized glyphs*. Two crates must agree on the same font data, so
the font cannot live solely in either of them.

## Decision

1. **New crate `rustium-text`** owns the font data, font metrics,
   text measurement, whitespace processing, character-level bidi
   groundwork and glyph rasterization primitives. `rustium-layout`
   measures with it; `rustium-renderer` paints with it. (Crate-map
   amendment to ADR-0002's structure: one stage per crate — text is the
   stage between style and geometry.)
2. **Font backend: `ab_glyph` 0.2** — a pure-Rust OpenType loader,
   scaler and rasterizer (no_std-capable core, actively maintained by
   Alex Butler, license Apache-2.0 — inside the ADR-0006 allow-list).
   It provides outline rasterization with per-pixel coverage, which the
   software raster blends deterministically. No shaping engine yet:
   per-character advances from the font's hmtx tables, no kerning,
   no complex scripts (documented limits below).
3. **Embedded font: Go Regular (Go fonts version 2.010)**, vendored
   from `golang/image@41969df76e82aeec85fa3821b1e24955ea993001`
   (`font/gofont/goregular/data.go`), license BSD-3 — matches the
   dependency allow-list, permitting redistribution with notice.
   The font is embedded via `include_bytes!` in `rustium-text` with a
   LICENSE file and provenance (source commit, SHA-256) recorded in
   `docs/dependencies.md`. Proportional metrics (not monospace);
   Latin/Greek/Cyrillic coverage — scripts outside the font render as
   nothing (advance 0), never synthesized.
4. **Inline layout model (documented simplifications):** block
   containers establish block formatting contexts; their inline content
   (text runs and `display: inline` subtrees) is flattened into
   style-attributed word tokens and greedily wrapped into line boxes.
   Baseline alignment only (no `vertical-align`), no floats, no
   line-height property yet (`normal` = scaled ascent + descent + gap
   of the embedded font), inline backgrounds/paddings/margins ignored
   (a block child inside an inline element forces a block break, CSS
   anonymous-block behavior in its simplest form).
5. **Line breaking:** greedy, break opportunities at ASCII whitespace
   only (no UAX #14 classes, no hyphenation, no CJK breaks). Words
   wider than the line overflow without mid-word breaking (Phase 1
   rule kept).
6. **Bidirectional groundwork (character level):** a minimal UAX #9
   subset — characters classify as L (left-to-right), R (right-to-left)
   or neutral; neutral characters resolve to the adjacent strong
   direction; contiguous R runs are reversed for visual order within a
   line. No embedding levels beyond single-level, no paired brackets,
   no UAX #14. This is groundwork, not conformance; RTL-only or
   mixed-direction *paragraphs* behave identically to LTR text
   (no paragraph direction yet).

## Alternatives considered

- **`fontdue`** — strong rasterizer, but slower release cadence and a
  narrower maintenance surface than `ab_glyph`'s owner; `ab_glyph` also
  separates loading/scaling (needed by layout) from rasterization
  (needed by the renderer) exactly along the crate boundary we want.
- **Full shaping (`harfrust`/`swash`)** — correct for complex scripts
  but premature: the engine has no text-input path, no font selection,
  and no locale handling yet. Revisit when complex-script content
  matters (recorded as the re-evaluation trigger).
- **`rusttype`** — the predecessor of `ab_glyph`; less maintained.
- **Keeping the bitmap font for layout and adding a real font only in
  the renderer** — rejected: two metric sources would disagree and the
  golden tests would pin a lie.

## Consequences

- Layout measures real proportional text; golden images change
  (regenerated and recorded in `docs/baselines/phase4.md`).
- `Display::Inline` becomes a real computed value; the UA stylesheet
  gains the standard inline defaults (`a`, `em`, `strong`, `span`, …).
- Kerning, shaping, complex scripts and full bidi are honest gaps,
  listed in `docs/text.md`, not silent failures: characters without
  glyphs advance zero and paint nothing.
- A text benchmark baseline lands in `rustium-bench` and is recorded.
