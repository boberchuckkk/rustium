# ADR-0066: JPEG and GIF image decoding

Date: 2026-12-16
Status: Accepted

## Context

Images were PNG-only (ADR-0017). Real pages serve JPEG for photographs
and GIF for legacy graphics/icons; `<img src="photo.jpg">` failed to
decode, so most pages rendered without their photographs. The
`rustium-image` crate already owns "bytes in, engine-neutral RGBA8
out", so extending it is the natural boundary.

## Decision

1. **`rustium-image` gains `decode_jpeg`, `decode_gif` and a
   format-sniffing `decode_image`.** `decode_image` dispatches on magic
   bytes (PNG signature, `FF D8` JPEG SOI, `GIF87a`/`GIF89a`); unknown
   or malformed input fails loudly (`Error::Image`, nothing guessed).
   `decode_png` stays public and unchanged (ADR-0017 compatibility).
2. **JPEG via `zune-jpeg` 0.5** (`MIT OR Apache-2.0 OR Zlib`, all
   allow-listed in `deny.toml`; pure Rust; SIMD intrinsics are
   feature-gated and never `unsafe` in our code). The output is
   normalized to straight-alpha RGBA8 from the buffer length
   (1 = luma, 3 = RGB, 4 = RGBA); CMYK/YCCK and any unexpected length
   are rejected explicitly.
3. **GIF via `gif` 0.14** (`MIT OR Apache-2.0`; pure Rust; pulls
   `color_quant` MIT and an LZW dependency). Only the **first frame**
   decodes with `ColorOutput::RGBA`; animation is out of scope. The
   shared `MAX_DIMENSION`/`MAX_PIXELS` limits from ADR-0017 apply to
   both new decoders (a hostile header cannot force a huge
   allocation).
4. **Consumers switch to `decode_image`:** the shell loader's network
   image path and `LoaderImageResolver`, plus `LocalImageResolver`,
   now accept PNG/JPEG/GIF. `data:image/jpeg;base64,` and
   `data:image/gif;base64,` URLs decode like PNG ones. CSP `img-src`
   checks are unchanged (they gate scheme/host before decoding, not
   the image type).

## Alternatives considered

- **A `image` meta-crate (`image`/`image-webp`):** rejected — heavy
  transitive tree (zlib-ng bindings, many formats) versus two small
  pure-Rust crates that cover the formats real pages use.
- **gif → PNG transcode:** rejected — a needless re-encode; the
  layer above consumes RGBA8 directly.
- **Keeping PNG-only and reporting JPEG as a load error:** rejected —
  it is the single most visible "page looks broken" gap for real
  sites.

## Consequences

- Photographs and GIF icons render; oversized or malformed files
  still fail loudly per resource in `load_errors`.
- Two new `rustium-image` dependencies, documented in
  `docs/dependencies.md`; `cargo-deny` still passes (licenses,
  sources, bans).
- `docs/limitations.md` image entry updated.
- Still absent: WebP/AVIF, `srcset` selection, GIF animation,
  animated/multi-frame handling, and `data:image/webp`.

## Verification

Unit tests in `rustium-image` (`sniffing_dispatches_by_magic_bytes`,
`jpeg_decodes_to_rgba`, `gif_decodes_first_frame_to_rgba`) and the
loopback integration test `network_jpeg_image_reaches_display_list`
(`tests/integration/tests/navigation.rs`). Recorded in
`docs/baselines/adr-0066-images.md`.