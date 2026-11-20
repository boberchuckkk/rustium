# Phase 9 images baseline (ADR-0017)

Date: 2026-11-21 — Rustium 0.2.0, Windows x86-64, Ryzen 5 5600.

`cargo bench -p rustium-bench --bench cpu` with reduced criterion
settings (`--sample-size 10 --warm-up-time 1 --measurement-time 2`).
The benchmark paints one 4×4 RGBA image onto a 320×480 canvas via the
software raster; the same display list is fed to the GPU compositor in
the parity test.

| Benchmark                | Median    | Range             |
|--------------------------|-----------|-------------------|
| `cpu/paint/image_4x4`    | ~18.44 µs | 18.37 – 18.54 µs  |

Reading honestly: the cost is dominated by clearing and reading back a
full 320×480 canvas for each iteration, not by the 16 image pixels;
this number is a frame-paint reference, not an image-throughput claim.

Correctness gates (not performance claims):
- 6 GPU parity tests, including a new image fixture with a 3×2 image
  (varied alpha, including a zero-alpha pixel) — GPU and software bytes
  are identical.
- 5 image integration tests: display list entry, data-URL decode,
  network-source rejection, `img-src 'none'` CSP block before decode,
  and geometry (2×1 intrinsic size).
- 3 `rustium-image` tests (RGBA size validation, PNG round-trip decode).
- CLI smoke check: `rustium-test-browser script` with a data-URL image
  fixture produces a PNG with no image errors.

No new dependency: PNG codec moved from `rustium-renderer` to the new
`rustium-image` crate. No `unsafe`, no automatic network requests.
