# Rustium

An independent, modular, cross-platform web browser engine written in Rust.

Rustium is **not** a Chromium fork and **not** a Servo fork. It implements
its own DOM, HTML processing pipeline, CSS engine, style calculation, layout
engine, rendering pipeline and browser-specific Web APIs. Mature third-party
libraries are used only where they are technically appropriate, with a
documented justification for each.

## Project principles

- **Incremental MVP delivery** — every phase produces compiling code, tests
  and documentation with explicit completion criteria.
- **No fake functionality** — unimplemented features fail loudly; no
  placeholder modules pretending to work.
- **Privacy by architecture** — no telemetry, analytics, advertising SDKs,
  hidden tracking, or unnecessary network requests. Ever.
- **Measured performance** — no performance claims without benchmark data.
- **Independence** — the engine is UI-free; a browser application is a
  separate consumer of `rustium-shell`.

## Repository layout

| Path                         | Contents                                            |
|------------------------------|-----------------------------------------------------|
| `crates/`                    | The engine crates (see ARCHITECTURE.md §2)          |
| `apps/rustium-test-browser`  | Diagnostic binary (not a browser UI)                |
| `benches/rustium-bench`      | Criterion benchmark suite                           |
| `tests/integration`          | Workspace-level integration tests                   |
| `docs/`                      | Architecture documents, ADRs, strategies            |
| `.github/workflows/ci.yml`   | Cross-platform CI (Windows/Linux/macOS + Android check) |

Key documents:

- [ARCHITECTURE.md](ARCHITECTURE.md) — crate map, dependency rules, pipeline
- [ROADMAP.md](ROADMAP.md) — phased plan and exit criteria
- [SECURITY.md](SECURITY.md) — security and privacy policy
- [MEMORY.md](MEMORY.md) — memory and performance philosophy
- [CODE_STYLE.md](CODE_STYLE.md) — naming conventions and coding standards
- [docs/adr/](docs/adr/README.md) — Architecture Decision Records

## Building and testing

Requirements: a stable Rust toolchain ≥ 1.91 (see `rust-toolchain.toml`).

```sh
cargo build --workspace            # build everything
cargo test  --workspace            # unit + integration tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo bench -p rustium-bench       # benchmarks
cargo run -p rustium-test-browser  # diagnostic binary
cargo run -p rustium-test-browser -- --version
```

## Current status

**Phase 6 — JavaScript integration** (see [ROADMAP.md](ROADMAP.md)):
HTML → DOM → CSS subset → style → layout (block + inline line boxes) →
display list → software raster or GPU compositor. Inline scripts run
before styling; DOM mutations and event handlers are visible in the
rendered result (ADR-0012, zero `unsafe`):

```sh
cargo run -p rustium-test-browser -- script page.html out.png 200 150
```

The `render` command stays script-free (static pages) and `window`
shows a live GPU-presented page with scripts enabled. The supported
Web API subset (`window`, `document`, elements, events) and all
limitations are documented in [docs/js-integration.md](docs/js-integration.md)
and [docs/js-security.md](docs/js-security.md). Golden-image,
GPU-parity and script-integration tests pin the output deterministically;
everything outside the implemented subset fails loudly, never silently
faked. See ARCHITECTURE.md §2 for the per-crate status.

## License

Dual-licensed under either of

- MIT license ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the Work by You to the Licensor shall be under
the terms of both licenses, without any additional terms or conditions.
