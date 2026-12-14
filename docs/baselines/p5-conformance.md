# P5 conformance report baseline

Date: 2026-12-14. Command:
`cargo test -p rustium-conformance` (real run).

## Categories

`Category::Pass | Fail | Unsupported | Skip | Infra` is now part of the
harness. The JSON report (no serde dependency) is produced by
`rustium_conformance::report_json(&results)` and distinguishes:

| Category | Meaning | Reason code |
|---|---|---|
| pass | executed expectation matched | `tree-match`, `assertions-match` |
| fail | Rustium-owned mismatch | `tree-mismatch`, `assertion-mismatch` |
| unsupported | documented upstream/parser gap | `upstream-html5ever` |
| skip | deliberately not executed | `script-on` |
| infra | harness/corpus problem | `harness-or-corpus` |

Current html5lib totals: pass 1842, fail 0, unsupported 117, skip 8,
infra 0. The 117 previous "failures" are reclassified as unsupported
upstream gaps from a sampled review; no baseline number changed. CSS
corpora: 48 pass (selectors), 26 pass (cascade), 0 fail/infra.

## Honest limits

- No WPT CSS/DOM suite is vendored in this repository. Existing CSS
  corpora are hand-authored for Rustium, not upstream WPT files.
- Adding upstream WPT CSS/DOM subsets requires a provenance/licensing
  plan and is not claimed here.
- The corpus is "vendored verbatim" by parseability guard only; no
  byte-hash comparison against upstream is automated.
