# ADR-0063: Media query subset for stylesheet gating

Date: 2026-12-15
Status: Accepted

## Context

Stylesheet loading ignored all media conditions: `<link media>` and
`<style media>` attributes were not consulted, conditioned `@import`s
were dropped at parse time (ADR-0062), and `@media` blocks were
skipped whole like every other block at-rule. Responsive/print-gated
rules — the common way real sites ship CSS — never applied.

## Decision

1. **The parser tags, never evaluates.** `@media` blocks parse their
   inner rules recursively; each rule gains the enclosing condition
   strings in the new `Rule.media` list (outermost first, so nested
   `@media` ANDs lists while commas inside a list OR). Media-
   conditioned `@import`s are now recorded in `Stylesheet.imports`
   with their normalized condition tail (`Import.media`);
   supports/layer tails remain unrecorded. `@import` inside `@media`
   is invalid and counted ignored.
2. **The evaluator lives in `rustium-css`:** `media_matches(list,
   medium, width, height)`. Subset: comma OR lists, `only`/`not`,
   types `all`/`screen`/`print` (unknown types never match),
   features `width`/`height` with `min-`/`max-` in px or em/rem at
   the initial 16px, bare `(width)`/`(height)`, and `orientation`.
   Unknown features, range syntax `(width >= …)` and malformed
   queries never match; `not` does not rescue them. Empty list
   matches everything.
3. **The shell owns the environment** (screen medium at the session
   viewport) and applies conditions at sheet assembly:
   `filter_media_rules` drops non-matching `@media` rules in both
   loader and string-session paths; the loader additionally skips
   fetching `<link>`s, `<style>`s and `@import`s whose media
   condition does not match (privacy-consistent: no fetch).
   `rustium-style` stays media-agnostic and ignores `Rule.media`.

## Alternatives considered

- **Evaluate in `rustium-style` via `ResolveContext`:** rejected —
  containing-block size is not the viewport, and test/default
  contexts would need invented media environments.
- **Evaluate at parse time with a viewport parameter:** rejected —
  `rustium-css` is env-free and reused by layout tests/benches;
  tagging at parse and filtering at assembly keeps one evaluator.
- **Full MQ4 grammar (range syntax, custom media, `scripting`,
  resolution/color features):** deferred — the subset covers the
  responsive width gating that dominates real stylesheets; unknown
  syntax fails closed (never matches) rather than matching wrongly.

## Consequences

- `@media` width/orientation gating, `media=` attributes and
  media-conditioned `@import` now work in navigation sessions and
  string sessions alike (attribute gating only where a loader
  exists; string-session `<style media>` attributes are not gated,
  only their `@media` rules are).
- Covered by evaluator/parser unit tests in `rustium-css` and
  loopback integration tests (`media_block_rules_apply_by_viewport`,
  `print_stylesheet_link_is_not_applied_or_fetched`,
  `conditioned_imports_respect_medium`).
- Still absent: range-syntax features, `supports()`/layer import
  conditions, print-medium rendering (no print path exists),
  `@media` inside `@supports`, and container queries.
