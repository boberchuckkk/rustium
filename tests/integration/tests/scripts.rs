//! Phase 6 integration gate: scriptable sample pages (ADR-0012).
//! Inline scripts mutate the DOM and register event handlers; the DOM's
//! capture/bubble dispatch drives the JS callback, and the mutated tree
//! reaches the display list.

use std::cell::RefCell;
use std::rc::Rc;

use rustium_dom::{NodeKind, Tree};
use rustium_html::parse_document;
use rustium_webapi::{DomState, ScriptRuntime};

/// Pulls the text of every inline `<script>` out of a parsed tree.
fn scripts(tree: &Tree) -> Vec<String> {
    tree.descendants(tree.document())
        .filter(|&node| {
            tree.element(node)
                .is_some_and(|element| element.local_name == "script")
        })
        .map(|node| {
            tree.children(node)
                .iter()
                .filter_map(|&child| match tree.kind(child) {
                    NodeKind::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

fn find_by_id(tree: &Tree, wanted: &str) -> rustium_dom::NodeId {
    tree.descendants(tree.document())
        .find(|&node| tree.attribute(node, "id") == Some(wanted))
        .expect("fixture node")
}

fn text_of(tree: &Tree, node: rustium_dom::NodeId) -> String {
    tree.descendants(node)
        .filter_map(|child| match tree.kind(child) {
            NodeKind::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn scripted_fixture_runs_scripts_and_event_handlers() {
    let html = include_str!("../fixtures/scripted.html");
    let parsed = parse_document(html).expect("parse fixture");
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let mut runtime = ScriptRuntime::new(Rc::clone(&state)).expect("script runtime");
    for source in scripts(&parsed.tree) {
        runtime.execute(&source).expect("inline script");
    }

    // Initial script mutation is visible in the DOM.
    let target = find_by_id(&state.borrow().tree, "target");
    assert_eq!(text_of(&state.borrow().tree, target), "changed by script");

    // Dispatching a click through the DOM registry invokes the JS
    // listener, which mutates the same node and its class attribute.
    let button = find_by_id(&state.borrow().tree, "button");
    runtime
        .dispatch_event(button, "click")
        .expect("click event");
    let tree = state.borrow().tree.clone();
    assert_eq!(text_of(&tree, target), "clicked by script");
    assert_eq!(tree.attribute(target, "class"), Some("hit"));
}

#[test]
fn scripted_click_mutates_dom_and_display_list() {
    let html = "<!DOCTYPE html><html><body>\
        <button id=\"go\">Go</button><p id=\"status\">idle</p>\
        <script>document.getElementById('go').addEventListener('click', function () { \
            document.getElementById('status').textContent = 'clicked'; \
        }); document.getElementById('go').click();</script>\
        </body></html>";
    let parsed = parse_document(html).expect("parse");
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let mut runtime = ScriptRuntime::new(state).expect("runtime");
    for source in scripts(&parsed.tree) {
        runtime.execute(&source).expect("script");
    }
    let tree = runtime.tree();
    let status = find_by_id(&tree, "status");
    assert_eq!(text_of(&tree, status), "clicked");
}

#[test]
fn script_errors_do_not_stop_later_scripts() {
    let html = "<!DOCTYPE html><html><body>\
        <p id=\"target\">before</p>\
        <script>null.field;</script>\
        <script>document.getElementById('target').textContent = 'after';</script>\
        </body></html>";
    let parsed = parse_document(html).expect("parse");
    let state = Rc::new(RefCell::new(DomState::new(parsed.tree.clone())));
    let mut runtime = ScriptRuntime::new(Rc::clone(&state)).expect("runtime");
    let mut errors = 0;
    for source in scripts(&parsed.tree) {
        if runtime.execute(&source).is_err() {
            errors += 1;
        }
    }
    assert_eq!(errors, 1);
    let tree = state.borrow().tree.clone();
    assert_eq!(text_of(&tree, find_by_id(&tree, "target")), "after");
}
