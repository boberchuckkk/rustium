# ADR-0025: Chrome Web Extensions Compatibility — Research and Scope

Date: 2026-11-30
Status: Accepted as research scope; implementation explicitly deferred
by ADR-0046 (no implementation permitted before a separate decision)

## Context

The project's goals include "Future compatibility with Chrome Web
Extensions" (ARCHITECTURE.md §1). ROADMAP Phase 9+ lists extensions
"compatibility research and design … design ADRs before any
implementation." Nothing in the current engine can host an extension:
there is no web-accessible resource loader, no content-script isolated
world, no messaging channel, no extension API surface, and no
persistent storage path beyond the in-memory Phase 7 stores.

## Research summary (no code changes)

What a Chrome-compatible extension needs, mapped to current gaps:

1. **Manifest V3**: `manifest.json` (name, version, permissions,
   content scripts, service worker background, `action`, `icons`,
   `host_permissions`, `web_accessible_resources`). No manifest parser
   exists.
2. **Content scripts**: JS injected into pages in an *isolated world*
   sharing the DOM but not page JS globals. We have one realm per page
   (ADR-0012); a second realm sharing `rustium-dom` would be needed.
3. **Service-worker background**: a separate event-driven worker;
   `rustium-js` currently has no timers/`postMessage`, no `fetch`
   binding (Phase 7 fetch is not exposed to scripts yet).
4. **Messaging**: `runtime.sendMessage`/`onMessage`,
   `tabs.sendMessage`. No channel exists.
5. **Extension APIs**: `chrome.tabs`, `chrome.storage`, `chrome.action`,
   `chrome.runtime`, `chrome.scripting`. Only the page DOM subset
   (ADR-0012) exists.
6. **Storage**: `chrome.storage.local/sync` needs persistence; Phase 7
   stores are in-memory.
7. **Security model**: extension origin, per-origin `host_permissions`,
   CSP for extension pages, web-accessible-resource policy. Phase 8
   origin model (ADR-0014) exists but has no extension principal.
8. **Packaging/loading**: `.crx`/unpacked loading, resource resolution,
   `chrome-extension://` scheme. Nothing exists.

## Decision (proposed direction, not accepted)

1. Support **Manifest V3** only; Manifest V2 is rejected as deprecated
   upstream.
2. Extensions run in **separate `rustium-js` realms** with explicit
   capabilities, never as page-level code.
3. Expose a **minimal `chrome` namespace** in a later phase behind a
   PEP (fetch/storage/messaging checked against `host_permissions`),
   reusing `rustium-security::Origin` with a new `ExtensionOrigin`
   principal.
4. No network access by extensions beyond `host_permissions`; no
   telemetry; same no-unsafe policy.
5. Content scripts share `rustium-dom` via a wrapper; they cannot
   access page JS realms by default (isolated worlds).
6. `chrome-extension://` resource loading is explicit and sandboxed.

## What this slice does and does not decide

- **Not accepted for implementation.** This ADR records research and a
  concrete gap list plus a proposed direction. Implementation requires
  accepting this ADR and at least: `chrome.storage` persistence,
  messaging, isolated worlds, `chrome-extension://`, a permission PEP,
  and an extension origin — each with its own tests and privacy review.
- No new dependency is proposed now.

## Consequences

- A later "extensions" phase has a written scope and known prerequisites
  instead of guessing.
- The current `rustium-js`/`rustium-webapi` boundary is intentionally
  page-oriented; extension support would be additive, not a rework of
  the page pipeline.
