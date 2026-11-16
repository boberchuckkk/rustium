# CSS conformance: the selectors and cascade corpora

Status: Phase 3 exit criterion, recorded 2026-11-16, Rustium 0.2.0.

## Summary

Two generated corpora in `tests/conformance` (package
`rustium-conformance`), format documented in the README next to each
directory:

| Corpus | Directory | Files | Cases | Pass | Fail |
|--------|-----------|------:|------:|-----:|-----:|
| Selectors (compounds, combinators, attributes, pseudo-classes) | `css-selectors/` | 3 | 48 | 48 | 0 |
| Cascade (origins, specificity, order, `!important`, inheritance, initial values) | `css-cascade/` | 2 | 26 | 26 | 0 |

Per-file:

```
attribute.dat     pass 18 fail  0
compound.dat      pass 17 fail  0
pseudo.dat        pass 13 fail  0
basic.dat         pass 14 fail  0
inheritance.dat   pass 12 fail  0
```

These are hand-computed expectations, not a vendored upstream suite:
every case was derived by hand from the Selectors Level 3/4 and CSS
Cascading Level 4 semantics the engine implements. A failing case is
therefore an implementation bug (or an expectation bug — both must be
fixed, never papered over by lowering the baseline).

## Provenance

- **Generated**, written for Rustium; no external test corpus was
  vendored for Phase 3, so no third-party license applies to these
  files.
- Case design mirrors the shape of the WPT selectors/cascade suites
  (one expectation per semantic rule) without copying their files.

## Gate

`cargo test -p rustium-conformance` runs two gates
(`tests/css_selectors.rs`, `tests/css_cascade.rs`), wired into the
workspace `cargo test --workspace` and thus CI:

1. Every file must pass at least its recorded baseline
   (`tests/conformance/src/baseline.rs`: `css_selectors()`,
   `css_cascade()`); regressions fail CI.
2. Corpus files must stay machine-readable (`unparseable` failures
   fail CI).

## Scope notes (honest limits)

- The corpora cover the implemented property set (see `docs/css.md`)
  and the implemented selector subset; unsupported features (functional
  pseudo-classes beyond `:not()`, pseudo-elements, other `display`
  values) parse as invalid and are not exercised by these cases.
- `!important` interplay is covered for the author origin and against
  the built-in UA stylesheet; the user origin does not exist yet.
- The html5lib tree-construction corpus (Phase 2) is recorded
  separately in `docs/conformance/html5lib-tree.md`.
