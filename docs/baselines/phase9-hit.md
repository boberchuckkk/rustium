# Phase 9 hit-testing baseline (ADR-0018)

Date: 2026-11-21 — Rustium 0.2.0, Windows x86-64.

The hit map is built from the same display list both paint paths use;
there is no GPU-specific geometry (ADR-0005/0010). Two layout unit
tests and two integration tests cover rect ownership, text attribution
and point queries. No benchmark is claimed for hit testing: a query is
a reverse linear scan over a small rect list, which is correct for the
current document sizes; optimizing it requires profiling evidence that
does not exist yet.

Scope delivered: `rustium_layout::hit::{HitMap, HitRect,
build_hit_map_from_owners}`, `DisplayList.hits`, and
`layout_with_hits`. `Scroll` in `DomState` is a host-side offset only;
no CSS `overflow` is implemented (documented limit).
