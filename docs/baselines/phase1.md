# Phase 1 CPU baseline

Date: 2026-11-13 · Rustium 0.2.0 · `cargo bench -p rustium-bench --bench cpu`
(release profile)

Hardware context: development machine of the project author, Windows,
x86-64. Absolute numbers are order-of-magnitude references for future
regression comparison only — cross-machine comparison is not valid.

Corpus: committed synthetic document, 100 block elements (h2 + wrapping
paragraph in a padded, backgrounded div), 320×480 viewport.

| Group                            | Median        |
|----------------------------------|---------------|
| `cpu/parse_html/100_blocks`      | ~290 µs       |
| `cpu/parse_css`                  | ~1.7 µs       |
| `cpu/style_recalc/100_blocks`    | ~36 µs        |
| `cpu/layout/100_blocks`          | ~159 µs       |
| `cpu/paint/100_blocks`           | ~9.8 ms       |
| `cpu/full_pipeline/100_blocks`   | ~89.5 ms      |

Observations (measured, not assumed):

- Paint dominates the stage times (~9.8 ms); the remainder of the
  full-pipeline group is dominated by PNG encoding of the ~100 tall
  canvas (the stage groups do not include PNG encoding).
- Style and layout are far from being bottlenecks at this document size.

These numbers are the first baseline. No performance targets are derived
from them; the next milestone re-measures and compares.
