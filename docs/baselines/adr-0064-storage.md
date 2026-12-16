# Web Storage and history baseline (ADR-0064, 2026-12-16)

## Scope

`localStorage`, `sessionStorage` and a read-only `history` surface in
`rustium-webapi`, with navigation carry-over in `rustium-shell`.

## Gates (local Windows, single run)

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --all-targets -q -- -D warnings` | exit 0 |
| Tests | `cargo test --workspace -j 1 -q` | exit 0 — 358 passed, 0 failed, 8 ignored |

The 8 ignored tests are GPU parity (ADR-0050), run opt-in.

## Evidence

- Unit (`rustium-webapi`): `storage_areas_are_separate_ordered_and_quota_bounded`
  (per-area separation, insertion order, replacement without
  reordering, out-of-range `key()`, `clear` scoping, quota failure),
  `history_length_is_reported_and_state_is_null`.
- Integration (`tests/integration/tests/navigation.rs`):
  `local_storage_survives_navigation_but_session_storage_does_not`
  asserts `local=kept session=null history=2` across a same-origin
  `location.href` navigation served over loopback.

## Notes

- Storage is per document session; not persisted to disk (profile
  persistence covers cookies/history only).
- `history.pushState`/`back`/`forward`/`go` are intentionally absent
  and throw a `TypeError`.
