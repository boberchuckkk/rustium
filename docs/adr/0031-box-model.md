# ADR-0031: Phase v0.1.0 Box Model Subset

Date: 2026-12-10
Status: Accepted

## Context

The v0.1.0 audit (`docs/audit/V0.1.0_AUDIT.md`) identified the CSS box
model as the highest-value compatibility gap: margin and padding were
implemented, but `width`, `height`, `border` and `box-sizing` were not.
Layout currently uses auto width for every block.

## Decision

1. Support absolute `px` lengths for `width`, `height` and
   `border-width`; a single `Color` for `border-color`; and
   `box-sizing: content-box | border-box`. Unsupported units or
   keywords are ignored by the CSS parser (existing fail-soft policy).
2. Computed style gains `width`, `height`, `border_width`,
   `border_color` and `box_sizing`. Initial values: `None`, `None`, 0,
   transparent, `content-box`.
3. Used width:
   - `None` (auto): fill available content width minus margin, padding
     and border (existing behavior plus border);
   - `Some(w)` + `content-box`: `w` is the content width;
   - `Some(w)` + `border-box`: content width is `w - padding - border`,
     clamped to zero.
   In all cases the used width is clamped to the available space; no
   horizontal scrolling exists yet.
4. Used height: auto from content, or the declared height with the
   same box-sizing rule. Declared height can be smaller than content;
   overflow is not implemented (documented).
5. Painting: a border-color rectangle is emitted behind the
   background rectangle; both cover margin/padding/border geometry.
6. No shorthand `border: 1px solid red`, no per-side border widths,
   no `min-width`/`max-width`, no percentage/relative units.
   These remain documented limitations.

## Alternatives considered

- Full CSS 2.1 box model — too large for this milestone; the subset
  covers the common authored case and is testable exactly.

## Consequences

- Default documents (no new properties) are byte-identical; golden
  and GPU-parity tests must remain green.
- Public `ComputedStyle` gains fields (additive). Existing struct
  literals outside the crate would need new fields, so this is checked
  by the workspace build.
