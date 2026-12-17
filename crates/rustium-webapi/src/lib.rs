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
use rustium_dom::{Event, EventFlags, EventRegistry, NodeId, NodeKind, Tree};
use rustium_js::{HostBridge, HostHandle, JsError, JsRuntime, Value};

/// Host callback returning a module source for an absolute specifier
/// (ADR-0067); `Err` is a human-readable load failure.
pub type ModuleSourceFn = Rc<dyn Fn(&str) -> std::result::Result<ModuleSource, String>>;

/// Re-exported module source description for host module loaders
/// (ADR-0067); keeps `rustium-js` out of embedder dependency lists.
pub use rustium_js::ModuleSource;
use rustium_security::{CspDirective, CspPolicy, FetchDecision, FetchPolicy, Origin};

/// Version of the `rustium-webapi` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

struct PendingClick {
    target: NodeId,
    type_name: String,
}

/// One timer on the deterministic virtual clock. No OS timer is used.
#[derive(Debug, Clone)]
struct Timer {
    id: u64,
    due: u64,
    interval: Option<u64>,
    key: String,
}

/// Script-visible DOM state: the tree, its event registry and the
/// mapping between opaque host-object ids and arena nodes.
pub struct DomState {
    /// The document tree scripts manipulate.
    pub tree: Tree,
    /// DOM event listeners in their own cell so dispatch can release the
    /// DOM borrow before invoking a script listener that mutates the DOM.
    pub events: Rc<RefCell<EventRegistry>>,
    handles: Vec<NodeId>,
    by_node: HashMap<NodeId, u64>,
    /// Virtual clock in milliseconds; only `ScriptRuntime::advance_time`
    /// moves it, so tests are deterministic.
    now_ms: u64,
    timers: Vec<Timer>,
    next_timer_id: u64,
    /// Final document URL for relative resolution (ADR-0057);
    /// `None` for HTML-string documents.
    document_url: Option<String>,
    /// Effective base from `<base href>` (ADR-0061). When set, it is
    /// the resolution base for navigations; `location.href` still
    /// reports `document_url`. `None` means "use `document_url`".
    document_base_url: Option<String>,
    /// Navigation queued by `location` assignment or an anchor
    /// default action, consumed by the shell (ADR-0057).
    pending_navigation: Option<String>,
    /// URL pushed by `history.pushState`/`replaceState` (ADR-0065);
    /// the shell records it without navigating.
    pending_history_push: Option<String>,
    /// `localStorage` area (ADR-0064): insertion-ordered key/value
    /// pairs. Lives for the `DomState` lifetime (the session);
    /// persistence across launches is not implemented.
    local_storage: Vec<(String, String)>,
    /// `sessionStorage` area (ADR-0064), cleared on navigation
    /// because navigations build a new `DomState`.
    session_storage: Vec<(String, String)>,
    /// Navigation history length reported by `history.length`
    /// (ADR-0064); the session updates it as it navigates.
    history_length: usize,
}

/// Per-origin storage quota, in UTF-16 code units of key+value, a
/// deliberately small documented cap (ADR-0064).
const STORAGE_QUOTA_UNITS: usize = 5 * 1024 * 1024;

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
            events: Rc::new(RefCell::new(EventRegistry::default())),
            handles: vec![document],
            by_node: HashMap::from([(document, 0)]),
            now_ms: 0,
            timers: Vec::new(),
            next_timer_id: 1,
            document_url: None,
            document_base_url: None,
            pending_navigation: None,
            pending_history_push: None,
            local_storage: Vec::new(),
            session_storage: Vec::new(),
            history_length: 1,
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

    fn schedule_timer(&mut self, delay: u64, interval: bool) -> u64 {
        let id = self.next_timer_id;
        self.next_timer_id += 1;
        self.timers.push(Timer {
            id,
            due: self.now_ms.saturating_add(delay),
            interval: interval.then_some(delay),
            key: format!("timer:{id}"),
        });
        id
    }

    fn clear_timer(&mut self, id: u64) -> bool {
        let before = self.timers.len();
        self.timers.retain(|timer| timer.id != id);
        before != self.timers.len()
    }

    fn reschedule_timer(&mut self, id: u64, delay: u64) {
        self.timers.push(Timer {
            id,
            due: self.now_ms.saturating_add(delay),
            interval: Some(delay),
            key: format!("timer:{id}"),
        });
    }

    /// Advances the virtual clock and returns due timer keys with their
    /// ids. Rescheduling of intervals happens after the callback ran.
    fn take_due_timers(&mut self, delta_ms: u64) -> Vec<Timer> {
        self.now_ms = self.now_ms.saturating_add(delta_ms);
        let mut due = Vec::new();
        self.timers.retain(|timer| {
            if timer.due <= self.now_ms {
                due.push(timer.clone());
                false
            } else {
                true
            }
        });
        due.sort_by_key(|timer| (timer.due, timer.id));
        due
    }

    /// Finds the first element with the given `id` attribute.
    #[must_use]
    pub fn element_by_id(&self, wanted: &str) -> Option<NodeId> {
        self.tree
            .descendants(self.tree.document())
            .find(|&node| self.tree.attribute(node, "id") == Some(wanted))
    }

    /// The insertion-ordered entry list of a storage area (ADR-0064).
    fn storage_area(&self, kind: StorageKind) -> &Vec<(String, String)> {
        match kind {
            StorageKind::Local => &self.local_storage,
            StorageKind::Session => &self.session_storage,
        }
    }

    fn storage_area_mut(&mut self, kind: StorageKind) -> &mut Vec<(String, String)> {
        match kind {
            StorageKind::Local => &mut self.local_storage,
            StorageKind::Session => &mut self.session_storage,
        }
    }

    /// Iterates storage entries in insertion order (for `key(n)`).
    fn storage_entries(&self, kind: StorageKind) -> impl Iterator<Item = &(String, String)> {
        self.storage_area(kind).iter()
    }

    /// Reads one entry, if present.
    #[must_use]
    pub fn storage_entry(&self, kind: StorageKind, key: &str) -> Option<String> {
        self.storage_area(kind)
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, value)| value.clone())
    }

    /// The key at `index` in insertion order, if any.
    #[must_use]
    pub fn storage_key_at(&self, kind: StorageKind, index: usize) -> Option<String> {
        self.storage_area(kind)
            .get(index)
            .map(|(key, _)| key.clone())
    }

    /// Stores one entry, replacing an existing value, enforcing the
    /// per-area quota in UTF-16 code units of key+value (ADR-0064).
    ///
    /// # Errors
    /// Returns [`Error::Js`] with a `QuotaExceededError`-style message
    /// when the write would exceed [`STORAGE_QUOTA_UNITS`].
    pub fn storage_set(&mut self, kind: StorageKind, key: String, value: String) -> Result<()> {
        let area = self.storage_area_mut(kind);
        let units = |(k, v): &(String, String)| k.encode_utf16().count() + v.encode_utf16().count();
        let projected: usize = area
            .iter()
            .filter(|(existing, _)| existing != &key)
            .map(units)
            .sum::<usize>()
            + key.encode_utf16().count()
            + value.encode_utf16().count();
        if projected > STORAGE_QUOTA_UNITS {
            return Err(Error::Js(
                "QuotaExceededError: storage quota exceeded".to_owned(),
            ));
        }
        match area.iter_mut().find(|(existing, _)| existing == &key) {
            Some(entry) => entry.1 = value,
            None => area.push((key, value)),
        }
        Ok(())
    }

    /// Removes one entry, if present.
    pub fn storage_remove(&mut self, kind: StorageKind, key: &str) {
        self.storage_area_mut(kind)
            .retain(|(existing, _)| existing != key);
    }

    /// Removes every entry in the area.
    pub fn storage_clear(&mut self, kind: StorageKind) {
        self.storage_area_mut(kind).clear();
    }

    /// Sets the navigation history length reported by
    /// `history.length` (ADR-0064); the shell calls this on navigation.
    pub fn set_history_length(&mut self, length: usize) {
        self.history_length = length;
    }
}

/// The bridge implementing script-visible DOM methods.
struct DomBridge {
    state: Rc<RefCell<DomState>>,
    /// Clicks queued by host objects during script execution.
    clicks: Rc<RefCell<Vec<PendingClick>>>,
    next_key: Cell<u64>,
    handle: HostHandle,
    class_list_handle: HostHandle,
    node_list_handle: HostHandle,
    style_handle: HostHandle,
    node_lists: Rc<RefCell<HashMap<u64, Vec<NodeId>>>>,
    policy: DomPolicy,
}

/// `classList` bridge. The target id is the element's opaque node handle.
struct ClassListBridge {
    state: Rc<RefCell<DomState>>,
}

/// Which `Storage` area a storage call targets (ADR-0064).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageKind {
    /// `localStorage`: survives navigations within the session.
    Local,
    /// `sessionStorage`: cleared at navigation.
    Session,
}

