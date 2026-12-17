# Rustium — known limitations

Current through ADR-0067 (2026-12-16). The v0.1.0 tag remains
a historical baseline; the entries below describe current HEAD.

This list is intentionally explicit. Unsupported behavior fails loudly
or is absent; nothing below is presented as working.

## Standards coverage

- HTML: html5ever tree construction; vendored WPT tree corpus passes
  94.0% of runnable cases (117 known failures). Some newer tag sets and
  processing-instruction states are upstream gaps.
- CSS: `px`, `%`, `em`, `rem` lengths and min/max sizes are resolved in
  the style stage (ADR-0041). A media-query subset (types;
  width/height incl. min-/max-; orientation) gates `@media` rules,
  `media` attributes and conditioned `@import`s (ADR-0063).
  Still absent: `calc()`, custom
  properties, layers, range-syntax media features, pseudo-elements beyond the
  implemented pseudo-class subset, `border` shorthand, per-side
  borders, transforms, gradients and filters.
- Layout: row flex grow/shrink/basis/wrap, overflow clipping, named
  grid areas with dense packing and absolute positioning with
  containing blocks and document-order painting are implemented
  (ADRs 0042–0047). Still absent: named grid lines, column wrapping,
  scrolling/scrollbars, floats, `z-index`/stacking contexts and
  `position: fixed|sticky`. Text clipping under `overflow` is
  approximate; auto height with both `top` and `bottom` uses content
  height; mixed `auto`/length margin shorthands are ignored.
  `overflow: auto|scroll` scrolls via display-list offsets with nested
  containers and hit testing (ADR-0048); scrollbars, document-root
  scrolling and scroll propagation are still absent.
- Text: embedded Go Regular; no shaping/kerning, no complex scripts,
  no UAX #14 line breaking, no `vertical-align`.

## Rendering

- GPU compositor requires a wgpu adapter and is byte-identical to the
  software raster for tested display lists; DPR is treated as 1
  (layout and input both use physical pixels, so Windows scaling
  above 100% lays out at physical resolution — apparent size
  differs, coordinates stay consistent).
- The diagnostic window (`window` command) has keyboard-first
  chrome (ADR-0055): address entry via Ctrl+L shown in the title,
  no drawn widgets or tabs; back/forward reload the URL (no
  back-forward cache); without a GPU adapter the window falls back
  to software presentation (ADR-0059). Release binaries are
  unsigned (SmartScreen warns); packaging is
  `scripts/package-windows.ps1` (zip; MSI only when WiX present).
- Navigation: `PageSession::load_url` fetches http(s) documents
  with redirects and response-header CSP (ADR-0053, P7-0); bodies
  decode by determined encoding — BOM, `Content-Type` charset, then
  a `<meta>` prescan of the first 1024 bytes (ADR-0060); undeclared
  valid UTF-8 is preserved, undeclared invalid bytes decode as
  windows-1252. Subresource text (CSS/JS) uses BOM/header only;
  script `fetch().text()` remains UTF-8. Subresources load
  in navigation sessions (ADR-0054): external stylesheets, classic
  scripts and PNG images fetch with CSP checks and cookies;
  failures are per-resource `load_errors`. The first `<base href>`
  retargets relative resolution for subresources, script `fetch`
  and anchor/`location` navigation (ADR-0061). Unconditional CSS
  `@import` expands recursively, resolved against each importing
  sheet's URL, with cycle/depth diagnostics (ADR-0062); media
  conditions on links, style elements and imports gate fetching
  and application (ADR-0063). Still absent: supports/layer
  `@import` conditions. `<script type="module" src>` executes with
  relative imports resolved against each module URL (ADR-0067);
  inline modules, bare specifiers/import maps and dynamic `import()`
  remain unsupported.
  HTML-string sessions still do not load
  subresources (external `<script src>` is a hard error there).
- Images: PNG, JPEG and GIF (first frame), local/base64/network
  sources; no `srcset`, WebP/AVIF or animation. Inline `<svg>` is a separate minimal subset (below),
  not an `<img>` format.
- Inline SVG: owned minimal subset (ADR-0051, ADR-0052) —
  `rect`/`circle`/`ellipse`/`line`/`polyline`/`polygon`/`path`,
  solid fill/stroke, transforms, `viewBox`; presentation attributes
  and inline `style` only (no stylesheet cascade into SVG). Absent:
  `<text>`, `<image>`, gradients, filters, masks, clips, `<use>`,
  animation, SVG-in-`<img>`. Skipped constructs are reported in
  `DisplayList::svg_diagnostics`; edges are hard (no anti-aliasing).
- No damage tracking or incremental compositing (full re-render).

## JavaScript and Web APIs

- Boa 0.22 interpreter, no JIT, no full test262 claim.
- Script execution has a finite cooperative budget (1,000,000 loop
  iterations by default, ADR-0032). It is not a wall-clock watchdog and
  not a process sandbox: a budget error is reported as `Error::Js`.
- Web APIs are a documented subset (ADRs 0037–0040): deterministic
  timers, `classList`, a static `children` `NodeList`, `insertBefore`,
  `remove`, a small `Event` object with `preventDefault`/
  `stopPropagation`, and a reviewed inline `style` property set.
  Still absent: full CSSOM, live collections, mouse event
  objects and `dataset` (Boa has no Proxy). `localStorage`/
  `sessionStorage` (insertion order, 5 MiB quota) and
  `history.length`/`state`/`pushState`/`replaceState` are
  implemented (ADR-0064, ADR-0065); `localStorage` persists per
  origin in the profile, `history.state` is always `null`, and
  `back`/`forward`/`go` are absent and throw. Script `fetch`
  is a synchronous host-backed minimum (GET/POST, `text()`/`json()`,
  `connect-src` checked), and `location` assignment plus anchor
  clicks queue navigations the shell then performs (ADR-0057).
  Forms: GET and POST (urlencoded) submission works from host
  clicks and Enter, with successful-control collection; `<select>`
  values, file inputs and multipart encoding are unsupported, and
  scripted `.click()` on a submit button does not navigate.
  Cookies and browsing history persist in the on-disk profile
  (`%LOCALAPPDATA%\Rustium`, ADR-0058; unencrypted plain text);
  `localStorage`/`sessionStorage` remain absent.
  The v0.1.0 audit is a historical baseline.
- WASM: wasmi interpreter with fuel; no WASI, no JS `WebAssembly`
  global, no host imports.

## Security / platform

- No process sandbox or isolated worlds. CSP reads both `<meta>` and
  `Content-Security-Policy` response headers with a small fail-closed
  directive subset (ADR-0033); redirects can be followed through an
  explicit bounded API (ADR-0034) while plain `fetch` remains single-hop;
  an engine-neutral `CancelToken` stops fetches cooperatively (ADR-0035),
  but there is still no preemption of blocking host callbacks.
  Documents can carry distinct origins with partitioned cache/cookies
  (ADR-0036), but process isolation and isolated worlds still do not exist.
- Extensions are research-only (ADR-0025 proposed).
- Desktop CI is green on Windows, Linux and macOS (run `48621911266`);
  GPU parity stays opt-in and was verified locally with a wgpu adapter.
  Android is not supported (no windowing/surface/storage backend).
- Supply-chain policy is enforced in CI with `cargo-deny` (licenses,
  sources, bans); Android dependencies and platform backends remain
  unverified.

## Performance

All numbers in `docs/baselines/` are machine-specific references under
documented criterion settings; there are no targets or cross-engine
performance claims.
