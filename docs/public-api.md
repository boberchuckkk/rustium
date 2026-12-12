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
| `rustium-layout` | `DisplayList`, `DisplayItem`, `Rect`, `Size`, `layout`, `layout_with_images`, `layout_with_hits`, `hit::HitMap`, `a11y::AccessibilityTree` |
| `rustium-image` | `ImageData`, `decode_png` |
| `rustium-renderer` | `Raster`, `Raster::paint`, `Raster::try_paint`, `GpuRenderer`, `GpuFrame` |
| `rustium-platform` | `WindowHost`, `WinitWindow` (feature `winit`) |
| `rustium-network` | `Fetcher`, `Request`, `Response`, `FetchError`, `FetchPolicy`, `RedirectPolicy`, `CancelToken`, `fetch_with_redirects`, `fetch_with_cancel` |
| `rustium-storage` | `HttpCache`, `PartitionedHttpCache`, `CookieJar`, `Cookie` |
| `rustium-security` | `Origin`, `StoragePartition`, `FetchPolicy`, `CspPolicy`, `CspDirective`, `PolicyError` |
| `rustium-js` | `JsRuntime`, `JsLimits`, `Value`, `JsError`, `HostBridge`, `HostHandle` |
| `rustium-webapi` | `ScriptRuntime`, `DomState`, `DomPolicy`, `LocalImageResolver` |
| `rustium-wasm` | `WasmModule`, `WasmValue` |
| `rustium-shell` | `render_page`, `render_page_with_images`, `render_page_with_scripts_and_security`, `render_page_with_images_and_security`, `DocumentSecurity`, `PageSession`, `ScriptedPage`, `ImagePage` |

The diagnostic binary (`apps/rustium-test-browser`) is not an engine
API: it exposes `info`, `render`, `script`, `window`, `fetch`, `wasm`,
`hit-test` and `a11y` commands for manual verification.

Crate dependency direction is described in `ARCHITECTURE.md` §3. No
public API was removed in the stabilization milestone; additive changes
are `Raster::try_paint`, `Tree::can_append`, `document.title`, the
box-model fields of `ComputedStyle`, and — in the next milestone —
`JsLimits`/`JsRuntime::with_limits`, `DocumentSecurity` with the
`*_with_security` rendering entry points, and `RedirectPolicy` with
`Fetcher::fetch_with_redirects`. `JsRuntime::new()` now applies a finite
default loop budget; see the CHANGELOG compatibility notes.
