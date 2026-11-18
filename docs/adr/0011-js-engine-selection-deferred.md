# ADR-0011: JavaScript Engine Selection Deferred Pending the Unsafe-Policy Decision

Date: 2026-11-17
Status: Accepted (deferral; supersedes ADR-0003's "SpiderMonkey primary
candidate" status until the unsafe-policy decision is made)

## Context

ADR-0003 gated Phase 6 on a SpiderMonkey spike. The spike was executed
on 2026-11-17 (evidence: `docs/spikes/2026-11-17-js-engine.md`):

- **mozjs 0.27 (SpiderMonkey ESR 153)** — builds on Windows x64 in ~2m14s
  against the servo-published prebuilt archive; a full minimal embedding
  (runtime, eval, host function, host object, exception handling, GC
  pause ~356 µs after 100k objects; 1000 eval+host round-trips in 2.9–4.7
  ms, JIT) works. Linux/macOS/Android are covered by servo's own CI
  matrix (not verified locally).
- **boa_engine 0.22** — pure-Rust interpreter, same embedding works,
  1000 round-trips in 7.6 ms (~2.6× slower than SpiderMonkey here),
  zero `unsafe` anywhere in Rustium code, MSRV 1.91.

The spike surfaced a **hard policy collision**: every mozjs embedding
call is `unsafe` (raw context pointers, rooting discipline, `extern "C"`
callbacks). Rustium's workspace forbids `unsafe` outright. ARCHITECTURE.md
§6 permits a scoped ADR exception, but making that exception at the
boundary that faces hostile input (scripts) is a security-posture
decision that belongs to the project owner, not to a default.

## Decision

1. **The engine choice is deferred** until the project owner decides the
   unsafe-policy question. Both candidates pass the spike's technical
   requirements; the remaining discriminator is policy, not capability.
2. **`rustium-js` remains the only engine boundary** (ADR-0003 rule 2
   unchanged): no engine-crate types may appear outside it. The
   abstraction layer makes the eventual swap a one-crate cost.
3. **Phase 6 implementation work does not start** until this ADR is
   revised with the owner's engine choice.

## Plan for adopting SpiderMonkey (what the owner is deciding on)

If the owner accepts an unsafe carve-out, these changes are mandatory
and are part of Phase 6's scope, not optional hardening:

1. **Policy mechanics.** Workspace `[workspace.lints]` moves
   `unsafe_code` from `forbid` to `deny`; every crate except
   `rustium-js` adds `#![forbid(unsafe_code)]`; `rustium-js` carries the
   only `unsafe` and documents every block with a safety comment. Any
   new unsafe usage outside `rustium-js` is a review blocker.
2. **Safe surface discipline.** `rustium-js` exposes only safe types
   (`JsRuntime`, `JsRealm`, `JsValue`, host registration API). The
   rooting/`AutoRealm`/exception-state discipline is encapsulated: RAII
   types make misuse the awkward path; no raw engine types escape the
   crate (enforced by review and by the dependency graph).
3. **Testing under GC pressure.** CI adds a build with the
   `debugmozjs` feature (SpiderMonkey assertions + GC zeal) for
   `rustium-js` tests; rooting bugs surface as engine assertions, not
   silent memory corruption.
4. **Supply-chain.** The prebuilt SpiderMonkey archive comes from servo
   GitHub releases; `MOZJS_ATTESTATION=strict` is set so the build fails
   if provenance verification fails (no silent fallback), or the engine
   builds from source. This is a build-time fetch, documented in
   `docs/dependencies.md`.
5. **Toolchain weight.** Windows contributors need clang-cl + moztools;
   Linux/macOS need clang; CI gains a SpiderMonkey build leg (~2–5 min
   per platform with the prebuilt archive; source builds are slower).
   The Android leg mirrors servo's `android-build` wrapper.
6. **MSRV.** Bump to 1.88 (servo's pinned MSRV) if SpiderMonkey is
   adopted.

## Plan for adopting Boa (the alternative)

No policy changes; MSRV bump to 1.91; license allow-list gains
`Unlicense`; documented tradeoffs: interpreter (no JIT), partial
ECMAScript conformance (documented per-feature), ~2.6× slower host
round-trip measured. The pure-Rust/zero-unsafe posture and contributor
build experience are strictly better.

## Consequences

- Phase 6 is gated on the owner's decision; the spike evidence and both
  plans are recorded, so the decision can be made with data.
- The abstraction layer (rule 2) is already correct for either outcome.
- ADR-0003's "SpiderMonkey primary candidate" status is held in
  abeyance, not rejected: the spike did not fail technically.
