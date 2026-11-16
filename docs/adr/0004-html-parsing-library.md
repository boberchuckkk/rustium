# ADR-0004: HTML Parsing via a Spec-Compliant Parsing Library

Date: 2026-11-12
Status: Accepted (candidate adopted: `html5ever` 0.40)

## Evaluation record (2026-11-12, pre-Phase 1 gate)

Candidate `html5ever` evaluated per this ADR's gate:

- Maintenance: active project under the Servo organization; version 0.40.1
  released 2026-09-14 (docs build 2026-11-08). Healthy.
- License: `MIT OR Apache-2.0` — compatible with the dependency allow-list.
- Platform: pure Rust, no C build step; Windows/Linux/macOS/Android viable.
- Tree sink integration: `TreeSink` (0.40 API) constructs trees through our
  own sink implementation, so the DOM remains engine-owned. Element names
  (`QualName`/`LocalName` atoms) are kept in the parser's side table during
  parsing; the DOM stores plain strings, so no parsing-ecosystem types leak
  into `rustium-dom`.
- Decision: **adopted** for `rustium-html` in Phase 1.

## Context

HTML parsing is deceptively complex: the HTML5 specification prescribes a
two-stage state machine (tokenization + tree construction) with extensive
error recovery that real-world content depends on. Writing and maintaining
this from scratch is a multi-year correctness burden. At the same time, the
DOM must be Rustium's own — the parser must construct trees made of
engine-owned node types.

## Decision

1. `rustium-html` owns the parsing pipeline: encoding sniffing,
   tokenization, tree construction, and the driver that builds
   `rustium-dom` trees.
2. **Adopted implementation:** `html5ever` — a mature, spec-driven HTML5
   parsing library from the markup5ever ecosystem, exercised by independent
   engines, with a tree sink design that lets us construct our own DOM
   types.
3. Phase 1 validates the integration on well-formed documents; full HTML5
   error-recovery conformance (with committed test corpora and recorded
   results) is the Phase 2 exit criterion.
4. If the library ever fails maintenance review, the documented fallback is
   an in-crate tokenizer/tree builder validated against the WHATWG test
   suites.

## Alternatives considered

- **Full from-scratch HTML parser now** — highest control, highest cost;
  the error-recovery surface is enormous and correctness would lag for
  years.
- **Adopt a whole parsing+DOM crate (foreign DOM)** — rejected: the DOM is
  the engine's central data structure; foreign ownership would infect
  every downstream crate.

## Consequences

- Correctness of the parsing stage inherits a battle-tested
  implementation; Rustium's investment goes into the DOM and pipeline
  design.
- The `html5ever`/`rustium-dom` integration (tree sink) is designed first,
  including incremental input feeding.
- Conformance is measured with committed test corpora with recorded
  results — never claimed without data.
