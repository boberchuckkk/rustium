# ADR-0033: CSP response headers and document security context

Date: 2026-12-11
Status: Accepted

## Context

The v0.1.0 audit found that `CspPolicy` could only be built from
`<meta http-equiv="Content-Security-Policy">`. `rustium_network::Response`
exposes response headers, but the shell never passed them to the policy
PEPs, so `Content-Security-Policy: script-src 'none'` on an HTTP response
did not block inline scripts. The document origin was also hard-coded to
`http://localhost` in the shell.

## Decision

1. `rustium-security::CspPolicy` gains `from_headers()` and `intersect()`.
   Multiple CSP headers, and headers combined with a meta policy, are
   intersected: a source is kept only when every policy that mentions
   the directive allows it. When only one policy mentions a directive,
   that list applies. Empty lists and unknown expressions fail closed.
   The intersection is conservative (it compares source expressions, not
   origin-set subsumption) and this is documented in code.
2. `rustium-shell` owns `DocumentSecurity`: the navigation origin, the
   combined CSP and a third-party blocking flag. It converts this into
   the `DomPolicy` consumed by `rustium-webapi` and into an image
   resolver. No policy logic is duplicated in the shell.
3. Existing entry points (`render_page_with_scripts`,
   `render_page_with_images`, `PageSession::new`) keep their signatures
   and remain thin wrappers over new `*_with_security` variants. Callers
   that fetch documents supply `Response::headers` through
   `with_response_headers` and the navigation origin through
   `with_origin`.
4. The diagnostic local-file path still uses the opaque
   `http://localhost` origin, now defined in one place
   (`DocumentSecurity::local_file`).

## Alternatives considered

- Parse headers inside `rustium-network`: rejected, because that crate
  owns transport, not document policy, and would need to know about
  DOM/script PEPs.
- Replace the meta policy with the header policy: rejected, because both
  apply to a document; dropping either would widen access.
- Change the existing entry points to require a security argument:
  rejected as a breaking API change without need; additive variants are
  sufficient.

## Consequences

- Header CSP is enforced at the inline-script boundary, URL-bearing
  attribute writes and image resolution through the existing PEPs.
- `FetchPolicy` still needs the caller to pass the CSP when constructing
  a `Fetcher`; future navigation work will wire that explicitly.
- Tests cover header-only blocking, header/meta intersection and
  secure inheritance of directives that appear in only one policy.
- No new dependency and no `unsafe`; crate boundaries are unchanged.
