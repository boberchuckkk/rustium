# Rustium v0.1.0 — known limitations

This list is intentionally explicit. Unsupported behavior fails loudly
or is absent; nothing below is presented as working.

## Standards coverage

- HTML: html5ever tree construction; vendored WPT tree corpus passes
  94.0% of runnable cases (117 known failures). Some newer tag sets and
  processing-instruction states are upstream gaps.
- CSS: px-only lengths; no percentages/em/rem, `calc()`, custom
  properties, layers, media queries, pseudo-elements beyond the
  implemented pseudo-class subset. No `border` shorthand, per-side
  borders, min/max size, transforms, gradients, filters.
- Layout: block/inline/flex/grid subsets; no wrapping in flex, no
  grow/shrink/basis, no named grid lines/areas/dense packing, no
  floats, positioning, overflow clipping or scrolling.
- Text: embedded Go Regular; no shaping/kerning, no complex scripts,
  no UAX #14 line breaking, no `vertical-align`.

## Rendering

- GPU compositor requires a wgpu adapter and is byte-identical to the
  software raster for tested display lists; DPR is treated as 1.
- Images: PNG only, local/base64 data sources; no `srcset`, SVG,
  animation or automatic network loading.
- No damage tracking or incremental compositing (full re-render).

## JavaScript and Web APIs

- Boa 0.22 interpreter, no JIT, no full test262 claim.
- No script execution budget: an infinite loop hangs the page.
- Web APIs are a small documented subset (see
  `docs/audit/V0.1.0_JS_API_AUDIT.md`); no timers, fetch from scripts,
  CSSOM, NodeList, classList, mouse/keyboard event objects,
  `preventDefault`/`stopPropagation` exposure.
- WASM: wasmi interpreter with fuel; no WASI, no JS `WebAssembly`
  global, no host imports.

## Security / platform

- No process sandbox or isolated worlds; CSP is meta-only (no response
  headers); redirects are not implemented; no public cancel handle for
  fetch.
- Extensions are research-only (ADR-0025 proposed).
- Verified locally on Windows. Linux/macOS CI jobs are defined but no
  remote green result is recorded; Android is not supported (no
  windowing/surface/storage backend).
- cargo-deny is not wired into CI; license/source policy is documented
  but not automatically enforced in this release.

## Performance

All numbers in `docs/baselines/` are machine-specific references under
documented criterion settings; there are no targets or cross-engine
performance claims.
