# Phase 9 baseline — flex layout

Date: 2026-11-18 — Rustium 0.2.0 — Windows x86-64, AMD Ryzen 5 5600.

`cargo bench -p rustium-bench --bench cpu` with reduced criterion
settings (`--sample-size 10 --warm-up-time 1 --measurement-time 2`).
Both benches lay out the **same four-item document**; the only
difference is `display: flex` / `display: grid` / `display: block`
on the container.

| Benchmark                  | Median    | Range             |
|----------------------------|-----------|-------------------|
| `cpu/layout/flex/4_items`  | ~6.34 µs  | 6.33 – 6.35 µs    |
| `cpu/layout/grid/4_items`  | ~6.46 µs  | 6.44 – 6.48 µs    |
| `cpu/layout/block/4_items` | ~2.90 µs  | 2.88 – 2.93 µs    |

Reading the comparison honestly:

- The ~2.2× cost of both new formatters is the intrinsic measurement
  pass: items are laid out once on a scratch builder to obtain their
  natural sizes and then again at final positions. This is the current
  implementation, not an intrinsic limit of the model.
- Grid uses the same measure-then-place pattern as flex; the small
  difference between them is noise at this sample size.
- Both numbers include font measurement and display-list construction;
  they are layout-only, not paint or full pipeline numbers.
- No target was set; the next milestone re-measures and compares.

Correctness gates (not performance claims): 19 `rustium-layout` tests,
including exact geometry assertions for row order, `space-between`,
`center`, column cross-axis alignment and grid row-major placement,
plus shell tests that render flex and grid pages to display lists and
PNGs.
