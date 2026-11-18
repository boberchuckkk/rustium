//! The `window` command: a live-window diagnostic view driven by the
//! `winit` event loop (Phase 5, ADR-0010).
//!
//! Not a real browser UI: the engine stays UI-free (`rustium-shell` is
//! the only assembly point; no engine crate depends on a GUI toolkit).
//! This module plays the role the future browser application would: it
//! owns the platform event loop, exposes the window to the engine
//! through `rustium-platform`'s `WindowHost` trait, and drives
//! `GpuRenderer::present` per frame.
//!
//! Documented limitations (see ADR-0010): the device-pixel ratio is
//! treated as 1 (the viewport equals the window's physical size), and
//! content taller than the window is not scrolled (scrolling does not
//! exist anywhere in the engine yet).

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{WindowAttributes, WindowId};

use rustium_layout::{DisplayList, Size};
use rustium_platform::{WindowHost, WinitWindow};
use rustium_renderer::GpuRenderer;
use rustium_shell::{ScriptedPage, render_page_with_scripts};

/// Runs the live-window command: loads `input`, opens a window of the
/// requested CSS-pixel size (DPR treated as 1) and presents the painted
/// page, re-rendering the full pipeline on resize.
///
/// # Errors
/// Returns the failure message for display (file I/O, event loop, GPU
/// initialization).
pub fn run(input: &str, width: f32, height: f32) -> Result<(), String> {
    let html = std::fs::read_to_string(input).map_err(|err| format!("reading {input}: {err}"))?;
    let event_loop = EventLoop::new().map_err(|err| format!("creating the event loop: {err}"))?;
    let mut app = App {
        input: input.to_string(),
        html,
        requested: Size { width, height },
        window: None,
        renderer: None,
        display_list: None,
        parse_errors_reported: false,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|err| format!("event loop: {err}"))
}

/// The application state driving the winit event loop.
struct App {
    /// The loaded document path (window title).
    input: String,
    /// The document source (re-rendered on resize).
    html: String,
    /// The requested initial CSS-pixel size.
    requested: Size,
    /// The leaked window host (`'static` so the renderer's surface can
    /// borrow it for the process lifetime).
    window: Option<&'static WinitWindow>,
    /// The GPU renderer attached to that window.
    renderer: Option<GpuRenderer<'static>>,
    /// The display list for the current viewport.
    display_list: Option<DisplayList>,
    /// Parse errors are reported once, not per resize.
    parse_errors_reported: bool,
}

impl App {
    /// Fails loudly and exits: a diagnostic binary has no recovery path.
    fn fail(message: &str) -> ! {
        eprintln!("error: {message}");
        std::process::exit(1);
    }

    /// Runs the full render pipeline for `viewport` (the honest cost a
    /// resize pays today; incremental updates come in a later phase).
    fn rerender(&mut self, viewport: Size) {
        let page = match render_page_with_scripts(&self.html, viewport) {
            Ok(page) => page,
            Err(err) => Self::fail(&format!("rendering: {err}")),
        };
        let ScriptedPage {
            display_list,
            parse_errors,
            script_errors,
            ..
        } = page;
        for error in script_errors {
            eprintln!("script error: {error}");
        }
        if !self.parse_errors_reported {
            self.parse_errors_reported = true;
            if !parse_errors.is_empty() {
                println!(
                    "{} parse errors reported (recovered per spec):",
                    parse_errors.len()
                );
                for error in &parse_errors {
                    println!("  - {error}");
                }
            }
        }
        self.display_list = Some(display_list);
    }

    /// Composites and presents the current display list at the
    /// window's physical size (DPR treated as 1; documented limitation).
    fn present(&mut self) {
        let (Some(window), Some(display_list)) = (self.window, self.display_list.as_ref()) else {
            return;
        };
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let (width, height) = window.inner_size();
        // Window sizes here are user-requested (≤ 16384), far inside
        // f32's exact-integer range, so the conversion is exact.
        #[allow(clippy::cast_precision_loss)]
        let viewport = Size {
            width: width as f32,
            height: height as f32,
        };
        if let Err(err) = renderer.present(window, display_list, viewport) {
            Self::fail(&format!("presenting: {err}"));
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let attributes = WindowAttributes::default()
            .with_title(format!("Rustium — {}", self.input))
            .with_inner_size(LogicalSize::new(
                self.requested.width,
                self.requested.height,
            ));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => window,
            Err(err) => Self::fail(&format!("creating the window: {err}")),
        };
        // Leak the window so the renderer's surface can borrow it for
        // the process lifetime (a live-window diagnostic binary runs
        // until the user closes the window).
        let host: &'static WinitWindow = Box::leak(Box::new(WinitWindow::new(window)));
        let renderer = match GpuRenderer::for_window(host) {
            Ok(renderer) => renderer,
            Err(err) => Self::fail(&format!("initializing the GPU renderer: {err}")),
        };
        self.renderer = Some(renderer);
        self.window = Some(host);
        self.rerender(self.requested);
        self.present();
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    // DPR treated as 1: physical pixels are CSS pixels.
                    // Sizes are bounded by the window manager, inside
                    // f32's exact-integer range.
                    #[allow(clippy::cast_precision_loss)]
                    self.rerender(Size {
                        width: size.width as f32,
                        height: size.height as f32,
                    });
                    self.present();
                }
            }
            WindowEvent::RedrawRequested => {
                self.present();
            }
            _ => {}
        }
    }
}
