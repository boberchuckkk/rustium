# ADR-0010: Phase 5 GPU rendering path — `wgpu` compute-shader compositor

Date: 2026-11-16
Status: Accepted

Related: ADR-0005 (display-list rendering; GPU parity gate), ADR-0006
(licensing/dependency policy), ADR-0009 (text pipeline).

## Context

Phase 4 ships a deterministic software raster (`rustium-renderer::Raster`)
that paints display lists to RGBA pixels with exact integer arithmetic.
Phase 5 (ROADMAP) adds a GPU rendering path with three deliverables:
texture atlases, batched display-list painting, and surface presentation,
plus windowing traits in `rustium-platform` used by the test browser.
The exit criterion is **golden-image parity**: the GPU path must render the
Phase 4 outputs with byte-identical pixels, and rendering benchmarks
(frame-time distribution) must be recorded.

The software raster's exact paint semantics (see
`rustium-renderer/src/lib.rs`) are:

- Canvas starts at RGBA `(255, 255, 255, 255)` (opaque white).
- `blend_pixel`: with `a = color.a`, `a == 255` copies the source color;
  `0 < a < 255` blends each channel as
  `(dst * (255 - a) + src * a) / 255` in `u32` arithmetic
  (**truncating** integer division), then sets
  `pixel.a = max(pixel.a, a)`. Starting from an opaque canvas, the alpha
  channel stays `255` forever.
- `fill_rect` bounds: `[floor(x), ceil(x + w)) × [floor(y), ceil(y + h))`,
  clipped to the canvas, `as u32` (saturating) casts.
- `draw_text`: per character, glyph coverage from `rustium-text`;
  per covered pixel, `alpha = cov * color.a / 255` (u32, truncating) and
  the screen position is `(base_x + column).round()`,
  `(base_y + row).round()` — rounded **per pixel**. Because `column`/`row`
  are integers, this equals `round(base_x) + column`,
  `round(base_y) + row` (rounding half away from zero is invariant under
  integer translation), so each glyph maps its coverage grid 1:1 onto
  pixel-aligned screen space.
- Items paint in document order; later items blend over earlier ones
  per pixel.

## Decision

### 1. `wgpu` 30 is the GPU backend

`wgpu` 30.0.2 (verified 2026-11-16: `MIT OR Apache-2.0`, pure Rust, no
network surface, published 2026-11-12, `rust-version = 1.87`) is adopted
as the GPU abstraction, exactly as ADR-0005 anticipated. Cross-platform
backends (Vulkan/D3D12/Metal/GLES) come from wgpu's default feature set.

**MSRV consequence:** the workspace `rust-version` is bumped from `1.85`
to `1.87` (declared MSRV only; `rust-toolchain.toml` still pins the
`stable` channel and the toolchain itself is not changed).

### 2. The GPU paint kernel is a compute-shader compositor over exact integer math

The GPU must reproduce the software raster **byte for byte** — that is
the honest reading of "golden-image parity". Hardware fixed-function
blending cannot do this:

- The fixed-function source-over equation
  `dst*(255-a)/255 + src*a/255` is evaluated in floating point
  (often FMA), so results can differ from the software raster's
  truncating integer division by ±1. "Parity with tolerance" would be a
  dishonest test gate.
- The software `pixel.a = max(pixel.a, a)` semantics are not expressible
  as a hardware blend equation at all.

Therefore the paint path is a **compute shader** operating on an
`rgba8uint` storage texture with `u32` arithmetic that mirrors the
software formulas exactly:

- Per pixel, the shader starts from the canvas background
  `(255, 255, 255, 255)` and walks the pixel's paint operations in
  document order, applying
  `dst = (dst * (255 - a) + src * a) / 255`, `dst.a = max(dst.a, a)`.
  `a == 255` degenerates to an exact copy and `a == 0` to a no-op within
  the same formula, so the `u32` shader math is exactly
  `blend_pixel` for every alpha (verified by parity tests, not by
  argument alone).
- Glyph pixels get `a = cov * color.a / 255` (`u32`, truncating) —
  identical to `draw_text`.
- One dispatch covers the whole canvas (one thread per pixel); there is
  no per-pass clear because every thread stores its final color.

### 3. Batching: scanline-bucketed instances (CPU-built, GPU-composited)

The CPU converts the display list into two flat arrays per frame —
this is the "batched painting" deliverable, and it is where the
renderer stays a display-list consumer (ADR-0005):

