# Rustium Benchmark Methodology

Status: living document; the benchmark plan is specified here, real
benchmarks land with the components they measure.

See MEMORY.md for the philosophy (measure, don't assume).

## 1. Suite layout

`benches/rustium-bench` (criterion; `cargo bench -p rustium-bench`):

| Benchmark file      | Group             | Phase introduced | Measures |
|---------------------|-------------------|------------------|----------|
| `benches/startup.rs`| startup           | Phase 0 (harness validation), Phase 1 (real) | Engine assembly and first-frame paths |
| `benches/memory.rs` | memory            | Phase 1+         | Live/peak allocations per scenario (counting allocator harness) |
| `benches/cpu.rs`    | cpu               | Phase 1+         | HTML parse, CSS parse, selector matching, cascade, layout, software paint, text primitives, DOM mutation scenarios |
| `benches/gpu.rs`    | gpu               | Phase 5 (ADR-0010) | `GpuRenderer::paint` frame time (batch + dispatch + readback) over the shared `cpu.rs` corpus |
| `benches/js.rs`     | js                | Phase 6 (ADR-0012) | JS eval, eval + host function, eval + host object round-trips |
| `benches/resource_loading.rs` | resource_loading | Phase 7 (ADR-0013) | Loopback HTTP fetch and cache-hit latency (no external network) |
| `cpu/paint/image_4x4` (in `cpu.rs`) | cpu | Phase 9 (ADR-0017) | Software image paint over a full canvas |
| `benches/resource_loading.rs` | resource_loading | Phase 7+ | Fetch pipeline latency/throughput against loopback servers |

## 2. Rules

- Corpora are committed to the repository (sample documents, stylesheets)
  so results are reproducible.
- Benchmarks never contact external network resources.
- Every benchmark file documents what it measures and which phase made it
  meaningful; benchmarks that measure nothing real must not exist.
- Results are recorded with hardware context when cited anywhere.

## 3. Phase 0 status

`benches/startup.rs` exists as harness validation: it measures the only
real work available (engine identity paths). It makes no performance
claims. All other groups are documented above and will be created with
their components, not as empty placeholders.

## 3b. Phase 1 status

`benches/cpu.rs` landed with the pipeline: full pipeline + stage-isolated
groups (HTML parse, CSS parse, style recalc, layout, paint) over a
committed synthetic 100-block document corpus at a 320×480 viewport.
First baseline: `docs/baselines/phase1.md`. `benches/memory.rs` and
`resource_loading.rs` still await their components and must not exist as
placeholders.

## 3c. Phase 5 status

`benches/gpu.rs` landed with the GPU compositor (ADR-0010): it measures
the full `GpuRenderer::paint` frame over the same shared corpus as
`cpu.rs` (corpus moved to `rustium-bench`'s library so both benches
consume identical inputs). First GPU baseline:
`docs/baselines/phase5.md`.

## 3d. Phase 6 status

`benches/js.rs` landed with the JS integration (ADR-0012): it measures
`rustium-js` eval and host round-trips over the Boa 0.22 runtime.
Baseline: `docs/baselines/phase6.md`.

## 3e. Phase 7 status

`benches/resource_loading.rs` landed with the fetch pipeline
(ADR-0013): it measures a full HTTP/1.1 fetch against a local loopback
server and the cache-hit path. All benchmark traffic is loopback-only;
no external host is contacted. Baseline: `docs/baselines/phase7.md`.

## 4. Reporting

- Baselines: benchmark outputs are recorded per milestone and stored in
  the repository (e.g. `docs/baselines/<phase>.md`) once real benchmarks
  exist.
- Regressions: CI runs benchmarks on a schedule (not per-commit) once the
  suite is non-trivial; a regression gate is defined against the recorded
  baseline, not against invented targets.
