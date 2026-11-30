# Phase 9 grid spanning baseline (ADR-0021)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64.

No benchmark claimed: sparse auto-placement scans an occupancy grid
sized by the document's item count and columns; no profiling evidence
suggests it is a hot path. Correctness gates: style test for span
parsing, layout test that a two-column span pushes the next item to
the third column and wraps following items to a new row, and the full
workspace suite with golden/GPU-parity tests for span=1 documents
(0 failures).

Supported: `grid-column: span N`, `grid-row: span N`; spans clamp to
the column count, no implicit columns, no dense packing, no line-based
placement. Row heights distribute a multi-row item's height evenly
across its rows.
