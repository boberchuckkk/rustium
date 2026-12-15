# ADR-0060: Charset-aware decoding of fetched text

Date: 2026-12-15
Status: Accepted

## Context

The shell decoded every fetched body with `String::from_utf8_lossy`.
HTML parsing consumes `String`, so decoding is the loader's job, and
any page served in a legacy encoding (windows-1251, windows-1252,
Shift_JIS, …) rendered as replacement characters. `docs/limitations.md`
recorded "no charset handling" for navigation bodies. Declared
encodings are the norm on real pages; undeclared UTF-8 is the norm in
tests and dev servers. Both must keep working.

## Decision

1. **A private `encoding` module in `rustium-shell`** owns decoding.
   `decode_document` serves navigation documents
   (`fetch_document_with`); `decode_text` serves subresource text
   (the loader's `fetch_text`: external stylesheets and classic
   scripts). Script `fetch().text()` remains UTF-8 per the Fetch
   standard and is out of scope.
2. **Determination order** follows HTML encoding sniffing, restricted
   to observable inputs: BOM (UTF-8/UTF-16LE/UTF-16BE) →
   `charset` parameter of the response `Content-Type` header →
   (documents only) a meta prescan of the first 1024 bytes. The
   prescan is a simplified subset: `<meta>` tags are found
   case-insensitively and a `charset` token is read from the tag
   attributes, covering both `<meta charset="…">` and
   `<meta http-equiv="Content-Type" content="…; charset=…">`. A
   UTF-16 label found by prescan maps to UTF-8, per the spec
   algorithm. Labels resolve through the WHATWG Encoding Standard
   (`iso-8859-1` → windows-1252, etc.).
3. **Fallback deviation (documented):** with no determined encoding,
   valid UTF-8 decodes as UTF-8 — preserving prior behavior for
   undeclared UTF-8 bodies — and invalid bytes decode as
   windows-1252 instead of U+FFFD replacements. Declared encodings
   always win over the fallback.
4. **`encoding_rs` dependency** (0.8.44, workspace-pinned, used only
   by `rustium-shell`): Mozilla's reference implementation of the
   Encoding Standard, `(MIT OR Apache-2.0) AND BSD-3-Clause` — all
   already allow-listed in `deny.toml`. Pure computation, no I/O or
   network surface; MSRV 1.88 below the workspace 1.91. Justification
   recorded in `docs/dependencies.md`.

## Alternatives considered

- **Keep UTF-8 lossy:** rejected — every legacy-encoded page is
  unreadable, which fails the Personal Browser MVP goal of opening
  real documentation/blog pages.
- **Hand-rolled windows-1251/1252 tables:** rejected — the label
  alias table (100+ labels), UTF-16 handling and replacement
  semantics are exactly what `encoding_rs` already implements as the
  reference implementation in the html5ever/Servo ecosystem.
- **Decode inside `rustium-network`'s `Fetcher`:** rejected — the
  fetcher owns wire protocol and fetch policy over bytes; encoding
  determination is document semantics, and subresource text shares
  the same path in the shell.

## Consequences

- Behavior change, recorded in `CHANGELOG.md`: undeclared invalid
  UTF-8 now decodes as windows-1252 (previously U+FFFD); declared
  encodings are honored where they previously were ignored.
- Covered by unit tests in `encoding.rs` (header/meta/BOM/fallback,
  label aliasing) and loopback integration tests
  (`navigation_header_charset_decodes_windows_1251`,
  `navigation_meta_charset_decodes_windows_1251`).
- Still absent, unchanged: `<base href>`, CSS `@charset`-specific
  rules for stylesheets (declaration via BOM/header only),
  script-fetch `text()` decoding, and any encoding UI override.
