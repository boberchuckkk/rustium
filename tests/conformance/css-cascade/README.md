# Conformance corpus: CSS cascade and computed values

Provenance: **generated corpus**, written for Rustium (not vendored
from any external suite). Every expected value was computed by hand
from the cascade, inheritance and initial-value rules implemented in
`rustium-style` (see `docs/css.md` for the per-property table).
Tests are committed verbatim once written; results are recorded in
`docs/conformance/css.md` and gated by `tests/css_cascade.rs` (baseline
in `tests/conformance/src/baseline.rs`).

## Format

`.dat` files, sections introduced by `#name` lines at column 0:

```
#description <optional free-form description, may span lines>
#html
<body id="b"><p id="p">x</p></body>
#css
p { color: red; }
#styles
p: color=#ff0000ff
b: margin-top=8
```

- A new case starts at `#html`.
- `#html` is the markup, parsed with `rustium_html::parse_document`.
- `#css` is the author stylesheet text (may be empty; the user-agent
  stylesheet always participates).
- `#styles` holds one assertion per line:
  `element-id: property=value`. Supported properties: `color`,
  `background-color` (`#rrggbbaa` or a named color, parsed with
  `rustium_css::parse_color`), `font-size`, `margin-top`/`-right`/
  `-bottom`/`-left`, `padding-top`/`-right`/`-bottom`/`-left`
  (CSS-pixel lengths, parsed with `rustium_css::parse_length`), and
  `display` (`block`/`none`).

The full pipeline runs per case: UA + author cascade (origin rank,
specificity, source order, `!important`), inheritance from the parent
element, initial values. An assertion fails when the computed value
differs; a malformed corpus line fails loudly as an infrastructure
error.

## Known UA defaults worth remembering when reading expectations

- `body { margin: 8px; }` and `head, title, style, script, meta, link
  { display: none; }` from the user-agent stylesheet.
- Initial values: `color` opaque black, `background-color` transparent,
  `font-size` 16, margins/paddings 0, `display` block.
- `color` and `font-size` inherit; the other implemented properties do
  not.
