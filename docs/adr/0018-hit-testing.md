# ADR-0018: Phase 9 Hit-Testing and Scroll Model

Date: 2026-11-21
Status: Accepted

## Context

Phase 9+ lists scrolling, hit-testing and accessibility groundwork.
The engine now has layout geometry (display list rects) and a DOM event
registry but no way to ask "which element is at (x, y)?" or to shift
content. The diagnostic browser has a real window (Phase 5), so a
minimal input model is useful without inventing a full UI.

## Decision

1. **Geometry source:** hit-testing uses layout output, not DOM
   heuristics. A new `rustium_layout::HitMap` maps painted rects back
   to their owning DOM nodes; `layout_with_images` optionally builds
   it. Text rects are merged into the nearest enclosing element rect
   so a click on text targets its element.
2. **API:** `rustium-webapi::element_from_point(&HitMap, x, y)` returns
   the topmost node (document order, last match wins = painted last).
   `scroll_by(dx, dy)` updates a scroll offset in `DomState` and
   produces a translated display list on the next layout.
3. **Input:** the diagnostic `window` command forwards mouse clicks
   and wheel events to `ScriptRuntime::dispatch_event` with a
   script-visible `MouseEvent`-style object (`clientX/clientY` carried
   as arguments). No new DOM event class is claimed.
4. **No hit-testing on GPU-specific data:** the hit map is built from
   the same display list both paint paths consume, so it is
   backend-independent (ADR-0005/0010).
5. Documented limits: no CSS `overflow`, no transform/paint-order
   tricks, no touch/pointer events, no iframes, no scrolling on the
   root element via CSS (`overflow` is not implemented).

## Alternatives considered

- **DOM-tree rectangle walk** — rejected: duplicates layout rules and
  would drift from the painted geometry.
- **Full pointer-event model** — out of scope; this slice is the
  groundwork for forms/accessibility.

## Consequences

- Script can react to clicks on real painted geometry; the test
  browser can show a live click response without a fake event.
- Scroll is a host-side offset applied at paint time; later CSS
  overflow work can reuse the same `HitMap` with clipped rects.
- No new dependency and no `unsafe`; privacy/CSP gates unchanged.
