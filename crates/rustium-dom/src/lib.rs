//! `rustium-dom` — the Document Object Model.
//!
//! This crate defines the engine's DOM: the node tree, element and
//! attribute representations, and the event target model that scripts and
//! the style/layout pipeline operate on.
//!
//! **Owns**
//! - Node types and tree structure ([`Tree`], [`NodeId`]), element and
//!   attribute storage, text/comment/doctype nodes, and tree traversal.
//!
//! **Non-goals**
//! - Parsing HTML into the tree (that is `rustium-html`).
//! - Styling, layout or rendering.
//! - Knowledge of any specific scripting language binding.
//!
//! Phase 2 status: arena-based node tree with append/insert/detach/
//! reparent mutations plus the Phase 2 mutation API (`set_text_content`,
//! `remove_child`, `replace_child`), element/attribute namespaces,
//! DOCTYPE data, and the event target model ([`events`], no script
//! execution). Query helpers serve the style and layout stages.

pub mod events;

pub use events::{Event, EventFlags, EventRegistry, Listener, ListenerId, Phase};

/// Version of the `rustium-dom` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A stable handle to a node inside a [`Tree`].
///
/// Node ids index the arena and stay valid for the lifetime of the tree
/// (Phase 1 never removes nodes from the arena; detaching only unlinks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    /// Internal constructor: arena indices are produced by the tree.
    const fn new(index: u32) -> Self {
        Self(index)
    }

    /// The arena index of this node.
    const fn index(self) -> usize {
        self.0 as usize
    }
}

/// The kind of a node.
#[derive(Debug, Clone)]
pub enum NodeKind {
    /// The document root (exactly one per tree, always node 0).
    Document,
    /// A `<!DOCTYPE ...>` declaration.
    Doctype(Doctype),
    /// Character data.
    Text(String),
    /// A comment.
    Comment(String),
    /// An element with its namespace, name and attributes.
    Element(ElementData),
    /// A document fragment (used for `<template>` contents and generic
    /// fragment parsing).
    Fragment,
    /// A processing instruction target/data pair (kept for completeness
    /// of the tree builder interface; ignored downstream in Phase 2).
    ProcessingInstruction(String, String),
}

/// A DOCTYPE declaration's identifying data.
///
/// Name and ids are per the HTML serialization rules (name lowercased
/// by the tokenizer; absent ids are empty strings).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Doctype {
    /// The doctype name (e.g. `html`).
    pub name: String,
    /// The public identifier, or empty when absent.
    pub public_id: String,
    /// The system identifier, or empty when absent.
    pub system_id: String,
}

/// The namespace an element (or attribute prefix) belongs to.
///
/// Phase 2: distinguishes HTML from SVG/MathML (the foreign-content
/// namespaces), with other namespaces preserved by name. Cascading and
/// layout treat all namespaces uniformly for now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Namespace {
    /// The HTML namespace (`http://www.w3.org/1999/xhtml`).
    Html,
    /// The SVG namespace (`http://www.w3.org/2000/svg`).
    Svg,
    /// The `MathML` namespace (`http://www.w3.org/1998/Math/MathML`).
    MathMl,
    /// Any other namespace, identified by its URL.
    Other(String),
}

impl Namespace {
    /// The namespace URL string.
    #[must_use]
    pub fn url(&self) -> &str {
        match self {
            Namespace::Html => "http://www.w3.org/1999/xhtml",
            Namespace::Svg => "http://www.w3.org/2000/svg",
            Namespace::MathMl => "http://www.w3.org/1998/Math/MathML",
            Namespace::Other(url) => url,
        }
    }
}

/// Element name and attribute storage.
#[derive(Debug, Clone)]
pub struct ElementData {
    /// The element's namespace.
    pub namespace: Namespace,
    /// Local (tag) name, lowercase for HTML-namespace elements.
    pub local_name: String,
    /// Attributes in document order; attribute names are lowercase for
    /// HTML-namespace elements.
    pub attributes: Vec<Attribute>,
}

/// One attribute (`name="value"`), with an optional namespace prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Namespace prefix (`xlink`, `xml`, `xmlns`), or `None` when the
    /// attribute is in the element's default namespace.
    pub prefix: Option<String>,
    /// Lowercase attribute name.
    pub name: String,
    /// Attribute value (empty string for valueless attributes).
    pub value: String,
}

