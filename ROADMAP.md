# Rustium Roadmap

Milestone v0.1.0: public technical release prepared 2026-12-10. See
`docs/audit/V0.1.0_AUDIT.md`, `docs/baselines/v0.1.0.md`,
`docs/limitations.md` and `docs/next-milestone.md`. Version tag v0.1.0
was chosen by the project owner; the pre-release workspace version was
0.2.0 and was deliberately lowered for this tag.

Status: living document. Phases are small, deliver compiling code with tests
and documentation, and end with explicit exit criteria. No phase starts
without the previous phase's criteria being met.

Delivery philosophy: incremental MVP. Every phase produces a working,
measurable slice of the pipeline — never a big-bang implementation, never
stub modules pretending to work.

## Phase 0 — Foundation (complete when this repository is approved)

Established:

- Cargo workspace with all engine crates declared and compiling.
- Shared dependency management (`[workspace.dependencies]`) and lint
  policy (`[workspace.lints]`, rustfmt, clippy as errors in CI).
- Unit tests in `rustium-core`/`rustium-shell`; workspace integration
  tests (`tests/integration`); baseline benchmark suite
  (`benches/rustium-bench`).
- Cross-platform CI: formatting, clippy, tests on Windows/Linux/macOS.
  The Android target check and cargo-deny step mentioned in the original
  Phase 0 plan were not part of v0.1.0 CI; `cargo-deny` was added in the
  following milestone, Android remains unsupported.
- Documentation: ARCHITECTURE.md, ROADMAP.md, SECURITY.md, MEMORY.md,
  CODE_STYLE.md, docs/dependencies.md, docs/benchmarks.md,
  docs/js-integration.md, docs/pipeline.md, ADR directory.

Exit criteria:

- `cargo build/test/clippy/fmt` pass locally and in CI on all three
  desktop platforms.
- No fake functionality: scaffolds declare scope honestly.
- Phase 0 report reviewed and approved by the project owner.

## Phase 1 — Minimal text page pipeline (HTML subset → pixels)

Goal: prove the whole pipeline end-to-end with a deliberately small subset.

Scope:

- `rustium-dom`: node tree, element/attribute storage, qualified names.
- `rustium-html`: HTML subset parsing (well-formed documents: elements,
  text, attributes; no scripting, no error-recovery edge cases yet) —
  with the `html5ever` adoption decision (ADR-0004) resolved first.
- `rustium-css`: minimal parser for a property subset
  (color, background-color, font-size, margin/padding, display:block).
- `rustium-style`: tag/class/id selector matching + cascade (origin,
  specificity) for the subset.
- `rustium-layout`: block layout for the subset.
- `rustium-renderer`: software raster to PNG (or equivalent image), no GPU.
- `rustium-test-browser`: load a local file, dump the rendered image.
- Benchmarks: first real CPU measurements (parse + style + layout on a
  synthetic document set).

Exit criteria:

- Rendering a fixed set of sample documents produces pixel-identical
  outputs (golden-image tests) on Windows, Linux and macOS.
- Parse/style/layout benchmarks recorded and stored as the first
  baseline (no targets invented without data).
- Zero `unsafe`, clippy clean, all new code documented.

Status: **complete (2026-11-13)** — all scope items landed; golden-image
tests (`tests/integration/tests/golden_render.rs`, 3 fixtures) pass,
first CPU baseline recorded in `docs/baselines/phase1.md`. The
cross-platform golden criterion is validated on Windows (the primary
development platform); the Linux/macOS CI leg runs the same
deterministic raster and is expected to match — this remains a recorded
assumption until CI evidence exists, not a verified claim.

Documented Phase 1 simplifications (each replaced in a later phase):
inline→block (style), no margin collapsing, auto widths only, no
floats/positioning, ASCII bitmap font (ADR-0007), input as UTF-8 text
without encoding sniffing, `<style>`-only styling (no `<link>`).

## Phase 2 — HTML correctness and incremental DOM

- Full HTML5 tree construction including error recovery (via the adopted
  parsing library), fragment parsing, template content handling.
- DOM mutation API + event target model (no script execution yet).
- Incremental re-parse benchmarks.

Exit criteria: html5lib test suite (or equivalent corpus) results
recorded; documented pass/fail rates with a plan for known gaps.

Scope delivered:

- `rustium-html`: full tree construction through html5ever (ADR-0004)
  with HTML/SVG/MathML namespaces, spec-adjusted attribute names and
  prefixes, DOCTYPE records, quirks-mode tracking, `<template>` content
  fragments (always present, like `template.content`), foster
  parenting, and fragment parsing (`parse_fragment`, the `innerHTML`
  algorithm) with scripting disabled engine-wide.
