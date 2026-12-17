//! `rustium-js` — JavaScript integration behind an abstraction layer.
//!
//! This crate owns the script runtime of the engine (ADR-0003,
//! ADR-0012). It hides `boa_engine` behind engine-neutral types: no
//! other crate sees a Boa type, and no `unsafe` is used anywhere in
//! this crate — host functions use Boa's safe `from_copy_closure`
//! constructor only.
//!
//! **Owns**
//! - Runtime lifecycle (one runtime = one isolated realm per browsing
//!   context group), value conversion, host object/function
//!   registration, exception translation, job queue pumping.
//!
//! **Non-goals**
//! - Implementing an interpreter from scratch; defining the Web API
//!   surface (that is `rustium-webapi`).
//!
//! Host objects are backed by a [`HostBridge`]: an opaque Rust object
//! registered in a thread-local table under a numeric
//! [`HostHandle`]. Native functions capture only `Copy` data (the
//! handle and method names), so no GC-traced or `unsafe` closure is
//! needed. Host state lives in Rust, not in Boa's heap.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::rc::{Rc, Weak};

use boa_engine::{
    Context, JsNativeError, JsString, JsValue as BoaValue, NativeFunction, Source, js_string,
    module::{Module, ModuleLoader, ModuleRequest, Referrer},
    object::ObjectInitializer,
    property::Attribute,
    vm::RuntimeLimits,
};

/// Version of the `rustium-js` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An engine-neutral error raised by script execution or a host bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsError {
    /// Human-readable message; script exceptions include their name and
    /// source location when Boa reports one.
    pub message: String,
}

impl JsError {
    /// Creates an error with `message`.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for JsError {}

/// Default number of loop iterations allowed per script evaluation.
///
/// Finite by design: an unbounded loop in hostile input must not be able
/// to occupy the engine thread forever (ADR-0032).
pub const DEFAULT_LOOP_ITERATION_LIMIT: u64 = 1_000_000;
/// Default recursion depth; kept from Boa's own safe default.
pub const DEFAULT_RECURSION_LIMIT: usize = 512;
/// Default value-stack size; kept from Boa's own safe default.
pub const DEFAULT_STACK_SIZE_LIMIT: usize = 1024 * 10;
/// Default exception backtrace depth; kept from Boa's own safe default.
pub const DEFAULT_BACKTRACE_LIMIT: usize = 50;

/// Engine-neutral execution limits for one script runtime.
///
/// These are **cooperative VM limits**, not a preemptive watchdog: they
/// are checked by the engine while bytecode executes and are reported as
/// an error through [`JsError`]. No thread is spawned or terminated
/// (ADR-0032).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsLimits {
    /// Maximum loop iterations per evaluation.
    pub loop_iteration_limit: u64,
    /// Maximum call depth, including nested host calls.
    pub recursion_limit: usize,
    /// Maximum value-stack entries.
    pub stack_size_limit: usize,
    /// Maximum backtrace frames recorded for an exception.
    pub backtrace_limit: usize,
}

impl Default for JsLimits {
    fn default() -> Self {
        Self {
            loop_iteration_limit: DEFAULT_LOOP_ITERATION_LIMIT,
            recursion_limit: DEFAULT_RECURSION_LIMIT,
            stack_size_limit: DEFAULT_STACK_SIZE_LIMIT,
            backtrace_limit: DEFAULT_BACKTRACE_LIMIT,
        }
    }
}

impl JsLimits {
    /// Builds limits with a custom iteration budget and the safe defaults
    /// for the other fields.
    #[must_use]
    pub const fn with_loop_iteration_limit(loop_iteration_limit: u64) -> Self {
        Self {
            loop_iteration_limit,
            recursion_limit: DEFAULT_RECURSION_LIMIT,
            stack_size_limit: DEFAULT_STACK_SIZE_LIMIT,
            backtrace_limit: DEFAULT_BACKTRACE_LIMIT,
        }
    }

    /// Overrides the recursion depth limit.
    #[must_use]
    pub const fn with_recursion_limit(mut self, recursion_limit: usize) -> Self {
        self.recursion_limit = recursion_limit;
        self
    }

    fn to_boa(self) -> RuntimeLimits {
        let mut limits = RuntimeLimits::default();
        limits.set_loop_iteration_limit(self.loop_iteration_limit);
        limits.set_recursion_limit(self.recursion_limit);
        limits.set_stack_size_limit(self.stack_size_limit);
        limits.set_backtrace_limit(self.backtrace_limit);
        limits
    }
}

/// An engine-neutral value at the host/script boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// JavaScript `undefined`.
    Undefined,
    /// JavaScript `null`.
    Null,
    /// A boolean.
    Bool(bool),
    /// A double-precision number (JS has no integer type).
    Number(f64),
    /// A string.
    String(String),
    /// A host object: a Boa object whose methods and properties are
    /// backed by the bridge identified by `handle`, targeting `id`.
    HostObject {
        /// The bridge that implements this object's behavior.
        handle: HostHandle,
        /// An opaque object id the bridge interprets (e.g. a DOM node).
        id: u64,
    },
    /// An array value at the boundary (e.g. `querySelectorAll`).
    Array(Vec<Value>),
    /// A static DOM collection exposed as a host object with `length`,
    /// `item(i)` and numeric index properties (e.g. `children`).
    NodeList {
        /// The bridge that implements `length`/`item`.
        handle: HostHandle,
        /// Opaque id under which the bridge stored this collection.
        id: u64,
        /// The bridge whose shape items use (the DOM bridge).
        item_handle: HostHandle,
        /// Opaque element ids in document order.
        ids: Vec<u64>,
    },
}

