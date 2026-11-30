# ADR-0022: Phase 9 Web API Breadth — querySelector

Date: 2026-11-30
Status: Accepted

## Context

Phase 9+ lists Web API breadth. Phase 6 shipped `getElementById`,
`createElement` and element attributes, but scripts cannot select by
class or tag. The engine already has a real CSS selector parser
(`rustium_css::parse_selector`) and matcher
(`rustium_style::selector_matches`), so exposing a subset costs no new
parser and no duplicated matching logic.

## Decision

1. Add `document.querySelector(selector)` returning the first matching
   element as a host object, or `null`.
2. Supported selector syntax is exactly what the CSS engine already
   parses and matches: type selectors, `#id`, `.class`, attribute and
   pseudo-class selectors supported by `rustium-style`, plus
   combinators. Unsupported syntax returns `null` (documented
   fail-soft; no invented selector engine).
3. Matching is scoped to the document tree in document order, skipping
   the document node itself.
4. No `querySelectorAll` (would require a JS array bridge), no
   `:scope`, and no selector caching in this slice.
5. The CSP/DOM policy is unchanged; querySelector never touches the
   network.

## Alternatives considered

- Implementing a small ad-hoc selector parser — rejected: duplicates
  existing, tested CSS machinery.
- Full DOM `ParentNode` mixin — out of scope.

## Consequences

- Scripts can use the same selectors authors already write in CSS.
- Dependency edge `rustium-webapi → rustium-css/rustium-style` is new
  but acyclic and documented in ARCHITECTURE.md.
- `querySelectorAll` and array returns remain future work.
