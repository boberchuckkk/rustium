# Public crates and API surfaces (v0.1.0)

Every crate exports `VERSION`; `tests/integration/tests/workspace_integrity.rs`
verifies they stay in lockstep.

| Crate | Public surface (representative) |
|-------|---------------------------------|
| `rustium-core` | `EngineInfo`, `Version`, `Error`, `Result` |
| `rustium-css` | `Value`, `Color`, `Sides`, `parse`, `parse_selector`, `parse_color`, `parse_length` |
| `rustium-dom` | `Tree`, `NodeId`, `NodeKind`, `ElementData`, `Event`, `EventRegistry`, `ListenerId` |
| `rustium-html` | `parse_document`, `parse_fragment`, `stylesheets_from_document`, `ParsedDocument`, `ParsedFragment` |
| `rustium-style` | `ComputedStyle`, `StyleTree`, `Display`, `BoxSizing`, `recalc`, `selector_matches` |
| `rustium-text` | `metrics`, `measure`, `advance`, `collapse_whitespace`, `resolve_visual`, `font` |
| `rustium-layout` | `DisplayList`, `ScrollContainer`, `DisplayItem`, `Rect`, `Size`, `layout`, `layout_with_images`, `layout_with_hits`, `hit::HitMap`, `a11y::AccessibilityTree` |
| `rustium-image` | `ImageData`, `decode_png` |
| `rustium-svg` | `VectorPath`, `Subpath`, `StrokePaint`, `SvgGeometry`, `SvgError`, `intrinsic_size`, `render`, `rasterize`, `clip_paths`, `translate_paths`, `bounds` |
| `rustium-renderer` | `Raster`, `Raster::paint`, `Raster::try_paint`, `GpuRenderer`, `GpuFrame` |
| `rustium-platform` | `WindowHost`, `WinitWindow` (feature `winit`) |
| `rustium-network` | `Fetcher`, `Request`, `Response`, `FetchError`, `FetchPolicy`, `RedirectPolicy`, `CancelToken`, `fetch_with_redirects`, `fetch_with_cancel` |
| `rustium-storage` | `HttpCache`, `PartitionedHttpCache`, `CookieJar`, `Cookie` |
| `rustium-security` | `Origin`, `StoragePartition`, `FetchPolicy`, `CspPolicy`, `CspDirective`, `PolicyError` |
| `rustium-js` | `JsRuntime`, `JsLimits`, `Value` (incl. `NodeList`), `JsError`, `HostBridge`, `HostHandle`, `define_timer_functions`, `define_host_shape` |
| `rustium-webapi` | `ScriptRuntime` (incl. `advance_time`, `local_storage_entries`/`restore_local_storage`, `history_length`/`set_history_length`, `take_pending_history_push`), `DomState` (incl. storage accessors), `StorageKind`, `DomPolicy`, `LocalImageResolver` |
| `rustium-wasm` | `WasmModule`, `WasmValue` |
| `rustium-shell` | `render_page`, `render_page_with_images`, `render_page_with_scripts_and_security`, `render_page_with_images_and_security`, `DocumentSecurity`, `PageSession`, `ScriptedPage`, `ImagePage` |

The diagnostic binary (`apps/rustium-test-browser`) is not an engine
API: it exposes `info`, `render`, `script`, `window`, `fetch`, `wasm`,
`hit-test` and `a11y` commands for manual verification.

Crate dependency direction is described in `ARCHITECTURE.md` §3. No
public API was removed in the stabilization milestone; additive changes
are `Raster::try_paint`, `Tree::can_append`, `document.title`, the
box-model fields of `ComputedStyle`, `inset_specified`/`margin_auto`,
`Value::MarginAuto`, and — in the next milestone —
`JsLimits`/`JsRuntime::with_limits`, `DocumentSecurity` with the
`*_with_security` rendering entry points, and `RedirectPolicy` with
`Fetcher::fetch_with_redirects`, `CancelToken`, `StoragePartition`, and
the P1 Web APIs. `DisplayList` gained `scroll`, `base_items` and
`item_owners` plus `scroll_by`/`set_scroll_offset`; `PageSession` gained
`scroll_at`. `DisplayItem` gained the `Vector` variant and
`DisplayList` gained `svg_diagnostics` with the SVG subset
(ADR-0051/0052). `PageSession` gained `load_url` and `url` for
HTTP(S) navigation with redirects and response-header CSP
(ADR-0053), plus `load_url_with_jar` (shared cookie jar) and
`load_errors` for subresource loading (ADR-0054), `Profile` for
on-disk cookies/history persistence (ADR-0058), and
`Fetcher::with_timeout`/`timeout` (ADR-0058). `JsRuntime::new()` now applies a finite default loop
budget. The first argument of script event listeners changed from a
string to an `Event` object (ADR-0039); `event.type` is the migration
path. See the CHANGELOG compatibility notes.
