# ADR-0044: Named grid areas and dense auto-flow

Date: 2026-12-13
Status: Accepted

## Context

Grid placement was limited to equal columns, row-major auto-placement
and `span N`. Named template areas and dense packing were missing.

## Decision

1. `grid-template-areas` is parsed as quoted rows of area names.
   `GridAreas` validates rectangular rows and exposes area bounds.
2. `grid-area: name` places an item into the named area's cells.
3. `grid-auto-flow: row dense` backfills earlier holes; the default
   `row` uses a row-major cursor. Explicit named placements advance the
   sparse cursor.
4. Named grid lines (`grid-column: start / end`) remain unsupported;
   `docs/limitations.md` must say so.

## Consequences

- Tests cover area placement, rectangular bounds, dense backfilling and
  the unchanged sparse row-major tests.
- Existing sparse placement behavior is preserved.
