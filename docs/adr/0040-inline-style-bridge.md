# ADR-0040: Inline style bridge

Date: 2026-12-13
Status: Accepted

## Context

Scripts could not read or write element styles. The style stage already
had a single cascade, but no way to see declarations produced by a
script.

## Decision

1. `rustium-css::parse_declarations` parses an inline `style` attribute
   with the same fail-soft value subset as stylesheets.
2. `rustium-style::recalc` applies inline declarations after the
   stylesheet cascade. Inline normal declarations therefore win over
   normal author rules; `!important` follows the existing rank rules.
3. `rustium-webapi` exposes `element.style` as a host object with a
   reviewed set of camelCase properties (`color`, `backgroundColor`,
   `fontSize`, `width`, `height`, `margin`, `padding`, `borderWidth`,
   `borderColor`, `boxSizing`, `display`, `gap`) plus
   `getPropertyValue`, `setProperty` and `removeProperty`.
4. The `style` attribute is the single source of truth. Unsupported
   properties or values are ignored by the parser and report the empty
   string to scripts; they never fake success.
5. No raw CSS text from script is evaluated as a stylesheet rule.

## Alternatives considered

- A separate inline-style store: rejected because it would need
  synchronization with the style stage and duplicate the cascade.
- A generic `cssText` setter: rejected as a broader injection surface
  than the reviewed property subset.

## Consequences

- Tests verify getter/setter round-trips, `setProperty`/
  `removeProperty`, and that an inline `background-color` written by a
  script reaches the display list.
- `docs/css.md` records inline style in the value pipeline.
