# Rustium Content Pipeline

Status: architecture document (Phase 0). The pipeline is designed
end-to-end now so that early phases do not paint us into corners;
individual stages are implemented incrementally per ROADMAP.md.

## 1. Overview

```text
                      ┌────────────────────────────────────────────────┐
                      │                rustium-shell                   │
                      │   page lifecycle · frame scheduling · facade   │
                      └───────┬───────────────────────────┬────────────┘
                              │ navigation                 │ frame request
                              ▼                            ▼
 bytes ──▶ ┌──────────────┐  DOM  ┌──────────────┐ sheets ┌──────────────┐
 (network  │ rustium-html │──────▶│ rustium-dom  │◀───────│ rustium-css  │
  or file) │ (parse)      │ build │ (tree, APIs) │ attach │ (parse CSS)  │
           └──────────────┘       └──────┬───────┘        └──────┬───────┘
                                         │ tree + stylesheets    │
                                         ▼                       ▼
                                 ┌─────────────────────────────────────┐
                                 │            rustium-style            │
                                 │  selector matching → cascade →      │
                                 │  specified → computed values        │
                                 └──────────────────┬──────────────────┘
                                                    │ computed styles
                                                    ▼
                                 ┌─────────────────────────────────────┐
                                 │            rustium-layout           │
                                 │  box tree → layout algorithms →     │
                                 │  geometry + stacking order          │
                                 └──────────────────┬──────────────────┘
                                                    │ display list (immutable snapshot)
                                                    ▼
                                 ┌─────────────────────────────────────┐
                                 │           rustium-renderer          │
                                 │  display list → paint (raster or    │
                                 │  GPU) → surface/image               │
                                 └─────────────────────────────────────┘
```

Scripts (future phases) interact only through `rustium-webapi`, which
mutates DOM/stylesheets and thereby dirties downstream stages.

## 2. Stages

### 2.1 HTML parsing (`rustium-html`)

- **Input:** byte stream + context (encoding hints, base URL, fragment
  mode).
- **Output:** a constructed DOM tree (`rustium-dom` nodes); parse errors
  are reported per HTML5 error recovery semantics.
- **Ownership:** owns tokenization and tree-construction state machines.
  Implementation candidate: `html5ever` (ADR-0004).
- **Contract:** never executes scripts; script elements are handed to the
  shell/webapi layer for load-or-execute decisions.

### 2.2 DOM (`rustium-dom`)

- **Input:** constructed nodes; later, script-driven mutations.
- **Output:** the authoritative document tree with node identity,
  attributes, and the event target model.
- **Ownership:** node/tree structure, qualified names, attribute storage,
  event dispatch machinery.
- **Contract:** language-agnostic (no JS types); knows nothing about
  styling; supports efficient traversal for style/layout (child/parent/
  sibling links, order-maintained child lists).

### 2.3 CSS parsing (`rustium-css`)

- **Input:** stylesheet text (from `<style>`, `<link>`, later
  `@import`).
- **Output:** parsed stylesheet objects: rules, declarations (as tokens
  plus property representation), selectors.
- **Ownership:** CSS syntax layer. Candidate: `cssparser`.
- **Contract:** does not match selectors or compute values.

### 2.4 Style (`rustium-style`)

- **Input:** DOM tree + stylesheet set.
- **Output:** per-element computed style values (the style result shared
  with layout).
- **Ownership:** selector matching (subject to cascade inputs), cascade
  resolution (origins, specificity, order), inheritance and defaulting,
  computed values for implemented properties, invalidation bookkeeping.
- **Contract:** deterministic and cache-friendly; style sharing/reuse is
  an internal optimization visible only through benchmarks.

### 2.5 Layout (`rustium-layout`)

- **Input:** DOM tree + computed styles.
- **Output:** the box tree and geometry — rectangles, text runs,
  fragmentation, stacking order — assembled into a display list.
- **Ownership:** block/inline layout first; flex/grid later;
  fragmentation; scroll containers (later phases).
- **Contract:** pure function of (tree, styles, viewport): no rendering
  side effects, no network, no script access.

### 2.6 Display list

- An immutable, ordered snapshot of paint operations (backgrounds,
  borders, text runs, images) with stacking contexts resolved.
- Built by `rustium-layout`, consumed by `rustium-renderer`; it is the
  *only* artifact crossing the layout→renderer boundary, which makes the
  renderer replaceable (software raster in tests, GPU in production) and
  makes layout results unit-testable without painting.
- Later phases add invalidation: dirty-region tracking and partial
  rebuilds, defined by explicit dirty-propagation contracts.

### 2.7 Rendering (`rustium-renderer`)

- **Input:** display list (+ viewport, device pixel ratio).
- **Output:** pixels: an image/bitmap in the test path, a presented
  surface via a GPU backend later.
- **Ownership:** painting backends, glyph/image atlas management, frame
  presentation.
- **Contract:** consumes geometry; never computes layout or styles;
  contains no web semantics.

## 3. Threading boundaries

- HTML parse, DOM, style and layout are document-threaded: they operate on
  single-owner structures on one thread per document.
- The display list is an immutable snapshot handed to the renderer
  (potentially another thread); nothing back-references the document.
- Networking/storage run on async executors and deliver results to the
  document thread via explicit channels.
- Script execution (future) runs in the runtime associated with its realm
  group; scheduling to the document thread is the shell's job.

## 4. Frame lifecycle (planned, shell-owned)

1. Navigation or DOM mutation marks stages dirty.
2. Shell schedules a frame: style recalc → layout → display list → paint.
3. The renderer paints the latest complete display list; partial frames
   are never presented.
4. Frame timing is measured (benchmarks), never assumed.

## 5. Design rules recap

- Later stages never depend on earlier stages' internals.
- Each stage has a written input/output contract (this document + crate
  docs).
- Data flows through defined artifacts (DOM, stylesheets, computed
  styles, display list), not through shared mutable state.
- Every stage is independently testable with golden fixtures.
