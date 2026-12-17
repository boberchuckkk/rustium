# ADR-0067: ES module scripts

Date: 2026-12-16
Status: Accepted

## Context

`<script type="module">` was unsupported: the collect step treated
`module` as just another JS MIME type and evaluated the text as a
classic script, so any `import` threw a syntax error and the whole
script was reported as a script error. Modern sites ship ES modules
as their entry point, so this blocked SPA-style pages. Boa 0.22 has a
module system, but its built-in loaders (`SimpleModuleLoader`,
`MapModuleLoader`) resolve specifiers as **filesystem paths** relative
to a referrer path, which is wrong for `http(s)` URL specifiers.

## Decision

1. **`rustium-js` owns module evaluation.** `JsRuntime` constructs its
   `Context` through `ContextBuilder` with a **custom `ModuleLoader`**
   (`ModuleRegistry`) that keys modules by absolute URL and resolves
   each `(parent URL, raw specifier)` pair through a pre-populated map
   — no filesystem semantics. The new `ModuleSource { text, imports:
   Vec<(raw, Option<resolved>)> }` and `ModuleSourceFn` are the host
   contract; `set_module_loader` installs the callback and
   `eval_module(specifier)` pre-loads the graph (bounded to 256
   modules), links, evaluates, drains jobs, and surfaces a rejected
   promise as a loud `JsError`.
2. **The host resolves specifiers.** `rustium-webapi` re-exports
   `ModuleSource` and adds `set_module_host`/`execute_module`;
   `rustium-shell`'s `LoaderModuleHost` fetches each module through the
   same cookie/CSP/`script-src` policy path as classic scripts and
   resolves relative specifiers against **that module's URL**
   (`./`, `../`, `/`). Bare/absolute-scheme specifiers (`pkg`,
   `https://…`) are left unresolved and reported as a load failure —
   no import-map/bare-specifier resolution yet.
3. **Static import scanning.** `module_specifiers` is a small scanner
   (comments, string and template literals tracked; dynamic
   `import(...)` skipped) that finds the specifiers of static
   `import`/`export … from` declarations for the pre-loading walk. A
   module that imports an unresolved specifier stays in the graph and
   fails the import request loudly at link time.
4. **`<script type="module">` entries:** `collect_module_entries`
   gathers absolute URLs of `<script type="module" src>`. **Inline
   modules are reported as an unsupported diagnostic** (they would
   need a synthetic base URL for their specifiers) rather than being
   silently ignored; this is an explicit, documented gap.

## Alternatives considered

- **`MapModuleLoader` + parsing modules with their URL as `path`:**
  used first, rejected — its `resolve_module_specifier` mangles `//`
  and `:` in URLs (Windows path rules), so nested imports failed.
- **Evaluating modules synchronously with a hand-rolled resolver in
  `rustium-js`:** rejected — Boa's linker calls the loader asynchronously
  during `link`; a custom `ModuleLoader` is the supported integration
  point and keeps the async contract inside the runtime.
- **Treating `type="module"` as a classic script (status quo):**
  rejected — every `import` became a hard script error.

## Consequences

- SPA entry points with relative imports execute; module graphs share
  one realm and the document CSP (`script-src`) is enforced per module
  fetch.
- `rustium-js` gains `module_loader`/`eval_module`; `rustium-webapi`
  gains `set_module_host`/`execute_module` and re-exports
  `ModuleSource` (so embedders need not depend on `rustium-js`).
- Covered by unit tests (`modules_load_through_the_host_callback`,
  `module_specifiers_scan_relative_imports_only`) and the loopback
  integration test `module_script_with_import_executes`.
- Still absent: import maps and bare specifiers, dynamic `import()`
  execution, `import.meta`, JSON/CSS module attributes, inline module
  scripts, and top-level `await` beyond what Boa's linker provides.