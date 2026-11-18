# Rustium Threat Model (Phase 8 review)

Date: 2026-11-18. Status: reviewed against the Phase 0–8 implementation
by the engineering work on this repository. This is **not** an external
security audit and makes no claim of certification.

## 1. Assets

- **User data in this session:** document content, DOM state, cookies
  and cached responses currently held in memory.
- **Process integrity:** the engine must not be compromised by hostile
  input (HTML, CSS, JavaScript, HTTP responses).
- **Privacy invariants:** no telemetry, no hidden/unnecessary network
  requests, no persistent identifiers without an explicit feature.

## 2. Actors and entry points

| Actor / input           | Entry point                                   | Trusted? |
|-------------------------|-----------------------------------------------|----------|
| Local HTML file         | `render`/`script`/`window` CLI commands       | No |
| Inline JavaScript       | `rustium-webapi` host bridge                  | No |
| HTTP response (loopback in tests) | `rustium-network::Fetcher`        | No |
| Cookie/Set-Cookie data  | `rustium-storage::CookieJar`                  | No |
| CSS text                | `rustium-css::parse` via shell                | No |

All inputs above are untrusted: malformed data must fail loudly or be
recovered from with an explicit reported error, never cause UB or a
silent wrong result.

## 3. Trust boundaries and enforcement points

1. **HTML → DOM** (`rustium-html`): html5ever owns tokenization/tree
   construction; Rustium owns the sink and reports parse errors.
   Fuzzed with 12,000 inputs (Phase 8 baseline).
2. **Script → host** (`rustium-js`): engine-neutral `Value`/`JsError`;
   no engine type escapes. Zero `unsafe`; safe native-function
   constructors only. Exceptions become `Result`.
3. **Script → DOM** (`rustium-webapi`): opaque node ids, host bridge;
   CSP checks inline execution and URL-bearing attribute writes.
4. **Fetch → network** (`rustium-network` → `rustium_security`):
   `FetchPolicy` (origin + CSP `connect-src`) checked before any
   socket/DNS operation. Verified with loopback request counters.
5. **Response → storage** (`rustium-storage`): in-memory cache with
   explicit `max-age`/`no-store`; cookie jar with exact-host scoping,
   no third-party sends, `Secure`/`HttpOnly` filtering.
6. **Display list → paint** (`rustium-renderer`): software and GPU
   paths are byte-identical (Phase 5 gate); hostile content can only
   influence pixels through validated geometry.

## 4. Mitigations in place

- Shared `Origin` type and parser used by fetch, DOM and script policy.
- Fail-closed CSP subset (`'none'`, `'self'`, `*`, schemes, explicit
  origins); unknown expressions never match.
- TLS via rustls with the OS trust store; no bundled root list, no root
  download; HTTP/2 negotiated by ALPN but not end-to-end tested.
- Workspace-wide `unsafe_code = "forbid"`; dependency licenses and
  sources governed by `deny.toml` and `docs/dependencies.md`.
- Deterministic fuzz harnesses for parser and Rustium-owned network
  parsers with fixed seeds, re-runnable on stable Rust.

## 5. Residual risks (not mitigated in Phase 8)

- **No execution budget for scripts:** an infinite loop hangs one page.
- **No CSP response-header support:** only `<meta http-equiv>` is read;
  HTTP headers are not wired into the document policy yet.
- **No process isolation / sandbox:** script shares the process with
  the engine; cross-origin process separation is a later milestone.
- **Partial CSP/cookie conformance:** directive and attribute sets are
  deliberately small; unsupported syntax fails closed.
- **No third-party resource blocking beyond the implemented fetch/DOM
  paths:** the engine does not load subresources yet, so there is no
  surface for `<img src>`/CSS URL fetches. When those land, they must
  go through the same PEP.
- **`cargo-deny` not installed locally:** the license/source audit is
  manual for this phase and CI remains advisory (see phase8 baseline).

## 6. Review outcome

The checklist in `docs/baselines/phase8.md` is the audit record. All
implemented boundaries have tests or measured evidence; the one item
that could not be verified locally is recorded explicitly. No
high-severity finding is open from the Phase 8 harness runs.
