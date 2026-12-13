# ADR-0043: Overflow clipping

Date: 2026-12-13
Status: Accepted

## Context

Content could paint outside its box. `overflow` was unsupported, so
clipping and scroll containers could not be expressed.

## Decision

1. CSS/style accept `visible` (initial), `hidden`, `auto` and `scroll`.
2. The layout builder records each element's content box and applies a
   post-pass that intersects descendant `Rect`/`Image` geometry with
   the content boxes of clipping ancestors. Empty items are dropped
   before the hit map is built.
3. `auto` and `scroll` currently clip like `hidden`; scrollbars and
   scrolling are **not** implemented and must not be claimed.
4. Text clipping is approximate: a run is kept or dropped by the
   center of its estimated box, not clipped per glyph. This is
   documented and deterministic for both paint backends.

## Consequences

- Tests verify that a tall child is clipped by a short `overflow:
  hidden` box and that `visible` is unchanged.
- Display item shape is unchanged, so GPU/software parity is
  preserved.