impl Value {
    /// Returns this value as an `f64` when it is a number.
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the boolean value when this value is a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns this value as a string slice when it is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the host object id when this value is a host object.
    #[must_use]
    pub const fn as_host_id(&self) -> Option<u64> {
        match self {
            Self::HostObject { id, .. } => Some(*id),
            _ => None,
        }
    }
}

/// Converts a Boa value into an engine-neutral [`Value`]. Host objects
/// created by `rustium-js` are recognized by their marker properties.
// The closures avoid a temporary borrow of the owned `Result` value.
#[allow(clippy::redundant_closure_for_method_calls)]
fn from_boa(value: &BoaValue, context: &mut Context) -> Value {
    if value.is_undefined() {
        return Value::Undefined;
    }
    if value.is_null() {
        return Value::Null;
    }
    if let Some(object) = value.as_object() {
        let handle = object
            .get(js_string!(HOST_HANDLE_PROPERTY), context)
            .ok()
            .and_then(|value| value.as_number())
            .map(identifier);
        let id = object
            .get(js_string!(HOST_ID_PROPERTY), context)
            .ok()
            .and_then(|value| value.as_number())
            .map(identifier);
        if let (Some(handle), Some(id)) = (handle, id) {
            return Value::HostObject {
                handle: HostHandle(handle),
                id,
            };
        }
    }
    if let Some(bool_value) = value.as_boolean() {
        Value::Bool(bool_value)
    } else if let Some(number) = value.as_number() {
        Value::Number(number)
    } else if let Some(string) = value.as_string() {
        Value::String(string.to_std_string_lossy())
    } else {
        // Functions and non-host objects do not cross the boundary as
        // neutral values; event callbacks are captured directly by the
        // registrar's native function instead.
        Value::Undefined
    }
}

/// Host-object/bridge ids are small sequence numbers or arena indices,
/// far inside f64's exact-integer range (2⁵³); the casts are exact.
#[allow(clippy::cast_precision_loss)]
fn number(value: u64) -> f64 {
    value as f64
}

/// Converts a JS number back to an id. Values crossing this boundary
/// originate in our own marker properties, so they are exact integers.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn identifier(value: f64) -> u64 {
    value as u64
}

/// Converts an engine-neutral [`Value`] into a Boa value.
fn to_boa(value: &Value, context: &mut Context) -> BoaValue {
    match value {
        Value::Undefined => BoaValue::undefined(),
        Value::Null => BoaValue::null(),
        Value::Bool(value) => BoaValue::from(*value),
        Value::Number(value) => BoaValue::from(*value),
        Value::String(value) => BoaValue::from(JsString::from(value.as_str())),
        Value::HostObject { handle, id } => create_host_object(*handle, *id, context),
        Value::NodeList {
            handle,
            id,
            item_handle,
            ids,
        } => {
            let object = create_host_object(*handle, *id, context);
            if let Some(object) = object.as_object() {
                for (index, id) in ids.iter().enumerate() {
                    let item = create_host_object(*item_handle, *id, context);
                    let _ = object.set(JsString::from(index.to_string()), item, false, context);
                }
            }
            object
        }
        Value::Array(items) => {
            let values: Vec<BoaValue> = items.iter().map(|item| to_boa(item, context)).collect();
            boa_engine::object::builtins::JsArray::from_iter(values, context).into()
        }
    }
}

/// The behavior behind a host object or host function. Implementors are
/// owned by `rustium-webapi`; `rustium-js` only dispatches calls.
pub trait HostBridge {
    /// Called for every method invocation on a host object.
    ///
    /// `target` is the object id of the receiver (the global object
    /// uses id 0), and `args` are the engine-neutral argument values.
    ///
    /// # Errors
    /// Returns [`JsError`] when the method is unknown or its arguments
    /// are invalid; the message is surfaced as a script exception.
    fn call(&self, target: u64, method: &str, args: &[Value]) -> Result<Value, JsError>;
}

/// Method and property names exposed by a host bridge.
type HostShape = (Vec<&'static str>, Vec<&'static str>);

thread_local! {
    /// Active bridges for this thread. `Weak` avoids keeping a bridge
    /// alive after its owner (the Web API object graph) is dropped.
    static BRIDGES: RefCell<HashMap<u64, Weak<RefCell<dyn HostBridge>>>> =
        RefCell::new(HashMap::new());
    /// Method/property shapes registered for each bridge, so objects
    /// returned from the bridge get the same native surface as globals.
    static SHAPES: RefCell<HashMap<u64, HostShape>> =
        RefCell::new(HashMap::new());
    static NEXT_HANDLE: Cell<u64> = const { Cell::new(1) };
}

/// A numeric reference to a registered [`HostBridge`]. `Copy` so it
/// can be captured by safe native functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostHandle(u64);

impl HostHandle {
    /// Reserves a handle before the bridge object exists (useful when
    /// the bridge itself must carry its handle).
    #[must_use]
    pub fn reserve() -> Self {
        let id = NEXT_HANDLE.with(|cell| {
            let id = cell.get();
            cell.set(id + 1);
            id
        });
        Self(id)
    }

    /// Registers a bridge under a previously reserved handle.
    pub fn register_at(self, bridge: &Rc<RefCell<dyn HostBridge>>) {
        BRIDGES.with(|map| {
            map.borrow_mut().insert(self.0, Rc::downgrade(bridge));
        });
    }