- **Instances**: one record per paint operation:
  - `Rect` → one instance with `u32`-clipped bounds copied from the
    exact `fill_rect` expressions (`floor`/`ceil`/`min`/`max`/`as u32`),
    and the fill color.
  - `Text` → one instance **per character with ink**: the glyph is
    rasterized once into a texture atlas and the instance carries the
    glyph's screen mapping, computed to reproduce the software path's
    *per-pixel* rounding exactly: the instance starts at the first
    coverage column/row whose `(base + index).round()` is non-negative
    (pixels rounding negative are clipped by the software too). This
    matters at half-fraction origins that cross pixel 0 —
    `round(-2.5 + 3) = 1` while `round(-2.5) + 3 = 0`, so a plain
    "round the origin once" is **not** equivalent; the instance mapping
    is pinned by unit tests against the per-pixel formula. The instance
    also carries the glyph's atlas slot origin and the color.
- **Scanline buckets**: a CSR structure (`row_offsets`, `row_items`)
  maps every canvas row to the document-ordered list of instances whose
  vertical span covers that row. The shader walks one row's bucket per
  pixel, so per-pixel blending order is document order — identical to
  the software raster.

The glyph **texture atlas** (`R8Uint`, integer `textureLoad`, no
filtering — integer loads cannot bleed between slots) is keyed by
`(char, font_size)`; it doubles as the glyph cache that Phase 4 recorded
as a future optimization. Atlas growth (doubling, re-upload) is
deterministic and does not depend on GPU state.

### 4. Presentation for the live window

For the test browser's live window, the composited `rgba8uint` canvas is
presented by a trivial blit: a fullscreen-triangle render pass that
`textureLoad`s the canvas and writes it to the `wgpu` surface (values
/255 converted to the surface's float format). The test browser treats
the device-pixel ratio as 1 and renders at the window's physical size
(recorded limitation, not silently faked). Content taller than the
window is not scrolled yet (no scrolling exists anywhere in the engine
yet); the compositor canvas height equals `max(viewport, document)`, as
the software raster already does.

### 5. Windowing traits in `rustium-platform`

`rustium-platform` grows a `window` module with one engine-facing
trait, `WindowHost` (raw window/display handles from `raw-window-handle`
0.6, drawable size, redraw request). The winit-backed implementation is
feature-gated (`winit` feature). This is the only OS boundary the GPU
path crosses: `rustium-renderer` knows `wgpu` + the trait, never
`winit`; the test browser drives the `winit` event loop itself.

Dependencies adopted (justified per ADR-0006 policy):

| Dependency | Purpose | Status verified |
|---|---|---|
| `wgpu` 30 | GPU abstraction (compute compositor + presentation) | 2026-11-16, MIT OR Apache-2.0, pure Rust |
| `winit` 0.30 | Test-browser event loop (platform crate, feature-gated) | 2026-11-16, Apache-2.0, stable 0.30.13 (0.31 is beta — avoided) |
| `pollster` | Blocking on wgpu's async init in a synchronous paint API | 2026-11-16, MIT OR Apache-2.0, ~200 LOC |
| `raw-window-handle` 0.6 | The handle types in the `WindowHost` trait | already transitively required by both wgpu and winit |

## Alternatives considered

1. **Fixed-function blending with a ±1 tolerance gate.** Rejected: the
   parity gate would stop being a parity gate. It would also make the
   alpha-channel semantics unrepresentable.
2. **Re-evaluating the software raster pipeline as a graphics pipeline**
   (rasterization-based rect/glyph quads). Rejected for Phase 5 for the
   same parity reason; may be re-opened later **only** if the paint
   semantics change (e.g. a future phase redefines blending in float
   space deliberately) — recorded here as the re-evaluation trigger.
3. **CPU-side per-pixel glyph instances** (one instance per covered
   pixel, replicating software's per-pixel loop on the CPU). Rejected:
   it moves the expensive part back to the CPU and erases the benefit
   of the atlas; per-glyph instances keep the CPU work proportional to
   characters, not to covered pixels.
4. **Headless readback always through the window surface.** Rejected:
   parity tests must run without a window; the headless path
   (compute → `copy_texture_to_buffer`) is the test path, the surface
   blit is the presentation path, both share the compositor.

## Known non-parity edge

If layout produced `NaN` geometry, the software raster's per-pixel
`NaN.round() as i64` (→ 0) collapses glyph pixels differently than the
GPU instance path (which rounds the glyph origin once). `NaN` cannot
arise from the committed layout for finite viewports (parity tests pin
this); a NaN viewport is malformed input. Documented, not "handled".

## Consequences

- `rustium-renderer` gains `wgpu` and `pollster`; the engine's zero
  `unsafe` policy is preserved (`wgpu` itself is safe; `create_surface`
  is called through the safe `SurfaceTarget` conversion).
- The declared MSRV is now 1.87.
- GPU-less environments: `GpuRenderer` construction fails loudly with
  `Error::Gpu` naming the missing adapter; the software raster remains
  the default deterministic path (ADR-0005).
- Canvas sizes above the adapter's `max_texture_dimension_2d` fail
  loudly (the requested limits are raised to the adapter maximum, which
  is ≥ 8192 on desktop backends).
