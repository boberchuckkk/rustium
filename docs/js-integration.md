# Rustium JavaScript Integration Strategy

Status: implementation strategy, updated 2026-11-18 after the Phase 6
gate. The engine decision is made: **Boa 0.22** (ADR-0012). The spike
evidence is in `docs/spikes/2026-11-17-js-engine.md`. The subset
implemented in Phase 6 is described in the final section below.

## 1. Requirements

The JavaScript integration must provide, over time:

- Full ECMAScript compliance (no custom interpreter will ever achieve this
  in reasonable time; this is why a mature engine is mandatory).
- Host object exposure: the `rustium-webapi` object model must be callable
  from scripts with correct identity, garbage collection and exceptions.
- Garbage collection integration: DOM nodes and JS objects keep each other
  alive correctly (cross-runtime cycle handling).
- Security isolation: script from one origin/group must not observe state
  of another; the runtime is treated as hostile input.
- Performance headroom: JIT-tier execution, incremental/parallel GC where
  the engine provides it.
- Platform support: Windows x64, Linux x64, macOS, eventually Android.
- Licensing compatibility with `MIT OR Apache-2.0`.

Hard constraint from the project charter: **we do not implement a
JavaScript interpreter from scratch.**

## 2. Primary candidate: SpiderMonkey via Rust bindings

Verified status (November 2026): the `mozjs` crate (Rust bindings to
SpiderMonkey, maintained under the Servo organization,
https://github.com/servo/mozjs) is actively maintained — current version
0.26.14, released 2026-11-01.

Advantages:

- Production-grade, spec-complete ECMAScript engine with JIT and
  incremental GC.
- Rust bindings exist and are actively maintained by a serious project.
- MPL-2.0 licensing is compatible with our dual-license terms (file-level
  copyleft; bindings isolate the covered files; dependency allow-list
  already includes MPL-2.0).
- Servo demonstrates a browser-engine-grade embedding in Rust we can
  learn from *architecturally* (no source code is copied).

Risks and costs (to be validated in a Phase 6 spike before adoption):

- Build system integration: SpiderMonkey requires a C++ build (mozjs-sys
  compiles/bundles it); this adds heavyweight toolchain requirements
  (C++ compiler, possibly autoconf on some platforms) to every
  contributor machine and CI job.
- Upgrade cadence is tied to SpiderMonkey releases; breaking API changes
  in bindings.
- Windows/Android build support of the bindings must be verified
  explicitly — this is a spike requirement, not an assumption.
- GC rooting discipline is a common source of memory-safety bugs;
  the `rustium-js` abstraction must make rooting the default path and
  misuse awkward.

## 3. Abstraction layer (mandatory)

All of Rustium depends only on `rustium-js` types. The crate defines:

- `JsRuntime` — lifecycle: creation per realm group, shutdown, memory
  pressure callbacks into the host.
- `JsRealm` — isolated global scope; realms are the isolation unit.
- `JsValue` — engine-neutral value representation at the boundary.
- `JsContext` — per-thread execution state, exception handling, job queue
  pumping (microtasks).
- Host registration API: `define_host_object(...)`, `define_host_method(...)`
  used by `rustium-webapi` only.

Rules:

- No `mozjs` types appear outside `rustium-js` (enforced by review; the
  crate dependency graph makes leakage structurally visible since only
  `rustium-js` may depend on `mozjs`).
- The abstraction is not a portable-JS-engine interface (no second engine
  is planned); it exists to keep the embedding concern in one crate and
  to allow a swappable runtime if the primary candidate fails its spike.
- Fallback candidate if the SpiderMonkey spike fails: `boa` (pure-Rust
  interpreter — not "from scratch" since it is an existing third-party
  project, but with documented conformance/performance tradeoffs). This
  fallback is expected to be temporary until bindings mature.

## 4. Isolation plan (design direction, finalized with ADR before Phase 6)

- Each browsing context group (tab set sharing a session) maps to
  separate runtime instances; cross-realm access follows web rules
  (e.g. `postMessage`) rather than raw object sharing.
- Long-term: evaluate moving script execution into isolated processes
  (out-of-process script) as a hardening milestone, with the `rustium-js`
  boundary already structured as a protocol-like interface to make that
  evolution possible without rewrites.
- All values crossing the boundary are validated engine-side; script
  errors are converted to engine `Result`s, never propagated as panics.

## 5. Spike checklist (pre-Phase 6 gate)

Status: **executed** 2026-11-17 — see
`docs/spikes/2026-11-17-js-engine.md`. The decision is recorded in
ADR-0012 (Boa adopted).

1. Build `mozjs` on Windows x64, Linux x64, macOS, and a CI Android
   triple; record toolchain requirements.
2. Embed a minimal runtime: create context, evaluate a script, expose one
   host object, collect garbage — measured.
3. Benchmark: eval + host-call round-trip latency; GC pause behavior.
4. License audit: confirm MPL-2.0 file isolation and our allow-list.
5. Write ADR-0003 revision with the decision and evidence.

## 6. Phase 6 implemented subset (2026-11-18)

ADR-0012 decides on Boa; implementation lives in `rustium-js` (engine
abstraction, zero `unsafe`, engine-neutral values, host bridge) and
`rustium-webapi` (DOM-facing API over `rustium-dom`'s tree and event
registry). The shell runs inline `<script>` elements after parsing,
before style recalc/layout/paint.

Supported script surface:

- globals `window`, `document`;
- `document.getElementById(id)`, `document.querySelector(sel)`,
  `document.querySelectorAll(sel)`, `document.title`,
  `document.createElement(tag)`, `document.body`,
  `document.addEventListener(type, fn)`;
- element properties `textContent`, `id`, `className`, `tagName`
  (read-only), methods `getAttribute`, `setAttribute`, `appendChild`,
  `addEventListener(type, fn)`;
- DOM dispatch fires registered script listeners with `this === target`
  and the event type name as the first argument; capture-phase script
  listeners are not supported yet;
- the `load` event is dispatched after all inline scripts;
- a `<meta http-equiv="Content-Security-Policy">` policy is enforced at
  the script boundary (`script-src`) and for URL-bearing DOM attribute
  writes (`connect-src`/`default-src`); unknown expressions deny;
- exceptions become `Error::Js` / `ScriptedPage::script_errors`, never
  panics; scripts are isolated one runtime per page.

Not implemented (fail loudly or are documented as absent): external
scripts (`src`), module scripts, timers, network/fetch, CSSOM,
`innerHTML`, `removeChild`, form APIs, promise microtasks beyond Boa's
job queue, cross-realm object sharing, script isolation processes.


Only after this checklist may Phase 6 begin (per ROADMAP.md).
