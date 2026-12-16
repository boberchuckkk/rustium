# Rustium Dependency Selection Policy

Status: living document. This policy governs every third-party dependency
added to the engine.

## 1. Process

A dependency may be added only when all of the following hold:

1. **Architectural justification is written down** — in an ADR (for
   pipeline-defining choices) or in this file (for supporting libraries).
   "It is popular" is not a justification.
2. **Maintenance status is verified**: active project, recent releases,
   healthy issue tracker, more than one meaningful maintainer where
   possible.
3. **Platform support is verified** for all engine targets: Windows 10/11
   x64, Linux x64, macOS, Android (Android readiness may be verified
   later for libraries not yet exercised, but the risk must be noted).
4. **Licensing is compatible** with `MIT OR Apache-2.0` (allow list in
   `deny.toml`).
5. **Privacy is verified**: the library performs no telemetry, analytics,
   update checks or any network activity unless explicitly invoked for
   engine functionality. Default features are audited; offending features
   are disabled or the dependency is rejected.
6. **No duplicated capability**: the dependency must not overlap a
   component the engine already owns.

## 2. Mechanics

- Versions are declared once in `[workspace.dependencies]` in the root
  `Cargo.toml`; crates reference them with `{ workspace = true }`.
- `Cargo.lock` is committed; version bumps are deliberate.
- `cargo-deny` enforces the license/source/ban policy from `deny.toml`
  as a blocking CI job; the historical v0.1.0 absence is recorded in
  `docs/baselines/v0.1.0-ci.md`. `multiple-versions` is set to `allow`
  because reviewed transitive duplicates from the `winit`/`objc*` and
  `wgpu`/`naga` stacks cannot be removed without replacing those
  dependencies. Wildcards remain denied: internal path dependencies now
  declare an explicit `0.1.0` version in `[workspace.dependencies]`, and
  unknown registries/git sources stay denied.

## 3. Current decisions

