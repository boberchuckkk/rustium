# Next milestone (after v0.1.0)

Tasks are listed by risk and dependency order; nothing here is claimed
as implemented.

1. **Verify CI on all desktop platforms** (Windows/Linux/macOS) and
   record green runs; wire `cargo-deny` into CI after fixing any
   allow-list gaps (notably `wasmi` license expression).
2. **CSS box model completion**: per-side borders, `border` shorthand,
   percentages/relative units, min/max size, overflow clipping and
   positioning. Each needs tests and WPT evidence where applicable.
3. **HTML/CSS conformance**: reduce the 117 known html5lib-tree
   failures where they are upstream-fixable, and rerun the corpus with
   raised baselines; never copy results without running them.
4. **JavaScript/Web APIs**: timers, `classList`, `style` bridge,
   NodeList/children, event objects with
   `preventDefault`/`stopPropagation`, script execution budget.
5. **Security**: response-header CSP, origin model for multiple
   documents, redirect policy, explicit cancellation for fetch,
   extension security ADR acceptance before implementation.
6. **Performance**: profile before optimizing; current baselines are
   references only. Add profiling evidence for DOM/style/layout hot
   paths if a target is set.
7. **Android backend**: windowing/surface/storage paths and a real
   device or emulator test before claiming support.
8. **Extensions / JS WebAssembly API**: implement only after ADR-0025
   acceptance and a measured wasmtime-vs-wasmi spike for a JIT path.