/// `StorageBridge` call routing: opaque ids 0/1 select the area, so
/// the same bridge instance serves both globals.
impl StorageKind {
    fn from_target(target: u64) -> Result<Self> {
        match target {
            0 => Ok(Self::Local),
            1 => Ok(Self::Session),
            _ => Err(Error::Js("unknown storage area".to_owned())),
        }
    }
}

/// `Storage` bridge (ADR-0064). Storage lives in the `DomState`, so
/// scripts and host code see one view of it, and quotas/last-access
/// bookkeeping stay engine-owned.
struct StorageBridge {
    state: Rc<RefCell<DomState>>,
}

impl HostBridge for StorageBridge {
    /// `length` is dispatched through the same table as methods (the
    /// property accessor calls back into `call`), so the live entry
    /// count is always current.
    fn call(
        &self,
        target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        self.call_impl(target, method, args).map_err(host_error)
    }
}

impl StorageBridge {
    fn call_impl(&self, target: u64, method: &str, args: &[Value]) -> Result<Value> {
        let kind = StorageKind::from_target(target)?;
        match method {
            "length" => Ok(Value::Number({
                let state = self.state.borrow();
                #[allow(clippy::cast_precision_loss)]
                let count = state.storage_entries(kind).count() as f64;
                count
            })),
            "getItem" => {
                let key = arg_str(args, 0, "getItem")?;
                Ok(self
                    .state
                    .borrow()
                    .storage_entry(kind, &key)
                    .map_or(Value::Null, Value::String))
            }
            "setItem" => {
                let key = arg_str(args, 0, "setItem")?;
                let value = arg_str(args, 1, "setItem")?;
                self.state.borrow_mut().storage_set(kind, key, value)?;
                Ok(Value::Undefined)
            }
            "removeItem" => {
                let key = arg_str(args, 0, "removeItem")?;
                self.state.borrow_mut().storage_remove(kind, &key);
                Ok(Value::Undefined)
            }
            "clear" => {
                self.state.borrow_mut().storage_clear(kind);
                Ok(Value::Undefined)
            }
            // `key(n)` iterates in insertion order, per spec.
            "key" => {
                let index = args.first().and_then(Value::as_number).unwrap_or(-1.0);
                if index < 0.0 {
                    return Ok(Value::Null);
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let index = index as usize;
                Ok(self
                    .state
                    .borrow()
                    .storage_key_at(kind, index)
                    .map_or(Value::Null, Value::String))
            }
            _ => Err(Error::Js(format!("unknown storage method {method}"))),
        }
    }
}

/// `history` bridge (ADR-0064). `length` reports the navigation
/// history size; `state` is not implemented and returns `null`
/// rather than inventing state semantics.
struct HistoryBridge {
    state: Rc<RefCell<DomState>>,
}

impl HostBridge for HistoryBridge {
    fn call(
        &self,
        _target: u64,
        method: &str,
        _args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        self.call_impl(method).map_err(host_error)
    }
}

impl HistoryBridge {
    fn call_impl(&self, method: &str) -> Result<Value> {
        match method {
            "length" => Ok(Value::Number(
                #[allow(clippy::cast_precision_loss)]
                {
                    self.state.borrow().history_length as f64
                },
            )),
            // `history.state` is not modeled; `null` is the honest
            // answer for a freshly pushed entry with no data.
            "state" => Ok(Value::Null),
            // `back`/`forward`/`go` need a back-forward cache the
            // engine does not have; navigation is asynchronous through
            // the shell (ADR-0065 defers them loudly).
            _ => Err(Error::Js(format!(
                "history.{method} is not implemented by this engine"
            ))),
        }
    }
}

impl ClassListBridge {
    fn call_impl(&self, target: u64, method: &str, args: &[Value]) -> Result<Value> {
        let node = self
            .state
            .borrow()
            .node_of(target)
            .ok_or_else(|| Error::Js("stale classList target".to_owned()))?;
        let mut classes: Vec<String> = self
            .state
            .borrow()
            .tree
            .attribute(node, "class")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let wanted = arg_str(args, 0, method)?;
        let found = classes.iter().position(|class| class == &wanted);
        match method {
            "contains" => Ok(Value::Bool(found.is_some())),
            "add" => {
                if found.is_none() {
                    classes.push(wanted);
                    set_attribute(&self.state, node, "class", &classes.join(" "));
                }
                Ok(Value::Undefined)
            }
            "remove" => {
                if let Some(index) = found {
                    classes.remove(index);
                    set_attribute(&self.state, node, "class", &classes.join(" "));
                }
                Ok(Value::Undefined)
            }
            "toggle" => {
                if let Some(index) = found {
                    classes.remove(index);
                    set_attribute(&self.state, node, "class", &classes.join(" "));
                    Ok(Value::Bool(false))
                } else {
                    classes.push(wanted);
                    set_attribute(&self.state, node, "class", &classes.join(" "));
                    Ok(Value::Bool(true))
                }
            }
            _ => Err(Error::Js(format!("classList.{method} is not implemented"))),
        }
    }
}

impl HostBridge for ClassListBridge {
    fn call(
        &self,
        target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        self.call_impl(target, method, args).map_err(host_error)
    }
}

/// Static node collection bridge (`children`). Collections are snapshots:
/// later DOM mutations do not change an already returned `NodeList`.
struct NodeListBridge {
    state: Rc<RefCell<DomState>>,
    dom_handle: HostHandle,
    lists: Rc<RefCell<HashMap<u64, Vec<NodeId>>>>,
}

impl NodeListBridge {
    fn call_impl(&self, target: u64, method: &str, args: &[Value]) -> Result<Value> {
        let items = self
            .lists
            .borrow()
            .get(&target)
            .cloned()
            .unwrap_or_default();
        match method {
            "length" => Ok(Value::Number(count_to_number(items.len()))),
            "item" => {
                let index = number_to_id(args.first().and_then(Value::as_number).unwrap_or(0.0));
                let index = usize::try_from(index).unwrap_or(usize::MAX);
                let Some(node) = items.get(index).copied() else {
                    return Ok(Value::Null);
                };
                let id = self.state.borrow_mut().handle_of(node);
                Ok(Value::HostObject {
                    handle: self.dom_handle,
                    id,
                })
            }
            _ => Err(Error::Js(format!("NodeList.{method} is not implemented"))),
        }
    }
}

fn css_property(js_name: &str) -> Option<&'static str> {
    match js_name {
        "color" => Some("color"),
        "backgroundColor" => Some("background-color"),
        "fontSize" => Some("font-size"),
        "width" => Some("width"),
        "height" => Some("height"),
        "margin" => Some("margin"),
        "padding" => Some("padding"),
        "borderWidth" => Some("border-width"),
        "borderColor" => Some("border-color"),
        "boxSizing" => Some("box-sizing"),
        "display" => Some("display"),
        "gap" => Some("gap"),
        _ => None,
    }
}

fn css_property_setter(method: &str) -> Option<&'static str> {
    match method {
        "setStyleColor" => Some("color"),
        "setStyleBackgroundColor" => Some("background-color"),
        "setStyleFontSize" => Some("font-size"),
        "setStyleWidth" => Some("width"),
        "setStyleHeight" => Some("height"),
        "setStyleMargin" => Some("margin"),
        "setStylePadding" => Some("padding"),
        "setStyleBorderWidth" => Some("border-width"),
        "setStyleBorderColor" => Some("border-color"),
        "setStyleBoxSizing" => Some("box-sizing"),
        "setStyleDisplay" => Some("display"),
        "setStyleGap" => Some("gap"),
        _ => None,
    }
}

fn style_pairs(style: &str) -> Vec<(String, String)> {
    style
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect()
}

fn style_value(state: &Rc<RefCell<DomState>>, node: NodeId, name: &str) -> Option<String> {
    let state = state.borrow();
    let style = state.tree.attribute(node, "style")?;
    style_pairs(style)
        .into_iter()
        .rev()
        .find(|(property, _)| property == name)
        .map(|(_, value)| value)
}

fn set_style_value(state: &Rc<RefCell<DomState>>, node: NodeId, name: &str, value: Option<&str>) {
    let mut pairs = state
        .borrow()
        .tree
        .attribute(node, "style")
        .map(style_pairs)
        .unwrap_or_default();
    pairs.retain(|(property, _)| property != name);
    if let Some(value) = value {
        pairs.push((name.to_owned(), value.to_owned()));
    }
    let style = pairs
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("; ");
    set_attribute(state, node, "style", &style);
}

/// Inline `style` bridge. Values are stored in the element's `style`
/// attribute; `rustium-style` parses that attribute during recalc.
struct StyleBridge {
    state: Rc<RefCell<DomState>>,
}

