# ADR-0048: Backend-neutral scroll containers

Date: 2026-12-14
Status: Accepted

## Context

P2 implemented overflow clipping only. `overflow: auto`/`scroll`
clipped like `hidden`, there was no scroll state, no scroll offsets,
no nested scrolling and no wheel integration.

## Decision

1. `rustium-layout::DisplayList` gains `ScrollContainer` records:
   client box, scrollable content box, current offset and the range of
   display items owned by descendants. The list retains unshifted
   `base_items` and `item_owners` so visible items and hit geometry
   can be rebuilt after any scroll change.
2. Scrolling is applied to the display list, not to a renderer.
   `DisplayList::scroll_by`/`set_scroll_offset` clamp the offset to
   the scrollable area, translate descendant items and rebuild the
   hit map. Software and GPU renderers keep consuming `items` and
   therefore remain byte-identical.
3. Static clipping (`overflow: hidden`) still happens during layout.
   Scroll containers defer clipping to `refresh_visible`, so content
   outside the client box can be revealed by scrolling.
4. Nested containers compose offsets by document order (outer first).
   Ranges include absolutely positioned descendants, so positioned
   content scrolls with its container.
5. `PageSession::scroll_at` selects the innermost scroll container
   under a cursor point, updates offsets and repaints while preserving
   offsets. The diagnostic window maps winit wheel deltas to pixels.
6. The document root is not a scroll container yet; wheel events over
   non-scrollable content do nothing (no fake scrolling).

## Alternatives considered

- GPU-side scrolling: rejected because it would duplicate clipping
  math in two backends and break byte parity.
- Recomputing full layout on every wheel event: rejected as expensive
  and unnecessary; geometry is already in the display list.

## Consequences

- Tests cover clipped content becoming visible, nested composition,
  hit-map refresh, session offset persistence and GPU parity after
  scrolling.
- Scroll propagation from the document, scrollbars and smooth
  scrolling are explicitly out of scope.
