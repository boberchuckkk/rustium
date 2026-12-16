//! `rustium-shell` — the engine facade.
//!
//! This crate assembles the individual engine crates into a single
//! embeddable engine object: page lifecycle, frame scheduling and the
//! entry points a browser UI (or the test browser) would drive.
//!
//! **Owns**
//! - The top-level engine assembly and its public facade API. Phase 1
//!   ships the load-and-render path: HTML text in, painted pixels out.
//!
//! **Non-goals**
//! - Any browser UI (chrome, tabs, address bar): that belongs to a future
//!   browser application, not to the engine.
//! - Engine logic itself: the shell coordinates crates, it does not
//!   reimplement their functionality.
//!
//! Phase 1 status: [`render_page`] drives the full pipeline
//! (parse → stylesheets → style recalc → layout → paint) for a static
//! document. Incremental updates and scripting come later.

pub(crate) mod encoding;
pub mod history;
pub(crate) mod loader;
pub mod profile;
pub mod security;
pub mod session;

pub use history::NavigationHistory;
pub use profile::Profile;

use rustium_core::Result;
use rustium_dom::{NodeKind, Tree};
use rustium_layout::{DisplayList, Size};
use rustium_security::{CspDirective, CspPolicy, Origin};
use rustium_webapi::{DomState, ScriptRuntime};
use std::cell::RefCell;
use std::rc::Rc;

pub use security::DocumentSecurity;
pub use session::PageSession;

/// Version of the `rustium-shell` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub use rustium_core::{EngineInfo, NAME, Version};

/// The result of rendering one page.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    /// The display list layout produced (the renderer's input).
    pub display_list: DisplayList,
    /// The painted canvas, encoded as PNG.
    pub png: Vec<u8>,
    /// Parse errors recovered from while building the tree (empty for
    /// well-formed documents).
    pub parse_errors: Vec<String>,
    /// The canvas size in CSS pixels.
    pub canvas: Size,
}

/// Renders one HTML document to pixels through the full Phase 1 pipeline.
///
/// # Errors
/// Returns [`Error`] if PNG encoding fails. HTML-level issues are
/// recovered from and reported in [`RenderedPage::parse_errors`].
pub fn render_page(html: &str, viewport: Size) -> Result<RenderedPage> {
    let parsed = rustium_html::parse_document(html)?;
    let mut stylesheets = rustium_html::stylesheets_from_document(&parsed);
    filter_media_rules(&mut stylesheets, viewport);
    let style_tree = rustium_style::recalc(&parsed.tree, &stylesheets);
    let display_list = rustium_layout::layout(&parsed.tree, &style_tree, viewport);
    let raster = rustium_renderer::Raster::try_paint(&display_list, viewport)?;
    let png = raster.encode_png()?;
    // Canvas dimensions are bounded by the viewport/document size (well
    // within f32's exact-integer range), so the conversion is exact in
    // practice; there is no `From<u32> for f32` primitive.
    #[allow(clippy::cast_precision_loss)]
    let canvas = Size {
        width: raster.width() as f32,
        height: raster.height() as f32,
    };
    Ok(RenderedPage {
        display_list,
        png,
        parse_errors: parsed.parse_errors,
        canvas,
    })
}

/// The result of rendering one page with script execution enabled.
#[derive(Debug, Clone)]
pub struct ScriptedPage {
    /// The display list after scripts ran (mutated DOM + restyled).
    pub display_list: DisplayList,
    /// The painted canvas, encoded as PNG.
    pub png: Vec<u8>,
    /// HTML parse errors (recovered from, not fatal).
    pub parse_errors: Vec<String>,
    /// Script errors (each inline script's exception, if any). Scripts
    /// are isolated: a failing script does not stop the page pipeline.
    pub script_errors: Vec<String>,
    /// The canvas size in CSS pixels.
    pub canvas: Size,
}

