//! CPU benchmarks: the text page pipeline.
//!
//! Measures each pipeline stage (HTML parse, stylesheet extraction +
//! CSS parse, style recalc, layout, raster paint), the Phase 4 text
//! primitives (measurement, whitespace, bidi groundwork, glyph
//! rasterization) over the shared synthetic document corpus. Rendering
//! is the software raster; the GPU path is benchmarked separately in
//! `gpu.rs` (Phase 5). Baseline numbers live in `docs/baselines/phase1.md`
//! (pipeline) and `docs/baselines/phase4.md` (text).
//!
// The `criterion_group!` macro generates undocumented helper functions;
// the noise is macro-internal, not ours.
#![allow(missing_docs)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use rustium_bench::{CORPUS_BLOCKS, CORPUS_CSS, VIEWPORT, corpus};

/// Locates the Nth block's `div` (a child of `body`) in a parsed
/// synthetic document.
fn nth_block(parsed: &rustium_html::ParsedDocument, index: usize) -> rustium_dom::NodeId {
    use rustium_dom::NodeKind;
    let tree = &parsed.tree;
    let html = *tree
        .children(tree.document())
        .iter()
        .find(|&&n| matches!(tree.kind(n), NodeKind::Element(_)))
        .expect("html element");
    let body = *tree
        .children(html)
        .iter()
        .find(|&&n| tree.element(n).is_some_and(|e| e.local_name == "body"))
        .expect("body element");
    *tree
        .children(body)
        .iter()
        .filter(|&&n| tree.element(n).is_some_and(|e| e.local_name == "div"))
        .nth(index)
        .expect("nth block")
}

/// Locates the paragraph inside a block.
fn block_paragraph(
    parsed: &rustium_html::ParsedDocument,
    block: rustium_dom::NodeId,
) -> rustium_dom::NodeId {
    *parsed
        .tree
        .children(block)
        .iter()
        .find(|&&n| parsed.tree.element(n).is_some_and(|e| e.local_name == "p"))
        .expect("paragraph")
}

/// Full pipeline: every stage, end to end.
fn bench_full_pipeline(c: &mut Criterion) {
    let html = corpus(CORPUS_BLOCKS);
    c.bench_function("cpu/full_pipeline/100_blocks", |b| {
        b.iter(|| {
            let page = rustium_shell::render_page(black_box(&html), VIEWPORT).expect("render");
            black_box(page.png.len());
        });
    });
}

/// Stage-isolated groups so regressions localize to a stage.
fn bench_stages(c: &mut Criterion) {
    let html = corpus(CORPUS_BLOCKS);
    let parsed = rustium_html::parse_document(&html).expect("parse");
    let sheets = rustium_html::stylesheets_from_document(&parsed);
    let tree = &parsed.tree;

    c.bench_function("cpu/parse_html/100_blocks", |b| {
        b.iter(|| rustium_html::parse_document(black_box(&html)).expect("parse"));
    });
    c.bench_function("cpu/parse_css", |b| {
        b.iter(|| rustium_css::parse(black_box(CORPUS_CSS)));
    });
    c.bench_function("cpu/style_recalc/100_blocks", |b| {
        b.iter(|| rustium_style::recalc(black_box(tree), black_box(&sheets)));
    });
    c.bench_function("cpu/layout/100_blocks", |b| {
        let styles = rustium_style::recalc(tree, &sheets);
        b.iter(|| rustium_layout::layout(black_box(tree), black_box(&styles), VIEWPORT));
    });
    c.bench_function("cpu/paint/100_blocks", |b| {
        let styles = rustium_style::recalc(tree, &sheets);
        let list = rustium_layout::layout(tree, &styles, VIEWPORT);
        b.iter(|| {
            let raster = rustium_renderer::Raster::paint(black_box(&list), VIEWPORT);
            black_box(raster.width());
        });
    });
}

