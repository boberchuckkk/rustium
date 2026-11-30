# Phase 9 accessibility groundwork baseline (ADR-0019)

Date: 2026-11-30 — Rustium 0.2.0, Windows x86-64.

No benchmark is claimed: building the tree is a linear walk of DOM
nodes and painted hit rects, and no profiling evidence exists that it
is a hot path. Correctness gates: 3 `rustium-layout::a11y` unit tests
(roles/names/bounds, hidden subtrees absent, image `alt` naming) and
the workspace suite (0 failures).

Diagnostic smoke check (real output):

```text
$ cargo run -p rustium-test-browser -- a11y tests/integration/fixtures/hello.html
heading level=1 name="Hello Rustium" bounds=(8,8,176,32) children=0
paragraph level=0 name="The first pixels painted by the Phase 1 pipeline." bounds=(8,40,294,16) children=0
```

Scope: roles Document/Heading/Paragraph/Link/Button/Image/Text/Generic,
names from `aria-label`/`alt`/text, bounds from painted hit rects,
children by DOM ancestry through painted nodes only. Not implemented:
focus, expanded/checked/value states, platform AT bridges, script
exposure. These are future work and are not claimed here.
