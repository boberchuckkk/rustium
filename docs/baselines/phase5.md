# Phase 5 GPU baseline (compositor paint)

Date: 2026-11-17 — Rustium 0.2.0 — `cargo bench -p rustium-bench`
(release profile)

Hardware context: development machine of the project author — Windows,
x86-64, AMD Ryzen 5 5600, NVIDIA GeForce RTX 5060 (wgpu Vulkan backend).
Absolute numbers are order-of-magnitude references for future regression
comparison only — cross-machine comparison is not valid.

Measurement note (honesty): these runs used `--sample-size 10
--warm-up-time 1 --measurement-time 2` instead of criterion's defaults.
The default-settings run of the full suite exceeded a practical time
budget on this machine; the reduced settings still produce a median over
10 samples and the two benches below ran under *identical* settings, so
their ratio is directly comparable. Compare with `docs/baselines/phase4.md`
(default settings) only at the order-of-magnitude level.

## GPU paint vs software paint, 100-block corpus (320×480)

`gpu/paint/100_blocks` measures the full `GpuRenderer::paint` frame:
instance building + scanline bucketing + glyph-atlas upload + compute
dispatch + `copy_texture_to_buffer` readback + host de-padding. Adapter
and device acquisition are startup cost, excluded (setup in the bench
harness).

| Benchmark                 | Median    | Range                  |
|---------------------------|-----------|------------------------|
| `gpu/paint/100_blocks`    | ~5.9 ms   | 5.77 – 6.13 ms         |
| `cpu/paint/100_blocks`    | ~32.1 ms  | 31.9 – 32.2 ms         |
| `cpu/full_pipeline/100_blocks` | ~143 ms | (re-run, same settings) |

Reading the comparison honestly:

- The ~5.4× ratio is paint-path-only and includes the host readback
  that the software path does not pay; a present-to-screen path would
  not pay it either. Do not extrapolate the ratio to the whole
  pipeline: layout (~1.2 ms) and parsing dominate the front end.
- `cpu/paint` re-measured ~32 ms here vs ~46.8 ms in the Phase 4
  baseline (default criterion settings, same machine). The delta is
  measurement settings + run-to-run variance, not a claimed
  improvement; no software-raster change landed in Phase 5.
- No per-stage GPU breakdown (dispatch vs upload vs readback) was
  measured yet; the bench reports the frame total. Recorded as
  follow-up instrumentation, not implemented in Phase 5.
- No performance targets are derived from these numbers; the next
  milestone re-measures and compares.