fn bench_dom_and_image(c: &mut Criterion) {
    let mut tree = rustium_dom::Tree::new();
    let parent = tree.create_element("div", Vec::new());
    let children: Vec<_> = (0..100)
        .map(|_| tree.create_element("span", Vec::new()))
        .collect();
    c.bench_function("cpu/dom/append_detach_100", |b| {
        b.iter(|| {
            for child in &children {
                tree.append(parent, *child);
            }
            for child in &children {
                tree.detach(*child);
            }
            black_box(tree.children(parent).len());
        });
    });

    let mut encoded = Vec::new();
    {
        let mut png_encoder = png::Encoder::new(&mut encoded, 1, 1);
        png_encoder.set_color(png::ColorType::Rgba);
        png_encoder.set_depth(png::BitDepth::Eight);
        let mut writer = png_encoder.write_header().expect("png header");
        writer
            .write_image_data(&[10, 20, 30, 255])
            .expect("png data");
    }
    c.bench_function("cpu/image/decode_1x1", |b| {
        b.iter(|| {
            let image = rustium_image::decode_png(black_box(&encoded)).expect("decode");
            black_box(image.pixels.len());
        });
    });
}

/// Fragment parsing (`innerHTML`-style): the Phase 2 fragment API over
/// HTML, SVG and `MathML` contexts.
fn bench_flex_layout(c: &mut Criterion) {
    let html = "<!DOCTYPE html><html><head><style>\
        .row { display: flex; justify-content: space-between; align-items: center; }\
        </style></head><body><div class=\"row\">\
        <div>one</div><div>two</div><div>three</div><div>four</div>\
        </div></body></html>";
    let parsed = rustium_html::parse_document(html).expect("parse");
    let sheets = rustium_html::stylesheets_from_document(&parsed);
    let styles = rustium_style::recalc(&parsed.tree, &sheets);
    c.bench_function("cpu/layout/flex/4_items", |b| {
        b.iter(|| {
            let list =
                rustium_layout::layout(black_box(&parsed.tree), black_box(&styles), VIEWPORT);
            black_box(list.items.len());
        });
    });

    // Same document without `display: flex`: an apples-to-apples
    // baseline for the new formatting context.
    let block_html = html.replace("display: flex;", "display: block;");
    let block = rustium_html::parse_document(&block_html).expect("parse block");
    let block_sheets = rustium_html::stylesheets_from_document(&block);
    let block_styles = rustium_style::recalc(&block.tree, &block_sheets);
    c.bench_function("cpu/layout/block/4_items", |b| {
        b.iter(|| {
            let list =
                rustium_layout::layout(black_box(&block.tree), black_box(&block_styles), VIEWPORT);
            black_box(list.items.len());
        });
    });

    let gap_html = "<!DOCTYPE html><html><head><style>\
        .row { display: flex; gap: 8px; justify-content: space-between; }\
        </style></head><body><div class=\"row\"><div>one</div><div>two</div>\
        <div>three</div><div>four</div></div></body></html>";
    let gap = rustium_html::parse_document(gap_html).expect("parse gap");
    let gap_sheets = rustium_html::stylesheets_from_document(&gap);
    let gap_styles = rustium_style::recalc(&gap.tree, &gap_sheets);
    c.bench_function("cpu/layout/flex_gap/4_items", |b| {
        b.iter(|| {
            let list =
                rustium_layout::layout(black_box(&gap.tree), black_box(&gap_styles), VIEWPORT);
            black_box(list.items.len());
        });
    });

    c.bench_function("cpu/paint/image_4x4", |b| {
        let image = rustium_image::ImageData::from_rgba(4, 4, vec![200; 64]).expect("image");
        let mut list = rustium_layout::DisplayList {
            size: VIEWPORT,
            ..Default::default()
        };
        list.items.push(rustium_layout::DisplayItem::Image {
            rect: rustium_layout::Rect {
                x: 16.0,
                y: 16.0,
                w: 4.0,
                h: 4.0,
            },
            image,
        });
        b.iter(|| {
            let raster = rustium_renderer::Raster::paint(black_box(&list), VIEWPORT);
            black_box(raster.width());
        });
    });

    let grid_html = html.replace(
        "display: flex;",
        "display: grid; grid-template-columns: repeat(2, 1fr);",
    );
    let grid = rustium_html::parse_document(&grid_html).expect("parse grid");
    let grid_sheets = rustium_html::stylesheets_from_document(&grid);
    let grid_styles = rustium_style::recalc(&grid.tree, &grid_sheets);
    c.bench_function("cpu/layout/grid/4_items", |b| {
        b.iter(|| {
            let list =
                rustium_layout::layout(black_box(&grid.tree), black_box(&grid_styles), VIEWPORT);
            black_box(list.items.len());
        });
    });
}

