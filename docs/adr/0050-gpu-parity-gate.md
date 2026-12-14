# ADR-0050: GPU parity gate is `#[ignore]`, not an environment flag

Date: 2026-12-14
Status: Accepted

## Context

The `gpu-parity` CI job set `RUSTIUM_GPU_TESTS=1`, but no code in the
workspace ever read that variable: the actual gate has always been
the `#[ignore = "requires a wgpu adapter; run with --ignored"]`
attribute on the parity tests plus the `--ignored` test flag. A dead
configuration knob is worse than none — it implies a control that
does not exist, and anyone debugging CI would chase it first.

## Decision

1. **The `#[ignore]` attribute plus `--ignored` is the only GPU
   parity gate.** It is self-documenting at each test, needs no
   environment plumbing, and fails loudly (`GpuRenderer::headless()`
   errors) when an adapter really is absent rather than silently
   skipping.
2. **`RUSTIUM_GPU_TESTS` is removed** from `.github/workflows/ci.yml`.
   The job stays opt-in via `workflow_dispatch` on `windows-latest`.
3. The same incidental-fix pass completes the workspace lockstep
   test (`workspace_integrity.rs`): `rustium-image`, `rustium-wasm`
   and `rustium-svg` join the version-lockstep list they were
   missing from, with the test crate declaring the dependencies it
   now names.

## Alternatives considered

- **Keep the flag and actually read it** (early-return inside parity
  tests): rejected — it duplicates `#[ignore]` with weaker failure
  semantics (a silent pass looks green in logs) and adds a second
  place to remember.
- **Gate in the test harness by adapter probing:** rejected — the
  renderer already fails loudly without an adapter (ADR-0010: no
  silent fallback), and probing in the harness would hide exactly
  the misconfiguration the gate exists to surface.

## Consequences

- CI configuration now describes only controls that exist.
- The lockstep test covers every engine crate that exports
  `VERSION`; adding a crate without listing it there becomes a
  visible omission in review (there is still no mechanical
  completeness check — recorded as accepted residual risk).
- Local runs are unchanged: `cargo test -p rustium-integration
  --test gpu_parity -- --ignored` on a machine with a wgpu adapter.
