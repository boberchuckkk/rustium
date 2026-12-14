# ADR-0055: First-window chrome, history and document scrolling (P7-2)

Date: 2026-12-15
Status: Accepted

## Context

After P7-1 the engine can load and render real pages headlessly,
but the only windowed surface is the diagnostic `window` command:
one local file, no URL entry, no keyboard, no document scrolling
(wheel works only inside `overflow` containers), timers never fire
(the virtual clock is never advanced by the app), and coordinates
conflate physical and CSS pixels (DPR treated as 1). The MVP audit
(§2, §10) lists these as the difference between a viewer and a
browser.

## Decision

1. **Keyboard-first chrome, no widget toolkit.** The window has no
   drawn chrome widgets in this milestone. `Ctrl+L` enters address
   mode: typed text accumulates in an app-side buffer shown in the
   window title; `Enter` navigates (bare hosts get `https://`
   prepended), `Esc` cancels. `Ctrl+R`/`F5` reloads,
   `Alt+←/→` walks history, `Ctrl+Q` quits. Everything else goes
   to the page. This is a deliberate pre-alpha trade: fully usable
   with a keyboard, zero new GUI dependencies, and replaceable by
   drawn chrome later without touching the engine/session APIs.
2. **History lives in the shell as data, in the app as policy.**
   `NavigationHistory` (URL stack + index) is a small tested type
   in `rustium-shell`. Back/forward *reload* the target URL (fresh
   session, scripts re-run, form state lost) — there is no
   back-forward cache in this milestone. The app owns one shared
   cookie jar for its lifetime and passes it to every navigation.
3. **Document scrolling is a session-level translation.**
   `DisplayList::translate_all` shifts items, hit rects and scroll
   container rects; `PageSession::scroll_document` clamps against
   content height and reapplies the offset after every repaint.
   The document root deliberately does **not** become a layout
   scroll container: doing so would clip screenshot canvases to
   the viewport and change `DisplayList` semantics for every
   existing consumer (ADR-0048's model stays for element
   containers). Wheel events that miss every element container
   fall through to document scrolling.
4. **Keyboard input goes to the focused element.** Clicking sets
   focus; `PageSession::key_at` dispatches `keydown` (with a real
   `key` property on the event object), applies text editing for
   `<input>`/`<textarea>` (printable append, Backspace, Enter in
   textarea inserts a newline) unless the event was prevented,
   then dispatches `input`. Focus traversal (Tab) is out of scope.
5. **Timers run on the existing virtual clock, synced by the app.**
   The event loop wakes at the next timer deadline
   (`ScriptRuntime::next_timer_deadline`/`virtual_now`) and calls
   `advance_time` with real elapsed milliseconds. No threads, no
   OS timers — deterministic behavior is preserved for tests.
6. **DPR stays 1, honestly.** Layout viewport and mouse
   coordinates both use physical pixels, so hit-testing is
   consistent at any Windows scale setting; pages simply lay out
   at physical resolution (smaller apparent text at 125–150%).
   True DPI scaling (scaled GPU instances) is deferred and
   documented as a limitation — it must not break the byte-parity
   contract that renderers share at scale 1.
