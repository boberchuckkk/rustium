# ADR-0049: Text measurement hot path

Date: 2026-12-14
Status: Accepted

## Context

P5-0 identified `rustium_text::measure()` as the current measurable
hotspot: it called `advance()` per character, and `advance()` re-fetched
the shared font, re-checked coverage, re-resolved the glyph id and
constructed a scaled font for every character. No behavior changed was
planned; only the redundant work inside one call.

## Decision

1. `measure()` now fetches the font and builds one `ScaledFont` for the
   whole run, filters uncovered characters once and sums their advances.
2. `advance()` remains unchanged for single-character callers. The
   documented invariant "measure(text) == sum of advance(c)" is
   enforced by a new test over Latin, Cyrillic and mixed RTL input.
3. No cache was introduced: the working set is small and a global cache
   would add state and invalidation questions without measured benefit.
4. This is not a new text engine. Shaping, kerning and complex scripts
   remain out of scope and require their own ADR.

## Measured result

Isolated A/B with the same criterion settings and separate target dirs:

| Benchmark | Before | After | Change |
|---|---:|---:|---:|
| `cpu/text/measure_paragraph` | 2.921 µs | 2.732 µs | −6.45% (p=0.00) |
| `cpu/layout/100_blocks` | 1.855 ms | 1.746 ms | −6.48% (p=0.00) |

A rerun in the main working tree showed a ~10% improvement for
`measure_paragraph`, while `cpu/layout/100_blocks` stayed within noise
(1.671 ms → 1.706 ms, p=0.07). Both results are reported; no layout
speedup is claimed unconditionally.

## Consequences

- Golden and GPU-parity tests remain green; measurement and paint pen
  advance are still produced by the same `h_advance` source.
- No public API changed, no dependency added, no `unsafe`.
