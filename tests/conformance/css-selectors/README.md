# Conformance corpus: CSS Selectors

Provenance: **generated corpus**, written for Rustium (not vendored
from any external suite). Every case's expected match set was computed
by hand from the CSS Selectors Level 3/4 semantics implemented in
`rustium-css`/`rustium-style`. Tests are committed verbatim once
written; results are recorded in `docs/conformance/css.md` and gated by
`tests/css_selectors.rs` (baseline in
`tests/conformance/src/baseline.rs`).

## Format

`.dat` files, sections introduced by `#name` lines at column 0:

```
#description <optional free-form description, may span lines>
#html
<div id="a"><p id="b">…</p></div>
#selector
div#a > p
#matches
b
```

- A new case starts at `#html`.
- `#html` is the markup, parsed with `rustium_html::parse_document`.
- `#selector` is one selector line; it may repeat, and the case matches
  if **any** of the listed selectors matches (selector-list semantics).
- `#matches` is the expected set of matched elements as
  whitespace-separated `id` attribute values (order-insensitive; may
  span lines).
- Only elements carrying an `id` attribute are asserted, so the
  synthesized `html`/`head`/`body` wrappers stay out of the
  expectations unless a case gives them ids explicitly (used by the
  `:root` cases).

A case fails when the matched id set differs from `#matches`, or when
the corpus itself is malformed (an unparseable selector or an
unparseable `.dat` file fails loudly as an infrastructure error).
