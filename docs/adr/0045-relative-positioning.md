# ADR-0045: Relative positioning groundwork

Date: 2026-12-13
Status: Accepted

## Context

There was no `position` property or offsets. The box model could not
express the common relative-offset case.

## Decision

1. CSS parses `position: static|relative|absolute` and lengths for
   `top`/`right`/`bottom`/`left`.
2. The style stage resolves offsets against the containing block
   supplied by the shell (`left`/`right` against width, `top`/`bottom`
   against height).
3. `position: relative` shifts the painted box and its descendants
   without changing normal flow. `absolute` is parsed but treated as
   static; it must not be claimed as implemented.
4. Unknown values fail soft to `static`/zero.

## Consequences

- Tests cover parsed offsets and a painted relative shift.
- Absolute positioning, floats and stacking contexts remain future work.
