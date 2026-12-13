# ADR-0042: Flex grow, shrink, basis and wrap

Date: 2026-12-13
Status: Accepted

## Context

Flex layout placed items at intrinsic sizes with equal gaps. Authored
flex layouts commonly rely on `flex-grow`, `flex-shrink`, `flex-basis`
and `flex-wrap`.

## Decision

1. CSS parses non-negative numbers for `flex-grow`/`flex-shrink`,
   any implemented length for `flex-basis`, and `nowrap`/`wrap` for
   `flex-wrap`. Unknown values are ignored (fail-soft).
2. Computed style stores these values with initial values `0`, `1`,
   `None` and `nowrap`.
3. Row containers compute a flex base size from `flex-basis` or the
   intrinsic size, distribute positive free space by grow factors and
   negative free space by shrink factors weighted by base size.
4. `flex-wrap: wrap` packs row items greedily into lines; each line
   has its own cross size and `justify-content`/`align-items` pass.
5. Column containers keep auto height and therefore no free main
   space; wrapping there is not implemented and documented.

## Consequences

- Tests cover grow, shrink, basis and multi-line wrapping.
- Existing golden/render tests remain green because defaults do not
  change single-line intrinsic placement.
