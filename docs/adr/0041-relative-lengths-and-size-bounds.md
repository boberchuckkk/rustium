# ADR-0041: Relative lengths and size bounds

Date: 2026-12-13
Status: Accepted

## Context

CSS values were px-only. That made responsive layouts impossible and
left `min-width`/`max-width`/`min-height`/`max-height` unsupported.

## Decision

1. `rustium-css` adds `Length { value, unit }` with `px`, `%`, `em`
   and `rem`, plus `parse_length_value`. Existing px-only `parse_length`
   remains for callers that need it.
2. `rustium-style` resolves relative lengths during recalc using a
   `ResolveContext` supplied by the caller: percentages use the
   containing block dimension, `em` the parent font size and `rem`
   the root font size. `recalc` keeps a default context for existing
   tests; the shell passes the viewport.
3. `min-*`/`max-*` are resolved the same way and applied in layout
   through `ComputedStyle::clamp_width`/`clamp_height`.
4. Percentages resolve against the viewport/containing block supplied
   by the shell; nested percentage-containing-block behavior is not
   implemented and must not be claimed.

## Consequences

- Tests cover parsing, resolution with an explicit context and
  min/max clamping reaching the display list.
- Computed styles stay used-value pixels; layout needs no new unit
  arithmetic.
