# ADR-0017: Phase 9 Image Support (PNG, Local/Data Only)

Date: 2026-11-21
Status: Accepted

## Context

Phase 9+ lists images/media. The engine already has a PNG codec
(`png` dependency of `rustium-renderer`) and a byte-identical
software/GPU paint contract (ADR-0010). Adding `<img>` must preserve
that parity and must not introduce hidden network requests
(SECURITY.md §1, ADR-0013).

## Decision

1. New crate `rustium-image` owns decoding: PNG → straight-alpha RGBA8
   pixels plus intrinsic (width, height). The `png` dependency moves
   from `rustium-renderer` to this crate; the renderer depends on the
   neutral `rustium_image::ImageData` type only.
2. New display item `DisplayItem::Image { rect, image }`. Layout gets
   `layout_with_images` with an `ImageResolver` callback; the old
   `layout()` keeps a resolver that returns no images, so all existing
   goldens and parity tests are unchanged by construction.
3. Sources supported: `data:image/png;base64,...` and local paths
   relative to the document's base directory. `http(s)` URLs are
   reported as explicit `image_errors` — no automatic subresource
   fetch (ADR-0013). CSP `img-src` (falling back to `default-src`) is
   checked before any decode, fail closed for unknown expressions.
4. Software path blends each image pixel with the same integer
   `blend_pixel` used for rects/glyphs. GPU path adds an RGBA8 image
   atlas and a third instance kind; the WGSL shader loads the texel
   and uses its alpha with the same integer blend. Byte parity is
   pinned by a new integration fixture.
5. Intrinsic sizing only: the image occupies its natural pixel size;
   no `object-fit`, responsive `srcset`, animation or SVG.
6. No new `unsafe`, no telemetry, MSRV unchanged.

## Alternatives considered

- **Network images via the fetcher** — rejected in this slice: would
  make every page load issue requests automatically, violating the
  privacy tests (ADR-0013) until a full subresource policy exists.
- **Fixed-function alpha blending for GPU images** — rejected: it
  cannot reproduce the software integer rounding (ADR-0010).

## Consequences

- Image support is visible in both raster paths and testable through
  the display list, without touching script or CSS network behavior.
- The image atlas is bounded by document content and the adapter's
  texture limit; larger images fail loudly.
- Future media work (SVG, animation, `srcset`) needs a new ADR.
