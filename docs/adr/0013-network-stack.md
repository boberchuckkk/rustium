# ADR-0013: Network Stack and Fetch/Storage Boundaries

Date: 2026-11-18
Status: Accepted

## Context

Phase 7 adds resource loading. The repository already lists `hyper` +
`rustls` as pipeline-defining candidates in `docs/dependencies.md` and
`SECURITY.md` demands a policy enforcement point at the fetch entry, no
hidden requests, and no `unsafe` in Rustium code.

Verified dependency status (crates.io, 2026-11-18):

| Crate               | Version | License                  | MSRV  |
|---------------------|---------|--------------------------|-------|
| `hyper`             | 1.12.0  | MIT                      | 1.63  |
| `hyper-util`        | 0.1.21  | MIT                      | 1.85  |
| `hyper-rustls`      | 0.27.10 | Apache-2.0 OR ISC OR MIT | 1.85  |
| `rustls`            | 0.23.37 | Apache-2.0 OR ISC OR MIT | 1.71  |
| `tokio`             | 1.54.1  | MIT                      | 1.85  |
| `http-body-util`    | 0.1.5   | MIT                      | 1.61  |
| `url`               | 2.5.8   | MIT OR Apache-2.0        | 1.63  |

All are pure Rust below the FFI boundary, actively maintained, and none
of them phones home. `hyper-rustls` defaults to `aws-lc-rs`; we disable
defaults and use `ring` instead to keep the dependency surface smaller.
Certificate verification uses the OS trust store via
`rustls-native-certs` (no bundled root list, no network fetch of roots).

## Decision

1. `rustium-network` uses `hyper` 1 + `hyper-util` (legacy client) +
   `hyper-rustls` 0.27 over `tokio`. The public API is **synchronous**:
   a `Fetcher` owns a Tokio runtime and blocks on it, so no async type
   escapes into engine crates (same policy as the GPU path).
2. **Phase 7 scope is GET only.** Other methods return
   `Error::NotImplemented` rather than a partial implementation. The
   stack is configured for HTTP/1.1 and HTTP/2 (ALPN over TLS); CI
   tests exercise HTTP/1.1 against a loopback server only — no real
   external request is ever made by an automated test.
3. **Policy enforcement point:** every fetch consults
   `rustium_security::FetchPolicy` before touching the network. Only
   explicit `http`/`https` URLs are allowed; third-party (different
   scheme+host) requests are blocked by default when a top-level
   origin is configured. This is the tested privacy invariant from
   SECURITY.md §1.
4. **Cache hooks, not a hidden cache:** `rustium-network` defines the
   `CacheStore` trait; `rustium-storage` implements it as an in-memory
   `HttpCache` with `max-age`/`no-store` semantics and a byte budget.
   Only the caller can attach a store; no global or persistent cache
   exists. The dependency edge is `storage → network` (storage
   implements the trait), documented in ARCHITECTURE.md.
5. **Cookies** live in `rustium-storage::CookieJar`; the default policy
   never sends a cookie to a different scheme+host, and never sends a
   `Secure` cookie over plain HTTP. No third-party cookie storage is
   created by default.
6. No new `unsafe` in Rustium code; the workspace
   `unsafe_code = "forbid"` policy is unchanged. No telemetry, no
   background requests, no auto-prefetch, no DNS probes at startup.
7. MSRV stays 1.91 (all new dependencies declare ≤ 1.85).

## Alternatives considered

- **`ureq`** — smaller, but no HTTP/2 and a weaker story for a shared
  async client; `hyper` is the long-term candidate from ADR-0005.
- **Native TLS (`native-tls`)** — platform C libraries and inconsistent
  trust-store behavior; rustls + native certs keeps one code path.
- **Persistent cache in Phase 7** — rejected: on-disk identifiers are
  a privacy-sensitive capability that needs its own ADR and UI story.

## Consequences

- Fetch, origin checks, cache and cookies are each in one crate with
  explicit interfaces; future phases add methods, redirects, CSP and
  process isolation without moving policy decisions.
- An explicit CLI command is the only way to reach an external URL;
  automated tests never do.
- Resource-loading benchmarks use a local loopback server (no external
  network) and are recorded in `docs/baselines/phase7.md`.