- `rustium-dom`: doctype/namespace/attribute-prefix types, mutation API
  (`set_text_content`, `remove_child`, `replace_child`) and the event
  target model (`events.rs`: capture/bubble dispatch over the ancestor
  chain, listeners per node, default-action cancellation; no script
  execution).
- `tests/conformance` (new crate): WPT tree-construction corpus
  vendored (58 `.dat` files, BSD-3-Clause; provenance in
  `docs/conformance/html5lib-tree.md`), html5lib-format `.dat` parser,
  DOM→dump serializer, regression gate against recorded baselines.
- Benchmarks: fragment parsing (HTML/SVG/MathML contexts) and
  mutation+re-parse groups; results in `docs/baselines/phase2.md`.

Exit-criteria status: **complete (2026-11-15)** — corpus results
recorded: 1842 pass / 117 fail / 8 skip (94.0% of the 1959 runnable);
every failure categorized with a plan (PI tokenization 88, tag-set gaps
14, foster-parenting text aggregation 8, template modes 6,
`<input>`-in-`option` 1) in `docs/conformance/html5lib-tree.md`. The
recorded limitation is the adopted library's (html5ever 0.40.1), not
the harness: 75% of failures are the standard's new processing
instruction tokenizer states, which html5ever has not implemented yet.

Standing Phase 2 simplifications (each replaced in a later phase):
scripting disabled (no script engine), `#script-on` corpus tests
skipped, parse-error vocabulary not yet gated (counts recorded only),
encoding sniffing absent (UTF-8 text input), no incremental parser
(re-parse baseline recorded).

## Phase 3 — CSS correctness: cascade and computed values

Status: **completed (2026-11-16)**.

- Selector matching beyond the subset: full complex selectors — all
  four combinators (descendant, child, `+`, `~`), attribute selectors
  (`=`, `~=`, `|=`, `^=`, `$=`, `*=`), pseudo-classes as data
  (`:first-child`, `:last-child`, `:root`, `:empty`, `:not(…)`),
  selector lists split on top-level commas. Specificity fully per spec
  (ids / classes+attributes+pseudo-classes / tags; `:not()` adds its
  most specific argument; `*` adds nothing).
- Cascade per CSS Cascading Level 4 over the implemented origins
  (UA + author; user origin does not exist yet): origin+importance
  rank, specificity, source order, `!important` (important UA outranks
  important author).
- Inheritance/initial/computed/used distinctions documented per
  property in `docs/css.md`; for the implemented set computed = used
  everywhere.
- CSS test corpus: generated (provenance documented), 74 cases —
  selectors 48/48 pass, cascade 26/26 pass — recorded in
  `docs/conformance/css.md`, baselined in
  `tests/conformance/src/baseline.rs`.
- `cssparser` evaluation recorded as deferred per ADR-0008
  (re-open at value-grammar growth).

Exit criteria: met — documented conformance numbers for the implemented
property set (above); regression suite wired into CI (`cargo test
--workspace` runs the `rustium-conformance` gates).

## Phase 4 — Inline layout and text

- Inline boxes, text measurement, line breaking, simple bidirectional
  groundwork (character-level at minimum).
- Text rendering into the raster path with a real font backend.

Status: done (2026-11-16, ADR-0009).

- New crate `rustium-text` (font data, metrics, measurement, whitespace,
  character-level bidi groundwork, glyph rasterization) over `ab_glyph`
  0.2 with the embedded Go Regular font (BSD-3, provenance + SHA-256 in
  `docs/dependencies.md`).
- `rustium-style`: `display: inline` is a real computed value; the UA
  stylesheet carries the standard inline defaults.
- `rustium-layout`: inline content flattens into style-attributed word
  tokens, greedy word wrap over real metrics, baseline-aligned line
  boxes; block child inside inline forces a block break; per-word bidi
  visual reordering. Phase 1 `metrics.rs` removed.
- `rustium-renderer`: anti-aliased glyph painting (coverage × alpha);
  bitmap font removed.
- Tests: 14 `rustium-text` unit tests, 13 layout tests (wrapping, inline
  styles, block breaks, bidi, overflow), renderer tests, 4 golden images
  (new `inline.html` fixture), conformance corpora unchanged (74/74).
- Text benchmark baseline in `docs/baselines/phase4.md` (measurement,
  rasterization, layout/paint comparison against Phase 1).
- Documented limits: no kerning/shaping/complex scripts, no UAX #14
  breaks, no `line-height`/`vertical-align`/floats; bidi is groundwork
  (see `docs/text.md`).

Exit criteria: met — paragraph layout golden tests pass; text benchmark
baseline recorded.

## Phase 5 — GPU rendering path

- `wgpu` (or alternative per ADR-0005 review) backend: texture atlases,
  batched display list painting, surface presentation.
- Windowing traits in `rustium-platform` used by the test browser to show
  a live window.

Status: done (2026-11-17, ADR-0010).

