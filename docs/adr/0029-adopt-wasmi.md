# ADR-0029: Adopt wasmi as the Phase 9 WebAssembly Runtime

Date: 2026-12-09
Status: Accepted (supersedes ADR-0028's deferral)

## Context

ADR-0028 recorded a measured-data gap and deferred WASM adoption. Fetched
crates.io metadata (2026-12-09):

| Crate        | Version | License                                  | MSRV  | Model                    |
|--------------|---------|------------------------------------------|-------|--------------------------|
| `wasmtime`   | 43.0.2  | Apache-2.0 WITH LLVM-exception           | 1.91  | JIT (Cranelift), WASI    |
| `wasmi`      | 2.0.5   | MIT/Apache-2.0                           | 1.86  | pure-Rust interpreter    |
| `wasmparser` | 0.264.0 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 1.88 | parser only |

Limits verified with `cargo info`: wasmtime's default feature set is
very large (component model, async, cache, parallel compilation,
coredump, debugging) and its MSRV equals our workspace MSRV; wasmi has a
small default set (std, wat, validate, memory64) and a lower MSRV.

## Decision

1. Adopt **wasmi 2.0.5** (pure-Rust interpreter, no JIT) in a new
   `rustium-wasm` crate. This matches the project's measured-performance
   posture (no JIT claims without data), stable toolchain and small
   dependency surface.
2. Scope: instantiate validated WASM modules from binary/WAT, call
   exported functions with `i32`/`i64`/`f32`/`f64` arguments/results,
   fuel metering, no WASI imports by default. Any import is rejected
   unless explicitly provided by the host (fail closed).
3. `rustium-wasm` is independent of `rustium-js`; JS `WebAssembly`
   exposure is a later ADR. No renderer/storage/network coupling.
4. No `unsafe` in Rustium code; third-party unsafe is confined to wasmi.
5. MSRV stays 1.91 (wasmi needs 1.86).

## Consequences

- WebAssembly is real but narrow: computation only, no system access.
- A future JS `WebAssembly` API can wrap `rustium-wasm` without changing
  the runtime.
- A wasmtime-based JIT path would require a new ADR with measurements.
