# Phase 9 gap baseline (ADR-0020)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64, Ryzen 5 5600.
Reduced criterion settings (`--sample-size 10 --warm-up-time 1
--measurement-time 2`). Both benches lay out the same four-item flex
document in the same run; the only difference is `gap: 8px`.

| Benchmark                       | Median   | Range            |
|---------------------------------|----------|------------------|
| `cpu/layout/flex/4_items`       | ~8.15 µs | 8.07 – 8.23 µs   |
| `cpu/layout/flex_gap/4_items`   | ~7.93 µs | 7.78 – 8.08 µs   |

Reading honestly: the ranges overlap; there is no measurable gap
overhead at this sample size. Earlier runs reported ~6.3 µs for the
no-gap bench, so absolute times drift between sessions — only the
same-run comparison is meaningful here. The property adds one f32
per container and a few arithmetic operations; no claim beyond the
measurement is made.

Correctness gates: style test for `gap: 8px`, layout test asserting
extra main-axis space between flex items and a second grid row with
gaps; full workspace suite passes (0 failures). Documents with gap=0
(goldens, GPU parity) are byte-identical to the previous build.
