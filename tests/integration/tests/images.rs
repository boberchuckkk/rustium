//! Phase 9 image integration gate (ADR-0017): decoded images reach
//! the display list, local/data sources are supported, and network
//! sources are rejected without any request.

use rustium_html::{parse_document, stylesheets_from_document};
use rustium_image::ImageData;
use rustium_layout::{DisplayItem, ImageError, ImageResolver, Size};
use rustium_security::{CspPolicy, Origin};
use rustium_shell::{LocalImageResolver, render_page_with_images};
use rustium_style::recalc;

struct Fixed(ImageData);

impl ImageResolver for Fixed {
    fn resolve(&self, _src: &str) -> Result<ImageData, String> {
        Ok(self.0.clone())
    }
}

fn image() -> ImageData {
    ImageData::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128]).expect("2x1 image")
}

fn count_images(list: &rustium_layout::DisplayList) -> usize {
    list.items
        .iter()
        .filter(|item| matches!(item, DisplayItem::Image { .. }))
        .count()
}

#[test]
fn image_reaches_display_list_and_png() {
    let resolver = Fixed(image());
    let result = render_page_with_images(
        "<!DOCTYPE html><html><body><p>before</p><img src=\"x.png\"></body></html>",
        Size {
            width: 120.0,
            height: 80.0,
        },
        &resolver,
    )
    .expect("render with images");
    assert!(result.image_errors.is_empty(), "{:?}", result.image_errors);
    assert_eq!(count_images(&result.page.display_list), 1);
    assert!(result.page.png.starts_with(&[0x89, b'P', b'N', b'G']));
}

#[test]
fn data_url_png_is_decoded_without_network() {
    // 1x1 red PNG, base64 encoded (a standard data URL body).
    let html = concat!(
        "<!DOCTYPE html><html><body><img src=\"data:image/png;base64,",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8",
        "z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==\"></body></html>"
    );
    let resolver = LocalImageResolver {
        base_dir: None,
        csp: CspPolicy::default(),
        document: Origin::parse("http://localhost").expect("origin"),
    };
    let result = render_page_with_images(
        html,
        Size {
            width: 40.0,
            height: 40.0,
        },
        &resolver,
    )
    .expect("data URL render");
    assert!(result.image_errors.is_empty(), "{:?}", result.image_errors);
    assert_eq!(count_images(&result.page.display_list), 1);
}

#[test]
fn network_image_source_is_rejected_without_fetching() {
    let resolver = LocalImageResolver {
        base_dir: None,
        csp: CspPolicy::default(),
        document: Origin::parse("http://localhost").expect("origin"),
    };
    let result = render_page_with_images(
        "<!DOCTYPE html><html><body><img src=\"http://127.0.0.1:9/x.png\"></body></html>",
        Size {
            width: 40.0,
            height: 40.0,
        },
        &resolver,
    )
    .expect("render (network source rejected at resolver)");
    assert_eq!(result.image_errors.len(), 1);
    assert!(result.image_errors[0].reason.contains("not fetched"));
    assert_eq!(count_images(&result.page.display_list), 0);
}

#[test]
fn csp_img_src_none_blocks_image_before_decode() {
    let resolver = LocalImageResolver {
        base_dir: None,
        csp: CspPolicy::from_meta("img-src 'none'"),
        document: Origin::parse("http://localhost").expect("origin"),
    };
    let result = render_page_with_images(
        "<!DOCTYPE html><html><body><img src=\"data:image/png;base64,x\"></body></html>",
        Size {
            width: 40.0,
            height: 40.0,
        },
        &resolver,
    )
    .expect("render (CSP blocked)");
    assert_eq!(result.image_errors.len(), 1);
    assert!(result.image_errors[0].reason.contains("blocked by CSP"));
    assert_eq!(count_images(&result.page.display_list), 0);
}

#[test]
fn image_layout_reports_geometry() {
    let parsed =
        parse_document("<!DOCTYPE html><html><body><img src=\"a.png\"><p>text</p></body></html>")
            .expect("parse");
    let sheets = stylesheets_from_document(&parsed);
    let styles = recalc(&parsed.tree, &sheets);
    let mut errors = Vec::<ImageError>::new();
    let list = rustium_layout::layout_with_images(
        &parsed.tree,
        &styles,
        Size {
            width: 100.0,
            height: 100.0,
        },
        &Fixed(image()),
        &mut errors,
    );
    let image_rect = list.items.iter().find_map(|item| match item {
        DisplayItem::Image { rect, .. } => Some(*rect),
        _ => None,
    });
    assert!(image_rect.is_some(), "image rect present");
    assert_eq!(image_rect.unwrap().w, 2.0);
    assert_eq!(image_rect.unwrap().h, 1.0);
}
