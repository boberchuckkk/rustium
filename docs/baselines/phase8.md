# Phase 8 security baseline and checklist audit

Date: 2026-11-18 — Rustium 0.2.0 — Windows x86-64, AMD Ryzen 5 5600.

## Fuzzing runs (deterministic harness, ADR-0014)

`cargo run -p rustium-fuzz -- <target> <cases> <seed>` (release-equivalent
code paths, debug harness). A panic is a failing exit code; there is no
suppression. All runs below completed with exit code 0.

| Target   | Cases | Seed | Duration  | Findings |
|----------|-------|------|-----------|----------|
| parser   | 10000 | 1    | 3.31 s    | 0 panics |
| network  | 10000 | 2    | 0.30 s    | 0 panics |
| parser   | 2000  | 3    | 0.76 s    | 0 panics |
| network  | 2000  | 3    | 0.07 s    | 0 panics |

Scope: random bytes/strings feed the HTML parser and the Rustium-owned
network parsers (URL/origin, CSP, cache-control, cookie). hyper's wire
parser and third-party crates are out of scope; libFuzzer/ASan on
nightly is a documented follow-up, not a claim made here.

"Zero high-severity findings open" is satisfied for the harnessed code
paths. No finding was found, so none is open; new findings would block
the phase gate under SECURITY.md §6.

## SECURITY.md §6 checklist audit

| # | Check | Status | Evidence |
|---|-------|--------|----------|
| 1 | No new network-capable dependency without review | pass | ADR-0013; `docs/dependencies.md` rows for hyper, hyper-util, hyper-rustls/rustls, tokio, url, http-body-util |
| 2 | `cargo-deny` clean (licenses, sources) | **not verified locally at the time** | `cargo deny` was not installed on this machine; `deny.toml` allow-list was checked manually against the declared licenses (MIT / Apache-2.0 / ISC). CI had no cargo-deny step. This is a historical Phase 8 record; the next milestone made the check blocking in CI. |
| 3 | No `unsafe` added; exception has an ADR | pass | `[workspace.lints.rust] unsafe_code = "forbid"` unchanged; source scan shows only doc comments mentioning `unsafe`; ADR-0012 explicitly rejected the SpiderMonkey carve-out |
| 4 | Security-relevant behavior covered by tests | pass | `rustium-security` (9 tests), `rustium-webapi` (8), `rustium-shell` (8 CSP/script tests), `tests/integration/tests/network.rs` (4 loopback privacy tests) |
| 5 | SECURITY.md and threat model updated | pass | SECURITY.md §5 rewritten for the implemented stack; `docs/threat-model.md` reviewed against the implementation |
| 6 | Privacy invariants still hold | pass | Policy denial / idle / cache-hit perform zero requests (loopback counters); cookies never cross hosts; no telemetry or background requests exist |

The single "not verified locally" item is recorded rather than silently
marked green; it does not claim a clean cargo-deny run that never happened.
