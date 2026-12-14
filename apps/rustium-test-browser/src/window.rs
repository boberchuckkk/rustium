//! The `window` command: a live-window diagnostic view driven by the
//! `winit` event loop (Phase 5, ADR-0010; Phase 9 input, ADR-0027).
//!
//! Not a real browser UI: the engine stays UI-free (`rustium-shell` is
//! the only assembly point; no engine crate depends on a GUI toolkit).
//! This module plays the role the future browser application would: it
//! owns the platform event loop, exposes the window to the engine
//! through `rustium-platform`'s `WindowHost` trait, and drives
//! `GpuRenderer::present` per frame. Input events go through one
//! persistent `PageSession` so script listeners are not re-registered.
//!
//! Documented limitations (ADR-0010/0027/0048): DPR is treated as 1,
//! mouse-wheel scrolling only moves `overflow: auto|scroll` containers
//! (the document itself is not a scroll container yet), and images are
//! not loaded in this path (use the `script` command for image pages).

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{WindowAttributes, WindowId};

use rustium_layout::Size;
use rustium_platform::{WindowHost, WinitWindow};
use rustium_renderer::GpuRenderer;
use rustium_shell::PageSession;

/// Runs the live-window command: loads `input`, opens a window of the
/// requested CSS-pixel size (DPR treated as 1) and presents the painted
/// page, re-rendering on resize and on clicks.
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
        session: None,
        cursor: (0.0, 0.0),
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
    /// The document source (one page session is built from it).
    html: String,
    /// The requested initial CSS-pixel size.
    requested: Size,
    /// The leaked window host (`'static` so the renderer's surface can
    /// borrow it for the process lifetime).
    window: Option<&'static WinitWindow>,
    /// The GPU renderer attached to that window.
    renderer: Option<GpuRenderer<'static>>,
    /// The live page with its persistent script runtime.
    session: Option<PageSession>,
    /// Last known cursor position in window coordinates (DPR 1).
    cursor: (f32, f32),
    /// Parse errors are reported once, not per repaint.
    parse_errors_reported: bool,
}

impl App {
    /// Fails loudly and exits: a diagnostic binary has no recovery path.
    fn fail(message: &str) -> ! {
        eprintln!("error: {message}");
        std::process::exit(1);
    }

    /// Builds or repaints the page session at `viewport`.
    fn rerender(&mut self, viewport: Size) {
        match self.session.as_mut() {
            Some(session) => {
                if let Err(err) = session.repaint(viewport) {
                    Self::fail(&format!("repainting: {err}"));
                }
            }
            None => match PageSession::new(&self.html, viewport) {
                Ok(session) => self.session = Some(session),
                Err(err) => Self::fail(&format!("rendering: {err}")),
            },
        }
        if !self.parse_errors_reported {
            self.parse_errors_reported = true;
            let session = self.session.as_ref().expect("session");
            let errors = session.parse_errors();
            if !errors.is_empty() {
                println!(
                    "{} parse errors reported (recovered per spec):",
                    errors.len()
                );
                for error in errors {
                    println!("  - {error}");
                }
            }
            for error in session.script_errors() {
                eprintln!("script error: {error}");
            }
        }
    }

    /// Dispatches a left-button press as a DOM click at the cursor,
    /// then repaints. Hit testing is host-side (ADR-0018).
    fn click(&mut self) {
        let viewport = match self.window {
            Some(window) => {
                let (width, height) = window.inner_size();
                #[allow(clippy::cast_precision_loss)]
                Size {
                    width: width as f32,
                    height: height as f32,
                }
            }
            None => return,
        };
        let (x, y) = self.cursor;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.click_at(x, y, viewport) {
            Ok(Some(_node)) => {}
            Ok(None) => {}
            Err(err) => Self::fail(&format!("click event: {err}")),
        }
    }

    /// Composites and presents the current display list at the
    /// window's physical size (DPR treated as 1; documented limitation).
    fn present(&mut self) {
        let (Some(window), Some(session)) = (self.window, self.session.as_ref()) else {
            return;
        };
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let (width, height) = window.inner_size();
        #[allow(clippy::cast_precision_loss)]
        let viewport = Size {
            width: width as f32,
            height: height as f32,
        };
        if let Err(err) = renderer.present(window, session.display_list(), viewport) {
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
                    #[allow(clippy::cast_precision_loss)]
                    self.rerender(Size {
                        width: size.width as f32,
                        height: size.height as f32,
                    });
                    self.present();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // Window coordinate values are bounded by the display,
                // far inside f32's exact-integer range.
                #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                let (x, y) = (position.x as f32, position.y as f32);
                self.cursor = (x, y);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.click();
                self.present();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (delta_x, delta_y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 16.0, y * 16.0),
                    MouseScrollDelta::PixelDelta(position) => {
                        #[allow(clippy::cast_possible_truncation)]
                        let (x, y) = (position.x as f32, position.y as f32);
                        (x, y)
                    }
                };
                if let Some(session) = self.session.as_mut() {
                    match session.scroll_at(
                        self.cursor.0,
                        self.cursor.1,
                        delta_x,
                        delta_y,
                        self.requested,
                    ) {
                        Ok(true) => self.present(),
                        Ok(false) => {}
                        Err(err) => Self::fail(&format!("scrolling: {err}")),
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.present();
            }
            _ => {}
        }
    }
}
