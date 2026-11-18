//! `rustium-html` — HTML tokenization and tree construction.
//!
//! This crate turns byte streams into DOM trees: encoding handling,
//! tokenization and tree construction. It is the entry point of the
//! engine's content pipeline.
//!
//! **Owns**
//! - The parsing pipeline driver and its result reporting, including
//!   extraction of `<style>` element contents as CSS stylesheets.
//! - Document and fragment parsing entry points, `<template>` content
//!   fragments, and parse-error reporting.
//!
//! **Non-goals**
//! - Owning the DOM types themselves (that is `rustium-dom`); the parser
//!   constructs trees made of DOM-owned nodes. Element name atoms used by
//!   the tree builder live in a parser-side table and never enter the DOM.
//! - CSS parsing (that is `rustium-css`; this crate only locates style
//!   element content and hands the raw text over).
//! - Script execution (fragment parsing disables scripting entirely).
//!
//! Phase 2 status: full HTML5 tree construction via the adopted library
//! (ADR-0004) with namespaces (HTML/SVG/MathML), DOCTYPE data, template
//! content fragments and fragment parsing. Error-recovery conformance
//! against the vendored WPT corpus (`tests/conformance/html5lib-tree`)
//! is the Phase 2 exit criterion. Input is UTF-8 text; encoding sniffing
//! is a later phase.

use std::cell::{Ref, RefCell};
use std::collections::HashMap;

use html5ever::driver::ParseOpts;
use html5ever::tendril::Tendril;
use html5ever::tendril::TendrilSink;
use html5ever::tendril::fmt::UTF8;
use html5ever::tree_builder::{
    ElementFlags, NodeOrText, QuirksMode as ParserQuirksMode, TreeBuilderOpts, TreeSink,
};
use html5ever::{Attribute, QualName, parse_document as parse_document_with};
use html5ever::{LocalName, ns};
use rustium_core::Result;
use rustium_dom::{Attribute as DomAttribute, Namespace, NodeId, QuirksMode, Tree};

/// Version of the `rustium-html` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The outcome of parsing a document.
#[derive(Debug, Clone)]
pub struct ParsedDocument {
    /// The constructed DOM tree (always produced; HTML recovery never
    /// aborts).
    pub tree: Tree,
    /// Parse errors reported by the tree builder, in order.
    ///
    /// Recovery per specification continues after errors; these are
    /// surfaced so callers (and later devtools) can decide what to do.
    pub parse_errors: Vec<String>,
    /// `<template>` content fragments, keyed by the template element.
    ///
    /// Each fragment is an unattached fragment node holding the
    /// template's parsed content (its "document fragment" per the DOM
    /// spec). Templates without parsed content are absent.
    pub template_contents: HashMap<NodeId, NodeId>,
}

/// The outcome of parsing an HTML fragment.
#[derive(Debug, Clone)]
pub struct ParsedFragment {
    /// The constructed DOM tree. It contains the synthetic `<html>`
    /// fragment root plus the parsed fragment content; the context
    /// element itself is not materialized as a node.
    pub tree: Tree,
    /// The synthetic `<html>` root; its children are the fragment's
    /// top-level nodes (this is what `innerHTML` returns).
    pub root: NodeId,
    /// Parse errors reported by the tree builder, in order.
    pub parse_errors: Vec<String>,
    /// `<template>` content fragments, keyed by the template element
    /// (same semantics as [`ParsedDocument::template_contents`]).
    pub template_contents: HashMap<NodeId, NodeId>,
}

/// Parses an HTML document from UTF-8 text.
///
/// The scripting flag is disabled: the parser always produces a static
/// tree. Script execution is the shell's concern (Phase 6, ADR-0012);
/// `<noscript>` contents therefore parse as markup at this stage.
///
/// # Errors
/// Returns [`Error`] only if parsing fails at the infrastructure level;
/// HTML-level issues are recovered from and reported in
/// [`ParsedDocument::parse_errors`].
pub fn parse_document(input: &str) -> Result<ParsedDocument> {
    let sink = Sink::new();
    let parser = parse_document_with(sink, parse_opts());
    Ok(parser.one(input))
}

/// The parse options used everywhere: scripting disabled, everything
/// else default.
fn parse_opts() -> ParseOpts {
    ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: false,
            ..TreeBuilderOpts::default()
        },
        ..ParseOpts::default()
    }
}

