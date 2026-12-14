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
            .field("script_errors", &self.script_errors.len())
            .finish_non_exhaustive()
    }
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
}
