# Phase 9 querySelectorAll baseline (ADR-0024)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64.

Added `Value::Array` to `rustium-js` (native JS array via
`JsArray::from_iter`) and `document.querySelectorAll`. Same selector
engine as `querySelector`; document order; unsupported selectors return
an empty array.

Correctness gates: 11 `rustium-webapi` tests including length, indexing
and DOM mutation via `p.item[1]`; full workspace suite passes. No
benchmark claimed (linear walk, no profiling evidence).
