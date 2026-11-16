# ADR-0008: Keep the in-crate CSS parser for Phase 3; defer the `cssparser` decision

Date: 2026-11-16
Status: Accepted

## Context

ADR-0004 established an evaluation pattern for adopting external
libraries over in-crate implementations. `docs/dependencies.md` listed
`cssparser` (same markup5ever ecosystem as `html5ever`) for evaluation
in Phase 3, "when the property set grows".

Phase 3 extended `rustium-css` from a compound-selector subset to the
implemented Selectors Level 3/4 core (complex selectors, attribute
selectors, pseudo-classes as data, `!important`, full specificity) plus
the Phase 1 value grammar. The value grammar remains deliberately
small: hex/named colors, `px` lengths, 1–4-value box shorthands, and
two `display` keywords.

## Decision

Phase 3 stays with the in-crate parser. The `cssparser` evaluation is
**deferred, not rejected**: it is re-opened when the value grammar
grows beyond token-level parsing of the current property set —
concretely, when a phase adds `em`/`%`/relative units, keyword-plus-
value function syntax (e.g. `rgb()`, `calc()`), or property values that
need full CSS tokenization (strings with escapes, unicode ranges). The
trigger is recorded in `docs/dependencies.md`.

Rationale for deferral rather than adoption now:

- The selector model is Rustium-specific data (`CompoundSelector`,
  `Combinator`, `PseudoClass`) consumed directly by `rustium-style`;
  `cssparser`'s value is tokenization/parsing primitives, and its
  selector support is not aligned with owning that model.
- The current value grammar parses in a few dozen lines and is fully
  covered by unit tests and the generated conformance corpus
  (`tests/conformance/css-cascade`), so the correctness risk of
  deferral is low and measured, not assumed.
- Every added dependency must re-pass the licensing/build review
  (ADR-0006); deferring keeps the Phase 3 dependency surface unchanged.

## Alternatives considered

- **Adopt `cssparser` in Phase 3** — rejected for now: it would buy
  robustness the current grammar does not need yet, at the cost of
  adapting the typed-value layer to its token streams and adding a
  dependency that the small property set does not exercise.
- **Commit to never adopting `cssparser`** — rejected: CSS tokenization
  is famously subtle (escapes, comments in strings, unicode). If the
  grammar grows, reimplementing full CSS tokenization in-crate would
  recreate a years-long correctness burden of the kind ADR-0004 was
  written to avoid for HTML.

## Consequences

- `rustium-css` keeps owning syntax: stylesheet, selector and value
  parsing remain in-crate and tested.
- The re-evaluation trigger is explicit (value-grammar growth); when
  hit, the evaluation follows ADR-0004's gate (maintenance, license,
  platform, integration).
- The in-crate parser's known simplifications (documented in
  `rustium-css`: no escapes in quoted strings, no nested `:not()`
  compounds, `@`-rules skipped wholesale) become re-review items at
  that point.
