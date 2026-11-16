# ADR-0002: Modular Cargo Workspace with Strict Crate Boundaries

Date: 2026-11-12
Status: Accepted

## Context

A browser engine is one of the largest compilable systems in software.
Monolithic crates accumulate coupling; an unstructured workspace accumulates
accidental dependency cycles. Rustium must stay modular, testable per
component, and must keep the engine independent of any future browser UI.
The component set is known up front (HTML, DOM, CSS, style, layout,
renderer, JS, WebAPI, network, storage, security, platform, shell).

## Decision

- A single Cargo workspace with one crate per component under `crates/`,
  plus `apps/` (diagnostic binaries), `benches/` (benchmarks),
  `tests/` (workspace integration tests), and `docs/`.
- All crates are versioned in lockstep with the workspace
  (`version.workspace = true`); shared dependencies and lint policy live
  once in the root manifest.
- The dependency graph is explicit and acyclic (see ARCHITECTURE.md §3).
  Pipeline stages communicate through defined artifacts, never through
  internals of a neighboring stage.
- `rustium-core` depends on nothing and hosts cross-cutting primitives.
- `rustium-shell` is the only assembly point (engine facade) and contains
  no UI code.

## Alternatives considered

- **Single large crate** — fastest to start, but coupling grows without
  enforcement; per-component testing and benchmarking get harder; the
  engine/UI separation becomes convention rather than structure.
- **Separate repositories per component** — clean boundaries, but
  cross-component atomic changes (routine in early phases) become
  multi-repo migrations.
- **Monorepo without boundaries (module folders)** — same single-crate
  failure mode at larger scale.

## Consequences

- Every phase can be built and tested per crate; CI reports precise
  failures.
- Early overhead: manifests and facade plumbing exist before content
  (accepted; the cost is small and structural honesty is worth it).
- Adding an edge not in the architecture document requires an ADR — this
  is the enforcement mechanism for acyclicity.
