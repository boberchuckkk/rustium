//! The DOM event target model.
//!
//! Phase 2 implements the event *model* without any script execution:
//! listeners are Rust closures registered per node, and events propagate
//! along the capture/bubble phases through the DOM tree. The script
//! bindings (Phase 5+) will dispatch these same events from
//! `rustium-webapi`.
//!
//! Ownership note: the DOM specification ties listeners to nodes; here
//! they live in an [`EventRegistry`] keyed by [`NodeId`]. The registry is
//! created alongside the tree by the page lifecycle (later `rustium-shell`),
//! which keeps the arena [`Tree`] cloneable and debug-printable while
//! giving the same observable behavior.

use std::collections::HashMap;

use crate::{NodeId, NodeKind, Tree};

/// One dispatched event.
#[derive(Debug, Clone)]
pub struct Event {
    /// The event type name (e.g. `click`, `load`); the dispatch path
    /// only invokes listeners registered for this type.
    pub type_name: String,
    /// Whether the event bubbles up from the target to the ancestors.
    pub bubbles: bool,
    /// Whether `prevent_default` has meaning for this event.
    pub cancelable: bool,
    /// The node the event was dispatched on.
    target: Option<NodeId>,
    /// The node whose listeners are currently running.
    current_target: Option<NodeId>,
    /// The dispatch phase (capture or bubble).
    phase: Option<Phase>,
    /// Propagation and cancellation state flags.
    flags: EventFlags,
}

/// Propagation and default-action state of an in-flight event.
///
/// Public so the script bridge can snapshot it, let a JS listener mutate
/// it, and apply the result back before the next listener runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventFlags {
    /// Whether propagation to the next node is stopped.
    pub propagation_stopped: bool,
    /// Whether remaining listeners on the current node are skipped.
    pub immediate_propagation_stopped: bool,
    /// Whether the default action was prevented.
    pub default_prevented: bool,
}

/// The phase of an in-flight event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Capturing: from the root down to the target (inclusive).
    Capturing,
    /// Bubbling: from the target up to the root (inclusive).
    Bubbling,
}

impl Event {
    /// Creates a new event of `type_name`.
    #[must_use]
    pub fn new(type_name: impl Into<String>) -> Self {
        Self {
            type_name: type_name.into(),
            bubbles: true,
            cancelable: true,
            target: None,
            current_target: None,
            phase: None,
            flags: EventFlags::default(),
        }
    }

    /// The node the event was dispatched on, if it is dispatching.
    #[must_use]
    pub const fn target(&self) -> Option<NodeId> {
        self.target
    }

    /// The node whose listeners are currently running.
    #[must_use]
    pub const fn current_target(&self) -> Option<NodeId> {
        self.current_target
    }

    /// The current dispatch phase, if the event is dispatching.
    #[must_use]
    pub const fn phase(&self) -> Option<Phase> {
        self.phase
    }

    /// Stops the event from moving to the next node in the path.
    pub fn stop_propagation(&mut self) {
        self.flags.propagation_stopped = true;
    }

    /// Stops even the remaining listeners on the current node.
    pub fn stop_immediate_propagation(&mut self) {
        self.flags.immediate_propagation_stopped = true;
        self.stop_propagation();
    }

    /// Cancels the event's default action (meaningful for `cancelable`
    /// events only).
    pub fn prevent_default(&mut self) {
        if self.cancelable {
            self.flags.default_prevented = true;
        }
    }

    /// Whether the default action was prevented.
    #[must_use]
    pub const fn default_prevented(&self) -> bool {
        self.flags.default_prevented
    }

    /// Snapshots the propagation/cancellation flags for the script bridge.
    #[must_use]
    pub const fn flags(&self) -> EventFlags {
        self.flags
    }

    /// Applies flags mutated by a script listener.
    pub fn set_flags(&mut self, flags: EventFlags) {
        self.flags = flags;
    }
}

/// A handle to a registered listener, returned by
/// [`EventRegistry::add_listener`] for removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListenerId(u64);

