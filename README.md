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
| `.github/workflows/ci.yml`   | Cross-platform CI workflow (Windows/Linux/macOS; GPU parity opt-in) |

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
cargo run -p rustium-fuzz -- all 2000 3   # stable fuzz harnesses
cargo run -p rustium-test-browser  # diagnostic binary
cargo run -p rustium-test-browser -- --version
cargo run -p rustium-test-browser -- fetch https://example.com/ out.bin
cargo test -p rustium-integration --test gpu_parity -- --ignored  # needs a wgpu adapter
```

## Current status

**Phase 9+ — Web platform breadth** (see [ROADMAP.md](ROADMAP.md)):
layout slices — **flex and grid** (ADRs 0015/0016) and **PNG images**
(ADR-0017) over the existing block/inline engine. `display: flex` with
row/column, `justify-content`, `align-items`, `gap`; `display: grid` with equal
columns, row-major placement and `gap`; `<img>` with local/data-only sources,
CSP `img-src` and byte-identical GPU/software blits; backend-independent
hit-testing over painted geometry (`docs/baselines/phase9.md`,
`docs/baselines/phase9-images.md`, `docs/baselines/phase9-hit.md`,
`docs/baselines/phase9-a11y.md`,
`docs/baselines/phase9-gap.md`,
`docs/baselines/phase9-span.md`,
`docs/baselines/phase9-webapi.md`,
`docs/baselines/phase9-forms.md`). Security boundaries, inline scripts
and the explicit fetcher from Phases 6–8 remain in place. Grid gaps,
`srcset`/SVG/animation, forms, WebAssembly, extensions and Android are
still future work.

**Engine pipeline:** HTML → DOM → CSS subset → style → layout → display
list → software raster or GPU compositor, with inline scripts before
styling and an explicit GET-only fetcher (ADRs 0010–0014).

```sh
cargo run -p rustium-test-browser -- script page.html out.png 200 150
cargo run -p rustium-test-browser -- fetch http://localhost:8080/resource out.bin
```

Everything outside the implemented subset fails loudly. See
ARCHITECTURE.md §2 for per-crate status, `docs/js-security.md` and
SECURITY.md for boundary reviews.

## License

Dual-licensed under either of

- MIT license ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the Work by You to the Licensor shall be under
the terms of both licenses, without any additional terms or conditions.
