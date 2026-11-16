# ADR-0001: Rust as the Implementation Language

Date: 2026-11-12
Status: Accepted

## Context

Rustium is a browser engine: memory-safety-critical, performance-sensitive,
long-lived, and developed by a small team that cannot match the reviewer
capacity of a large C++ codebase. The language choice determines safety
outcomes (memory bugs are historically the dominant browser vulnerability
class), build/test ergonomics, and cross-platform toolchain support
(Windows, Linux, macOS, Android).

## Decision

Rust is the primary implementation language for all engine crates.
Cross-platform considerations:

- First-class toolchain support for all four target platforms.
- `unsafe` is forbidden workspace-wide by default; exceptions require an
  ADR.
- Edition 2024; MSRV 1.85 declared in the workspace manifest.

## Alternatives considered

- **C++** — the incumbent for browser engines, but manual memory safety is
  the primary historical source of engine vulnerabilities and slows a
  small team.
- **Hybrid (Rust + C++)** — only justified where a mandatory dependency
  forces it (e.g. the SpiderMonkey embedding introduces C++ build
  machinery via bindings). The engine's own code stays pure Rust; hybrid
  complexity is confined to the JS integration boundary.

## Consequences

- Memory safety by construction; security architecture can rely on the
  type system instead of manual discipline.
- Some C/C++ interop friction when integrating native libraries (accepted,
  confined to specific boundaries).
- The no-`unsafe` default must be respected when choosing dependencies:
  libraries whose core value proposition requires extensive unreviewed
  `unsafe` need explicit evaluation.
