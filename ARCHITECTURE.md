# Rustium Architecture

Status: living document (owned by the project; updated as decisions change).

Rustium is an independent, modular, cross-platform web browser engine written
primarily in Rust. This document describes the architecture established in
Phase 0: the crate decomposition, the dependency rules between components,
the content pipeline, and the cross-cutting engineering policies.

Rustium is **not** a Chromium fork and **not** a Servo fork. No source code is
copied from either project. Third-party libraries are used only for mature,
well-maintained functionality (parsers, protocol implementations, GPU
abstractions), never to avoid designing the engine's own architecture.

## 1. Goals and non-goals

Goals:

- High web standards compatibility over time.
- Efficient, measurable memory management.
- Strong security architecture (origins, sandbox boundaries, policy
  enforcement points).
- No telemetry, analytics, advertising SDKs or hidden tracking — ever.
- Cross-platform: Windows 10/11 x64, Linux x64, macOS, Android.
- Future compatibility with Chrome Web Extensions.

Non-goals:

- Byte-for-byte compatibility with Chromium internals.
- Implementing a JavaScript interpreter from scratch.
- Embedding a browser UI in the engine (the engine is UI-free; a browser
  application is a separate consumer).

## 2. Crate map

The engine is a Cargo workspace. Each crate owns one stage of the pipeline
and a clear API surface. Crates are versioned in lockstep with the workspace.

| Crate                 | Responsibility                                                            | Status (Phase 5)      |
|-----------------------|---------------------------------------------------------------------------|-----------------------|
| `rustium-core`        | Versioning, engine-wide error model, cross-cutting primitives             | implemented (minimal) |
| `rustium-html`        | HTML tokenization and tree construction                                   | implemented (Phase 2: full html5ever tree construction, namespaces, DOCTYPE, template contents, fragment parsing; conformance corpus 94% of runnable) |
| `rustium-dom`         | Document Object Model: nodes, elements, attributes, events                | implemented (Phase 2: doctype/namespace types, mutation API, event target model) |
| `rustium-css`         | CSS parsing and syntax: stylesheets, selectors                            | implemented (Phase 3: complex selectors — combinators, attributes, pseudo-classes, selector lists, `!important`, full specificity; `cssparser` deferred per ADR-0008) |
| `rustium-style`       | Selector matching, cascade, computed values                               | implemented (Phase 3: complex selector matching, full cascade sort over UA+author origins with `!important`, per-property inheritance table in `docs/css.md`; Phase 4: `display: inline` as a real value) |
| `rustium-text`        | Font data, metrics, measurement, whitespace, bidi groundwork, glyph rasterization | implemented (Phase 4: embedded Go Regular font via `ab_glyph`, ADR-0009) |
| `rustium-layout`      | Box tree, block/inline/flex/grid layout, fragmentation                    | implemented (Phase 4 block+inline; Phase 9 flex + equal-column grid, PNG hit map, ADR-0015/0016/0018; gaps/spanning still future) |
| `rustium-renderer`    | Display list consumption, painting, presentation                          | implemented (Phase 4: software raster + anti-aliased real-font glyphs; Phase 5: GPU compositor over `wgpu` compute — ADR-0010 — byte-identical to the software path, plus surface presentation) |
         │                  │                     │                │
         │                  │                     ▼                ▼