impl HostBridge for StyleBridge {
    fn call(
        &self,
        target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        let node = self
            .state
            .borrow()
            .node_of(target)
            .ok_or_else(|| JsError::new("stale style target"))?;
        let value = match method {
            "getPropertyValue" => {
                let name = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| JsError::new("getPropertyValue needs a name"))?;
                Value::String(
                    style_value(&self.state, node, &name.to_ascii_lowercase()).unwrap_or_default(),
                )
            }
            "setProperty" => {
                let name = arg_str(args, 0, "setProperty").map_err(host_error)?;
                let value = arg_str(args, 1, "setProperty").map_err(host_error)?;
                set_style_value(&self.state, node, &name.to_ascii_lowercase(), Some(&value));
                Value::Undefined
            }
            "removeProperty" => {
                let name = arg_str(args, 0, "removeProperty").map_err(host_error)?;
                set_style_value(&self.state, node, &name.to_ascii_lowercase(), None);
                Value::Undefined
            }
            _ => {
                let name = css_property_setter(method).or_else(|| css_property(method));
                let Some(name) = name else {
                    return Err(JsError::new(format!("style.{method} is not implemented")));
                };
                if method.starts_with("setStyle") {
                    let value = arg_str(args, 0, method).map_err(host_error)?;
                    set_style_value(&self.state, node, name, Some(&value));
                    Value::Undefined
                } else {
                    Value::String(style_value(&self.state, node, name).unwrap_or_default())
                }
            }
        };
        Ok(value)
    }
}

impl HostBridge for NodeListBridge {
    fn call(
        &self,
        target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        self.call_impl(target, method, args).map_err(host_error)
    }
}

/// One in-flight `Event` exposed to a script listener.
#[derive(Debug, Clone)]
struct EventInstance {
    type_name: String,
    target: NodeId,
    current_target: Option<NodeId>,
    bubbles: bool,
    cancelable: bool,
    /// Keyboard key for `keydown` events (ADR-0055); `None` reads
    /// back as `""` through the `key` property.
    key: Option<String>,
    flags: EventFlags,
}

const EVENT_METHODS: &[&str] = &[
    "preventDefault",
    "stopPropagation",
    "stopImmediatePropagation",
];
const EVENT_PROPERTIES: &[&str] = &[
    "type",
    "target",
    "currentTarget",
    "bubbles",
    "cancelable",
    "defaultPrevented",
    "key",
];

/// Bridge for script-visible `Event` objects. Flags changed by a listener
/// are read back into the DOM event before the next listener runs.
struct EventBridge {
    state: Rc<RefCell<DomState>>,
    dom_handle: HostHandle,
    instances: Rc<RefCell<HashMap<u64, EventInstance>>>,
}

impl HostBridge for EventBridge {
    fn call(
        &self,
        target: u64,
        method: &str,
        _args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        let mut instances = self.instances.borrow_mut();
        let Some(instance) = instances.get_mut(&target) else {
            return Err(JsError::new("stale Event object"));
        };
        let value = match method {
            "preventDefault" => {
                if instance.cancelable {
                    instance.flags.default_prevented = true;
                }
                Value::Undefined
            }
            "stopPropagation" => {
                instance.flags.propagation_stopped = true;
                Value::Undefined
            }
            "stopImmediatePropagation" => {
                instance.flags.immediate_propagation_stopped = true;
                instance.flags.propagation_stopped = true;
                Value::Undefined
            }
            "setReadOnlyEventProperty" => {
                return Err(JsError::new("Event properties are read-only"));
            }
            "type" => Value::String(instance.type_name.clone()),
            "key" => Value::String(instance.key.clone().unwrap_or_default()),
            "bubbles" => Value::Bool(instance.bubbles),
            "cancelable" => Value::Bool(instance.cancelable),
            "defaultPrevented" => Value::Bool(instance.flags.default_prevented),
            "target" => {
                let id = self.state.borrow_mut().handle_of(instance.target);
                Value::HostObject {
                    handle: self.dom_handle,
                    id,
                }
            }
            "currentTarget" => {
                let Some(node) = instance.current_target else {
                    return Ok(Value::Null);
                };
                let id = self.state.borrow_mut().handle_of(node);
                Value::HostObject {
                    handle: self.dom_handle,
                    id,
                }
            }
            _ => return Err(JsError::new(format!("Event.{method} is not implemented"))),
        };
        Ok(value)
    }
}

/// Native checkbox/radio state change for a click activation,
/// shared by scripted `.click()` and host clicks so both paths
/// behave identically (ADR-0056). Radio grouping is by `name`
/// across the whole document (form scoping is future work).
fn apply_click_activation(state: &Rc<RefCell<DomState>>, node: NodeId) {
    let control = state
        .borrow()
        .tree
        .attribute(node, "type")
        .map(str::to_ascii_lowercase);
    match control.as_deref() {
        Some("checkbox") => {
            if state.borrow().tree.attribute(node, "checked").is_some() {
                remove_attribute(state, node, "checked");
            } else {
                set_attribute(state, node, "checked", "");
            }
        }
        Some("radio") => {
            let group = state
                .borrow()
                .tree
                .attribute(node, "name")
                .map(str::to_owned);
            let mut others = Vec::new();
            {
                let borrowed = state.borrow();
                let document = borrowed.tree.document();
                for other in borrowed.tree.descendants(document) {
                    if other == node || !borrowed.tree.is_element(other) {
                        continue;
                    }
                    let is_radio = borrowed
                        .tree
                        .attribute(other, "type")
                        .is_some_and(|value| value.eq_ignore_ascii_case("radio"));
                    let same_group = group
                        .as_deref()
                        .is_some_and(|name| borrowed.tree.attribute(other, "name") == Some(name));
                    if is_radio && same_group {
                        others.push(other);
                    }
                }
            }
            for other in others {
                remove_attribute(state, other, "checked");
            }
            set_attribute(state, node, "checked", "");
        }
        _ => {}
    }
}

/// One script-initiated fetch (ADR-0057), executed synchronously
/// by the host callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// Absolute URL to fetch.
    pub url: String,
    /// HTTP method (`GET`/`POST`; others are rejected by the host).
    pub method: String,
    /// Request headers (name/value pairs).
    pub headers: Vec<(String, String)>,
    /// Request body (`POST` only).
    pub body: Option<Vec<u8>>,
}

/// Response data handed back to the script `fetch` shim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponseData {
    /// HTTP status code.
    pub status: u16,
    /// Final URL after redirects.
    pub url: String,
    /// Response headers (name/value pairs).
    pub headers: Vec<(String, String)>,
    /// Response body bytes.
    pub body: Vec<u8>,
}

/// Host capability behind script `fetch()` (ADR-0057). The shell
/// supplies its loader-backed fetcher; tests supply fixtures.
pub trait FetchHost {
    /// Performs one fetch. `Err` rejects the script-side promise.
    ///
    /// # Errors
    /// Human-readable failure reason (transport, policy, method).
    fn fetch(&self, request: &FetchRequest) -> std::result::Result<FetchResponseData, String>;
}

struct FetchBridge {
    host: Rc<dyn FetchHost>,
}

