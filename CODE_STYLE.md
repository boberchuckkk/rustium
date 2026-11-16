# Rustium Code Style — Naming Conventions and Coding Standards

Status: living document. Rules marked **CI** are enforced automatically;
the rest are enforced in code review.

## 1. Formatting and lints (CI)

- Formatting: `cargo fmt --all -- --check` must pass (see `rustfmt.toml`).
- Lints: `cargo clippy --workspace --all-targets -- -D warnings` must pass.
- Workspace lint policy (from the root `Cargo.toml`, applied by every
  crate via `[lints] workspace = true`):
  - `unsafe_code = "forbid"` — no unsafe code, no exceptions without ADR.
  - `missing_docs = "warn"` — public items are documented.
  - clippy `all` + `pedantic` at warn level.
- Line width is 100 columns.

## 2. Naming conventions

Follow the standard Rust API guidelines (C-CASE, C-GETTER, etc.):

- Crates: `rustium-<component>` (hyphenated); in code the library name is
  `rustium_<component>` (e.g. `rustium_dom`).
- Modules, functions, variables: `snake_case`. Types, traits, enums:
  `UpperCamelCase`. Constants: `SCREAMING_SNAKE_CASE`.
- Constructors: `new` first where a natural single constructor exists;
  otherwise named constructors (`from_*`, `parse`).
- Accessors: plain nouns, no `get_` prefix (`element.tag_name()`, not
  `get_tag_name`).
- Predicates: `is_*`, `has_*`; conversions: `as_*` (cheap borrow),
  `to_*` (cheap owned conversion), `into_*` (consuming conversion).
- Module naming: avoid repeating the crate name (`rustium_dom::node`,
  not `rustium_dom::dom_node`).
- Boolean/enum variants read as sentences at the call site.

## 3. Documentation standards

- Every crate has a module-level doc comment (`//!`) stating: what it
  **owns**, its **non-goals**, and its current status. Scaffolds must say
  "Phase N scaffold" honestly.
- Every public item has a doc comment (`missing_docs` is on).
- Examples in docs must compile (`cargo test --doc`).
- No TODO-only placeholders. Work not yet done is simply not present; the
  roadmap tracks it. If an API must exist but is not implemented, it
  returns `Error::NotImplemented("...")` — loudly, never silently.

## 4. Code organization

- One concern per module; modules are small and horizontally readable.
- Tests live in `#[cfg(test)] mod tests` next to the code (unit), in the
  crate's `tests/` (crate integration), and in `tests/integration`
  (workspace integration).
- No `mod.rs`: use `foo.rs` + `foo/` directories (Rust 2018 style).
- Imports: std, then external crates, then workspace crates; grouped and
  sorted.

## 5. Error handling

- Errors flow through `rustium_core::{Error, Result}`; crates extend with
  their own types converting `Into<Error>` where richer context is needed.
- `unwrap`/`expect` only for provably-unreachable states, with a comment
  explaining the invariant (e.g. `env!`-sourced constants).
- Never swallow errors; never convert errors to `bool`-style codes.
- Panics are for invariant violations only, never for expected failures.

## 6. Dependencies

- Add dependencies only via `[workspace.dependencies]` with a written
  justification (see `docs/dependencies.md`); reference with
  `{ workspace = true }`.
- No default features that enable telemetry or network behavior; audit
  feature flags before adoption.
- Prefer no dependency at all for small problems; the standard library is
  the first choice.

## 7. Git conventions

- Commits: imperative mood, concise subject (`Add workspace lint policy`),
  details in the body when needed.
- One logical change per commit; CI must pass per commit.
- Generated files (`Cargo.lock`) change only as deliberate dependency
  updates.