/// A listener callback. Receives the event mutably so it can call
/// `stop_propagation`/`prevent_default` (the DOM's `Event` is the same
/// object listeners see).
pub type Listener = Box<dyn FnMut(&mut Event)>;

/// Distinguishes Rust listeners from script listeners. Script listeners
/// are invoked synchronously by `dispatch_with_scripts` so their
/// `stopPropagation`/`preventDefault` calls affect later listeners.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ListenerKind {
    /// An in-process Rust closure.
    Rust,
    /// A script callback stored under this key by the Web API bridge.
    Script(String),
}

/// Listener registration keyed by node.
#[derive(Default)]
pub struct EventRegistry {
    /// Dispatch metadata per node (the callbacks themselves live in
    /// [`EventRegistry::callbacks`] keyed by id, because they are not
    /// `Debug`-printable).
    listeners: HashMap<NodeId, Vec<RegisteredListener>>,
    /// Callback storage keyed by (node, listener id).
    callbacks: HashMap<(NodeId, ListenerId), Listener>,
    next_id: u64,
}

/// Dispatch metadata for one registration.
#[derive(Debug)]
struct RegisteredListener {
    id: ListenerId,
    type_name: String,
    capture: bool,
    kind: ListenerKind,
}

impl EventRegistry {
    /// Registers `listener` for events of `type_name` on `target`.
    pub fn add_listener(
        &mut self,
        target: NodeId,
        type_name: &str,
        capture: bool,
        listener: Listener,
    ) -> ListenerId {
        let id = ListenerId(self.next_id);
        self.next_id += 1;
        self.listeners
            .entry(target)
            .or_default()
            .push(RegisteredListener {
                id,
                type_name: type_name.to_string(),
                capture,
                kind: ListenerKind::Rust,
            });
        self.callbacks.insert((target, id), listener);
        id
    }

    /// Registers a script listener. The callback itself is stored by the
    /// Web API bridge; `dispatch_with_scripts` invokes it by `key`.
    #[must_use]
    pub fn add_script_listener(
        &mut self,
        target: NodeId,
        type_name: &str,
        capture: bool,
        key: impl Into<String>,
    ) -> ListenerId {
        let id = ListenerId(self.next_id);
        self.next_id += 1;
        self.listeners
            .entry(target)
            .or_default()
            .push(RegisteredListener {
                id,
                type_name: type_name.to_owned(),
                capture,
                kind: ListenerKind::Script(key.into()),
            });
        id
    }

    /// Removes a previously registered listener.
    pub fn remove_listener(&mut self, target: NodeId, id: ListenerId) -> bool {
        let Some(entries) = self.listeners.get_mut(&target) else {
            return false;
        };
        let before = entries.len();
        entries.retain(|entry| entry.id != id);
        let removed = entries.len() < before;
        if entries.is_empty() {
            self.listeners.remove(&target);
        }
        self.callbacks.remove(&(target, id));
        removed
    }

    /// The capture/bubble path for `target` (exclusive of the document
    /// node, inclusive of the target): capture order is root-first,
    /// bubble order is target-first.
    fn propagation_path(tree: &Tree, target: NodeId) -> Vec<NodeId> {
        let mut path = vec![target];
        let mut current = target;
        while let Some(parent) = tree.parent(current) {
            if matches!(tree.kind(parent), NodeKind::Document) {
                break;
            }
            path.push(parent);
            current = parent;
        }
        path
    }

    /// Dispatches `event` on `target` through the DOM's two phases and
    /// returns whether the default action is still allowed.
    ///
    /// Nodes on the path that are no longer attached to the tree are
    /// skipped (they cannot be reached by propagation).
    pub fn dispatch(&mut self, tree: &Tree, target: NodeId, event: &mut Event) -> bool {
        self.dispatch_impl(tree, target, event, &mut |_, _| {})
    }

