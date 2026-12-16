# ADR-0064: Web Storage and read-only `history` surface

Date: 2026-12-16
Status: Accepted

## Context

`localStorage`, `sessionStorage` and the `history` object were absent.
Every site that touches either one threw a `ReferenceError` during
early script execution, which is a common cause of dead interactive
pages (theme prefs, auth banners, cart hints, analytics guards). A
browser that cannot survive those three lines cannot open a wide set
of real pages.

## Decision

1. **Storage lives in `DomState`** (`rustium-webapi`), as two
   insertion-ordered `Vec<(String, String)>` areas selected by the
   new public `StorageKind` enum. Scripts reach it through a single
   `StorageBridge` whose target id selects the area (0 = local,
   1 = session); the bridge is exposed as `localStorage`,
   `sessionStorage` and on `window` by a small shim.
2. **Spec-shaped surface:** `getItem`, `setItem`, `removeItem`,
   `clear`, `key(index)`, live `length`; `key()` iterates in
   insertion order and out-of-range/negative indices return `null`.
   Missing keys return `null`. Writes replace existing values without
   reordering. A per-area quota of 5 MiB in UTF-16 code units of
   key+value fails loudly (`QuotaExceededError: storage quota
   exceeded`) instead of silently dropping data.
3. **Navigation semantics** (in `rustium-shell`): `localStorage` is
   carried into the next document only when the origin is unchanged
   (the entries are installed *before* document scripts run, so the
   first script line sees them); `sessionStorage` is cleared by
   navigation because navigations build a new `DomState`.
4. **`history` is read-only and honest.** `history.length` reports
   navigations counted by the session; `history.state` returns
   `null`. `pushState`/`replaceState`/`back`/`forward`/`go` are
   intentionally **absent**, so calls throw a `TypeError` instead of
   pretending to work. A real history API needs a navigation model
   the engine does not have yet.
5. Storage is **per document session, not persisted to disk.**
   Profile persistence (ADR-0058) covers cookies and browsing
   history only; writing site-controlled storage to disk needs its
   own format/privacy decision.

## Alternatives considered

- **Two separate bridges (one per area):** rejected — the id-multiplexed
  bridge needs one handle and one shape, and keeps the host-side code
  in one place; `rustium-js` gained
  `define_host_object_with_id` for exactly this.
- **Persisting `localStorage` in the profile now:** rejected — it
  silently expands the on-disk attack surface (plain-text,
  site-controlled data) without a documented format; deferred.
- **Implementing `pushState` as URL replacement:** rejected —
  without bfcache/state semantics it produces pages that believe
  navigation succeeded while nothing does, the exact silent-stub
  failure the project forbids.

## Consequences

- Pages using storage for preferences survive their first script
  block; `history.length` reports something truthful.
- `StorageKind` and `DomState::{storage_entry, storage_key_at,
  storage_set, storage_remove, storage_clear, set_history_length}`
  plus `ScriptRuntime::{local_storage_entries,
  restore_local_storage, history_length, set_history_length}` are
  public API; `docs/public-api.md` is updated.
- Covered by unit tests (areas, ordering, replacement, quota,
  `history`) and a loopback integration test asserting
  `local=kept session=null history=2` across a same-origin
  navigation.
- Still absent: persistence, `storage` events, `history.state`
  serialization, file/BLOB storage limits reporting, and
  cross-tab behaviour (no process model exists).