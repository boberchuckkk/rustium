# ADR-0014: Phase 8 Security Boundaries, CSP Subset and Fuzzing Strategy

Date: 2026-11-18
Status: Accepted

## Context

Phases 5–7 added a GPU compositor, a script runtime and a fetch
pipeline. SECURITY.md requires origin as the unit of trust, policy
enforcement points (PEPs) at boundary crossings, fail-closed behavior
and an audited security checklist. Phase 8 must apply the origin model
to the implemented fetch/DOM/script subset, add a CSP enforcement point
and provide fuzzing harnesses for the parser and network-owned code.

Prior state:

- `rustium_security::FetchPolicy` already gates network I/O before any
  socket; cookie sends are host-scoped in `rustium-storage`.
- Scripts could execute inline code without consulting a document
  policy; CSP did not exist.
- Origin parsing lived in `rustium-network` (a `url` dependency there),
  so other boundaries could not consult one shared definition.
- No fuzzing harness existed; `cargo-fuzz` requires a nightly
  toolchain, which conflicts with the project's "do not change the
  user's toolchain" constraint.

## Decision

1. **One origin type, one parser.** `rustium_security::Origin::parse`
   becomes the only URL→origin conversion. `rustium-network` and
   `rustium-webapi` use it, so fetch, script and DOM boundaries compare
   the same normalized (scheme, host, port) value.
2. **CSP subset with fail-closed PEP.** `rustium_security::CspPolicy`
   parses `default-src`, `script-src` and `connect-src` with the
   source expressions `'none'`, `'self'`, `*`, `http:`/`https:` and
   explicit origins. Unsupported expressions deny (fail closed).
   - Inline `<script>` execution checks `script-src` (via
     `rustium-webapi`) before evaluation.
   - Fetch checks `connect-src` through `FetchPolicy` before I/O.
   - DOM writes of URL-bearing attributes (`src`, `href`) check the
     policy before mutating the tree; they are rejected with an
     explicit `Error::Js` rather than silently stored.
   - `<meta http-equiv="Content-Security-Policy">` is the only policy
     source implemented in this phase; HTTP response headers are
     parsed by hyper but not yet wired into the document policy
     (documented as a limit).
3. **Fuzzing on stable.** Add a deterministic harness crate
   (`rustium-fuzz`) with seeded pseudo-random inputs for the HTML
   parser and the network-owned parsers (URL/origin, cache-control,
   cookie). It is a real harness (thousands of generated inputs per
   run, panics fail loudly), but it is **not libFuzzer**: no nightly
   toolchain or LLVM sanitizer is required. `cargo-fuzz`/ASan is the
   documented follow-up for contributors who have nightly.
4. **Threat model reviewed against implementation** in
   `docs/threat-model.md`; the SECURITY.md checklist is audited item
   by item in `docs/baselines/phase8.md`. No claim of external
   security review is made.
5. No `unsafe` added; workspace `unsafe_code = "forbid"` remains.

## Alternatives considered

- **Full CSP Level 3** — out of scope for a small engine; a partial
  implementation that fails closed on unknown expressions is safer
  than pretending completeness.
- **cargo-fuzz as the only harness** — rejected because it requires a
  nightly toolchain, which the project charter forbids changing.
- **Origin checks only at fetch** — rejected: script and DOM
  boundaries would remain unguarded, contrary to SECURITY.md §2.

## Consequences

- Every implemented boundary crossing consults one policy object;
  new features must route through it instead of adding local checks.
- Scripts blocked by CSP surface as script errors in
  `ScriptedPage::script_errors`, never as silent no-ops.
- The harness is deterministic (fixed seeds are recorded), so a
  finding can be reproduced without a fuzzing corpus.
