# Phase 6 JavaScript baseline

Date: 2026-11-18 — Rustium 0.2.0 — `cargo bench -p rustium-bench --bench
js` (release profile)

Hardware context: development machine of the project author, Windows,
x86-64, AMD Ryzen 5 5600. Absolute numbers are order-of-magnitude
references for regression comparison only; cross-machine comparison is
not valid.

Measurement note: `--sample-size 10 --warm-up-time 1 --measurement-time
2` (same reduced criterion settings as the Phase 5 baseline). Runtime
creation and host-bridge registration happen once in setup and are
excluded; each iteration evaluates a fresh script string.

| Benchmark                    | Median    | Range             |
|------------------------------|-----------|-------------------|
| `js/eval/arith`              | ~5.61 µs  | 5.47 – 5.76 µs    |
| `js/host_roundtrip/eval`     | ~6.47 µs  | 6.32 – 6.66 µs    |
| `js/host_object/eval`        | ~9.95 µs  | 9.87 – 10.08 µs   |

Reading the comparison honestly:

- All three measure *evaluation from a source string*, which dominates
  the cost; they are not a measure of JS function throughput. A real
  page evaluates each `<script>` once, so the host-call delta (~0.9 µs)
  is a per-call overhead, not a frame cost.
- The Phase 6 gate spike (`docs/spikes/2026-11-17-js-engine.md`) measured
  ~7.6 µs per eval+host round-trip for Boa in a standalone scratch
  binary; the bench's ~6.5 µs is the same order under criterion's
  harness. SpiderMonkey measured 2.9–4.7 µs but was **not adopted**:
  the project owner chose the zero-unsafe pure-Rust posture (ADR-0012).
- The host-object bench adds a fresh Boa object with native methods and
  accessors per iteration; it is deliberately the most expensive path
  and shows the cost of the safe bridge.
- No performance targets are derived from these numbers; the next
  milestone re-measures and compares.
