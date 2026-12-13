# ADR-0039: Script-visible Event object

Date: 2026-12-13
Status: Accepted

## Context

In v0.1.0 script listeners received the event type as a string, and
callbacks ran after the DOM dispatch had finished. That meant
`preventDefault`/`stopPropagation` could not affect propagation, even
though the Rust `EventRegistry` supported both.

## Decision

1. `rustium-dom` gains `EventFlags` (a public snapshot) and
   `EventRegistry::dispatch_with_scripts`. Script listeners are marked
   as such and invoked synchronously at their exact place in the
   capture/bubble path. Existing Rust listeners and `dispatch` are
   unchanged.
2. `rustium-webapi` exposes an `Event` host object with `type`, `target`,
   `currentTarget`, `bubbles`, `cancelable`, `defaultPrevented`,
   `preventDefault()`, `stopPropagation()` and
   `stopImmediatePropagation()`. Properties are read-only.
3. Flags mutated by the script are applied back to the DOM event before
   the next listener runs, so propagation and default-action semantics
   are real, not cosmetic.
4. `DomState.events` moved into its own `Rc<RefCell<..>>` so dispatch
   releases the DOM borrow before a listener mutates the tree.
5. **Compatibility note:** the first argument of a script listener
   changes from a string to an `Event` object. `event.type` is the
   migration path. The event object is not a full DOM `Event`
   implementation (no `detail`, modifiers or timed flags).

## Consequences

- Tests cover event properties, `preventDefault` return value,
  `stopPropagation` across nodes and `stopImmediatePropagation` on one
  node.
- The Rust DOM registry keeps its existing behavior; no listener API is
  removed.