impl HostBridge for FetchBridge {
    fn call(
        &self,
        _target: u64,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, JsError> {
        if method != "fetchSync" {
            return Err(JsError::new(format!(
                "fetch bridge: unknown method {method}"
            )));
        }
        let url = args
            .first()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let method_name = args
            .get(1)
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_owned();
        let body = args
            .get(2)
            .and_then(Value::as_str)
            .map(str::as_bytes)
            .map(<[u8]>::to_vec);
        let headers: Vec<(String, String)> = args
            .get(3)
            .and_then(|value| match value {
                Value::Array(pairs) => Some(
                    pairs
                        .iter()
                        .filter_map(|pair| match pair {
                            Value::Array(pair) if pair.len() == 2 => {
                                let name = pair[0].as_str()?;
                                let value = pair[1].as_str()?;
                                Some((name.to_owned(), value.to_owned()))
                            }
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        let data = self
            .host
            .fetch(&FetchRequest {
                url,
                method: method_name,
                headers,
                body,
            })
            .map_err(JsError::new)?;
        Ok(Value::Array(vec![
            Value::Number(f64::from(data.status)),
            Value::String(data.url.clone()),
            Value::Array(
                data.headers
                    .iter()
                    .map(|(name, value)| {
                        Value::Array(vec![
                            Value::String(name.clone()),
                            Value::String(value.clone()),
                        ])
                    })
                    .collect(),
            ),
            Value::String(String::from_utf8_lossy(&data.body).into_owned()),
        ]))
    }
}

const LOCATION_SHIM: &str = r#"
globalThis.location = {
  get href() { return __rustiumLocationHref(); },
  set href(v) { __rustiumLocationNavigate(String(v)); },
  assign: function (u) { __rustiumLocationNavigate(String(u)); },
  replace: function (u) { __rustiumLocationNavigate(String(u)); },
  toString: function () { return __rustiumLocationHref(); }
};
if (typeof window !== "undefined") { window.location = globalThis.location; }
"#;

const FETCH_SHIM: &str = r#"
globalThis.fetch = function (url, opts) {
  var o = opts || {};
  var method = String(o.method || "GET").toUpperCase();
  var body = (o.body === undefined || o.body === null) ? null : String(o.body);
  var headers = o.headers || {};
  var pairs = [];
  for (var k in headers) { pairs.push([k, String(headers[k])]); }
  var data;
  try {
    data = __rustiumFetchSync(String(url), method, body, pairs);
  } catch (e) {
    return Promise.reject(e);
  }
  var response = {
    status: data[0],
    ok: data[0] >= 200 && data[0] < 300,
    url: data[1],
    headers: data[2],
    text: function () { return Promise.resolve(data[3]); },
    json: function () { return Promise.resolve(JSON.parse(data[3])); }
  };
  return Promise.resolve(response);
};
if (typeof window !== "undefined") { window.fetch = globalThis.fetch; }
"#;

/// Exposes the storage/history host objects under their standard
/// names (ADR-0064) and the `pushState`/`replaceState` methods
/// (ADR-0065). `back`/`forward`/`go` stay absent: they need a
/// back-forward cache, so calls fail loudly.
const STORAGE_SHIM: &str = r#"
globalThis.localStorage = __rustiumLocalStorage;
globalThis.sessionStorage = __rustiumSessionStorage;
var __rustiumHistoryObject = {
  get length() { return __rustiumHistory.length; },
  get state() { return __rustiumHistory.state; },
  pushState: function (state, title, url) { __rustiumHistoryPush(0, String(url)); },
  replaceState: function (state, title, url) { __rustiumHistoryPush(0, String(url)); }
};
globalThis.history = __rustiumHistoryObject;
if (typeof window !== "undefined") {
  window.localStorage = globalThis.localStorage;
  window.sessionStorage = globalThis.sessionStorage;
  window.history = globalThis.history;
}
"#;

/// Resolves a reference against the document URL (ADR-0057).
/// Only http(s) results are navigable.
fn resolve_href(base: Option<&str>, reference: &str) -> Option<String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return base.map(str::to_owned);
    }
    if let Some(base) = base
        && let Ok(base_url) = url::Url::parse(base)
        && let Ok(joined) = base_url.join(reference)
    {
        return match joined.scheme() {
            "http" | "https" => Some(joined.to_string()),
            _ => None,
        };
    }
    let parsed = url::Url::parse(reference).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(parsed.to_string()),
        _ => None,
    }
}

/// Resolved URL of the nearest `<a href>` at or above `target`
/// (anchor default action, ADR-0057), if any.
fn anchor_navigation(state: &Rc<RefCell<DomState>>, target: NodeId) -> Option<String> {
    let mut current = Some(target);
    while let Some(node) = current {
        let (href, parent, base) = {
            let borrowed = state.borrow();
            let is_anchor = borrowed
                .tree
                .element(node)
                .is_some_and(|element| element.local_name == "a");
            let href = if is_anchor {
                borrowed.tree.attribute(node, "href").map(str::to_owned)
            } else {
                None
            };
            (
                href,
                borrowed.tree.parent(node),
                borrowed
                    .document_base_url
                    .clone()
                    .or_else(|| borrowed.document_url.clone()),
            )
        };
        if let Some(href) = href {
            return resolve_href(base.as_deref(), &href);
        }
        current = parent;
    }
    None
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
    /// Wraps `nodes` into a static `NodeList` host object (snapshot
    /// semantics, like the existing `children`/`querySelectorAll`).
    fn node_list_value(&self, nodes: Vec<NodeId>) -> Value {
        let ids: Vec<u64> = {
            let mut state = self.state.borrow_mut();
            nodes.iter().map(|&node| state.handle_of(node)).collect()
        };
        let list_id = self.next_key.get();
        self.next_key.set(list_id + 1);
        self.node_lists.borrow_mut().insert(list_id, nodes);
        Value::NodeList {
            handle: self.node_list_handle,
            id: list_id,
            item_handle: self.handle,
            ids,
        }
    }

    /// Wraps an optional node as a host element object or `null`.
    fn optional_host_object(&self, node: Option<NodeId>) -> Value {
        match node {
            Some(node) => {
                let id = self.state.borrow_mut().handle_of(node);
                Value::HostObject {
                    handle: self.handle,
                    id,
                }
            }
            None => Value::Null,
        }
    }

    /// First element with `local_name` in document order, if any.
    fn first_element_named(&self, local_name: &str) -> Option<NodeId> {
        let state = self.state.borrow();
        let document = state.tree.document();
        state.tree.descendants(document).find(|&node| {
            state
                .tree
                .element(node)
                .is_some_and(|element| element.local_name == local_name)
        })
    }

    fn register_listener(&self, target: NodeId, type_name: &str) -> Value {
        let key = format!(
            "listener:{:?}:{}:{}",
            target,
            type_name,
            self.next_key.get()
        );
        self.next_key.set(self.next_key.get() + 1);
        let _ = self.state.borrow().events.borrow_mut().add_script_listener(
            target,
            type_name,
            false,
            key.clone(),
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
                "scheduleTimer" => {
                    let delay = args.first().and_then(Value::as_number).unwrap_or(0.0);
                    let delay = number_to_id(delay);
                    let interval = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                    let id = self.state.borrow_mut().schedule_timer(delay, interval);
                    return Ok(Value::Number(id_to_number(id)));
                }
                "clearTimer" => {
                    let id = number_to_id(args.first().and_then(Value::as_number).unwrap_or(0.0));
                    let removed = self.state.borrow_mut().clear_timer(id);
                    return Ok(Value::Bool(removed));
                }
                "locationHref" => {
                    let url = self.state.borrow().document_url.clone().unwrap_or_default();
                    return Ok(Value::String(url));
                }
                "locationNavigate" => {
                    let target = arg_str(args, 0, "location")?;
                    let mut state = self.state.borrow_mut();
                    let base = state
                        .document_base_url
                        .as_deref()
                        .or(state.document_url.as_deref());
                    if let Some(absolute) = resolve_href(base, &target) {
                        state.pending_navigation = Some(absolute);
                    }
                    return Ok(Value::Undefined);
                }
                // `history.pushState`/`replaceState` (ADR-0065): the
                // document URL changes without a navigation; the host
                // shell advances its history stack. `state` objects are
                // not modeled (the bridge reports `null`).
                "historyPush" => {
                    let target = arg_str(args, 1, "pushState")?;
                    let mut state = self.state.borrow_mut();
                    let base = state
                        .document_base_url
                        .as_deref()
                        .or(state.document_url.as_deref());
                    if let Some(absolute) = resolve_href(base, &target) {
                        state.document_url = Some(absolute.clone());
                        state.pending_history_push = Some(absolute);
                    }
                    return Ok(Value::Undefined);
                }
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
                    let body = self.first_element_named("body");
                    return Ok(self.optional_host_object(body));
                }
                "documentElement" => {
                    let html = self.first_element_named("html");
                    return Ok(self.optional_host_object(html));
                }
                "head" => {
                    let head = self.first_element_named("head");
                    return Ok(self.optional_host_object(head));
                }
                "getElementsByClassName" => {
                    let wanted = arg_str(args, 0, "getElementsByClassName")?;
                    let wanted: Vec<&str> = wanted.split_whitespace().collect();
                    let found: Vec<NodeId> = {
                        let state = self.state.borrow();
                        let document = state.tree.document();
                        state
                            .tree
                            .descendants(document)
                            .filter(|&node| {
                                state.tree.attribute(node, "class").is_some_and(|class| {
                                    let classes: Vec<&str> = class.split_whitespace().collect();
                                    !wanted.is_empty()
                                        && wanted.iter().all(|want| classes.contains(want))
                                })
                            })
                            .collect()
                    };
                    return Ok(self.node_list_value(found));
                }
                "getElementsByTagName" => {
                    let wanted = arg_str(args, 0, "getElementsByTagName")?;
                    let wanted = wanted.to_ascii_lowercase();
                    let found: Vec<NodeId> = {
                        let state = self.state.borrow();
                        let document = state.tree.document();
                        state
                            .tree
                            .descendants(document)
                            .filter(|&node| {
                                state.tree.element(node).is_some_and(|element| {
                                    wanted == "*" || element.local_name == wanted
                                })
                            })
                            .collect()
                    };
                    return Ok(self.node_list_value(found));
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
            "insertBefore" => {
                let child = args
                    .first()
                    .and_then(Value::as_host_id)
                    .ok_or_else(|| Error::Js("insertBefore needs a DOM node".to_owned()))?;
                let sibling = args
                    .get(1)
                    .and_then(Value::as_host_id)
                    .ok_or_else(|| Error::Js("insertBefore needs a sibling node".to_owned()))?;
                let (child, sibling) = {
                    let state = self.state.borrow();
                    let child = state
                        .node_of(child)
                        .ok_or_else(|| Error::Js("stale child node handle".to_owned()))?;
                    let sibling = state
                        .node_of(sibling)
                        .ok_or_else(|| Error::Js("stale sibling node handle".to_owned()))?;
                    if !state.tree.can_append(node, child) {
                        return Err(Error::Js(
                            "insertBefore would create a DOM cycle".to_owned(),
                        ));
                    }
                    if state.tree.parent(sibling) != Some(node) {
                        return Err(Error::Js("insertBefore sibling is not a child".to_owned()));
                    }
                    (child, sibling)
                };
                self.state
                    .borrow_mut()
                    .tree
                    .append_before_sibling(sibling, child);
                Ok(args.first().cloned().unwrap_or(Value::Undefined))
            }
            "remove" => {
                self.state.borrow_mut().tree.detach(node);
                Ok(Value::Undefined)
            }
            "addEventListener" => {
                let type_name = arg_str(args, 1, "addEventListener")?;
                Ok(self.register_listener(node, &type_name))
            }
            "click" => {
                // Native control state changes happen before the event
                // so listeners observe the new state (ADR-0030).
                apply_click_activation(&self.state, node);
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
            "classList" => Ok(Value::HostObject {
                handle: self.class_list_handle,
                id: target,
            }),
            "style" => Ok(Value::HostObject {
                handle: self.style_handle,
                id: target,
            }),
            "children" => {
                let children: Vec<NodeId> = {
                    let state = self.state.borrow();
                    state
                        .tree
                        .children(node)
                        .iter()
                        .copied()
                        .filter(|&child| state.tree.is_element(child))
                        .collect()
                };
                Ok(self.node_list_value(children))
            }
            "closest" => {
                let selector = arg_str(args, 0, "closest")?;
                let Some(selector) = rustium_css::parse_selector(&selector) else {
                    return Err(Error::Js(format!("invalid selector {selector:?}")));
                };
                let found = {
                    let state = self.state.borrow();
                    let mut current = Some(node);
                    let mut hit = None;
                    while let Some(candidate) = current {
                        if state.tree.is_element(candidate)
                            && rustium_style::selector_matches(&state.tree, candidate, &selector)
                        {
                            hit = Some(candidate);
                            break;
                        }
                        current = state.tree.parent(candidate);
                    }
                    hit
                };
                Ok(self.optional_host_object(found))
            }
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
    #[allow(dead_code)]
    class_list_bridge: Rc<RefCell<ClassListBridge>>,
    #[allow(dead_code)]
    node_list_bridge: Rc<RefCell<NodeListBridge>>,
    #[allow(dead_code)]
    event_bridge: Rc<RefCell<EventBridge>>,
    #[allow(dead_code)]
    style_bridge: Rc<RefCell<StyleBridge>>,
    /// Strong reference for the fetch bridge (same `Weak` registry
    /// lifetime rule as the other bridges).
    #[allow(dead_code)]
    fetch_bridge: Option<Rc<RefCell<dyn HostBridge>>>,
    /// Keep-alive for the storage bridge (ADR-0064): the handle
    /// registry holds `Weak` references only.
    #[allow(dead_code)]
    storage_bridge: Rc<RefCell<dyn HostBridge>>,
    /// Keep-alive for the history bridge (ADR-0064).
    #[allow(dead_code)]
    history_bridge: Rc<RefCell<dyn HostBridge>>,
    handle: HostHandle,
    class_list_handle: HostHandle,
    node_list_handle: HostHandle,
    style_handle: HostHandle,
    event_handle: HostHandle,
    event_instances: Rc<RefCell<HashMap<u64, EventInstance>>>,
    next_event_id: Cell<u64>,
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
    "getElementsByClassName",
    "getElementsByTagName",
    "createElement",
    "addEventListener",
];
const DOCUMENT_PROPERTIES: &[&str] = &["title", "body", "head", "documentElement"];
const ELEMENT_METHODS: &[&str] = &[
    "getAttribute",
    "setAttribute",
    "appendChild",
    "insertBefore",
    "remove",
    "addEventListener",
    "click",
    "setValue",
    "closest",
];
const ELEMENT_PROPERTIES: &[&str] = &[
    "textContent",
    "id",
    "tagName",
    "className",
    "classList",
    "children",
    "style",
    "value",
    "checked",
];

const CLASS_LIST_METHODS: &[&str] = &["add", "remove", "toggle", "contains"];
const STYLE_METHODS: &[&str] = &["getPropertyValue", "setProperty", "removeProperty"];
const STYLE_PROPERTY_NAMES: &[&str] = &[
    "color",
    "backgroundColor",
    "fontSize",
    "width",
    "height",
    "margin",
    "padding",
    "borderWidth",
    "borderColor",
    "boxSizing",
    "display",
    "gap",
];
const NODE_LIST_METHODS: &[&str] = &["item"];
const NODE_LIST_PROPERTIES: &[&str] = &["length"];
/// `Storage` surface (ADR-0064): methods plus the live `length`
/// accessor. The area is chosen by the bridge target id.
const STORAGE_METHODS: &[&str] = &["getItem", "setItem", "removeItem", "clear", "key"];
const STORAGE_PROPERTIES: &[&str] = &["length"];
/// `history` surface (ADR-0064): read-only `length`/`state` only;
/// navigation methods are intentionally absent (loud `TypeError`).
const HISTORY_METHODS: &[&str] = &[];
const HISTORY_PROPERTIES: &[&str] = &["length", "state"];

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
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let node_lists = Rc::new(RefCell::new(HashMap::new()));
        let event_instances = Rc::new(RefCell::new(HashMap::new()));
        let handle = HostHandle::reserve();
        let class_list_handle = HostHandle::reserve();
        let node_list_handle = HostHandle::reserve();
        let style_handle = HostHandle::reserve();
        let event_handle = HostHandle::reserve();
        let storage_handle = HostHandle::reserve();
        let history_handle = HostHandle::reserve();
        let bridge = Rc::new(RefCell::new(DomBridge {
            state: Rc::clone(&state),
            clicks: Rc::clone(&clicks),
            next_key: Cell::new(0),
            handle,
            class_list_handle,
            node_list_handle,
            style_handle,
            node_lists: Rc::clone(&node_lists),
            policy,
        }));
        let bridge_dyn: Rc<RefCell<dyn HostBridge>> = bridge.clone();
        handle.register_at(&bridge_dyn);

        let class_list_bridge = Rc::new(RefCell::new(ClassListBridge {
            state: Rc::clone(&state),
        }));
        let class_list_dyn: Rc<RefCell<dyn HostBridge>> = class_list_bridge.clone();
        class_list_handle.register_at(&class_list_dyn);
        let node_list_bridge = Rc::new(RefCell::new(NodeListBridge {
            state: Rc::clone(&state),
            dom_handle: handle,
            lists: Rc::clone(&node_lists),
        }));
        let node_list_dyn: Rc<RefCell<dyn HostBridge>> = node_list_bridge.clone();
        node_list_handle.register_at(&node_list_dyn);
        let style_bridge = Rc::new(RefCell::new(StyleBridge {
            state: Rc::clone(&state),
        }));
        let style_dyn: Rc<RefCell<dyn HostBridge>> = style_bridge.clone();
        style_handle.register_at(&style_dyn);
        let storage_bridge = Rc::new(RefCell::new(StorageBridge {
            state: Rc::clone(&state),
        }));
        let storage_dyn: Rc<RefCell<dyn HostBridge>> = storage_bridge.clone();
        storage_handle.register_at(&storage_dyn);
        let history_bridge = Rc::new(RefCell::new(HistoryBridge {
            state: Rc::clone(&state),
        }));
        let history_dyn: Rc<RefCell<dyn HostBridge>> = history_bridge.clone();
        history_handle.register_at(&history_dyn);
        let storage_bridge_dyn = Rc::clone(&storage_dyn);
        let history_bridge_dyn = Rc::clone(&history_dyn);
        let event_bridge = Rc::new(RefCell::new(EventBridge {
            state: Rc::clone(&state),
            dom_handle: handle,
            instances: Rc::clone(&event_instances),
        }));
        let event_dyn: Rc<RefCell<dyn HostBridge>> = event_bridge.clone();
        event_handle.register_at(&event_dyn);

        let mut runtime = JsRuntime::new();
        runtime.define_host_object("document", handle, DOCUMENT_METHODS, DOCUMENT_PROPERTIES);
        runtime.define_host_object(
            "__rustiumElement",
            handle,
            ELEMENT_METHODS,
            ELEMENT_PROPERTIES,
        );
        runtime.define_host_shape(class_list_handle, CLASS_LIST_METHODS, &[]);
        runtime.define_host_shape(node_list_handle, NODE_LIST_METHODS, NODE_LIST_PROPERTIES);
        runtime.define_host_shape(style_handle, STYLE_METHODS, STYLE_PROPERTY_NAMES);
        runtime.define_host_shape(event_handle, EVENT_METHODS, EVENT_PROPERTIES);
        // Storage/history surface (ADR-0064): one bridge, two area
        // ids; the shim publishes the standard global names.
        Self::define_storage_surface(&mut runtime, storage_handle, history_handle, STORAGE_SHIM)?;
        runtime.define_event_registrar(handle);
        runtime.define_timer_functions(handle);
        runtime.define_window("window");
        runtime.define_host_function("__rustiumLocationHref", 0, handle, "locationHref");
        runtime.define_host_function("__rustiumLocationNavigate", 1, handle, "locationNavigate");
        runtime.define_host_function("__rustiumHistoryPush", 2, handle, "historyPush");
        runtime.eval(LOCATION_SHIM).map_err(js_to_error)?;
        runtime.eval(STORAGE_SHIM).map_err(js_to_error)?;
        Ok(Self {
            runtime,
            state,
            bridge,
            class_list_bridge,
            node_list_bridge,
            event_bridge,
            style_bridge,
            fetch_bridge: None,
            storage_bridge: storage_bridge_dyn,
            history_bridge: history_bridge_dyn,
            handle,
            class_list_handle,
            node_list_handle,
            style_handle,
            event_handle,
            event_instances,
            next_event_id: Cell::new(1),
            clicks,
        })
    }

    /// Returns the underlying DOM state.
    #[must_use]
    pub const fn state(&self) -> &Rc<RefCell<DomState>> {
        &self.state
    }

    /// Sets the document URL used to resolve `location` and anchor
    /// references (ADR-0057).
    pub fn set_document_url(&mut self, url: Option<String>) {
        self.state.borrow_mut().document_url = url;
    }

    /// Sets the effective `<base href>` resolution base (ADR-0061).
    /// `location.href` still reports the document URL.
    pub fn set_document_base_url(&mut self, url: Option<String>) {
        self.state.borrow_mut().document_base_url = url;
    }

    /// Registers the storage and history host globals, their shapes and
    /// the shim exposing them under standard names (ADR-0064).
    /// `storage_handle` carries two target ids (0 = local, 1 =
    /// session); `history_handle` is read-only.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if the shim fails to evaluate.
    fn define_storage_surface(
        runtime: &mut JsRuntime,
        storage_handle: HostHandle,
        history_handle: HostHandle,
        shim: &str,
    ) -> Result<()> {
        runtime.define_host_shape(storage_handle, STORAGE_METHODS, STORAGE_PROPERTIES);
        runtime.define_host_shape(history_handle, HISTORY_METHODS, HISTORY_PROPERTIES);
        runtime.define_host_object(
            "__rustiumLocalStorage",
            storage_handle,
            STORAGE_METHODS,
            STORAGE_PROPERTIES,
        );
        runtime.define_host_object_with_id(
            "__rustiumSessionStorage",
            storage_handle,
            1,
            STORAGE_METHODS,
            STORAGE_PROPERTIES,
        );
        runtime.define_host_object(
            "__rustiumHistory",
            history_handle,
            HISTORY_METHODS,
            HISTORY_PROPERTIES,
        );
        runtime.eval(shim).map(|_| ()).map_err(js_to_error)
    }

    /// The current `localStorage` entries in insertion order, for
    /// carrying storage across same-origin navigations (ADR-0064).
    #[must_use]
    pub fn local_storage_entries(&self) -> Vec<(String, String)> {
        self.state.borrow().local_storage.clone()
    }

    /// Replaces `localStorage` with `entries` (navigation carry-over,
    /// ADR-0064). `sessionStorage` is deliberately not carried: the
    /// spec clears it on navigation.
    pub fn restore_local_storage(&mut self, entries: Vec<(String, String)>) {
        self.state.borrow_mut().local_storage = entries;
    }

    /// The value reported by `history.length` (ADR-0064).
    #[must_use]
    pub fn history_length(&self) -> usize {
        self.state.borrow().history_length
    }

    /// Sets the value reported by `history.length` (ADR-0064); the
    /// shell advances it on navigation.
    pub fn set_history_length(&mut self, length: usize) {
        self.state.borrow_mut().set_history_length(length);
    }

    /// Takes a navigation queued by a `location` assignment or an
    /// anchor default action, if any (ADR-0057).
    pub fn take_pending_navigation(&mut self) -> Option<String> {
        self.state.borrow_mut().pending_navigation.take()
    }

    /// Takes an URL recorded by `history.pushState`/`replaceState`
    /// (ADR-0065). The shell records it in its history stack and
    /// updates the reported URL without navigating.
    pub fn take_pending_history_push(&mut self) -> Option<String> {
        self.state.borrow_mut().pending_history_push.take()
    }

    /// Enables script `fetch()` backed by `host` (ADR-0057). The
    /// host performs requests synchronously; failures reject the
    /// returned promise.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if the shim cannot be installed.
    pub fn set_fetch_host(&mut self, host: Rc<dyn FetchHost>) -> Result<()> {
        let handle = HostHandle::reserve();
        let bridge: Rc<RefCell<dyn HostBridge>> = Rc::new(RefCell::new(FetchBridge { host }));
        handle.register_at(&bridge);
        // Strong keep-alive: the handle registry holds only a Weak.
        self.fetch_bridge = Some(bridge);
        self.runtime
            .define_host_function("__rustiumFetchSync", 4, handle, "fetchSync");
        self.runtime.eval(FETCH_SHIM).map_err(js_to_error)?;
        Ok(())
    }

    /// Installs ES module support (ADR-0067). `source_for` returns a
    /// module's source text and the specifiers it imports (resolved to
    /// absolute URLs by the host), which lets `eval_module` pre-load
    /// the graph before linking.
    ///
    /// # Errors
    /// Returns [`Error::Js`] when a module in `entry`'s graph fails to
    /// load, parse, link or evaluate. Scripts must still be enabled by
    /// the document policy.
    pub fn set_module_host(&mut self, source_for: ModuleSourceFn) {
        self.runtime
            .set_module_loader(Rc::new(move |specifier: &str| {
                source_for(specifier).map_err(JsError::new)
            }));
    }

    /// Evaluates `specifier` as an ES module entry point (ADR-0067).
    ///
    /// # Errors
    /// Returns [`Error::Js`] when modules are not installed, the graph
    /// is invalid, or a module throws (including CSP-blocked inline
    /// scripts, matching `execute`).
    pub fn execute_module(&mut self, specifier: &str) -> Result<()> {
        let policy = self.bridge.borrow().policy.clone();
        if !policy.csp.allows_inline_script(&policy.document) {
            return Err(Error::Js("blocked by CSP: inline script".to_owned()));
        }
        self.runtime
            .eval_module(specifier)
            .map(|_| ())
            .map_err(js_to_error)
    }

    /// Advances the virtual clock by `delta_ms` and fires due timers.
    ///
    /// Timers use a deterministic in-memory clock: no OS timer or thread
    /// is involved. Returns the number of fired callbacks.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if a timer callback throws.
    pub fn advance_time(&mut self, delta_ms: u64) -> Result<usize> {
        let due = self.state.borrow_mut().take_due_timers(delta_ms);
        let mut fired = 0;
        for timer in due {
            self.runtime
                .call_stored_callback(&timer.key, &[])
                .map_err(js_to_error)?;
            if let Some(interval) = timer.interval {
                self.state.borrow_mut().reschedule_timer(timer.id, interval);
            } else {
                self.runtime.remove_stored_callback(&timer.key);
            }
            fired += 1;
        }
        self.runtime.run_jobs().map_err(js_to_error)?;
        Ok(fired)
    }

    /// Current virtual-clock time in milliseconds (host timing sync,
    /// ADR-0055).
    #[must_use]
    pub fn virtual_now(&self) -> u64 {
        self.state.borrow().now_ms
    }

    /// Earliest pending timer deadline on the virtual clock, if
    /// any. Hosts use this to sleep until the next firing instead
    /// of busy-polling (ADR-0055).
    #[must_use]
    pub fn next_timer_deadline(&self) -> Option<u64> {
        self.state
            .borrow()
            .timers
            .iter()
            .map(|timer| timer.due)
            .min()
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
            let allowed = self.dispatch_event(click.target, &click.type_name)?;
            if allowed
                && click.type_name == "click"
                && let Some(url) = anchor_navigation(&self.state, click.target)
            {
                self.state.borrow_mut().pending_navigation = Some(url);
            }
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
        self.dispatch_internal(target, type_name, None)
    }

    /// Trusted host click: native activation (checkbox/radio) runs
    /// first, then the `click` event dispatches — the same default
    /// behavior scripted `.click()` applies (ADR-0056). Returns
    /// whether the default action is still allowed.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if a JS listener throws.
    pub fn host_click(&mut self, target: NodeId) -> Result<bool> {
        apply_click_activation(&self.state, target);
        let allowed = self.dispatch_event(target, "click")?;
        if allowed && let Some(url) = anchor_navigation(&self.state, target) {
            self.state.borrow_mut().pending_navigation = Some(url);
        }
        Ok(allowed)
    }

    /// Dispatches a `keydown` event carrying `key` (ADR-0055).
    /// Returns whether the default action is still allowed.
    ///
    /// # Errors
    /// Returns [`Error::Js`] if a JS listener throws.
    pub fn dispatch_key_event(&mut self, target: NodeId, key: &str) -> Result<bool> {
        self.dispatch_internal(target, "keydown", Some(key.to_owned()))
    }

    fn dispatch_internal(
        &mut self,
        target: NodeId,
        type_name: &str,
        key: Option<String>,
    ) -> Result<bool> {
        let Self {
            state,
            runtime,
            handle,
            event_handle,
            event_instances,
            next_event_id,
            ..
        } = self;
        let target_id = state.borrow_mut().handle_of(target);
        let this_value = Value::HostObject {
            handle: *handle,
            id: target_id,
        };
        let event_id = next_event_id.get();
        next_event_id.set(event_id + 1);
        event_instances.borrow_mut().insert(
            event_id,
            EventInstance {
                type_name: type_name.to_owned(),
                target,
                current_target: None,
                bubbles: true,
                cancelable: true,
                key,
                flags: EventFlags::default(),
            },
        );

        let mut event = Event::new(type_name);
        let mut hook_error: Option<Error> = None;
        let mut hook = |event: &mut Event, key: &str| {
            if hook_error.is_some() {
                return;
            }
            {
                let mut instances = event_instances.borrow_mut();
                if let Some(instance) = instances.get_mut(&event_id) {
                    instance.flags = event.flags();
                    instance.current_target = event.current_target();
                }
            }
            let event_value = Value::HostObject {
                handle: *event_handle,
                id: event_id,
            };
            if let Err(error) = runtime.call_object_method_with_this(
                "__rustiumEvents",
                key,
                &this_value,
                &[event_value],
            ) {
                hook_error = Some(js_to_error(error));
                event.stop_immediate_propagation();
                return;
            }
            let flags = event_instances
                .borrow()
                .get(&event_id)
                .map_or_else(EventFlags::default, |instance| instance.flags);
            event.set_flags(flags);
        };
        let (tree, events) = {
            let state = state.borrow();
            (state.tree.clone(), Rc::clone(&state.events))
        };
        let allowed = events
            .borrow_mut()
            .dispatch_with_scripts(&tree, target, &mut event, &mut hook);
        event_instances.borrow_mut().remove(&event_id);
        if let Some(error) = hook_error {
            return Err(error);
        }
        runtime.run_jobs().map_err(js_to_error)?;
        Ok(allowed)
    }

    /// Returns the tree after script execution (for the shell pipeline).
    #[must_use]
    pub fn tree(&self) -> Tree {
        self.state.borrow().tree.clone()
    }
}

// DOM counts and opaque ids are small sequence numbers far inside f64's
// exact-integer range; the casts are exact in practice.
#[allow(clippy::cast_precision_loss)]
fn count_to_number(value: usize) -> f64 {
    value as f64
}

#[allow(clippy::cast_precision_loss)]
fn id_to_number(value: u64) -> f64 {
    value as f64
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn number_to_id(value: f64) -> u64 {
    value.max(0.0) as u64
}

fn js_to_error(error: JsError) -> Error {
    Error::Js(error.message)
}

fn host_error(error: Error) -> JsError {
    match error {
        Error::Js(message) => JsError::new(message),
        other => JsError::new(other.to_string()),
    }
}

impl Drop for ScriptRuntime {
    fn drop(&mut self) {
        self.handle.unregister();
        self.class_list_handle.unregister();
        self.node_list_handle.unregister();
        self.style_handle.unregister();
        self.event_handle.unregister();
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
    fn document_element_collections_and_closest() {
        let mut runtime = runtime();
        runtime
            .execute(
                "if (document.documentElement === null) { throw new Error('documentElement'); } \
                 if (document.documentElement.tagName.toLowerCase() !== 'html') { \
                   throw new Error('documentElement tag'); } \
                 var target = document.getElementById('target'); \
                 target.setAttribute('class', 'note extra'); \
                 var byClass = document.getElementsByClassName('note'); \
                 if (byClass.length !== 1) { throw new Error('getElementsByClassName'); } \
                 var both = document.getElementsByClassName('note extra'); \
                 if (both.length !== 1) { throw new Error('multi-class'); } \
                 var byTag = document.getElementsByTagName('p'); \
                 if (byTag.length < 1) { throw new Error('getElementsByTagName'); } \
                 if (target.closest('body') === null) { throw new Error('closest body'); } \
                 if (target.closest('article') !== null) { throw new Error('closest miss'); }",
            )
            .expect("dom api script");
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
    fn class_list_add_remove_toggle_and_contains() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var el = document.getElementById('target'); \
                 el.classList.add('alpha'); \
                 if (!el.classList.contains('alpha')) { throw new Error('add failed'); } \
                 if (el.classList.toggle('beta') !== true) { throw new Error('toggle on'); } \
                 if (el.classList.toggle('beta') !== false) { throw new Error('toggle off'); } \
                 el.classList.remove('alpha'); \
                 if (el.className !== '') { throw new Error('remove failed: ' + el.className); }",
            )
            .expect("classList script");
    }

    #[test]
    fn children_is_a_static_node_list_with_index_access() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var p = document.getElementById('target'); \
                 p.appendChild(document.createElement('a')); \
                 p.appendChild(document.createElement('b')); \
                 var list = p.children; \
                 if (list.length !== 2) { throw new Error('length'); } \
                 if (list.item(0).tagName !== 'A') { throw new Error('item'); } \
                 if (list[1].tagName !== 'B') { throw new Error('index'); } \
                 p.appendChild(document.createElement('i')); \
                 if (list.length !== 2) { throw new Error('NodeList must be static'); }",
            )
            .expect("children script");
    }

    #[test]
    fn insert_before_and_remove_mutate_the_dom() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var p = document.getElementById('target'); \
                 var a = document.createElement('a'); var b = document.createElement('b'); \
                 p.appendChild(b); p.insertBefore(a, b); \
                 if (p.children.item(0).tagName !== 'A') { throw new Error('order'); } \
                 a.remove(); \
                 if (p.children.length !== 1) { throw new Error('remove'); }",
            )
            .expect("mutation script");
    }

    #[test]
    fn insert_before_rejects_cycles() {
        let mut runtime = runtime();
        let error = runtime
            .execute(
                "var p = document.getElementById('target'); \
                 p.insertBefore(p, document.createElement('a'));",
            )
            .unwrap_err();
        assert!(error.to_string().contains("cycle"), "{error}");
    }

    #[test]
    fn script_listener_receives_an_event_object() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var p = document.getElementById('target'); \
                 p.addEventListener('click', function (e) { \
                   if (e.type !== 'click') { throw new Error('type'); } \
                   if (e.target.tagName !== 'P') { throw new Error('target'); } \
                   if (e.currentTarget.tagName !== 'P') { throw new Error('currentTarget'); } \
                   if (e.bubbles !== true || e.cancelable !== true) { throw new Error('flags'); } \
                   window.__seen = e; \
                 }); \
                 p.click();",
            )
            .expect("listener script");
    }

    #[test]
    fn keydown_listener_receives_key_property() {
        let mut runtime = runtime();
        runtime
            .execute(
                "document.getElementById('target').addEventListener('keydown', \
                 function (e) { \
                   if (e.type !== 'keydown') { throw new Error('type'); } \
                   if (e.key !== 'a') { throw new Error('key:' + e.key); } \
                 });",
            )
            .expect("registration");
        let target = find_target(&runtime.tree());
        assert!(runtime.dispatch_key_event(target, "a").expect("dispatch"));
    }

    struct FakeFetchHost;

    impl FetchHost for FakeFetchHost {
        fn fetch(&self, request: &FetchRequest) -> std::result::Result<FetchResponseData, String> {
            assert_eq!(request.url, "https://api.example/data");
            Ok(FetchResponseData {
                status: 200,
                url: request.url.clone(),
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: br#"{"msg":"hello"}"#.to_vec(),
            })
        }
    }

    #[test]
    fn fetch_json_round_trip_through_promise_chain() {
        let mut runtime = runtime();
        runtime
            .set_fetch_host(Rc::new(FakeFetchHost))
            .expect("fetch host");
        runtime
            .execute(
                "fetch('https://api.example/data')\
             .then(function (r) { return r.json(); })\
             .then(function (j) { \
               document.getElementById('target').textContent = j.msg; \
             });",
            )
            .expect("fetch script");
        runtime
            .execute(
                "if (document.getElementById('target').textContent !== 'hello') \
                 { throw new Error('fetch json'); }",
            )
            .expect("json landed in the DOM");
    }

    #[test]
    fn location_href_assignment_queues_resolved_navigation() {
        let mut runtime = runtime();
        runtime.set_document_url(Some("https://example.com/a/b.html".to_owned()));
        runtime.execute("location.href = '/c';").expect("script");
        assert_eq!(
            runtime.take_pending_navigation(),
            Some("https://example.com/c".to_owned())
        );
        assert_eq!(runtime.take_pending_navigation(), None);
    }

    #[test]
    fn location_assignment_resolves_against_document_base_url() {
        let mut runtime = runtime();
        runtime.set_document_url(Some("https://example.com/a/b.html".to_owned()));
        runtime.set_document_base_url(Some("https://example.com/other/".to_owned()));
        runtime.execute("location.href = 'c';").expect("script");
        assert_eq!(
            runtime.take_pending_navigation(),
            Some("https://example.com/other/c".to_owned())
        );
        // The getter still reports the document URL, not the base.
        runtime
            .execute(
                "if (location.href !== 'https://example.com/a/b.html') \
                 { throw new Error('href reports document url'); }",
            )
            .expect("href getter");
    }

    #[test]
    fn push_state_records_url_without_navigation() {
        let mut runtime = runtime();
        runtime.set_document_url(Some("https://example.com/app/page".to_owned()));
        runtime
            .execute("history.pushState({page: 2}, '', '/app/next');")
            .expect("pushState");
        assert_eq!(
            runtime.take_pending_history_push(),
            Some("https://example.com/app/next".to_owned())
        );
        assert_eq!(runtime.take_pending_navigation(), None);
        runtime
            .execute(
                "if (location.href !== 'https://example.com/app/next') \
                 { throw new Error('pushState must update location.href'); }",
            )
            .expect("href updated");
        runtime
            .execute("history.replaceState(null, '', '/app/final');")
            .expect("replaceState");
        assert_eq!(
            runtime.take_pending_history_push(),
            Some("https://example.com/app/final".to_owned())
        );
        // Navigation methods remain loudly absent (a TypeError, not a
        // silent no-op).
        let error = runtime.execute("history.back();").unwrap_err();
        assert!(error.to_string().contains("callable"), "{error}");
    }

    #[test]
    fn storage_areas_are_separate_ordered_and_quota_bounded() {
        let mut runtime = runtime();
        runtime
            .execute(
                "localStorage.setItem('a', '1'); \
                 localStorage.setItem('b', '2'); \
                 sessionStorage.setItem('a', 'session'); \
                 if (localStorage.length !== 2) { throw new Error('local length'); } \
                 if (sessionStorage.length !== 1) { throw new Error('session length'); } \
                 if (sessionStorage.getItem('a') !== 'session') { throw new Error('areas leak'); } \
                 if (localStorage.key(0) !== 'a' || localStorage.key(1) !== 'b') { \
                   throw new Error('insertion order'); } \
                 if (localStorage.key(9) !== null) { throw new Error('out of range key'); }",
            )
            .expect("storage basics");
        runtime
            .execute("localStorage.setItem('a', '3');")
            .expect("replace");
        assert_eq!(
            runtime
                .state
                .borrow()
                .storage_entry(StorageKind::Local, "a"),
            Some("3".to_owned())
        );
        assert_eq!(
            runtime.state.borrow().local_storage.len(),
            2,
            "replacing must not add an entry"
        );
        runtime
            .execute("localStorage.removeItem('a'); localStorage.clear();")
            .expect("removal");
        assert_eq!(
            runtime.state.borrow().local_storage,
            Vec::<(String, String)>::new()
        );
        assert_eq!(
            runtime.state.borrow().session_storage.len(),
            1,
            "clearing one area must not touch the other"
        );
        // Quota: a single oversized value fails loudly.
        let oversized = "x".repeat(5 * 1024 * 1024 + 1);
        let result = runtime.execute(&format!("localStorage.setItem('big', '{oversized}');"));
        assert!(
            result.is_err_and(|error| error.to_string().contains("QuotaExceeded")),
            "oversized write must fail with a quota error"
        );
    }

    #[test]
    fn history_length_is_reported_and_state_is_null() {
        let mut runtime = runtime();
        runtime.set_history_length(3);
        runtime
            .execute(
                "if (history.length !== 3) { throw new Error('length'); } \
                 if (history.state !== null) { throw new Error('state'); }",
            )
            .expect("history surface");
    }

    #[test]
    fn anchor_click_queues_navigation_unless_prevented() {
        let mut tree = Tree::new();
        let html = tree.create_element("html", Vec::new());
        let body = tree.create_element("body", Vec::new());
        let anchor = tree.create_element(
            "a",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "href".to_owned(),
                value: "/next".to_owned(),
            }],
        );
        tree.append(tree.document(), html);
        tree.append(html, body);
        tree.append(body, anchor);
        let state = Rc::new(RefCell::new(DomState::new(tree)));
        let mut runtime = ScriptRuntime::new(state).expect("runtime");
        runtime.set_document_url(Some("https://example.com/dir/page".to_owned()));
        let allowed = runtime.host_click(anchor).expect("host click");
        assert!(allowed);
        assert_eq!(
            runtime.take_pending_navigation(),
            Some("https://example.com/next".to_owned())
        );
        // Prevented clicks queue nothing.
        runtime
            .execute(
                "document.querySelector('a').addEventListener('click', \
                 function (e) { e.preventDefault(); });",
            )
            .expect("registration");
        let allowed = runtime.host_click(anchor).expect("host click");
        assert!(!allowed);
        assert_eq!(runtime.take_pending_navigation(), None);
    }

    #[test]
    fn prevent_default_from_script_is_reported() {
        let mut runtime = runtime();
        runtime
            .execute(
                "document.getElementById('target').addEventListener('click', \
                 function (e) { e.preventDefault(); \
                   if (e.defaultPrevented !== true) { throw new Error('flag'); } \
                 });",
            )
            .expect("registration");
        let target = find_target(&runtime.tree());
        assert!(!runtime.dispatch_event(target, "click").expect("dispatch"));
    }

    #[test]
    fn stop_propagation_from_script_halts_the_path() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var order = []; \
                 var body = document.querySelector('body'); \
                 var p = document.getElementById('target'); \
                 body.addEventListener('click', function () { order.push('body'); }); \
                 p.addEventListener('click', function (e) { order.push('target'); \
                   e.stopPropagation(); }); \
                 p.click();",
            )
            .expect("propagation script");
        runtime
            .execute(
                "if (order.join(',') !== 'target') { \
                       throw new Error('propagated: ' + order.join(',')); }",
            )
            .expect("propagation assertion");
    }

    #[test]
    fn stop_immediate_propagation_skips_later_listeners() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var hits = 0; var p = document.getElementById('target'); \
                 p.addEventListener('click', function (e) { hits++; \
                   e.stopImmediatePropagation(); }); \
                 p.addEventListener('click', function () { hits += 10; }); \
                 p.click();",
            )
            .expect("immediate propagation script");
        runtime
            .execute("if (hits !== 1) { throw new Error('hits=' + hits); }")
            .expect("immediate propagation assertion");
    }

    #[test]
    fn style_bridge_reads_and_writes_inline_declarations() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var el = document.getElementById('target'); \
                 el.style.color = 'red'; \
                 if (el.style.color !== 'red') { throw new Error('getter'); } \
                 if (el.style.getPropertyValue('color') !== 'red') { throw new Error('getPropertyValue'); } \
                 el.style.setProperty('width', '12px'); \
                 if (el.style.width !== '12px') { throw new Error('setProperty'); } \
                 el.style.removeProperty('color'); \
                 if (el.style.color !== '') { throw new Error('removeProperty'); }",
            )
            .expect("style script");
        let tree = runtime.tree();
        let style = tree
            .attribute(find_target(&tree), "style")
            .expect("inline style attribute");
        assert!(style.contains("width: 12px"), "{style}");
        assert!(!style.contains("color"), "{style}");
    }

    #[test]
    fn unknown_method_fails_loudly() {
        let mut runtime = runtime();
        let error = runtime
            .execute("document.getElementsByName('x')")
            .unwrap_err();
        assert_ne!(error.to_string(), "");
    }

    #[test]
    fn set_timeout_fires_on_the_virtual_clock() {
        let mut runtime = runtime();
        runtime
            .execute("var hits = 0; setTimeout(function () { hits++; }, 10);")
            .expect("schedule");
        assert_eq!(runtime.advance_time(9).expect("advance"), 0);
        assert_eq!(runtime.advance_time(1).expect("advance"), 1);
        runtime
            .execute("if (hits !== 1) { throw new Error('timeout did not fire'); }")
            .expect("timer ran");
        assert_eq!(runtime.advance_time(100).expect("advance"), 0);
    }

    #[test]
    fn interval_fires_repeatedly_and_can_be_cleared() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var ticks = 0; var id = setInterval(function () { ticks++; }, 5); \
                 if (typeof id !== 'number') { throw new Error('missing id'); }",
            )
            .expect("schedule");
        assert_eq!(runtime.advance_time(5).expect("advance"), 1);
        assert_eq!(runtime.advance_time(5).expect("advance"), 1);
        runtime.execute("clearInterval(id);").expect("cancel");
        assert_eq!(runtime.advance_time(50).expect("advance"), 0);
        runtime
            .execute("if (ticks !== 2) { throw new Error('unexpected ticks'); }")
            .expect("two ticks");
    }

    #[test]
    fn clear_timeout_cancels_before_firing() {
        let mut runtime = runtime();
        runtime
            .execute(
                "var hits = 0; var id = setTimeout(function () { hits++; }, 20); \
                 clearTimeout(id);",
            )
            .expect("schedule and cancel");
        assert_eq!(runtime.advance_time(100).expect("advance"), 0);
        runtime
            .execute("if (hits !== 0) { throw new Error('cancelled timer fired'); }")
            .expect("cancelled");
    }
}
