# ADR-0007: Phase 1 Text Rendering with an Embedded Monospace Bitmap Font

Date: 2026-11-13
Status: Accepted (deliberate Phase 1 temporary; replaced in Phase 4)

## Context

The Phase 1 goal is a minimal text page pipeline (HTML subset → pixels).
Rendering text requires a font, but Phase 1 has no text stack: no font
loading, no shaping, no sub-pixel rasterization. The options were:

1. **Embed a real font and a rasterizer now** — pulls in font parsing
   (candidate: a font crate), glyph rasterization with anti-aliasing, and
   shaping concerns that belong to the Phase 4 text stack. High cost,
   none of it needed to validate the pipeline.
2. **Third-party bitmap font data** — small runtime cost, but the glyph
   data would be an unauditable binary blob in-tree and another licensing
   surface to document.
3. **Self-authored 5×7 monospace bitmap font** — 95 printable-ASCII
   glyphs stored as string art (`X` = lit pixel), fully reviewable in
   source form, zero dependencies, deterministic rasterization.

## Decision

Phase 1 renders text with a self-authored 5×7 monospace bitmap font
(`rustium-renderer/src/font.rs`):

- Coverage: printable ASCII (U+0020–U+007E), 95 glyphs; other characters
  are skipped by the renderer (they advance the pen but paint nothing).
- Representation: string art rows in source — no binary assets, diffable
  and reviewable.
- Scale: glyphs render as integer `scale × scale` pixel blocks, where
  `scale = round(font_size / 8)` clamped to ≥ 1; metrics live in
  `rustium-layout/src/metrics.rs` so layout and the renderer agree
  without the renderer knowing about CSS.
- No anti-aliasing; painting is deterministic so golden-image tests
  reproduce exactly.

## Known tradeoffs (documented, accepted for Phase 1)

- ASCII only: non-Latin text is invisible. Acceptable because Phase 1
  test content is ASCII; the limitation is visible and loud, not silent.
- Monospace metrics: wrapping is approximate, not typographically
  correct.
- One fixed glyph set: font sizes map to integer scales (jagged
  progression), no hinting.
- Known glyph quirks: several glyphs are crude (e.g. `s` is minimal but
  legible after the 2026-11-13 fix); correctness bar is "readable at
  scale 1–4", not typographic quality.

## Consequences

- Phase 1 ships with zero font dependencies; the text stack (Phase 4)
  will introduce real font loading (candidate: a font parsing crate),
  shaping, and metrics, replacing `font.rs` and `metrics.rs` wholesale.
- Golden-image tests pin the current glyphs: any glyph change is a
  reviewed, visible change.
- The renderer's API (`draw_text`) already takes text + color + scale,
  so the Phase 4 replacement does not change the layout↔renderer
  contract (ADR-0005).
