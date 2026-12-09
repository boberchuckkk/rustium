# Phase 9 WebAssembly baseline (ADRs 0028–0029)

Date: 2026-12-09 — Rustium 0.2.0, Windows x86-64.

Runtime: `wasmi` 2.0.5 (pure-Rust interpreter, no JIT), adopted in
ADR-0029. Verified crates.io metadata: `wasmi` MSRV 1.86, license
MIT/Apache-2.0; `wasmtime` 43.0.2 MSRV 1.91 and a much larger default
feature set; `wasmparser` 0.264.0 MSRV 1.88. Workspace MSRV stays 1.91.

`rustium-wasm::WasmModule` compiles WAT/binary modules with validation
and fuel metering, rejects unsatisfied imports, and exposes exported
functions with i32/i64/f32/f64 values. No WASI, filesystem, network or
host functions are available unless explicitly added.

Correctness gates: 5 `rustium-wasm` tests (add call, missing export,
import rejection, tiny fuel budget, version lockstep); CLI smoke test:
`rustium-test-browser wasm tests/integration/fixtures/add.wat add 19 23`
returns 42. Full workspace suite passes (0 failures).

No benchmark claimed for computation throughput yet: measurements must
use our criterion harness before any performance statement is made.
This slice establishes the runtime, not a speed claim.
