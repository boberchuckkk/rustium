//! GPU/software parity tests (Phase 5, ADR-0010): the `wgpu` compute
//! compositor must paint byte-identical pixels to the software raster
//! for the same display list. The gate is exact — no tolerance.

use std::fmt::Write as _;

use rustium_layout::Size;
use rustium_renderer::{GpuRenderer, Raster};
use rustium_shell::render_page;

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
fn gpu_parity_hello() {
    assert_gpu_parity("hello.html");
}

#[test]
fn gpu_parity_colors() {
    assert_gpu_parity("colors.html");
}

#[test]
fn gpu_parity_wrapping() {
    assert_gpu_parity("wrapping.html");
}

#[test]
fn gpu_parity_inline() {
    assert_gpu_parity("inline.html");
}

#[test]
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
