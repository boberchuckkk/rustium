//! `rustium-wasm` — sandboxed WebAssembly computation (ADR-0029).
//!
//! The runtime has no implicit capabilities: no WASI, no filesystem,
//! no network, and no host functions unless the caller provides them.
//! Imports that are not satisfied are rejected before instantiation.

use rustium_core::Error;

/// Version of the `rustium-wasm` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An engine-neutral WASM value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WasmValue {
    /// 32-bit integer.
    I32(i32),
    /// 64-bit integer.
    I64(i64),
    /// 32-bit float.
    F32(f32),
    /// 64-bit float.
    F64(f64),
}

impl From<WasmValue> for wasmi::Val {
    fn from(value: WasmValue) -> Self {
        match value {
            WasmValue::I32(value) => Self::I32(value),
            WasmValue::I64(value) => Self::I64(value),
            WasmValue::F32(value) => Self::F32(wasmi::F32::from(value)),
            WasmValue::F64(value) => Self::F64(wasmi::F64::from(value)),
        }
    }
}

impl TryFrom<wasmi::Val> for WasmValue {
    type Error = Error;

    fn try_from(value: wasmi::Val) -> Result<Self, Self::Error> {
        Ok(match value {
            wasmi::Val::I32(value) => Self::I32(value),
            wasmi::Val::I64(value) => Self::I64(value),
            wasmi::Val::F32(value) => Self::F32(f32::from(value)),
            wasmi::Val::F64(value) => Self::F64(f64::from(value)),
            other => {
                return Err(Error::Wasm(format!("unsupported WASM value: {other:?}")));
            }
        })
    }
}

/// An instantiated WASM module. The store owns the instance and the
/// engine keeps validation enabled and fuel metered.
pub struct WasmModule {
    store: wasmi::Store<()>,
    instance: wasmi::Instance,
}

impl std::fmt::Debug for WasmModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WasmModule")
    }
}

impl WasmModule {
    /// Compiles and instantiates a module from WAT or binary bytes.
    /// Unsatisfied imports are rejected (fail closed).
    ///
    /// # Errors
    /// Returns [`Error::Wasm`] for invalid modules or import failures.
    pub fn new(wasm: &[u8]) -> Result<Self, Error> {
        Self::with_fuel(wasm, 10_000_000)
    }

    /// Compiles and instantiates with an explicit fuel budget.
    ///
    /// # Errors
    /// Returns [`Error::Wasm`] for invalid modules or import failures.
    pub fn with_fuel(wasm: &[u8], fuel: u64) -> Result<Self, Error> {
        let mut config = wasmi::Config::default();
        config.consume_fuel(true);
        let engine = wasmi::Engine::new(&config);
        let module = wasmi::Module::new(&engine, wasm)
            .map_err(|error| Error::Wasm(format!("compiling module: {error:?}")))?;
        let mut store = wasmi::Store::new(&engine, ());
        store
            .set_fuel(fuel)
            .map_err(|error| Error::Wasm(format!("setting fuel: {error:?}")))?;
        let linker = wasmi::Linker::<()>::new(&engine);
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|error| Error::Wasm(format!("instantiating module: {error:?}")))?;
        Ok(Self { store, instance })
    }

    /// Calls an exported function by name.
    ///
    /// # Errors
    /// Returns [`Error::Wasm`] when the export is missing, has the
    /// wrong signature, traps, or exhausts fuel.
    pub fn call(&mut self, name: &str, args: &[WasmValue]) -> Result<Option<WasmValue>, Error> {
        let function = self
            .instance
            .get_func(&self.store, name)
            .ok_or_else(|| Error::Wasm(format!("no exported function: {name}")))?;
        let values: Vec<wasmi::Val> = args.iter().copied().map(Into::into).collect();
        let func_type = function.ty(&self.store);
        let value_types = func_type.results().iter().collect::<Vec<_>>();
        let mut results = Vec::with_capacity(value_types.len());
        for value in value_types {
            results.push(match value {
                wasmi::ValType::I32 => wasmi::Val::I32(0),
                wasmi::ValType::I64 => wasmi::Val::I64(0),
                wasmi::ValType::F32 => wasmi::Val::F32(wasmi::F32::from(0.0)),
                wasmi::ValType::F64 => wasmi::Val::F64(wasmi::F64::from(0.0)),
                other => {
                    return Err(Error::Wasm(format!(
                        "unsupported WASM result type: {other:?}"
                    )));
                }
            });
        }
        function
            .call(&mut self.store, &values, &mut results)
            .map_err(|error| Error::Wasm(format!("calling {name}: {error:?}")))?;
        results
            .into_iter()
            .next()
            .map(WasmValue::try_from)
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADD: &str = r#"
        (module
            (func (export "add") (param i32 i32) (result i32)
                (i32.add (local.get 0) (local.get 1)))
        )
    "#;

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn hostile_bytes_are_rejected() {
        assert!(WasmModule::new(b"not wasm").is_err());
        assert!(WasmModule::new(b"\0asm\x01\0\0\0garbage").is_err());
    }

    #[test]
    fn calls_exported_add() {
        let mut module = WasmModule::new(ADD.as_bytes()).expect("instantiate");
        assert_eq!(
            module
                .call("add", &[WasmValue::I32(19), WasmValue::I32(23)])
                .expect("call"),
            Some(WasmValue::I32(42))
        );
    }

    #[test]
    fn missing_export_fails_loudly() {
        let mut module = WasmModule::new(ADD.as_bytes()).expect("instantiate");
        let error = module.call("missing", &[]).unwrap_err();
        assert!(error.to_string().contains("no exported function"));
    }

    #[test]
    fn imports_are_rejected() {
        let wat = r#"(module (import "env" "file" (func)))"#;
        let error = WasmModule::new(wat.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("instantiating"), "{error}");
    }

    #[test]
    fn tiny_fuel_budget_fails_loudly() {
        // A very small budget is rejected or traps on execution; either
        // way the caller never gets an unbounded computation.
        let mut module = WasmModule::with_fuel(ADD.as_bytes(), 1).expect("instantiate");
        let result = module.call("add", &[WasmValue::I32(1), WasmValue::I32(2)]);
        assert!(result.is_err());
    }
}
