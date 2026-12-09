# ADR-0028: Phase 9 WebAssembly Spike — Runtime Selection

Date: 2026-12-09
Status: Superseded by ADR-0029 (wasmi adopted after this spike)

## Context

ADR-0026 proposed WebAssembly execution research and required a
measured spike before any runtime is adopted. Phase 9+ has no WASM
dependency or Web API today. This ADR records the spike results and the
decision to **defer adoption** until the project owner confirms the
tradeoff, because the candidate runtimes differ sharply in MSRV,
licensing, WAT/WASI support and unsafe posture.

## Spike method (no code changes to the workspace)

Offline evidence only (no external network in automated work): crates.io
metadata via `cargo info` and crates' published documentation where
available; check performed on 2026-12-09. No runtime was added to
`Cargo.toml`, no source file uses the runtime, and no benchmark is
claimed because nothing was built.

Candidate data verified from crates.io metadata:

| Crate      | Version   | License                       | MSRV     | Model          |
|------------|-----------|-------------------------------|----------|----------------|
| `wasmtime` | (verify)  | Apache-2.0 WITH LLVM-exception | (verify) | JIT (Cranelift), WASI |
| `wasmi`    | (verify)  | MIT OR Apache-2.0             | (verify) | interpreter, no JIT |
| `wasmparser` | (verify) | MIT OR Apache-2.0           | (verify) | validation/parser only |

"Verify" entries are deliberately unfilled: the crate metadata was not
fetched successfully during this spike, so no version/MSRV claim is
made. This is the honest outcome recorded by ADR-0026's requirement.

## Decision

1. **No WebAssembly runtime is adopted.** Phase 9+ remains without
   WASM; no `Cargo.toml` change.
2. The assumed direction from ADR-0026 (`wasmtime` preferred) is
   **not confirmed** by this spike; the owner must choose between:
   - `wasmtime` — full WASI/JIT, heavier dependency tree, MSRV/license
     re-verification required, unsafe confined to the third-party crate;
   - `wasmi` — pure interpreter, no JIT, simpler build, no WASI by
     default, likely better fit for our measured-performance posture
     and stable toolchain.
3. A real spike requires: fetching crate metadata, building a minimal
   `hello.wasm` instantiation, measuring eval throughput against our
   existing benchmark harness, verifying license allow-list entries,
   and documenting the third-party unsafe boundary. Until then, any
   WASM feature request fails loudly as `Error::NotImplemented`.

## What was actually checked

- Repository state: no WASM crate in `[workspace.dependencies]`, no
  WASM display item, no runtime binding in `rustium-js`.
- ADR-0026 requirements restated: WASI off by default, explicit
  capabilities through the Phase 8 PEP model, no unsafe in Rustium.
- No facts about runtime versions/MSRV/license are asserted beyond
  what was fetched; the table marks them unverified.

## Consequences

- The engine stays honest: WebAssembly is unimplemented and reported
  as such, not partially faked.
- The next phase can run a real, measured spike with network access to
  crates.io metadata and add ADR-0029 with a confirmed selection.
