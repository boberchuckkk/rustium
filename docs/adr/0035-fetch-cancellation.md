# ADR-0035: Explicit fetch cancellation

Date: 2026-12-12
Status: Accepted

## Context

v0.1.0 exposed only a 10-second `tokio::time::timeout` around the
request future. There was no way for an embedder to stop a fetch
immediately, and the timeout did not wrap body collection. The audit
recorded this as an uncontrolled/ambiguous resource boundary.

## Decision

1. `rustium-network` exposes `CancelToken`: a cloneable,
   `Send + Sync`, engine-neutral handle backed by `Arc<AtomicBool>`.
   No Tokio/hyper type appears in its API.
2. New entry points `Fetcher::fetch_with_cancel` and
   `Fetcher::fetch_with_redirects_and_cancel` observe the token:
   - before any cache lookup or socket,
   - while waiting for the response headers (with the existing
     timeout still active),
   - while collecting the response body,
   - at the start of every redirect hop.
   Cancellation becomes `FetchError::Cancelled` → `Error::Io`.
3. Existing `fetch`, `fetch_url` and `fetch_with_redirects` keep their
   signatures and use an uncancelled token internally.
4. Cancellation is cooperative and idempotent; it does not kill a
   thread and does not spawn background work. Dropping a cancelled
   future is left to Tokio/hyper's normal connection handling.
5. The Tokio `macros` feature is enabled on the existing workspace
   dependency to use `tokio::select!`; no new crate is added.

## Alternatives considered

- Expose `tokio::sync::CancellationToken`: rejected because it leaks an
  async-runtime type into engine-neutral interfaces.
- Rely on the existing 10-second timeout alone: rejected because it
  cannot be triggered by the caller and did not cover body collection.
- Spawn/kill a request thread: rejected under the workspace safety
  policy and because it would leave hostile work running.

## Consequences

- Tests cover cancellation before connect (zero loopback requests) and
  during an in-flight delayed response; both report a descriptive
  error and complete promptly.
- The committed `Cargo.lock` gains `tokio-macros`; its license is
  already covered by the existing allow-list.
- No `unsafe`, no new crate boundary, no change to privacy invariants.