| `rustium-network`     | HTTP(S) fetch pipeline, cache hooks                                       | implemented (Phase 7: GET-only synchronous fetcher, policy PEP, ADR-0013) |
| `rustium-storage`     | HTTP cache, cookies, future site storage                                  | implemented (Phase 7: in-memory HttpCache + CookieJar, ADR-0013) |
| `rustium-security`    | Origin model, CSP hooks, sandbox boundaries                               | implemented (Phase 7 origin + fetch PEP; Phase 8 CSP PEP and shared origin parser, ADR-0014) |
| `rustium-platform`    | OS abstraction: threads, timers, filesystem, windowing traits             | implemented (Phase 5: `WindowHost` window boundary trait; winit implementation behind the `winit` feature — ADR-0010) |
| `rustium-image`       | PNG decoding into neutral RGBA8 image data                                 | implemented (Phase 9: ADR-0017; local/data sources only) |
| `rustium-js`          | Script runtime behind an abstraction layer: lifecycle, value bridge, host objects | implemented (Phase 6: Boa 0.22, zero unsafe, ADR-0012) |
| `rustium-wasm`        | Sandboxed WebAssembly computation (wasmi, no WASI)                                 | implemented (Phase 9, ADR-0029) |
| `rustium-webapi`      | Script-visible window/document/element/event subset over the DOM                | implemented (Phase 6 DOM bridge + events; Phase 9 querySelector, ADR-0022) |
| `rustium-shell`       | Engine facade: assembly, page lifecycle, frame scheduling                 | implemented (Phase 1 static render; Phase 6 inline-script path) |
| `rustium-test-browser`| Diagnostic binary (not a browser UI)                                      | implemented (render, script, window commands) |
| `rustium-bench`       | Benchmarks: startup, memory, CPU, rendering, resource loading             | implemented (startup + Phase 1/2/4 CPU + Phase 5 GPU + Phase 6 JS) |
| `rustium-conformance` | Conformance harness for vendored corpora                                  | implemented (Phase 2: html5lib tree corpus; Phase 3: generated CSS selectors + cascade corpora, regression gates) |
| `rustium-integration` | Workspace-level integration tests                                         | implemented (Phase 1 golden images + Phase 5 GPU parity + Phase 6 scripts) |

A "scaffold" crate is an honest declaration of scope: it compiles, documents
what it will own and what it must not do, and contains no fake
functionality. Functionality lands crate by crate in later phases.

## 3. Dependency rules

Crate-to-crate dependencies are explicit, acyclic and reviewed. The intended
data-flow edges (implemented incrementally as crates gain content):

```text
                    ┌───────────────┐
                    │ rustium-core  │  (dependency root; depends on nothing)
                    └──────┬────────┘
        ┌──────────────────┼───────────────────────────────┐
        ▼                  ▼                               ▼
  rustium-html        rustium-css                     rustium-platform
        │                  │                               │
        ▼                  ▼                               ▼
  rustium-dom ──────▶ rustium-style ─────▶ rustium-layout ────▶ rustium-renderer
        │                  │                     │                │        │
        │                  │                     ▼                ▼        ▼
        │                  │              rustium-text (font       rustium-platform
        │                  │              data, metrics,          (window boundary
        │                  │              measurement;            trait; winit behind
        │                  │              ADR-0009)                 a feature; ADR-0010)
        ▼                  │
  rustium-js ───▶ rustium-webapi ───▶ rustium-dom (events)
  rustium-network ◀─── rustium-storage (implements CacheStore)
  rustium-security (consulted by network, dom, webapi, js)
                    ┌──────────────┴─────────────┐
                    ▼                            ▼
              rustium-shell ──────────────▶ (engine consumers:
              assembles everything above      test browser, future UI)
```

Hard rules:

1. **`rustium-core` depends on nothing.** No `rustium-*` dependency, no
   exceptions.
2. **No cycles.** If two crates need each other, the shared concept moves
   down into `rustium-core` or into a new lower-level crate.
3. **The pipeline flows one way:** `html → dom → css → style → layout →
   renderer`. A later stage must never depend on an earlier stage's
   internals; it consumes defined interfaces.
   - `rustium-dom` must not know about HTML parsing details.
   - `rustium-renderer` must not know about style computation; it paints
     geometry and ordering it receives.
4. **Engine/UI separation.** `rustium-shell` is the only assembly point.
   It must not contain UI code, and no engine crate may depend on a UI
   toolkit.
5. **Scripting boundary.** Only `rustium-webapi` may bridge engine state to
   `rustium-js`; engine crates themselves must not depend on the script
   runtime.
