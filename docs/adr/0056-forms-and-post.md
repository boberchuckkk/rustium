# ADR-0056: Form submission and POST fetching (P7-3)

Date: 2026-12-15
Status: Accepted

## Context

After P7-2 a user can type into inputs, but forms were inert:
host clicks did not run the checkbox/radio activation that
scripted `.click()` applied (two different click paths), Enter in
an input did nothing, submit buttons did nothing, successful
controls were never collected, and the network layer rejected
every method except GET with no request body at all.

## Decision

1. **One activation path.** `apply_click_activation` in
   `rustium-webapi` is shared by scripted `.click()` and the new
   `ScriptRuntime::host_click`, which the shell's `click_at` now
   uses. Host and script clicks toggle checkbox/radio identically
   (document-wide radio grouping by `name`, as before).
2. **Submission is a session default action.** Clicking a submit
   control (`<input type=submit>`, `<button>` with missing/submit
   type) or pressing Enter in a text-like input inside a form
   dispatches `submit` on the form; if not prevented, successful
   controls are collected in document order (named, enabled;
   checkbox/radio only when checked with `"on"` default value;
   the activated submitter included by name; `<select>` skipped —
   no value model yet) and serialized as
   `application/x-www-form-urlencoded` (`A-Za-z0-9*-._` literal,
   space as `+`, everything else `%XX` uppercase).
3. **GET replaces the action's query; POST sends the body.**
   `rustium-network` grows `Request::body` and POST support
   (`Request::post`); only GET/POST remain fetchable, everything
   else still fails loudly. Redirects after the first hop become
   bodyless GETs with no forwarded headers (307/308 preservation
   is future work). POST responses are never cached. Navigation
   reuses the P7-0 fetch path generalized to method/body, so
   cookies, redirects and response CSP behave identically.
4. **Scope limits, documented:** scripted `.click()` on a submit
   button from page JS does not navigate in this milestone (the
   queued-click drain has no session to navigate with; host clicks
   and Enter do). `<select>` values, file inputs, multipart forms
   and `formaction`/anchor `ping` are unsupported. Unresolvable
   actions are `load_errors`, not panics.
