# ADR-0005: Display-List Driven Rendering; GPU Backend Candidate

Date: 2026-11-12
Status: Accepted

## Context

Rendering must serve two masters from the start: deterministic testing
(golden-image tests must be reproducible without GPUs in CI) and
production-grade performance (GPU-accelerated painting). The renderer must
also stay ignorant of style/layout semantics so it remains replaceable.

## Decision

1. **The display list is the renderer's contract.** Layout produces an
   immutable, ordered paint-operation snapshot; the renderer consumes it
   and nothing else. No style or DOM knowledge crosses this boundary.
2. **Software raster first.** The test path paints display lists to an
   image (PNG) with a pure-Rust raster. Golden-image tests run on all
   platforms without GPU dependencies.
3. **GPU backend candidate:** `wgpu` (cross-platform: Vulkan/Metal/D3D12/
   GL and web targets, pure Rust, actively maintained; license and
   platform status verified per `docs/dependencies.md` before adoption in
   Phase 5). GPU correctness is validated by parity tests against the
   software raster path.
4. Glyph and image atlas management lives in `rustium-renderer`; layout
   passes content references, never pixel data.

## Alternatives considered

- **Direct GPU rendering from layout** — couples two hard problem
  domains; makes layout untestable without a GPU; rejected.
- **Skia (or another C++ raster/GPU library) from the start** —
  high quality, but foreign-code risk and license/build weight;
  the pure-Rust software path keeps the engine auditable; re-evaluate
  only if the text/paint performance evidence demands it (with an ADR).
- **Immediate-mode rendering per frame** — no immutable snapshot means no
  dirty-region tracking and no testability of layout output; rejected.

## Consequences

- Two paint backends must be kept in parity (tests enforce this).
- The display list format becomes a versioned, documented artifact —
  changes to it require layout/renderer coordination.
- `wgpu` adoption is deferred to Phase 5 with its own evaluation gate;
  the software path is sufficient for Phases 1–4.