/// The parsing context for fragment parsing: an element name plus its
/// namespace, mirroring `innerHTML`'s context element.
///
/// The local name is used exactly as given (fragment contexts in foreign
/// content keep their case, e.g. `foreignObject`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FragmentContext {
    /// The context element's namespace.
    pub namespace: Namespace,
    /// The context element's local name (e.g. `div`, `svg`, `mtext`).
    pub local_name: String,
}

impl FragmentContext {
    /// An HTML-namespace context element.
    #[must_use]
    pub fn html(local_name: &str) -> Self {
        Self {
            namespace: Namespace::Html,
            local_name: local_name.to_string(),
        }
    }
}

/// Parses an HTML fragment in the given context (the `innerHTML`
/// algorithm; no script execution).
///
/// # Errors
/// Returns [`Error`] if the context namespace is not one of HTML/SVG/
/// `MathML` (the namespaces the HTML fragment algorithm supports), or
/// on infrastructure failure.
///
/// # Panics
/// Never panics on parser output: the synthetic `<html>` fragment root
/// is guaranteed by the fragment algorithm itself (the adopted library
/// always appends it), and the `expect` documents that invariant.
pub fn parse_fragment(context: &FragmentContext, input: &str) -> Result<ParsedFragment> {
    let ns = match context.namespace {
        Namespace::Html => ns!(html),
        Namespace::Svg => ns!(svg),
        Namespace::MathMl => ns!(mathml),
        Namespace::Other(_) => {
            return Err(rustium_core::Error::NotImplemented(
                "fragment parsing in non-HTML/SVG/MathML namespaces",
            ));
        }
    };
    let context_name = QualName::new(None, ns, LocalName::from(context.local_name.clone()));
    let sink = Sink::new();
    let parser = html5ever::parse_fragment(sink, parse_opts(), context_name, Vec::new(), false);
    let parsed: ParsedDocument = parser.one(input);
    let ParsedDocument {
        tree,
        parse_errors,
        template_contents,
    } = parsed;
    // The fragment root is the synthetic `<html>` element the tree
    // builder appends to the (fresh) document.
    let document = tree.document();
    let root = tree
        .children(document)
        .iter()
        .copied()
        .find(|&node| {
            tree.element(node)
                .is_some_and(|element| element.local_name == "html")
        })
        .expect("fragment parsing always creates a synthetic html root");
    Ok(ParsedFragment {
        tree,
        root,
        parse_errors,
        template_contents,
    })
}

/// Maps a parser namespace to the DOM namespace enum.
fn dom_namespace(ns: &html5ever::Namespace) -> Namespace {
    if *ns == ns!(html) {
        Namespace::Html
    } else if *ns == ns!(svg) {
        Namespace::Svg
    } else if *ns == ns!(mathml) {
        Namespace::MathMl
    } else {
        Namespace::Other(ns.to_string())
    }
}

/// The parser's tree sink: bridges the tree builder to `rustium-dom`.
struct Sink {
    tree: RefCell<Tree>,
    /// Qualified element names live here for the lifetime of parsing; the
    /// tree builder borrows them in `elem_name`. The DOM itself stores
    /// plain strings.
    names: RefCell<HashMap<NodeId, QualName>>,
    /// `<template>` contents fragments, keyed by the template element.
    templates: RefCell<HashMap<NodeId, NodeId>>,
    errors: RefCell<Vec<String>>,
    quirks: RefCell<QuirksMode>,
}

impl Sink {
    fn new() -> Self {
        Self {
            tree: RefCell::new(Tree::new()),
            names: RefCell::new(HashMap::new()),
            templates: RefCell::new(HashMap::new()),
            errors: RefCell::new(Vec::new()),
            quirks: RefCell::new(QuirksMode::NoQuirks),
        }
    }

    fn to_dom_attributes(attrs: &[Attribute]) -> Vec<DomAttribute> {
        attrs
            .iter()
            .map(|attr| DomAttribute {
                // The tree builder already adjusted names: HTML names are
                // lowercase from the tokenizer, SVG/MathML names keep
                // their spec-adjusted case, and foreign-attribute
                // namespaces arrive as `prefix` (e.g. `xlink`).
                prefix: attr
                    .name
                    .prefix
                    .as_ref()
                    .map(std::string::ToString::to_string),
                name: attr.name.local.to_string(),
                value: attr.value.to_string(),
            })
            .collect()
    }
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = ParsedDocument;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> Self::Output {
        let mut tree = self.tree.into_inner();
        tree.set_quirks_mode(self.quirks.into_inner());
        ParsedDocument {
            tree,
            parse_errors: self.errors.into_inner(),
            template_contents: self.templates.into_inner(),
        }
    }

