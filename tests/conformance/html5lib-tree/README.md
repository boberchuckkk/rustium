# Conformance corpus: HTML5 tree construction

Provenance: web-platform-tests (`web-platform-tests/wpt`), directory
`html/syntax/parsing/resources/*.dat`, snapshot of upstream commit
`a48210567e0e8c44f267d03bcf971b72f06b640d` (2026-11-13). License:
BSD-3-Clause (see the upstream `LICENSE.md`; reproduced in
`docs/conformance/html5lib-tree.md`).

Excluded from this snapshot:

- `scripted_*.dat` — the tests require script execution before tree
  construction can be compared; Rustium has no script engine yet
  (Phase 5+). They are re-added when scripting lands.
- None of the remaining files is filtered by name; per-test `#script-on`
  sections and unsupported-feature cases are skipped by the harness and
  reported as skipped (see the recorded results document).

The corpus is committed verbatim — test inputs are never edited. Results
are recorded and tracked in `docs/conformance/html5lib-tree.md`.
