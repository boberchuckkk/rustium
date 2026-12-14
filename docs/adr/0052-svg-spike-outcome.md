# ADR-0052: SVG spike outcome — owned subset via `DisplayItem::Vector`

Date: 2026-12-14
Status: Accepted

## Context

ADR-0051 adopted a three-stage SVG strategy and required the Stage 1
spike (`rustium-svg`, minimal subset, no third-party dependency) to
decide between a `DisplayItem::Vector` variant and a separate
vector list **with a measurement**, then to record the outcome here.
Stage 1 is now implemented: crate `rustium-svg` (15 unit tests),
layout integration, software + GPU painting, 8 integration tests and
Criterion benchmarks (`svg/layout`, `svg/paint`, `svg/full_pipeline`
in `benches/rustium-bench`).

## Decision

1. **Keep the owned subset and the `DisplayItem::Vector` variant.**
   Layout emits flattened, page-space paths (`rustium_svg::VectorPath`
   lists split into fill-only and stroke-only operations so each can
   be clipped exactly). Both renderers rasterize with the one shared
   `rustium_svg::rasterize` (pixel-center coverage, hard edges,
   integer blending identical to `Raster::blend_pixel`) and blit the
   result through the existing image path. The GPU therefore needs
   zero shader changes and stays byte-identical — the same
   rasterize-then-blit pattern the glyph atlas already uses
   (ADR-0009/0010). A WGSL polygon rasterizer was rejected for the
   spike: reproducing identical scanline/float behavior in the
   compute shader is exactly the parity risk ADR-0051 flagged, for
   no measured benefit yet.
2. **Clipping is geometry-exact in the display list**, like rects:
   fill polygons clip via Sutherland–Hodgman, stroke polylines via
   per-segment Liang–Barsky splitting (`rustium_svg::clip_paths`),
   used by both the overflow post-pass and scroll refresh. Hit
   testing uses the svg viewport rect (documented approximation, the
   same class as text box centers).
3. **Failure stays loud.** Unsupported elements/shapes, malformed
   numbers, invalid transforms and exceeded limits (elements, depth,
   flattened points, path commands, attribute size) produce entries
   in `DisplayList::svg_diagnostics` or drop the element — never a
   silent placeholder and never a panic. SVG content executes no
   scripts and fetches nothing; inline SVG inherits the document's
   existing origin/CSP context unchanged.
4. **The spike fixed a latent GPU bug:** image-atlas shelf packing
   sized the square from total area (`sqrt+4`) and could place a
   wide image (e.g. a 120x80 vector raster) past the texture edge,
   panicking in wgpu validation. Packing is now a pure function
   (`pack_shelf`) retried with a doubled side before any upload;
   regression unit test plus the `gpu_parity_svg` gate cover it.

## Measurements (Criterion, reduced settings, this machine)

Corpus: one 420x360 `<svg>` with 100 rects, 20 stroked circles and
5 cubic paths; page viewport 480x400.

| Benchmark | Median |
|---|---|
| `svg/layout` (geometry build only) | 112 µs |
| `svg/paint` (software paint incl. rasterization) | 2.72 ms |
| `svg/full_pipeline` (parse → paint → PNG) | 5.57 ms |
| `cpu/layout/100_blocks` regression check | 1.604 ms (audit baseline ~1.65 ms: no regression beyond noise) |

Paint dominates: the spike rasterizer tests every pixel center
against every segment of paths whose bounding box covers it
(O(pixels × segments) per path). This is honest spike behavior, not
a target. The recorded follow-up is a scanline fill (active-edge)
plus segment bucketing for strokes, measured against these numbers;
raster caching keyed by (geometry, rect) is the other candidate if
profiles demand it.

Memory: flattened geometry duplicates subpaths once when a shape
has both fill and stroke (separate fill/stroke operations); the
65,536-point per-svg cap bounds this. No new third-party
dependencies were added (`Cargo.lock` gains only `rustium-svg`
itself); `cargo deny` posture is unchanged.

## Alternatives considered

- **`VectorList` separate from `DisplayItem`:** rejected by the
  measurement the spike was supposed to make — there is no second
  consumer in the engine; every consumer (paint, clip, scroll, hit)
  already iterates display items. A parallel list would duplicate
  ordering/ownership plumbing for zero measured gain.
- **Adopt `usvg` (parser only) now:** still deferred (ADR-0051
  Stage 2). The owned subset meets the acceptance criteria; the
  dependency cost (17 new transitive crates in the measured probe,
  a second geometry type system) buys nothing until the subset
  grows past shapes+paths.
- **Rasterize SVG in layout to `DisplayItem::Image`:** rejected —
  it would bake viewport pixels into geometry (resizing/repaint
  would resample), contradicting the display-list model (ADR-0005).

## Consequences

- Positive: SVG now renders end-to-end in both backends with exact
  parity (8/8 GPU parity tests green locally, including
  `gpu_parity_svg`); security posture unchanged; the atlas bug is
  fixed for all wide images, not just SVG.
- Negative: CPU rasterization cost per frame for vector content;
  hard edges; coverage limited to the documented subset.
- Follow-ups (each needs its own ADR before code): scanline
  rasterizer optimization against the numbers above; `<text>` in
  SVG through the `rustium-text` pipeline; stylesheet cascade into
  SVG (`<style>` collection); SVG-in-`<img>` through the existing
  `ImageResolver`/CSP path. Revisit this ADR if a profile or a
  complex-script demand shows the owned approach has hit its ceiling.