6. **Platform boundary.** OS-specific code lives only in
   `rustium-platform` (and backend-specific code in `rustium-renderer`).
   Shared engine code must compile for all targets without `cfg` forks.
   - `rustium-renderer` depends on `rustium-platform` only through the
     `WindowHost` trait (window handles + size + redraw requests;
     ADR-0010) — never on a concrete windowing toolkit. The `winit`
     implementation lives in `rustium-platform` behind an optional
     feature that only applications enable.

Dependency edges are declared in each crate's `Cargo.toml` and reviewed in
code review; an edge not listed here requires an ADR.

## 4. Content pipeline

The pipeline is documented in detail in [docs/pipeline.md](docs/pipeline.md).
Summary:

```text
bytes ──▶ HTML parser ──▶ DOM ──▶ CSS parse ──▶ selector matching ──▶ cascade
                                                                     │
     display list ◀── layout (box tree, geometry) ◀── computed styles
            │
            ▼
      renderer (raster/GPU paint) ──▶ surface or image
```

Key properties:

- Each stage produces a well-defined intermediate representation; stages
  communicate through data, not through shared mutable state.
- Invalidation and incremental recomputation are per-stage concerns with
  defined dirty-propagation contracts (introduced when stages gain
  incrementality).
- Scripts (via `rustium-webapi`) can mutate the DOM and stylesheets, which
  dirties downstream stages; the shell decides when a frame is produced.

## 5. Concurrency model (planned)

Phase 0 fixes the model at a high level; details evolve with evidence.

- Each document is primarily processed on one thread (DOM, style, layout
  are not freely shared across threads; types use single-thread ownership
  unless explicitly designed otherwise).
- The renderer is a boundary: display lists are immutable snapshots sent
  to the paint/present thread.
- Networking and storage run on async executors (`rustium-network`); they
  hand results back to the document thread through explicit channels.
- A JavaScript engine runtime is associated with a realm group; the
  threading plan is finalized with the JS integration phase (see
  [docs/js-integration.md](docs/js-integration.md)).

## 6. Error handling policy

- `rustium-core` defines the engine error type; crates add variants or
  their own error types converting `Into` the engine error.
- Unimplemented functionality fails loudly
  (`Error::NotImplemented("...")`) — never silently, never by pretending
  to succeed.
- `unsafe` is forbidden workspace-wide (`unsafe_code = "forbid"`).
  If a component genuinely needs `unsafe` (e.g. a GPU binding), an ADR
  must carve out a scoped exception with a justification and safety
  documentation requirements.
- `panic!`/`unwrap` are allowed only for provably unreachable states
  (invariants upheld by construction), with a comment explaining why.

## 7. Privacy architecture

Enforced in CI and code review, detailed in [SECURITY.md](SECURITY.md):

- No telemetry, analytics or advertising SDKs at runtime.
- No network requests except those serving an explicit user/document
  request.
- `cargo-deny` blocks unknown sources; dependency additions require a
  written justification and a license/maintenance review.

## 8. Directory layout

```text
rustium/
├── Cargo.toml              # workspace manifest, shared deps, lint policy
├── rustfmt.toml            # formatting policy (CI-enforced)
├── deny.toml               # license/source policy (cargo-deny)
├── rust-toolchain.toml     # stable channel pin (does not alter user toolchain)
├── ARCHITECTURE.md         # this document
├── ROADMAP.md              # phased delivery plan and exit criteria
├── SECURITY.md             # security and privacy policy
├── MEMORY.md               # memory & performance philosophy
├── CODE_STYLE.md           # naming conventions and coding standards
├── LICENSE-MIT / LICENSE-APACHE
├── apps/
│   └── rustium-test-browser/   # diagnostic binary
├── benches/
│   └── rustium-bench/          # criterion benchmark suite
├── crates/                     # the engine crates (see §2)
├── docs/
│   ├── adr/                    # Architecture Decision Records
│   ├── baselines/              # per-phase recorded benchmark baselines
│   ├── conformance/            # conformance corpus reports (per corpus)
│   ├── js-integration.md       # JavaScript integration strategy
│   ├── pipeline.md             # HTML→DOM→CSS→Style→Layout→DisplayList→Renderer
│   ├── dependencies.md         # dependency selection policy
│   └── benchmarks.md           # benchmark structure and methodology
├── tests/
│   ├── conformance/             # conformance harness + vendored corpora
│   └── integration/            # workspace-level integration tests
└── .github/workflows/ci.yml    # cross-platform CI
```