    /// Registers `bridge` and returns a handle that stays valid while
    /// the caller keeps a strong `Rc` to the bridge.
    #[must_use]
    pub fn register(bridge: &Rc<RefCell<dyn HostBridge>>) -> Self {
        let handle = Self::reserve();
        handle.register_at(bridge);
        handle
    }

    /// Unregisters this handle. Called by the owner when the bridge is
    /// dropped; afterwards calls through the handle fail loudly.
    pub fn unregister(self) {
        BRIDGES.with(|map| {
            map.borrow_mut().remove(&self.0);
        });
        SHAPES.with(|map| {
            map.borrow_mut().remove(&self.0);
        });
    }

    /// Dispatches a method call to the bridge, or returns an error if
    /// the bridge is gone.
    fn call(self, target: u64, method: &str, args: &[Value]) -> Result<Value, JsError> {
        let bridge = BRIDGES.with(|map| map.borrow().get(&self.0).and_then(Weak::upgrade));
        match bridge {
            Some(bridge) => bridge.borrow().call(target, method, args),
            None => Err(JsError::new("host bridge is no longer available")),
        }
    }
}

/// Marker property name Boa objects created by `rustium-js` carry.
const HOST_HANDLE_PROPERTY: &str = "__rustium_host";
const HOST_ID_PROPERTY: &str = "__rustium_id";
const EVENT_HOLDER: &str = "__rustiumEvents";
const TIMER_PREFIX: &str = "timer:";

/// Stores a JS callback in the GC-reachable global holder under `key`.
fn store_event_callback(
    key: &str,
    callback: BoaValue,
    context: &mut Context,
) -> Result<(), boa_engine::JsError> {
    let global = context.global_object();
    let holder = global.get(js_string!(EVENT_HOLDER), context)?;
    let holder = holder
        .as_object()
        .ok_or_else(|| to_js_error(JsError::new("event holder is not an object")))?;
    holder.set(js_string!(key), callback, false, context)?;
    Ok(())
}

/// Removes a callback from the GC-reachable holder (timer cancellation).
fn clear_stored_callback(key: &str, context: &mut Context) {
    let Ok(holder) = context
        .global_object()
        .get(js_string!(EVENT_HOLDER), context)
    else {
        return;
    };
    if let Some(holder) = holder.as_object() {
        let _ = holder.set(js_string!(key), BoaValue::undefined(), false, context);
    }
}

/// `addEventListener` on an element: the receiver supplies the target
/// id; the callback (a JS function, not a neutral value) is stored by
/// this native function and the bridge only chooses the storage key.
fn element_event_registrar(handle: HostHandle) -> NativeFunction {
    NativeFunction::from_copy_closure(move |this, args, context| {
        let (_, target) = receiver_parts(this, context).unwrap_or((handle, 0));
        let type_name = args
            .first()
            .and_then(BoaValue::as_string)
            .map(|value| value.to_std_string_lossy())
            .ok_or_else(|| to_js_error(JsError::new("addEventListener needs a type name")))?;
        let callback = args.get(1).cloned().unwrap_or_else(BoaValue::undefined);
        let key = handle
            .call(
                target,
                "addEventListener",
                &[Value::Number(number(target)), Value::String(type_name)],
            )
            .map_err(to_js_error)?;
        let key = key.as_str().ok_or_else(|| {
            to_js_error(JsError::new("addEventListener must return a string key"))
        })?;
        store_event_callback(key, callback, context)?;
        Ok(BoaValue::undefined())
    })
}

