# Phase 9 page session baseline (ADR-0027)

Date: 2026-12-06 — Rustium 0.2.0, Windows x86-64.

`PageSession` keeps one `ScriptRuntime` alive for a page so input can
dispatch DOM events without re-running scripts. The `window` command
tracks winit cursor position and dispatches left-button presses as
`click`, then repaints from the mutated DOM.

Correctness gates: 1 shell session unit test (click listener mutates
text and repaints), full workspace suite passes (0 failures).
Diagnostic `window` command was build-verified; interactive behaviour
requires a visible desktop window and was not automated here.

No benchmark claimed: repaint cost is already covered by the layout and
paint baselines; input dispatch is an event-queue operation.

The loopback integration server now uses hyper's own HTTP/1.1 server on
a Tokio runtime. The previous hand-written server was intermittently
cancelling connections under parallel test load; the replacement made
four consecutive full runs pass deterministically.
