//! `rustium-webapi` — the browser-facing Web API surface exposed to
//! scripts (Phase 6, ADR-0012).
//!
//! This crate implements a deliberately small, spec-shaped subset:
//! `window.document`, `document.getElementById`/`createElement`,
//! element attributes and `textContent`, `appendChild`, and
//! `addEventListener` with dispatch through the DOM's existing
//! capture/bubble registry. All script-visible state lives in
//! [`DomState`] and is reached through `rustium-js`'s safe host bridge;
//! no engine crate sees a JS engine type.
//!
//! Documented limitations (fail loudly where a script asks for more):
//! no `innerHTML`, no CSSOM, no timers/network, no `removeChild`, script
//! listeners are bubble-phase only, event objects passed to listeners
//! carry the type name as a string (no `Event` object surface).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use rustium_core::{Error, Result};
use rustium_dom::{Event, EventRegistry, NodeId, NodeKind, Tree};
use rustium_js::{HostBridge, HostHandle, JsError, JsRuntime, Value};
use rustium_security::{CspDirective, CspPolicy, FetchDecision, FetchPolicy, Origin};

/// Version of the `rustium-webapi` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A queued JS callback from a DOM event dispatch. Rust listeners push
/// these during `EventRegistry::dispatch`; the runtime drains them after
/// dispatch returns, avoiding re-entrant borrows of the registry.
#[derive(Debug, Clone)]
struct PendingCall {
    key: String,
    type_name: String,
}

struct PendingClick {
    target: NodeId,
    type_name: String,
}

/// Script-visible DOM state: the tree, its event registry and the
/// mapping between opaque host-object ids and arena nodes.
pub struct DomState {
    /// The document tree scripts manipulate.
    pub tree: Tree,
    /// DOM event listeners (Rust closures queuing JS callbacks).
    pub events: EventRegistry,
    handles: Vec<NodeId>,
    by_node: HashMap<NodeId, u64>,
}

impl fmt::Debug for DomState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DomState")
            .field("tree", &self.tree)
            .field("handles", &self.handles.len())
            .finish_non_exhaustive()
    }
}

impl DomState {
    /// Wraps an existing tree (e.g. one produced by the HTML parser).
    #[must_use]
    pub fn new(tree: Tree) -> Self {
        // Handle 0 is reserved for the document/global object; element
        // handles start at 1 so `Value::HostObject { id: 0 }` cannot be
        // confused with the document.
        let document = tree.document();
        Self {
            tree,
            events: EventRegistry::default(),
            handles: vec![document],
            by_node: HashMap::from([(document, 0)]),
        }
    }

    /// Returns the opaque host id for `node`, allocating one on first use.
    pub fn handle_of(&mut self, node: NodeId) -> u64 {
        if let Some(&id) = self.by_node.get(&node) {
            return id;
        }
        let id = self.handles.len() as u64;
        self.handles.push(node);
        self.by_node.insert(node, id);
        id
    }

    /// Resolves an opaque host id back to an arena node.
    #[must_use]
    pub fn node_of(&self, id: u64) -> Option<NodeId> {
        usize::try_from(id)
            .ok()
            .and_then(|index| self.handles.get(index).copied())
    }

    /// Finds the first element with the given `id` attribute.
    #[must_use]
    pub fn element_by_id(&self, wanted: &str) -> Option<NodeId> {
        self.tree
            .descendants(self.tree.document())
            .find(|&node| self.tree.attribute(node, "id") == Some(wanted))
    }
}

/// The bridge implementing script-visible DOM methods.
struct DomBridge {
    state: Rc<RefCell<DomState>>,
    pending: Rc<RefCell<Vec<PendingCall>>>,
    /// Clicks queued by host objects during script execution.
    clicks: Rc<RefCell<Vec<PendingClick>>>,
    next_key: Cell<u64>,
    handle: HostHandle,
    policy: DomPolicy,
}

fn set_attribute(state: &Rc<RefCell<DomState>>, node: NodeId, name: &str, value: &str) {
    let mut state = state.borrow_mut();
    if let Some(element) = state.tree.element_mut(node) {
        if let Some(attribute) = element.attributes.iter_mut().find(|a| a.name == name) {
            attribute.value.clear();
            attribute.value.push_str(value);
        } else {
            element.attributes.push(rustium_dom::Attribute {
                prefix: None,
                name: name.to_owned(),
                value: value.to_owned(),
            });
        }
    }
}

