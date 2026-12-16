# ADR-0065: `pushState`/`replaceState`, storage persistence, DOM breadth

Date: 2026-12-16
Status: Accepted

## Context

ADR-0064 left three gaps that real pages hit immediately:
`history.pushState`/`replaceState` threw (single-page apps call them on
every route change), `localStorage` died with the tab (preferences and
sessions did not survive a restart), and several trivial DOM entry
points were missing (`document.documentElement`, `getElementsByClassName`,
`getElementsByTagName`, `Element.closest`).

## Decision

1. **`pushState`/`replaceState` update the URL without navigating.**
   The document bridge resolves the URL against the document base and
   records it in `pending_history_push`; `location.href` reflects the
   new URL immediately, and the shell applies it to the reported URL
   during its navigation-processing step (so script-visible URL and the
   window's address/title stay consistent). The `state` argument is
   accepted and dropped: the engine has no structured-clone store, and
   `history.state` honestly returns `null`.
   `back`/`forward`/`go` remain absent — they need a back-forward
   cache — so calls throw a `TypeError` instead of silently doing
   nothing.
2. **`localStorage` persists per origin.** `Profile` gains a
   `storage.txt` (one line per origin: percent-encoded origin, a
   space, then `key=value` pairs separated by `;`, every key/value
   percent-encoded so site-controlled separators/newlines cannot
   corrupt the file). `Profile::load_storage`/`save_storage` keep other
   origins' lines intact; clearing an origin removes its line.
   `PageSession::load_url_with_storage` seeds the document's
   `localStorage` **before scripts run** through a host callback, and
   `PageSession::local_storage_entries` exposes the current entries
   for saving. `sessionStorage` is still never persisted.
3. **DOM breadth:** `document.documentElement`, `document.head`,
   `document.body` become live *properties* (they were methods, which
   broke the common `document.body.textContent` idiom);
   `getElementsByClassName` (all whitespace-separated classes must
   match) and `getElementsByTagName` (with `*`) return static
   `NodeList` snapshots in document order; `Element.closest(selector)`
   walks ancestors with the engine's selector matcher.
   `dataset` is **not** implemented: Boa 0.22 has no `Proxy`, so a
   `dataset` object could not reflect attributes dynamically; a static
   stub would lie, so the property stays absent.

## Alternatives considered

- **`pushState` triggering a real navigation:** rejected — it would
  re-fetch the document and break SPA behaviour, which is the exact
  use case.
- **Persisting storage inside `DomState`/`rustium-storage`:** rejected
  for now — the shell owns the profile format (ADR-0058 precedent),
  and adding disk I/O to the engine's DOM state widens its surface.
- **Faking `history.state` with JSON:** rejected — without
  structured-clone semantics and a navigation model it would report
  data that no navigation ever restores.

## Consequences

- SPA route changes no longer throw; `location.href` follows
  `pushState` without a fetch.
- Preferences survive restart; storage is plain text per origin in the
  profile directory (documented like cookies/history in
  ADR-0058), still unencrypted.
- `document.body` semantics changed from method to property (a
  compatibility note is in `CHANGELOG.md`); existing code that called
  `document.body()` was already non-standard.
- Covered by unit tests (`push_state_records_url_without_navigation`,
  `document_element_collections_and_closest`,
  `storage_persists_per_origin_without_crossing`) and loopback
  integration test `push_state_updates_url_without_navigation`.
- Still absent: `history.state` storage, `back`/`forward`/`go`,
  module scripts (Boa's module loader is async and not wired; see
  `docs/limitations.md`), `dataset`, and non-PNG images.