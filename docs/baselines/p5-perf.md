# P5-0: reproducible layout performance baseline and root cause

Date: 2026-12-14. Hardware: Windows x86-64, AMD Ryzen 5 5600,
stable Rust toolchain. No release or version tag was created.

## Reproducible command

```sh
cargo bench -p rustium-bench --bench cpu --no-run
target/release/deps/cpu-<hash>.exe --bench \
  --sample-size 10 --warm-up-time 1 --measurement-time 2 \
  cpu/layout/100_blocks
```

For the A/B experiment the same command was run on isolated exports
of `v0.1.0` and `HEAD cae2b40` with separate `CARGO_TARGET_DIR`
values under `H:\Temp\opencode`. The working repository was untouched.

## Measured medians

| Tree | `cpu/layout/100_blocks` |
|------|------------------------:|
| `v0.1.0` tag | 1.6477 ms |
| `HEAD cae2b40` | 1.6715 ms |
| `HEAD`, `apply_overflow_clips()` experimentally disabled | 1.6699 ms |

Instrumented `apply_overflow_clips()` on `HEAD`: 27.8–65.9 µs per
layout of 500 display items, i.e. roughly 2–4% of total layout time.
Disabling it changes the result within measurement noise.

## Root cause

1. The overflow content-box pass is **not** the cause of the ~1.67 ms
   layout time. The earlier hypothesis in `docs/baselines/p4.md` was
   speculation and is now retracted.
2. The same cost already existed at the `v0.1.0` tag. Criterion's
   "+43%" figure compared against its internally stored `base`, not
   against a clean pre-P2 benchmark of the same code. The stored
   `base/estimates.json` and `new/estimates.json` contained the same
   ~1.6619 ms median, confirming the internal baseline had been
   overwritten by a previous run.
3. The historical order-of-magnitude change is recorded in
   `docs/baselines/phase4.md`: layout went from ~159 µs (Phase 1
   bitmap font) to ~1.62 ms once real font metrics replaced
   per-character-count math. This was an expected consequence of
   the text pipeline, not a P2 regression.
4. The current measurable hotspot is `rustium-text::measure()`:
   per character it calls `advance()`, which re-fetches the shared
   font (`OnceLock`), checks coverage, resolves the glyph id and
   builds a scaled font for `h_advance()`. `metrics()` likewise
   re-fetches/scales per word. No glyph-advance cache exists on the
   software path.

## Decision

No optimization was applied in P5-0. A later text optimization in
P5-4 (ADR-0049) was justified by an A/B Criterion measurement under
the exact settings above: isolated `cpu/text/measure_paragraph`
2.921 µs → 2.732 µs (−6.45%), `cpu/layout/100_blocks` 1.855 ms →
1.746 ms (−6.48%). In the main working tree the measure improvement
was ~10%, while layout stayed within noise. `measure(text)` still
equals the sum of `advance(c)` by test; golden/GPU parity remain green.
