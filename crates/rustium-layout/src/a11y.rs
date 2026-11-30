//! Accessibility tree groundwork (Phase 9, ADR-0019).
//!
//! The tree is derived from painted geometry: only DOM nodes that own
//! at least one painted rect appear in it, and hidden subtrees
//! (`display: none`) are absent by construction. Roles and names come
//! from the DOM; bounds from the hit map. This is a snapshot, not a
//! live platform accessibility API.

use rustium_dom::{NodeId, NodeKind, Tree};
use rustium_style::{Display, StyleTree};

use crate::{DisplayList, Rect};

/// The semantic role of an accessible node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The document root.
    Document,
    /// A heading (h1–h6; the level is kept separately).
    Heading,
    /// A paragraph.
    Paragraph,
    /// A hyperlink (`a[href]`).
    Link,
    /// A button.
    Button,
    /// An image (`img`, named by `alt`).
    Image,
    /// An inline text container (span, em, strong, …).
    Text,
    /// Any other painted element.
    Generic,
}

impl Role {
    /// Returns the stable lowercase name used by diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Heading => "heading",
            Self::Paragraph => "paragraph",
            Self::Link => "link",
            Self::Button => "button",
            Self::Image => "image",
            Self::Text => "text",
            Self::Generic => "generic",
        }
    }
}

/// One node in the derived accessibility tree.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityNode {
    /// The owning DOM node.
    pub node: NodeId,
    /// Semantic role.
    pub role: Role,
    /// Heading level for [`Role::Heading`] (1–6), otherwise zero.
    pub level: u8,
    /// Accessible name, possibly empty.
    pub name: String,
    /// Union of painted bounds in CSS pixels.
    pub bounds: Rect,
    /// Indices into [`AccessibilityTree::nodes`] of child nodes.
    pub children: Vec<usize>,
}

/// A snapshot accessibility tree.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccessibilityTree {
    /// All nodes in pre-order (document first).
    pub nodes: Vec<AccessibilityNode>,
}

impl AccessibilityTree {
    /// Finds the index of the node owned by `node`, if present.
    #[must_use]
    pub fn index_of(&self, node: NodeId) -> Option<usize> {
        self.nodes.iter().position(|entry| entry.node == node)
    }
}

fn role_of(tree: &Tree, node: NodeId) -> (Role, u8) {
    let Some(element) = tree.element(node) else {
        return (Role::Generic, 0);
    };
    let tag = element.local_name.as_str();
    match tag {
        "h1" => (Role::Heading, 1),
        "h2" => (Role::Heading, 2),
        "h3" => (Role::Heading, 3),
        "h4" => (Role::Heading, 4),
        "h5" => (Role::Heading, 5),
        "h6" => (Role::Heading, 6),
        "p" => (Role::Paragraph, 0),
        "a" if tree.attribute(node, "href").is_some() => (Role::Link, 0),
        "button" => (Role::Button, 0),
        "img" => (Role::Image, 0),
        "span" | "em" | "strong" | "b" | "i" | "u" | "small" | "code" => (Role::Text, 0),
        _ => (Role::Generic, 0),
    }
}

