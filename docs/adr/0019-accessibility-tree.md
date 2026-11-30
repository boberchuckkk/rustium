# ADR-0019: Phase 9 Accessibility Tree Groundwork

Date: 2026-11-30
Status: Accepted

## Context

Phase 9+ lists accessibility tree groundwork. The engine now has two
prerequisites: DOM ownership of painted rects (`DisplayList.hits`,
ADR-0018) and computed styles that can hide subtrees (`display: none`).
A real accessibility API needs focus, platform adapters and a full
screen-reader contract; that is a much larger phase. This ADR scopes an
honest, testable *groundwork* slice: a derived tree of roles, names and
bounds for the content that is actually painted.

## Decision

1. New module `rustium_layout::a11y` builds an `AccessibilityTree`
   from `Tree`, `StyleTree` and `DisplayList`. No new crate or
   dependency.
2. Roles are derived from element names: `Document`, `Heading` (h1–h6),
   `Paragraph`, `Link` (a with href), `Button`, `Image`, `TextBlock`
   (inline text containers), `Generic` (other painted elements).
3. Names come from `aria-label` (when present), `alt` for images, or
   the concatenated text of painted descendants. Empty names stay
   empty — no invented labels.
4. Bounds are the union of that node's painted hit rects; unpainted
   nodes are omitted (no fake tree entries).
5. Children follow DOM order but include only painted nodes; the tree
   is a snapshot, not a live view.
6. The diagnostic binary gains `a11y <file>` to print the derived
   tree. No Web API exposure, platform AT bridge or focus model is
   claimed in this slice.

## Alternatives considered

- **Full ATK/UIAutomation bridge** — requires a browser application
  and OS bindings; out of scope for the UI-free engine.
- **DOM-only traversal** — rejected: would report hidden or unpainted
  content and drift from painted geometry.

## Consequences

- Scripts and future browser applications can consume one derived tree
  instead of re-walking layout output.
- Hidden (`display: none`) content is absent by construction.
- Later phases must extend this type rather than build a second
  accessibility model; focus/expanded/value states are future work.