/// Collects the source text of every inline `<script>` element in
/// document order. External scripts (`src=...`) fail loudly when
/// encountered: the engine has no network stack yet (Phase 7).
pub(crate) fn inline_scripts(tree: &Tree) -> std::result::Result<Vec<String>, rustium_core::Error> {
    let mut scripts = Vec::new();
    for node in tree.descendants(tree.document()) {
        if tree
            .element(node)
            .is_some_and(|element| element.local_name == "script")
        {
            if tree.attribute(node, "src").is_some() {
                return Err(rustium_core::Error::NotImplemented(
                    "external scripts (script src=...); inline scripts only in Phase 6",
                ));
            }
            let text: String = tree
                .children(node)
                .iter()
                .filter_map(|&child| match tree.kind(child) {
                    NodeKind::Text(value) => Some(value.as_str()),
                    _ => None,
                })
                .collect();
            scripts.push(text);
        }
    }
    Ok(scripts)
}

/// Drops rules whose `@media` condition does not match the screen
/// medium at `viewport` (ADR-0063). The style cascade itself is
/// media-agnostic; sheet assembly points filter with this helper.
pub(crate) fn filter_media_rules(sheets: &mut [rustium_css::Stylesheet], viewport: Size) {
    for sheet in sheets.iter_mut() {
        sheet.rules.retain(|rule| {
            rule.media.iter().all(|condition| {
                rustium_css::media_matches(
                    condition,
                    rustium_css::MediaMedium::Screen,
                    viewport.width,
                    viewport.height,
                )
            })
        });
    }
}

/// Reads the first `<meta http-equiv="Content-Security-Policy">`
/// directive value. This is the only CSP source implemented in
/// Phase 8 (ADR-0014).
pub(crate) fn document_csp(tree: &Tree) -> CspPolicy {
    for node in tree.descendants(tree.document()) {
        if tree
            .element(node)
            .is_some_and(|element| element.local_name == "meta")
            && tree
                .attribute(node, "http-equiv")
                .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
        {
            return CspPolicy::from_meta(tree.attribute(node, "content").unwrap_or_default());
        }
    }
    CspPolicy::default()
}

/// Effective document base URL (ADR-0061): the first `<base>`
/// element with an `href` attribute in tree order, resolved against
/// `fallback` (the final document URL for fetched documents). Later
/// `<base>` elements are ignored, matching the HTML standard; an
/// unparseable first href falls back to `fallback`. Without any
/// `<base>`, returns `fallback`; without a fallback only an absolute
/// href resolves.
pub(crate) fn document_base_url(tree: &Tree, fallback: Option<&str>) -> Option<String> {
    for node in tree.descendants(tree.document()) {
        if tree
            .element(node)
            .is_none_or(|element| element.local_name != "base")
        {
            continue;
        }
        let Some(href) = tree.attribute(node, "href") else {
            continue;
        };
        let href = href.trim();
        let resolved = match fallback {
            Some(base) => url::Url::parse(base)
                .ok()
                .and_then(|base| base.join(href).ok()),
            None => url::Url::parse(href).ok(),
        };
        return match resolved {
            Some(url) => Some(url.to_string()),
            None => fallback.map(str::to_owned),
        };
    }
    fallback.map(str::to_owned)
}

/// Resolves image sources without any automatic network access
/// (ADR-0017): `data:image/png;base64,...` and local paths relative to
/// a base directory. `http(s)` sources are rejected explicitly.
pub struct LocalImageResolver {
    /// Directory that relative `src` values are resolved against.
    pub base_dir: Option<std::path::PathBuf>,
    /// CSP checked before any decode.
    pub csp: CspPolicy,
    /// Document origin used for CSP `'self'` checks.
    pub document: Origin,
}

