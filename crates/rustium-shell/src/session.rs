//! Persistent page session for application consumers (ADR-0027).
//!
//! One `PageSession` owns one `ScriptRuntime` for the lifetime of the
//! page. Scripts run once; input events dispatch through the live DOM
//! and repaint without re-running them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rustium_core::Result;
use rustium_dom::{NodeId, Tree};
use rustium_html::ParsedDocument;
use rustium_layout::{DisplayList, Size};
use rustium_storage::CookieJar;
use rustium_webapi::{DomState, ScriptRuntime};

use crate::{DocumentSecurity, ScriptedPage, document_csp, inline_scripts};

/// A live page with a persistent script runtime and painted snapshot.
pub struct PageSession {
    /// Final URL after redirects; `None` for in-memory documents
    /// built from an HTML string (ADR-0053).
    url: Option<String>,
    state: Rc<RefCell<DomState>>,
    runtime: ScriptRuntime,
    template_contents: std::collections::HashMap<rustium_dom::NodeId, rustium_dom::NodeId>,
    script_errors: Vec<String>,
    parse_errors: Vec<String>,
    /// Subresource loader for navigation sessions (ADR-0054);
    /// `None` for HTML-string sessions. Shared with the script
    /// fetch host (ADR-0057).
    loader: Option<Rc<RefCell<crate::loader::Loader>>>,
    /// Subresource load failures from the latest repaint.
    load_errors: Vec<String>,
    page: ScriptedPage,
    viewport: Size,
    scroll_offsets: HashMap<NodeId, (f32, f32)>,
    /// Keyboard focus set by the last host click (ADR-0055).
    focus: Option<NodeId>,
    /// Document-level scroll offset in CSS pixels (ADR-0055).
    doc_scroll_y: f32,
}

impl std::fmt::Debug for PageSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageSession")
            .field("url", &self.url)
            .field("script_errors", &self.script_errors.len())
            .finish_non_exhaustive()
    }
}

/// Nearest `<form>` ancestor of `node` (including itself).
fn form_ancestor(tree: &Tree, node: NodeId) -> Option<NodeId> {
    let mut current = Some(node);
    while let Some(node) = current {
        if tree
            .element(node)
            .is_some_and(|element| element.local_name == "form")
        {
            return Some(node);
        }
        current = tree.parent(node);
    }
    None
}

/// Whether `node` activates form submission when clicked:
/// `<input type=submit>`, or `<button>` with missing/`submit` type.
fn is_submit_control(tree: &Tree, node: NodeId) -> bool {
    let Some(element) = tree.element(node) else {
        return false;
    };
    let ty = tree
        .attribute(node, "type")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match element.local_name.as_str() {
        "input" => ty == "submit",
        "button" => ty.is_empty() || ty == "submit",
        _ => false,
    }
}

/// Concatenated descendant text (textarea initial value).
fn text_content(tree: &Tree, node: NodeId) -> String {
    tree.descendants(node)
        .filter_map(|descendant| tree.text(descendant))
        .collect()
}

/// Successful-control collection for submission (ADR-0056), in
/// document order: named, enabled `input`/`textarea` descendants,
/// checkbox/radio only when checked (value defaults to `"on"`),
/// submit controls only via the activated `submitter`. `<select>`
/// has no implemented value model yet and contributes nothing.
fn collect_successful_controls(
    tree: &Tree,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for node in tree.descendants(form) {
        let Some(element) = tree.element(node) else {
            continue;
        };
        if tree.attribute(node, "disabled").is_some() {
            continue;
        }
        let name = tree.attribute(node, "name").unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let value = tree.attribute(node, "value").unwrap_or_default();
        let included = match element.local_name.as_str() {
            "input" => {
                let ty = tree
                    .attribute(node, "type")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                match ty.as_str() {
                    "checkbox" | "radio" => {
                        if tree.attribute(node, "checked").is_some() {
                            Some(if value.is_empty() {
                                "on".to_owned()
                            } else {
                                value.to_owned()
                            })
                        } else {
                            None
                        }
                    }
                    "submit" => (submitter == Some(node)).then(|| value.to_owned()),
                    "button" | "reset" | "file" | "image" => None,
                    _ => Some(value.to_owned()),
                }
            }
            "textarea" => Some(
                tree.attribute(node, "value")
                    .map_or_else(|| text_content(tree, node), str::to_owned),
            ),
            "button" => (submitter == Some(node)).then(|| value.to_owned()),
            _ => None,
        };
        if let Some(value) = included {
            pairs.push((name.to_owned(), value));
        }
    }
    pairs
}

