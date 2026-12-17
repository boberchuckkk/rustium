# Architecture Decision Records

This directory records significant architectural decisions for Rustium.

## Process

- One decision per file, numbered sequentially (`000N-short-title.md`).
- ADRs are immutable once accepted: a changed decision is superseded by a
  new ADR, which links back to the old one.
- Decisions that define a pipeline stage or a cross-cutting policy
  **require** an ADR; supporting-library additions may be documented in
  `docs/dependencies.md` instead.

## Statuses

- `Proposed` — under discussion.
- `Accepted` — decided; guidance applies.
- `Superseded by ADR-00NN` — historical.

## Index

| ADR     | Title                                                        | Status  |
|---------|--------------------------------------------------------------|---------|
| ADR-0001| Rust as the implementation language                          | Accepted |
| ADR-0002| Modular Cargo workspace with strict crate boundaries         | Accepted |
| ADR-0003| JavaScript engine behind an abstraction layer                | Superseded by ADR-0012 |
| ADR-0004| HTML parsing via a spec-compliant parsing library            | Accepted (adopted: html5ever 0.40) |
| ADR-0005| Display-list driven rendering; GPU backend candidate         | Accepted |
| ADR-0006| Dual licensing `MIT OR Apache-2.0` and dependency policy     | Accepted |
| ADR-0007| Phase 1 text rendering with an embedded monospace bitmap font | Accepted (Phase 1 temporary; replaced in Phase 4) |
| ADR-0008| Keep the in-crate CSS parser for Phase 3; defer `cssparser`  | Accepted (re-evaluation at value-grammar growth) |
| ADR-0009| Phase 4 text pipeline: `rustium-text`, `ab_glyph`, embedded Go Regular | Accepted (supersedes ADR-0007's temporary) |
| ADR-0010| GPU compositor: `wgpu` 30 compute path over the display list | Accepted |
| ADR-0011| JS engine selection deferred pending the unsafe-policy decision | Superseded by ADR-0012 |
| ADR-0012| Adopt Boa 0.22 as the Phase 6 JS engine (zero unsafe) | Accepted |
| ADR-0013| Network stack: hyper + rustls, fetch PEP, cache hooks | Accepted |
| ADR-0014| Phase 8 security boundaries, CSP subset, fuzzing strategy | Accepted |
| ADR-0015| Phase 9 flex layout subset                               | Accepted |
| ADR-0016| Phase 9 grid layout subset (equal columns)               | Accepted |
| ADR-0017| Phase 9 image support (PNG, local/data only)             | Accepted |
| ADR-0018| Phase 9 hit-testing and scroll model                     | Accepted |
| ADR-0019| Phase 9 accessibility tree groundwork                   | Accepted |
| ADR-0020| Phase 9 gap support for flex and grid                   | Accepted |
| ADR-0021| Phase 9 grid item spanning                             | Accepted |
| ADR-0022| Phase 9 Web API: `document.querySelector`              | Accepted |
| ADR-0023| Phase 9 forms groundwork: scripted clicks and value    | Accepted |
| ADR-0024| Phase 9 querySelectorAll + array value bridge          | Accepted |
| ADR-0025| Chrome Web Extensions research + scope                 | Proposed |
| ADR-0026| WebAssembly execution research + scope                | Superseded by ADR-0029 |
| ADR-0027| Persistent PageSession and pointer input              | Accepted |
| ADR-0028| WebAssembly spike (no runtime adopted yet)             | Superseded by ADR-0029 |
| ADR-0029| Adopt wasmi as the WebAssembly runtime                | Accepted |
| ADR-0030| Phase 9 checkbox/radio state                          | Accepted |
| ADR-0031| v0.1.0 box model subset (width/height/border/box-sizing) | Accepted |
| ADR-0032| JavaScript execution budget (finite Boa RuntimeLimits)     | Accepted |
| ADR-0033| CSP response headers and document security context        | Accepted |
| ADR-0034| Bounded redirect following with per-hop PEP checks         | Accepted |
| ADR-0035| Explicit fetch cancellation (engine-neutral CancelToken)   | Accepted |
| ADR-0036| Origin model and storage partitioning for documents        | Accepted |
| ADR-0037| Deterministic script timers                                | Accepted |
| ADR-0038| DOM collections and mutation APIs                          | Accepted |
| ADR-0039| Script-visible Event object                                | Accepted |
| ADR-0040| Inline style bridge                                        | Accepted |
| ADR-0041| Relative lengths and size bounds                            | Accepted |
| ADR-0042| Flex grow, shrink, basis and wrap                           | Accepted |
| ADR-0043| Overflow clipping                                           | Accepted |
| ADR-0044| Named grid areas and dense auto-flow                        | Accepted |
| ADR-0045| Relative positioning groundwork                             | Accepted |
| ADR-0046| Extensions and JS WebAssembly scope decision                | Accepted |
| ADR-0047| Absolute positioning, containing blocks and paint order     | Accepted |
| ADR-0048| Backend-neutral scroll containers                           | Accepted |
| ADR-0049| Text measurement hot path                                   | Accepted |
| ADR-0050| GPU parity gate is `#[ignore]`, not an environment flag      | Accepted |
| ADR-0051| SVG rendering strategy and the `rustium-svg` spike scope     | Accepted |
| ADR-0052| SVG spike outcome — owned subset via `DisplayItem::Vector`     | Accepted |
| ADR-0053| Shell URL loading path (P7-0 navigation glue)                  | Accepted |
| ADR-0054| Automatic subresource loading in navigation sessions (P7-1)    | Accepted |
| ADR-0055| First-window chrome, history and document scrolling (P7-2)     | Accepted |
| ADR-0056| Form submission and POST fetching (P7-3)                       | Accepted |
| ADR-0057| Script `fetch`, `location` and anchor navigation (P7-4)        | Accepted |
| ADR-0058| On-disk profile persistence and fetch body timeout (P7-5)      | Accepted |
| ADR-0059| Windows packaging and software presentation fallback (P7-6)    | Accepted |
| ADR-0060| Charset-aware decoding of fetched text                           | Accepted |
| ADR-0061| `<base href>` retargets relative resolution                        | Accepted |
| ADR-0062| CSS `@import` expansion in the shell loader                        | Accepted |
| ADR-0063| Media query subset for stylesheet gating                             | Accepted |
| ADR-0064| Web Storage and read-only `history` surface                          | Accepted |
| ADR-0065| `pushState`/`replaceState`, storage persistence, DOM breadth        | Accepted |
| ADR-0066| JPEG and GIF image decoding                                          | Accepted |
| ADR-0067| ES module scripts                                                    | Accepted |