/// Builds a Boa object backed by `handle`/`id`, attaching the native
/// methods and property accessors registered for the bridge.
fn build_host_object(
    handle: HostHandle,
    id: u64,
    methods: &[&'static str],
    properties: &[&'static str],
    context: &mut Context,
) -> BoaValue {
    let realm = context.realm().clone();
    let mut initializer = ObjectInitializer::new(context);
    initializer.property(
        js_string!(HOST_HANDLE_PROPERTY),
        handle.0,
        Attribute::default(),
    );
    initializer.property(js_string!(HOST_ID_PROPERTY), id, Attribute::default());
    for &method in methods {
        let function = if method == "addEventListener" {
            element_event_registrar(handle)
        } else {
            bridge_method(handle, method)
        };
        initializer.function(function, js_string!(method), 0);
    }
    for &property in properties {
        let getter = bridge_method(handle, property);
        let setter_method: &'static str = match property {
            "textContent" => "setTextContent",
            "id" => "setId",
            "className" => "setClassName",
            "tagName" => "setTagName",
            "title" => "setTitle",
            "type" | "target" | "currentTarget" | "bubbles" | "cancelable" | "defaultPrevented" => {
                "setReadOnlyEventProperty"
            }
            "color" => "setStyleColor",
            "backgroundColor" => "setStyleBackgroundColor",
            "fontSize" => "setStyleFontSize",
            "width" => "setStyleWidth",
            "height" => "setStyleHeight",
            "margin" => "setStyleMargin",
            "padding" => "setStylePadding",
            "borderWidth" => "setStyleBorderWidth",
            "borderColor" => "setStyleBorderColor",
            "boxSizing" => "setStyleBoxSizing",
            "display" => "setStyleDisplay",
            "gap" => "setStyleGap",
            other => other,
        };
        let setter = bridge_method(handle, setter_method);
        let get = boa_engine::object::FunctionObjectBuilder::new(&realm, getter).build();
        let set = boa_engine::object::FunctionObjectBuilder::new(&realm, setter).build();
        initializer.accessor(js_string!(property), Some(get), Some(set), Attribute::all());
    }
    BoaValue::from(initializer.build())
}

/// Creates a Boa object backed by `handle`/`id` using the shape
/// registered by [`JsRuntime::define_host_object`].
fn create_host_object(handle: HostHandle, id: u64, context: &mut Context) -> BoaValue {
    let shape = SHAPES.with(|map| map.borrow().get(&handle.0).cloned().unwrap_or_default());
    build_host_object(handle, id, &shape.0, &shape.1, context)
}

/// Returns `(handle, target)` for a Boa host object, if its receiver is
/// one of ours.
fn receiver_parts(this: &BoaValue, context: &mut Context) -> Option<(HostHandle, u64)> {
    let object = this.as_object()?;
    let handle = object
        .get(js_string!(HOST_HANDLE_PROPERTY), context)
        .ok()?
        .as_number()
        .map(identifier)?;
    let id = object
        .get(js_string!(HOST_ID_PROPERTY), context)
        .ok()?
        .as_number()
        .map(identifier)?;
    Some((HostHandle(handle), id))
}

fn to_js_error(err: JsError) -> boa_engine::JsError {
    boa_engine::JsError::from_native(JsNativeError::error().with_message(err.message))
}

/// Native function factory for host-object methods: calls a bridge
/// method with the receiver's object id prepended to the JS arguments.
fn bridge_method(_handle: HostHandle, method: &'static str) -> NativeFunction {
    NativeFunction::from_copy_closure(move |this, args, context| {
        let (handle, target) = receiver_parts(this, context).ok_or_else(|| {
            to_js_error(JsError::new(format!(
                "{method} called without a host object receiver"
            )))
        })?;
        let converted: Vec<Value> = args.iter().map(|value| from_boa(value, context)).collect();
        let result = handle
            .call(target, method, &converted)
            .map_err(to_js_error)?;
        Ok(to_boa(&result, context))
    })
}

/// Native function factory for global host functions (no receiver).
fn bridge_global_function(handle: HostHandle, method: &'static str) -> NativeFunction {
    NativeFunction::from_copy_closure(move |_this, args, context| {
        let converted: Vec<Value> = args.iter().map(|value| from_boa(value, context)).collect();
        let result = handle.call(0, method, &converted).map_err(to_js_error)?;
        Ok(to_boa(&result, context))
    })
}

/// A script runtime. One runtime owns one isolated realm (a fresh
/// Boa context with its own global object); separate runtimes never
/// share script state.
pub struct JsRuntime {
    context: Context,
    /// Module registry for `eval_module` (ADR-0067); installed on the
    /// context at construction so module evaluation needs no rebuild.
    pub(crate) modules: Rc<ModuleRegistry>,
    /// Host hook returning module source for an absolute specifier.
    pub(crate) module_source: Option<ModuleSourceFn>,
}

/// One module source fetched by the host (ADR-0067): source text and
/// the *raw* import specifiers with their host-resolved absolute URLs
/// (`None` means the host could not resolve the specifier).
#[derive(Debug, Clone)]
pub struct ModuleSource {
    /// Module source text.
    pub text: String,
    /// `(raw specifier, resolved absolute specifier)` pairs.
    pub imports: Vec<(String, Option<String>)>,
}

/// Host callback that returns a module's source and its resolved
/// imports for an absolute module specifier (ADR-0067).
pub type ModuleSourceFn = Rc<dyn Fn(&str) -> Result<ModuleSource, JsError>>;

/// Module registry backing [`JsRuntime::eval_module`] (ADR-0067).
/// Unlike Boa's file-path loaders it keys modules by their absolute
/// URL and resolves each `(parent URL, raw specifier)` pair through
/// the host, so http(s) specifiers work.
struct ModuleRegistry {
    modules: RefCell<HashMap<String, Module>>,
    resolved: RefCell<HashMap<(String, String), String>>,
}

impl ModuleRegistry {
    fn new() -> Self {
        Self {
            modules: RefCell::new(HashMap::new()),
            resolved: RefCell::new(HashMap::new()),
        }
    }
}

impl ModuleLoader for ModuleRegistry {
    fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> impl Future<Output = boa_engine::JsResult<Module>> {
        let parent = referrer
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let raw = request.specifier().to_std_string_escaped();
        let found = self
            .resolved
            .borrow()
            .get(&(parent, raw.clone()))
            .cloned()
            .and_then(|url| self.modules.borrow().get(&url).cloned());
        let result = found.ok_or_else(|| {
            JsNativeError::typ()
                .with_message(format!("module import {raw:?} was not pre-loaded"))
                .into()
        });
        async move { result }
    }
}

impl fmt::Debug for JsRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JsRuntime")
    }
}

