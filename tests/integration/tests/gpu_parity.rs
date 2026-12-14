//! GPU/software parity tests (Phase 5, ADR-0010): the `wgpu` compute
//! compositor must paint byte-identical pixels to the software raster
//! for the same display list. The gate is exact — no tolerance.

use std::fmt::Write as _;

use rustium_html::{parse_document, stylesheets_from_document};
use rustium_image::ImageData;
use rustium_layout::{DisplayItem, ImageError, ImageResolver, Size};
use rustium_renderer::{GpuRenderer, Raster};
use rustium_shell::render_page;
use rustium_style::recalc;

/// The parity viewport (the golden-image viewport).
const GOLDEN_VIEWPORT: Size = Size {
    width: 200.0,
    height: 150.0,
};

/// Renders one fixture through the shared pipeline and asserts the GPU
/// compositor produced the exact same RGBA bytes as the software raster.
fn assert_gpu_parity(fixture: &str) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let html =
        std::fs::read_to_string(root.join("fixtures").join(fixture)).expect("fixture readable");

    let page = render_page(&html, GOLDEN_VIEWPORT).expect("render");
    assert!(
        page.parse_errors.is_empty(),
        "fixture should be well-formed: {:?}",
        page.parse_errors
    );

    // The GPU renderer construction fails loudly without an adapter —
    // there is no fallback path (ADR-0010), so this test needs a GPU.
    let mut gpu = GpuRenderer::headless().expect("GPU adapter available");
    let frame = gpu
        .paint(&page.display_list, GOLDEN_VIEWPORT)
        .expect("gpu paint");
    let software = Raster::paint(&page.display_list, GOLDEN_VIEWPORT);

    assert_eq!(
        frame.width,
        software.width(),
        "canvas width differs ({fixture})"
    );
    assert_eq!(
        frame.height,
        software.height(),
        "canvas height differs ({fixture})"
    );
    assert_eq!(
        frame.pixels,
        software.pixels(),
        "GPU pixels differ from software pixels for {fixture}"
    );
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_hello() {
    assert_gpu_parity("hello.html");
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_colors() {
    assert_gpu_parity("colors.html");
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_wrapping() {
    assert_gpu_parity("wrapping.html");
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_inline() {
    assert_gpu_parity("inline.html");
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_synthetic_100_blocks() {
    // A dense synthetic page (the benchmark-corpus shape): rects and
    // wrapped text lines, well beyond the golden fixtures' coverage.
    let mut html = String::from(
        "<!DOCTYPE html><html><head><style>\
         h2 { color: #204060; font-size: 20px; } \
         p.body { color: black; margin: 2px 0; } \
         .boxed { background-color: #eef2f7; padding: 2px; }\
         </style></head><body>",
    );
    for index in 0..100 {
        let _ = write!(
            &mut html,
            "<div class=\"boxed\"><h2>Section {index} heading</h2>\
             <p class=\"body\">Paragraph {index} with enough words to wrap at a narrow viewport, \
             exercising the greedy line-breaking path.</p></div>"
        );
    }
    html.push_str("</body></html>");
    let viewport = Size {
        width: 320.0,
        height: 480.0,
    };
    let parsed = rustium_html::parse_document(&html).expect("parse");
    let sheets = rustium_html::stylesheets_from_document(&parsed);
    let styles = rustium_style::recalc(&parsed.tree, &sheets);
    let list = rustium_layout::layout(&parsed.tree, &styles, viewport);

    let mut gpu = GpuRenderer::headless().expect("GPU adapter available");
    let frame = gpu.paint(&list, viewport).expect("gpu paint");
    let software = Raster::paint(&list, viewport);

    assert_eq!(frame.width, software.width());
    assert_eq!(frame.height, software.height());
    assert_eq!(
        frame.pixels,
        software.pixels(),
        "GPU pixels differ from software pixels for the synthetic corpus"
    );
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_scrolled_overflow() {
    let html = "<!DOCTYPE html><html><head><style>\
        .box { position: relative; width: 80px; height: 30px; overflow: auto; } \
        .child { width: 60px; height: 100px; background-color: red; }\
        </style></head><body><div class=\"box\"><div class=\"child\">x</div></div></body></html>";
    let parsed = parse_document(html).expect("parse");
    let sheets = stylesheets_from_document(&parsed);
    let styles = recalc(&parsed.tree, &sheets);
    let mut list = rustium_layout::layout(&parsed.tree, &styles, GOLDEN_VIEWPORT);
    let node = list.scroll[0].node;
    assert!(list.scroll_by(node, 0.0, 20.0));

    let mut gpu = GpuRenderer::headless().expect("GPU adapter available");
    let frame = gpu.paint(&list, GOLDEN_VIEWPORT).expect("gpu paint");
    let software = Raster::paint(&list, GOLDEN_VIEWPORT);
    assert_eq!(frame.pixels, software.pixels(), "scrolled parity");
}

/// A deterministic test image: 3x2 RGBA with varied alpha, including a
/// fully transparent pixel (exercises the integer blend's no-op case).
fn test_image() -> ImageData {
    ImageData::from_rgba(
        3,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 10, 20, 30, 0, 200, 100, 50, 200, 90,
            80, 70, 255,
        ],
    )
    .expect("test image")
}

struct FixedImage(ImageData);

impl ImageResolver for FixedImage {
    fn resolve(&self, _src: &str) -> Result<ImageData, String> {
        Ok(self.0.clone())
    }
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_image_blits() {
    let html = "<!DOCTYPE html><html><body>\
        <img src=\"fixed.png\"><p>after image</p></body></html>";
    let viewport = Size {
        width: 120.0,
        height: 80.0,
    };
    let parsed = parse_document(html).expect("parse");
    let sheets = stylesheets_from_document(&parsed);
    let styles = recalc(&parsed.tree, &sheets);
    let mut errors = Vec::<ImageError>::new();
    let list = rustium_layout::layout_with_images(
        &parsed.tree,
        &styles,
        viewport,
        &FixedImage(test_image()),
        &mut errors,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        list.items
            .iter()
            .any(|item| matches!(item, DisplayItem::Image { .. })),
        "the image must reach the display list"
    );
    let mut gpu = GpuRenderer::headless().expect("GPU adapter available");
    let frame = gpu.paint(&list, viewport).expect("gpu paint");
    let software = Raster::paint(&list, viewport);
    assert_eq!(frame.pixels, software.pixels(), "image GPU/software parity");
}

#[test]
#[ignore = "requires a wgpu adapter; run with --ignored"]
fn gpu_parity_svg() {
    // Inline SVG (fill rect, stroked circle, path, viewBox scaling)
    // must paint byte-identical on both backends (ADR-0051).
    let html = "<!DOCTYPE html><html><body>\
        <p>before</p>\
        <svg width=\"120\" height=\"80\" viewBox=\"0 0 60 40\">\
        <rect x=\"2\" y=\"2\" width=\"20\" height=\"12\" fill=\"red\"/>\
        <circle cx=\"45\" cy=\"20\" r=\"8\" fill=\"none\" stroke=\"blue\" stroke-width=\"2\"/>\
        <path d=\"M5 30 L25 30 L15 38 Z\" fill=\"green\" opacity=\"0.8\"/>\
        </svg><p>after</p></body></html>";
    let viewport = Size {
        width: 200.0,
        height: 150.0,
    };
    let parsed = parse_document(html).expect("parse");
    let sheets = stylesheets_from_document(&parsed);
    let styles = recalc(&parsed.tree, &sheets);
    let list = rustium_layout::layout(&parsed.tree, &styles, viewport);
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    assert!(
        list.items
            .iter()
            .any(|item| matches!(item, DisplayItem::Vector { .. })),
        "the SVG must reach the display list as vector geometry"
    );
    let mut gpu = GpuRenderer::headless().expect("GPU adapter available");
    let frame = gpu.paint(&list, viewport).expect("gpu paint");
    let software = Raster::paint(&list, viewport);
    assert_eq!(frame.width, software.width());
    assert_eq!(frame.height, software.height());
    assert_eq!(frame.pixels, software.pixels(), "SVG GPU/software parity");
}
