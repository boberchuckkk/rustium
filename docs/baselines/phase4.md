# Phase 4 CPU baseline (text pipeline)

Date: 2026-11-16 — Rustium 0.2.0 — `cargo bench -p rustium-bench --bench
cpu` (release profile)

Hardware context: development machine of the project author, Windows,
x86-64. Absolute numbers are order-of-magnitude references for future
regression comparison only — cross-machine comparison is not valid.

## Text primitives (ADR-0009 stage)

Input: a 95-character paragraph; rasterization of one glyph at 16px.

| Benchmark                     | Median      |
|-------------------------------|-------------|
| `cpu/text/measure_paragraph`  | ~3.56 µs    |
| `cpu/text/collapse_whitespace`| ~409 ns     |
| `cpu/text/bidi_resolve_visual`| ~1.47 µs    |
| `cpu/text/line_metrics`       | ~32.7 ns    |
| `cpu/text/rasterize_glyph`    | ~3.49 µs    |

## Pipeline stages, 100-block corpus (320×480)

| Group                          | Phase 4 median | Phase 1 baseline |
|--------------------------------|----------------|------------------|
| `cpu/parse_html/100_blocks`    | ~442 µs        | ~290 µs          |
| `cpu/parse_css`                | (not re-run)   | ~1.7 µs          |
| `cpu/style_recalc/100_blocks`  | ~113 µs        | ~36 µs           |
| `cpu/layout/100_blocks`        | ~1.62 ms       | ~159 µs          |
| `cpu/paint/100_blocks`         | ~46.8 ms       | ~9.8 ms          |
| `cpu/full_pipeline/100_blocks` | ~205 ms        | ~89.5 ms         |

Reading the comparison honestly:

- The text-attributable deltas are **layout** (~10×: per-character
  proportional measurement replaced per-character-count bitmap math) and
  **paint** (~4.8×: anti-aliased glyph rasterization replaced solid
  blocks). Both were expected to grow; they were not performance targets.
- The corpus and codebase also grew during Phases 2–3 (larger UA
  stylesheet, richer selector matching), so `parse_html` and
  `style_recalc` moved for reasons unrelated to Phase 4; they were not
  re-baselined per phase until now.
- The dominant paint cost is glyph rasterization repeated per paint
  (~3.5 µs per glyph). The measured follow-up is a glyph cache in
  `rustium-text`; recorded as future work, not yet implemented.
- No performance targets are derived from these numbers; the next
  milestone re-measures and compares.