impl Default for JsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl JsRuntime {
    /// Creates a runtime with a fresh realm and the default finite
    /// execution budget ([`JsLimits::default`]).
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(JsLimits::default())
    }

    /// Creates a runtime with a fresh realm and explicit execution
    /// limits. Library callers can lower the budget for hostile input;
    /// no engine-specific type crosses this boundary.
    #[must_use]
    pub fn with_limits(limits: JsLimits) -> Self {
        let modules = Rc::new(ModuleRegistry::new());
        let context = boa_engine::context::ContextBuilder::new()
            .module_loader(modules.clone())
            .build()
            .unwrap_or_else(|_| Context::default());
        let mut context = context;
        context.set_runtime_limits(limits.to_boa());
        Self {
            context,
            modules,
            module_source: None,
        }
    }

    /// Installs module support (ADR-0067): `source_for` returns a
    /// module's source text and its resolved imports for an absolute
    /// specifier. `eval_module` then pre-loads the whole graph.
    pub fn set_module_loader(&mut self, source_for: ModuleSourceFn) {
        self.module_source = Some(source_for);
    }

    /// Evaluates `specifier` as an ES module: pre-loads its graph
    /// through the installed loader, links and evaluates it, then
    /// drains jobs.
    ///
    /// # Errors
    /// Returns [`JsError`] when no loader is installed, when the graph
    /// cannot be resolved/parsed, or when linking/evaluation throws.
    pub fn eval_module(&mut self, specifier: &str) -> Result<Value, JsError> {
        let Some(source_for) = self.module_source.clone() else {
            return Err(JsError::new(
                "module evaluation requires an installed module loader",
            ));
        };
        let modules = Rc::clone(&self.modules);
        let mut queue = vec![specifier.to_owned()];
        let mut seen = std::collections::HashSet::new();
        let mut budget = 256_usize;
        let mut root = None;
        while let Some(url) = queue.pop() {
            if !seen.insert(url.clone()) {
                continue;
            }
            if budget == 0 {
                return Err(JsError::new("module graph exceeds 256 modules"));
            }
            budget -= 1;
            let source = source_for(&url)?;
            // Parse with the URL as `path`: Boa hands it back as the
            // referrer path, which is how the registry keys imports.
            let module = Module::parse(
                Source::from_bytes(source.text.as_bytes()).with_path(Path::new(&url)),
                None,
                &mut self.context,
            )
            .map_err(|error| JsError::new(error.to_string()))?;
            for (raw, resolved) in &source.imports {
                if let Some(resolved) = resolved {
                    modules
                        .resolved
                        .borrow_mut()
                        .insert((url.clone(), raw.clone()), resolved.clone());
                    if !seen.contains(resolved) {
                        queue.push(resolved.clone());
                    }
                }
            }
            if url == specifier {
                root = Some(module.clone());
            }
            modules.modules.borrow_mut().insert(url, module);
        }
        let Some(root) = root else {
            return Err(JsError::new(format!(
                "module {specifier} was not registered"
            )));
        };
        let promise = root.load_link_evaluate(&mut self.context);
        self.context
            .run_jobs()
            .map_err(|error| JsError::new(error.to_string()))?;
        if let Some(failure) = promise.state().as_rejected() {
            return Err(JsError::new(format!(
                "module evaluation failed: {failure:?}"
            )));
        }
        Ok(Value::Undefined)
    }

    /// Evaluates `source` in this runtime's realm and converts the
    /// result to an engine-neutral value. Script exceptions become
    /// [`JsError`] — they never panic.
    ///
    /// # Errors
    /// Returns [`JsError`] when the script throws or the result cannot
    /// be converted.
    pub fn eval(&mut self, source: &str) -> Result<Value, JsError> {
        let value = self
            .context
            .eval(Source::from_bytes(source.as_bytes()))
            .map_err(|error| JsError::new(error.to_string()))?;
        Ok(from_boa(&value, &mut self.context))
    }

    /// Runs the job queue (microtasks) to completion.
    ///
    /// # Errors
    /// Returns [`JsError`] when a queued job throws.
    pub fn run_jobs(&mut self) -> Result<(), JsError> {
        self.context
            .run_jobs()
            .map_err(|error| JsError::new(error.to_string()))
    }

    /// Defines a global function backed by `handle`'s `call` method
    /// with the given method name (e.g. `"print"`).
    ///
    /// # Panics
    /// Panics only if the static global name is rejected by Boa (it
    /// cannot be: all names are fixed ASCII identifiers).
    pub fn define_host_function(
        &mut self,
        name: &str,
        arity: u16,
        handle: HostHandle,
        method: &'static str,
    ) {
        let function = bridge_global_function(handle, method);
        let _ = arity; // Boa derives `length` from the native function.
        self.context
            .register_global_builtin_callable(JsString::from(name), usize::from(arity), function)
            .expect("static global function name is valid");
    }

    /// Defines a global host object with the given methods and
    /// `textContent` accessor, all backed by `handle`.
    ///
    /// # Panics
    /// Panics only if the static global name is rejected by Boa.
    pub fn define_host_object(
        &mut self,
        name: &str,
        handle: HostHandle,
        methods: &'static [&'static str],
        properties: &'static [&'static str],
    ) {
        self.define_host_object_with_id(name, handle, 0, methods, properties);
    }

    /// Like [`Self::define_host_object`], but the global object carries
    /// an explicit bridge target id, so one bridge can back several
    /// globals distinguished by id (e.g. `localStorage` vs
    /// `sessionStorage`, ADR-0064).
    ///
    /// # Panics
    /// Panics only if the static global name is rejected by Boa.
    pub fn define_host_object_with_id(
        &mut self,
        name: &str,
        handle: HostHandle,
        id: u64,
        methods: &'static [&'static str],
        properties: &'static [&'static str],
    ) {
        // Remember the shape so objects returned by the bridge (e.g.
        // `document.getElementById(...)`) expose the same methods.
        SHAPES.with(|map| {
            map.borrow_mut()
                .insert(handle.0, (methods.to_vec(), properties.to_vec()));
        });
        let object = build_host_object(handle, id, methods, properties, &mut self.context);
        self.context
            .register_global_property(JsString::from(name), object, Attribute::all())
            .expect("static global object name is valid");
    }

    /// Defines a global `addEventListener(target, type, callback)`
    /// native function. The bridge's `addEventListener` method returns
    /// a storage key (a string); the callback is stored in a
    /// GC-reachable global holder so Boa keeps it alive.
    ///
    /// # Panics
    /// Panics only if one of the two static global names is rejected.
    #[allow(clippy::redundant_closure_for_method_calls)]
    pub fn define_event_registrar(&mut self, handle: HostHandle) {
        // The holder is reachable from the global object, so its
        // function values are part of Boa's traced object graph.
        let holder = ObjectInitializer::new(&mut self.context).build();
        self.context
            .register_global_property(js_string!(EVENT_HOLDER), holder, Attribute::default())
            .expect("static event holder name is valid");

        let registrar = NativeFunction::from_copy_closure(move |_this, args, context| {
            let target = args
                .first()
                .and_then(|value| value.as_number())
                .map_or(0, identifier);
            let type_name = args
                .get(1)
                .and_then(BoaValue::as_string)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default();
            let callback = args.get(2).cloned().unwrap_or_else(BoaValue::undefined);
            let args = [Value::Number(number(target)), Value::String(type_name)];
            let key = handle
                .call(0, "addEventListener", &args)
                .map_err(to_js_error)?;
            let key = key.as_str().ok_or_else(|| {
                to_js_error(JsError::new("addEventListener must return a string key"))
            })?;
            store_event_callback(key, callback, context)?;
            Ok(BoaValue::undefined())
        });
        self.context
            .register_global_builtin_callable(js_string!("addEventListener"), 3, registrar)
            .expect("static addEventListener name is valid");
    }

    /// Registers `setTimeout`/`setInterval`/`clearTimeout`/
    /// `clearInterval` globals backed by a host bridge. Scheduling and
    /// timekeeping stay in the bridge; this crate only stores the JS
    /// callbacks in the GC-reachable holder.
    ///
    /// # Panics
    /// Panics only if one of the four static global names is rejected.
    pub fn define_timer_functions(&mut self, handle: HostHandle) {
        let schedule = move |interval: bool| {
            NativeFunction::from_copy_closure(move |_this, args, context| {
                let delay = args
                    .get(1)
                    .and_then(BoaValue::as_number)
                    .map_or(0, identifier);
                let callback = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                let id = handle
                    .call(
                        0,
                        "scheduleTimer",
                        &[Value::Number(number(delay)), Value::Bool(interval)],
                    )
                    .map_err(to_js_error)?;
                let id = id.as_number().ok_or_else(|| {
                    to_js_error(JsError::new("scheduleTimer must return a numeric id"))
                })?;
                let key = format!("{TIMER_PREFIX}{}", identifier(id));
                store_event_callback(&key, callback, context)?;
                Ok(BoaValue::from(id))
            })
        };
        self.context
            .register_global_builtin_callable(js_string!("setTimeout"), 2, schedule(false))
            .expect("static setTimeout name is valid");
        self.context
            .register_global_builtin_callable(js_string!("setInterval"), 2, schedule(true))
            .expect("static setInterval name is valid");

        let cancel = NativeFunction::from_copy_closure(move |_this, args, context| {
            let id = args
                .first()
                .and_then(BoaValue::as_number)
                .map_or(0, identifier);
            handle
                .call(0, "clearTimer", &[Value::Number(number(id))])
                .map_err(to_js_error)?;
            clear_stored_callback(&format!("{TIMER_PREFIX}{id}"), context);
            Ok(BoaValue::undefined())
        });
        self.context
            .register_global_builtin_callable(js_string!("clearTimeout"), 1, cancel.clone())
            .expect("static clearTimeout name is valid");
        self.context
            .register_global_builtin_callable(js_string!("clearInterval"), 1, cancel)
            .expect("static clearInterval name is valid");
    }

    /// Registers the method/property shape for a secondary host bridge
    /// (e.g. `classList`, `NodeList` or `Event`) without creating a global
    /// object. Returned host objects use this shape.
    pub fn define_host_shape(
        &mut self,
        handle: HostHandle,
        methods: &'static [&'static str],
        properties: &'static [&'static str],
    ) {
        SHAPES.with(|map| {
            map.borrow_mut()
                .insert(handle.0, (methods.to_vec(), properties.to_vec()));
        });
    }

    /// Calls a stored callback (event listener or timer) without
    /// exposing the engine's global object to callers.
    ///
    /// # Errors
    /// Returns [`JsError`] if the callback is missing or throws.
    pub fn call_stored_callback(&mut self, key: &str, args: &[Value]) -> Result<Value, JsError> {
        self.call_object_method(EVENT_HOLDER, key, args)
    }

    /// Drops a stored callback (called when a one-shot timer fires or a
    /// timer is cancelled).
    pub fn remove_stored_callback(&mut self, key: &str) {
        clear_stored_callback(key, &mut self.context);
    }

    /// Copies a global property value to another name (e.g. expose the
    /// `document` object as `window.document` as well).
    ///
    /// # Panics
    /// Panics only if the static alias name is rejected by Boa.
    pub fn register_global_alias(&mut self, existing: &str, alias: &str) {
        let value = self
            .context
            .global_object()
            .get(js_string!(existing), &mut self.context)
            .unwrap_or_else(|_| BoaValue::undefined());
        self.context
            .register_global_property(JsString::from(alias), value, Attribute::all())
            .expect("static alias name is valid");
    }

    /// Creates a global `window` object whose `document` property
    /// refers to the already-registered global `document`.
    ///
    /// # Panics
    /// Panics only if the static `window` name is rejected by Boa.
    pub fn define_window(&mut self, name: &str) {
        let document = self
            .context
            .global_object()
            .get(js_string!("document"), &mut self.context)
            .unwrap_or_else(|_| BoaValue::undefined());
        let window = ObjectInitializer::new(&mut self.context)
            .property(js_string!("document"), document, Attribute::all())
            .build();
        self.context
            .register_global_property(JsString::from(name), window, Attribute::all())
            .expect("static window name is valid");
    }

    /// Calls a function stored in a host object at `path` (for event
    /// listeners). `this` is set to `target`.
    ///
    /// # Errors
    /// Returns [`JsError`] if the function is missing or throws.
    pub fn call_object_method(
        &mut self,
        object_name: &str,
        key: &str,
        args: &[Value],
    ) -> Result<Value, JsError> {
        self.call_object_method_with_this(object_name, key, &Value::Undefined, args)
    }

    /// Like [`Self::call_object_method`], but binds `this` to `this_value`
    /// (DOM event listeners need `this === event.target`).
    ///
    /// # Errors
    /// Returns [`JsError`] if the function is missing or throws.
    pub fn call_object_method_with_this(
        &mut self,
        object_name: &str,
        key: &str,
        this_value: &Value,
        args: &[Value],
    ) -> Result<Value, JsError> {
        let global = self.context.global_object();
        let holder = global
            .get(js_string!(object_name), &mut self.context)
            .map_err(|error| JsError::new(error.to_string()))?;
        let holder_object = holder
            .as_object()
            .ok_or_else(|| JsError::new("event holder is not an object"))?;
        let function_value = holder_object
            .get(js_string!(key), &mut self.context)
            .map_err(|error| JsError::new(error.to_string()))?;
        let function = function_value
            .as_callable()
            .ok_or_else(|| JsError::new("event listener is not callable"))?
            .clone();
        let this = to_boa(this_value, &mut self.context);
        let converted: Vec<BoaValue> = args
            .iter()
            .map(|value| to_boa(value, &mut self.context))
            .collect::<Vec<_>>();
        let result = function
            .call(&this, &converted, &mut self.context)
            .map_err(|error| JsError::new(error.to_string()))?;
        Ok(from_boa(&result, &mut self.context))
    }

    /// Stores a callable at `object_name[key]` (event listener
    /// registration by `rustium-webapi`).
    pub fn store_callable(&mut self, object_name: &str, key: &str, callable: BoaValue) {
        let global = self.context.global_object();
        if let Ok(holder) = global.get(js_string!(object_name), &mut self.context)
            && let Some(holder) = holder.as_object()
        {
            let _ = holder.set(js_string!(key), callable, false, &mut self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Echo;

    impl HostBridge for Echo {
        fn call(&self, target: u64, method: &str, args: &[Value]) -> Result<Value, JsError> {
            match method {
                "add" => {
                    let sum: f64 = args.iter().filter_map(Value::as_number).sum();
                    Ok(Value::Number(sum + number(target)))
                }
                "greet" => {
                    let name = args
                        .first()
                        .and_then(Value::as_str)
                        .ok_or_else(|| JsError::new("greet() requires a name"))?;
                    Ok(Value::String(format!("hello {name}")))
                }
                _ => Err(JsError::new("unknown method")),
            }
        }
    }

    fn echo_runtime_with_limits(
        limits: JsLimits,
    ) -> (JsRuntime, HostHandle, Rc<RefCell<dyn HostBridge>>) {
        let backend: Rc<RefCell<dyn HostBridge>> = Rc::new(RefCell::new(Echo));
        let handle = HostHandle::register(&backend);
        let mut runtime = JsRuntime::with_limits(limits);
        runtime.define_host_function("add", 2, handle, "add");
        runtime.define_host_function("greet", 1, handle, "greet");
        (runtime, handle, backend)
    }

    fn echo_runtime() -> (JsRuntime, HostHandle, Rc<RefCell<dyn HostBridge>>) {
        echo_runtime_with_limits(JsLimits::default())
    }

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn eval_converts_primitives() {
        let mut runtime = JsRuntime::new();
        assert_eq!(runtime.eval("40 + 2").unwrap(), Value::Number(42.0));
        assert_eq!(
            runtime.eval("'a' + 'b'").unwrap(),
            Value::String("ab".into())
        );
        assert_eq!(runtime.eval("true").unwrap(), Value::Bool(true));
        assert_eq!(runtime.eval("null").unwrap(), Value::Null);
        assert_eq!(runtime.eval("undefined").unwrap(), Value::Undefined);
    }

    #[test]
    fn host_function_round_trip() {
        let (mut runtime, handle, _backend) = echo_runtime();
        assert_eq!(runtime.eval("add(19, 23)").unwrap(), Value::Number(42.0));
        assert_eq!(
            runtime.eval("greet('world')").unwrap(),
            Value::String("hello world".into())
        );
        handle.unregister();
    }

    #[test]
    fn host_function_error_is_a_result() {
        let (mut runtime, handle, _backend) = echo_runtime();
        let error = runtime.eval("greet()").unwrap_err();
        assert!(error.message.contains("requires a name"));
        handle.unregister();
    }

    #[test]
    fn script_exception_is_a_result_not_a_panic() {
        let mut runtime = JsRuntime::new();
        let error = runtime.eval("null.field").unwrap_err();
        assert_ne!(error.message, "");
    }

    #[test]
    fn realms_are_isolated() {
        let mut a = JsRuntime::new();
        let mut b = JsRuntime::new();
        a.eval("var secret = 42;").unwrap();
        assert_eq!(a.eval("secret").unwrap(), Value::Number(42.0));
        assert_eq!(
            b.eval("typeof secret").unwrap(),
            Value::String("undefined".into())
        );
    }

    #[test]
    fn event_listener_registration_and_invocation() {
        struct Events;

        impl HostBridge for Events {
            fn call(&self, _target: u64, method: &str, args: &[Value]) -> Result<Value, JsError> {
                match method {
                    "addEventListener" => Ok(Value::String(format!(
                        "{}:{}",
                        args[0].as_number().map_or(0, identifier),
                        args[1].as_str().unwrap_or("")
                    ))),
                    _ => Err(JsError::new("unknown")),
                }
            }
        }

        let backend: Rc<RefCell<dyn HostBridge>> = Rc::new(RefCell::new(Events));
        let handle = HostHandle::register(&backend);
        let mut runtime = JsRuntime::new();
        runtime.define_event_registrar(handle);
        runtime
            .eval("var hits = 0; addEventListener(7, 'click', function () { hits++; });")
            .expect("registration");
        runtime
            .call_object_method(EVENT_HOLDER, "7:click", &[])
            .expect("listener call");
        assert_eq!(runtime.eval("hits").unwrap(), Value::Number(1.0));
        handle.unregister();
    }

    #[test]
    fn dead_bridge_fails_loudly() {
        let backend: Rc<RefCell<dyn HostBridge>> = Rc::new(RefCell::new(Echo));
        let handle = HostHandle::register(&backend);
        let mut runtime = JsRuntime::new();
        runtime.define_host_function("add", 2, handle, "add");
        handle.unregister();
        drop(backend);
        assert!(runtime.eval("add(1, 2)").is_err());
    }

    #[test]
    fn default_limits_are_finite() {
        let limits = JsLimits::default();
        assert!(limits.loop_iteration_limit < u64::MAX);
        assert!(limits.recursion_limit > 0);
        assert!(limits.stack_size_limit > 0);
    }

    #[test]
    fn infinite_loop_is_stopped_by_the_iteration_budget() {
        let mut runtime = JsRuntime::with_limits(JsLimits::with_loop_iteration_limit(500));
        let error = runtime.eval("while (true) {}").unwrap_err();
        assert!(
            error.message.contains("iteration"),
            "unexpected budget error: {}",
            error.message
        );
    }

    #[test]
    fn bounded_loops_still_finish_under_the_budget() {
        let mut runtime = JsRuntime::with_limits(JsLimits::with_loop_iteration_limit(500));
        assert_eq!(
            runtime
                .eval("var sum = 0; for (var i = 0; i < 50; i++) sum += i; sum")
                .unwrap(),
            Value::Number(1225.0)
        );
    }

    #[test]
    fn recursion_budget_is_enforced() {
        let limits = JsLimits::with_loop_iteration_limit(1000).with_recursion_limit(16);
        let mut runtime = JsRuntime::with_limits(limits);
        let error = runtime
            .eval("function f() { return f(); } f();")
            .unwrap_err();
        assert!(
            error.message.contains("recurs") || error.message.contains("stack"),
            "unexpected recursion error: {}",
            error.message
        );
    }

    #[test]
    fn script_cannot_swallow_the_budget_with_try_catch() {
        let mut runtime = JsRuntime::with_limits(JsLimits::with_loop_iteration_limit(500));
        let error = runtime
            .eval("try { while (true) {} } catch (e) { 'swallowed'; }")
            .unwrap_err();
        assert_ne!(error.message, "");
    }

    #[test]
    fn host_calls_do_not_bypass_the_budget() {
        let (mut runtime, handle, _backend) =
            echo_runtime_with_limits(JsLimits::with_loop_iteration_limit(500));
        let error = runtime
            .eval("var i = 0; while (true) { add(1, 2); i += 1; }")
            .unwrap_err();
        assert!(
            error.message.contains("iteration"),
            "unexpected budget error: {}",
            error.message
        );
        handle.unregister();
    }

    #[test]
    fn job_queue_loops_are_budgeted() {
        let mut runtime = JsRuntime::with_limits(JsLimits::with_loop_iteration_limit(500));
        runtime
            .eval("Promise.resolve().then(function () { while (true) {} });")
            .expect("promise scheduling");
        assert!(runtime.run_jobs().is_err());
    }

    #[test]
    fn modules_load_through_the_host_callback() {
        let mut runtime = JsRuntime::new();
        runtime.set_module_loader(Rc::new(|specifier: &str| {
            Ok(match specifier {
                "https://app.example/main.js" => ModuleSource {
                    text:
                        "import { label } from './helper.js'; globalThis.__module_result = label;"
                            .to_owned(),
                    imports: vec![(
                        "./helper.js".to_owned(),
                        Some("https://app.example/helper.js".to_owned()),
                    )],
                },
                "https://app.example/helper.js" => ModuleSource {
                    text: "export const label = 'loaded';".to_owned(),
                    imports: Vec::new(),
                },
                other => return Err(JsError::new(format!("no such module {other}"))),
            })
        }));
        runtime
            .eval_module("https://app.example/main.js")
            .expect("module graph executes");
        let value = runtime.eval("globalThis.__module_result").expect("read");
        assert_eq!(value, Value::String("loaded".to_owned()));
        // A missing module fails loudly.
        assert!(
            runtime
                .eval_module("https://app.example/missing.js")
                .is_err()
        );
    }
}
