//! JavaScript benchmarks (Phase 6, ADR-0012): the `rustium-js`
//! abstraction over Boa 0.22. Measures script evaluation, eval + host
//! function round-trips, and eval + host object round-trips. Adapter
//! construction (runtime creation, bridge registration) happens once
//! in setup and is excluded from frame measurements.
//!
//! Baseline numbers live in `docs/baselines/phase6.md`.

#![allow(missing_docs)]

use std::cell::{Cell, RefCell};
use std::hint::black_box;
use std::rc::Rc;

use criterion::{Criterion, criterion_group, criterion_main};
use rustium_js::{HostBridge, HostHandle, JsError, JsRuntime, Value};

struct BenchBridge {
    handle: Cell<Option<HostHandle>>,
}

impl HostBridge for BenchBridge {
    fn call(&self, _target: u64, method: &str, args: &[Value]) -> Result<Value, JsError> {
        match method {
            "add" => Ok(Value::Number(
                args.iter().filter_map(Value::as_number).sum(),
            )),
            "getElementById" => Ok(Value::HostObject {
                handle: self.handle.get().expect("registered in setup"),
                id: 1,
            }),
            _ => Err(JsError::new("unknown bench method")),
        }
    }
}

fn setup() -> (JsRuntime, HostHandle, Rc<RefCell<dyn HostBridge>>) {
    let backend = Rc::new(RefCell::new(BenchBridge {
        handle: Cell::new(None),
    }));
    let bridge_dyn: Rc<RefCell<dyn HostBridge>> = backend.clone();
    let handle = HostHandle::register(&bridge_dyn);
    backend.borrow().handle.set(Some(handle));
    let mut runtime = JsRuntime::new();
    runtime.define_host_function("hostAdd", 2, handle, "add");
    runtime.define_host_object("document", handle, &["getElementById"], &[]);
    (runtime, handle, bridge_dyn)
}

fn bench_eval(c: &mut Criterion) {
    let mut runtime = JsRuntime::new();
    c.bench_function("js/eval/arith", |b| {
        b.iter(|| {
            let value = runtime.eval(black_box("(40 + 2) * 3")).expect("eval");
            black_box(value);
        });
    });
}

fn bench_host_roundtrip(c: &mut Criterion) {
    let (mut runtime, _handle, _backend) = setup();
    c.bench_function("js/host_roundtrip/eval", |b| {
        b.iter(|| {
            let value = runtime
                .eval(black_box("hostAdd(19, 23)"))
                .expect("roundtrip");
            black_box(value);
        });
    });
}

fn bench_host_object(c: &mut Criterion) {
    let (mut runtime, _handle, _backend) = setup();
    c.bench_function("js/host_object/eval", |b| {
        b.iter(|| {
            let value = runtime
                .eval(black_box("document.getElementById('x') !== null"))
                .expect("host object roundtrip");
            black_box(value);
        });
    });
}

criterion_group!(benches, bench_eval, bench_host_roundtrip, bench_host_object);
criterion_main!(benches);
