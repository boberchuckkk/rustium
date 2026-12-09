# Phase 9 form controls baseline (ADR-0030)

Date: 2026-12-09 — Rustium 0.2.0, Windows x86-64.

Scripted `click()` now mutates native state before dispatching the DOM
event: checkboxes toggle `checked`; radios set `checked` and clear it on
other radios with the same `name` in the document. Host objects expose
`checked`/`setChecked` backed by the DOM attribute.

Correctness gates: 1 `rustium-webapi` test (checkbox toggle, radio
group exclusivity) plus the full workspace suite (0 failures). No
benchmark claimed. Not implemented: native submission, validation,
`select`, keyboard/pointer state sync (documented limits).