/// Internal arena entry.
#[derive(Debug, Clone)]
struct NodeData {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    kind: NodeKind,
}

/// The document tree: an arena of nodes owned by a single [`Tree`].
///
/// Ownership is single-threaded by design (see ARCHITECTURE.md §5): the
/// tree is processed on the document thread and shared references are not
/// exposed — stages receive `&Tree` and return plain data.
#[derive(Debug, Clone)]
pub struct Tree {
    nodes: Vec<NodeData>,
    quirks_mode: QuirksMode,
}

/// Document rendering mode signaled by the DOCTYPE.
///
/// Recorded for later phases; Phase 1 styling does not branch on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuirksMode {
    /// Full standards mode (valid or omitted-in-html5 doctype handling).
    #[default]
    NoQuirks,
    /// Quirks mode.
    Quirks,
    /// Limited quirks mode.
    LimitedQuirks,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

impl Tree {
    /// Creates a tree containing only the document node.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: vec![NodeData {
                parent: None,
                children: Vec::new(),
                kind: NodeKind::Document,
            }],
            quirks_mode: QuirksMode::NoQuirks,
        }
    }

    /// The document node.
    #[must_use]
    pub const fn document(&self) -> NodeId {
        NodeId::new(0)
    }

    /// The document's quirks mode.
    #[must_use]
    pub const fn quirks_mode(&self) -> QuirksMode {
        self.quirks_mode
    }

    /// Sets the document's quirks mode (called by the tree builder).
    pub fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks_mode = mode;
    }

    /// Creates a text node (not yet attached).
    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeKind::Text(text.into()))
    }

    /// Creates a comment node (not yet attached).
    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        self.push(NodeKind::Comment(text.into()))
    }

    /// Creates a doctype node (not yet attached).
    pub fn create_doctype(&mut self, doctype: Doctype) -> NodeId {
        self.push(NodeKind::Doctype(doctype))
    }

    /// Creates a fragment node (not yet attached).
    pub fn create_fragment(&mut self) -> NodeId {
        self.push(NodeKind::Fragment)
    }

    /// Creates a processing instruction node (not yet attached).
    pub fn create_processing_instruction(
        &mut self,
        target: impl Into<String>,
        data: impl Into<String>,
    ) -> NodeId {
        self.push(NodeKind::ProcessingInstruction(target.into(), data.into()))
    }

    /// Creates an element node (not yet attached).
    pub fn create_element(&mut self, local_name: &str, attributes: Vec<Attribute>) -> NodeId {
        self.create_element_in(Namespace::Html, local_name, attributes)
    }

    /// Creates an element node in an explicit namespace (not yet
    /// attached). The local name is lowercased only for the HTML
    /// namespace; foreign-content names keep their case as parsed.
    pub fn create_element_in(
        &mut self,
        namespace: Namespace,
        local_name: &str,
        attributes: Vec<Attribute>,
    ) -> NodeId {
        let name = if namespace == Namespace::Html {
            local_name.to_ascii_lowercase()
        } else {
            local_name.to_string()
        };
        self.push(NodeKind::Element(ElementData {
            namespace,
            local_name: name,
            attributes,
        }))
    }

    fn push(&mut self, kind: NodeKind) -> NodeId {
        let id = NodeId::new(self.nodes.len().try_into().expect("node id overflow"));
        self.nodes.push(NodeData {
            parent: None,
            children: Vec::new(),
            kind,
        });
        id
    }

    /// Whether appending `child` under `parent` would create a cycle
    /// (self-append or attaching an ancestor under its descendant).
    #[must_use]
    pub fn can_append(&self, parent: NodeId, child: NodeId) -> bool {
        if parent == child {
            return false;
        }
        let mut current = Some(parent);
        while let Some(node) = current {
            if node == child {
                return false;
            }
            current = self.parent(node);
        }
        true
    }

    /// Appends `child` as the last child of `parent`.
    ///
    /// Adjacent text nodes are merged, as required by HTML tree
    /// construction. If `child` already has a parent it is detached first.
    /// Malformed cycles are ignored: callers that need to report them use
    /// [`Self::can_append`] first.
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        if !self.can_append(parent, child) {
            return;
        }
        self.detach(child);
        // Merge adjacent text nodes.
        if let NodeKind::Text(text) = &self.nodes[child.index()].kind {
            let text = text.clone();
            if let Some(last) = self.nodes[parent.index()].children.last().copied()
                && let NodeKind::Text(existing) = &mut self.nodes[last.index()].kind
            {
                existing.push_str(&text);
                return;
            }
        }
        self.nodes[child.index()].parent = Some(parent);
        self.nodes[parent.index()].children.push(child);
    }

    /// Appends a new text node built from `text` (merging with a trailing
    /// text sibling if present). Convenience for tree construction.
    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Some(last) = self.nodes[parent.index()].children.last().copied()
            && let NodeKind::Text(existing) = &mut self.nodes[last.index()].kind
        {
            existing.push_str(text);
            return;
        }
        let id = self.create_text(text);
        self.nodes[id.index()].parent = Some(parent);
        self.nodes[parent.index()].children.push(id);
    }

    /// Inserts `child` immediately before `sibling` (same parent).
    ///
    /// Text nodes are merged with the previous sibling when both are text,
    /// mirroring [`Tree::append`]. The child is detached from any previous
    /// parent first.
    pub fn append_before_sibling(&mut self, sibling: NodeId, child: NodeId) {
        self.detach(child);
        let Some(parent) = self.nodes[sibling.index()].parent else {
            // The tree builder never asks for insertion without a parent;
            // fall back to a document-level append rather than panicking.
            self.append(self.document(), child);
            return;
        };
        // Merge with previous text sibling.
        if let NodeKind::Text(text) = &self.nodes[child.index()].kind {
            let text = text.clone();
            let idx = self.nodes[parent.index()]
                .children
                .iter()
                .position(|&c| c == sibling)
                .unwrap_or_default();
            if idx > 0 {
                let prev = self.nodes[parent.index()].children[idx - 1];
                if let NodeKind::Text(existing) = &mut self.nodes[prev.index()].kind {
                    existing.push_str(&text);
                    return;
                }
            }
        }
        self.nodes[child.index()].parent = Some(parent);
        let position = self.nodes[parent.index()]
            .children
            .iter()
            .position(|&c| c == sibling)
            .unwrap_or(self.nodes[parent.index()].children.len());
        self.nodes[parent.index()].children.insert(position, child);
    }

    /// Unlinks `child` from its parent, if it has one.
    pub fn detach(&mut self, child: NodeId) {
        if let Some(parent) = self.nodes[child.index()].parent.take() {
            self.nodes[parent.index()].children.retain(|&c| c != child);
        }
    }

    /// Moves all children of `node` to `new_parent` (in order).
    pub fn reparent_children(&mut self, node: NodeId, new_parent: NodeId) {
        let children = std::mem::take(&mut self.nodes[node.index()].children);
        for child in children {
            self.nodes[child.index()].parent = Some(new_parent);
            self.nodes[new_parent.index()].children.push(child);
        }
    }

    /// Replaces `node`'s children with a single text node containing
    /// `text` (the `textContent` setter's observable behavior for
    /// elements).
    pub fn set_text_content(&mut self, node: NodeId, text: impl Into<String>) {
        let children = std::mem::take(&mut self.nodes[node.index()].children);
        for child in children {
            self.detach(child);
        }
        let text_node = self.create_text(text);
        self.append(node, text_node);
    }

    /// Removes `child` from its parent and returns whether it was
    /// attached. The node itself stays in the arena (no removal in
    /// Phase 2).
    pub fn remove_child(&mut self, child: NodeId) -> bool {
        let was_attached = self.parent(child).is_some();
        self.detach(child);
        was_attached
    }

    /// Inserts `new_child` before `old_child` (same parent), then
    /// removes `old_child`. Returns whether the replace happened
    /// (`old_child` must be attached).
    pub fn replace_child(&mut self, parent: NodeId, old_child: NodeId, new_child: NodeId) -> bool {
        if self.parent(old_child) != Some(parent) {
            return false;
        }
        self.append_before_sibling(old_child, new_child);
        self.detach(old_child);
        true
    }

    /// The children of `node`, in document order.
    #[must_use]
    pub fn children(&self, node: NodeId) -> &[NodeId] {
        &self.nodes[node.index()].children
    }

    /// The parent of `node`, if it is attached.
    #[must_use]
    pub fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node.index()].parent
    }

    /// The node kind of `node`.
    #[must_use]
    pub fn kind(&self, node: NodeId) -> &NodeKind {
        &self.nodes[node.index()].kind
    }

    /// The text content of a text node, if `node` is one.
    #[must_use]
    pub fn text(&self, node: NodeId) -> Option<&str> {
        match &self.nodes[node.index()].kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The element data of an element node, if `node` is one.
    #[must_use]
    pub fn element(&self, node: NodeId) -> Option<&ElementData> {
        match &self.nodes[node.index()].kind {
            NodeKind::Element(element) => Some(element),
            _ => None,
        }
    }

    /// Mutable element data, if `node` is one. Used by the tree builder
    /// (attribute insertion) and future DOM mutation APIs.
    pub fn element_mut(&mut self, node: NodeId) -> Option<&mut ElementData> {
        match &mut self.nodes[node.index()].kind {
            NodeKind::Element(element) => Some(element),
            _ => None,
        }
    }

    /// Whether `node` is an element node.
    #[must_use]
    pub fn is_element(&self, node: NodeId) -> bool {
        matches!(self.nodes[node.index()].kind, NodeKind::Element(_))
    }

    /// An element's attribute value, if present.
    #[must_use]
    pub fn attribute(&self, node: NodeId, name: &str) -> Option<&str> {
        let element = self.element(node)?;
        element
            .attributes
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| attr.value.as_str())
    }

    /// Whether an element carries the given class (whitespace-separated
    /// `class` attribute token).
    #[must_use]
    pub fn has_class(&self, node: NodeId, class: &str) -> bool {
        self.attribute(node, "class")
            .is_some_and(|value| value.split_ascii_whitespace().any(|c| c == class))
    }

    /// Pre-order traversal of the subtree rooted at `root` (inclusive).
    #[must_use]
    pub fn descendants(&self, root: NodeId) -> Descendants<'_> {
        Descendants {
            tree: self,
            stack: vec![root],
        }
    }
}

