//! Phase 9 hit-testing gate (ADR-0018): point queries use painted
//! geometry and resolve to the correct DOM node, independent of the
//! paint backend.

use rustium_dom::NodeId;
use rustium_html::{parse_document, stylesheets_from_document};
use rustium_layout::{Size, hit::HitMap};
use rustium_style::recalc;

fn sample() -> (
    rustium_dom::Tree,
    rustium_dom::NodeId,
    rustium_dom::NodeId,
    HitMap,
) {
    let html = "<!DOCTYPE html><html><head><style>\
        div { background-color: rgb(255, 0, 0); }\
        </style></head><body><div id=\"a\">A</div><div id=\"b\">B</div></body></html>";
    let parsed = parse_document(html).expect("parse");
    let sheets = stylesheets_from_document(&parsed);
    let styles = recalc(&parsed.tree, &sheets);
    let (list, hits) = rustium_layout::layout_with_hits(
        &parsed.tree,
        &styles,
        Size {
            width: 200.0,
            height: 120.0,
        },
        &(),
        &mut Vec::new(),
    );
    assert_ne!(hits.rects.len(), 0);
    assert_eq!(list.hits.rects.len(), hits.rects.len());
    let a = parsed
        .tree
        .descendants(parsed.tree.document())
        .find(|&node| parsed.tree.attribute(node, "id") == Some("a"))
        .expect("a node");
    let b = parsed
        .tree
        .descendants(parsed.tree.document())
        .find(|&node| parsed.tree.attribute(node, "id") == Some("b"))
        .expect("b node");
    (parsed.tree, a, b, hits)
}

fn first_rect(map: &HitMap, node: NodeId) -> rustium_layout::hit::HitRect {
    *map.rects
        .iter()
        .find(|rect| rect.node == node)
        .expect("node has a painted rect")
}

#[test]
fn hit_test_resolves_painted_rects() {
    let (_, a, b, hits) = sample();
    let a_rect = first_rect(&hits, a);
    let b_rect = first_rect(&hits, b);
    assert_eq!(hits.hit(a_rect.x + 1.0, a_rect.y + 1.0), Some(a));
    assert_eq!(hits.hit(b_rect.x + 1.0, b_rect.y + 1.0), Some(b));
    assert_eq!(hits.hit(199.0, 119.0), None);
}

#[test]
fn hit_map_ignores_points_outside_all_rects() {
    let (_, _, _, hits) = sample();
    assert_eq!(hits.hit(-5.0, -5.0), None);
    assert_eq!(hits.hit(1000.0, 1000.0), None);
}
