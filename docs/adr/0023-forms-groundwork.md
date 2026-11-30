# ADR-0023: Phase 9 Forms Groundwork — form controls and scripted clicks

Date: 2026-11-30
Status: Accepted

## Context

Phase 9+ lists forms and hit-testing/input groundwork. Scripts can
already register click handlers and dispatch DOM events from Rust
(ADR-0012), but they cannot trigger a click themselves, and `<input>`
has no script-visible value. Real pointer input in the live window
requires a persistent `ScriptRuntime` refactor, which is deferred;
this slice covers the engine-side primitives that such input will use.

## Decision

1. Element host objects gain:
   - `value` / `setValue` for `<input>` (backed by the `value` attribute;
     no live form-value model yet),
   - `click()` which queues a DOM `click` event on the target node.
2. After each script execution, `ScriptRuntime` drains queued clicks
   through `EventRegistry::dispatch` with a hard bound (32 events per
   script) to prevent recursive-click loops from hanging the engine.
3. Event listeners receive the event type as their first argument and
   `this` bound to the target (existing behavior, ADR-0012).
4. No native form submission, constraint validation, `<select>`,
   checkbox state, keyboard/pointer input, or persistent runtime in the
   window command. These are future work and fail loudly if requested.
5. Tests use inline scripts that click a button and verify a text node
   and an input value changed. No new dependency, no `unsafe`, no
   network.

## Alternatives considered

- Wiring winit mouse input first — rejected: needs a persistent
  runtime and a focus model; larger than this slice.
- Exposing `HTMLElement.click` on all elements — deferred to keep the
  supported surface narrow (button/input only).

## Consequences

- Scripts can exercise a form-like interaction entirely through the
  engine API; a future pointer-input layer only has to queue the same
  click event.
- The 32-event bound is an explicit safety limit, not a claim of full
  loop protection.
