# ADR-0006: Dual Licensing (`MIT OR Apache-2.0`) and Dependency Policy

Date: 2026-11-12
Status: Accepted

## Context

The project must select a license for its own code and define which
licenses are acceptable for dependencies. Ecosystem compatibility matters:
most of the Rust ecosystem (and the libraries Rustium is likely to adopt —
markup5ever, cssparser, wgpu, rustls, tracing) is distributed under MIT or
Apache-2.0; SpiderMonkey bindings are MPL-2.0.

## Decision

1. Rustium's own code is dual-licensed **`MIT OR Apache-2.0`**
   (`LICENSE-MIT`, `LICENSE-APACHE`), the Rust ecosystem convention:
   maximally permissive for adopters while keeping patent protections of
   Apache-2.0 available.
2. Dependencies must hold licenses from the `deny.toml` allow-list
   (MIT, Apache-2.0, BSD-2/3, ISC, MPL-2.0, Unicode-3.0, Zlib, CC0-1.0,
   Apache-2.0 WITH LLVM-exception). Anything else requires an ADR with a
   compatibility analysis.
3. `cargo-deny` enforces the allow-list and source policy (crates.io
   only) in CI.
4. Copyright: "The Rustium Project Authors".

## Alternatives considered

- **MPL-2.0 for Rustium itself** — reasonable file-level copyleft, but the
  dual MIT/Apache convention maximizes ecosystem interoperability and
  adoption for an engine intended to be embedded.
- **GPL-family** — incompatible with large parts of the likely dependency
  ecosystem and hostile to embedding use cases; rejected.
- **Single Apache-2.0** — acceptable, but MIT dual-licensing removes
  friction for tooling that handles only MIT.

## Consequences

- MPL-2.0 dependencies (e.g. SpiderMonkey bindings) are usable without
  infecting engine code.
- Every new dependency triggers a license check via `cargo-deny`; the
  allow-list change itself requires review.
- No third-party code is vendored without recording its license and
  origin.