    /// Like [`Self::dispatch`], but invokes script listeners through
    /// `hook` at their exact place in the propagation path. The hook can
    /// mutate `event` flags, so `stopPropagation` and `preventDefault`
    /// affect later listeners and the returned value.
    pub fn dispatch_with_scripts(
        &mut self,
        tree: &Tree,
        target: NodeId,
        event: &mut Event,
        hook: &mut impl FnMut(&mut Event, &str),
    ) -> bool {
        self.dispatch_impl(tree, target, event, hook)
    }

    fn dispatch_impl(
        &mut self,
        tree: &Tree,
        target: NodeId,
        event: &mut Event,
        hook: &mut impl FnMut(&mut Event, &str),
    ) -> bool {
        event.target = Some(target);
        let path = Self::propagation_path(tree, target);

        event.phase = Some(Phase::Capturing);
        let mut order: Vec<(NodeId, Phase)> = path
            .iter()
            .rev()
            .map(|&node| (node, Phase::Capturing))
            .collect();
        if event.bubbles {
            order.extend(path.iter().map(|&node| (node, Phase::Bubbling)));
        } else {
            order.push((target, Phase::Bubbling));
        }

        for (node, phase) in order {
            if event.flags.propagation_stopped {
                break;
            }
            event.phase = Some(phase);
            event.current_target = Some(node);
            let matching: Vec<(ListenerId, ListenerKind)> = self
                .listeners
                .get(&node)
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|entry| {
                            entry.type_name == event.type_name
                                && entry.capture == (phase == Phase::Capturing)
                        })
                        .map(|entry| (entry.id, entry.kind.clone()))
                        .collect()
                })
                .unwrap_or_default();
            for (id, kind) in matching {
                if event.flags.immediate_propagation_stopped {
                    break;
                }
                match kind {
                    ListenerKind::Script(key) => hook(event, &key),
                    ListenerKind::Rust => {
                        let Some(listener) = self.callbacks.get_mut(&(node, id)) else {
                            continue;
                        };
                        listener(event);
                    }
                }
            }
        }

        event.current_target = None;
        !event.flags.default_prevented
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Log = Rc<RefCell<Vec<String>>>;

    /// Builds `document > html > body > p`, all attached.
    fn tree_with_path() -> (Tree, NodeId, NodeId, NodeId) {
        let mut tree = Tree::new();
        let html = tree.create_element("html", Vec::new());
        let body = tree.create_element("body", Vec::new());
        let p = tree.create_element("p", Vec::new());
        tree.append(tree.document(), html);
        tree.append(html, body);
        tree.append(body, p);
        (tree, html, body, p)
    }

    /// A listener that appends `tag` + the current phase to `log`.
    fn logger(log: &Log, tag: &'static str) -> Listener {
        let log = Rc::clone(log);
        Box::new(move |event: &mut Event| {
            let phase = match event.phase() {
                Some(Phase::Capturing) => "capture",
                Some(Phase::Bubbling) => "bubble",
                None => "?",
            };
            log.borrow_mut().push(format!("{tag}/{phase}"));
        })
    }

    #[test]
    fn capture_then_bubble_order() {
        let (tree, _html, body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        // Capture and bubble listeners on both ancestors and target.
        registry.add_listener(body, "click", true, logger(&log, "body"));
        registry.add_listener(p, "click", true, logger(&log, "p"));
        registry.add_listener(body, "click", false, logger(&log, "body"));
        registry.add_listener(p, "click", false, logger(&log, "p"));

        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        // Capture: root-first (body, then p); bubble: target-first.
        assert_eq!(
            log.borrow().clone(),
            vec!["body/capture", "p/capture", "p/bubble", "body/bubble"]
        );
    }

    #[test]
    fn capture_flag_selects_the_phase() {
        let (tree, _html, body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        registry.add_listener(body, "click", true, logger(&log, "body"));
        registry.add_listener(p, "click", false, logger(&log, "p"));

        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        assert_eq!(log.borrow().clone(), vec!["body/capture", "p/bubble"]);
    }

    #[test]
    fn stop_propagation_halts_the_path() {
        let (tree, _html, body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        {
            let log = Rc::clone(&log);
            registry.add_listener(
                p,
                "click",
                false,
                Box::new(move |event: &mut Event| {
                    log.borrow_mut().push("p".into());
                    event.stop_propagation();
                }),
            );
        }
        registry.add_listener(body, "click", false, logger(&log, "body"));

        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        assert_eq!(log.borrow().clone(), vec!["p"]);
    }

    #[test]
    fn stop_immediate_propagation_halts_same_node_listeners() {
        let (tree, _html, _body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        {
            let log = Rc::clone(&log);
            registry.add_listener(
                p,
                "click",
                false,
                Box::new(move |event: &mut Event| {
                    log.borrow_mut().push("first".into());
                    event.stop_immediate_propagation();
                }),
            );
        }
        registry.add_listener(p, "click", false, logger(&log, "second"));

        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        assert_eq!(log.borrow().clone(), vec!["first"]);
    }

    #[test]
    fn non_bubbling_events_reach_the_target_only() {
        let (tree, _html, body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        registry.add_listener(body, "focus", false, logger(&log, "body"));
        registry.add_listener(p, "focus", false, logger(&log, "p"));

        let mut event = Event::new("focus");
        event.bubbles = false;
        registry.dispatch(&tree, p, &mut event);
        // The target listener runs in the bubble phase even for
        // non-bubbling events; ancestors never see it.
        assert_eq!(log.borrow().clone(), vec!["p/bubble"]);
    }

    #[test]
    fn prevent_default_is_reported() {
        let (tree, _html, _body, p) = tree_with_path();
        let mut registry = EventRegistry::default();
        registry.add_listener(
            p,
            "submit",
            false,
            Box::new(|event: &mut Event| event.prevent_default()),
        );

        let mut event = Event::new("submit");
        assert!(!registry.dispatch(&tree, p, &mut event));

        // Non-cancelable events cannot be prevented.
        registry.add_listener(
            p,
            "load",
            false,
            Box::new(|event: &mut Event| event.prevent_default()),
        );
        let mut event = Event::new("load");
        event.cancelable = false;
        assert!(registry.dispatch(&tree, p, &mut event));
    }

    #[test]
    fn listeners_can_be_removed() {
        let (tree, _html, _body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        let id = registry.add_listener(p, "click", false, logger(&log, "p"));

        assert!(registry.remove_listener(p, id));
        assert!(!registry.remove_listener(p, id));

        // After removal, dispatching reaches no listeners.
        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        assert!(log.borrow().is_empty());

        // A newly registered listener still fires.
        registry.add_listener(p, "click", false, logger(&log, "fresh"));
        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        assert_eq!(log.borrow().clone(), vec!["fresh/bubble"]);
    }

    #[test]
    fn target_and_current_target_are_set() {
        let (tree, _html, _body, p) = tree_with_path();
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        registry.add_listener(p, "click", false, {
            let log = Rc::clone(&log);
            Box::new(move |event: &mut Event| {
                log.borrow_mut().push(format!(
                    "target={:?} current={:?}",
                    event.target(),
                    event.current_target()
                ));
            })
        });

        let mut event = Event::new("click");
        registry.dispatch(&tree, p, &mut event);
        // The log records `Option<NodeId>` debug output; both are `Some(p)`.
        assert_eq!(
            log.borrow().clone(),
            vec![format!("target={:?} current={:?}", Some(p), Some(p))]
        );
    }

    #[test]
    fn detached_target_gets_only_its_own_listeners() {
        let (mut tree, html, _body, _p) = tree_with_path();
        let orphan = tree.create_element("div", Vec::new());
        let log: Log = Rc::default();
        let mut registry = EventRegistry::default();
        registry.add_listener(html, "click", false, logger(&log, "html"));
        registry.add_listener(orphan, "click", false, logger(&log, "orphan"));

        let mut event = Event::new("click");
        registry.dispatch(&tree, orphan, &mut event);
        assert_eq!(log.borrow().clone(), vec!["orphan/bubble"]);
    }
}
