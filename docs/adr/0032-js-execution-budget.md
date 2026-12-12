# ADR-0032: JavaScript execution budget

Date: 2026-12-11
Status: Accepted

## Context

`docs/audit/NEXT_MILESTONE_AUDIT.md` (finding 4.1) records that v0.1.0
scripts run through `Context::eval()` with Boa's default runtime limits,
where `loop_iteration` is `u64::MAX`. A hostile `while (true) {}` therefore
occupies the engine thread forever. The workspace forbids `unsafe` and
has no process sandbox, so thread termination or a native watchdog would
violate the architecture.

Inspection of `boa_engine` 0.22.0 source established:

- `RuntimeLimits` is public and mutable through
  `Context::runtime_limits_mut()` / `set_runtime_limits()`.
- Loop iteration limits are enforced by the `IncrementLoopIteration`
  bytecode operation; recursion and stack limits are checked at call
  boundaries.
- `RuntimeLimitError` becomes `EngineError::RuntimeLimit` and then a
  `JsError`. Engine errors are not catchable from ECMAScript code.
- `ContextOptions::instructions_remaining` and
  `EngineError::NoInstructionsRemain` exist only under the `fuzz` feature.
  They are a fuzzing tool, not a production budget.
- `evaluate_async_with_budget()` yields cooperatively between VM slices;
  it does not cancel execution and requires an async driver.

## Decision

1. `rustium-js` owns a public, engine-neutral `JsLimits` type with
   `loop_iteration_limit`, `recursion_limit`, `stack_size_limit` and
   `backtrace_limit`. No Boa type is exposed.
2. `JsRuntime::new()` applies `JsLimits::default()`: a finite
   `loop_iteration_limit` of 1,000,000, with Boa's existing safe values
   for recursion (512), stack (10 KiB) and backtrace (50).
   `JsRuntime::with_limits(JsLimits)` lets embedders lower the budget.
3. Budget exhaustion is translated by the existing `eval`/`run_jobs`
   error path into `JsError`/`Error::Js`. It is never a panic and never a
   `false` success.
4. Thread spawning, thread killing, process sandboxing and the Boa
   `fuzz` feature are **not** used. No async API is introduced in this
   ADR; cooperative deadline checks are a separate future decision.
5. The default is a behavior change for scripts that legitimately run
   more than 1,000,000 loop iterations; such scripts now fail with a
   reported error. This is documented in the compatibility notes.

## Alternatives considered

- Enable Boa's `fuzz` feature for an instruction budget: rejected,
  because it is `#[cfg(feature = "fuzz")]`, changes error semantics and
  is intended for fuzz harnesses.
- Wrap evaluation in a spawned thread with a timeout and terminate it:
  rejected, because safe Rust has no thread-kill primitive and the
  workspace forbids `unsafe`; a leaked thread would also keep hostile
  work running.
- Only add a `RuntimeLimits` helper without a default: rejected, because
  leaving the default infinite would preserve the critical finding.

## Consequences

- One runtime remains one realm; limits are per runtime and persist
  across `eval()` calls because they live on the Boa context.
- `ScriptRuntime` and `PageSession` inherit the finite default without
  API changes.
- Tests cover infinite loops, bounded loops, recursion, host-call loops,
  `try`/`catch` non-swallowing and a looping job-queue callback.
- No dependency, lint or crate-boundary change is required.
