# HTML tree-construction conformance: the html5lib-tree corpus

Status: Phase 2 exit criterion, recorded 2026-11-15 (historical baseline
from before the v0.1.0 tag, when the workspace version was 0.2.0).

## Summary

The vendored corpus is the WPT tree-construction test suite
(`html/syntax/parsing/resources/*.dat`, 58 files, 1967 tests).

| Outcome | Count | Share |
|---------|------:|------:|
| Pass    | 1842  | 94.0% of runnable |
| Fail    | 117   | —     |
| Skip (`#script-on`, needs a script engine) | 8 | — |
| Runnable (pass + fail) | 1959 | — |

The regression gate lives in `tests/conformance`:
`cargo test -p rustium-conformance` asserts that every file keeps
passing at least the recorded baseline count
(`tests/conformance/src/baseline.rs`). Raising the baseline when
failures are fixed is expected; dropping below it fails CI.

**Rerun 2026-12-14 (P3):** the corpus was executed again on the
post-v0.1.0 workspace. Totals were unchanged: pass 1842, fail 117,
skip 8. Sampling the non-processing-instruction failures showed
adoption-agency text handling, the newer `search` element, frameset
placement and text decoding differences — all originate in html5ever's
tree construction, not in Rustium's DOM sink or harness. No baseline
was raised because no failure was actually fixed. The 84
`processing-instructions.dat` failures remain an upstream tokenizer
gap; 88 of the 117 recorded failures come from that family plus the
`import` processing instruction.

## Provenance

- Source: `web-platform-tests/wpt`, directory
  `html/syntax/parsing/resources`, files `*.dat`.
- Upstream commit: `a48210567e0e8c44f267d03bcf971b72f06b640d`
  (2026-11-13).
- Vendored verbatim into `tests/conformance/html5lib-tree/`
  (only `scripted_*.dat` files excluded: they require a script engine
  to produce results at all).
- License: BSD-3-Clause (W3C WPT). The license text is distributed by
  the upstream repository at its root; the vendored corpus retains the
  upstream file contents unmodified, and the relevant terms are:
  redistribution and use in source and binary forms, with or without
  modification, are permitted provided that (1) redistributions of
  source code retain the copyright notice and disclaimer, (2)
  redistributions in binary form reproduce the notice in documentation
  and/or other materials, and (3) neither the name of the copyright
  holders nor contributors is used to endorse derived products without
  written permission. Copyright: © web-platform-tests contributors.
- The corpus format is documented by the upstream
  `resources/README.md`; the harness implements that format (dump
  indentation, attribute sorting by UTF-16 code units, namespace
  designators, template `content` lines, multi-line text/comment
  continuation lines).

## Harness semantics

- Tests without `#script-on`/`#script-off` run once with the scripting
  flag disabled (equivalent to `#script-off`); the harness passes
  `scripting_enabled = false` to the tree builder everywhere. Rustium
  v0.1.0 does have a JS engine, but scripted corpus cases remain outside
  this harness (8 skipped).
- `#script-on` tests are **skipped** (counted, not failed).
- The gate compares the produced DOM dump against the expected dump;
  expected/actual parse-error counts are recorded in the `TestCase`
  but not gated (html5ever's error vocabulary does not match the
  corpus error-code strings one to one; error-conformance is tracked
  separately, see the gap plan).

## Failure breakdown (all 117)

### 1. Processing-instruction tokenization — 88 failures (75.2%)

`processing-instructions.dat` (84) plus `html5test-com.dat#12`,
`tests1.dat#40`, `#44`, `#47`.

Upstream gap: the current HTML standard defines real processing
instruction tokenizer states (13.2.5.72–76, `<?` in the markup
declaration open state) and error codes such as
`eof-in-processing-instruction`. html5ever 0.40.1 contains the comment
"Switch to the processing instruction open state" but the code actually
reconsumes into the bogus-comment state, so every `<?...?>` input
produces a `<!-- ?... -->` comment instead of a PI node. Our DOM
(`ProcessingInstruction`) and sink (`create_pi`) are ready; only the
tokenizer in the adopted library lacks the states. Recorded as an
upstream limitation of the adopted library (ADR-0004), not a harness
or DOM issue.

