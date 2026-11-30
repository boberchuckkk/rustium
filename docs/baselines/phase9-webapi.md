# Phase 9 Web API baseline (ADR-0022)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64.

`document.querySelector(selector)` now reuses the engine's existing
CSS selector parser and matcher instead of adding a second selector
implementation. Scripts can select by id, class, tag, attribute and
supported pseudo-classes; unsupported syntax returns `null`.

Correctness gates: 9 `rustium-webapi` tests including a querySelector
DOM-mutation test and an unsupported-selector test; full workspace
suite passes (0 failures). No benchmark claimed: querySelector walks
the document linearly, and there is no profiling evidence that it is a
hot path. `querySelectorAll` (array bridge) remains future work.
