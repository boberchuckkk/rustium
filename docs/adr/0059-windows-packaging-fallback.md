# ADR-0059: Windows packaging and software presentation fallback (P7-6)

Date: 2026-12-15
Status: Accepted

## Context

The windowed app currently requires a wgpu adapter: without one,
`GpuRenderer::for_window` fails and the process exits. The release
artifact is a bare dev-built `.exe` — no icon, no version
resource, no staging/packaging step, and `publish = false` app
crate. On a clean Windows 10/11 machine without Rust there is no
defined way to install or run it.

## Decision

1. **Software presentation fallback in the app only.** When GPU
   surface creation fails, the window presents through
   `softbuffer` (new app-only dependency, workspace-pinned):
   the software `Raster` paints the display list at the physical
   viewport size (top-left crop of the full-page paint) and the
   buffer is presented directly. Engine crates are untouched and
   never see softbuffer; the GPU path remains the default.
   Adapter absence becomes a warning, not an exit.
2. **Windows resources via `winres` build dependency.**
   `apps/rustium-test-browser/build.rs` (cfg-gated to Windows
   hosts) stamps the exe with the committed Rustium icon
   (`assets/rustium.ico`, PNG-compressed 64×64) and version info
   (FileDescription/ProductName/LegalCopyright/FileVersion from
   the crate version). No resource compiler or manifest file
   beyond what winres generates.
3. **Packaging is a script, not a CI matrix expansion.**
   `scripts/package-windows.ps1` builds `--release`, stages the
   exe, and produces `dist/rustium-<version>-windows-x64.zip`.
   An MSI is produced only if WiX is present on the machine
   (script detects and reports; absence is not an error).
   Code signing and auto-update remain out of scope and are
   documented limitations (SmartScreen will warn on the
   unsigned binary).

## Alternatives considered

- **Fail without GPU (status quo):** rejected — "window opens on
  any Windows 10/11 PC" is part of the pre-alpha criterion, and
  VMs/old drivers without Vulkan/DX12 adapters are common.
- **Present via `Raster`→PNG→embedded image:** rejected —
  round-tripping through PNG encoding per frame is wasteful and
  softbuffer is the direct primitive winit/wgpu ecosystems use.
- **WiX installer as the only artifact:** rejected — requires
  WiX on the build machine; zip staging works everywhere and
  matches the "very pre-alpha" bar.

## Consequences

- Two new app-only dependencies (`softbuffer`, `winres`
  build-dep), both workspace-pinned and license-clean under
  `deny.toml`; no engine dependency changes.
- The exe is closeable/identifiable in Explorer/taskbar and
  carries version metadata.
- Fallback path is slower (full software paint + crop copy per
  frame) — acceptable as a compatibility mode, documented.
