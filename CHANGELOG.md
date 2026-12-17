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
- P5 baselines recorded (`docs/baselines/p5-conformance.md`,
  `p5-perf.md`); GPU parity gate is `#[ignore]`-based and coverage is
  kept in lockstep (ADR-0050).
- Inline SVG subset in the new `rustium-svg` crate: `rect`, `circle`,
  `ellipse`, `line`, `polyline`, `polygon`, `path`, solid fill/stroke,
  transforms and `viewBox`, painted as display-list vector geometry;
  skipped constructs are reported in `DisplayList::svg_diagnostics`
  (ADR-0051, ADR-0052).
- Personal Browser MVP shell path (P7-0/P7-1): `PageSession::load_url`
  fetches documents with redirects, response-header CSP and a real
  document origin; navigation sessions load subresources automatically
  (external stylesheets, classic scripts, PNG images) with CSP checks
  and cookies (ADR-0053, ADR-0054).
- First window and forms (P7-2/P7-3): keyboard-first chrome (Ctrl+L
  address entry), back/forward/reload, whole-document scrolling and
  keyboard input in fields; GET and POST (urlencoded) form submission
  with unified click activation and `preventDefault` respected
  (ADR-0055, ADR-0056).
- Script navigation and profile persistence (P7-4/P7-5): synchronous
  script `fetch` (GET/POST, `connect-src` checked), `location`
  assignment and anchor clicks queue shell navigations; cookies and
  browsing history persist in the on-disk profile under
  `%LOCALAPPDATA%\Rustium`, and fetch body reads are bounded
  (ADR-0057, ADR-0058).
- Windows packaging and software presentation fallback when no wgpu
  adapter is available; unsigned release zip via
  `scripts/package-windows.ps1` (ADR-0059, P7-6).
- Charset-aware decoding of fetched documents and subresource text:
  BOM, response `Content-Type` charset and meta prescan determine the
  encoding via the WHATWG Encoding Standard (`encoding_rs`, ADR-0060).
- `<base href>` support: the first `<base>` element retargets relative
  resolution for subresources, script `fetch` and anchor/`location`
  navigation, while `location.href` still reports the document URL
  (ADR-0061).
- CSS `@import` expansion: unconditional imports are resolved against
  the importing sheet's URL, fetched with cookies/CSP checks and
  spliced into the cascade before the importing sheet's rules;
  cycles and over-deep chains are diagnostics. Conditioned imports
  (media/supports/layer) are not yet evaluated (ADR-0062).
- Media query subset: `@media` rules, `<link>`/`<style>` `media`
  attributes and media-conditioned `@import`s are gated on the screen
  medium at the viewport size (types plus width/height/orientation
  features); non-matching sheets are not fetched (ADR-0063).
- Web Storage (`localStorage`/`sessionStorage`: get/set/remove/clear/
  key/length, insertion order, 5 MiB quota) carried across
  same-origin navigations for `localStorage` only, and a read-only
  `history.length`/`history.state` surface; navigation methods are
  deliberately absent (ADR-0064). Storage is not persisted to disk.
- `history.pushState`/`replaceState` update `location.href` without a
  fetch (state objects are not stored; `history.state` is `null`);
  `localStorage` persists per origin in the profile (`storage.txt`,
  percent-encoded), seeded before document scripts run;
  `document.documentElement`/`head`/`body` are properties,
  `getElementsByClassName`/`getElementsByTagName` and
  `Element.closest` are implemented (ADR-0065).
- JPEG and GIF image decoding (`zune-jpeg`, `gif`) behind a
  format-sniffing `rustium_image::decode_image`; network, data-URL and
  local image sources accept PNG/JPEG/GIF (ADR-0066).
- ES module scripts: `<script type="module" src>` executes through a
  custom Boa module loader with host-resolved, sheet-relative
  specifiers (cookies/CSP per fetch); inline modules and bare
  specifiers remain unsupported (ADR-0067).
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
- **Compatibility note:** fetched documents and subresource text are
  now decoded by determined encoding (BOM → `Content-Type` charset →
  meta prescan, ADR-0060) instead of UTF-8-lossy. Undeclared bodies
  that are valid UTF-8 are unchanged; undeclared invalid UTF-8 now
  decodes as windows-1252 instead of producing U+FFFD replacements.

### Documentation

- Next-milestone audit and reconciliation of CI, `cargo-deny`, box-model,
  conformance and security claims.
- P7 closeout reconciliation (2026-12-15): this changelog,
  `docs/next-milestone.md` and `ROADMAP.md` updated through ADR-0059;
  P7 MVP acceptance verdict recorded in
  `docs/audit/PERSONAL_BROWSER_MVP_AUDIT.md` §12. Note: roadmap
  "Phase 7" (networking and storage, ADR-0013) is distinct from the
  P7 Personal Browser MVP chain (ADR-0053–0059).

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
