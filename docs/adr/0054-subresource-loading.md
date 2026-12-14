# ADR-0054: Automatic subresource loading in navigation sessions (P7-1)

Date: 2026-12-15
Status: Accepted

## Context

After P7-0 a session can load a document over HTTP(S), but the page
itself is still inert: `<link rel=stylesheet>` is silently ignored,
`<script src>` aborts session construction with `NotImplemented`,
network images are rejected by the only image resolver, cookies are
never stored or sent, and relative references have no base to
resolve against. Real pages do not render correctly under any of
those conditions (MVP audit §3, §8).

## Decision

1. **A shell-side `Loader` owns subresource fetching for navigation
   sessions.** It carries the final document URL (resolution base),
   the document origin, the effective CSP, a `Fetcher` whose policy
   is `top_level = document origin`, `block_third_party = true`,
   CSP attached (`FetchPolicy::with_csp`), an `Arc<CookieJar>`, and
   small in-session text/image caches keyed by absolute URL.
   HTML-string sessions (`PageSession::new*`) have no loader and
   keep the previous behavior exactly (external scripts remain a
   hard error there — there is no base URL or fetcher to load them
   with, and guessing would be worse).
2. **Stylesheets and classic scripts load in document order** at
   session construction (and re-collect on repaint, served from the
   loader's caches). `<link rel=stylesheet href>` is resolved
   against the base, fetched, and parsed like a `<style>` element
   at the same cascade position. `<script src>` is resolved,
   checked against `script-src`, fetched, and executed in document
   order interleaved with inline scripts. `type` values that are
   not a JavaScript MIME type (or `module`) are skipped with a
   diagnostic; `module` executes as classic for now (module system
   is future work, documented). Failed or blocked subresources are
   recorded in `PageSession::load_errors` and skipped — they no
   longer abort the page.
3. **Cookies are wired shell-side**, because `rustium-storage`
   depends on `rustium-network` (the jar cannot live inside the
   fetcher without a cycle): the loader attaches
   `CookieJar::cookies_for(origin, false)` before each fetch and
   stores `Set-Cookie` via `store_response` after each response,
   including the top-level document fetch. The shared profile jar
   is `CookieJar::new(None)` (host/Secure/HttpOnly/expiry rules
   still apply; third-party *fetches* are blocked by the fetcher
   policy). `PageSession::load_url_with_jar` lets an application
   share one jar across navigations; plain `load_url` creates a
   fresh jar per call. Redirect hops still strip headers after
   hop 1 inside the fetcher, so intermediate-hop `Set-Cookie`
   values are lost — documented limitation.
4. **Images load through a loader-backed `ImageResolver`** used by
   session repaints (previously sessions used the empty resolver,
   so images never painted in the windowed path at all).
   `data:image/png;base64,…` keeps working without network;
   http(s) images are resolved against the base, checked against
   `img-src`, fetched and PNG-decoded. Resolution failures land in
   `load_errors` via the layout `ImageError` channel.
5. **CSP PEP placement:** `script-src` and `img-src` are checked in
   the shell before fetching (blocked = not fetched at all);
   stylesheets rely on the fetcher policy's `connect-src`/`default-src`
   check because this engine's CSP parser has no `style-src`
   directive yet (known fail-open gap, see limitations).
   Non-2xx subresource responses are load errors, not parsed
   content. Bodies decode UTF-8 lossy, as with documents.

## Alternatives considered

- **Put the cookie jar inside `Fetcher`:** rejected — `rustium-storage`
  depends on `rustium-network` for `Response`/`CachedResponse`;
  the reverse edge would cycle. Shell-side wiring keeps the crate
  graph acyclic (ADR-0002) at the cost of the hop-1 cookie loss
  noted above.
- **Load subresources inside `rustium-layout`/`rustium-html`:**
  rejected — fetching policy (CSP, cookies, origin) is shell/webapi
  territory (ADR-0014 PEP placement); layout only knows the
  `ImageResolver` trait and stylesheets arrive as data.
- **Keep failing the whole page on a bad subresource:** rejected —
  browsers degrade per-resource; the load_errors channel gives the
  same loudness without losing the page.

## Consequences

- Navigation sessions render styled, scripted, imaged real pages
  over loopback-verified paths; HTML-string sessions are unchanged.
- `PageSession` gains `load_errors()`; shell gains the
  `rustium-storage` and `url` dependencies (both already in the
  workspace lockstep/lock graph — no new third-party crates).
- Known gaps deferred: `<base href>` handling, stylesheet media
  filtering (all `rel=stylesheet` links load), CSS `@import`,
  per-hop cookie storage on redirects, image formats beyond PNG,
  `style-src` directive, module scripts, async/defer ordering.