/// `application/x-www-form-urlencoded` serialization (ADR-0056).
fn encode_form_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| {
            format!(
                "{}={}",
                url_encode_component(name),
                url_encode_component(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn url_encode_component(text: &str) -> String {
    use std::fmt::Write as _;

    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                encoded.push(byte as char);
            }
            b' ' => encoded.push('+'),
            _ => {
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

/// Whether `node` is a text-editable element for keyboard input
/// (ADR-0055): `<textarea>`, or `<input>` with a missing/text-like
/// `type`.
fn is_editable(tree: &Tree, node: NodeId) -> bool {
    let Some(element) = tree.element(node) else {
        return false;
    };
    match element.local_name.as_str() {
        "textarea" => true,
        "input" => {
            let input_type = tree
                .attribute(node, "type")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            matches!(
                input_type.as_str(),
                "" | "text" | "search" | "url" | "email" | "password" | "tel" | "number"
            )
        }
        _ => false,
    }
}

/// Applies the default key edit to an editable element's `value`
/// attribute (textarea content/editing share the attribute in this
/// milestone). Returns whether the value changed.
fn apply_edit(tree: &mut Tree, node: NodeId, key: &str) -> bool {
    let current = tree.attribute(node, "value").unwrap_or_default().to_owned();
    let is_textarea = tree
        .element(node)
        .is_some_and(|element| element.local_name == "textarea");
    let next = match key {
        "Backspace" => {
            let mut chars = current.chars();
            match chars.next_back() {
                Some(_) => chars.as_str().to_owned(),
                None => return false,
            }
        }
        "Enter" if is_textarea => format!("{current}\n"),
        _ if key.chars().count() == 1 => format!("{current}{key}"),
        _ => return false,
    };
    if next == current {
        return false;
    }
    set_value_attribute(tree, node, &next);
    true
}

fn set_value_attribute(tree: &mut Tree, node: NodeId, value: &str) {
    if let Some(element) = tree.element_mut(node) {
        if let Some(attribute) = element
            .attributes
            .iter_mut()
            .find(|attribute| attribute.name == "value")
        {
            attribute.value.clear();
            attribute.value.push_str(value);
        } else {
            element.attributes.push(rustium_dom::Attribute {
                prefix: None,
                name: "value".to_owned(),
                value: value.to_owned(),
            });
        }
    }
}

/// The origin of a fetched URL, for same-origin storage carries
/// (ADR-0064). Unparseable URLs have no origin.
fn origin_of(url: &str) -> Option<rustium_security::Origin> {
    rustium_security::Origin::parse(url).ok()
}

/// The storage key of a URL's origin (`scheme://host[:port]`,
/// ADR-0065), or `None` when the URL has no origin.
fn origin_key(url: &str) -> Option<String> {
    origin_of(url).map(|origin| origin.to_string())
}

/// Escapes interpolated text for the error page (URLs and transport
/// reasons are attacker-influenced strings).
fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

impl PageSession {
    /// Parses `html`, runs inline scripts once and paints at `viewport`.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] for infrastructure failures
    /// (parse, external scripts, PNG encoding).
    pub fn new(html: &str, viewport: Size) -> Result<Self> {
        Self::new_with_security(html, viewport, DocumentSecurity::local_file())
    }

    /// Creates a session with an explicit navigation origin and CSP
    /// response headers. Meta policies are intersected by the shell
    /// (ADR-0033).
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] for infrastructure failures.
    pub fn new_with_security(
        html: &str,
        viewport: Size,
        security: DocumentSecurity,
    ) -> Result<Self> {
        Self::build(html, viewport, security, None)
    }

    /// Shared constructor. With `loader_base` (final document URL +
    /// shared cookie jar) the session loads subresources (ADR-0054);
    /// without it, behavior is the original inline-only semantics.
    fn build(
        html: &str,
        viewport: Size,
        security: DocumentSecurity,
        loader_base: Option<(String, Arc<CookieJar>)>,
    ) -> Result<Self> {
        Self::build_with_storage(html, viewport, security, loader_base, &[], 1)
    }

    /// Like [`Self::build`], but preloads same-origin `localStorage`
    /// entries and the reported `history.length` before document
    /// scripts run (navigation carry-over, ADR-0064).
    fn build_with_storage(
        html: &str,
        viewport: Size,
        security: DocumentSecurity,
        loader_base: Option<(String, Arc<CookieJar>)>,
        local_storage: &[(String, String)],
        history_length: usize,
    ) -> Result<Self> {
        let parsed = rustium_html::parse_document(html)?;
        let security = security.with_meta_csp(&document_csp(&parsed.tree));
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::with_policy(Rc::clone(&state), security.dom_policy())?;
        runtime.restore_local_storage(local_storage.to_vec());
        runtime.set_history_length(history_length);
        // <base href> retargets relative resolution (ADR-0061); the
        // fallback is the final document URL for fetched documents.
        let effective_base = crate::document_base_url(
            &parsed.tree,
            loader_base.as_ref().map(|(url, _)| url.as_str()),
        );
        let loader = match loader_base {
            Some((base_url, jar)) => {
                runtime.set_document_url(Some(base_url.clone()));
                let loader = crate::loader::Loader::new(
                    effective_base.clone().unwrap_or(base_url),
                    security.origin().clone(),
                    security.csp().clone(),
                    jar,
                )
                .map_err(rustium_core::Error::Io)?;
                let cell = Rc::new(RefCell::new(loader));
                runtime.set_fetch_host(Rc::new(crate::loader::LoaderFetchHost::new(Rc::clone(
                    &cell,
                ))))?;
                let module_host = crate::loader::LoaderModuleHost::new(Rc::clone(&cell));
                runtime.set_module_host(Rc::new(move |specifier: &str| {
                    module_host.source(specifier)
                }));
                Some(cell)
            }
            None => None,
        };
        runtime.set_document_base_url(effective_base);
        let mut load_errors = Vec::new();
        let script_sources = match &loader {
            Some(cell) => {
                let (sources, errors) =
                    crate::loader::collect_scripts(&parsed.tree, &mut cell.borrow_mut());
                load_errors.extend(errors);
                sources
            }
            None => inline_scripts(&parsed.tree)?,
        };
        let mut script_errors = Vec::new();
        for source in &script_sources {
            if let Err(error) = runtime.execute(source) {
                script_errors.push(error.to_string());
            }
        }
        // ES modules (ADR-0067): each `<script type="module" src>`
        // (or an inline module with a base URL) is an entry point.
        // Collect first, then execute: the module host re-borrows the
        // loader, so no loader borrow may be held across execution.
        let module_entries = match &loader {
            Some(cell) => {
                crate::loader::collect_module_entries(&parsed.tree, &mut cell.borrow_mut())
            }
            None => Vec::new(),
        };
        for entry in &module_entries {
            if let Err(error) = runtime.execute_module(entry) {
                script_errors.push(error.to_string());
            }
        }
        if let Some(cell) = &loader {
            let module_errors = cell.borrow_mut().take_module_errors();
            load_errors.extend(module_errors);
        }
        let document = state.borrow().tree.document();
        let _ = runtime.dispatch_event(document, "load")?;
        let template_contents = parsed.template_contents.clone();
        let parse_errors = parsed.parse_errors;
        let mut session = Self {
            url: None,
            state,
            runtime,
            template_contents,
            script_errors,
            parse_errors,
            loader,
            load_errors,
            page: ScriptedPage {
                display_list: DisplayList::default(),
                png: Vec::new(),
                parse_errors: Vec::new(),
                script_errors: Vec::new(),
                canvas: viewport,
            },
            viewport,
            scroll_offsets: HashMap::new(),
            focus: None,
            doc_scroll_y: 0.0,
        };
        session.repaint_with_scroll(viewport)?;
        Ok(session)
    }

    /// Loads `url` over HTTP(S) and builds a live session for the
    /// fetched document (ADR-0053, P7-0 navigation glue).
    ///
    /// Redirects are followed (`RedirectPolicy::default()`, five
    /// hops, per-hop policy checks). The session's security context
    /// uses the **final** URL's origin and intersects the response
    /// `Content-Security-Policy` headers with the document's meta
    /// policy. Any HTTP status renders its body, decoded by
    /// determined charset (ADR-0060).
    ///
    /// Fetch failures (invalid URL, policy denial, transport or
    /// redirect errors) do not fail this call: they produce a
    /// session over a local error page naming the URL and reason,
    /// with `url()` still reporting the requested URL.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] only for infrastructure
    /// failures inside session construction (TLS client creation
    /// for subresources, or a paint failure). Subresource load
    /// failures are reported in `load_errors`, not here.
    pub fn load_url(url: &str, viewport: Size) -> Result<Self> {
        Self::load_url_with_jar(url, viewport, Arc::new(CookieJar::new(None)))
    }

    /// Like [`Self::load_url`], but subresource requests send and
    /// store cookies through the shared profile `jar` (ADR-0054).
    /// An application keeps one jar for its whole profile lifetime
    /// and passes an `Arc` clone per navigation.
    ///
    /// # Errors
    /// Same infrastructure failures as [`Self::load_url`].
    pub fn load_url_with_jar(url: &str, viewport: Size, jar: Arc<CookieJar>) -> Result<Self> {
        Self::load_url_with_storage(url, viewport, jar, &|_origin| Vec::new())
    }

    /// Like [`Self::load_url_with_jar`], but seeds `localStorage` for
    /// the loaded origin from a host callback *before* document
    /// scripts run (ADR-0065 persistence). `storage_for` receives the
    /// document origin (e.g. `https://example.com`) and returns the
    /// persisted entries.
    ///
    /// # Errors
    /// Same infrastructure failures as [`Self::load_url`].
    pub fn load_url_with_storage(
        url: &str,
        viewport: Size,
        jar: Arc<CookieJar>,
        storage_for: &dyn Fn(&str) -> Vec<(String, String)>,
    ) -> Result<Self> {
        match Self::fetch_document(url, &jar) {
            Ok((final_url, security, html)) => {
                let seeded =
                    origin_key(&final_url).map_or_else(Vec::new, |origin| storage_for(&origin));
                let mut session = Self::build_with_storage(
                    &html,
                    viewport,
                    security,
                    Some((final_url.clone(), jar)),
                    &seeded,
                    1,
                )?;
                session.url = Some(final_url);
                // Scripts may queue a navigation during load
                // (location assignment); follow it like a redirect
                // chain, bounded (ADR-0057).
                for _ in 0..5 {
                    if !session.process_pending_navigation(viewport)? {
                        break;
                    }
                }
                Ok(session)
            }
            Err(reason) => Self::error_page(url, &reason, viewport),
        }
    }

    /// Fetches and security-wraps one document. The error string is
    /// the human-readable reason shown on the error page.
    fn fetch_document(
        url: &str,
        jar: &CookieJar,
    ) -> std::result::Result<(String, DocumentSecurity, String), String> {
        Self::fetch_document_with(url, jar, "GET", None, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_document_with(
        url: &str,
        jar: &CookieJar,
        method: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> std::result::Result<(String, DocumentSecurity, String), String> {
        let origin = rustium_security::Origin::parse(url).map_err(|error| error.to_string())?;
        // Navigation fetch: the top-level document and its redirects
        // (including cross-origin http→https upgrades) must load, so
        // third-party blocking is off here (ADR-0053 decision 2).
        // Subresource fetches later use the strict loader policy.
        let policy = rustium_security::FetchPolicy::new(Some(origin.clone()), false);
        let fetcher = rustium_network::Fetcher::new(policy).map_err(|error| error.to_string())?;
        let mut headers = Vec::new();
        let cookies = jar
            .cookies_for(&origin, false)
            .map_err(|error| error.to_string())?;
        if !cookies.is_empty() {
            let value = cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            headers.push(("Cookie".to_owned(), value));
        }
        if let Some(content_type) = content_type {
            headers.push(("Content-Type".to_owned(), content_type.to_owned()));
        }
        let request = rustium_network::Request {
            url: url.to_owned(),
            method: method.to_owned(),
            headers,
            body,
        };
        let response = fetcher
            .fetch_with_redirects(&request, rustium_network::RedirectPolicy::default())
            .map_err(|error| error.to_string())?;
        jar.store_response(&response, std::time::SystemTime::now())
            .map_err(|error| error.to_string())?;
        let final_origin = rustium_security::Origin::parse(&response.url).unwrap_or(origin);
        let security = DocumentSecurity::local_file()
            .with_origin(final_origin)
            .with_response_headers(&response.headers)
            .with_block_third_party(true);
        let html = crate::encoding::decode_document(&response.body, &response.headers);
        Ok((response.url, security, html))
    }

    /// Builds a session over a local error page (ADR-0053).
    fn error_page(url: &str, reason: &str, viewport: Size) -> Result<Self> {
        let html = format!(
            "<!DOCTYPE html><html><head><title>Failed to load</title></head><body>\
             <h1>Failed to load</h1><p>{}</p><p>{}</p></body></html>",
            escape_html(url),
            escape_html(reason)
        );
        let security = match rustium_security::Origin::parse(url) {
            Ok(origin) => DocumentSecurity::local_file().with_origin(origin),
            Err(_) => DocumentSecurity::local_file(),
        };
        let mut session = Self::build(&html, viewport, security, None)?;
        session.url = Some(url.to_owned());
        Ok(session)
    }

    /// Subresource load failures observed by this session
    /// (deduplicated across repaints; ADR-0054).
    #[must_use]
    pub fn load_errors(&self) -> &[String] {
        &self.load_errors
    }

    /// The final URL this session loaded (`None` for documents built
    /// from an HTML string). Error-page sessions report the
    /// requested URL.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// The URL pushed by `history.pushState`/`replaceState`, if any
    /// (ADR-0065). Applications record it in their history stack and
    /// update the address bar without navigating.
    pub fn take_pending_history_push(&mut self) -> Option<String> {
        self.runtime.take_pending_history_push()
    }

    /// The session's current `localStorage` entries in insertion
    /// order, for persistence (ADR-0065).
    #[must_use]
    pub fn local_storage_entries(&self) -> Vec<(String, String)> {
        self.runtime.local_storage_entries()
    }

    /// Returns the underlying DOM state (for diagnostics/tests).
    #[must_use]
    pub const fn state(&self) -> &Rc<RefCell<DomState>> {
        &self.state
    }

    /// Current virtual-clock time in milliseconds (ADR-0055).
    #[must_use]
    pub fn virtual_now(&self) -> u64 {
        self.runtime.virtual_now()
    }

    /// Earliest pending timer deadline on the virtual clock.
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<u64> {
        self.runtime.next_timer_deadline()
    }

    /// Returns the current script errors (from page load).
    #[must_use]
    pub fn script_errors(&self) -> &[String] {
        &self.script_errors
    }

    /// Returns the current parse errors.
    #[must_use]
    pub fn parse_errors(&self) -> &[String] {
        &self.parse_errors
    }

    /// Advances the page's virtual clock and repaints if a timer fired.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] if a timer callback throws or the
    /// repaint fails.
    pub fn advance_time(&mut self, delta_ms: u64) -> Result<usize> {
        let fired = self.runtime.advance_time(delta_ms)?;
        if fired > 0 && !self.process_pending_navigation(self.viewport)? {
            self.repaint_with_scroll(self.viewport)?;
        }
        Ok(fired)
    }

    /// Returns the current painted snapshot.
    #[must_use]
    pub const fn page(&self) -> &ScriptedPage {
        &self.page
    }

    fn repaint_page(&mut self, viewport: Size) -> Result<ScriptedPage> {
        let tree = self.runtime.tree();
        let parsed_after = ParsedDocument {
            tree: tree.clone(),
            parse_errors: Vec::new(),
            template_contents: self.template_contents.clone(),
        };
        let (mut stylesheets, mut load_errors) = match &self.loader {
            Some(cell) => {
                crate::loader::collect_stylesheets(&tree, &mut cell.borrow_mut(), viewport)
            }
            None => (
                rustium_html::stylesheets_from_document(&parsed_after),
                Vec::new(),
            ),
        };
        crate::filter_media_rules(&mut stylesheets, viewport);
        let style_tree = rustium_style::recalc_with_context(
            &tree,
            &stylesheets,
            rustium_style::ResolveContext {
                containing_width: viewport.width,
                containing_height: viewport.height,
            },
        );
        let mut image_errors = Vec::new();
        let display_list = match &self.loader {
            Some(cell) => {
                let resolver = crate::loader::LoaderImageResolver::new(cell);
                rustium_layout::layout_with_images(
                    &tree,
                    &style_tree,
                    viewport,
                    &resolver,
                    &mut image_errors,
                )
            }
            None => rustium_layout::layout_with_images(
                &tree,
                &style_tree,
                viewport,
                &(),
                &mut image_errors,
            ),
        };
        load_errors.extend(
            image_errors
                .iter()
                .map(|error| format!("image {}: {}", error.src, error.reason)),
        );
        // Session-lifetime diagnostics, deduplicated: a failed
        // subresource is retried on repaint and must not spam.
        for error in load_errors {
            if !self.load_errors.contains(&error) {
                self.load_errors.push(error);
            }
        }
        let raster = rustium_renderer::Raster::try_paint(&display_list, viewport)?;
        let png = raster.encode_png()?;
        #[allow(clippy::cast_precision_loss)]
        let canvas = Size {
            width: raster.width() as f32,
            height: raster.height() as f32,
        };
        Ok(ScriptedPage {
            display_list,
            png,
            parse_errors: Vec::new(),
            script_errors: Vec::new(),
            canvas,
        })
    }

    /// Recomputes styles/layout/paint from the current DOM without
    /// re-running scripts (ADR-0027).
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] if painting/PNG encoding fails.
    pub fn repaint(&mut self, viewport: Size) -> Result<&ScriptedPage> {
        self.repaint_with_scroll(viewport)?;
        Ok(&self.page)
    }

    fn repaint_with_scroll(&mut self, viewport: Size) -> Result<()> {
        self.page = self.repaint_page(viewport)?;
        for (node, (x, y)) in self.scroll_offsets.clone() {
            self.page.display_list.set_scroll_offset(node, x, y);
        }
        let max_offset = (self.page.display_list.size.height - viewport.height).max(0.0);
        self.doc_scroll_y = self.doc_scroll_y.clamp(0.0, max_offset);
        if self.doc_scroll_y != 0.0 {
            self.page
                .display_list
                .translate_all(0.0, -self.doc_scroll_y);
        }
        Ok(())
    }

    /// Scrolls the document itself by `delta_y` CSS pixels,
    /// clamped to the content height (ADR-0055). Element scroll
    /// containers keep their own offsets and compose with this.
    /// Returns whether anything moved.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] if repainting fails.
    pub fn scroll_document(&mut self, delta_y: f32, viewport: Size) -> Result<bool> {
        let max_offset = (self.page.display_list.size.height - viewport.height).max(0.0);
        let next = (self.doc_scroll_y + delta_y).clamp(0.0, max_offset);
        if (next - self.doc_scroll_y).abs() < f32::EPSILON {
            return Ok(false);
        }
        self.doc_scroll_y = next;
        self.repaint_with_scroll(viewport)?;
        Ok(true)
    }

    /// Current document scroll offset in CSS pixels.
    #[must_use]
    pub fn document_scroll(&self) -> f32 {
        self.doc_scroll_y
    }

    /// Scrolls the innermost scroll container under `(x, y)` by a
    /// wheel/pointer delta and repaints. Returns whether anything moved.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] if repainting fails.
    pub fn scroll_at(
        &mut self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        viewport: Size,
    ) -> Result<bool> {
        let node = self
            .page
            .display_list
            .scroll
            .iter()
            .rev()
            .find(|container| {
                x >= container.client.x
                    && x < container.client.x + container.client.w
                    && y >= container.client.y
                    && y < container.client.y + container.client.h
            })
            .map(|container| container.node);
        let Some(node) = node else {
            // No element container under the point: the wheel
            // scrolls the document itself (ADR-0055).
            return self.scroll_document(delta_y, viewport);
        };
        if !self.page.display_list.scroll_by(node, delta_x, delta_y) {
            return Ok(false);
        }
        let offset = self
            .page
            .display_list
            .scroll
            .iter()
            .find(|container| container.node == node)
            .map_or((0.0, 0.0), |container| container.offset);
        self.scroll_offsets.insert(node, offset);
        self.repaint_with_scroll(viewport)?;
        Ok(true)
    }

    /// Hit-tests `(x, y)` against the painted snapshot and dispatches
    /// a DOM `click` on the resolved node, then repaints. Returns the
    /// hit node, or `None` when the point missed all painted geometry.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] on event/listener failure.
    pub fn click_at(&mut self, x: f32, y: f32, viewport: Size) -> Result<Option<NodeId>> {
        let Some(node) = self.page.display_list.hits.hit(x, y) else {
            return Ok(None);
        };
        self.focus = Some(node);
        // Host clicks run the same activation behavior as scripted
        // `.click()` (checkbox/radio state), then dispatch.
        let allowed = self.runtime.host_click(node)?;
        if allowed {
            let tree = self.state.borrow().tree.clone();
            if is_submit_control(&tree, node)
                && let Some(form) = form_ancestor(&tree, node)
            {
                self.submit_form(form, Some(node), viewport)?;
                return Ok(Some(node));
            }
        }
        if allowed && self.process_pending_navigation(viewport)? {
            return Ok(Some(node));
        }
        self.repaint(viewport)?;
        Ok(Some(node))
    }

    /// Node that keyboard input currently targets (last clicked),
    /// or the document node when nothing is focused / the focused
    /// node left the tree.
    fn focused_target(&self) -> NodeId {
        let tree = self.state.borrow().tree.clone();
        match self.focus {
            Some(node) if tree.element(node).is_some() => node,
            _ => tree.document(),
        }
    }

    /// Whether the focused element accepts text editing
    /// (`<input>` with a text-like type, or `<textarea>`).
    #[must_use]
    pub fn focused_is_editable(&self) -> bool {
        let target = self.focused_target();
        is_editable(&self.state.borrow().tree, target)
    }

    /// Dispatches a key press to the focused element (ADR-0055):
    /// `keydown` first (a prevented event suppresses editing),
    /// then the default edit for editable elements (printable
    /// character append, Backspace, Enter-as-newline in textarea),
    /// then an `input` event if the value changed. Repaints.
    /// Returns whether an event was dispatched.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] on listener or repaint failure.
    pub fn key_at(&mut self, key: &str, viewport: Size) -> Result<bool> {
        let target = self.focused_target();
        let editable = {
            let state = self.state.borrow();
            is_editable(&state.tree, target)
        };
        let allowed = self.runtime.dispatch_key_event(target, key)?;
        if allowed && editable && apply_edit(&mut self.state.borrow_mut().tree, target, key) {
            self.runtime.dispatch_event(target, "input")?;
        }
        // Implicit submission: Enter in a text-like input submits
        // its form (ADR-0056). Textarea Enter already edited above.
        if allowed && key == "Enter" && editable {
            let tree = self.state.borrow().tree.clone();
            let is_textarea = tree
                .element(target)
                .is_some_and(|element| element.local_name == "textarea");
            if !is_textarea && let Some(form) = form_ancestor(&tree, target) {
                self.submit_form(form, None, viewport)?;
                return Ok(true);
            }
        }
        if self.process_pending_navigation(viewport)? {
            return Ok(true);
        }
        self.repaint_with_scroll(viewport)?;
        Ok(true)
    }

    /// Submits `form` (ADR-0056): dispatches `submit` (a prevented
    /// event cancels), collects successful controls, and navigates
    /// (GET query replacement or POST urlencoded body).
    fn submit_form(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
        viewport: Size,
    ) -> Result<()> {
        let allowed = self.runtime.dispatch_event(form, "submit")?;
        if !allowed {
            return Ok(());
        }
        let tree = self.state.borrow().tree.clone();
        let method_post = tree
            .attribute(form, "method")
            .is_some_and(|value| value.eq_ignore_ascii_case("post"));
        let pairs = collect_successful_controls(&tree, form, submitter);
        let encoded = encode_form_pairs(&pairs);
        let action_attr = tree.attribute(form, "action").map(str::to_owned);
        let resolved = match (&self.loader, &action_attr) {
            (Some(cell), Some(action)) => cell.borrow().resolve(action),
            (Some(_) | None, None) => self.url.clone(),
            (None, Some(action)) => rustium_security::Origin::parse(action)
                .ok()
                .map(|_| action.clone()),
        };
        let Some(resolved) = resolved else {
            self.note_load_error(format!(
                "form action {action_attr:?} cannot be resolved for submission"
            ));
            return Ok(());
        };
        if method_post {
            self.navigate(
                &resolved,
                "POST",
                Some(encoded.into_bytes()),
                Some("application/x-www-form-urlencoded"),
                viewport,
            )
        } else {
            let base = resolved
                .split(['?', '#'])
                .next()
                .unwrap_or(&resolved)
                .to_owned();
            let target = if encoded.is_empty() {
                base
            } else {
                format!("{base}?{encoded}")
            };
            self.navigate(&target, "GET", None, None, viewport)
        }
    }

    /// Consumes a queued script/anchor navigation, if any
    /// (ADR-0057). Returns whether navigation happened (the
    /// session was replaced and already painted by `navigate`).
    fn process_pending_navigation(&mut self, viewport: Size) -> Result<bool> {
        // `history.pushState`/`replaceState` (ADR-0065): update the
        // reported URL without navigating.
        if let Some(url) = self.runtime.take_pending_history_push() {
            self.url = Some(url);
        }
        let Some(url) = self.runtime.take_pending_navigation() else {
            return Ok(false);
        };
        self.navigate(&url, "GET", None, None, viewport)?;
        Ok(true)
    }

    /// Replaces this session with the document at `url` fetched
    /// with `method`/`body`, preserving the profile cookie jar.
    fn navigate(
        &mut self,
        url: &str,
        method: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
        viewport: Size,
    ) -> Result<()> {
        let jar = match &self.loader {
            Some(cell) => cell.borrow().jar(),
            None => Arc::new(CookieJar::new(None)),
        };
        // `localStorage` survives same-origin navigations, and
        // `sessionStorage` is cleared by navigation (ADR-0064); the
        // new session is built before the old one is dropped, so the
        // entries are carried over explicitly.
        let previous_origin = self.url.as_deref().and_then(origin_of);
        let carried_local = self.runtime.local_storage_entries();
        let carried_history = self.runtime.history_length();
        match Self::fetch_document_with(url, &jar, method, body, content_type) {
            Ok((final_url, security, html)) => {
                let same_origin = origin_of(&final_url) == previous_origin;
                let carried_local = if same_origin {
                    carried_local
                } else {
                    Vec::new()
                };
                let mut session = Self::build_with_storage(
                    &html,
                    viewport,
                    security,
                    Some((final_url.clone(), jar)),
                    &carried_local,
                    carried_history.saturating_add(1),
                )?;
                session.url = Some(final_url);
                *self = session;
            }
            Err(reason) => {
                *self = Self::error_page(url, &reason, viewport)?;
                self.runtime
                    .set_history_length(carried_history.saturating_add(1));
            }
        }
        Ok(())
    }

    fn note_load_error(&mut self, error: String) {
        if !self.load_errors.contains(&error) {
            self.load_errors.push(error);
        }
    }

    /// Returns the current display list (for the renderer).
    #[must_use]
    pub const fn display_list(&self) -> &DisplayList {
        &self.page.display_list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_dispatches_to_script_listener_and_repaints() {
        let html = "<!DOCTYPE html><html><head><style>\
            button { background-color: rgb(255, 0, 0); }</style></head><body>\
            <button>Go</button><p id=\"status\">idle</p>\
            <script>document.querySelector('button').addEventListener('click', function () { \
                document.getElementById('status').textContent = 'clicked'; \
            });</script></body></html>";
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let mut session = PageSession::new(html, viewport).expect("session");
        let rect = session
            .page
            .display_list
            .hits
            .rects
            .iter()
            .find(|rect| {
                session
                    .state
                    .borrow()
                    .tree
                    .element(rect.node)
                    .is_some_and(|element| element.local_name == "button")
            })
            .copied()
            .expect("button rect");
        let hit = session
            .click_at(rect.x + 1.0, rect.y + 1.0, viewport)
            .expect("click");
        assert!(hit.is_some());
        let texts: Vec<String> = session
            .page
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                rustium_layout::DisplayItem::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|text| text == "clicked"));
    }

    #[test]
    fn wheel_scroll_persists_across_repaint() {
        let html = "<!DOCTYPE html><html><head><style>\
            .box { position: relative; width: 80px; height: 30px; overflow: auto; } \
            .child { width: 60px; height: 100px; background-color: red; }\
            </style></head><body><div class=\"box\"><div class=\"child\">x</div></div></body></html>";
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let mut session = PageSession::new(html, viewport).expect("session");
        let client = session.page.display_list.scroll[0].client;
        assert!(
            session
                .scroll_at(client.x + 4.0, client.y + 4.0, 0.0, 40.0, viewport)
                .expect("scroll")
        );
        let offset = session.page.display_list.scroll[0].offset.1;
        assert!(offset > 0.0);
        session.repaint(viewport).expect("repaint");
        assert_eq!(session.page.display_list.scroll[0].offset.1, offset);
    }

    fn page_texts(session: &PageSession) -> Vec<String> {
        session
            .page
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                rustium_layout::DisplayItem::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn html_session_has_no_url() {
        let session = PageSession::new(
            "<p>hi</p>",
            Size {
                width: 200.0,
                height: 100.0,
            },
        )
        .expect("session");
        assert_eq!(session.url(), None);
    }

    #[test]
    fn load_url_invalid_url_renders_error_page() {
        for url in ["ftp://example.com/file", "not a url"] {
            let session = PageSession::load_url(
                url,
                Size {
                    width: 300.0,
                    height: 200.0,
                },
            )
            .expect("session");
            assert_eq!(session.url(), Some(url));
            assert!(
                page_texts(&session)
                    .iter()
                    .any(|t| t.contains("Failed to load")),
                "error page for {url}: {:?}",
                page_texts(&session)
            );
            assert_eq!(session.script_errors(), Vec::<String>::new());
        }
    }

    fn find_input(session: &PageSession) -> NodeId {
        let tree = session.state.borrow().tree.clone();
        tree.descendants(tree.document())
            .find(|&node| {
                tree.element(node)
                    .is_some_and(|element| element.local_name == "input")
            })
            .expect("input exists")
    }

    fn focus_input(session: &mut PageSession, viewport: Size) {
        let input = find_input(session);
        let rect = session
            .page
            .display_list
            .hits
            .rects
            .iter()
            .find(|rect| rect.node == input)
            .copied()
            .expect("input hit rect");
        session
            .click_at(rect.x + 1.0, rect.y + 1.0, viewport)
            .expect("click");
    }

    fn input_value(session: &PageSession, input: NodeId) -> String {
        session
            .state
            .borrow()
            .tree
            .attribute(input, "value")
            .unwrap_or_default()
            .to_owned()
    }

    #[test]
    fn document_scroll_shifts_and_clamps() {
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let html = "<!DOCTYPE html><html><body>\
            <div style=\"height: 400px; background-color: #ff0000;\">top</div>\
            </body></html>";
        let mut session = PageSession::new(html, viewport).expect("session");
        let text_y = |s: &PageSession| {
            s.page
                .display_list
                .items
                .iter()
                .find_map(|item| match item {
                    rustium_layout::DisplayItem::Text { y, .. } => Some(*y),
                    _ => None,
                })
                .expect("text item")
        };
        let initial_y = text_y(&session);
        let max_offset = session.page.display_list.size.height - viewport.height;
        assert!(max_offset > 120.0, "fixture must overflow the viewport");
        assert!(session.scroll_document(120.0, viewport).expect("scroll"));
        assert_eq!(session.document_scroll(), 120.0);
        assert!((text_y(&session) - (initial_y - 120.0)).abs() < 0.001);
        // Clamps at content height - viewport height.
        assert!(session.scroll_document(1000.0, viewport).expect("scroll"));
        assert_eq!(session.document_scroll(), max_offset);
        assert!(!session.scroll_document(10.0, viewport).expect("scroll"));
    }

    #[test]
    fn key_at_edits_input_value() {
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let html = "<!DOCTYPE html><html><body>\
            <input id=\"f\" value=\"hi\" \
            style=\"width: 100px; height: 20px; background-color: #ff0000;\">\
            </body></html>";
        let mut session = PageSession::new(html, viewport).expect("session");
        let input = find_input(&session);
        focus_input(&mut session, viewport);
        assert!(session.focused_is_editable());
        session.key_at("!", viewport).expect("key");
        assert_eq!(input_value(&session, input), "hi!");
        session.key_at("Backspace", viewport).expect("key");
        assert_eq!(input_value(&session, input), "hi");
    }

    #[test]
    fn keydown_prevent_default_blocks_editing() {
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let html = "<!DOCTYPE html><html><body>\
            <input id=\"f\" value=\"hi\" \
            style=\"width: 100px; height: 20px; background-color: #ff0000;\">\
            <script>document.getElementById('f').addEventListener('keydown', \
            function (e) { e.preventDefault(); });</script></body></html>";
        let mut session = PageSession::new(html, viewport).expect("session");
        let input = find_input(&session);
        focus_input(&mut session, viewport);
        session.key_at("x", viewport).expect("key");
        assert_eq!(input_value(&session, input), "hi");
    }

    #[test]
    fn host_click_toggles_checkbox() {
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        let html = "<!DOCTYPE html><html><body>\
            <input id=\"c\" type=\"checkbox\" \
            style=\"width: 20px; height: 20px; background-color: #ff0000;\">\
            </body></html>";
        let mut session = PageSession::new(html, viewport).expect("session");
        let input = find_input(&session);
        let rect = session
            .page
            .display_list
            .hits
            .rects
            .iter()
            .find(|rect| rect.node == input)
            .copied()
            .expect("checkbox hit rect");
        session
            .click_at(rect.x + 1.0, rect.y + 1.0, viewport)
            .expect("click");
        let checked = session
            .state
            .borrow()
            .tree
            .attribute(input, "checked")
            .is_some();
        assert!(checked, "host click must toggle like scripted .click()");
    }

    #[test]
    fn enter_in_form_input_navigates_with_encoded_query() {
        let viewport = Size {
            width: 300.0,
            height: 200.0,
        };
        // Port 1 refuses, so the submission lands on the error page;
        // the recorded URL proves collection + encoding + navigation.
        let html = "<!DOCTYPE html><html><body>\
            <form action=\"http://127.0.0.1:1/search\" method=\"get\">\
            <input id=\"q\" name=\"q\" value=\"rust lang&amp;co\" \
            style=\"width: 200px; height: 20px; background-color: #ff0000;\">\
            </form></body></html>";
        let mut session = PageSession::new(html, viewport).expect("session");
        focus_input(&mut session, viewport);
        session.key_at("Enter", viewport).expect("enter");
        let url = session.url().expect("navigated url");
        assert!(
            url.starts_with("http://127.0.0.1:1/search?q=rust+lang%26co"),
            "encoded form URL: {url}"
        );
    }

    #[test]
    fn load_url_connection_refused_renders_error_page() {
        // Port 1 on loopback refuses immediately; no server is run.
        let url = "http://127.0.0.1:1/";
        let session = PageSession::load_url(
            url,
            Size {
                width: 300.0,
                height: 200.0,
            },
        )
        .expect("session");
        assert_eq!(session.url(), Some(url));
        assert!(
            page_texts(&session)
                .iter()
                .any(|t| t.contains("Failed to load")),
            "{:?}",
            page_texts(&session)
        );
    }
}
