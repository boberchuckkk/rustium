# pushState, storage persistence and DOM breadth baseline (ADR-0065, 2026-12-16)

## Scope

`history.pushState`/`replaceState` (URL update without navigation),
per-origin `localStorage` persistence in the profile, and DOM breadth
(`document.documentElement`/`head`/`body` properties,
`getElementsByClassName`/`getElementsByTagName`, `Element.closest`).

## Gates (local Windows, single run)

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --all-targets -q -- -D warnings` | exit 0 |
| Tests | `cargo test --workspace -j 1 -q` | exit 0 — 361 passed, 0 failed, 8 ignored |

The 8 ignored tests are GPU parity (ADR-0050), run opt-in.

## Evidence

- `rustium-webapi`: `push_state_records_url_without_navigation`
  (URL update, no navigation queued, `replaceState`, `back` throws),
  `document_element_collections_and_closest` (properties,
  class/tag collections, multi-class AND, `closest` hit and miss).
- `rustium-shell`: `profile::tests::storage_persists_per_origin_without_crossing`
  (percent-encoded round-trip incl. separators/newlines, origin
  isolation, clearing one origin keeps another).
- Integration (`tests/integration/tests/navigation.rs`):
  `push_state_updates_url_without_navigation` — a loopback page calls
  `history.pushState` and observes the updated `location.href`
  without a second fetch.

## Notes

- `history.state` is always `null`; state objects are accepted and
  dropped.
- `localStorage` is written to `<profile>/storage.txt`, one
  percent-encoded line per origin, plain text (like cookies/history,
  ADR-0058).
- `dataset` is not implemented: Boa 0.22 has no `Proxy`, and a static
  stub would misreport attribute changes.
- Module scripts remain unsupported (async module loader not wired).