# ADR-0051: SVG rendering strategy and the `rustium-svg` spike scope

Date: 2026-12-14
Status: Accepted

## Context

The P5 audit (§5, §9) identified SVG as the last major rendering gap
classified P2. Today SVG exists in the engine only as parsed foreign
content:

- `rustium-html` parses `<svg>` through html5ever's HTML5
  foreign-content rules; `rustium-dom` keeps `Namespace::Svg` and the
  prefixed local names (`tests` in `rustium-html` assert this). Below
  the parser the namespace is unused: style, layout and both renderers
  treat SVG elements as ordinary block/inline boxes.
- `<style>` inside SVG is not collected
  (`stylesheets_from_document` filters `Namespace::Html`).
- `DisplayItem` has `Rect`, `Text` and `Image` variants only. There is
  no path data, fill/stroke, transform or viewBox handling, and
  `<img src="*.svg">` cannot decode (`rustium-image` is PNG-only,
  ADR-0017).

The audit requires an accepted ADR before any `rustium-svg` code, and
a documented comparison of external libraries (`resvg`, `usvg`) against
an owned implementation, including license/MSRV/telemetry review
(`docs/dependencies.md` §1). `fixed`/`sticky` positioning and
`z-index` are explicitly out of scope in this milestone (ADR-0047);
SVG must not become a path to reintroduce them.

## Candidate comparison (verified 2026-12-14)

Evidence: crates.io metadata for `resvg`/`usvg` 0.51.0 (published
2026-12-07, linebender/resvg), plus an isolated `cargo tree` probe in
`H:\Temp\opencode\resvg-probe` (outside the repository) with
`default-features = false`. The workspace tree was not modified.

| Criterion | `resvg` 0.51.0 + `usvg` 0.51.0 | Owned `rustium-svg` |
|---|---|---|
| License | `Apache-2.0 OR MIT` — compatible; `deny.toml` needs no new entries (verified: probe with our `deny.toml` passes `cargo deny check licenses`) | none |
| MSRV | `rust-version = 1.89`; workspace MSRV stays 1.91 (set by `boa_engine`, ADR-0012) | no change |
| Maintenance | Active: 0.49–0.51 released 2026-10/11/12; linebender org | ours |
| Default features | `svgz`, `text`, `system-fonts`, `memmap-fonts`, `raster-images` must be disabled: `system-fonts`/`memmap-fonts` add filesystem and OS font discovery (`fontdb`, `fontconfig`), violating the no-telemetry/no-hidden-IO policy | none |
| Tree with all default features off | 39 normal crates; 22 already in our lock (`png`, `bitflags`, `flate2`, `kurbo` deps such as `smallvec`, `tiny-skia-path` deps such as `strict-num`…), 17 new (`usvg`, `roxmltree`, `svgtypes`, `tiny-skia`, `kurbo`, `euclid`, `filtra*`, `fearless_simd`, `data-url`, `imagesize`, `simplecss`, `pico-args`, `polycool`, `rgb`, `float-cmp`) | 0 new |
| Duplicate versions | `png` 0.18.1, `tiny-skia-path`… converge on our existing versions, but `tiny-skia` 0.12 (needed by resvg) duplicates the `tiny-skia` 0.11.4 already in our lock through `sctk-adwaita` (winit/Linux stack) — `multiple-versions = "allow"` covers it | none |
| `unsafe` | Not audited line-by-line; resvg/tiny-skia claim no unsafe in their public posture, but Rustium cannot verify third-party internals | stays at zero by construction |
| Renderer | `tiny-skia` CPU rasterizer: paints to its own pixmap — output cannot reach `DisplayItem`, so GPU parity (ADR-0005/0010) is impossible for SVG painted this way | paints into `DisplayItem`, parity by construction |
| Text in SVG | `text` feature pulls `harfrust`/`skrifa`/`unicode-bidi`/`unicode-script` — a second shaping/text stack beside `rustium-text`, contradicting ADR-0009 ownership | reuses `rustium-text` |
| Security surface | SVG script/external-reference handling is resvg's policy, not ours; the PEP story must be re-derived around a foreign renderer | PEP stays in Rustium: no scripts, no external loads, `img-src`/origin checks unchanged |
| Effort | Days (dependency wiring + adapter) | Weeks; full SVG spec is a multi-year effort |

## Decision

1. **SVG is adopted in three stages, all requiring the display list to
   stay backend-neutral.** Nothing paints outside `DisplayList`;
   software and GPU renderers must remain byte-identical for SVG
   content, as for Rect/Text/Image.
