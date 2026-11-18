# ADR-0012: Adopt Boa as the Phase 6 JavaScript Engine

Date: 2026-11-18
Status: Accepted (supersedes ADR-0003's SpiderMonkey primary-candidate
status; supersedes ADR-0011's deferral)

## Context

ADR-0011 deferred the engine choice to the project owner after the
2026-11-17 spike (`docs/spikes/2026-11-17-js-engine.md`). Both
candidates passed the technical gate:

- SpiderMonkey (mozjs 0.27): JIT, 2.9–4.7 ms per 1000 host round-trips,
  but requires `unsafe` across the whole embedding surface — at the
  boundary that handles hostile script input — and a C++ toolchain /
  prebuilt-archive supply chain.
- Boa 0.22: 7.6 ms per 1000 host round-trips (interpreter), but pure
  Rust, zero `unsafe` in Rustium code, no C++ toolchain, simple builds
  on all target platforms.

On 2026-11-18 the project owner chose **Boa 0.22 with zero unsafe**,
keeping the workspace-wide `unsafe_code = "forbid"` policy intact.

## Decision

1. `rustium-js` implements the engine abstraction on `boa_engine`
   0.22.x. No other crate may depend on `boa_engine` or use any Boa
   type; the value bridge uses engine-neutral `rustium-js` types.
2. The workspace `unsafe_code = "forbid"` policy stays unchanged. No
   ADR exception is granted. Host objects are registered with Boa's
   *safe* native-function constructors (`from_copy_closure`), never the
   `unsafe` closure variants.
3. MSRV is raised from 1.87 to **1.91** (Boa's declared MSRV; the
   installed stable toolchain is newer).
4. SpiderMonkey remains a documented alternative for a future phase;
   revisiting it requires a new ADR with an explicit unsafe-policy
   decision.

## Consequences

- Phase 6 can proceed without weakening the security posture; the
  engine boundary stays a single crate and remains swappable.
- Performance tradeoff is recorded, not hidden: the engine is an
  interpreter without JIT and its ECMAScript coverage is partial.
  Phase 6 scope is the spec subset needed for scriptable sample pages
  (event handlers + DOM manipulation), not full conformance.
- Build times and contributor requirements stay small; no C++
  toolchain or prebuilt binary download from third-party releases.
- Licensing: `boa_engine` is `Unlicense OR MIT`; choose MIT terms in
  `deny.toml` (already allow-listed), add `Unlicense` to the policy
  file for completeness.