| Dependency  | Used by            | Justification |
|-------------|--------------------|---------------|
| `thiserror` | `rustium-core`     | De-facto standard derive-based error types; zero-cost, no unsafe, no I/O, no telemetry. |
| `criterion` | `rustium-bench` (dev) | De-facto standard for statistically stable benchmarks; dev-only, never linked into the engine. |
| `html5ever` | `rustium-html`     | **Adopted 2026-11-12 (ADR-0004 evaluation)**: Servo-organization HTML5 parser, actively maintained (0.40.1, 2026-09-14), `MIT OR Apache-2.0`, pure Rust, no network/telemetry surface. Owns tokenization/tree-construction correctness; Rustium owns the DOM its tree sink builds. **Phase 2 note:** known upstream gaps recorded in `docs/conformance/html5lib-tree.md` — the standard's new processing-instruction tokenizer states are not implemented (`<?…?>` still tokenizes as a bogus comment; 88/117 corpus failures), and recently added tag sets (`search`, `button`/`selectedcontent` in `select`, MathML `annotation-xml` HTML integration points) are missing. Upgrade or a patch layer is the recorded plan. |
| `png`       | `rustium-image`    | **Adopted 2026-11-12 (moved 2026-11-21)**: de-facto pure-Rust PNG codec, actively maintained (0.18.1, 2026-02-14), `MIT OR Apache-2.0`, no network surface. Phase 9 moved it out of `rustium-renderer` into `rustium-image`, which exposes neutral RGBA8 data to both paint paths. Used for deterministic test/golden output and `<img>` decoding; never a runtime network path. |
| `zune-jpeg` | `rustium-image`    | **Adopted 2026-12-16 (ADR-0066)**: fast pure-Rust JPEG decoder (0.5.x, `MIT OR Apache-2.0 OR Zlib` — all allow-listed), no network surface, SIMD is intrinsic-only and feature-gated (`unsafe` never appears in Rustium code). Owns JPEG entropy decoding; Rustium owns normalization to straight-alpha RGBA8 and the shared dimension limits. |
| `gif`       | `rustium-image`    | **Adopted 2026-12-16 (ADR-0066)**: pure-Rust GIF decoder (0.14.2, `MIT OR Apache-2.0`, transitively `color_quant` MIT), no network surface. First frame only (`ColorOutput::RGBA`); animation is out of scope. |
| `ab_glyph`  | `rustium-text`     | **Adopted 2026-11-16 (ADR-0009)**: pure-Rust OpenType loader/scaler/rasterizer, actively maintained (0.2.32, 2025-09-28), `Apache-2.0`, no network/telemetry surface. Separates font loading + scaling (used by layout) from rasterization (used by the renderer) exactly along the crate boundary of ADR-0009. No `unsafe`; no shaping — Rustium owns measurement policy. |
| `boa_engine`| `rustium-js`       | **Adopted 2026-11-18 (ADR-0012)**: pure-Rust ECMAScript engine (0.22.0, 2026-08-28), `Unlicense OR MIT` (MIT terms used; `Unlicense` also allow-listed), actively maintained, no network/telemetry surface. Only `rustium-js` depends on it. MSRV consequence: workspace `rust-version` = 1.91. The safe native-function constructors keep our workspace-wide `unsafe_code = "forbid"` intact; the JIT-less tradeoff is documented in ADR-0012. |
| `wgpu`      | `rustium-renderer` | **Adopted 2026-11-17 (ADR-0010)**: the Rust GPU abstraction of the wgpu project (30.0.2), actively maintained, `MIT OR Apache-2.0`, no network/telemetry surface. Implements the compute-shader compositor; owns no policy — Rustium replicates its own software raster semantics exactly on top of it. Backend support verified for Windows (DX12/Vulkan), Linux (Vulkan) and macOS (Metal); Android backends exist but are not yet exercised (risk noted, same as the dependency policy's general Android clause). |
| `pollster`  | `rustium-renderer` | **Adopted 2026-11-17 (ADR-0010)**: minimal blocking executor (0.4.0), `MIT OR Apache-2.0`, no unsafe, no I/O, no telemetry. Used only to block on wgpu's async adapter/device requests at renderer construction; engine code stays synchronous. |
| `raw-window-handle` | `rustium-platform`, `rustium-renderer` | **Adopted 2026-11-17 (ADR-0010)**: the window-handle interop types of the winit/wgpu ecosystem (0.6.2), `MIT OR Apache-2.0`, no unsafe in our usage. Defines the `WindowHost` platform boundary: the engine depends on handles, never on a UI toolkit. |
| `winit`     | `rustium-platform` (optional, `winit` feature) | **Adopted 2026-11-17 (ADR-0010)**: the de-facto Rust windowing/event-loop library (0.30.13), `Apache-2.0`, no network/telemetry surface. Sits behind the `winit` feature of `rustium-platform` implementing the `WindowHost` trait; engine crates never depend on it — only the test browser enables the feature. 0.31 stayed out (beta). |
| `wasmi`     | `rustium-wasm`     | **Adopted 2026-12-09 (ADR-0029)**: pure-Rust WebAssembly interpreter 2.0.5, `MIT/Apache-2.0`, MSRV 1.86, no WASI and no JIT. Sandboxed computation only: no host imports by default, fuel metering, loud errors. License expression still needs cargo-deny verification in CI (stage 7 gap). |
| `hyper`     | `rustium-network`  | **Adopted 2026-11-18 (ADR-0013)**: the HTTP/1.1 + HTTP/2 implementation (1.12.0, MIT, MSRV 1.63), actively maintained, no network activity on its own beyond sockets given to it by the caller. Owns wire protocol correctness only; Rustium owns the fetch policy. |
| `hyper-util`| `rustium-network`  | **Adopted 2026-11-18 (ADR-0013)**: Tokio client utilities for hyper (0.1.21, MIT, MSRV 1.85); legacy client + executor only. No telemetry. |
| `hyper-rustls` + `rustls` | `rustium-network` | **Adopted 2026-11-18 (ADR-0013)**: TLS integration (hyper-rustls 0.27.10, rustls 0.23.37; Apache-2.0 OR ISC OR MIT). Default `aws-lc-rs` provider disabled in favour of `ring`; certificate verification uses the OS trust store (`rustls-native-certs`) — no bundled root list, no root download, no telemetry. |
| `tokio`     | `rustium-network`  | **Adopted 2026-11-18 (ADR-0013)**: async runtime (1.54.1, MIT, MSRV 1.85) used only behind the synchronous `Fetcher` facade; one worker thread, created explicitly, no background tasks. ADR-0035 adds the `macros` feature (existing crate, `tokio-macros`, MIT) for `select!`-based cancellation. |
| `http-body-util` | `rustium-network` | **Adopted 2026-11-18 (ADR-0013)**: body collection helpers (0.1.5, MIT); no I/O of its own. |
| `url`       | `rustium-security`, `rustium-storage`, `rustium-network` | **Adopted 2026-11-18 (ADR-0013)**: WHATWG URL parser (2.5.8, MIT OR Apache-2.0); used for scheme/host/port validation before any network, cookie or CSP decision. Phase 8 made `rustium_security::Origin::parse` the single conversion point (ADR-0014); ADR-0034 adds relative `Location` resolution in the network crate. |
| `encoding_rs` | `rustium-shell` | **Adopted 2026-12-15 (ADR-0060)**: Mozilla reference implementation of the WHATWG Encoding Standard (0.8.44, `(MIT OR Apache-2.0) AND BSD-3-Clause` — all allow-listed in `deny.toml`), pure Rust, no I/O/network/telemetry surface. Owns label aliasing (e.g. `iso-8859-1` → windows-1252) and legacy decode algorithms; Rustium owns the determination order (BOM → header → meta prescan) and where decoding applies. MSRV 1.88 < workspace 1.91. |

## 3a-1. Vendored font assets

| Asset | Used by | Provenance and license |
|-------|---------|------------------------|
| `crates/rustium-text/src/fonts/Go-Regular.ttf` | `rustium-text` | Go Regular, version 2.010, extracted verbatim from `golang/image@41969df76e82aeec85fa3821b1e24955ea993001` (`font/gofont/goregular/data.go`, where it is stored as a Go byte-array literal). SHA-256: `197D9F3703B4C00AF609178876A8D73E396F64FE438B2C871778566632374BE3`. License: BSD-3-Clause (the Go project; full text vendored alongside as `crates/rustium-text/src/fonts/LICENSE`). Coverage: Latin, Greek, Cyrillic. |

## 3a. Vendored test corpora

| Corpus | Used by | Provenance and license |
|--------|---------|------------------------|
| `html5lib-tree/*.dat` (58 files) | `rustium-conformance` | Vendored verbatim from WPT `html/syntax/parsing/resources` at commit `a48210567e0e8c44f267d03bcf971b72f06b640d` (2026-11-13); `scripted_*.dat` files excluded (require a script engine). License: BSD-3-Clause (W3C WPT); full details and results in `docs/conformance/html5lib-tree.md`. No WPT source code is vendored — only the `.dat` data files. |

## 3b. Deliberate non-dependencies

- **CSS parsing is in-crate through Phase 3** (`rustium-css`): the
  selector grammar (complex selectors, attributes, pseudo-classes) and
  the current value grammar are fully owned and tested (unit tests plus
  the generated conformance corpora). **ADR-0008 (2026-11-16):** the
  `cssparser` evaluation is deferred, not rejected — it is re-opened
  when the value grammar grows beyond token-level parsing of the
  current property set (`em`/`%`/relative units, function values such
  as `rgb()`/`calc()`, strings with escapes). The swap point remains
  `rustium-css::parse`.

## 4. Pipeline-defining candidates (not yet adopted — require ADRs)

| Candidate    | Purpose                | Notes before adoption |
|--------------|------------------------|-----------------------|
| `cssparser`  | CSS syntax             | Same ecosystem as html5ever; **evaluation deferred per ADR-0008** (2026-11-16): re-open when the value grammar grows beyond the Phase 3 property set (relative units, function values, escaped strings). |
| `hyper` + `rustls` | HTTP(S) stack    | **Adopted 2026-11-18 (ADR-0013)** — moved to the decisions table above; GET-only in Phase 7, HTTP/2 negotiated over TLS, cache hooks explicit. |
| `tokio`      | Async execution        | Adopt only where async execution is genuinely appropriate (network/storage), not engine-wide by default. |
| `serde`      | Serialization          | Only for defined formats (config, devtools, cache metadata), not as a general object model. |
| `tracing`    | Diagnostics            | Structured logging behind a feature flag; no logs may contain user data; must be compiled out or disabled by default in release engines. |

## 5. Rejection rules

A dependency is rejected or removed if it: collects telemetry, performs
hidden network activity, has incompatible license, is unmaintained,
requires `unsafe` without audited justification, or duplicates an owned
engine component. Removal is recorded in this file's history (git log).
