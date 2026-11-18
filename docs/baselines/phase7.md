# Phase 7 resource-loading baseline

Date: 2026-11-18 — Rustium 0.2.0 — `cargo bench -p rustium-bench
--bench resource_loading` (release profile)

Hardware context: development machine of the project author, Windows,
x86-64, AMD Ryzen 5 5600. All measurements use a local loopback HTTP/1.1
server bound to an ephemeral port; no external host is contacted.

Measurement note: `--sample-size 10 --warm-up-time 1 --measurement-time
2` (same reduced criterion settings as Phases 5–6). The server is
included in the measurement: each iteration opens a new connection,
sends a GET and reads a fixed ~38-byte response body. Cache-hit bench
has the cache primed once in setup.

| Benchmark                          | Median    | Range               |
|------------------------------------|-----------|---------------------|
| `resource_loading/fetch_loopback`  | ~257.6 µs | 241.6 – 270.6 µs    |
| `resource_loading/cache_hit`       | ~1.19 µs  | 1.18 – 1.20 µs      |

Reading the comparison honestly:

- The ~216× gap is a local loopback round trip plus hyper request
  machinery vs. a `HashMap` lookup and a clone. It is **not** an
  internet-latency number and says nothing about TLS or DNS costs.
- The fetch path includes a fresh TCP connection per request because
  the benchmark server sends `Connection: close`; production clients
  may reuse connections, but connection reuse is not measured here.
- Cache hits require an explicitly attached `HttpCache` and a
  `Cache-Control: max-age` response. An unattached fetcher never
  caches — no hidden state.
- No performance targets are derived from these numbers; the next
  milestone re-measures and compares.
