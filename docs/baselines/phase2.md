# Phase 2 CPU baseline (fragment parsing, mutation re-parse)

Date: 2026-11-15 · Rustium 0.2.0 · `cargo bench -p rustium-bench --bench cpu`
(release profile)

Hardware context: development machine of the project author, Windows,
x86-64 (same machine as the Phase 1 baseline). Absolute numbers are
order-of-magnitude references for future regression comparison only —
cross-machine comparison is not valid.

New Phase 2 groups (short criterion configuration: sample size 20,
warm-up 1 s, measurement 3 s):

| Group                                              | Median        |
|----------------------------------------------------|---------------|
| `cpu/parse_fragment/html_div`                      | ~3.86 µs      |
| `cpu/parse_fragment/svg_g`                         | ~3.67 µs      |
| `cpu/parse_fragment/mathml_mrow`                   | ~3.32 µs      |
| `cpu/mutation_set_text_content/reparse_100_blocks` | ~306 µs       |
| `cpu/mutation_replace_child/reparse_100_blocks`    | ~308 µs       |

What these measure:

- `parse_fragment/*` — the Phase 2 fragment API (the `innerHTML`
  algorithm via `rustium_html::parse_fragment`) over HTML, SVG and
  MathML contexts with small representative inputs.
- `mutation_*` — the Phase 2 DOM mutation API (`set_text_content`,
  `replace_child`) **plus one full document re-parse** of the 100-block
  corpus. The engine has no incremental parser yet, so "mutate then
  re-render" would today mean a from-scratch parse; these numbers are
  the baseline a future incremental parser has to beat.

Honest scope statement: these are **not** incremental-parsing numbers.
The mutation routines mutate the DOM directly and correctly; the
re-parse in the routine is the current (Phase 2) cost of reflecting a
mutation in a freshly built tree, recorded so the incremental parser
has a measured starting point.

Observations (measured, not assumed):

- Fragment parsing of small snippets is on the order of 3–4 µs per
  call, i.e. roughly 75× cheaper than a full 100-block document parse
  (~290 µs, Phase 1 baseline), consistent with the smaller input.
- The re-parse after a mutation (~306 µs) matches the plain document
  parse cost (~290 µs) within measurement noise — as expected, since
  the routine's cost is dominated by the re-parse, not by the mutation.
