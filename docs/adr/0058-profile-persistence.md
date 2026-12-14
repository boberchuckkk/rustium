# ADR-0058: On-disk profile persistence and fetch body timeout (P7-5)

Date: 2026-12-15
Status: Accepted

## Context

After P7-4 the browser is usable in-session, but everything
evaporates on exit: the cookie jar lives only in memory (the
storage crate is explicitly no-disk by design since ADR-0013),
history exists only in the window's memory, and a slow-drip
response body could stall a fetch forever — the 10s timeout
covered only connection + response headers.

## Decision

1. **Profile ownership moves to the shell; storage stays pure.**
   A new `rustium_shell::Profile` owns the on-disk format in a
   profile directory (`%LOCALAPPDATA%\Rustium` on Windows,
   `$RUSTIUM_PROFILE_DIR` override, `./rustium-profile` fallback).
   `rustium-storage` gains only a read-only `CookieJar::snapshot`
   (and `NavigationHistory` gains `entries`/`index`/`restore`) —
   no file I/O enters the storage crate, preserving its
   in-memory, deterministic contract.
2. **Cookies persist as `Set-Cookie` lines.** Only cookies with an
   expiry are written (session cookies are dropped, matching
   browser restart semantics); loading replays each line through
   `CookieJar::store_response` with a synthesized response, so
   parse/privacy rules are identical to live traffic. History
   persists as an index line plus one URL per line. Writes are
   plain create-dir + write (no atomic rename yet); load failures
   degrade to empty state rather than failing startup.
3. **The window app persists opportunistically:** after every
   successful navigation and once more on exit. The jar loaded at
   startup is the same `Arc<CookieJar>` handed to every
   `load_url_with_jar` call for the window's lifetime.
4. **Fetch timeouts cover the body.** `Fetcher::with_timeout`
   (default 10s) now bounds both the request phase and body
   collection, per phase. Cancellation semantics are unchanged.
5. **HTTP cache persistence is not in this milestone** (the cache
   has no snapshot API and revalidation does not exist yet);
   cookies + history are the profile state that matters first.

## Alternatives considered

- **serde/SQLite profile store:** rejected for now — new
  dependency and schema machinery for two tiny documents; the
  line formats are diffable and debuggable by hand. Revisit if
  the profile grows (cache snapshots, localStorage).
- **Persist session cookies too:** rejected — contradicts the
  session-cookie contract users and sites rely on; dropping them
  is the browser-correct behavior.
- **Total-deadline timeout (connect+body combined):** deferred —
  per-phase bounds match how the existing timeout already behaved
  for headers and are simpler to reason about in tests.

## Consequences

- Restarting the window keeps logins (persistent cookies) and
  back/forward history.
- Profile files are plain text under the user's profile dir;
  no encryption (same posture as every small browser's default
  profile store) — documented in limitations.
- `localStorage`/`sessionStorage` APIs remain absent; sites using
  them for state will not persist across restarts.
