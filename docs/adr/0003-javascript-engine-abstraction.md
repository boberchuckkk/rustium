# ADR-0003: JavaScript Engine Behind an Abstraction Layer

Date: 2026-11-12
Status: Superseded by ADR-0012 (Boa adopted 2026-11-18; the
SpiderMonkey primary candidate was not adopted after the Phase 6 spike)

## Context

The engine needs a full, spec-compliant JavaScript implementation.
Building an interpreter from scratch is explicitly out of scope for this
project (it would consume the project's entire lifetime to approach
ECMAScript conformance, let alone JIT-tier performance). The engine must
never depend directly on a specific JS engine's API surface, so that the
embedding concern stays in one place and the runtime can be swapped if
its integration fails evaluation.

## Decision

1. **Primary candidate:** Mozilla SpiderMonkey via the `mozjs` Rust
   bindings (Servo-maintained; verified actively maintained as of
   November 2026: v0.26.14, released 2026-11-01).
2. **Mandatory abstraction layer:** `rustium-js` owns all interaction
   with the JS engine. No `mozjs` (or other runtime) types may appear in
   any other crate; only `rustium-js` may depend on the runtime crate.
3. **Adoption gate:** the SpiderMonkey spike checklist in
   `docs/js-integration.md` (build on all four platforms, embedding and
   host-object round-trip, benchmarks, license audit) must pass before
   Phase 6 implementation begins.
4. **Fallback (temporary):** `boa` (existing pure-Rust interpreter) if the
   spike fails — a third-party project, not a from-scratch interpreter —
   with documented conformance/performance tradeoffs and an explicit
   plan to revisit SpiderMonkey.

## Alternatives considered

- **Implement a JS interpreter in Rust from scratch** — rejected by
  project charter; conformance and performance are unattainable at this
  project's scale.
- **V8 via bindings** — powerful, but Apache-2.0 with additional
  components, heavyweight C++ build, weaker story for a pure-Rust
  security boundary, and its embedding API assumes a Chromium-like host.
- **QuickJS/other small engines** — lighter builds, but conformance and
  JIT performance fall short of the project's standards-compatibility
  goal.

## Consequences

- The engine's script-related architecture (realms, host objects, job
  queue) is designed against `rustium-js` types now, so the runtime swap
  costs one crate, not the engine.
- The SpiderMonkey C++ build adds real toolchain weight for contributors
  and CI (accepted, gated by the spike).
- Licensing: MPL-2.0 bindings are compatible with our terms; the
  dependency allow-list already includes MPL-2.0.
- GC rooting discipline becomes a central safety concern of `rustium-js`;
  its API must make correct rooting the default path.
