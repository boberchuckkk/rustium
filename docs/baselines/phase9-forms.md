# Phase 9 forms groundwork baseline (ADR-0023)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64.

Element host objects now expose `value`/`setValue` (backed by the
`value` attribute) for `<input>` and `click()` for buttons. Scripted
clicks are queued during script execution and drained through the real
DOM `EventRegistry` with a hard bound of 32 events per script; recursive
clicks beyond that bound fail loudly.

Correctness gates: 10 `rustium-webapi` tests including a click handler
that changes an input value and text node, and an integration test that
runs a script with a click and verifies the resulting DOM. Full workspace
suite passes (0 failures). No benchmark claimed (event queue is small,
no profiling evidence).

Not implemented: native form submission, constraint validation, select,
checkbox state, keyboard/pointer input, persistent runtime in the
window command. These are future work.
