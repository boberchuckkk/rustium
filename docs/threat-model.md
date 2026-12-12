# Rustium Threat Model (Phase 8 review)

Date: 2026-11-18 (Phase 0–8 review); refreshed 2026-12-11 for v0.1.0.
Status: living document, reviewed against the released implementation and
the next-milestone audit in `docs/audit/NEXT_MILESTONE_AUDIT.md`. This is
**not** an external security audit and makes no claim of certification.
The residual risks below describe v0.1.0; P0 findings from that audit are
being addressed incrementally and will update this file as they land.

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

- **No preemptive execution budget or wall-clock watchdog:** scripts now
  have a finite cooperative VM budget (ADR-0032), but a blocking host
  callback or native operation outside the VM is not preempted; process
  isolation still does not exist.
- **CSP coverage is partial:** headers are now parsed and intersected
  with meta policies (ADR-0033), but the directive grammar is still a
  small fail-closed subset. Response headers only reach the policy when
  the embedder passes them into `DocumentSecurity`.
- **No process isolation / sandbox:** script shares the process with
  the engine; cross-origin process separation is a later milestone.
  Documents do have distinct origins and partitioned logical storage
  (ADR-0036), but this is not an isolated-world or OS-process boundary.
- **Redirect following is opt-in:** `fetch_with_redirects` re-checks
  policy on every hop (ADR-0034), but code that calls plain `fetch`
  still sees 3xx as a normal response; consumers must choose the
  bounded API.
- **Cancellation is cooperative:** `CancelToken` (ADR-0035) stops
  network waits promptly, but it cannot preempt code blocked inside a
  native/host callback outside the Tokio wait points.
- **Partial CSP/cookie conformance:** directive and attribute sets are
  deliberately small; unsupported syntax fails closed.
- **No third-party resource blocking beyond the implemented fetch/DOM
  paths:** the engine does not load subresources yet, so there is no
  surface for `<img src>`/CSS URL fetches. When those land, they must
  go through the same PEP.
- **Supply chain:** the license/source allow-list is now enforced by a
  blocking CI job. Earlier manual/advisory status is historical and
  recorded in `docs/baselines/phase8.md`.

## 6. Review outcome

The checklist in `docs/baselines/phase8.md` is the audit record. All
implemented boundaries have tests or measured evidence; the one item
that could not be verified locally is recorded explicitly. No
high-severity finding is open from the Phase 8 harness runs.
