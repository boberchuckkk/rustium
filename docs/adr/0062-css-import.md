# ADR-0062: CSS `@import` expansion in the shell loader

Date: 2026-12-15
Status: Accepted

## Context

`@import` was unsupported end to end: the CSS parser's block loop
glued a `;`-terminated `@import` statement into the following rule's
selector text, counted the rule as ignored, and the loader knew
nothing about it. Real stylesheets chain through `@import` (themes,
framework entry points), so those rules silently vanished.

## Decision

1. **The parser records imports.** `rustium_css::parse` handles
   top-level `;`-terminated at-rule statements instead of gluing them
   into the next rule. An unconditional `@import` appearing before
   any other construct except `@charset` is recorded in the new
   `Stylesheet.imports` field (source order). Late imports,
   malformed imports and conditioned imports (media/supports/layer
   tails — unevaluable by this engine) count as ignored rules and
   are not recorded. `@charset` statements are skipped without
   eating the following rule. Block at-rules keep the prior
   skip-and-count behavior.
2. **The loader expands imports.** `expand_stylesheet` in
   `rustium-shell` parses a sheet, then resolves each import against
   the *importing sheet's* URL (document base for inline `<style>`),
   fetches it through the same cookie/CSP/policy path as `<link>`
   sheets, and recurses depth-first. Imported sheets land before the
   importing sheet's own rules, matching cascade order. Failures are
   per-import diagnostics in `load_errors`, like failed `<link>`s.
3. **Safety bounds:** import cycles along the current expansion stack
   are skipped with a diagnostic, and expansion depth is capped at
   16. The same sheet imported twice via different branches is
   fetched (from the loader text cache) and expanded each time, as
   in browsers.

## Alternatives considered

- **Textual preprocessing in the loader (regex/scan for `@import`):**
  rejected — the CSS parser owns the grammar; a scanner would
  misread imports inside strings/comments and reintroduce the
  selector-gluing bug for `@charset`.
- **Record conditioned imports and ignore them at load time:**
  rejected — the parser cannot evaluate media/supports conditions,
  so recording them would only move the silent drop to the loader;
  counting them as ignored at parse keeps one honest counter.
- **No depth cap, cycle-only protection:** rejected — long acyclic
  chains from hostile pages would recurse unboundedly (bounded stack
  depth is a cheap, loud limit).

## Consequences

- Seeping `@charset` fix: sheets starting with `@charset "…";` now
  keep their first rule (previously swallowed). Recorded here because
  it rides along with the statement handling.
- Covered by CSS unit tests (recorded/late/conditioned imports,
  `@charset`) and loopback integration tests (sheet-relative chain,
  cascade order, cycle diagnostic).
- Still absent: conditioned imports (needs media-query evaluation),
  `@import` in HTML-string (no-loader) sessions, `data:` URL imports
  (loader resolution is http(s)-only), and `@layer` ordering.