/// Pre-order iterator over a subtree (see [`Tree::descendants`]).
#[derive(Debug)]
pub struct Descendants<'a> {
    tree: &'a Tree,
    stack: Vec<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let node = self.stack.pop()?;
        // Reverse so the first child is popped next (pre-order).
        for &child in self.tree.children(node).iter().rev() {
            self.stack.push(child);
        }
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> Tree {
        let mut tree = Tree::new();
        let html = tree.create_element("html", Vec::new());
        let body = tree.create_element(
            "body",
            vec![Attribute {
                prefix: None,
                name: "class".into(),
                value: "page".into(),
            }],
        );
        let heading = tree.create_element("h1", Vec::new());
        tree.append(tree.document(), html);
        tree.append(html, body);
        tree.append(body, heading);
        tree.append_text(heading, "Hello");
        tree
    }

    #[test]
    fn append_rejects_cycles() {
        let mut tree = Tree::new();
        let parent = tree.create_element("div", Vec::new());
        let child = tree.create_element("span", Vec::new());
        tree.append(parent, child);
        assert!(!tree.can_append(child, parent));
        assert!(!tree.can_append(child, child));
        assert!(tree.can_append(parent, child));
        tree.append(child, parent);
        tree.append(child, child);
        assert_eq!(tree.parent(parent), None);
        assert!(!tree.children(child).contains(&parent));
    }

    #[test]
    fn builds_and_traverses_a_tree() {
        let tree = sample_tree();
        let html = tree.children(tree.document())[0];
        let body = tree.children(html)[0];
        let heading = tree.children(body)[0];

        assert_eq!(
            tree.element(heading).map(|e| e.local_name.as_str()),
            Some("h1")
        );
        assert_eq!(
            tree.text(*tree.children(heading).first().unwrap()),
            Some("Hello")
        );
        assert_eq!(tree.parent(body), Some(html));
        assert!(tree.has_class(body, "page"));
        assert!(!tree.has_class(body, "other"));
    }

    #[test]
    fn descendants_are_pre_order() {
        let tree = sample_tree();
        let html = tree.children(tree.document())[0];
        let body = tree.children(html)[0];
        let heading = tree.children(body)[0];
        let text = tree.children(heading)[0];

        let visited: Vec<_> = tree.descendants(html).collect();
        assert_eq!(visited, vec![html, body, heading, text]);
    }

    #[test]
    fn append_merges_adjacent_text_nodes() {
        let mut tree = Tree::new();
        let parent = tree.create_element("p", Vec::new());
        tree.append(tree.document(), parent);
        tree.append_text(parent, "Hello, ");
        tree.append_text(parent, "world");
        tree.append_text(parent, "!");

        assert_eq!(tree.children(parent).len(), 1);
        assert_eq!(tree.text(tree.children(parent)[0]), Some("Hello, world!"));
    }

    #[test]
    fn append_before_sibling_inserts_in_order() {
        let mut tree = Tree::new();
        let parent = tree.create_element("div", Vec::new());
        tree.append(tree.document(), parent);
        let first = tree.create_element("a", Vec::new());
        let third = tree.create_element("c", Vec::new());
        tree.append(parent, first);
        tree.append(parent, third);
        let second = tree.create_element("b", Vec::new());
        tree.append_before_sibling(third, second);

        let names: Vec<_> = tree
            .children(parent)
            .iter()
            .map(|&n| tree.element(n).unwrap().local_name.clone())
            .collect();
        assert_eq!(names, ["a", "b", "c"]);
    }

    #[test]
    fn detach_and_reparent_move_subtrees() {
        let mut tree = Tree::new();
        let a = tree.create_element("a", Vec::new());
        let b = tree.create_element("b", Vec::new());
        let leaf = tree.create_element("leaf", Vec::new());
        tree.append(tree.document(), a);
        tree.append(tree.document(), b);
        tree.append(a, leaf);

        tree.reparent_children(a, b);
        assert_eq!(tree.children(a).len(), 0);
        assert_eq!(tree.children(b), &[leaf]);
        assert_eq!(tree.parent(leaf), Some(b));

        tree.detach(leaf);
        assert_eq!(tree.parent(leaf), None);
        assert_eq!(tree.children(b).len(), 0);
    }

    #[test]
    fn attribute_lookup_is_case_sensitive_lowercase() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![Attribute {
                prefix: None,
                name: "id".into(),
                value: "main".into(),
            }],
        );
        assert_eq!(tree.attribute(node, "id"), Some("main"));
        assert_eq!(tree.attribute(node, "ID"), None);
    }

    #[test]
    fn set_text_content_replaces_children() {
        let mut tree = Tree::new();
        let parent = tree.create_element("p", Vec::new());
        tree.append(tree.document(), parent);
        tree.append_text(parent, "old");
        let child = tree.create_element("span", Vec::new());
        tree.append(parent, child);

        tree.set_text_content(parent, "new text");
        let children = tree.children(parent).to_vec();
        assert_eq!(children.len(), 1);
        assert_eq!(tree.text(children[0]), Some("new text"));
    }

    #[test]
    fn replace_child_swaps_nodes() {
        let mut tree = Tree::new();
        let parent = tree.create_element("p", Vec::new());
        tree.append(tree.document(), parent);
        let old = tree.create_element("a", Vec::new());
        let new = tree.create_element("b", Vec::new());
        tree.append(parent, old);

        assert!(tree.replace_child(parent, old, new));
        assert_eq!(tree.children(parent), &[new]);
        assert_eq!(tree.parent(old), None);
        // Replacing a node that is not a child fails.
        assert!(!tree.replace_child(parent, old, new));
    }

    #[test]
    fn remove_child_reports_and_detaches() {
        let mut tree = Tree::new();
        let parent = tree.create_element("p", Vec::new());
        tree.append(tree.document(), parent);
        let child = tree.create_element("a", Vec::new());
        tree.append(parent, child);

        assert!(tree.remove_child(child));
        assert!(!tree.remove_child(child));
    }
}
