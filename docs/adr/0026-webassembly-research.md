# ADR-0026: WebAssembly Execution Research and Scope

Date: 2026-11-30
Status: Proposed (design only; no implementation permitted before
acceptance, per ROADMAP Phase 9+ "WebAssembly execution via the
`rustium-js` abstraction boundary")

## Context

ROADMAP Phase 9+ lists WebAssembly execution through `rustium-js`.
There is no Web API, no toolchain integration and no WASM crate in the
workspace today. Rustium's constraints are strict: zero `unsafe`, no
new dependency without justification, stable toolchain, no network
unless explicit.

## Research summary (no code changes)

1. **Candidate runtimes.** `wasmtime` (Bytecode Alliance) is the
   reference embeddable WASM engine with WASI, a stable API and
   `wasmtime-wasi`; it is pure Rust but internally uses `unsafe` in
   its own crates (allowed; `unsafe_code = "forbid"` applies to
   Rustium code, not third-party internals) and ships a Cranelift
   backend needing no C++. `wasmi` is a small interpreter closer to
   the "no native-code JIT" posture; slower. `wasm3`/`wazero` are not
   Rust. The existing `rustium-js` (Boa) does not execute WASM itself
   and has no WASM binding today.
2. **WebAssembly vs JS boundary.** `rustium-js` exposes a neutral
   `Value` bridge; WASM would be a *separate* runtime reached through
   a new `rustium-js::wasm` module (or `rustium-wasm` crate), not a
   replacement for Boa. Web pages' `<script type="module">` WASM is
   out of scope for this slice.
3. **JS↔WASM interop.** A later phase needs JS `WebAssembly` API
   (`instantiate`, `compile`, `Memory`, `Table`, `Global`,
   `callbacks`) mapped to the chosen engine; that API has no home yet.
4. **WASI.** WASI filesystem/network access must be *off* by default;
   any capability is an explicit grant checked by the Phase 8 PEP
   model, not ambient access. Privacy invariants (no telemetry, no
   hidden network) are unaffected if WASI network is not enabled.
5. **MSRV/licensing.** `wasmtime` is Apache-2.0; current versions have
   MSRV around 1.86+; would need re-verification at adoption time.
6. **Unsafe policy.** Third-party unsafe inside `wasmtime` is
   acceptable; we would not add unsafe to Rustium. We would require
   `wasmtime`'s `unsafe` isolation invariants to be documented and a
   fuzz target (already having `tests/fuzz`, Phase 8).

## Decision (proposed, not accepted)

1. Prefer **`wasmtime`** for full WASM + optional WASI behind a feature
   flag, *or* **`wasmi`** if a no-JIT build is preferred; decide at
   acceptance with a measured spike.
2. Create a `rustium-wasm` crate (not `rustium-js` internals) exposing
   a safe `WasmRuntime`; bridge JS `WebAssembly` in `rustium-webapi`
   only if Web-API exposure is a goal.
3. No WASI filesystem/network by default; explicit capabilities.
4. No `unsafe`, no telemetry, no new requirement to change toolchain.

## What this slice does and does not decide

- Not accepted for implementation. This ADR records research, a
  candidate list and scope, per ROADMAP.
- No dependency is added now.

## Consequences

- A later WASM phase has a written starting point, but still needs a
  measured spike, license check, unsafe-isolation review and tests.
