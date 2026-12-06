# ADR-0027: Persistent Page Session and Pointer Input

Date: 2026-12-06
Status: Accepted

## Context

ADRs 0012/0023 created a `ScriptRuntime` per page load, but dropped it
after running inline scripts. As a result, scripted clicks and event
listeners cannot be exercised from the live `window` command, even
though hit-testing (ADR-0018) and scripted clicks (ADR-0023) exist.

This slice closes that gap by keeping one runtime alive for the page
session, so winit mouse input can dispatch real DOM events without
re-running scripts (which would double-register listeners).

## Decision

1. New `rustium_shell::PageSession` owns the parsed DOM state, one
   `ScriptRuntime`, and the current rendered page. Scripts run once at
   construction; `load` is dispatched once.
2. `PageSession::repaint(viewport)` recomputes styles/layout/paint from
   the *current* tree without executing scripts again.
3. `PageSession::click_at(x, y)` uses `DisplayList.hits` (ADR-0018) to
   resolve coordinates to a DOM node, dispatches a `click` event through
   `EventRegistry`, and repaints. The hit test is host-side; no
   script-provided coordinates are trusted.
4. The `window` command tracks cursor position from winit
   `CursorMoved`, dispatches left-button `MouseInput` (Pressed) as
   `click_at`, and re-presents. DPR stays 1 (ADR-0010 limitation).
5. No image loading in the session path yet (the `script` command
   keeps the ADR-0017 resolver path); documented limit.
6. No `unsafe`, no new dependency, no privacy-policy change.

## Alternatives considered

- Re-running scripts on each event — rejected: double-registration
  and different DOM state.
- A full browser UI with address bar/tabs — out of scope for the
  diagnostic binary.

## Consequences

- Live window clicks finally exercise the same script listeners as
  `ScriptRuntime::execute` (ADR-0023).
- The session type is reusable by a future browser application as
  the engine-side page lifecycle object.
- Event-loop refactor is confined to `apps/rustium-test-browser`.
