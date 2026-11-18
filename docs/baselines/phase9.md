# Phase 9 baseline — flex layout

Date: 2026-11-18 — Rustium 0.2.0 — Windows x86-64, AMD Ryzen 5 5600.

`cargo bench -p rustium-bench --bench cpu` with reduced criterion
settings (`--sample-size 10 --warm-up-time 1 --measurement-time 2`).
Both benches lay out the **same four-item document**; the only
difference is `display: flex` vs `display: block` on the container.

| Benchmark                  | Median    | Range             |
|----------------------------|-----------|-------------------|
| `cpu/layout/flex/4_items`  | ~6.21 µs  | 6.20 – 6.24 µs    |
| `cpu/layout/block/4_items` | ~2.84 µs  | 2.83 – 2.84 µs    |

Reading the comparison honestly:

- The ~2.2× cost is the intrinsic measurement pass: flex items are
  laid out once on a scratch builder to obtain their natural sizes and
  then again at their final positions. This is the current
  implementation, not an intrinsic limit of the model.
- Both numbers include font measurement and display-list construction;
  they are layout-only, not paint or full pipeline numbers.
- No target was set; the next milestone re-measures and compares.

Correctness gates (not performance claims): 17 `rustium-layout` tests,
including exact geometry assertions for row order, `space-between`,
`center` and column cross-axis alignment, plus a shell test that
renders a flex page to a display list and PNG.