- `GpuRenderer` in `rustium-renderer` (`wgpu` 30.0.2): one compute
  dispatch per frame over an `rgba8uint` storage texture; rect and
  per-character glyph instances in CSR scanline buckets preserving
  document order; R8Uint glyph atlas; integer math replicates the
  software raster's `blend_pixel`/`fill_rect`/`draw_text` exactly
  (including per-pixel glyph rounding), so the GPU path is
  **byte-identical** to the software path — pinned by a 5-fixture
  parity gate, not assumed.
- `paint()` (headless readback via `copy_texture_to_buffer`) and
  `present()` (composite + fullscreen-triangle blit to a `wgpu`
  surface, Fifo).
- `rustium-platform`: the `WindowHost` trait (object-safe, window
  handles + size + redraw) with the winit 0.30 implementation behind
  the `winit` feature; the test browser gained a `window <file>
  [width] [height]` command rendering live through the GPU path.
- Tests: 5 gpu parity tests (200×150 fixtures + a synthetic 100-block
  page at 320×480), 5 renderer GPU unit tests (incl. the glyph
  instance↔per-pixel-rounding equivalence); workspace test suite passes.
- Benchmarks: `gpu/paint/100_blocks` added; baseline in
  `docs/baselines/phase5.md` (GPU paint incl. readback ~5.9 ms vs
  software paint ~32 ms on the development machine).
- Documented limits (ADR-0010): DPR treated as 1, single-sample, no
  damage tracking/incremental compositing, canvas taller than the
  adapter texture limit fails loudly.

Exit criteria: met — GPU path renders the Phase 4 outputs with
golden-image (byte-identical) parity; rendering benchmarks recorded.

## Phase 6 — JavaScript integration

- Resolve `rustium-js` engine selection per ADR-0003 (SpiderMonkey
  bindings evaluation is the gate for this phase starting).
- Runtime lifecycle, realms, value bridge, host object registration.
- `rustium-webapi`: window/document/element/event core per spec subset;
  event dispatch wired to DOM.

Exit criteria: met — scriptable sample pages run (inline scripts mutate
the DOM; `addEventListener` handlers fire through DOM dispatch); JS
round-trip benchmarks recorded (`docs/baselines/phase6.md`); security
review documented (`docs/js-security.md`). Engine: Boa 0.22, zero
`unsafe`, ADR-0012.

- One runtime/realm per page; engine-neutral value bridge; host object
  registration with safe native functions only.
- `rustium-webapi`: `window`, `document`, element text/attributes,
  `appendChild`, `addEventListener` with DOM dispatch wiring.
- Shell: `render_page_with_scripts` (script → restyle → layout →
  paint); test browser `script` command; live `window` command runs
  scripts as well.
- Tests: 8 `rustium-js`, 6 `rustium-webapi`, 2 integration script tests,
  4 shell script tests; full workspace suite green.
- Documented limits: inline scripts only (no `src`/modules), no timers,
  no network/CSSOM, bubble-only script listeners, no execution budget
  — see `docs/js-security.md`.

## Phase 7 — Networking and storage

- `rustium-network`: HTTP/1.1 and HTTP/2 over TLS via `hyper`/`rustls`
  (subject to evaluation), fetch pipeline with cache hooks.
- `rustium-storage`: HTTP cache and cookie jar; explicit privacy
  guarantees from SECURITY.md enforced by tests (no third-party
  requests, no telemetry beacons honored beyond spec-required fetches).

Status: done (2026-11-18, ADR-0013).

Note: this roadmap "Phase 7" (networking and storage) is distinct
from the later "P7" Personal Browser MVP chain (ADR-0053–0059,
steps P7-0…P7-6), which built the first desktop window on top of it.
See `docs/audit/PERSONAL_BROWSER_MVP_AUDIT.md` §11–§12.

Exit criteria: met — all automated network tests use a local loopback
server (no real external requests in CI); resource-loading benchmark
suite recorded (`docs/baselines/phase7.md`).

- Fetch pipeline: explicit synchronous `Fetcher` over hyper/tokio,
  GET-only, 10 s timeout, HTTP/1.1 + HTTP/2 negotiated, TLS via rustls
  with the OS trust store (ADR-0013).
- `rustium-security`: the single origin model and a fetch policy
  enforcement point checked before any socket/DNS operation.
- `rustium-storage`: in-memory `HttpCache` (CacheStore hook, max-age /
  no-store, FIFO byte budget) and `CookieJar` (no third-party sends,
  Secure/HttpOnly rules).
- Test browser `fetch <url> [output]` command; no auto-prefetch and no
  background requests.
- Privacy tests: denied fetch performs zero requests, idle fetcher
  performs zero requests, cache hit performs zero requests, cookies
  never cross hosts.
