# ADR-0057: Script `fetch`, `location` and anchor navigation (P7-4)

Date: 2026-12-15
Status: Accepted

## Context

After P7-3 users can click and submit by hand, but page scripts
live in a dead-static world: `fetch` does not exist, `location`
does not exist, and clicking a same-page `<a href>` (from the host
or from script) dispatches a click event with no default action.
Most real pages move data and navigate exclusively through those
three APIs.

## Decision

1. **`fetch()` is a thin Promise wrapper over a synchronous host
   call** (ADR-0054's loader fetcher). The shell injects a
   `FetchHost` into `ScriptRuntime`; webapi registers a
   `__rustiumFetchSync` native and a JS shim defining
   `window.fetch`/`fetch(url, {method, body, headers})` returning
   a Promise for a minimal Response (`status`, `ok`, `url`,
   `headers` as `[name, value]` pairs, `text()`, `json()`).
   Transport/policy failures reject the promise. Execution stays
   synchronous and deterministic (microtasks drain at the existing
   entry points); real asynchrony would need an event-loop thread
   the engine deliberately does not have yet. Requests are
   resolved against the document base and checked against
   `connect-src` before any socket, with cookies attached/stored
   like subresource fetches. Methods beyond GET/POST reject.
2. **`location` is a queued navigation, not an immediate load.**
   `href` get/set, `assign` and `replace` (same semantics in this
   milestone) resolve against the document URL and store a pending
   navigation in `DomState`. The shell processes pending
   navigations at its existing entry points (after script
   execution in `load_url`, after host clicks, key input and timer
   firings); without a loader the pending URL is simply recorded.
   `history.pushState` and friends remain absent.
3. **Anchor clicks navigate by default.** When a click (scripted
   drain or host click) is not prevented and the target is inside
   an `<a href>`, the resolved URL becomes the pending navigation.
   Form submission (ADR-0056) keeps priority when both apply.
4. **Document URL is explicit state.** `DomState` gains
   `document_url` (set by the shell from loader sessions, `None`
   for HTML-string sessions) used for resolution; `location.href`
   reads back `""` when unset. No `<base href>` handling yet.

## Alternatives considered

- **Fully async fetch on a worker thread:** rejected for this
  milestone — it introduces cross-thread state sharing into a
  deliberately single-threaded (`Rc<RefCell>`) script runtime and
  nondeterministic test behavior, for a capability (parallel
  loads) the sync version already provides functionally.
- **Navigate immediately inside the location setter:** rejected —
  a script assigning `location.href` mid-execution must keep
  running to completion (browsers unload after the task); queueing
  also lets the shell own the fetch/redirect/policy pipeline.
- **Skip anchor default actions (host-only navigation):** rejected
  — links are the primary navigation gesture of the web; the
  pending-navigation queue makes host and script clicks uniform.

## Consequences

- Scripts can load data and move the user; both paths are covered
  by loopback integration tests (fetch JSON round-trip, anchor
  click, `location.href` on load).
- `rustium-webapi` gains a `url` dependency (already in the
  workspace lock graph) and a public `FetchHost` trait — the first
  host callback that performs I/O on behalf of scripts; it is
  synchronous and budgeted like other host calls.
- Deferred: streaming responses, `AbortController`, request
  dedup/caching for script fetch, `history` APIs, `<base href>`.
