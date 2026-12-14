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
- [CHANGELOG.md](CHANGELOG.md) — release notes
- [docs/limitations.md](docs/limitations.md) — explicit known limitations
- [docs/public-api.md](docs/public-api.md) — public crate/API map
- [docs/next-milestone.md](docs/next-milestone.md) — next tasks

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

**v0.1.0 — public technical release** (see [CHANGELOG.md](CHANGELOG.md)).
The engine is modular and independently implemented (not a Chromium,
WebKit or Servo wrapper). Implemented slices: HTML/DOM/CSS subset,
block/inline/flex/grid layout with a partial box model, software and
byte-identical GPU paint, PNG images, hit testing, accessibility
groundwork, a Boa-based JS runtime with a small DOM API, an explicit
GET-only fetcher, in-memory storage, and wasmi-based WASM computation.

Known gaps are listed in [docs/limitations.md](docs/limitations.md):
no full standards conformance, no process sandbox, no form
submission/overflow/scrolling, no extensions, no Android backend. CI is
green on Windows, Linux and macOS (run `48621911266`); GPU parity is
opt-in on a machine with a wgpu adapter.

**Unreleased:** P0 hardening adds a finite JS execution budget, CSP
response headers, bounded redirects, fetch cancellation, origin-scoped
storage partitions and a blocking `cargo-deny` CI job. P1 adds
deterministic timers, DOM collections/mutation APIs, a script-visible
`Event` object and an inline `style` bridge. This is not a new release or
tag; see [docs/baselines/p0.md](docs/baselines/p0.md),
[docs/baselines/p1.md](docs/baselines/p1.md),
[docs/baselines/p2.md](docs/baselines/p2.md),
[docs/baselines/p3.md](docs/baselines/p3.md),
[docs/baselines/p4.md](docs/baselines/p4.md) and ADRs 0032–0046.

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
