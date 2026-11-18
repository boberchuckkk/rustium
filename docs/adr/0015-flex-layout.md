# ADR-0015: Phase 9 Flex Layout Subset

Date: 2026-11-18
Status: Accepted (project owner selected flex layout as the first
Phase 9+ slice)

## Context

Phase 9+ lists several independent tracks. The owner chose flex layout
first: it extends the existing block/inline engine with a visibly
testable model that reuses the current display list and font metrics,
requires no new dependencies and keeps the zero-unsafe/privacy policy
unchanged.

The current engine (ADR-0009) lays out block containers by flattening
inline content into word tokens and wrapping them greedily. There is no
box-size resolution beyond "auto width fills parent", no intrinsic
sizing API and no flex formatting context.

## Decision

1. Add `Display::Flex` plus computed properties `flex-direction` (row,
   column, `*-reverse` are rejected as unsupported), `justify-content`
   (`flex-start`, `center`, `flex-end`, `space-between`) and
   `align-items` (`stretch`, `flex-start`, `center`, `flex-end`).
   Unsupported keywords fall back to a documented initial value **and**
   are reported by the CSS parser as accepted idents (no new parse
   errors), matching the engine's existing "documented simplification"
   policy.
2. Implement a single-line flex container in `rustium-layout`:
   - children in document order with `display != none` are flex items;
   - main-axis sizes come from a deterministic intrinsic measurement
     pass (text advance + padding/margins; background rectangles are
     *not* used for intrinsic width because they span the available
     width in this engine);
   - free space is distributed by `justify-content`; cross-axis
     placement by `align-items`; `stretch` stretches item background
     rectangles only (text stays at its natural position — documented);
   - no wrapping, no ordering, no `flex-grow`/`flex-shrink`/`flex-basis`,
     no absolute/fixed positioning.
3. Reuse `layout_block` for each item so backgrounds, text runs,
   bidirectional groundwork and GPU/software parity stay identical.
4. Tests assert exact display-list geometry for row/column plus
   justification/alignment cases; a benchmark measures flex layout
   over a fixed document (no performance claim without data).
5. MSRV, dependencies, `unsafe_code = "forbid"` and privacy invariants
   are unchanged.

## Alternatives considered

- **Full flexbox (grow/shrink/wrap/baseline)** — large enough to
  dominate the phase and hard to verify honestly with the current
  box model; deferred.
- **Grid first** — no existing two-axis abstraction to build on; flex
  is the natural next step.

## Consequences

- The subset is deliberately small and fail-soft on unsupported
  keywords; `docs/css.md` records exactly which values are real.
- Intrinsic measurement is an estimate based on real font metrics,
  not a full CSS intrinsic-sizing algorithm; golden tests pin results.
- Future phases must keep flex geometry inside the display list; no
  renderer-specific layout code is allowed.
