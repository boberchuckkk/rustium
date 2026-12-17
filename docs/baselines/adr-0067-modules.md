# ES modules baseline (ADR-0067, 2026-12-17)

## Scope

`<script type="module" src>` execution through a custom Boa module
loader with host-resolved specifiers.

## Gates (local Windows, single run)

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --all-targets -j 1 -- -D warnings` | exit 0 |
| Tests | `cargo test --workspace -j 1 -q` | exit 0 — 369 passed, 0 failed, 8 ignored |
| Dependencies | `cargo deny check licenses sources bans` | exit 0 (licenses/sources/bans ok) |

The 8 ignored tests are GPU parity (ADR-0050). A first attempt aborted
with a host out-of-memory condition before compiling; the recorded run
is the successful retry.

## Evidence

- `rustium-js`: `modules_load_through_the_host_callback` — a two-module
  graph (`main.js` importing `./helper.js`) resolves through the host
  callback, executes and sees the imported binding; a missing module
  fails loudly.
- `rustium-shell`: `module_specifiers_scan_relative_imports_only` —
  static `import`/`export … from` specifiers only (comments, template
  literals and dynamic `import()` excluded; bare `pkg` ignored).
- Integration (`tests/integration/tests/navigation.rs`):
  `module_script_with_import_executes` — a loopback page with
  `<script type="module" src="/mods/main.mjs">` whose module imports
  `./helper.mjs` executes, mutates the DOM ("module executed"), and
  produces no `load_errors` or `script_errors`.

## Notes

- Modules fetch through the loader's cookie/CSP path; relative
  specifiers resolve against the importing module's URL.
- Inline `<script type="module">` bodies and bare/import-map
  specifiers remain unsupported (reported as diagnostics).
- The registry keys modules by absolute URL, avoiding Boa's
  filesystem-path interpretation of `http(s)` specifiers.