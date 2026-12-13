# JavaScript Boundary Security Review (Phase 6, ADR-0012)

Date: 2026-11-18. Scope: `rustium-js`, `rustium-webapi`, the shell's
inline-script execution path, and the diagnostic binary's `script` /
`window` commands. This is the review required by Phase 6's exit
criteria; it records what is enforced and what is not implemented.

## 1. Threat model

Scripts are **hostile input**. In scope for this phase:

- a script throwing an exception (must not abort the process or other
  scripts);
- a script asking for an unsupported API (must fail loudly, not fake
  success);
- a script mutating DOM state shared with other scripts on the same
  page (defined, single-threaded visibility);
- a script attempting to reach another page's realm or Rust internals.

Out of scope for this phase (documented, not claimed as mitigated):
side-channel/spectre-class attacks, JIT hardening (the chosen engine
has no JIT), resource exhaustion from infinite loops (no execution
budget/timer implemented), cross-origin network access (no network
stack exists yet), and out-of-process isolation.

## 2. What is enforced

1. **Engine containment.** Only `rustium-js` depends on `boa_engine`.
   Other crates see engine-neutral `rustium_js::Value` / `JsError`.
   There is no path for a script to receive a Rust reference: host
   objects carry opaque `u64` ids resolved by a bridge in Rust.
2. **Zero unsafe.** Workspace `unsafe_code = "forbid"` is unchanged;
   no ADR carve-out was granted. Host functions use Boa's safe
   `from_copy_closure`; the `unsafe` closure variants are not used.
   Boa's own internals are third-party code, not Rustium code.
3. **Exception translation.** Script errors become `JsError` /
   `Error::Js`; `ScriptedPage::script_errors` reports each failing
   script and the page pipeline continues. No panic path is reachable
   from a script exception.
4. **Bridge lifetime.** `HostHandle` stores a `Weak` reference; a dead
   bridge fails loudly instead of using stale state. Listener
   callbacks live in a global object holder, so Boa's GC traces them.
5. **Realm isolation.** One runtime owns one realm and one global
   object; two runtimes never share script state (unit-tested). There
   is no `eval` bridge between runtimes.
6. **Documented surface.** Unsupported methods return an error from
   the host bridge (`document.querySelector` etc.), so a script
   cannot silently believe it succeeded.

## 3. Limitations and residual risks

- **Cooperative execution budget (ADR-0032).** Each `JsRuntime` now has
  finite Boa `RuntimeLimits` (1,000,000 loop iterations, recursion 512,
  stack 10 KiB). Exhaustion becomes `JsError`/`Error::Js` and cannot be
  swallowed by script `try`/`catch`. This is a VM-level budget, not a
  wall-clock watchdog, preemptive interruption or process sandbox: host
  functions that block outside the VM remain out of scope.
- **No cross-origin policy yet.** There is no origin model wired into
  script execution; when networking (Phase 7) and multiple documents
  arrive, a separate runtime per document is the isolation boundary
  and a more complete origin policy must be written before sharing
  any object graph.
- **Bubble-only script registration.** Scripts can register bubble-phase
  listeners; capture-phase registration from scripts is still not
  supported, while Rust listeners can use it (ADR-0039).
- **Script `Event` subset.** Listeners receive a small `Event` object
  with read-only metadata plus `preventDefault`, `stopPropagation` and
  `stopImmediatePropagation` (ADR-0039). There are no mouse/keyboard
  objects or trusted flags; propagation flags are applied back to the
  DOM event before the next listener runs.
- **All DOM state is single-threaded.** Script callbacks and DOM
  mutation happen on one thread; the runtime's thread-local bridge
  registry relies on this (documented in `rustium-js`).
- **Boa conformance.** The engine is an interpreter with partial ECMAScript
  coverage; do not derive security assumptions from language features
  that are not implemented.

## 4. Verification

- `rustium-js`: exception, realm isolation, dead-bridge, host round-trip
  and listener invocation unit tests.
- `rustium-webapi`: DOM mutation, create/append, alias, event handler,
  unknown-method tests.
- `rustium-shell` and `tests/integration/tests/scripts.rs`: scriptable
  sample page, event handler mutation, error isolation between
  scripts, external-script rejection.
- Workspace gates: `cargo test --workspace`, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo fmt --all --check`.
