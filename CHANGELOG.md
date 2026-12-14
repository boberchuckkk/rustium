# Changelog

All notable changes to Rustium are recorded here. The format follows
Keep a Changelog; versions follow Semantic Versioning.

## [Unreleased]

### Added

- Engine-neutral `JsLimits` and `JsRuntime::with_limits` in
  `rustium-js`; `JsRuntime::new()` now applies a finite default loop
  budget (ADR-0032).
- `CspPolicy::from_headers`/`intersect`, shell `DocumentSecurity` and
  `*_with_security` rendering/session entry points (ADR-0033).
- `RedirectPolicy` and `Fetcher::fetch_with_redirects` with per-hop PEP
  checks and a five-hop default limit (ADR-0034).
- `CancelToken`, `Fetcher::fetch_with_cancel` and
  `fetch_with_redirects_and_cancel` for cooperative cancellation
  (ADR-0035).
- `StoragePartition`, `PartitionedHttpCache` and
  `CookieJar::for_partition` for origin-scoped document storage
  (ADR-0036).
- Blocking `cargo-deny` CI job for licenses, sources and bans.
- Deterministic `setTimeout`/`setInterval` with a virtual clock, plus
  `classList`, static `children`/`NodeList`, `insertBefore`, `remove`,
  a script-visible `Event` object and an inline `style` bridge
  (ADRs 0037–0040).
- CSS `%`/`em`/`rem` lengths and min/max size bounds, row flex
  grow/shrink/basis/wrap and overflow clipping (ADRs 0041–0043).
- Named grid areas with dense auto-flow and relative positioning
  groundwork (ADRs 0044–0045); `absolute` is parsed but not implemented.
- Conformance rerun recorded in `docs/baselines/p3.md`: 1842 pass /
  117 fail / 8 skip, with no baseline raise because the sampled
  failures are upstream parser gaps.
- Absolute positioning with containing blocks, document-order paint
  order and hit testing (ADR-0047); backend-neutral nested scrolling
  with wheel input in the diagnostic window (ADR-0048); measured
  `measure()` hot-path improvement (ADR-0049); conformance outcomes
  reclassified into pass/fail/unsupported/skip/infra with a
  machine-readable JSON report.
- P4 measurements in `docs/baselines/p4.md`; no optimization performed.
  ADR-0046 defers extensions and the JS WebAssembly API, keeps wasmi
  without JIT, and records Android as untested/unsupported.
- No version tag is associated with these changes.

### Changed

- **Compatibility note:** scripts that legitimately execute more than
  1,000,000 loop iterations in one evaluation now fail with
  `Error::Js` instead of running unbounded. The default is deliberately
  finite; embedders can configure it through `JsLimits`.
- **Compatibility note:** `Fetcher::fetch` still returns 3xx responses
  unchanged. Redirect following is opt-in through `fetch_with_redirects`;
  callers that need it must migrate explicitly.
- **Compatibility note:** script event listeners now receive an `Event`
  object instead of the event type string. Use `event.type` in existing
  handlers; `preventDefault()` and `stopPropagation()` now affect
  dispatch. Queries using `querySelectorAll` still return arrays.

### Documentation

- Next-milestone audit and reconciliation of CI, `cargo-deny`, box-model,
  conformance and security claims.

## v0.1.0 — 2026-12-10 (public technical release)

First public technical milestone. The workspace version was deliberately
lowered from the pre-release 0.2.0 to 0.1.0 for this tag; historical
baselines retain the version string they recorded at the time.

### Added

- Modular Rust workspace (17 engine crates) with `unsafe_code = "forbid"`,
  shared dependency policy and ADR-driven architecture.
- HTML parsing via html5ever, DOM tree + mutation + event registry;
  CSS parser, cascade, specificity, inheritance; block/inline/flex/grid
  layout; box-model subset (`width`/`height`/border/box-sizing`).
- Software rasterizer and wgpu compute compositor with byte-identical
  output, PNG image decoding, hit testing and derived accessibility tree.
- Boa-based JavaScript runtime with isolated realms, DOM Web APIs and
  CSP policy enforcement; wasmi-based sandboxed WASM computation.
- GET-only fetch pipeline with origin policy, in-memory cache/cookies,
  deterministic fuzz harnesses and criterion baselines.
- Cross-platform CI workflow (Windows/Linux/macOS), opt-in GPU parity job.

### Changed

- Stabilization: DOM cycle rejection, PNG dimension limits, canvas size
  validation, local image path containment.
- Documentation: audit, JS API audit, per-stage baselines, threat model.

### Known limitations

See `docs/limitations.md`. No claim of full HTML/CSS/ECMAScript
conformance, process sandbox, platform-native accessibility, extension
support or Android availability is made.

### Verification

- `cargo test --workspace -j 1`: 0 failures (212+ tests);
- GPU parity: 6/6 with `--ignored` on a machine with a wgpu adapter;
- `cargo clippy --workspace --all-targets -j 1 -- -D warnings`: clean;
- `cargo fmt --all --check`: clean;
- fuzz harnesses (`parser`, `network`, `css`) completed without panics.
