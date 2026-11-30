# ADR-0021: Phase 9 Grid Item Spanning

Date: 2026-11-30
Status: Accepted

## Context

ADR-0016 implemented equal-column grid with automatic row-major
placement and documented omission of spanning. `grid-column: span N`
and `grid-row: span N` are common enough to close with a small, exact
algorithm on top of the existing occupancy model.

## Decision

1. Add computed `column_span: u32` and `row_span: u32` (initial 1),
   parsed from `grid-column: span N` / `grid-row: span N`. Unsupported
   syntax falls back to 1 (documented fail-soft).
2. Placement becomes cursor-based with an occupancy grid of
   `columns` columns: skip occupied cells, place an item at the first
   free cell whose `column_span` columns and `row_span` rows are free;
   mark them occupied; advance the cursor. Spans clamp to the column
   count (documented: no implicit-column creation).
3. Row heights are measured from the items contributing to each row,
   including multi-row items (height distributed evenly across their
   rows — documented simplification).
4. `gap` (ADR-0020) applies between columns/rows as before.
5. Tests assert exact positions for column spans, row spans and
   occupancy skipping; the full golden/GPU-parity suite must stay green
   for span=1 documents.

## Alternatives considered

- Full CSS Grid line-based placement / named areas — out of scope.
- Dense packing — deferred (`grid-auto-flow: dense` is not parsed).

## Consequences

- One more computed field pair; no renderer change, no new dependency,
  no `unsafe`, no privacy impact.
- Auto-placement is deterministic and matches CSS sparse packing for
  the supported subset.
