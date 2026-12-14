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
2. **P1 — DOM/Web APIs.** Done: deterministic timers (ADR-0037),
   `classList`/`children`/`NodeList`/`insertBefore`/`remove` (ADR-0038),
   script-visible `Event` with working `preventDefault`/
   `stopPropagation` (ADR-0039), and the inline `style` bridge
   (ADR-0040). The listener argument change is recorded as a
   compatibility note in ADR-0039 and the CHANGELOG.
3. **P2 — CSS/layout.** Done: relative units and min/max sizes
   (ADR-0041), row flex grow/shrink/basis/wrap (ADR-0042) and overflow
   clipping (ADR-0043), named grid areas with dense packing (ADR-0044)
   and relative positioning (ADR-0045). Remaining: named grid lines,
   absolute positioning, scrolling/scrollbars and column wrapping.
   Every item needs tests, WPT evidence where applicable and updated
   baselines.
4. **P3 — Conformance evidence.** Done: corpus rerun on 2026-12-14
   (pass 1842, fail 117, skip 8); sampled failures are upstream
   html5ever gaps, so no baseline was raised and no fix was claimed
   (`docs/baselines/p3.md`). P5 added categories
   pass/fail/unsupported/skip/infra with a JSON report
   (`docs/baselines/p5-conformance.md`); the 117 gaps are now recorded
   as unsupported. No WPT CSS/DOM corpus is vendored; P1–P2 features
   rely on executed unit/integration tests.
5. **P4 — Platform, performance, extensions.** Done: reduced-setting
   CPU measurements recorded in `docs/baselines/p4.md` with no
   optimization performed; ADR-0046 accepts ADR-0025 research only,
   defers implementation, keeps wasmi per ADR-0029 and adds no JIT or
   JS `WebAssembly` global. Android remains blocked without a device or
   emulator test and is not claimed.

Explicit non-goals for this milestone: no new release/version tag, no
engine rewrite, no placeholder APIs, no unjustified dependencies, no
`unsafe` carve-out, no compatibility claims without executed tests, and no
Android or JIT support claims before evidence exists.
