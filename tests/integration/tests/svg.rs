//! P5 SVG integration gate (ADR-0051): inline `<svg>` reaches the
//! display list as vector geometry, paints through the shared
//! rasterizer, and unsupported content fails loudly via diagnostics.

use rustium_layout::{DisplayItem, Rect, Size};

fn render(
    html: &str,
    viewport: (f32, f32),
) -> (rustium_layout::DisplayList, rustium_renderer::Raster) {
    let parsed = rustium_html::parse_document(html).expect("parse");
    let stylesheets = rustium_html::stylesheets_from_document(&parsed);
    let style_tree = rustium_style::recalc(&parsed.tree, &stylesheets);
    let viewport = Size {
        width: viewport.0,
        height: viewport.1,
    };
    let list = rustium_layout::layout(&parsed.tree, &style_tree, viewport);
    let raster = rustium_renderer::Raster::paint(&list, viewport);
    (list, raster)
}

fn vector_rects(list: &rustium_layout::DisplayList) -> Vec<Rect> {
    list.items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Vector { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect()
}

// Test helper: callers pass small in-bounds coordinates derived from
// layout rects, so the float-to-index casts are exact.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pixel(raster: &rustium_renderer::Raster, x: f32, y: f32) -> [u8; 4] {
    let xi = x as usize;
    let yi = y as usize;
    let index = (yi * raster.width() as usize + xi) * 4;
    let pixels = raster.pixels();
    [
        pixels[index],
        pixels[index + 1],
        pixels[index + 2],
        pixels[index + 3],
    ]
}

#[test]
fn svg_rect_reaches_display_list_and_pixels() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"40\" height=\"30\">\
        <rect x=\"5\" y=\"5\" width=\"20\" height=\"10\" fill=\"red\"/>\
        </svg></body></html>";
    let (list, raster) = render(html, (120.0, 80.0));
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    let rects = vector_rects(&list);
    assert_eq!(rects.len(), 1);
    let rect = rects[0];
    assert_eq!((rect.w, rect.h), (40.0, 30.0));
    // Inside the red rect (svg-local 10, 8).
    assert_eq!(
        pixel(&raster, rect.x + 10.0, rect.y + 8.0),
        [255, 0, 0, 255]
    );
    // Inside the viewport but outside the rect: canvas white.
    assert_eq!(
        pixel(&raster, rect.x + 35.0, rect.y + 25.0),
        [255, 255, 255, 255]
    );
}

#[test]
fn svg_default_size_is_300x150() {
    let html = "<!DOCTYPE html><html><body><svg>\
        <rect x=\"0\" y=\"0\" width=\"10\" height=\"10\"/></svg></body></html>";
    let (list, _) = render(html, (400.0, 200.0));
    let rects = vector_rects(&list);
    assert_eq!(rects.len(), 1);
    assert_eq!((rects[0].w, rects[0].h), (300.0, 150.0));
}

#[test]
fn svg_viewbox_scales_geometry() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"100\" height=\"100\" viewBox=\"0 0 10 10\">\
        <rect x=\"2\" y=\"2\" width=\"3\" height=\"3\" fill=\"blue\"/>\
        </svg></body></html>";
    let (list, raster) = render(html, (160.0, 120.0));
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    let rect = vector_rects(&list)[0];
    // viewBox (3, 3) maps to viewport (30, 30).
    assert_eq!(
        pixel(&raster, rect.x + 30.0, rect.y + 30.0),
        [0, 0, 255, 255]
    );
    assert_eq!(
        pixel(&raster, rect.x + 10.0, rect.y + 10.0),
        [255, 255, 255, 255]
    );
}