impl LocalImageResolver {
    fn allowed(&self, src: &str) -> std::result::Result<(), String> {
        if src.starts_with("data:") {
            if !self.csp.allows(CspDirective::Image, &self.document, None) {
                return Err("blocked by CSP: image".to_owned());
            }
            return Ok(());
        }
        if src.contains(':') {
            let target =
                Origin::parse(src).map_err(|error| format!("invalid image URL: {error}"))?;
            if !self
                .csp
                .allows(CspDirective::Image, &self.document, Some(&target))
            {
                return Err("blocked by CSP: image".to_owned());
            }
            return Err("network images are not fetched automatically".to_owned());
        }
        // Local paths must stay inside the document's base directory:
        // no absolute paths, no `..`, and canonicalize before reading.
        if !self.csp.allows(CspDirective::Image, &self.document, None) {
            return Err("blocked by CSP: image".to_owned());
        }
        let path = std::path::Path::new(src);
        if path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            return Err("image path escapes the document directory".to_owned());
        }
        let base = self
            .base_dir
            .as_ref()
            .ok_or_else(|| "no base directory for local images".to_owned())?;
        let base = base
            .canonicalize()
            .map_err(|error| format!("invalid base directory: {error}"))?;
        let joined = base.join(path);
        let canonical = joined
            .canonicalize()
            .map_err(|error| format!("resolving {}: {error}", joined.display()))?;
        if !canonical.starts_with(&base) {
            return Err("image path escapes the document directory".to_owned());
        }
        Ok(())
    }
}

impl rustium_layout::ImageResolver for LocalImageResolver {
    fn resolve(&self, src: &str) -> std::result::Result<rustium_image::ImageData, String> {
        self.allowed(src)?;
        let bytes = if let Some(payload) = src.strip_prefix("data:image/png;base64,") {
            decode_base64(payload).map_err(|error| format!("invalid base64 data URL: {error}"))?
        } else if !src.contains(':') {
            let path = match &self.base_dir {
                Some(dir) => dir.join(src),
                None => std::path::PathBuf::from(src),
            };
            std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))?
        } else {
            return Err("unsupported image source scheme".to_owned());
        };
        rustium_image::decode_image(&bytes).map_err(|error| error.to_string())
    }
}

pub(crate) fn decode_base64(input: &str) -> std::result::Result<Vec<u8>, String> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            b'=' => None,
            _ => Some(255), // validated below
        }
    }
    let mut output = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        if byte == b'=' {
            break;
        }
        let digit = value(byte)
            .filter(|value| *value < 64)
            .ok_or("invalid base64 digit")?;
        buffer = (buffer << 6) | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            // `bits < 8` here, so the shifted value is a byte.
            #[allow(clippy::cast_possible_truncation)]
            let byte = (buffer >> bits) as u8;
            output.push(byte);
            buffer &= (1u32 << bits) - 1;
        }
    }
    Ok(output)
}

/// Renders one HTML document through the full pipeline with inline
/// scripts (Phase 6, ADR-0012), enforcing the document CSP at the
/// script boundary (Phase 8, ADR-0012/0014).
///
/// # Errors
/// Returns [`rustium_core::Error`] for infrastructure failures (parse,
/// external scripts, PNG encoding).
pub fn render_page_with_scripts(html: &str, viewport: Size) -> Result<ScriptedPage> {
    render_page_with_scripts_and_security(html, viewport, &DocumentSecurity::local_file())
}

/// Renders a scripted page with an explicit document security context.
///
/// The caller supplies the navigation origin and any CSP response
/// headers; meta policies from the document are intersected with them
/// (ADR-0033). The v0.1.0 entry point remains a thin wrapper over this
/// function.
///
/// # Errors
/// Returns [`rustium_core::Error`] for infrastructure failures.
pub fn render_page_with_scripts_and_security(
    html: &str,
    viewport: Size,
    security: &DocumentSecurity,
) -> Result<ScriptedPage> {
    let parsed = rustium_html::parse_document(html)?;
    let security = security.clone().with_meta_csp(&document_csp(&parsed.tree));
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let mut runtime = ScriptRuntime::with_policy(Rc::clone(&state), security.dom_policy())?;
    let mut script_errors = Vec::new();
    for source in inline_scripts(&parsed.tree)? {
        if let Err(error) = runtime.execute(&source) {
            script_errors.push(error.to_string());
        }
    }
    // The load event fires after all inline scripts, matching the
    // simplest scriptable-page shape.
    let document = state.borrow().tree.document();
    let _ = runtime.dispatch_event(document, "load")?;
    let tree = runtime.tree();
    let mut parsed_after = parsed.clone();
    parsed_after.tree = tree.clone();
    let mut stylesheets = rustium_html::stylesheets_from_document(&parsed_after);
    filter_media_rules(&mut stylesheets, viewport);
    let style_tree = rustium_style::recalc_with_context(
        &tree,
        &stylesheets,
        rustium_style::ResolveContext {
            containing_width: viewport.width,
            containing_height: viewport.height,
        },
    );
    let display_list = rustium_layout::layout(&tree, &style_tree, viewport);
    let raster = rustium_renderer::Raster::try_paint(&display_list, viewport)?;
    let png = raster.encode_png()?;
    #[allow(clippy::cast_precision_loss)]
    let canvas = Size {
        width: raster.width() as f32,
        height: raster.height() as f32,
    };
    Ok(ScriptedPage {
        display_list,
        png,
        parse_errors: parsed.parse_errors,
        script_errors,
        canvas,
    })
}

