# ADR-0038: DOM collections and mutation APIs

Date: 2026-12-13
Status: Accepted

## Context

The v0.1.0 Web API audit listed `classList`, `children`, `NodeList`,
`insertBefore` and `remove` as missing. Existing DOM crates already
owned mutation and cycle rejection; the bridge only needed to expose
them without duplicating policy.

## Decision

1. `classList` is a secondary host bridge over the `class` attribute:
   `add`, `remove`, `toggle` and `contains`. The attribute remains the
   single source of truth.
2. `children` returns a `Value::NodeList`: a host object with `length`,
   `item(i)` and numeric index properties. Collections are **static
   snapshots**; later DOM mutations do not change an already returned
   list. This is documented rather than presented as a live collection.
3. `insertBefore` validates the sibling's parent and calls
   `Tree::can_append` before `append_before_sibling`, so cycles fail
   loudly. `remove` detaches the target through `Tree::detach`.
4. `querySelectorAll` keeps its existing array shape to avoid a
   breaking change; the new `NodeList` shape is used by `children` only.
5. All new objects use separate host handles and registered shapes; no
   engine type escapes into engine crates and no `unsafe` is used.

## Consequences

- Tests cover class operations, static collection semantics, numeric
  indexing, insert order, removal and cycle rejection.
- `DOMTokenList` parsing is deliberately whitespace-only; DOM namespace
  APIs remain out of scope.
