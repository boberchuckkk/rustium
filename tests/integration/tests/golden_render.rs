//! Golden-image integration tests: full pipeline, fixture HTML in,
//! pixel-identical PNG out.
//!
//! The rendering path is deterministic by design (ADR-0005): integer
//! rasterization, no sub-pixel sampling, no threading in the paint path.
//! When an intentional rendering change breaks these tests, regenerate
//! the expected images with
//! `cargo run -p rustium-test-browser -- render <fixture> <expected.png> 200 150`
//! and review the diff visually before committing.

use std::path::PathBuf;

use rustium_shell::render_page;

/// The integration crate root (fixtures and expected images live in
/// sibling directories).
fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Renders a fixture at the golden viewport and compares PNG bytes
/// exactly.
fn assert_golden(fixture: &str) {
    let root = crate_root();
    let html =
        std::fs::read_to_string(root.join("fixtures").join(fixture)).expect("fixture readable");
    let expected = std::fs::read(
        root.join("tests")
            .join("expected")
            .join(fixture.replace(".html", ".png")),
    )
    .expect("expected image readable");

    let page = render_page(
        &html,
        rustium_layout::Size {
            width: 200.0,
            height: 150.0,
        },
    )
    .expect("render");

    assert!(
        page.parse_errors.is_empty(),
        "fixture should be well-formed: {:?}",
        page.parse_errors
    );
    assert_eq!(
        page.png, expected,
        "rendered pixels differ from the golden image for {fixture}"
    );
}

#[test]
fn golden_hello() {
    assert_golden("hello.html");
}

#[test]
fn golden_colors() {
    assert_golden("colors.html");
}

#[test]
fn golden_wrapping() {
    assert_golden("wrapping.html");
}

#[test]
fn golden_inline() {
    assert_golden("inline.html");
}
