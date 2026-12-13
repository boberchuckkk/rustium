# ADR-0037: Deterministic script timers

Date: 2026-12-12
Status: Accepted

## Context

v0.1.0 had no `setTimeout`/`setInterval`. Using OS timers would make
tests nondeterministic and leave work running after a page is closed;
it would also bypass the engine's single-threaded ownership model.

## Decision

1. `rustium-js` registers `setTimeout`, `setInterval`, `clearTimeout`
   and `clearInterval` as native globals. They only store the JS
   callback in the GC-reachable holder and ask the host bridge for a
   numeric timer id.
2. `rustium-webapi` owns a virtual clock (milliseconds) and timer queue
   in `DomState`. Time advances only through
   `ScriptRuntime::advance_time(delta_ms)`; no OS timer or thread is
   created. `PageSession::advance_time` also repaints after a fired
   timer.
3. Intervals are rescheduled after their callback runs; one-shot
   callbacks are dropped. Cancellation removes both the queued timer and
   the stored callback. Dropping `ScriptRuntime` drops all timers.
4. The callback shape is additive. No script API was removed.

## Alternatives considered

- `std::thread::sleep`/OS timers: rejected as nondeterministic and as
  background work outside the page lifetime.
- Implementing timers in `rustium-js`: rejected because the engine
  layer must not own document time or scheduling policy.

## Consequences

- Tests cover exact due-time boundaries, repeated intervals, clear
  before firing and virtual-clock determinism.
- Timers are cooperative: a callback that blocks the VM is still
  subject to the ADR-0032 budget.
