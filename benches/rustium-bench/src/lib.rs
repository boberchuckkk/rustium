//! Shared benchmark corpus for the `rustium-bench` benches.
//!
//! The synthetic document, its stylesheet and the viewport are defined
//! once here so `cpu` and `gpu` benches measure the *same* inputs and
//! their numbers stay comparable.

use std::fmt::Write as _;

use rustium_layout::Size;

/// The stylesheet embedded in the synthetic corpus (also benchmarked as
/// raw CSS parsing input).
pub const CORPUS_CSS: &str = "h2 { color: #204060; font-size: 20px; } \
                              p.body { color: black; margin: 2px 0; } \
                              .boxed { background-color: #eef2f7; padding: 2px; }";

/// The committed benchmark corpus: a synthetic 100-block page.
pub const CORPUS_BLOCKS: usize = 100;

/// The benchmark viewport (a small window keeps frame times measurable
/// per frame).
pub const VIEWPORT: Size = Size {
    width: 320.0,
    height: 480.0,
};

/// Builds one synthetic document with `blocks` block elements, each with
/// a heading line, a paragraph of wrapping text, and distinct classes so
/// selector matching and the cascade have real work to do.
#[must_use]
pub fn corpus(blocks: usize) -> String {
    let mut html = String::from("<!DOCTYPE html><html><head><style>");
    html.push_str(CORPUS_CSS);
    html.push_str("</style></head><body>");
    for index in 0..blocks {
        let _ = write!(
            html,
            "<div class=\"boxed\"><h2>Section {index} heading</h2>\
             <p class=\"body\">Paragraph {index} with enough words to wrap at a narrow viewport, \
             exercising the greedy line-breaking path.</p></div>"
        );
    }
    html.push_str("</body></html>");
    html
}
