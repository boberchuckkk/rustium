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
use rustium_layout::{DisplayList, Size};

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
}
