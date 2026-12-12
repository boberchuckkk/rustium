# Next milestone (after v0.1.0)

The authoritative assessment, risk register and acceptance criteria are in
`docs/audit/NEXT_MILESTONE_AUDIT.md`. Nothing below is claimed as
implemented unless explicitly marked as already verified.

Already verified:

- desktop CI green on Windows/Linux/macOS (run `48621911266`);
- GPU parity 6/6 locally with a wgpu adapter, opt-in in CI;
- `cargo test --workspace -j 1`, clippy `-D warnings` and fmt gates green
  at v0.1.0.

Planned priority order:

1. **P0 — documentation reconciliation and trust boundaries.** Correct the
   inconsistencies listed in the audit; JavaScript execution budget is
   done (ADR-0032, finite Boa `RuntimeLimits`, no thread termination);
   CSP response headers are wired into the PEPs (ADR-0033); bounded
   redirect following with per-hop PEP checks is done (ADR-0034);
   explicit fetch cancellation is done (ADR-0035); origin-scoped
   documents and partitioned storage are done (ADR-0036); `cargo-deny`
   is a blocking CI job.
2. **P1 — DOM/Web APIs.** Timers, `classList`, `children`, `NodeList`,
   `insertBefore`, `remove`, script-visible `Event` with
   `preventDefault`/`stopPropagation`, and an inline `style` bridge.
   Breaking changes need compatibility notes.
3. **P2 — CSS/layout.** Percentages and relative units, min/max sizes,
   overflow/clipping/scrolling, flex grow/shrink/basis/wrap, grid named
   lines/areas/dense packing, positioning. Every item needs tests, WPT
   evidence where applicable and updated golden baselines.
4. **P3 — Conformance evidence.** Rerun the 117 known html5lib-tree
   failures, reduce only what is upstream-fixable, raise the regression
   baseline after a real run, and never copy results without running them.
5. **P4 — Platform, performance, extensions.** Android backend with a
   real device/emulator test; profiling before any optimization; ADR-0025
   acceptance before extension work, wasmi per ADR-0029 without a new JIT
   decision.

Explicit non-goals for this milestone: no new release/version tag, no
engine rewrite, no placeholder APIs, no unjustified dependencies, no
`unsafe` carve-out, no compatibility claims without executed tests, and no
Android or JIT support claims before evidence exists.