## 9. Build, test, benchmark

```sh
cargo build --workspace            # build everything
cargo test  --workspace            # unit + integration tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo bench --workspace            # criterion benchmarks
cargo run -p rustium-test-browser  # diagnostic binary
```

## 10. Decision records

Architectural decisions are recorded in `docs/adr/` using ADR-0000's
template. Current records:

- ADR-0001 — Rust as the implementation language.
- ADR-0002 — Modular Cargo workspace with strict crate boundaries.
- ADR-0003 — JavaScript engine behind an abstraction layer (SpiderMonkey
  primary candidate).
- ADR-0004 — HTML parsing: own pipeline on top of a candidate parsing
  library (`html5ever`).
- ADR-0005 — Rendering backend strategy (candidate: `wgpu`, with a
  software raster path for tests). Adopted in ADR-0010.
- ADR-0006 — Dual licensing `MIT OR Apache-2.0` and dependency license
  compatibility rules.
- ADR-0007 — Phase 1 text rendering with an embedded monospace bitmap
  font (superseded by ADR-0009 in Phase 4).
- ADR-0008 — Keep the in-crate CSS parser for Phase 3; defer
  `cssparser` (re-evaluation point recorded).
- ADR-0009 — Phase 4 text pipeline: `rustium-text`, `ab_glyph`,
  embedded Go Regular.
- ADR-0010 — GPU compositor: `wgpu` 30 compute path over the display
  list, `rustium-platform::WindowHost` boundary.
- ADR-0011 — JS engine selection deferred pending the unsafe-policy
  decision (superseded by ADR-0012).
- ADR-0012 — Adopt Boa 0.22 as the Phase 6 JS engine; zero unsafe.
- ADR-0013 — Network stack: hyper + rustls, fetch policy PEP and cache
  hooks; in-memory cookie jar and cache.
- ADR-0014 — Phase 8 security boundaries, fail-closed CSP subset and
  deterministic fuzzing harnesses.
- ADR-0015 — Phase 9 flex layout subset (row/column, justify-content,
  align-items; no wrap/grow/shrink yet).
- ADR-0016 — Phase 9 grid subset (equal columns, row-major placement).
- ADR-0017 — Phase 9 PNG images (local/data sources, byte-identical
  GPU/software blits).
- ADR-0018 — Phase 9 hit-testing: backend-independent HitMap over
  painted geometry.
- ADR-0019 — Phase 9 accessibility tree groundwork (roles, names,
  bounds from painted geometry).
- ADR-0020 — Phase 9 `gap` support for flex and grid.
- ADR-0021 — Phase 9 grid item spanning (`grid-column/row: span N`).
- ADR-0022 — Phase 9 Web API: querySelector reuses CSS matching.
- ADR-0023 — Phase 9 forms groundwork: scripted clicks and value.
- ADR-0024 — Phase 9 querySelectorAll + array value bridge.
- ADR-0027 — Persistent PageSession and pointer input.
- ADR-0029 — Adopt wasmi 2.0.5 for sandboxed WebAssembly computation.
- ADR-0030 — Phase 9 checkbox/radio control state.

## 10a. Security documents

- [SECURITY.md](SECURITY.md) — privacy commitments, boundaries, reporting.
- [docs/threat-model.md](docs/threat-model.md) — Phase 8 threat model
  reviewed against implementation (assets, actors, PEPs, residual risks).
- `docs/baselines/phase8.md` — fuzzing results and checklist audit.