#[test]
fn svg_path_and_group_transform_paint() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"60\" height=\"40\">\
        <g transform=\"translate(10 5)\">\
        <path d=\"M0 0 L20 0 L20 10 Z\" fill=\"green\"/>\
        </g></svg></body></html>";
    let (list, raster) = render(html, (120.0, 80.0));
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    let rect = vector_rects(&list)[0];
    // Triangle interior near local (16, 2) after translation.
    assert_eq!(
        pixel(&raster, rect.x + 26.0, rect.y + 7.0),
        [0, 128, 0, 255]
    );
    // Above the diagonal (local (2, 8) after translation) is outside.
    assert_eq!(
        pixel(&raster, rect.x + 12.0, rect.y + 13.0),
        [255, 255, 255, 255]
    );
}

#[test]
fn svg_stroke_paints_line() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"60\" height=\"20\">\
        <line x1=\"5\" y1=\"10\" x2=\"55\" y2=\"10\" stroke=\"black\" stroke-width=\"3\" fill=\"none\"/>\
        </svg></body></html>";
    let (list, raster) = render(html, (120.0, 60.0));
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    let rect = vector_rects(&list)[0];
    assert_eq!(pixel(&raster, rect.x + 30.0, rect.y + 10.0), [0, 0, 0, 255]);
    assert_eq!(
        pixel(&raster, rect.x + 30.0, rect.y + 18.0),
        [255, 255, 255, 255]
    );
}

#[test]
fn svg_unsupported_text_is_loud_but_siblings_paint() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"60\" height=\"40\">\
        <text x=\"5\" y=\"20\">hi</text>\
        <rect x=\"5\" y=\"5\" width=\"10\" height=\"10\" fill=\"red\"/>\
        </svg></body></html>";
    let (list, raster) = render(html, (120.0, 80.0));
    assert!(
        list.svg_diagnostics.iter().any(|d| d.contains("text")),
        "{:?}",
        list.svg_diagnostics
    );
    let rect = vector_rects(&list)[0];
    assert_eq!(
        pixel(&raster, rect.x + 10.0, rect.y + 10.0),
        [255, 0, 0, 255]
    );
}

#[test]
fn svg_paths_are_clipped_by_overflow_hidden_ancestor() {
    let html = "<!DOCTYPE html><html><body>\
        <div style=\"overflow: hidden; width: 20px; height: 20px;\">\
        <svg width=\"60\" height=\"40\">\
        <rect x=\"0\" y=\"0\" width=\"60\" height=\"40\" fill=\"red\"/>\
        </svg></div></body></html>";
    let (list, raster) = render(html, (120.0, 80.0));
    let rects = vector_rects(&list);
    assert_eq!(rects.len(), 1);
    let rect = rects[0];
    for item in &list.items {
        if let DisplayItem::Vector { paths, .. } = item {
            for path in paths {
                for subpath in &path.subpaths {
                    for point in &subpath.points {
                        assert!(
                            point.x <= rect.x + 20.0 + 0.001,
                            "point {point:?} escaped the 20px clip"
                        );
                        assert!(point.y <= rect.y + 20.0 + 0.001, "point {point:?}");
                    }
                }
            }
        }
    }
    // Inside the clip: red. Beyond it: white canvas.
    assert_eq!(
        pixel(&raster, rect.x + 10.0, rect.y + 10.0),
        [255, 0, 0, 255]
    );
    assert_eq!(
        pixel(&raster, rect.x + 40.0, rect.y + 10.0),
        [255, 255, 255, 255]
    );
}

#[test]
fn svg_nested_and_currentcolor() {
    let html = "<!DOCTYPE html><html><body>\
        <svg width=\"80\" height=\"40\" color=\"red\">\
        <rect x=\"5\" y=\"5\" width=\"10\" height=\"10\" fill=\"currentColor\"/>\
        </svg></body></html>";
    let (list, raster) = render(html, (140.0, 80.0));
    assert!(
        list.svg_diagnostics.is_empty(),
        "{:?}",
        list.svg_diagnostics
    );
    let rect = vector_rects(&list)[0];
    assert_eq!(
        pixel(&raster, rect.x + 10.0, rect.y + 10.0),
        [255, 0, 0, 255]
    );
}
