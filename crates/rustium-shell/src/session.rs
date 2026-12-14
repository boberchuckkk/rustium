//! Persistent page session for application consumers (ADR-0027).
//!
//! One `PageSession` owns one `ScriptRuntime` for the lifetime of the
//! page. Scripts run once; input events dispatch through the live DOM
//! and repaint without re-running them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rustium_core::Result;
use rustium_dom::NodeId;
use rustium_html::ParsedDocument;
use rustium_layout::{DisplayList, Size};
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
    page: ScriptedPage,
    viewport: Size,
    scroll_offsets: HashMap<NodeId, (f32, f32)>,
}

impl std::fmt::Debug for PageSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageSession")
            .field("url", &self.url)
            .field("script_errors", &self.script_errors.len())
            .finish_non_exhaustive()
    }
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
        let parsed = rustium_html::parse_document(html)?;
        let security = security.with_meta_csp(&document_csp(&parsed.tree));
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::with_policy(Rc::clone(&state), security.dom_policy())?;
        let mut script_errors = Vec::new();
        for source in inline_scripts(&parsed.tree)? {
            if let Err(error) = runtime.execute(&source) {
                script_errors.push(error.to_string());
            }
        }
        let document = state.borrow().tree.document();
        let _ = runtime.dispatch_event(document, "load")?;
        let template_contents = parsed.template_contents.clone();
        let page = Self::repaint_page(&runtime, &template_contents, viewport)?;
        Ok(Self {
            url: None,
            state,
            runtime,
            template_contents,
            script_errors,
            parse_errors: parsed.parse_errors,
            page,
            viewport,
            scroll_offsets: HashMap::new(),
        })
    }

    /// Loads `url` over HTTP(S) and builds a live session for the
    /// fetched document (ADR-0053, P7-0 navigation glue).
    ///
    /// Redirects are followed (`RedirectPolicy::default()`, five
    /// hops, per-hop policy checks). The session's security context
    /// uses the **final** URL's origin and intersects the response
    /// `Content-Security-Policy` headers with the document's meta
    /// policy. Any HTTP status renders its body; the body decodes
    /// as UTF-8 lossy (charset handling is future work).
    ///
    /// Fetch failures (invalid URL, policy denial, transport or
    /// redirect errors) do not fail this call: they produce a
    /// session over a local error page naming the URL and reason,
    /// with `url()` still reporting the requested URL.
    ///
    /// # Errors
    /// Returns [`rustium_core::Error`] only for infrastructure
    /// failures inside session construction — currently a document
    /// whose inline-script collection hard-fails (external
    /// `<script src>` until subresource loading lands), or a paint
    /// failure.
    pub fn load_url(url: &str, viewport: Size) -> Result<Self> {
        match Self::fetch_document(url) {
            Ok((final_url, security, html)) => {
                let mut session = Self::new_with_security(&html, viewport, security)?;
                session.url = Some(final_url);
                Ok(session)
            }
            Err(reason) => Self::error_page(url, &reason, viewport),
        }
    }

    /// Fetches and security-wraps one document. The error string is
    /// the human-readable reason shown on the error page.
    fn fetch_document(
        url: &str,
    ) -> std::result::Result<(String, DocumentSecurity, String), String> {
        let origin = rustium_security::Origin::parse(url).map_err(|error| error.to_string())?;
        // Navigation fetch: the top-level document and its redirects
        // (including cross-origin http→https upgrades) must load, so
        // third-party blocking is off here; per-resource PEPs are
        // applied by later milestones (ADR-0053 decision 2).
        let policy = rustium_security::FetchPolicy::new(Some(origin.clone()), false);
        let fetcher = rustium_network::Fetcher::new(policy).map_err(|error| error.to_string())?;
        let response = fetcher
            .fetch_with_redirects(
                &rustium_network::Request::get(url),
                rustium_network::RedirectPolicy::default(),
            )
            .map_err(|error| error.to_string())?;
        let final_origin = rustium_security::Origin::parse(&response.url).unwrap_or(origin);
        let security = DocumentSecurity::local_file()
            .with_origin(final_origin)
            .with_response_headers(&response.headers);
        let html = String::from_utf8_lossy(&response.body).into_owned();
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
        let mut session = Self::new_with_security(&html, viewport, security)?;
        session.url = Some(url.to_owned());
        Ok(session)
    }

    /// The final URL this session loaded (`None` for documents built
    /// from an HTML string). Error-page sessions report the
    /// requested URL.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// Returns the underlying DOM state (for diagnostics/tests).
    #[must_use]
    pub const fn state(&self) -> &Rc<RefCell<DomState>> {
        &self.state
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
        if fired > 0 {
            self.repaint_with_scroll(self.viewport)?;
        }
        Ok(fired)
    }

    /// Returns the current painted snapshot.
    #[must_use]
    pub const fn page(&self) -> &ScriptedPage {
        &self.page
    }

    fn repaint_page(
        runtime: &ScriptRuntime,
        template_contents: &std::collections::HashMap<rustium_dom::NodeId, rustium_dom::NodeId>,
        viewport: Size,
    ) -> Result<ScriptedPage> {
        let tree = runtime.tree();
        let parsed_after = ParsedDocument {
            tree: tree.clone(),
            parse_errors: Vec::new(),
            template_contents: template_contents.clone(),
        };
        let stylesheets = rustium_html::stylesheets_from_document(&parsed_after);
        let style_tree = rustium_style::recalc_with_context(
            &tree,
            &stylesheets,
            rustium_style::ResolveContext {
                containing_width: viewport.width,
                containing_height: viewport.height,
            },
        );
        let display_list = rustium_layout::layout(&tree, &style_tree, viewport);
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
        self.page = Self::repaint_page(&self.runtime, &self.template_contents, viewport)?;
        for (node, (x, y)) in self.scroll_offsets.clone() {
            self.page.display_list.set_scroll_offset(node, x, y);
        }
        Ok(())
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
            return Ok(false);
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
        self.runtime.dispatch_event(node, "click")?;
        self.repaint(viewport)?;
        Ok(Some(node))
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
