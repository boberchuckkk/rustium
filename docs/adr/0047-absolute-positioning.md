# ADR-0047: Absolute positioning, containing blocks and paint order

Date: 2026-12-14
Status: Accepted

## Context

P2 added `position: static|relative|absolute` parsing and relative
offsets, but `absolute` behaved as static. P5 requires containing-block
resolution, inset handling, auto margins where applicable, interaction
with overflow clipping and deterministic hit testing.

## Decision

1. `rustium-css` accepts `margin: auto` and the four individual
   `margin-*: auto` properties as `Value::MarginAuto`. Mixed
   `auto`/length shorthands are ignored (fail soft) and documented.
2. `rustium-style` stores `inset_specified` and `margin_auto` beside
   resolved `inset`, so an explicit zero is distinguishable from an
   omitted inset.
3. `rustium-layout` defers absolutely positioned boxes from normal
   flow. After the regular tree is laid out, a bounded second pass
   (256 items) lays them out in document order. Their paint order is
   therefore after in-flow content; `z-index` and true stacking
   contexts are not implemented.
4. Containing block: nearest ancestor with `position != static`, using
   its padding box; otherwise the viewport. The padding box is
   recorded during the ancestor's normal/absolute layout.
5. Insets: `left`/`right` and `top`/`bottom` resolve against the
   containing block. When only the far side is specified, the box is
   anchored from that edge. With both insets and a definite size,
   `margin: auto` splits the remaining space equally on that axis.
6. With both horizontal insets and no declared width, used width is
   the remaining containing-block space. Auto height with `top`+
   `bottom` still uses content height (documented limitation).
7. Overflow: absolute descendants are clipped by any ancestor with
   non-visible `overflow`, as with other descendants. Clipping is
   computed before the hit map is built, so hit testing sees final
   geometry.
8. `position: fixed` and `sticky` remain unsupported and fail soft to
   static; they need viewport anchoring, scroll state and lifecycle
   work (separate ADR).

## Alternatives considered

- Full CSS 2.1 absolute positioning including auto-height resolution
  against both insets: rejected as out of scope for this milestone.
- Adding `z-index` now: rejected because it would require a stacking
  context model across display list and both rendering backends.
- Painting absolute boxes inline during normal traversal: rejected
  because the containing block's dimensions are not known yet.

## Consequences

- Display item shape is unchanged; software and GPU renderers consume
  the same ordered list, preserving byte parity.
- Hit map is built after the absolute pass, so overlapping absolute
  boxes win hit tests.
- Tests cover nearest-positioned ancestor, right anchoring, auto
  margins, paint order and hit precedence; existing golden/parity
  tests must remain green.
