# ADR-0036: Origin model and storage partitioning for multiple documents

Date: 2026-12-12
Status: Accepted

## Context

v0.1.0 created one `JsRuntime` per `PageSession`, which was the right
realm boundary, but the shell always used the hard-coded origin
`http://localhost` and no explicit storage partition. That made it
impossible to express two documents with different origins or to prove
that their cache/cookie state was isolated. `SECURITY.md` declares origin
the unit of trust, so the boundary must be a type, not a convention.

## Decision

1. `rustium-security` owns `StoragePartition`, a wrapper around `Origin`.
   The document's origin is supplied by the embedder through
   `DocumentSecurity::with_origin`; `DocumentSecurity::local_file`
   keeps the diagnostic `http://localhost` origin for compatibility.
2. `PageSession::new_with_security` and the `*_with_security` rendering
   entry points accept that context. Two sessions with different origins
   have separate realms, DOM states and `DomPolicy` values. There is no
   API that shares objects between sessions.
3. `rustium-storage` gains `PartitionedHttpCache`, which prefixes cache
   keys with the partition's origin, and `CookieJar::for_partition`,
   which requires exact-origin equality (including port) before sending
   cookies. The legacy `HttpCache`/`CookieJar::new` behavior is kept.
4. Cross-origin document access remains fail closed: the existing
   `DomPolicy::allows_url` check denies URL-bearing writes when
   third-party blocking is enabled; no new script capability is added.
5. Process/isolated-world separation is explicitly **not** part of this
   ADR. This is a logical origin boundary within one process.

## Alternatives considered

- Keep the fixed diagnostic origin and add a separate `origin` field in
  every crate: rejected because it duplicates comparisons and weakens
  the single source of truth (`rustium-security`).
- Partition storage by host only: rejected because a port is part of the
  web origin and two local documents on different ports are distinct.
- Share one cache but filter on read: rejected because the partition
  key must be part of the storage key to make isolation testable.

## Consequences

- Tests demonstrate that two partitions cannot read each other's cache
  entries, that a partitioned cookie jar will not send cookies to the
  same host on a different port, and that two sessions with different
  origins neither share script state nor permit a cross-origin URL write.
- `DocumentSecurity::storage_partition()` gives embedders the key without
  adding a `rustium-storage` dependency to `rustium-shell`.
- No `unsafe`, no new crate, no privacy regression; ambient/persistent
  storage is still absent.
