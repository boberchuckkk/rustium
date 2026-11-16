# Text pipeline

Status: Phase 4. Decision: ADR-0009 (supersedes ADR-0007's temporary
bitmap font). Owner crate: `rustium-text`; consumers: `rustium-layout`
(measurement), `rustium-renderer` (painting).

## Stage responsibilities

`rustium-text` owns everything both layout and the renderer must agree
on:

- **Font data**: the embedded Go Regular font (version 2.010), loaded
  once and shared. Provenance and license: `docs/dependencies.md`
  (§3a-1) and `crates/rustium-text/src/fonts/LICENSE`.
- **Metrics** (`metrics(font_size)`): scaled ascent, descent (positive
  magnitude) and line gap in CSS pixels. The CSS `normal` line height
  is `ascent + descent + line_gap`.
- **Measurement** (`advance(c, font_size)`, `measure(text, font_size)`):
  per-character hmtx advances summed over the run. No kerning, no
  shaping, no ligatures — each character is independent.
- **Missing glyphs**: `ab_glyph` maps uncovered characters to a sentinel
  glyph, discovered by probing an unmapped codepoint at load time.
  Uncovered characters advance **zero** and paint **nothing** — content
  is never synthesized.
- **Rasterization** (`Font::rasterize(c, font_size)`): an axis-aligned
  coverage buffer (0–255 per pixel) with the glyph's offset relative to
  the pen position (horizontally) and baseline (vertically).
  Deterministic: same character + size ⇒ same buffer.
- **Whitespace** (`collapse_whitespace`): ASCII whitespace runs collapse
  to single spaces.
- **Bidirectional groundwork** (`class_of`, `resolve_visual`): a minimal
  character-level UAX #9 subset (below).

`rustium-layout` measures with the metric API: it flattens a block
container's inline content into style-attributed word tokens, applies
`resolve_visual` per word, wraps greedily, and positions line boxes with
baseline alignment. `rustium-renderer` blits the coverage buffers,
modulating the text color's alpha by each pixel's coverage
(anti-aliasing).

## Inline layout model (`rustium-layout`)

- Block containers establish the formatting context. Their children are
  flattened in document order: text nodes become word tokens with the
  nearest element's computed style; `display: inline` subtrees recurse
  with their own style; block-level children become block breaks (the
  simplest form of CSS anonymous blocks: the inline run is flushed as an
  anonymous paragraph, the block is laid out in place, and inline flow
  continues after it).
- Whitespace processing crosses node boundaries: a collapsible
  whitespace run anywhere makes the next word space-prefixed; the line
  wrapper drops that space at line starts (and it never materializes at
  paragraph ends).
- Wrapping is greedy over word widths measured with the real font; the
  inter-word space is measured with the *following* word's font (and is
  painted by the following run, so painted width always matches
  measurement). Words wider than the line overflow without mid-word
  breaking.
- Line boxes take the maximum ascent/descent among the strut (the
  containing block's font) and the fragments; the line height is the
  tallest `normal` line height; the baseline sits at line top + maximum
  ascent. There is no `line-height` property yet (`normal` only), no
  `vertical-align` (baseline alignment only), no floats.
- Inline backgrounds, borders, paddings and margins are ignored in this
  phase.

## Bidirectional groundwork (character level)

A deliberately minimal UAX #9 subset, not conformance:

- Characters classify as `L` (strong left-to-right), `R` (strong
  right-to-left: Hebrew U+0590–05FF, Arabic U+0600–06FF and presentation
  forms) or `Neutral`.
- Neutrals resolve to the adjacent strong class; between two different
  strong classes (or at a boundary) they stay left-to-right.
- Contiguous right-to-left runs are reversed for visual order. Applied
  per word at the layout level; paragraph direction is always LTR in
  this phase.

Not implemented (honest gaps): embedding levels, paragraph direction
detection, paired-bracket rules, UAX #14 line-breaking interaction,
Arabic joining. Full UAX #9 is a later phase.

## Rendering path

`DisplayItem::Text { x, y, text, color, font_size }` positions a run at
its baseline. The renderer rasterizes each character at `font_size`,
rounds the glyph origin to whole pixels, blends coverage×alpha
source-over, and advances the pen by the measured advance — so
selection/geometry work later can trust that paint positions equal
measured positions.

## Known limits (measured)

- Kerning, complex scripts, ligatures, hyphenation, UAX #14 breaks and
  CJK line breaking are not implemented; per-character advances only.
- Characters outside the Go Regular coverage (Latin/Greek/Cyrillic)
  advance zero and paint nothing. In particular Hebrew/Arabic text
  (used by the bidi tests at the layout level) paints empty runs.
- Glyph rasterization is not cached between paints: re-rasterizing
  every glyph per paint is the dominant paint cost (see
  `docs/baselines/phase4.md`). A glyph cache is the recorded follow-up
  optimization.
- Font selection: exactly one embedded font; `font-family` is not
  implemented.
