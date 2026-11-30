# ADR-0024: Phase 9 querySelectorAll + Array Value Bridge

Date: 2026-11-30
Status: Accepted

## Context

ADR-0022 shipped `querySelector`; it deferred `querySelectorAll`
because returning multiple host objects needs a JS array value at the
`rustium-js` boundary. That bridge is small: Boa's `JsArray` can be
constructed safely from a list of values.

## Decision

1. Add `Value::Array(Vec<Value>)` to the engine-neutral `rustium-js`
   `Value`, converted to a real JS `Array` in `to_boa`. No callback
   values can appear inside arrays at this boundary.
2. Expose `document.querySelectorAll(selector)` in `rustium-webapi`,
   reusing `rustium_css::parse_selector` and
   `rustium_style::selector_matches`, in document order. Unsupported
   selectors return an empty array.
3. No `forEach`-specific helper is added: JS arrays already support
   `length`, indexing, `for...of`, `.map`, etc.
4. No new dependency, no `unsafe`, CSP/DOM policy unchanged.

## Alternatives considered

- A custom `JsArray` host object — rejected; a native JS array is
  simpler and already tested in the engine.

## Consequences

- The array value variant is additive and backwards-compatible with
  existing callers (matches that reject `Value` variants would need a
  `Array` arm, which clippy enforces).