fn bench_fragments(c: &mut Criterion) {
    let html_input = "<p>One</p><div class=\"c\"><span>two</span> tail</div><!-- c -->text";
    let svg_input = "<g><rect x=\"1\" y=\"2\" width=\"3\" height=\"4\"/><title>t</title></g>";
    let mathml_input = "<mrow><mi>x</mi><mo>=</mo><mn>1</mn></mrow>";

    c.bench_function("cpu/parse_fragment/html_div", |b| {
        b.iter(|| {
            let parsed = rustium_html::parse_fragment(
                black_box(&rustium_html::FragmentContext::html("div")),
                black_box(html_input),
            )
            .expect("fragment parse");
            black_box(parsed.root)
        });
    });
    c.bench_function("cpu/parse_fragment/svg_g", |b| {
        b.iter(|| {
            let parsed = rustium_html::parse_fragment(
                black_box(&rustium_html::FragmentContext {
                    namespace: rustium_dom::Namespace::Svg,
                    local_name: "g".into(),
                }),
                black_box(svg_input),
            )
            .expect("fragment parse");
            black_box(parsed.root)
        });
    });
    c.bench_function("cpu/parse_fragment/mathml_mrow", |b| {
        b.iter(|| {
            let parsed = rustium_html::parse_fragment(
                black_box(&rustium_html::FragmentContext {
                    namespace: rustium_dom::Namespace::MathMl,
                    local_name: "mrow".into(),
                }),
                black_box(mathml_input),
            )
            .expect("fragment parse");
            black_box(parsed.root)
        });
    });
}

/// Text stage primitives (ADR-0009): measurement, whitespace processing,
/// bidirectional groundwork, line metrics and glyph rasterization over
/// the embedded font.
fn bench_text(c: &mut Criterion) {
    let paragraph =
        "Paragraph with enough words to wrap at a narrow viewport, exercising the greedy path.";
    c.bench_function("cpu/text/measure_paragraph", |b| {
        b.iter(|| rustium_text::measure(black_box(paragraph), black_box(16.0)));
    });
    c.bench_function("cpu/text/collapse_whitespace", |b| {
        b.iter(|| rustium_text::collapse_whitespace(black_box(paragraph)));
    });
    c.bench_function("cpu/text/bidi_resolve_visual", |b| {
        b.iter(|| rustium_text::resolve_visual(black_box(paragraph)));
    });
    c.bench_function("cpu/text/line_metrics", |b| {
        b.iter(|| rustium_text::metrics(black_box(16.0)));
    });
    c.bench_function("cpu/text/rasterize_glyph", |b| {
        b.iter(|| {
            let glyph = rustium_text::font().rasterize(black_box('a'), black_box(16.0));
            black_box(glyph.map(|g| g.coverage.len()));
        });
    });
}

