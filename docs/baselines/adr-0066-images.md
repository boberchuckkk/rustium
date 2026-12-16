# JPEG/GIF images baseline (ADR-0066, 2026-12-16)

## Scope

`rustium-image` gains `decode_jpeg`, `decode_gif` and a sniffing
`decode_image`; shell network/data-URL/local image paths accept
PNG, JPEG and GIF.

## Gates (local Windows, single run)

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --all-targets -j 1 -- -D warnings` | exit 0 |
| Tests | `cargo test --workspace -j 1 -q` | exit 0 — 366 passed, 0 failed, 8 ignored |
| Dependencies | `cargo deny check licenses sources bans` | exit 0 (licenses/sources/bans ok) |

The 8 ignored tests are GPU parity (ADR-0050).

## Evidence

- `rustium-image`: `sniffing_dispatches_by_magic_bytes` (dispatch by
  signature, truncated JPEG fails loudly, unknown bytes fail),
  `jpeg_decodes_to_rgba`, `gif_decodes_first_frame_to_rgba`.
- Integration (`tests/integration/tests/navigation.rs`):
  `network_jpeg_image_reaches_display_list` — a loopback-served JPEG
  subresource decodes and reaches the display list with no
  `load_errors`.

## Notes

- GIF decodes the first frame only; animation is out of scope.
- JPEG output is normalized to straight-alpha RGBA8 by buffer length;
  CMYK/YCCK and unexpected lengths are rejected.
- Shared `MAX_DIMENSION`/`MAX_PIXELS` limits from ADR-0017 apply to
  the new decoders.
- Still absent: WebP/AVIF, `srcset`, GIF animation.
- One run of clippy/tests was retried with `-j 1` after a transient
  host out-of-memory condition (os error 1455); the retry is what is
  recorded above.