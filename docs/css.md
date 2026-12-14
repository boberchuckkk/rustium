# CSS properties: cascade and value resolution in Rustium

Status: v0.1.0 subset (Phase 1–4 baseline, extended through Phase 9 and
ADR-0031). This document is the per-property record of how
Rustium resolves values — what is inherited, what the initial value is,
and how computed and used values relate. It corresponds to the
implemented property set (Phase 1 subset, extended in Phases 3–4); every
extension updates this table.

## Value pipeline

For each element, `rustium-style::recalc` runs:

1. **Cascade** — all declarations from the user-agent and author
   origins that match the element, sorted per CSS Cascading Level 4:
   origin + importance rank (important UA > important author > normal
   author > normal UA), then specificity, then source order. One
   winner per property.
2. **Computed value** — the winner if any, otherwise the inherited
   value from the nearest element ancestor (for inherited properties),
   otherwise the initial value.
3. **Used value** — for the implemented properties, the used value
   equals the computed value (documented per property below; they
   diverge first when lengths gain relative units such as `em`/`%`).

Inline declarations from a `style` attribute are parsed by
`rustium_css::parse_declarations` with the same fail-soft subset and are
applied after the stylesheet cascade (ADR-0040). `element.style` in
scripts writes that attribute; unsupported properties are ignored and
read back as an empty string.

The root element inherits from the initial style, not from nothing:
`ComputedStyle::initial()` is the "no parent" state.

## Property table

| Property | Inherits | Initial | Computed/used | Notes |
|----------|----------|---------|---------------|-------|
| `color` | yes | opaque black (`#000`) | computed = used | Shorthand/functional color syntax is a later color phase; hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`) and the fixed named-color table only. |
| `background-color` | no | transparent | computed = used | Painting surfaces and gradients are later phases. |
| `font-size` | yes | 16 px | computed = used | Absolute `px` and bare `0` only; relative units (`em`, `%`, keywords) arrive with text/layout phases — they are the first computed/used divergence candidates. |
| `margin` | no | 0 all sides | computed = used | Shorthand resolves at parse time to per-side values (1–4-value syntax); `px`, `%`, `em`, `rem` resolve in the style stage (ADR-0041). |
| `padding` | no | 0 all sides | computed = used | Same shorthand handling as `margin`. |
| `display` | no | block | computed = used | `block`, `inline`, `inline-block` (maps to inline — a documented simplification), `flex` (ADR-0015) and `grid` (ADR-0016) are implemented; other values are rejected at parse time. Inline boxes participate in inline layout (Phase 4): inline backgrounds/paddings/margins are ignored and a block child inside inline forces a block break (see `docs/text.md`). |
| `flex-direction` | no | row | computed = used | `row`, `column` only; `*-reverse` falls back to the initial value (documented). Applies to `display: flex` containers. |
| `flex-grow`, `flex-shrink`, `flex-basis`, `flex-wrap` | no | 0, 1, auto, nowrap | computed = used | Row containers distribute free space and wrap greedily (ADR-0042). Column wrap is not implemented. |
| `justify-content` | no | flex-start | computed = used | `flex-start`, `center`, `flex-end`, `space-between` on the main axis; other values fall back to the initial value. No effect in column containers yet (auto height means no free main space). |
| `align-items` | no | stretch | computed = used | `stretch`, `flex-start`, `center`, `flex-end` on the cross axis; `stretch` stretches item background rectangles only (text stays at its natural position — documented limitation). |
| `grid-template-columns` | no | 1 column | computed = used | Phase 9 subset (ADR-0016): `repeat(N, 1fr)` and N × `1fr` become N equal columns; any other track syntax falls back to one column. |
| `grid-column`, `grid-row` | no | span 1 | computed = used | `span N` only; spans clamp to the column count. Named lines remain unsupported (ADR-0044). |
| `grid-template-areas`, `grid-area`, `grid-auto-flow` | no | none, none, row | computed = used | Rectangular named areas place items; `row dense` backfills earlier holes (ADR-0044). |
| `width`, `height` | no | auto | computed = used | `px`, `%`, `em`, `rem`; auto fills available width / uses content height. Percentages use the shell-supplied containing block (ADR-0041). |
| `min-width`, `max-width`, `min-height`, `max-height` | no | none | computed = used | Same unit set; applied as clamps in layout (ADR-0041). |
| `overflow` | no | visible | computed = used | `hidden` clips during layout; `auto`/`scroll` create backend-neutral scroll containers with clamped offsets and hit testing (ADR-0048). Scrollbars are not drawn. |
| `position`, `top`, `right`, `bottom`, `left` | no | static, 0 | computed = used | `relative` shifts paint without changing flow; `absolute` uses the nearest positioned ancestor's padding box, resolved insets and document-order paint pass (ADR-0047). `fixed`/`sticky` fail soft to static. |
| `margin: auto`, `margin-*: auto` | no | 0 | computed = used | Auto margins center absolutely positioned boxes with both insets and a definite size; mixed auto/length shorthands are ignored (ADR-0047). |
| `border-width`, `border-color` | no | 0 / transparent | computed = used | Phase v0.1.0: uniform px width and one color; affects geometry and paints a border rectangle behind the background. No per-side widths or `border` shorthand. |
| `box-sizing` | no | content-box | computed = used | `content-box` / `border-box` only; declared width/height interpretation per ADR-0031. |
| `gap` | no | 0 | computed = used | A single length (two-value syntax uses the first token) with `px`/`%`/`em`/`rem`, applied between flex/grid items. `column-gap`/`row-gap` longhands remain unsupported. |

## Cascade semantics actually implemented

- **Origins:** user-agent (from the built-in stylesheet) and author.
  The user origin does not exist yet.
- **Sort:** (origin+importance rank, specificity, source order),
  highest wins; ties in all three go to the later declaration.
- **Specificity:** per Selectors Level 3/4 — id selectors count at the
  id level; class, attribute and pseudo-class selectors (including
  `:not()`'s most specific argument) at the class level; tag names at
  the tag level; `*` adds nothing; sums over the complex selector.
- **`!important`:** parsed per CSS (`!important`, case-insensitive,
  optional whitespace); important UA declarations outrank important
  author declarations.
- **Invalid declarations/rules** are skipped and counted
  (`Stylesheet::ignored_rules`, `Stylesheet::ignored_declarations`),
  never fatal.

## Selector matching implemented

- Compounds: tag, `.class`, `#id`, `*`, `[attr]` with all seven
  matchers (`=`, `~=`, `|=`, `^=`, `$=`, `*=`), pseudo-classes as data.
- Combinators: descendant, `>` (child), `+` (next sibling), `~`
  (subsequent sibling); whitespace-flexible parsing.
- Pseudo-classes: `:first-child`, `:last-child`, `:root`, `:empty`,
  `:not(<compound list>)`.
- Selector lists split on top-level commas only (`:not(a, b)` stays
  one selector).

## Conformance data

Recorded results for the CSS corpora (generated, hand-computed
expectations): `docs/conformance/css.md`. Regression gates:
`cargo test -p rustium-conformance`.