/// DOM mutation + re-parse scenario.
///
/// The mutation routines use the Phase 2 `rustium-dom` mutation API.
/// The routine includes one full document re-parse, which is the
/// from-scratch cost a "mutate then re-render" engine pays today; these
/// numbers are the baseline the future incremental parser (later phase)
/// has to beat. They are explicitly *not* incremental-parsing numbers.
///
/// Mutations:
/// - `set_text_content` on a leaf paragraph (no structural change);
/// - `replace_child` of one block (structural).
fn bench_mutation_reparse(c: &mut Criterion) {
    let html = corpus(CORPUS_BLOCKS);

    c.bench_function("cpu/mutation_set_text_content/reparse_100_blocks", |b| {
        b.iter_batched(
            // Setup: fresh tree (excluded from the measurement).
            || {
                let parsed = rustium_html::parse_document(&html).expect("parse");
                let block = nth_block(&parsed, 10);
                let paragraph = block_paragraph(&parsed, block);
                (parsed, paragraph)
            },
            // Routine: the mutation plus one full re-parse of the same
            // source (what a mutate-then-rebuild path costs today).
            |(mut parsed, paragraph)| {
                parsed
                    .tree
                    .set_text_content(paragraph, "Changed paragraph text");
                black_box(rustium_html::parse_document(black_box(&html)).expect("reparse"));
            },
            criterion::BatchSize::SmallInput,
        );
    });

    c.bench_function("cpu/mutation_replace_child/reparse_100_blocks", |b| {
        b.iter_batched(
            || {
                let mut parsed = rustium_html::parse_document(&html).expect("parse");
                let block = nth_block(&parsed, 10);
                let replacement =
                    parsed
                        .tree
                        .create_element_in(rustium_dom::Namespace::Html, "div", Vec::new());
                (parsed, block, replacement)
            },
            |(mut parsed, block, replacement)| {
                let Some(parent) = parsed.tree.parent(block) else {
                    panic!("block is attached to body");
                };
                parsed.tree.replace_child(parent, block, replacement);
                black_box(rustium_html::parse_document(black_box(&html)).expect("reparse"));
            },
            criterion::BatchSize::SmallInput,
        );
    });
}

/// SVG subset pipeline (ADR-0051): end-to-end render, layout and
/// software paint of a document whose body is one `<svg>` with 100
/// rects, 20 stroked circles and 5 cubic paths.
fn bench_svg(c: &mut Criterion) {
    use std::fmt::Write as _;

    let mut shapes = String::new();
    for i in 0..100 {
        let x = (i % 10) * 40;
        let y = (i / 10) * 30;
        let _ = write!(
            shapes,
            "<rect x=\"{}\" y=\"{}\" width=\"30\" height=\"20\" fill=\"#3366cc\" opacity=\"0.75\"/>",
            x + 2,
            y + 2
        );
    }
    for i in 0..20 {
        let _ = write!(
            shapes,
            "<circle cx=\"{}\" cy=\"{}\" r=\"9\" fill=\"none\" stroke=\"black\" stroke-width=\"1.5\"/>",
            20 + i * 18,
            310
        );
    }
    for i in 0..5 {
        let _ = write!(
            shapes,
            "<path d=\"M{} 330 C {} 350, {} 310, {} 340\" fill=\"none\" stroke=\"red\"/>",
            10 + i * 80,
            40 + i * 80,
            70 + i * 80,
            90 + i * 80
        );
    }
    let html = format!(
        "<!DOCTYPE html><html><body><svg width=\"420\" height=\"360\">{shapes}</svg></body></html>"
    );
    let viewport = rustium_layout::Size {
        width: 480.0,
        height: 400.0,
    };

    c.bench_function("svg/full_pipeline", |b| {
        b.iter(|| {
            let page = rustium_shell::render_page(black_box(&html), viewport).expect("render");
            black_box(page.png.len());
        });
    });

    let parsed = rustium_html::parse_document(&html).expect("parse");
    let sheets = rustium_html::stylesheets_from_document(&parsed);
    let styles = rustium_style::recalc(&parsed.tree, &sheets);
    c.bench_function("svg/layout", |b| {
        b.iter(|| {
            let list =
                rustium_layout::layout(black_box(&parsed.tree), black_box(&styles), viewport);
            black_box(list.items.len());
        });
    });

    let list = rustium_layout::layout(&parsed.tree, &styles, viewport);
    c.bench_function("svg/paint", |b| {
        b.iter(|| {
            let raster = rustium_renderer::Raster::paint(black_box(&list), viewport);
            black_box(raster.width());
        });
    });
}

criterion_group!(
    benches,
    bench_full_pipeline,
    bench_stages,
    bench_dom_and_image,
    bench_flex_layout,
    bench_text,
    bench_fragments,
    bench_mutation_reparse,
    bench_svg
);
criterion_main!(benches);
