//! Startup benchmarks.
//!
//! Phase 0 baseline: measures the engine's identity paths, which is the
//! smallest honest workload available today. The groups below are the
//! planned structure (see MEMORY.md and docs/benchmarks.md); each becomes
//! real as the corresponding pipeline stage lands:
//!
//! - startup          — engine assembly and first frame (this file, growing)
//! - memory           — allocation/liveness accounting (separate harness)
//! - cpu              — style/layout/CSS/DOM throughput
//! - rendering        — display list build and paint
//! - `resource_loading` — network pipeline latency and throughput

// The `criterion_group!` macro generates undocumented helper functions;
// the noise is macro-internal, not ours.
#![allow(missing_docs)]

use criterion::{Criterion, criterion_group, criterion_main};
use rustium_core::{EngineInfo, Version};

fn bench_version_parse(c: &mut Criterion) {
    c.bench_function("startup/version/parse", |b| {
        b.iter(|| Version::parse(rustium_core::VERSION).expect("valid"));
    });
}

fn bench_engine_info(c: &mut Criterion) {
    c.bench_function("startup/engine_info", |b| {
        b.iter(EngineInfo::current);
    });
}

criterion_group!(benches, bench_version_parse, bench_engine_info);
criterion_main!(benches);
