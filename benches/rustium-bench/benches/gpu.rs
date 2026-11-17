//! GPU benchmarks (Phase 5, ADR-0010): the `wgpu` compute compositor
//! painting the same shared synthetic corpus as `cpu.rs`. Measured per
//! frame: instance building + scanline buckets + compute dispatch +
//! host readback (`GpuRenderer::paint`). Baseline numbers live in
//! `docs/baselines/phase5.md`.
//!
// The `criterion_group!` macro generates undocumented helper functions;
// the noise is macro-internal, not ours.
#![allow(missing_docs)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use rustium_bench::{CORPUS_BLOCKS, VIEWPORT, corpus};
use rustium_renderer::GpuRenderer;

/// Builds the corpus display list once (layout is benchmarked in
/// `cpu.rs`; the GPU measures painting).
fn corpus_display_list() -> rustium_layout::DisplayList {
    let html = corpus(CORPUS_BLOCKS);
    let parsed = rustium_html::parse_document(&html).expect("parse");
    let sheets = rustium_html::stylesheets_from_document(&parsed);
    let styles = rustium_style::recalc(&parsed.tree, &sheets);
    rustium_layout::layout(&parsed.tree, &styles, VIEWPORT)
}

/// Full GPU paint: batch, dispatch, readback. Construction
/// (`GpuRenderer::headless`) happens once in setup and is excluded:
/// adapter/device acquisition is startup cost, not frame cost.
fn bench_gpu_paint(c: &mut Criterion) {
    let list = corpus_display_list();
    let mut renderer = GpuRenderer::headless()
        .expect("GPU adapter available (ADR-0010: loud failure, no fallback)");
    c.bench_function("gpu/paint/100_blocks", |b| {
        b.iter(|| {
            let frame = renderer
                .paint(black_box(&list), VIEWPORT)
                .expect("gpu paint");
            black_box(frame.pixels.len());
        });
    });
}

criterion_group!(benches, bench_gpu_paint);
criterion_main!(benches);