### 2. `search` element missing from html5ever's tag sets — 5 failures

`search-element.dat#4`–`#8`. The `search` element was added to the
standard's special/behavioral tag sets after html5ever's last release;
without it `<search>` gets closed too early when a new block-level
element follows.

### 3. `<button>`/`<selectedcontent>` inside `<select>` — 4 failures

`webkit02.dat#45`–`#48`. Recent standard changes allow `button` (with
`selectedcontent`) inside `select`; html5ever's insertion modes do not
implement this yet, so content inside `<selectedcontent>` is dropped.

### 4. MathML `annotation-xml` HTML integration point — 5 failures

`tests20.dat#55`–`#58` (the `encoding="application/xhtml+xml"` /
`encoding="text/html"` cases where a `<div>` must nest inside the
`annotation-xml`) and `plain-text-unsafe.dat#42` (a NULL character
inside the integration point is not handled per the HTML-content
rule). html5ever does not treat `annotation-xml` with these encodings
as an HTML integration point.

### 5. Foster-parenting text aggregation — 8 failures

`adoption01.dat#12`, `pending-spec-changes-plain-text-unsafe.dat#1`,
`tests1.dat#33`, `#79`, `tests19.dat#94`, `tests7.dat#32`, `#33`,
`tests8.dat#7`. Text nodes that end up on both sides of a foster-
parented `<table>` should aggregate into one text node (e.g. `AC`
instead of `A`); html5ever's text-append path does not merge these
adjacent fragments in every case.

### 6. `template` insertion modes — 6 failures

`template.dat#44`–`#46` (`<template>` followed by `<frameset>` must
keep the frameset switch), `#117`, `#120` (the form element pointer
inside template content), `#124` (adjacent text aggregation inside
template/form).

### 7. `<input>` before `<option>` in the fragment `option` context — 1 failure

`tests_innerHTML_1.dat#76`: an `<input>` token in the "in select"
fragment context should not block the `<option>` from appearing after
it the way it currently does.

## Plan for the known gaps

1. **PI tokenization (88 failures)** — the single largest bucket. Two
   options, to be decided in a later phase:
   - implement the missing tokenizer states as a small pre-tokenization
     layer in front of html5ever (translate `<?...?>` inputs into PI
     tokens before they reach the bogus-comment path), or
   - patch/upgrade the html5ever dependency once upstream implements
     the states (html5ever issue tracking this is the preferred route;
     ADR-0004 governs dependency upgrades).
2. **`search` / `button`-in-`select` / `annotation-xml` tag-set gaps
   (14 failures)** — these are missing tag sets in html5ever's tree
   builder; they require an html5ever upgrade or a maintained fork.
   Not fixable from our sink alone without duplicating the tree
   builder.
3. **Foster-parenting text aggregation (8 failures)** — may be
   fixable in our sink's `append_text` path by merging with the last
   text child across foster boundaries; needs a design pass to avoid
   breaking the currently passing aggregation cases.
4. **Template insertion modes (6 failures)** — requires tree-builder
   level changes (upstream) or a dedicated template handling layer.
5. **`<input>` in `option` context (1 failure)** — smallest bucket;
   candidate for the same sink-level fix as (3).
6. **Error-code conformance** — not yet gated at all; the corpus'
   `#errors`/`#new-errors` counts are recorded. A later phase should
   map html5ever's error strings to the standard's error codes and
   gate on counts first (code-by-code equality last).

## What the harness does not cover (out of scope for Phase 2)

- Scripted parsing variants (`scripted_*.dat`, `#script-on`).
- Encoding sniffing (inputs are UTF-8 text; byte-stream preprocessing
  is a later phase).
- Serializer conformance (`html/syntax/serializing-html-fragments`) —
  later phase.
