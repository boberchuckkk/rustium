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

use rustium_core::Result;
use rustium_dom::{NodeKind, Tree};
use rustium_layout::{DisplayList, Size};
use rustium_security::{CspPolicy, Origin};
use rustium_webapi::{DomPolicy, DomState, ScriptRuntime};
use std::cell::RefCell;
use std::rc::Rc;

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
    let stylesheets = rustium_html::stylesheets_from_document(&parsed);
    let style_tree = rustium_style::recalc(&parsed.tree, &stylesheets);
    let display_list = rustium_layout::layout(&parsed.tree, &style_tree, viewport);
    let raster = rustium_renderer::Raster::paint(&display_list, viewport);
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
fn inline_scripts(tree: &Tree) -> std::result::Result<Vec<String>, rustium_core::Error> {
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

/// Reads the first `<meta http-equiv="Content-Security-Policy">`
/// directive value. This is the only CSP source implemented in
/// Phase 8 (ADR-0014).
fn document_csp(tree: &Tree) -> CspPolicy {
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

/// The document origin used for `'self'` comparisons. Local files have
/// no real origin in the diagnostic path; they are treated as
/// `http://localhost` and this is documented in ADR-0014.
fn document_origin() -> Origin {
    Origin::parse("http://localhost").expect("valid diagnostic origin")
}

/// Renders one HTML document through the full pipeline with inline
/// scripts (Phase 6, ADR-0012), enforcing the document CSP at the
/// script boundary (Phase 8, ADR-0012/0014).
///
/// # Errors
/// Returns [`rustium_core::Error`] for infrastructure failures (parse,
/// external scripts, PNG encoding).
pub fn render_page_with_scripts(html: &str, viewport: Size) -> Result<ScriptedPage> {
    let parsed = rustium_html::parse_document(html)?;
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let csp = document_csp(&parsed.tree);
    let policy = DomPolicy {
        document: document_origin(),
        csp,
        block_third_party: false,
    };
    let mut runtime = ScriptRuntime::with_policy(Rc::clone(&state), policy)?;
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
    let stylesheets = rustium_html::stylesheets_from_document(&parsed_after);
    let style_tree = rustium_style::recalc(&tree, &stylesheets);
    let display_list = rustium_layout::layout(&tree, &style_tree, viewport);
    let raster = rustium_renderer::Raster::paint(&display_list, viewport);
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
    use super::*;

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
                rustium_layout::DisplayItem::Rect { .. } => None,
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
                rustium_layout::DisplayItem::Rect { .. } => None,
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
