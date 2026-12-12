# ADR-0034: Bounded redirect following

Date: 2026-12-11
Status: Accepted

## Context

In v0.1.0 the fetcher performed a single GET and returned 3xx responses
as ordinary responses. `Response::url` documented that redirects were
not implemented, and `Location` was never read. Any future consumer that
followed redirects manually would have bypassed the origin/CSP PEP on
the second hop, because `FetchPolicy` was only checked once.

## Decision

1. `Fetcher::fetch` keeps its single-hop behavior (no breaking change).
   A new `Fetcher::fetch_with_redirects(&Request, RedirectPolicy)`
   follows 3xx responses, with a default limit of 5 hops.
2. Every hop is a fresh request that goes through the same
   `check_url`/`FetchPolicy` PEP before any socket is opened. Redirect
   targets are additionally checked with
   `FetchPolicy::allows_redirect`, which requires the **same origin**
   (scheme, host, port) when third-party blocking is enabled. The looser
   same-site rule is deliberately not used for redirects.
3. `Location` is resolved against the current URL with the `url` crate;
   only `http`/`https` targets are accepted. A missing or invalid
   `Location`, an exceeded hop limit and a policy denial are reported as
   errors; they never become an infinite loop or a silent success.
4. Only the first request carries the caller's headers. Redirected
   requests are sent with no headers, so `Cookie`/`Authorization` cannot
   leak to a new origin. `Response::url` is the final URL.
5. Redirect responses are not cached; only 2xx responses may enter the
   cache. This prevents a cached redirect from skipping per-hop checks.

## Alternatives considered

- Follow redirects by default in `fetch`: rejected as a silent behavior
  change to a public API.
- Trust `Location` as an absolute URL only: rejected because relative
  locations are common in real responses.
- Reuse the same-site rule for redirects: rejected because a port change
  is a different origin and must be blocked when isolating documents.

## Consequences

- `rustium-network` now declares the already-workspace-managed `url`
  dependency directly; no new external crate is introduced.
- Tests cover a happy-path chain, final URL recording, cross-origin/port
  denial before the next socket, a missing `Location`, and a loop capped
  by the hop limit.
- No `unsafe`, no new thread, no change to crate boundaries.
