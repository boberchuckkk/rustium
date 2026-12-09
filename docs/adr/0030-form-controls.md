# ADR-0030: Phase 9 Checkbox and Radio State

Date: 2026-12-09
Status: Accepted

## Context

ADR-0023 added scripted clicks and `value` on inputs, but no boolean
control state. HTML checkboxes and radios are common in forms, and the
needed primitives (DOM attributes, click dispatch, host-object
properties) already exist.

## Decision

1. On a scripted `click()` of `<input type="checkbox">`, toggle the
   `checked` attribute before dispatching the DOM click event, so
   listeners observe the new state.
2. For `<input type="radio">`, set `checked` and clear it on all other
   radios with the same `name` inside the same document (exclusive
   group), then dispatch the click.
3. Element host objects gain `checked` / `setChecked` backed by the
   presence of the `checked` attribute; scripts can read and set state.
4. No native form submission, validation, selected-index for
   `<select>`, or keyboard/pointer interaction yet (documented limits).
5. No new dependency, no `unsafe`, no privacy-policy change.

## Alternatives considered

- A separate control-state arena — rejected: attributes are already
  the engine's DOM storage and survive repaint/snapshot paths.

## Consequences

- Scripts can exercise real form-state interactions in tests.
- State lives in the DOM tree, so layout/hit-testing see the same
  document the script mutates.
