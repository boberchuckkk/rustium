# ADR-0016: Phase 9 Grid Layout Subset

Date: 2026-11-20
Status: Accepted (continuation of the Phase 9+ layout track after
ADR-0015)

## Context

The owner approved flex layout as the first Phase 9+ slice and then
asked to continue. The remaining layout-model bullet is grid. The
engine now has a working intrinsic-measurement helper and a single-line
flex formatter; grid is the natural next step because it reuses both
without touching paint, script or network boundaries.

## Decision

1. Add `Display::Grid` and a computed `grid-template-columns` value
   reduced to an **equal-column count** (`Vec<1fr>`).
   Supported syntax: `repeat(N, 1fr)` and `N` × `1fr` tokens. Any other
   track syntax falls back to a single column (documented fail-soft
   simplification; unknown *directives* are never silently invented as
   new features).
2. Implement one implicit-row grid in `rustium-layout`: children are
   placed row-major into `N` equal columns of width
   `(content_width - gaps) / N`; each row's height is the maximum
   intrinsic height of its items; `gap` is not implemented (documented).
3. Automatic placement only: no `grid-row`/`grid-column`, no named
   areas, no spanning, no dense packing, no absolute positioning.
4. Reuse `measure_intrinsic` and `layout_block` from ADR-0015 so
   display-list paint ordering, text and GPU/software parity stay
   unchanged.
5. Tests assert exact cell geometry for 2- and 3-column documents;
   a benchmark measures grid layout against flex on the same document.
6. No new dependency, no `unsafe`, no privacy-policy change.

## Alternatives considered

- **Full CSS Grid** — placement algorithms and intrinsic track sizing
  would dominate the phase and cannot be honestly verified with the
  current box model; deferred.
- **Images/media next** — would require a new `DisplayItem` and a GPU
  compositor image path to preserve the byte-parity gate; larger than
  this slice.

## Consequences

- Grid is real and testable for the common equal-column case; complex
  track syntax is intentionally not claimed.
- Track widths derive from real font metrics and the container's
  content width; row heights from measured item heights.
- Future grid work must keep within `rustium-layout`; no renderer
  changes are allowed for layout semantics.