- Documented limits: no POST/redirects, no persistent cache, no
  end-to-end TLS/h2 test in CI, no origin/CSP enforcement beyond the
  fetch PEP (Phase 8).

## Phase 8 — Security hardening

- Origin model enforced across fetch/DOM/script boundaries.
- CSP enforcement point for implemented feature set.
- Threat model document reviewed; fuzzing harnesses for the parser and
  network pipeline.

Status: done (2026-11-18, ADR-0014).

Exit criteria: met — fuzzing runs on the parser and network-owned
parsers completed with zero panics (12,000+ generated inputs; see
`docs/baselines/phase8.md`); the SECURITY.md §6 checklist was audited
against the implementation and recorded in the same baseline (one item
— `cargo-deny` availability — is explicitly marked unverified locally).

- Shared `Origin` parser and CSP PEP (`rustium-security`) enforced at
  fetch, script and DOM boundaries; unknown CSP expressions deny.
- `<meta http-equiv="Content-Security-Policy">` is the only policy
  source in this phase; response-header CSP is a documented limit.
- Threat model written and reviewed against implementation:
  `docs/threat-model.md`.
- Stable deterministic fuzz harness crate `tests/fuzz` (no nightly
  toolchain change): `cargo run -p rustium-fuzz -- all 2000 3`.
- No `unsafe` added; no telemetry or background requests.

## Phase 9+ — Web platform breadth

Status (2026-12-15, ADRs 0015–0023, plus P5/P6/P7 closeout
ADR-0050–0059): **flex, grid (gap + spanning), PNG images,
hit-testing, accessibility groundwork, `querySelector`, forms
groundwork, inline SVG subset, and the P7 Personal Browser MVP chain
(P7-0…P7-6: URL loading, subresources, first window, form submission,
script fetch/navigation, profile persistence, Windows packaging)
done**; the remaining bullets below are future work. See
`docs/audit/PERSONAL_BROWSER_MVP_AUDIT.md` §12 for the P7 verdict.

- [done] Flex and grid layout subsets: `display: flex` (row/column,
  `justify-content`, `align-items`) and `display: grid` (equal columns,
  automatic row-major placement); exact geometry tests and a layout
  benchmark (`docs/baselines/phase9.md`).
- [done] Images: `<img>` with local/data-only PNG sources, CSP
  `img-src`, byte-identical GPU/software blits, `docs/baselines/phase9-images.md`.
- [done] Hit-testing groundwork: `HitMap` over painted geometry,
  `layout_with_hits`, DOM-node point queries (`docs/baselines/phase9-hit.md`).
- [done] Accessibility groundwork: derived roles/names/bounds tree
  from painted geometry (`docs/baselines/phase9-a11y.md`).
- [done] `gap` for flex and grid (`docs/baselines/phase9-gap.md`).
- [done] Grid item spanning (`docs/baselines/phase9-span.md`).
- [done] Web API breadth: `document.querySelector`, `querySelectorAll` (`docs/baselines/phase9-webapi.md`, `docs/baselines/phase9-selector-all.md`).
- [done] Forms groundwork: scripted clicks and input value (`docs/baselines/phase9-forms.md`).
- [done] Persistent PageSession + pointer input in `window` (`docs/baselines/phase9-session.md`).
- [future] Images/media breadth (`srcset`, animation; the inline SVG
  subset itself is done, ADR-0051/0052), forms validation (submission
  itself is done, P7-3/ADR-0056),
- Web API breadth per usage priority; WebAssembly execution via the
  `rustium-js` abstraction boundary.
- [done] WebAssembly execution: wasmi 2.0.5 interpreter via
  `rustium-wasm` (no WASI, fuel metered), `docs/baselines/phase9-wasm.md`.
- [done] Checkbox/radio state with scripted clicks (`docs/baselines/phase9-controls.md`).
- [done] Inline SVG subset: owned minimal subset in `rustium-svg`,
  display-list vector geometry (ADR-0051, ADR-0052).
- [done] Personal Browser MVP chain P7-0…P7-6: shell URL loading with
  redirects/CSP, automatic subresources with cookies, first window
  with history and document scrolling, GET/POST forms, script
  `fetch`/`location`/anchor navigation, on-disk profile persistence,
  Windows packaging with software fallback (ADR-0053–0059;
  `docs/baselines/p7-closeout.md`).
- [done] Chrome Web Extensions research and design ADR (not implemented)
  (`docs/adr/0025-chrome-extensions-research.md`).
- Chrome Web Extensions implementation; Android platform backend once desktop stable.

## Standing gates (every phase)

1. Compilable code; `cargo clippy -D warnings` and `cargo fmt --check`
   clean.
2. Automated tests for new behavior; benchmarks updated where
   performance-relevant.
3. Documentation and ADRs updated; no unjustified dependencies.
4. Privacy invariants re-checked (SECURITY.md checklist).
5. No performance claims without measurements.
