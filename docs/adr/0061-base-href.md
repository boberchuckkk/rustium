# ADR-0061: `<base href>` retargets relative resolution

Date: 2026-12-15
Status: Accepted

## Context

Relative references were always resolved against the final document
URL. Pages that declare `<base href>` (common for SPA shells, docs
sites and CDN-hosted assets) then fetched subresources from the wrong
origin/path and navigated anchors incorrectly. `docs/limitations.md`
listed `<base href>` as absent.

## Decision

1. **Extraction in `rustium-shell`** (`document_base_url`, next to
   `document_csp`): the first `<base>` element with an `href`
   attribute in tree order wins; later `<base>` elements are ignored.
   The href resolves against the final document URL (fetched
   documents) or must be absolute (HTML-string documents). An
   unparseable first href falls back to the document URL. This is the
   HTML standard's document-base-URL subset; the `target` attribute
   and frozen-base timing nuances are out of scope.
2. **Consumers get the effective base.** `Loader::new` receives the
   effective base instead of the document URL, so subresource
   resolution (stylesheets, classic scripts, images) and script
   `fetch()` relative resolution follow `<base>`. Policy is unchanged:
   the loader's fetch policy and CSP still gate every fetch, so a
   cross-origin `<base>` cannot bypass third-party/CSP checks.
3. **`rustium-webapi` gains a separate base.** `DomState` carries
   `document_base_url` beside `document_url`, set via
   `ScriptRuntime::set_document_base_url`. Anchor default actions
   and `location` assignment resolve against the base (falling back
   to the document URL), while the `location.href` getter still
   reports the document URL, per spec.

## Alternatives considered

- **Resolve `<base>` lazily at each call site:** rejected — three
  consumers would duplicate first-wins/fallback logic and drift.
- **Store the base only in the loader:** rejected — anchor and
  `location` navigation live in `rustium-webapi` and would keep
  resolving against the document URL, half-fixing the feature.
- **Replace `document_url` with the base:** rejected — `location.href`
  must report the document URL.

## Consequences

- Pages with `<base>` now load subresources and navigate relative
  references from the declared base; pages without one are unchanged
  (fallback is the document URL).
- Covered by unit tests (`document_base_url` first-wins/fallback in
  `rustium-shell`, base resolution in `rustium-webapi`) and loopback
  integration tests (`base_href_retargets_subresource_resolution`,
  `base_href_retargets_anchor_navigation`).
- Still absent: `<base target>`, dynamic base changes after script
  mutation of the DOM (the base is computed once at session build),
  and `<base>` in HTML-string sessions with a relative href (no
  fallback URL exists to resolve against).