fn remove_attribute(state: &Rc<RefCell<DomState>>, node: NodeId, name: &str) {
    let mut state = state.borrow_mut();
    if let Some(element) = state.tree.element_mut(node) {
        element
            .attributes
            .retain(|attribute| attribute.name != name);
    }
}

fn arg_str(args: &[Value], index: usize, name: &str) -> Result<String> {
    args.get(index)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Error::Js(format!("{name} requires a string argument")))
}

impl DomBridge {
    fn register_listener(&self, target: NodeId, type_name: &str) -> Value {
        let key = format!(
            "listener:{:?}:{}:{}",
            target,
            type_name,
            self.next_key.get()
        );
        self.next_key.set(self.next_key.get() + 1);
        let pending = Rc::clone(&self.pending);
        let queued_key = key.clone();
        let queued_type = type_name.to_owned();
        self.state.borrow_mut().events.add_listener(
            target,
            type_name,
            false,
            Box::new(move |event: &mut Event| {
                let _ = event;
                pending.borrow_mut().push(PendingCall {
                    key: queued_key.clone(),
                    type_name: queued_type.clone(),
                });
            }),
        );
        Value::String(key)
    }

    /// The script-visible method table. Kept in one place so the
    /// supported surface is reviewable at a glance.
    #[allow(clippy::too_many_lines)]
    fn call_impl(&self, target: u64, method: &str, args: &[Value]) -> Result<Value> {
        // Document (global object, target 0).
        if target == 0 {
            match method {
                "getElementById" => {
                    let id = arg_str(args, 0, "getElementById")?;
                    let node = self.state.borrow().element_by_id(&id);
                    return Ok(match node {
                        Some(node) => {
                            let id = self.state.borrow_mut().handle_of(node);
                            Value::HostObject {
                                handle: self.handle,
                                id,
                            }
                        }
                        None => Value::Null,
                    });
                }
                "querySelector" => {
                    let text = arg_str(args, 0, "querySelector")?;
                    let selector = rustium_css::parse_selector(&text);
                    let found = selector.and_then(|selector| {
                        let state = self.state.borrow();
                        let document = state.tree.document();
                        state.tree.descendants(document).skip(1).find(|&node| {
                            state.tree.is_element(node)
                                && rustium_style::selector_matches(&state.tree, node, &selector)
                        })
                    });
                    return Ok(match found {
                        Some(node) => {
                            let id = self.state.borrow_mut().handle_of(node);
                            Value::HostObject {
                                handle: self.handle,
                                id,
                            }
                        }
                        None => Value::Null,
                    });
                }
                "querySelectorAll" => {
                    let text = arg_str(args, 0, "querySelectorAll")?;
                    let found: Vec<Value> = rustium_css::parse_selector(&text)
                        .map(|selector| {
                            let mut matches = Vec::new();
                            let state = self.state.borrow();
                            let document = state.tree.document();
                            for node in state.tree.descendants(document).skip(1) {
                                if state.tree.is_element(node)
                                    && rustium_style::selector_matches(&state.tree, node, &selector)
                                {
                                    matches.push(node);
                                }
                            }
                            // assign host ids (need &mut)
                            drop(state);
                            let mut state = self.state.borrow_mut();
                            matches
                                .into_iter()
                                .map(|node| {
                                    let id = state.handle_of(node);
                                    Value::HostObject {
                                        handle: self.handle,
                                        id,
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    return Ok(Value::Array(found));
                }
                "createElement" => {
                    let tag = arg_str(args, 0, "createElement")?;
                    let node = self
                        .state
                        .borrow_mut()
                        .tree
                        .create_element(&tag, Vec::new());
                    let id = self.state.borrow_mut().handle_of(node);
                    return Ok(Value::HostObject {
                        handle: self.handle,
                        id,
                    });
                }
                "body" => {
                    let body = {
                        let state = self.state.borrow();
                        let document = state.tree.document();
                        state.tree.descendants(document).find(|&node| {
                            state
                                .tree
                                .element(node)
                                .is_some_and(|element| element.local_name == "body")
                        })
                    };
                    return Ok(match body {
                        Some(node) => {
                            let id = self.state.borrow_mut().handle_of(node);
                            Value::HostObject {
                                handle: self.handle,
                                id,
                            }
                        }
                        None => Value::Null,
                    });
                }
                "title" => {
                    let title = {
                        let state = self.state.borrow();
                        let document = state.tree.document();
                        state.tree.descendants(document).find(|&node| {
                            state
                                .tree
                                .element(node)
                                .is_some_and(|element| element.local_name == "title")
                        })
                    };
                    return Ok(match title {
                        Some(node) => Value::String(self.collect_text(node)),
                        None => Value::String(String::new()),
                    });
                }
                "setTitle" => {
                    let value = arg_str(args, 0, "title")?;
                    let mut state = self.state.borrow_mut();
                    let document = state.tree.document();
                    let title = state.tree.descendants(document).find(|&node| {
                        state
                            .tree
                            .element(node)
                            .is_some_and(|element| element.local_name == "title")
                    });
                    if let Some(node) = title {
                        state.tree.set_text_content(node, value);
                    } else {
                        let head = state.tree.descendants(document).find(|&node| {
                            state
                                .tree
                                .element(node)
                                .is_some_and(|element| element.local_name == "head")
                        });
                        let head = head.unwrap_or(document);
                        let title_node = state.tree.create_element("title", Vec::new());
                        state.tree.append(head, title_node);
                        state.tree.set_text_content(title_node, value);
                    }
                    return Ok(Value::Undefined);
                }
                "addEventListener" => {
                    let type_name = arg_str(args, 1, "addEventListener")?;
                    let document = self.state.borrow().tree.document();
                    return Ok(self.register_listener(document, &type_name));
                }
                _ => return Err(Error::Js(format!("document.{method} is not implemented"))),
            }
        }

        // Element methods/properties (target is an opaque node id).
        let Some(node) = self.state.borrow().node_of(target) else {
            return Err(Error::Js("stale DOM node handle".to_owned()));
        };
        match method {
            "setValue" => {
                let value = arg_str(args, 0, "value")?;
                let mut state = self.state.borrow_mut();
                if let Some(element) = state.tree.element_mut(node) {
                    if let Some(attribute) =
                        element.attributes.iter_mut().find(|a| a.name == "value")
                    {
                        attribute.value = value;
                    } else {
                        element.attributes.push(rustium_dom::Attribute {
                            prefix: None,
                            name: "value".to_owned(),
                            value,
                        });
                    }
                }
                Ok(Value::Undefined)
            }
            "getAttribute" => {
                let name = arg_str(args, 0, "getAttribute")?;
                Ok(self
                    .state
                    .borrow()
                    .tree
                    .attribute(node, &name)
                    .map_or(Value::Null, |value| Value::String(value.to_owned())))
            }
            "setAttribute" => {
                let name = arg_str(args, 0, "setAttribute")?;
                let value = arg_str(args, 1, "setAttribute")?;
                // DOM boundary PEP: URL-bearing attributes cannot
                // smuggle a forbidden origin past CSP/site policy.
                if (name == "src" || name == "href") && !self.policy.allows_url(&value) {
                    return Err(Error::Js(format!(
                        "setAttribute({name}) blocked by document policy"
                    )));
                }
                let mut state = self.state.borrow_mut();
                if let Some(element) = state.tree.element_mut(node) {
                    if let Some(attribute) = element.attributes.iter_mut().find(|a| a.name == name)
                    {
                        attribute.value = value;
                    } else {
                        element.attributes.push(rustium_dom::Attribute {
                            prefix: None,
                            name,
                            value,
                        });
                    }
                }
                Ok(Value::Undefined)
            }
            "appendChild" => {
                let child = args
                    .first()
                    .and_then(Value::as_host_id)
                    .ok_or_else(|| Error::Js("appendChild needs a DOM node".to_owned()))?;
                let child = self
                    .state
                    .borrow()
                    .node_of(child)
                    .ok_or_else(|| Error::Js("stale child node handle".to_owned()))?;
                if !self.state.borrow().tree.can_append(node, child) {
                    return Err(Error::Js("appendChild would create a DOM cycle".to_owned()));
                }
                self.state.borrow_mut().tree.append(node, child);
                Ok(args.first().cloned().unwrap_or(Value::Undefined))
            }
            "addEventListener" => {
                let type_name = arg_str(args, 1, "addEventListener")?;
                Ok(self.register_listener(node, &type_name))
            }
            "click" => {
                // Native control state changes happen before the event
                // so listeners observe the new state (ADR-0030).
                let control = self
                    .state
                    .borrow()
                    .tree
                    .attribute(node, "type")
                    .map(str::to_ascii_lowercase);
                match control.as_deref() {
                    Some("checkbox") => {
                        if self
                            .state
                            .borrow()
                            .tree
                            .attribute(node, "checked")
                            .is_some()
                        {
                            remove_attribute(&self.state, node, "checked");
                        } else {
                            set_attribute(&self.state, node, "checked", "");
                        }
                    }
                    Some("radio") => {
                        let group = self
                            .state
                            .borrow()
                            .tree
                            .attribute(node, "name")
                            .map(str::to_owned);
                        let mut others = Vec::new();
                        {
                            let state = self.state.borrow();
                            let document = state.tree.document();
                            for other in state.tree.descendants(document) {
                                if other == node || !state.tree.is_element(other) {
                                    continue;
                                }
                                let is_radio = state
                                    .tree
                                    .attribute(other, "type")
                                    .is_some_and(|value| value.eq_ignore_ascii_case("radio"));
                                let same_group = group.as_deref().is_some_and(|name| {
                                    state.tree.attribute(other, "name") == Some(name)
                                });
                                if is_radio && same_group {
                                    others.push(other);
                                }
                            }
                        }
                        for other in others {
                            remove_attribute(&self.state, other, "checked");
                        }
                        set_attribute(&self.state, node, "checked", "");
                    }
                    _ => {}
                }
                // Scripted clicks queue an event; the runtime drains
                // them after the script finishes (ADR-0023).
                self.clicks.borrow_mut().push(PendingClick {
                    target: node,
                    type_name: "click".to_owned(),
                });
                Ok(Value::Undefined)
            }
            "checked" => Ok(Value::Bool(
                self.state
                    .borrow()
                    .tree
                    .attribute(node, "checked")
                    .is_some(),
            )),
            "setChecked" => {
                let value = match args.first() {
                    Some(Value::Bool(value)) => *value,
                    Some(Value::Number(value)) => *value != 0.0,
                    _ => false,
                };
                if value {
                    set_attribute(&self.state, node, "checked", "");
                } else {
                    remove_attribute(&self.state, node, "checked");
                }
                Ok(Value::Undefined)
            }
            "value" => Ok(self
                .state
                .borrow()
                .tree
                .attribute(node, "value")
                .map_or(Value::Null, |value| Value::String(value.to_owned()))),
            "textContent" => {
                let text = self.collect_text(node);
                Ok(Value::String(text))
            }
            "setTextContent" => {
                let text = arg_str(args, 0, "textContent")?;
                self.state.borrow_mut().tree.set_text_content(node, text);
                Ok(Value::Undefined)
            }
            "id" => Ok(self
                .state
                .borrow()
                .tree
                .attribute(node, "id")
                .map_or(Value::Null, |value| Value::String(value.to_owned()))),
            "setId" => {
                let id = arg_str(args, 0, "id")?;
                let mut state = self.state.borrow_mut();
                if let Some(element) = state.tree.element_mut(node) {
                    if let Some(attribute) = element.attributes.iter_mut().find(|a| a.name == "id")
                    {
                        attribute.value = id;
                    } else {
                        element.attributes.push(rustium_dom::Attribute {
                            prefix: None,
                            name: "id".to_owned(),
                            value: id,
                        });
                    }
                }
                Ok(Value::Undefined)
            }
            "tagName" => Ok(self
                .state
                .borrow()
                .tree
                .element(node)
                .map_or(Value::Null, |element| {
                    Value::String(element.local_name.to_uppercase())
                })),
            "setTagName" => Err(Error::Js("tagName is read-only".to_owned())),
            "className" => Ok(self
                .state
                .borrow()
                .tree
                .attribute(node, "class")
                .map_or(Value::Null, |value| Value::String(value.to_owned()))),
            "setClassName" => {
                let class = arg_str(args, 0, "className")?;
                let mut state = self.state.borrow_mut();
                if let Some(element) = state.tree.element_mut(node) {
                    if let Some(attribute) =
                        element.attributes.iter_mut().find(|a| a.name == "class")
                    {
                        attribute.value = class;
                    } else {
                        element.attributes.push(rustium_dom::Attribute {
                            prefix: None,
                            name: "class".to_owned(),
                            value: class,
                        });
                    }
                }
                Ok(Value::Undefined)
            }
            _ => Err(Error::Js(format!("element.{method} is not implemented"))),
        }
    }

    fn collect_text(&self, node: NodeId) -> String {
        let state = self.state.borrow();
        let mut text = String::new();
        for descendant in state.tree.descendants(node) {
            if let NodeKind::Text(value) = state.tree.kind(descendant) {
                text.push_str(value);
            }
        }
        text
    }
}

impl HostBridge for DomBridge {
    fn call(
        &self,
        target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        self.call_impl(target, method, args)
            .map_err(|err| match err {
                Error::Js(message) => JsError::new(message),
                other => JsError::new(other.to_string()),
            })
    }
}

/// The policy enforced at the DOM/script boundary.
#[derive(Debug, Clone)]
pub struct DomPolicy {
    /// The document's origin (used for `'self'` comparisons).
    pub document: Origin,
    /// CSP directives parsed from the document.
    pub csp: CspPolicy,
    /// Whether third-party origins are blocked.
    pub block_third_party: bool,
}

impl DomPolicy {
    /// Checks a URL-bearing attribute value before it is written into
    /// the DOM. Both CSP and the site-isolation rule are consulted;
    /// relative URLs (no own origin) are allowed.
    fn allows_url(&self, value: &str) -> bool {
        let Ok(target) = Origin::parse(value) else {
            return true;
        };
        if !self
            .csp
            .allows(CspDirective::Connect, &self.document, Some(&target))
        {
            return false;
        }
        if self.block_third_party
            && !matches!(
                FetchPolicy::new(Some(self.document.clone()), true).check(&target),
                FetchDecision::Allow
            )
        {
            return false;
        }
        true
    }
}

/// A script runtime bound to a DOM tree with a document policy.
pub struct ScriptRuntime {
    runtime: JsRuntime,
    state: Rc<RefCell<DomState>>,
    /// Strong reference to the bridge: `HostHandle` stores only a
    /// `Weak`, so this field is what keeps the bridge alive.
    #[allow(dead_code)]
    bridge: Rc<RefCell<DomBridge>>,
    handle: HostHandle,
    pending: Rc<RefCell<Vec<PendingCall>>>,
    clicks: Rc<RefCell<Vec<PendingClick>>>,
}

impl fmt::Debug for ScriptRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ScriptRuntime")
    }
}

/// The host-object surface registered for the document bridge.
const DOCUMENT_METHODS: &[&str] = &[
    "getElementById",
    "querySelector",
    "querySelectorAll",
    "createElement",
    "body",
    "addEventListener",
];
const DOCUMENT_PROPERTIES: &[&str] = &["title"];
const ELEMENT_METHODS: &[&str] = &[
    "getAttribute",
    "setAttribute",
    "appendChild",
    "addEventListener",
    "click",
    "setValue",
];
const ELEMENT_PROPERTIES: &[&str] = &[
    "textContent",
    "id",
    "tagName",
    "className",
    "value",
    "checked",
];

impl ScriptRuntime {
    /// Creates a runtime with `document`, `window.document` and the
    /// script-visible element surface bound to `state`.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if the host bridge cannot be registered.
    /// Creates a runtime with a permissive diagnostic policy (no CSP,
    /// no site restriction). Library callers that need enforcement must
    /// use [`Self::with_policy`].
    ///
    /// # Errors
    /// Returns [`Error::Js`] if the host bridge cannot be registered.
    ///
    /// # Panics
    /// Panics only if the hard-coded diagnostic origin is invalid (it
    /// is a static literal and cannot be).
    pub fn new(state: Rc<RefCell<DomState>>) -> Result<Self> {
        let document = Origin::parse("http://localhost").expect("valid diagnostic origin");
        Self::with_policy(
            state,
            DomPolicy {
                document,
                csp: CspPolicy::default(),
                block_third_party: false,
            },
        )
    }

    /// Creates a runtime whose DOM/script/fetch boundaries enforce
    /// `policy`.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if the host bridge cannot be registered.
    pub fn with_policy(state: Rc<RefCell<DomState>>, policy: DomPolicy) -> Result<Self> {
        let pending = Rc::new(RefCell::new(Vec::new()));
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let handle = HostHandle::reserve();
        let bridge = Rc::new(RefCell::new(DomBridge {
            state: Rc::clone(&state),
            pending: Rc::clone(&pending),
            clicks: Rc::clone(&clicks),
            next_key: Cell::new(0),
            handle,
            policy,
        }));
        let bridge_dyn: Rc<RefCell<dyn HostBridge>> = bridge.clone();
        handle.register_at(&bridge_dyn);
        let mut runtime = JsRuntime::new();
        runtime.define_host_object("document", handle, DOCUMENT_METHODS, DOCUMENT_PROPERTIES);
        runtime.define_host_object(
            "__rustiumElement",
            handle,
            ELEMENT_METHODS,
            ELEMENT_PROPERTIES,
        );
        runtime.define_event_registrar(handle);
        runtime.define_window("window");
        Ok(Self {
            runtime,
            state,
            bridge,
            handle,
            pending,
            clicks,
        })
    }

    /// Returns the underlying DOM state.
    #[must_use]
    pub const fn state(&self) -> &Rc<RefCell<DomState>> {
        &self.state
    }

    /// Executes a script, pumping queued microtasks afterwards.
    ///
    /// # Errors
    /// Returns [`Error::Js`] on a script exception; the message is kept
    /// verbatim (no silent swallowing).
    pub fn execute(&mut self, source: &str) -> Result<()> {
        // Script boundary PEP: inline code is evaluated only if the
        // document CSP allows it (fail closed on unknown expressions).
        let policy = self.bridge.borrow().policy.clone();
        if !policy.csp.allows_inline_script(&policy.document) {
            return Err(Error::Js("blocked by CSP: inline script".to_owned()));
        }
        self.runtime.eval(source).map_err(js_to_error)?;
        // Drain scripted clicks through the real DOM registry (ADR-0023).
        let mut budget = 32;
        while budget > 0 {
            let click = self.clicks.borrow_mut().pop();
            let Some(click) = click else { break };
            budget -= 1;
            self.dispatch_event(click.target, &click.type_name)?;
        }
        if budget == 0 && !self.clicks.borrow().is_empty() {
            self.clicks.borrow_mut().clear();
            return Err(Error::Js("scripted click limit (32) exceeded".to_owned()));
        }
        self.runtime.run_jobs().map_err(js_to_error)?;
        Ok(())
    }

    /// Dispatches a DOM event on `target` through the existing
    /// capture/bubble registry, then invokes any queued JS listeners.
    ///
    /// Returns whether the default action is still allowed.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if a JS listener throws.
    pub fn dispatch_event(&mut self, target: NodeId, type_name: &str) -> Result<bool> {
        let this_value = {
            let id = self.state.borrow_mut().handle_of(target);
            Value::HostObject {
                handle: self.handle,
                id,
            }
        };
        let mut event = Event::new(type_name);
        let allowed = {
            let mut state = self.state.borrow_mut();
            let tree = state.tree.clone();
            state.events.dispatch(&tree, target, &mut event)
        };
        let calls = std::mem::take(&mut *self.pending.borrow_mut());
        for call in calls {
            self.runtime
                .call_object_method_with_this(
                    "__rustiumEvents",
                    &call.key,
                    &this_value,
                    &[Value::String(call.type_name)],
                )
                .map_err(js_to_error)?;
        }
        self.runtime.run_jobs().map_err(js_to_error)?;
        Ok(allowed)
    }

    /// Returns the tree after script execution (for the shell pipeline).
    #[must_use]
    pub fn tree(&self) -> Tree {
        self.state.borrow().tree.clone()
    }
}

fn js_to_error(error: JsError) -> Error {
    Error::Js(error.message)
}

impl Drop for ScriptRuntime {
    fn drop(&mut self) {
        self.handle.unregister();
    }
}

#[cfg(test)]
mod tests {
    use rustium_html::parse_document;

    use super::*;

    fn document_tree() -> Tree {
        let mut tree = Tree::new();
        let html = tree.create_element("html", Vec::new());
        let body = tree.create_element("body", Vec::new());
        let target = tree.create_element(
            "p",
            vec![rustium_dom::Attribute {
                name: "id".to_owned(),
                value: "target".to_owned(),
                prefix: None,
            }],
        );
        tree.append(tree.document(), html);
        tree.append(html, body);
        tree.append(body, target);
        tree
    }

    fn runtime() -> ScriptRuntime {
        let state = Rc::new(RefCell::new(DomState::new(document_tree())));
        ScriptRuntime::new(state).expect("runtime")
    }

    fn find_target(tree: &Tree) -> rustium_dom::NodeId {
        tree.descendants(tree.document())
            .find(|&node| tree.attribute(node, "id") == Some("target"))
            .expect("target element")
    }

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn get_element_by_id_and_text_content() {
        let mut runtime = runtime();
        runtime
            .execute("document.getElementById('target').textContent = 'Changed by script';")
            .expect("script");
        let tree = runtime.tree();
        let target = tree
            .descendants(tree.document())
            .find(|&node| tree.attribute(node, "id") == Some("target"))
            .expect("target");
        let text: String = tree
            .descendants(target)
            .filter_map(|node| match tree.kind(node) {
                NodeKind::Text(value) => Some(value.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Changed by script");
    }

    #[test]
    fn create_element_and_append_child() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var el = document.createElement('span'); \
                 el.textContent = 'injected'; \
                 document.getElementById('target').appendChild(el);",
            )
            .expect("script");
        let tree = runtime.tree();
        let target = tree
            .descendants(tree.document())
            .find(|&node| tree.attribute(node, "id") == Some("target"))
            .expect("target");
        assert!(tree.children(target).iter().any(|&child| {
            tree.element(child)
                .is_some_and(|element| element.local_name == "span")
        }));
    }

    #[test]
    fn window_aliases_document() {
        let mut runtime = runtime();
        runtime
            .execute("window.document.getElementById('target').setAttribute('class', 'hit');")
            .expect("script");
        let tree = runtime.tree();
        assert!(
            tree.descendants(tree.document())
                .any(|node| tree.attribute(node, "class") == Some("hit"))
        );
    }

    #[test]
    fn script_event_handler_mutation() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var hits = 0; \
                 document.getElementById('target').addEventListener('click', function () { \
                     hits++; \
                     this.textContent = 'clicked ' + hits; \
                 });",
            )
            .expect("registration");
        let target = {
            let tree = runtime.tree();
            tree.descendants(tree.document())
                .find(|&node| tree.attribute(node, "id") == Some("target"))
                .expect("target")
        };
        runtime.dispatch_event(target, "click").expect("dispatch");
        let value = runtime.runtime.eval("hits").expect("hits");
        assert_eq!(value, Value::Number(1.0));
        let text = {
            let tree = runtime.tree();
            tree.descendants(target)
                .filter_map(|node| match tree.kind(node) {
                    NodeKind::Text(value) => Some(value.clone()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert_eq!(text, "clicked 1");
    }

    fn text_of(tree: &Tree, node: rustium_dom::NodeId) -> String {
        tree.descendants(node)
            .filter_map(|child| match tree.kind(child) {
                NodeKind::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn csp_blocks_inline_scripts() {
        let state = Rc::new(RefCell::new(DomState::new(document_tree())));
        let policy = DomPolicy {
            document: Origin::parse("https://app.example").expect("origin"),
            csp: CspPolicy::from_meta("script-src 'none'"),
            block_third_party: false,
        };
        let mut runtime = ScriptRuntime::with_policy(state, policy).expect("runtime");
        let error = runtime
            .execute("document.getElementById('target').textContent = 'nope';")
            .unwrap_err();
        assert!(error.to_string().contains("blocked by CSP"), "{error}");
        let tree = runtime.tree();
        let target = find_target(&tree);
        assert_eq!(text_of(&tree, target), "");
    }

    #[test]
    fn csp_blocks_url_bearing_attribute_writes() {
        let state = Rc::new(RefCell::new(DomState::new(document_tree())));
        let policy = DomPolicy {
            document: Origin::parse("https://app.example").expect("origin"),
            csp: CspPolicy::from_meta("connect-src 'none'"),
            block_third_party: false,
        };
        let mut runtime = ScriptRuntime::with_policy(state, policy).expect("runtime");
        let error = runtime
            .execute(
                "document.getElementById('target').setAttribute('src', 'https://cdn.example/x');",
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("blocked by document policy"),
            "{error}"
        );
        // A relative URL is not an absolute origin and is unaffected.
        runtime
            .execute("document.getElementById('target').setAttribute('src', '/local');")
            .expect("relative URL allowed");
    }

    #[test]
    fn query_selector_matches_css_selectors() {
        let mut runtime = runtime();
        runtime
            .execute("document.querySelector('#target').textContent = 'selected by class';")
            .expect("querySelector script");
        let tree = runtime.tree();
        let target = find_target(&tree);
        assert_eq!(text_of(&tree, target), "selected by class");
        // An unsupported selector returns null, never a fake element.
        let value = runtime
            .runtime
            .eval("document.querySelector('::invalid') === null")
            .expect("null comparison");
        assert_eq!(value, rustium_js::Value::Bool(true));
    }

    #[test]
    fn scripted_click_runs_handler_and_sets_input_value() {
        let html = "<!DOCTYPE html><html><body>\
            <input id=\"field\" value=\"before\">\
            <button id=\"go\">Go</button><p id=\"status\">idle</p>\
            </body></html>";
        let parsed = parse_document(html).expect("parse");
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::new(state).expect("runtime");
        runtime
            .execute(
                "var b = document.getElementById('go'); \
                 b.addEventListener('click', function () { \
                     document.getElementById('field').setValue('after'); \
                     document.getElementById('status').textContent = 'clicked'; \
                 }); \
                 b.click();",
            )
            .expect("script with click");
        let tree = runtime.tree();
        let field = tree
            .descendants(tree.document())
            .find(|&node| tree.attribute(node, "id") == Some("field"))
            .expect("field");
        assert_eq!(tree.attribute(field, "value"), Some("after"));
        let status = tree
            .descendants(tree.document())
            .find(|&node| tree.attribute(node, "id") == Some("status"))
            .expect("status");
        assert_eq!(text_of(&tree, status), "clicked");
    }

    #[test]
    fn query_selector_all_returns_all_matches_in_order() {
        let html = "<!DOCTYPE html><html><body>\
            <p class=\"item\">1</p><p class=\"item\">2</p><span class=\"item\">3</span>\
            </body></html>";
        let parsed = parse_document(html).expect("parse");
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::new(state).expect("runtime");
        let value = runtime
            .runtime
            .eval("document.querySelectorAll('.item').length")
            .expect("querySelectorAll length");
        assert_eq!(value, rustium_js::Value::Number(3.0));
        runtime
            .execute("document.querySelectorAll('p.item')[1].textContent = 'two';")
            .expect("script");
        let tree = runtime.tree();
        let texts: Vec<String> = tree
            .descendants(tree.document())
            .filter_map(|node| match tree.kind(node) {
                rustium_dom::NodeKind::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|text| text == "two"));
    }

    #[test]
    fn checkbox_and_radio_state_follow_clicks() {
        let html = "<!DOCTYPE html><html><body>\
            <input id=\"box\" type=\"checkbox\">\
            <input id=\"a\" type=\"radio\" name=\"g\">\
            <input id=\"b\" type=\"radio\" name=\"g\">\
            </body></html>";
        let parsed = parse_document(html).expect("parse");
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::new(state).expect("runtime");
        runtime
            .execute(
                "var box = document.getElementById('box'); \
                 var a = document.getElementById('a'); \
                 var b = document.getElementById('b'); \
                 box.click(); \
                 a.click(); \
                 b.click();",
            )
            .expect("clicks");
        let tree = runtime.tree();
        let by_id = |id: &str| {
            tree.descendants(tree.document())
                .find(|&node| tree.attribute(node, "id") == Some(id))
                .expect("control")
        };
        assert!(tree.attribute(by_id("box"), "checked").is_some());
        assert!(tree.attribute(by_id("a"), "checked").is_none());
        assert!(tree.attribute(by_id("b"), "checked").is_some());
    }

    #[test]
    fn document_title_get_and_set() {
        let html = "<!DOCTYPE html><html><head><title>Old</title></head><body></body></html>";
        let parsed = parse_document(html).expect("parse");
        let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
        let mut runtime = ScriptRuntime::new(state).expect("runtime");
        assert_eq!(
            runtime.runtime.eval("document.title").expect("read title"),
            rustium_js::Value::String("Old".to_owned())
        );
        runtime
            .execute("document.title = 'New';")
            .expect("set title");
        assert_eq!(
            runtime.runtime.eval("document.title").expect("read title"),
            rustium_js::Value::String("New".to_owned())
        );
        let tree = runtime.tree();
        assert!(
            tree.descendants(tree.document())
                .any(|node| tree.text(node) == Some("New"))
        );
    }

    #[test]
    fn append_child_cycle_fails_loudly() {
        let mut runtime = runtime();
        let error = runtime
            .execute(
                "var el = document.getElementById('target'); \
                 el.appendChild(el);",
            )
            .unwrap_err();
        assert!(error.to_string().contains("cycle"), "{error}");
    }

    #[test]
    fn unknown_method_fails_loudly() {
        let mut runtime = runtime();
        let error = runtime
            .execute("document.getElementsByName('x')")
            .unwrap_err();
        assert_ne!(error.to_string(), "");
    }
}