    fn parse_error(&self, msg: std::borrow::Cow<'static, str>) {
        self.errors.borrow_mut().push(msg.into_owned());
    }

    fn get_document(&self) -> Self::Handle {
        self.tree.borrow().document()
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        Ref::map(self.names.borrow(), |names| {
            names
                .get(target)
                .expect("elem_name is only called on created elements")
        })
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let namespace = dom_namespace(&name.ns);
        // The tree builder hands us the per-spec adjusted local name
        // (HTML names are lowercase; SVG/MathML keep their adjusted
        // case), and `create_element_in` preserves that.
        let id = self.tree.borrow_mut().create_element_in(
            namespace.clone(),
            &name.local,
            Self::to_dom_attributes(&attrs),
        );
        // A `<template>` element always has a content fragment (even
        // when empty), like `template.content` in the DOM.
        if namespace == Namespace::Html && &*name.local == "template" {
            let contents = self.tree.borrow_mut().create_fragment();
            self.templates.borrow_mut().insert(id, contents);
        }
        self.names.borrow_mut().insert(id, name);
        id
    }

    fn create_comment(&self, text: Tendril<UTF8>) -> Self::Handle {
        self.tree.borrow_mut().create_comment(text.as_ref())
    }

    fn create_pi(&self, target: Tendril<UTF8>, data: Tendril<UTF8>) -> Self::Handle {
        self.tree
            .borrow_mut()
            .create_processing_instruction(target.as_ref(), data.as_ref())
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        match child {
            NodeOrText::AppendNode(node) => self.tree.borrow_mut().append(*parent, node),
            NodeOrText::AppendText(text) => {
                self.tree.borrow_mut().append_text(*parent, text.as_ref());
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        // The tree builder's foster-parenting insertion point: if the
        // element (the last table) is in the tree, insert immediately
        // before it; otherwise append into the element above it in the
        // stack of open elements (where the table would have gone).
        if self.tree.borrow().parent(*element).is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: Tendril<UTF8>,
        public_id: Tendril<UTF8>,
        system_id: Tendril<UTF8>,
    ) {
        let document = self.tree.borrow().document();
        let doctype = rustium_dom::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        };
        let id = self.tree.borrow_mut().create_doctype(doctype);
        self.tree.borrow_mut().append(document, id);
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        self.templates
            .borrow_mut()
            .entry(*target)
            .or_insert_with(|| self.tree.borrow_mut().create_fragment())
            .to_owned()
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: ParserQuirksMode) {
        let mode = match mode {
            ParserQuirksMode::Quirks => QuirksMode::Quirks,
            ParserQuirksMode::LimitedQuirks => QuirksMode::LimitedQuirks,
            ParserQuirksMode::NoQuirks => QuirksMode::NoQuirks,
        };
        self.quirks.replace(mode);
    }

    fn append_before_sibling(&self, sibling: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        match new_node {
            NodeOrText::AppendNode(node) => {
                self.tree.borrow_mut().append_before_sibling(*sibling, node);
            }
            NodeOrText::AppendText(text) => {
                // Insert a text node before the sibling, merging with a
                // preceding text sibling when possible.
                let parent = self.tree.borrow().parent(*sibling);
                if let Some(parent) = parent {
                    let mut tree = self.tree.borrow_mut();
                    if let Some(prev) = tree.children(parent).iter().rev().find(|&&c| c != *sibling)
                    {
                        let prev = *prev;
                        if tree.text(prev).is_some() {
                            tree.append_text(prev, text.as_ref());
                            return;
                        }
                    }
                    let id = tree.create_text(text.as_ref());
                    tree.append_before_sibling(*sibling, id);
                }
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<Attribute>) {
        let mut tree = self.tree.borrow_mut();
        let Some(element) = tree.element_mut(*target) else {
            return;
        };
        for attr in attrs {
            let name = attr.name.local.to_string();
            let value = attr.value.to_string();
            if element.attributes.iter().any(|a| a.name == name) {
                continue;
            }
            element.attributes.push(DomAttribute {
                prefix: attr
                    .name
                    .prefix
                    .as_ref()
                    .map(std::string::ToString::to_string),
                name,
                value,
            });
        }
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.tree.borrow_mut().detach(*target);
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        self.tree.borrow_mut().reparent_children(*node, *new_parent);
    }
}

/// Collects the contents of `<style>` elements (in document order) and
/// parses them as CSS stylesheets.
///
/// This is the document-level HTML semantics for styling in Phase 1;
/// external stylesheets (`<link>`) are a later phase. Only
/// HTML-namespace `<style>` elements are considered (SVG `<style>` is
/// collected in a later styling phase).
#[must_use]
pub fn stylesheets_from_document(parsed: &ParsedDocument) -> Vec<rustium_css::Stylesheet> {
    let mut sheets = Vec::new();
    for node in parsed.tree.descendants(parsed.tree.document()) {
        if parsed.tree.element(node).is_some_and(|element| {
            element.namespace == Namespace::Html && element.local_name == "style"
        }) {
            let text: String = parsed
                .tree
                .children(node)
                .iter()
                .filter_map(|&child| parsed.tree.text(child))
                .collect();
            sheets.push(rustium_css::parse(&text));
        }
    }
    sheets
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustium_dom::NodeKind;

    fn parse(input: &str) -> ParsedDocument {
        parse_document(input).expect("parse")
    }

    /// Finds the first child element with the given tag name.
    fn child_by_tag(tree: &Tree, parent: NodeId, tag: &str) -> NodeId {
        tree.children(parent)
            .iter()
            .find(|&&child| {
                matches!(tree.kind(child), NodeKind::Element(_))
                    && tree.element(child).unwrap().local_name == tag
            })
            .copied()
            .expect("child element")
    }

    #[test]
    fn parses_a_well_formed_document() {
        let parsed =
            parse("<!DOCTYPE html><html><body><h1 class=\"t\">Hi</h1><p>One</p></body></html>");
        let tree = &parsed.tree;
        let html = child_by_tag(tree, tree.document(), "html");
        let body = child_by_tag(tree, html, "body");
        let h1 = child_by_tag(tree, body, "h1");
        assert_eq!(tree.element(h1).unwrap().local_name, "h1");
        assert!(tree.has_class(h1, "t"));
        assert_eq!(
            tree.text(*tree.children(h1).first().expect("text")),
            Some("Hi")
        );
        assert_eq!(parsed.parse_errors, Vec::<String>::new());
    }

    #[test]
    fn html_structure_is_implied_like_in_browsers() {
        // The tree builder must synthesize html/head/body per the
        // specification.
        let parsed = parse("<p>Hello</p>");
        let tree = &parsed.tree;
        let html = child_by_tag(tree, tree.document(), "html");
        assert_eq!(tree.element(html).unwrap().local_name, "html");
        let body = child_by_tag(tree, html, "body");
        let p = child_by_tag(tree, body, "p");
        assert_eq!(tree.element(p).unwrap().local_name, "p");
    }

    #[test]
    fn doctype_sets_no_quirks_and_is_recorded() {
        let parsed = parse("<!DOCTYPE html><html></html>");
        assert_eq!(parsed.tree.quirks_mode(), QuirksMode::NoQuirks);

        // A doctype node is appended to the document alongside <html>.
        let tree = &parsed.tree;
        let doctype = tree.children(tree.document())[0];
        let NodeKind::Doctype(data) = tree.kind(doctype) else {
            panic!("expected doctype node");
        };
        assert_eq!(data.name, "html");
        assert_eq!(data.public_id, "");
        assert_eq!(data.system_id, "");
    }

    #[test]
    fn doctype_ids_are_preserved() {
        let parsed = parse("<!DOCTYPE html PUBLIC \"pub-id\" \"sys-id\"><html></html>");
        let tree = &parsed.tree;
        let doctype = tree.children(tree.document())[0];
        let NodeKind::Doctype(data) = tree.kind(doctype) else {
            panic!("expected doctype node");
        };
        assert_eq!(data.public_id, "pub-id");
        assert_eq!(data.system_id, "sys-id");
    }

    #[test]
    fn foreign_content_elements_keep_namespaces_and_case() {
        let parsed = parse(
            "<!DOCTYPE html><html><body><svg><foreignObject><p>hi</p></foreignObject></svg></body></html>",
        );
        let tree = &parsed.tree;
        let svg = tree
            .descendants(tree.document())
            .find(|&n| tree.element(n).is_some_and(|e| e.local_name == "svg"))
            .expect("svg element");
        assert_eq!(tree.element(svg).unwrap().namespace, Namespace::Svg);

        let fo = tree
            .descendants(tree.document())
            .find(|&n| {
                tree.element(n)
                    .is_some_and(|e| e.local_name == "foreignObject")
            })
            .expect("foreignObject element");
        assert_eq!(tree.element(fo).unwrap().namespace, Namespace::Svg);
    }

    #[test]
    fn mathml_elements_get_the_mathml_namespace() {
        let parsed = parse("<!DOCTYPE html><html><body><math><mi>x</mi></math></body></html>");
        let math = tree_find(&parsed.tree, "math").expect("math element");
        assert_eq!(
            parsed.tree.element(math).unwrap().namespace,
            Namespace::MathMl
        );
        let mi = tree_find(&parsed.tree, "mi").expect("mi element");
        assert_eq!(
            parsed.tree.element(mi).unwrap().namespace,
            Namespace::MathMl
        );
    }

    fn tree_find(tree: &Tree, tag: &str) -> Option<NodeId> {
        tree.descendants(tree.document())
            .find(|&n| tree.element(n).is_some_and(|e| e.local_name == tag))
    }

    #[test]
    fn svg_attribute_case_and_prefixes_survive() {
        let parsed = parse(
            "<!DOCTYPE html><html><body><svg viewBox=\"0 0 1 1\" xlink:href=\"#a\"><path d=\"M0\"/></svg></body></html>",
        );
        let svg = tree_find(&parsed.tree, "svg").expect("svg element");
        let element = parsed.tree.element(svg).unwrap();
        assert!(
            element
                .attributes
                .iter()
                .any(|a| a.name == "viewBox" && a.prefix.is_none() && a.value == "0 0 1 1")
        );
        let link = element
            .attributes
            .iter()
            .find(|a| a.name == "href")
            .expect("xlink:href attribute");
        assert_eq!(link.prefix.as_deref(), Some("xlink"));
        assert_eq!(link.value, "#a");
    }

    #[test]
    fn template_content_is_kept_as_a_fragment() {
        let parsed = parse(
            "<!DOCTYPE html><html><body><template><p>In template</p></template></body></html>",
        );
        assert_eq!(parsed.template_contents.len(), 1);
        let (&template_id, &contents_id) = parsed.template_contents.iter().next().unwrap();
        assert_eq!(
            parsed.tree.element(template_id).unwrap().local_name,
            "template"
        );
        // The fragment holds the parsed children; the template element
        // itself has none in the main tree.
        assert_eq!(parsed.tree.children(template_id).len(), 0);
        let children = parsed.tree.children(contents_id);
        assert_eq!(children.len(), 1);
        assert_eq!(parsed.tree.element(children[0]).unwrap().local_name, "p");
    }

    #[test]
    fn fragment_parses_in_html_context() {
        let parsed = parse_fragment(&FragmentContext::html("div"), "<span>hi</span>text")
            .expect("fragment parse");
        let children = parsed.tree.children(parsed.root);
        assert_eq!(children.len(), 2);
        assert_eq!(parsed.tree.element(children[0]).unwrap().local_name, "span");
        assert_eq!(parsed.tree.text(children[1]), Some("text"));
        assert_eq!(parsed.parse_errors, Vec::<String>::new());
    }

    #[test]
    fn fragment_parses_in_foreign_context() {
        // In an SVG context, `title` is an SVG element and `p` is not.
        let parsed = parse_fragment(
            &FragmentContext {
                namespace: Namespace::Svg,
                local_name: "svg".into(),
            },
            "<title>t</title>",
        )
        .expect("fragment parse");
        let children = parsed.tree.children(parsed.root);
        assert_eq!(children.len(), 1);
        let element = parsed.tree.element(children[0]).unwrap();
        assert_eq!(element.local_name, "title");
        assert_eq!(element.namespace, Namespace::Svg);
    }

    #[test]
    fn fragment_context_element_is_not_a_fragment_child() {
        let parsed =
            parse_fragment(&FragmentContext::html("div"), "<p>x</p>").expect("fragment parse");
        // The synthetic root's only child is the parsed <p>; the context
        // element itself never appears.
        let children = parsed.tree.children(parsed.root);
        assert_eq!(children.len(), 1);
        assert_eq!(parsed.tree.element(children[0]).unwrap().local_name, "p");
    }

    #[test]
    fn collects_style_elements_as_stylesheets() {
        let parsed = parse(
            "<html><head><style>p { color: red; }</style></head><body><p>x</p></body></html>",
        );
        let sheets = stylesheets_from_document(&parsed);
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].rules.len(), 1);
        assert_eq!(sheets[0].rules[0].declarations[0].property, "color");
    }
}
