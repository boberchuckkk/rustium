//! Backend-independent hit testing over painted geometry (ADR-0018).
//!
//! A [`HitMap`] is built alongside the display list: every painted
//! rectangle is tagged with the DOM node whose layout produced it.
//! Text runs are attributed to the nearest enclosing painted rect,
//! so a click on a word targets its element.

use rustium_dom::NodeId;

use crate::DisplayItem;

/// A rectangle painted by a specific DOM node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRect {
    /// Owning node (text runs inherit the nearest rect's owner).
    pub node: NodeId,
    /// Left edge in CSS pixels.
    pub x: f32,
    /// Top edge in CSS pixels.
    pub y: f32,
    /// Width in CSS pixels.
    pub w: f32,
    /// Height in CSS pixels.
    pub h: f32,
}

/// Painted geometry with DOM ownership, used for hit testing.
#[derive(Debug, Clone, Default)]
pub struct HitMap {
    /// Hit rectangles in paint order (later entries paint on top).
    pub rects: Vec<HitRect>,
}

impl HitMap {
    /// Returns the topmost node containing `(x, y)`, or `None`.
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<NodeId> {
        self.rects
            .iter()
            .rev()
            .find(|rect| x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h)
            .map(|rect| rect.node)
    }
}

/// Builds a hit map from an annotated item list. `owners` is
/// parallel to `items` and gives the DOM node for each item
/// (text entries carry their enclosing element). Items without an
/// owner are ignored.
#[must_use]
pub fn build_hit_map_from_owners(
    items: &[crate::DisplayItem],
    owners: &[Option<NodeId>],
) -> HitMap {
    let mut map = HitMap::default();
    let mut last_owner = None;
    for (item, owner) in items.iter().zip(owners.iter()) {
        if let Some(node) = owner {
            last_owner = Some(*node);
        }
        let Some(node) = last_owner else { continue };
        match item {
            DisplayItem::Rect { rect, .. }
            | DisplayItem::Image { rect, .. }
            | DisplayItem::Vector { rect, .. } => {
                map.rects.push(HitRect {
                    node,
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                });
            }
            DisplayItem::Text {
                x,
                y,
                text,
                font_size,
                ..
            } => {
                let metrics = rustium_text::metrics(*font_size);
                map.rects.push(HitRect {
                    node,
                    x: *x,
                    y: *y - metrics.ascent,
                    w: rustium_text::measure(text, *font_size),
                    h: metrics.line_height(),
                });
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use rustium_dom::Tree;

    use super::*;
    use crate::{Color, DisplayItem, Rect};

    fn nodes() -> (Tree, NodeId, NodeId) {
        let mut tree = Tree::new();
        let first = tree.create_element("div", Vec::new());
        let second = tree.create_element("div", Vec::new());
        tree.append(tree.document(), first);
        tree.append(tree.document(), second);
        (tree, first, second)
    }

    #[test]
    fn topmost_rect_wins() {
        let (_, first, second) = nodes();
        let map = HitMap {
            rects: vec![
                HitRect {
                    node: first,
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                },
                HitRect {
                    node: second,
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                },
            ],
        };
        assert_eq!(map.hit(5.0, 5.0), Some(second));
        assert_eq!(map.hit(11.0, 5.0), None);
    }

    #[test]
    fn build_from_display_list_attrs_text_to_owner() {
        let (_, owner, _) = nodes();
        let items = vec![
            DisplayItem::Rect {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 50.0,
                    h: 20.0,
                },
                color: Color::TRANSPARENT,
            },
            DisplayItem::Text {
                x: 2.0,
                y: 14.0,
                text: "Hi".to_owned(),
                color: Color::BLACK,
                font_size: 16.0,
            },
        ];
        let owners = vec![Some(owner), None];
        let map = build_hit_map_from_owners(&items, &owners);
        assert_eq!(map.hit(2.0, 5.0), Some(owner));
        assert_eq!(map.rects.len(), 2);
    }
}
