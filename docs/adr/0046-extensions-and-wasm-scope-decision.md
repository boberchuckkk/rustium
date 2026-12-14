# ADR-0046: Extensions and JS WebAssembly scope decision

Date: 2026-12-14
Status: Accepted

## Context

The next-milestone plan required ADR-0025 to be accepted before any
extension implementation, and required a measured runtime decision
before adding a JIT path. ADR-0028/0029 already selected the wasmi
interpreter without JIT. The engine still has no isolated worlds, no
extension resource loader, no messaging channel and no process
sandbox.

## Decision

1. ADR-0025 is accepted as **research and scope only**. No extension
   API, content scripts, isolated worlds or messaging are implemented
   in this milestone.
2. The WebAssembly runtime remains wasmi per ADR-0029. No JIT spike or
   wasmtime adoption is authorized; a future JIT decision needs a new
   spike with measured evidence and a security review of its `unsafe`
   boundary.
3. No JS `WebAssembly` global is added. The existing engine-side
   `WasmModule` API stays the only WASM surface.
4. Android backend work is blocked until a device or emulator test can
   be executed; no platform support is claimed.

## Consequences

- The privacy and `unsafe_code = "forbid"` guarantees are unchanged.
- This decision must be revisited explicitly before any extension or
  JIT work; absence of a claim is intentional.
