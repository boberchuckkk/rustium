# Rustium Memory & Performance Philosophy

Status: living document. Guiding principle: **performance must be measured,
not assumed.** No optimization lands without a benchmark that shows the
problem and a benchmark that shows the improvement. No performance claims
are made in documentation without recorded measurements.

## 1. Principles

1. **Measure first.** Every performance-relevant phase starts with a
   baseline measurement of the current code and ends with a comparison.
   Baselines are committed alongside benchmarks so trends are reviewable.
2. **Allocation discipline over micro-optimization.** The engine prefers
   designs with predictable allocation behavior (arena/pool allocation for
   per-frame data, id-indexed storage instead of pointer graphs,
   `SmallVec`-style inline storage where justified) over scattered smart
   pointers and `Rc<RefCell<...>>` webs.
3. **Ownership beats sharing.** Single-owner data structures with explicit
   lifetimes are both memory-safe (no `unsafe` needed) and cache-friendly.
   Shared mutation requires an ADR with a concurrency argument.
4. **Copies are explicit.** Hot-path conversions (e.g. string interning for
   tag/attribute names, atom-based CSS identifiers) are introduced with
   benchmarks demonstrating the win.
5. **No premature tuning.** Phase gates prioritize correctness and
   structure; performance work happens when a measured baseline shows a
   regression or a user-visible cost.
6. **Budgets follow baselines.** Numeric budgets (e.g. "N ms startup") are
   only set after Phase 1 produces real baselines; inventing targets before
   that would be fiction.

## 2. Planned measurement techniques

| Concern            | Technique (planned)                                                            |
|--------------------|--------------------------------------------------------------------------------|
| Startup time       | Criterion wall-clock benchmarks of engine assembly; later, time-to-first-frame in the test browser |
| Memory consumption | Counting global allocator (live/peak bytes) wired via a feature; `dhat`-style heap profiling for specific flows |
| CPU consumption    | Criterion benchmarks per pipeline stage (parse, style, layout); `perf`/ETW sampling where available |
| Rendering          | Frame-time distributions for display list build + paint (software first, GPU later); GPU timestamp queries in the `wgpu` phase |
| Resource loading   | Loopback-server load benchmarks: latency, throughput, cache behavior           |

All measurements run on the project's CI-representative hardware and are
documented with hardware context, or they are not cited at all.

## 3. Benchmark structure

Location: `benches/rustium-bench` (criterion). Planned groups:

- `startup` — engine assembly, parser/style engine initialization,
  time-to-first-frame. (Baseline exists in Phase 0; grows per phase.)
- `memory` — allocation accounting harness (separate binary, not
  criterion) reporting live/peak bytes for defined scenarios.
- `cpu` — HTML parse, CSS parse, selector matching, cascade, layout
  throughput on a committed synthetic document corpus.
- `rendering` — display list build and paint benchmarks.
- `resource_loading` — fetch pipeline benchmarks against a loopback
  server (no external network in benchmarks).

Rules:

- Benchmarks never make network requests to external hosts.
- Benchmark corpora are committed to the repository for reproducibility.
- Every benchmark has a comment stating what it measures and since when
  its data is meaningful.

## 4. Phase 0 status (honest)

- A criterion baseline suite exists (`cargo bench -p rustium-bench`),
  measuring the only real work available today: engine identity/version
  paths. Its purpose is to validate the harness, not to claim performance.
- The memory harness does not exist yet; its design (counting allocator +
  scenario runner) is specified above and lands with the first
  allocation-heavy component.

## 5. Language-level memory rules

- `unsafe` is forbidden workspace-wide; memory safety comes from Rust's
  type system and reviewed structure, not from manual management.
- Panics on hot paths are treated as performance bugs too; invariant
  violations panic, but checkable inputs are validated with errors.
- Large allocations (documents, display lists) must be owned by a named
  structure with a defined lifecycle (create per frame/document, drop
  wholesale), making memory behavior auditable.
