# ADR-0053: Shell URL loading path (P7-0 navigation glue)

Date: 2026-12-15
Status: Accepted

## Context

`rustium-shell` renders HTML strings but cannot load a URL: it does
not depend on `rustium-network`, `PageSession` has no URL, and the
only fetch entry point is the standalone `Fetcher` used manually by
embedders and the diagnostic CLI's `fetch` subcommand. The Personal
Browser MVP audit (`docs/audit/PERSONAL_BROWSER_MVP_AUDIT.md` §3)
identified this as the first blocker: there is no path from a URL
to a live session, and response CSP headers reach the document only
if an embedder wires them by hand.

## Decision

1. **`PageSession::load_url(url, viewport)`** is the shell's
   navigation entry point. It fetches with
   `Fetcher::fetch_with_redirects` (`RedirectPolicy::default()`, 5
   hops, per-hop policy checks per ADR-0034), then builds the
   session with a real `DocumentSecurity`: the **final** URL's
   origin, and the final response's `Content-Security-Policy`
   headers intersected with the document's meta policy
   (ADR-0033). The session records the final URL
   (`PageSession::url()`); HTML-string constructors record `None`.
2. **Third-party blocking is off for the navigation fetch itself**
   (`FetchPolicy::new(Some(origin), false)`): the top-level document
   and its redirects (including http→https upgrades, which are
   cross-origin by scheme) must load; per-resource PEPs for
   subresources arrive with subresource loading (next milestone)
   and use their own policies. `connect-src` from the *response*
   CSP cannot gate the document fetch itself (it applies to
   subsequent connects), which matches browser behavior.
3. **Failures render an error page, they do not error the API.**
   Invalid URL, policy denial, transport failure and redirect
   failure produce a session over a locally generated error page
   naming the requested URL and the reason (both HTML-escaped).
   The only `Err` left is infrastructure failure inside session
   construction itself (currently: a document whose inline-script
   collection hard-fails, e.g. external `<script src>` — subresource
   loading in the next milestone removes that case for real pages).
4. **Any HTTP status renders its body** (404 pages included);
   status is not surfaced in P7-0. Bodies decode as UTF-8 lossy —
   charset handling (`Content-Type`, `<meta charset>`) is future
   work and is documented as a limitation, not guessed at.
5. **No cookies, cache or subresources yet.** Cookie/cache wiring
   and automatic subresource loading are the next milestone
   (audit P7-1); this ADR deliberately adds only the network
   dependency edge `rustium-shell → rustium-network`.

## Alternatives considered

- **Embedder-side loading only** (shell stays string-in): rejected —
  it is the status quo the audit flagged; every future browser UI
  would reimplement origin/CSP/redirect wiring, inconsistently.
- **Return `Err` on fetch failure instead of an error-page session:**
  rejected for the application path — a browser UI needs a
  renderable session for the error case. Callers that prefer hard
  errors can still use `Fetcher` directly.
- **Attach the HTTP cache now:** deferred — cache semantics
  (`max-age` only) want the subresource milestone's policy review
  first; wiring it here would bake in decisions P7-1 should make.

## Consequences

- `PageSession` gains `url: Option<String>` and `load_url`;
  string constructors remain byte-for-byte compatible.
- CSP response headers now actually reach real navigations.
- Known gap, next milestone: pages with `<script src>` still fail
  session construction loudly; `<link>`/network images still do
  not load; document-relative URL resolution does not exist yet
  (the recorded URL is the base the next milestone resolves
  against).
