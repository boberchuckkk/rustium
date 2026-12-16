# Next milestone (after P7 Personal Browser MVP closeout)

Updated 2026-12-15 (P7 closeout). The authoritative assessment, risk
register and acceptance criteria are in
`docs/audit/NEXT_MILESTONE_AUDIT.md` and
`docs/audit/PERSONAL_BROWSER_MVP_AUDIT.md` (P7 verdict in §12).
Nothing below is claimed as implemented unless explicitly marked as
already verified.

Already verified (recorded in ADRs, baselines and executed tests):

- P0–P4 (ADR-0032–0049): JS execution budget, CSP response headers,
  bounded redirects, fetch cancellation, partitioned storage,
  blocking `cargo-deny` CI job; deterministic timers, `classList`,
  script-visible `Event`, inline `style` bridge; CSS relative units,
  flex wrap/grow/shrink, overflow clipping, named grid areas,
  absolute positioning and nested scrolling; conformance rerun
  1842 pass / 117 fail / 8 skip (`docs/baselines/p3.md`); P4 CPU
  measurements with no optimization performed (`docs/baselines/p4.md`).
- P5–P6 (ADR-0050–0052): conformance outcomes classified as
  pass/fail/unsupported/skip/infra with a machine-readable JSON report
  (`docs/baselines/p5-conformance.md`, `p5-perf.md`); GPU parity gate
  is `#[ignore]`-based; inline SVG subset via the `rustium-svg` crate
  and display-list vector geometry.
- P7 Personal Browser MVP (ADR-0053–0059, P7-0…P7-6): shell URL
  loading with redirects and response-header CSP; automatic
  subresources with cookies; first window with keyboard-first chrome,
  history and document scrolling; GET/POST form submission; script
  `fetch`/`location`/anchor navigation; on-disk profile persistence
  for cookies and history; Windows packaging script and software
  presentation fallback. Loopback integration evidence lives in
  `tests/integration/tests/navigation.rs` and `network.rs`.
- Local gates re-run at P7 closeout on 2026-12-15; results recorded
  in `docs/baselines/p7-closeout.md`. Desktop CI definition
  (fmt/clippy/test/fuzz, blocking `cargo-deny`, opt-in GPU parity)
  is in `.github/workflows/ci.yml`.

Candidate priorities after P7 (not yet approved as a stage; pick one
at a time, each needs ADR + tests + baseline):

1. **Navigation/subresource completeness.** Still absent per
   `docs/limitations.md`: module scripts (Boa's module loader is
   async and not yet wired, so `type="module"` is reported as
   unsupported) and WebP/AVIF images. (Charset decoding landed in
   ADR-0060; `<base href>` in ADR-0061; `@import` in ADR-0062;
   media-query subset in ADR-0063; Web Storage/history in ADR-0064;
   pushState, storage persistence and DOM breadth in ADR-0065;
   JPEG/GIF images in ADR-0066.)
2. **Web Storage and JS history APIs.** `localStorage`/
   `sessionStorage` and the script-visible `history` API are absent;
   profile persistence (ADR-0058) covers cookies and browsing
   history only.
3. **CSS/layout breadth.** Media queries, `calc()`, custom
   properties, transforms, `position: fixed|sticky`, `z-index`/
   stacking contexts, table layout, scrollbars, named grid lines and
   column wrapping remain absent.
4. **Text.** No shaping/kerning, no complex scripts, no UAX #14 line
   breaking, no `vertical-align` (embedded Go Regular only).
5. **Rendering performance.** No damage tracking or incremental
   compositing; every frame is a full re-render.
6. **Deferred platform/security.** Process isolation/sandbox,
   extensions implementation (research only, ADR-0025/0046), Android
   backend, release code signing, JS `WebAssembly` global and WASI
   remain out of scope until separately evidenced.

Explicit non-goals carried over: no new release/version tag without a
separate decision, no engine rewrite, no placeholder APIs, no
unjustified dependencies, no `unsafe` carve-out, no compatibility
claims without executed tests, and no Android or JIT support claims
before evidence exists.