/// Result of a page render with images (ADR-0017).
#[derive(Debug, Clone)]
pub struct ImagePage {
    /// The regular scripted-page result.
    pub page: ScriptedPage,
    /// Image sources that could not be resolved, with reasons.
    pub image_errors: Vec<rustium_layout::ImageError>,
}

/// Renders a scripted page and resolves `<img>` sources through
/// `resolver` (ADR-0017). No automatic network access is performed.
///
/// # Errors
/// Returns [`rustium_core::Error`] for infrastructure failures.
pub fn render_page_with_images(
    html: &str,
    viewport: Size,
    resolver: &dyn rustium_layout::ImageResolver,
) -> Result<ImagePage> {
    render_page_with_images_and_security(html, viewport, &DocumentSecurity::local_file(), resolver)
}

/// Renders a scripted page with images under an explicit security
/// context. The resolver remains caller-owned; use
/// [`DocumentSecurity::image_resolver`] to build one that enforces the
/// same CSP and origin.
///
/// # Errors
/// Returns [`rustium_core::Error`] for infrastructure failures.
pub fn render_page_with_images_and_security(
    html: &str,
    viewport: Size,
    security: &DocumentSecurity,
    resolver: &dyn rustium_layout::ImageResolver,
) -> Result<ImagePage> {
    let parsed = rustium_html::parse_document(html)?;
    let security = security.clone().with_meta_csp(&document_csp(&parsed.tree));
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let mut runtime = ScriptRuntime::with_policy(Rc::clone(&state), security.dom_policy())?;
    let mut script_errors = Vec::new();
    for source in inline_scripts(&parsed.tree)? {
        if let Err(error) = runtime.execute(&source) {
            script_errors.push(error.to_string());
        }
    }
    let document = state.borrow().tree.document();
    let _ = runtime.dispatch_event(document, "load")?;
    let tree = runtime.tree();
    let mut parsed_after = parsed.clone();
    parsed_after.tree = tree.clone();
    let mut stylesheets = rustium_html::stylesheets_from_document(&parsed_after);
    filter_media_rules(&mut stylesheets, viewport);
    let style_tree = rustium_style::recalc_with_context(
        &tree,
        &stylesheets,
        rustium_style::ResolveContext {
            containing_width: viewport.width,
            containing_height: viewport.height,
        },
    );
    let mut image_errors = Vec::new();
    let display_list = rustium_layout::layout_with_images(
        &tree,
        &style_tree,
        viewport,
        resolver,
        &mut image_errors,
    );
    let raster = rustium_renderer::Raster::try_paint(&display_list, viewport)?;
    let png = raster.encode_png()?;
    #[allow(clippy::cast_precision_loss)]
    let canvas = Size {
        width: raster.width() as f32,
        height: raster.height() as f32,
    };
    Ok(ImagePage {
        page: ScriptedPage {
            display_list,
            png,
            parse_errors: parsed.parse_errors,
            script_errors,
            canvas,
        },
        image_errors,
    })
}

/// Returns a description of the assembled engine.
///
/// This is the facade's identity entry point: it proves that the shell
/// links the engine foundation and can be consumed by a binary (see
/// `apps/rustium-test-browser`).
#[must_use]
pub fn engine_info() -> EngineInfo {
    EngineInfo::current()
}