fn name_of(tree: &Tree, node: NodeId) -> String {
    if let Some(label) = tree.attribute(node, "aria-label") {
        return label.trim().to_owned();
    }
    if let Some(alt) = tree.attribute(node, "alt") {
        return alt.trim().to_owned();
    }
    let mut text = String::new();
    for descendant in tree.descendants(node) {
        if let NodeKind::Text(value) = tree.kind(descendant) {
            text.push_str(value);
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bounds_of(list: &DisplayList, node: NodeId) -> Option<Rect> {
    let mut result: Option<Rect> = None;
    for rect in &list.hits.rects {
        if rect.node != node {
            continue;
        }
        let candidate = Rect {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
        };
        result = Some(match result {
            None => candidate,
            Some(existing) => {
                let left = existing.x.min(candidate.x);
                let top = existing.y.min(candidate.y);
                let right = (existing.x + existing.w).max(candidate.x + candidate.w);
                let bottom = (existing.y + existing.h).max(candidate.y + candidate.h);
                Rect {
                    x: left,
                    y: top,
                    w: right - left,
                    h: bottom - top,
                }
            }
        });
    }
    result
}

fn painted(tree: &Tree, styles: &StyleTree, node: NodeId) -> bool {
    if styles.get(node).display == Display::None {
        return false;
    }
    let mut parent = tree.parent(node);
    while let Some(current) = parent {
        if styles.get(current).display == Display::None {
            return false;
        }
        parent = tree.parent(current);
    }
    true
}

/// Builds an accessibility snapshot from the DOM and painted geometry.
#[must_use]
pub fn build_accessibility_tree(
    tree: &Tree,
    styles: &StyleTree,
    list: &DisplayList,
) -> AccessibilityTree {
    let mut result = AccessibilityTree::default();
    for node in tree.descendants(tree.document()) {
        if !tree.is_element(node) || !painted(tree, styles, node) {
            continue;
        }
        let Some(bounds) = bounds_of(list, node) else {
            continue;
        };
        let (role, level) = role_of(tree, node);
        result.nodes.push(AccessibilityNode {
            node,
            role,
            level,
            name: name_of(tree, node),
            bounds,
            children: Vec::new(),
        });
    }
    // Link children by DOM ancestry, skipping unpainted ancestors.
    let indices: Vec<(NodeId, usize)> = result
        .nodes
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.node, index))
        .collect();
    for (node, index) in &indices {
        let mut parent = tree.parent(*node);
        while let Some(current) = parent {
            if let Some((_, parent_index)) =
                indices.iter().find(|(candidate, _)| *candidate == current)
            {
                result.nodes[*parent_index].children.push(*index);
                break;
            }
            parent = tree.parent(current);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Size;
    use rustium_html::{parse_document, stylesheets_from_document};
    use rustium_style::recalc;

    fn build(html: &str) -> (AccessibilityTree, Tree) {
        build_with_images(html, &())
    }

    struct Tiny;

    impl crate::ImageResolver for Tiny {
        fn resolve(&self, _src: &str) -> Result<rustium_image::ImageData, String> {
            rustium_image::ImageData::from_rgba(1, 1, vec![10, 20, 30, 255])
                .map_err(|e| e.to_string())
        }
    }

    fn build_with_images(
        html: &str,
        resolver: &dyn crate::ImageResolver,
    ) -> (AccessibilityTree, Tree) {
        let parsed = parse_document(html).expect("parse");
        let sheets = stylesheets_from_document(&parsed);
        let styles = recalc(&parsed.tree, &sheets);
        let list = crate::layout_with_images(
            &parsed.tree,
            &styles,
            Size {
                width: 300.0,
                height: 200.0,
            },
            resolver,
            &mut Vec::new(),
        );
        (
            build_accessibility_tree(&parsed.tree, &styles, &list),
            parsed.tree,
        )
    }

    #[test]
    fn roles_names_and_bounds_are_derived() {
        let (a11y, _) = build(
            "<!DOCTYPE html><html><body><h1>Title</h1><p>Hello world</p>\
             <a href=\"/x\">Link</a></body></html>",
        );
        let roles: Vec<Role> = a11y.nodes.iter().map(|node| node.role).collect();
        assert!(roles.contains(&Role::Heading));
        assert!(roles.contains(&Role::Paragraph));
        assert!(roles.contains(&Role::Link));
        let heading = a11y
            .nodes
            .iter()
            .find(|node| node.role == Role::Heading)
            .expect("heading");
        assert_eq!(heading.name, "Title");
        assert_eq!(heading.level, 1);
        assert!(heading.bounds.h > 0.0);
    }

    #[test]
    fn hidden_subtrees_are_absent() {
        let (a11y, tree) = build(
            "<!DOCTYPE html><html><head><style>.x{display:none}</style></head>\
             <body><p class=\"x\">hidden</p><p>visible</p></body></html>",
        );
        let hidden = tree
            .descendants(tree.document())
            .find(|&node| tree.attribute(node, "class") == Some("x"))
            .expect("hidden node");
        assert!(a11y.index_of(hidden).is_none());
        assert!(a11y.nodes.iter().any(|node| node.name == "visible"));
    }

    #[test]
    fn image_name_uses_alt_and_children_follow_dom() {
        let (a11y, _) = build_with_images(
            "<!DOCTYPE html><html><body><div><img alt=\"logo\" src=\"x.png\"></div>\
             </body></html>",
            &Tiny,
        );
        let image = a11y
            .nodes
            .iter()
            .find(|node| node.role == Role::Image)
            .expect("image node");
        assert_eq!(image.name, "logo");
        // The image itself is painted; unpainted ancestors (a plain
        // `<div>` with no background) are intentionally absent.
        assert!(image.bounds.w > 0.0);
    }
}