2. **Stage 1 — spike, no third-party dependency.** A new leaf crate
   `rustium-svg` (member of the workspace, no reverse dependency on
   engine crates except `rustium-core` types) implements a **minimal,
   explicitly documented subset**:
   - XML well-formedness via the existing html5ever foreign-content
     path for inline `<svg>`; `roxmltree` is deliberately **not**
     adopted in the spike so the parser question stays open until the
     subset is measurable;
   - basic shapes: `rect`, `circle`, `ellipse`, `line`, `polyline`,
     `polygon` with `fill`/`stroke` (solid colors only),
     `stroke-width`, `opacity`/`fill-opacity` clamped to `[0,1]`;
   - `viewBox` + `preserveAspectRatio` mapping, nested with clamped
     transform matrices (degenerate matrices render nothing, never
     panic);
   - path data (`d`) parsing for M/L/H/V/C/S/Q/T/Z with per-command
     input limits;
   - `DisplayItem::Vector` (new variant carrying flattened, pre-
     transformed path segments + style), or — if the spike shows the
     variant would bloat both renderers — a separate `VectorList`
     resolved before display-list build. The spike **must** decide
     this with a measurement, not a taste argument.
   - limits: element count, attribute value length, path command
     count, nesting depth (fail closed, no silent truncation).
   - **not** in the subset: `<text>`, `<image>`, gradients, filters,
     masks, clips, `use`/`defs` beyond direct children, animations,
     SMIL, scripts, external references. Unsupported constructs fail
     loudly (element dropped + documented reason in diagnostics), no
     fake success.
3. **Stage 2 — decision with numbers.** The spike produces: Criterion
   benchmarks (parse + geometry + display-item emission), memory
   accounting for the vector data, parity tests (software == GPU on
   the same `DisplayItem::Vector` stream), and a written comparison
   against `resvg` on the same subset (the probe numbers above are
   the starting point). Only after that does the project decide
   whether Stage 3+ (text in SVG, SVG-in-`<img>`) is implemented
   owned or re-opened for `usvg` (parser only, `text` feature off).
4. **Security posture is non-negotiable:** SVG content never executes
   scripts, never fetches external references, never bypasses CSP.
   Inline SVG is treated as document content inside the existing
   origin/CSP model (ADR-0014, ADR-0033); SVG-in-`<img>` (later)
   would go through the same `ImageResolver`, `img-src` PEP and path
   containment as PNG, not through a new channel.
5. **`rustium-svg` is a leaf crate.** It may depend on `rustium-core`
   and `rustium-text`; it must not depend on layout/renderer crates.
   Layout learns about vector geometry through the display-item
   contract only, keeping ADR-0002 boundaries intact.

## Alternatives considered

- **Adopt `resvg` now, render through `tiny-skia`, composite the
  pixmap as an image:** rejected for this milestone. It breaks GPU
  parity (SVG becomes a bitmap in the display list), adds 39
  transitive crates including a second text stack and duplicated
  `tiny-skia`, and moves security policy into a foreign renderer. Not
  rejected forever: recorded as the fallback if the owned subset
  proves insufficient in Stage 2.
- **Adopt `usvg` only (parse/simplify, paint ourselves):** deferred
  to the Stage 2 decision. It removes the rasterizer problem but not
  the dependency-tree cost, and `usvg`'s simplification model would
  still duplicate geometry types beside `DisplayItem`.
- **No SVG at all:** rejected; SVG-in-HTML is a P5 compatibility gap
  explicitly scheduled by the audit.

## Consequences

- Positive: honest subset with loud failures; parity preserved by
  construction; no dependency, MSRV or license changes in the spike;
  a measurable basis for the Stage 2 decision instead of a taste
  argument.
- Negative: the subset will not render most real-world SVG at first;
  expectations must be documented in `docs/limitations.md` and the
  public API docs from the first commit, so no claim outruns the
  subset.
- Follow-ups: `docs/dependencies.md` gets a `rustium-svg` row only
  when a third-party dependency is actually adopted (not during the
  spike); `Cargo.toml` gains the workspace member with the spike;
  ADR-0052 will record the Stage 2 outcome.
- Revisit triggers: Stage 2 numbers show the owned subset cannot
  reach acceptable correctness/perf; complex-script SVG text demand
  appears; or a security review finds the foreign-content parse path
  insufficient for standalone SVG documents.