#[cfg(test)]
mod tests {
    use rustium_layout::ImageResolver as _;

    use super::*;

    #[test]
    fn local_image_resolver_rejects_path_escape() {
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let dir = std::env::temp_dir().join(format!("rustium-image-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("pixel.png"), decode_base64(PNG).expect("base64"))
            .expect("write fixture");
        let resolver = LocalImageResolver {
            base_dir: Some(dir.clone()),
            csp: CspPolicy::default(),
            document: Origin::parse("http://localhost").expect("origin"),
        };
        assert!(resolver.resolve("pixel.png").is_ok());
        assert!(resolver.resolve("../escape.png").is_err());
        assert!(resolver.resolve("/etc/passwd").is_err());
        assert!(resolver.resolve("http://example.com/x.png").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn document_base_url_first_base_wins_and_falls_back() {
        let parsed = rustium_html::parse_document(
            "<html><head><base href=\"/other/\"><base href=\"/ignored/\"></head></html>",
        )
        .expect("parse");
        assert_eq!(
            document_base_url(&parsed.tree, Some("https://example.com/a/b.html")).as_deref(),
            Some("https://example.com/other/")
        );

        let parsed = rustium_html::parse_document("<html><body>text</body></html>").expect("parse");
        assert_eq!(
            document_base_url(&parsed.tree, Some("https://example.com/a/b.html")).as_deref(),
            Some("https://example.com/a/b.html")
        );

        let parsed =
            rustium_html::parse_document("<html><head><base href=\"http://[::1\"></head></html>")
                .expect("parse");
        assert_eq!(
            document_base_url(&parsed.tree, Some("https://example.com/a/b.html")).as_deref(),
            Some("https://example.com/a/b.html")
        );
        assert_eq!(document_base_url(&parsed.tree, None), None);

        let parsed = rustium_html::parse_document(
            "<html><head><base href=\"https://cdn.example/assets/\"></head></html>",
        )
        .expect("parse");
        assert_eq!(
            document_base_url(&parsed.tree, None).as_deref(),
            Some("https://cdn.example/assets/")
        );
    }

    #[test]
    fn engine_info_is_reported() {
        let info = engine_info();
        assert_eq!(info.version.to_string(), VERSION);
    }

    #[test]
    fn renders_a_document_end_to_end() {
        let page = render_page(
            "<!DOCTYPE html><html><body><p style-color-marker></p></body></html>",
            Size {
                width: 100.0,
                height: 50.0,
            },
        )
        .expect("render");
        assert_eq!(page.canvas.width, 100.0);
        assert_eq!(
            page.png[..8],
            [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
    }

    #[test]
    fn styled_document_renders_content() {
        let page = render_page(
            "<!DOCTYPE html><html><head><style>p { color: red; }</style></head><body><p>Hello</p></body></html>",
            Size { width: 200.0, height: 100.0 },
        )
        .expect("render");
        assert_eq!(page.parse_errors, [] as [std::string::String; 0]);
        assert!(page.display_list.items.iter().any(
            |item| matches!(item, rustium_layout::DisplayItem::Text { text, .. } if text == "Hello")
        ));
    }

    #[test]
    fn inline_script_mutates_the_display_list() {
        let page = render_page_with_scripts(
            "<!DOCTYPE html><html><body><p id=\"target\">before</p>\
             <script>document.getElementById('target').textContent = 'after script';</script>\
             </body></html>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("scripted render");
        assert!(page.script_errors.is_empty(), "{:?}", page.script_errors);
        assert!(
            page.display_list.items.iter().any(
                |item| matches!(item, rustium_layout::DisplayItem::Text { text, .. }
                    if text == "after script")
            ),
            "script-mutated text must reach the display list"
        );
        assert!(page.png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn inline_style_from_script_reaches_the_display_list() {
        let page = render_page_with_scripts(
            "<!DOCTYPE html><html><body><div id=\"box\">x</div>\
             <script>document.getElementById('box').style.backgroundColor = 'red';</script>\
             </body></html>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("scripted render");
        assert!(page.script_errors.is_empty(), "{:?}", page.script_errors);
        assert!(
            page.display_list.items.iter().any(|item| {
                matches!(
                    item,
                    rustium_layout::DisplayItem::Rect { color, .. }
                        if *color == rustium_css::Color { r: 255, g: 0, b: 0, a: 255 }
                )
            }),
            "inline style must affect painted geometry"
        );
    }

    #[test]
    fn percentage_and_min_max_widths_reach_layout() {
        let page = render_page(
            "<!DOCTYPE html><html><head><style>\
             #min { width: 10px; min-width: 120px; background-color: red; } \
             #max { width: 200px; max-width: 50px; background-color: blue; } \
             </style></head><body><div id=\"min\">a</div><div id=\"max\">b</div></body></html>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("static render");
        let widths: Vec<f32> = page
            .display_list
            .items
            .iter()
            .filter_map(|item| {
                if let rustium_layout::DisplayItem::Rect { rect, .. } = item
                    && rect.w > 0.0
                {
                    Some(rect.w)
                } else {
                    None
                }
            })
            .collect();
        assert!(
            widths.iter().any(|&width| (width - 120.0).abs() < 1.0),
            "{widths:?}"
        );
        assert!(
            widths.iter().any(|&width| (width - 50.0).abs() < 1.0),
            "{widths:?}"
        );
    }

    #[test]
    fn inline_script_can_create_and_append_elements() {
        let page = render_page_with_scripts(
            "<!DOCTYPE html><html><body><div id=\"host\"></div>\
             <script>var p = document.createElement('p'); p.textContent = 'injected'; \
             document.getElementById('host').appendChild(p);</script>\
             </body></html>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("scripted render");
        assert!(page.script_errors.is_empty(), "{:?}", page.script_errors);
        assert!(page.display_list.items.iter().any(
            |item| matches!(item, rustium_layout::DisplayItem::Text { text, .. } if text == "injected")
        ));
    }

    #[test]
    fn script_exceptions_are_reported_not_swallowed() {
        let page = render_page_with_scripts(
            "<!DOCTYPE html><html><body><p>before</p>\
             <script>null.field;</script></body></html>",
            Size {
                width: 100.0,
                height: 50.0,
            },
        )
        .expect("scripted render");
        assert_eq!(page.script_errors.len(), 1);
        assert_ne!(page.script_errors[0], "");
    }

    #[test]
    fn flex_page_reaches_display_list() {
        let page = render_page(
            "<!DOCTYPE html><html><head><style>.row{display:flex;justify-content:space-between}</style>\
             </head><body><div class=\"row\"><div>left</div><div>right</div></div></body></html>",
            Size {
                width: 300.0,
                height: 100.0,
            },
        )
        .expect("flex render");
        let positions: Vec<(String, f32)> = page
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                rustium_layout::DisplayItem::Text { text, x, .. } => Some((text.clone(), *x)),
                rustium_layout::DisplayItem::Rect { .. }
                | rustium_layout::DisplayItem::Image { .. }
                | rustium_layout::DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0].0, "left");
        assert_eq!(positions[1].0, "right");
        assert!(positions[1].1 > positions[0].1);
        assert!(page.png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn grid_page_reaches_display_list() {
        let page = render_page(
            "<!DOCTYPE html><html><head><style>.g{display:grid;grid-template-columns:repeat(2,1fr)}</style>\
             </head><body><div class=\"g\"><div>a</div><div>b</div><div>c</div></div></body></html>",
            Size {
                width: 300.0,
                height: 100.0,
            },
        )
        .expect("grid render");
        let positions: Vec<(String, f32, f32)> = page
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                rustium_layout::DisplayItem::Text { text, x, y, .. } => {
                    Some((text.clone(), *x, *y))
                }
                rustium_layout::DisplayItem::Rect { .. }
                | rustium_layout::DisplayItem::Image { .. }
                | rustium_layout::DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert_eq!(positions.len(), 3);
        assert_eq!(positions[0].2, positions[1].2);
        assert!(positions[2].2 > positions[0].2);
        assert!(page.png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn csp_meta_blocks_inline_script() {
        let page = render_page_with_scripts(
            "<!DOCTYPE html><html><head><meta http-equiv=\"Content-Security-Policy\" \
             content=\"script-src 'none'\"></head><body><p id=\"t\">before</p>\
             <script>document.getElementById('t').textContent = 'blocked';</script>\
             </body></html>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("scripted render");
        assert_eq!(page.script_errors.len(), 1);
        assert!(page.script_errors[0].contains("blocked by CSP"));
        assert!(page.display_list.items.iter().any(
            |item| matches!(item, rustium_layout::DisplayItem::Text { text, .. } if text == "before")
        ));
    }

    #[test]
    fn csp_response_header_blocks_inline_script() {
        let html = "<!DOCTYPE html><html><body><p id=\"t\">before</p>\
                    <script>document.getElementById('t').textContent = 'leaked';</script>\
                    </body></html>";
        let security = DocumentSecurity::local_file().with_response_headers(&[(
            "content-security-policy".to_owned(),
            "script-src 'none'".to_owned(),
        )]);
        let page = render_page_with_scripts_and_security(
            html,
            Size {
                width: 200.0,
                height: 100.0,
            },
            &security,
        )
        .expect("scripted render");
        assert_eq!(page.script_errors.len(), 1);
        assert!(page.script_errors[0].contains("blocked by CSP"));
        assert!(page.display_list.items.iter().any(
            |item| matches!(item, rustium_layout::DisplayItem::Text { text, .. } if text == "before")
        ));
    }

    #[test]
    fn csp_header_intersects_with_meta() {
        let html = "<!DOCTYPE html><html><head><meta http-equiv=\"Content-Security-Policy\" \
                    content=\"script-src 'self'\"></head><body>\
                    <script>document.body.textContent = 'ran';</script></body></html>";
        let security = DocumentSecurity::local_file().with_response_headers(&[(
            "Content-Security-Policy".to_owned(),
            "script-src 'none'".to_owned(),
        )]);
        let page = render_page_with_scripts_and_security(
            html,
            Size {
                width: 200.0,
                height: 100.0,
            },
            &security,
        )
        .expect("scripted render");
        assert_eq!(page.script_errors.len(), 1);
    }

    #[test]
    fn distinct_origins_keep_separate_realm_and_storage_partition() {
        let a = DocumentSecurity::local_file()
            .with_origin(Origin::parse("http://a.example").expect("origin"));
        let b = DocumentSecurity::local_file()
            .with_origin(Origin::parse("http://b.example").expect("origin"))
            .with_block_third_party(true);
        assert_ne!(a.storage_partition(), b.storage_partition());

        let tree_a = rustium_html::parse_document("<a id=\"t\">a</a>")
            .expect("parse")
            .tree;
        let tree_b = rustium_html::parse_document("<a id=\"t\">b</a>")
            .expect("parse")
            .tree;
        let state_a = Rc::new(RefCell::new(DomState::new(tree_a)));
        let state_b = Rc::new(RefCell::new(DomState::new(tree_b)));
        let mut runtime_a =
            ScriptRuntime::with_policy(Rc::clone(&state_a), a.dom_policy()).expect("runtime a");
        let mut runtime_b =
            ScriptRuntime::with_policy(Rc::clone(&state_b), b.dom_policy()).expect("runtime b");

        runtime_a.execute("var secret = 42;").expect("script a");
        runtime_b
            .execute(
                "if (typeof secret !== 'undefined') { throw new Error('cross-document leak'); }",
            )
            .expect("no cross-document state");
        let error = runtime_b
            .execute("document.getElementById('t').setAttribute('href', 'http://a.example/');")
            .unwrap_err();
        assert!(error.to_string().contains("blocked"), "{error}");
    }

    #[test]
    fn external_scripts_fail_loudly() {
        let error = render_page_with_scripts(
            "<!DOCTYPE html><html><body><script src=\"remote.js\"></script></body></html>",
            Size {
                width: 100.0,
                height: 50.0,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("not implemented"));
    }
}
