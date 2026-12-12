# Rustium Security Policy

Status: living document. This file defines the security and privacy
architecture principles of the engine, the engineering rules that enforce
them, and how to report vulnerabilities.

## 1. Privacy commitments (absolute, non-negotiable)

Rustium must never contain:

- Telemetry of any kind (usage reporting, crash reporting without explicit
  local consent, metrics collection).
- Analytics or tracking SDKs.
- Advertising SDKs or ad-related code paths.
- Hidden tracking: identifiers persisted without user-visible purpose,
  fingerprinting support, covert network beacons.
- Unnecessary external network requests: the engine makes network requests
  only in direct service of a navigation or resource load initiated by the
  user or required by the loaded document's standard semantics.

Development tooling must not introduce runtime tracking into Rustium:

- Dependencies are screened (`cargo-deny` bans unknown sources; additions
  require a documented review in `docs/dependencies.md`).
- Any dependency found to phone home (e.g. telemetry-enabled defaults) is
  either configured off, replaced, or rejected.

These commitments are tested: the networking phase must include automated
tests asserting that a document load performs no requests beyond those the
loaded document itself requires, and future phases must keep such tests
green.

## 2. Security architecture principles

- **Least privilege per crate.** Components get only the capabilities
  their documented responsibility requires; capability boundaries are
  expressed as Rust types and trait boundaries, not conventions.
- **Origin as the unit of trust.** `rustium-security` owns the origin
  model; all security decisions (network access, script data access,
  storage partitioning) consult it. Origin comparisons live in one place.
- **Policy enforcement points (PEPs), not scattered checks.** CSP, mixed
  content, cross-origin access and similar policies are enforced at
  defined chokepoints (fetch pipeline entry, DOM access from script,
  storage access), each with tests.
- **Sandbox boundaries.** The scripting runtime is treated as hostile:
  values crossing the `rustium-js` boundary are validated on the engine
  side. The plan (subject to the JS integration phase) is process- or
  realm-level isolation between browsing context groups.
- **Fail closed.** Security checks fail by denying access; errors are
  never swallowed. Unimplemented security features fail loudly
  (`Error::NotImplemented`), and the affected functionality is disabled
  rather than enabled-with-caveats.
- **No `unsafe` by default.** The workspace forbids `unsafe` code
  (`unsafe_code = "forbid"`). Any exception requires an ADR scoping it to
  a specific module with documented invariants.
- **Memory safety as an architecture goal.** Prefer ownership-safe designs
  (arena trees, id-indexed storage) over shared mutation; documented in
  MEMORY.md.

## 3. Supply chain rules

- Dependencies only from crates.io (enforced by `cargo-deny` source
  policy); no git dependencies without an ADR.
- Licenses must be compatible with `MIT OR Apache-2.0` (allow list in
  `deny.toml`).
- New dependencies require: maintenance status check, platform support
  check (Windows/Linux/macOS/Android), last-release recency, open-issue
  health, and a written justification.
- `Cargo.lock` is committed; updates are deliberate commits, not
  incidental.

## 4. Reporting a vulnerability

Until the project establishes a dedicated security contact, please report
suspected vulnerabilities privately via a GitHub **private security
advisory** (Security tab → Advisories → New draft security advisory) on the
project repository. Do not open public issues for exploitable defects.

Report handling goals (to be finalized as the project grows):

- Acknowledge reports promptly; keep the reporter informed.
- Coordinate disclosure with a public advisory and fixed release.
- No bounty program exists at this time.

## 5. Implemented boundaries (honest disclosure, updated 2026-11-18)

- Parser, renderer, script runtime and a GET-only fetch pipeline now
  exist; the attack surface is no longer "diagnostic binary only".
  Modules and their limits are documented in ARCHITECTURE.md §2 and
  `docs/js-security.md`.
- Fetch policy (`rustium_security::FetchPolicy`) is consulted before
  every socket operation; third-party requests are blocked by default
  when a top-level origin is configured. Tests assert zero requests on
  denial and at idle against a loopback server.
- HTTP cache and cookies are in-memory only; cookies are host-scoped,
  `Secure` requires TLS and `HttpOnly` hides values from scripts.
- TLS uses `rustls` with the OS trust store; HTTP/2 is negotiated by
  the stack but CI exercises HTTP/1.1 only.
- Sandbox/process isolation still does not exist; Phase 8 and v0.1.0
  were completed without it and it is deferred to the next milestone.
  Scripts now have a finite cooperative execution budget (ADR-0032), but
  it is neither a wall-clock watchdog nor process isolation.
- `cargo-deny` is now a blocking CI job: `cargo deny check licenses
  sources bans` runs on every push/PR to `main` with no
  `continue-on-error`. Earlier releases recorded it as advisory or
  absent; those records are historical.

## 6. Security checklist (per phase gate)

1. No new network-capable dependency without documented review.
2. `cargo-deny` clean (licenses, sources).
3. No `unsafe` added; any exception has a current ADR.
4. Security-relevant behavior (origin checks, PEPs) covered by tests.
5. SECURITY.md and threat model updated for new functionality.
6. Privacy invariants still hold (see §1).

Phase 8 audit results (including one locally unverifiable item) are in
`docs/baselines/phase8.md`; the threat model is `docs/threat-model.md`.
