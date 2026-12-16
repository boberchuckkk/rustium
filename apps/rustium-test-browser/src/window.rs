//! The `window` command: a live-window browser surface driven by the
//! `winit` event loop (ADR-0010/0027/0048; P7-2 chrome, ADR-0055).
//!
//! This module plays the role of the future browser application: it
//! owns the platform event loop, exposes the window to the engine
//! through `rustium-platform`'s `WindowHost` trait, and drives
//! `GpuRenderer::present` per frame through one persistent
//! `PageSession` per navigation.
//!
//! Chrome is keyboard-first (ADR-0055): there are no drawn widgets.
//! `Ctrl+L` opens address mode (typed text shows in the window
//! title, `Enter` navigates, `Esc` cancels), `Ctrl+R`/`F5` reload,
//! `Alt+←/→` walk history, `Ctrl+Q` quits, arrows/PageUp/PageDown/
//! Home/End/Space scroll the document when no editable element is
//! focused. All other keys go to the focused page element.
//!
//! Documented limitations: DPR is treated as 1 (layout and mouse
//! both use physical pixels, so hit-testing stays consistent at
//! any Windows scale setting); back/forward reload the target URL
//! (no back-forward cache); timers run on the engine's virtual
//! clock synced with real elapsed time by `about_to_wait`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{WindowAttributes, WindowId};

use rustium_layout::{DisplayList, Size};
use rustium_platform::{WindowHost, WinitWindow};
use rustium_renderer::GpuRenderer;
use rustium_shell::{NavigationHistory, PageSession, Profile};
use rustium_storage::CookieJar;

/// What the window was opened with: a local file or a URL.
#[derive(Debug, Clone)]
enum Source {
    File(String),
    Url(String),
}

/// Runs the live-window command: opens a window of the requested
/// CSS-pixel size (DPR treated as 1) loading `input` — an http(s)
/// URL or a local HTML file path — and presents the painted page,
/// re-rendering on resize, clicks, keys and timer deadlines.
///
/// # Errors
/// Returns the failure message for display (file I/O, event loop, GPU
/// initialization).
pub fn run(input: &str, width: f32, height: f32) -> Result<(), String> {
    let source = if input.starts_with("http://") || input.starts_with("https://") {
        Source::Url(input.to_owned())
    } else {
        Source::File(input.to_owned())
    };
    let event_loop = EventLoop::new().map_err(|err| format!("creating the event loop: {err}"))?;
    let profile = Profile::discover();
    let jar = profile.load_cookie_jar();
    let history = profile.load_history();
    let mut app = App {
        source,
        requested: Size { width, height },
        window: None,
        presenter: None,
        session: None,
        profile,
        jar,
        history,
        chrome: ChromeState::default(),
        address_buf: String::new(),
        cursor: (0.0, 0.0),
        last_sync: Instant::now(),
        parse_errors_reported: false,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|err| format!("event loop: {err}"))
}

/// Keyboard chrome state (address mode + held modifiers).
#[derive(Debug, Clone, Copy, Default)]
struct ChromeState {
    address_mode: bool,
    ctrl: bool,
    alt: bool,
}

/// Frame presentation backend for the window (ADR-0059).
enum Presenter {
    Gpu(Box<GpuRenderer<'static>>),
    Software(SoftPresenter),
}

/// Software presenter: paints the display list with the CPU raster
/// and blits the viewport-sized crop through softbuffer.
struct SoftPresenter {
    // Declaration order matters: surface drops before context.
    surface: softbuffer::Surface<&'static WinitWindow, &'static WinitWindow>,
    #[allow(dead_code)]
    _context: softbuffer::Context<&'static WinitWindow>,
}

impl SoftPresenter {
    fn new(host: &'static WinitWindow) -> Result<Self, String> {
        let context = softbuffer::Context::new(host).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&context, host).map_err(|e| e.to_string())?;
        Ok(Self {
            surface,
            _context: context,
        })
    }

    fn present(&mut self, list: &DisplayList, viewport: Size) -> Result<(), String> {
        use std::num::NonZeroU32;

        let raster = rustium_renderer::Raster::paint(list, viewport);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let width = (viewport.width.max(0.0) as u32).min(raster.width()).max(1);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let height = (viewport.height.max(0.0) as u32)
            .min(raster.height())
            .max(1);
        self.surface
            .resize(
                NonZeroU32::new(width).expect("width is positive"),
                NonZeroU32::new(height).expect("height is positive"),
            )
            .map_err(|e| e.to_string())?;
        let mut buffer = self.surface.buffer_mut().map_err(|e| e.to_string())?;
        let pixels = raster.pixels();
        let stride = raster.width() as usize;
        let width_usize = width as usize;
        for y in 0..height as usize {
            for x in 0..width_usize {
                let i = (y * stride + x) * 4;
                buffer[y * width_usize + x] = (u32::from(pixels[i]) << 16)
                    | (u32::from(pixels[i + 1]) << 8)
                    | u32::from(pixels[i + 2]);
            }
        }
        buffer.present().map_err(|e| e.to_string())
    }
}

/// What the application layer must do for one key press.
enum KeyAction {
    None,
    Exit,
    Reload,
    Back,
    Forward,
    Navigate(String),
}

/// The application state driving the winit event loop.
struct App {
    /// What was opened (file path or initial URL); updated on
    /// navigation to the final URL for reloads.
    source: Source,
    /// The requested initial CSS-pixel size.
    requested: Size,
    /// The leaked window host (`'static` so the renderer's surface can
    /// borrow it for the process lifetime).
    window: Option<&'static WinitWindow>,
    /// GPU presenter, or software fallback when no adapter exists
    /// (ADR-0059).
    presenter: Option<Presenter>,
    /// The live page with its persistent script runtime.
    session: Option<PageSession>,
    /// On-disk profile (cookies + history, ADR-0058).
    profile: Profile,
    /// Profile cookie jar shared by every navigation.
    jar: Arc<CookieJar>,
    /// URLs visited, for Alt+←/→ (ADR-0055).
    history: NavigationHistory,
    /// Address-entry mode (Ctrl+L): keys edit `address_buf`.
    chrome: ChromeState,
    address_buf: String,
    /// Last known cursor position in window coordinates (DPR 1).
    cursor: (f32, f32),
    /// Last virtual-clock sync instant (timer wakeups).
    last_sync: Instant,
    /// Parse errors are reported once, not per repaint.
    parse_errors_reported: bool,
}

impl App {
    /// Fails loudly and exits: a diagnostic binary has no recovery path.
    fn fail(message: &str) -> ! {
        eprintln!("error: {message}");
        std::process::exit(1);
    }

    /// Current drawable size in CSS pixels (physical == CSS: DPR 1,
    /// see module docs), falling back to the requested size before
    /// the window exists.
    fn current_viewport(&self) -> Size {
        match self.window {
            Some(window) => {
                let (width, height) = window.inner_size();
                #[allow(clippy::cast_precision_loss)]
                Size {
                    width: width as f32,
                    height: height as f32,
                }
            }
            None => self.requested,
        }
    }

    /// Window title: address buffer in address mode, else the
    /// current page URL (or opening input).
    fn update_title(&self) {
        let Some(window) = self.window else {
            return;
        };
        let title = if self.chrome.address_mode {
            format!("Rustium — {}_", self.address_buf)
        } else {
            let label = self
                .session
                .as_ref()
                .and_then(|session| session.url())
                .map_or_else(
                    || match &self.source {
                        Source::File(path) => path.clone(),
                        Source::Url(url) => url.clone(),
                    },
                    str::to_owned,
                );
            format!("Rustium — {label}")
        };
        window.window().set_title(&title);
    }

    fn report_errors_once(&mut self) {
        if self.parse_errors_reported {
            return;
        }
        self.parse_errors_reported = true;
        let Some(session) = self.session.as_ref() else {
            return;
        };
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
        for error in session.load_errors() {
            eprintln!("load error: {error}");
        }
    }

    /// Loads a local HTML file into a fresh session.
    fn load_file(&mut self, path: &str) {
        let html = match std::fs::read_to_string(path) {
            Ok(html) => html,
            Err(err) => Self::fail(&format!("reading {path}: {err}")),
        };
        let viewport = self.current_viewport();
        match PageSession::new(&html, viewport) {
            Ok(session) => {
                self.session = Some(session);
                self.source = Source::File(path.to_owned());
            }
            Err(err) => Self::fail(&format!("rendering: {err}")),
        }
        self.report_errors_once();
        self.update_title();
    }

    /// Persists cookies + history (best-effort, warned on failure).
    fn persist(&self) {
        if let Err(error) = self.profile.save_cookie_jar(&self.jar) {
            eprintln!("warning: saving cookies: {error}");
        }
        if let Err(error) = self.profile.save_history(&self.history) {
            eprintln!("warning: saving history: {error}");
        }
        if let Some(session) = self.session.as_ref()
            && let Some(origin) = session.url().and_then(origin_key)
            && let Err(error) = self
                .profile
                .save_storage(&origin, &session.local_storage_entries())
        {
            eprintln!("warning: saving web storage: {error}");
        }
    }

    /// Loads a URL into a fresh navigation session (shared jar).
    fn load_url(&mut self, url: &str) {
        let viewport = self.current_viewport();
        // Seed localStorage for the origin from the on-disk profile
        // before scripts run (ADR-0065).
        let profile = self.profile.clone();
        let storage_for = move |origin: &str| profile.load_storage(origin);
        match PageSession::load_url_with_storage(url, viewport, Arc::clone(&self.jar), &storage_for)
        {
            Ok(session) => {
                if let Some(final_url) = session.url() {
                    self.history.push(final_url.to_owned());
                    self.source = Source::Url(final_url.to_owned());
                }
                self.session = Some(session);
            }
            Err(err) => Self::fail(&format!("loading {url}: {err}")),
        }
        self.last_sync = Instant::now();
        self.report_errors_once();
        self.persist();
        self.update_title();
    }

    /// (Re)loads whatever the window currently shows.
    fn reload(&mut self) {
        match self.source.clone() {
            Source::File(path) => self.load_file(&path),
            Source::Url(url) => self.load_url(&url),
        }
    }

    fn go_back(&mut self) {
        if let Some(url) = self.history.back().map(str::to_owned) {
            self.load_url(&url);
        }
    }

    fn go_forward(&mut self) {
        if let Some(url) = self.history.forward().map(str::to_owned) {
            self.load_url(&url);
        }
    }

    /// Builds or repaints the page session at `viewport`.
    fn rerender(&mut self, viewport: Size) {
        if self.session.is_some() {
            if let Some(session) = self.session.as_mut()
                && let Err(err) = session.repaint(viewport)
            {
                Self::fail(&format!("repainting: {err}"));
            }
            return;
        }
        match self.source.clone() {
            Source::File(path) => self.load_file(&path),
            Source::Url(url) => self.load_url(&url),
        }
    }

    /// If the session URL changed under an interaction (anchor or
    /// form navigation inside the session), record it in history.
    fn note_url_change(&mut self, before: Option<&str>) {
        let now = self
            .session
            .as_ref()
            .and_then(|session| session.url())
            .map(str::to_owned);
        if let Some(now) = now
            && Some(now.as_str()) != before
        {
            self.history.push(now.clone());
            self.source = Source::Url(now);
            self.update_title();
        }
    }

    fn session_url(&self) -> Option<String> {
        self.session
            .as_ref()
            .and_then(|session| session.url())
            .map(str::to_owned)
    }

    /// Dispatches a left-button press as a DOM click at the cursor,
    /// then repaints. Hit testing is host-side (ADR-0018).
    fn click(&mut self) {
        let viewport = self.current_viewport();
        let (x, y) = self.cursor;
        let before = self.session_url();
        let result = {
            let Some(session) = self.session.as_mut() else {
                return;
            };
            session.click_at(x, y, viewport)
        };
        match result {
            Ok(_) => self.note_url_change(before.as_deref()),
            Err(err) => Self::fail(&format!("click event: {err}")),
        }
    }

    /// Handles one key press at the application layer. Returns the
    /// app-level action to perform, if any.
    fn on_key(&mut self, event: &KeyEvent) -> KeyAction {
        if self.chrome.address_mode {
            return self.on_address_key(event);
        }
        if self.chrome.ctrl
            && let Key::Character(text) = &event.logical_key
        {
            match text.as_str() {
                "l" | "L" => {
                    self.chrome.address_mode = true;
                    self.address_buf = self
                        .session
                        .as_ref()
                        .and_then(|session| session.url())
                        .unwrap_or_default()
                        .to_owned();
                    self.update_title();
                    return KeyAction::None;
                }
                "r" | "R" => return KeyAction::Reload,
                "q" | "Q" => return KeyAction::Exit,
                _ => {}
            }
        }
        if self.chrome.alt {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowLeft) => return KeyAction::Back,
                Key::Named(NamedKey::ArrowRight) => return KeyAction::Forward,
                _ => {}
            }
        }
        // Scroll keys go to the document unless a text field has
        // focus (then the page sees the key instead).
        let editable = self
            .session
            .as_ref()
            .is_some_and(PageSession::focused_is_editable);
        let viewport = self.current_viewport();
        if !editable
            && let Some(delta) = scroll_delta(&event.logical_key, viewport)
            && let Some(session) = self.session.as_mut()
        {
            match session.scroll_document(delta, viewport) {
                Ok(_) => self.present(),
                Err(err) => Self::fail(&format!("scrolling: {err}")),
            }
            return KeyAction::None;
        }
        // Everything else is page input.
        let before = self.session_url();
        if let Some(key_name) = key_name(&event.logical_key)
            && let Some(session) = self.session.as_mut()
        {
            match session.key_at(&key_name, viewport) {
                Ok(_) => {
                    self.note_url_change(before.as_deref());
                    self.present();
                }
                Err(err) => Self::fail(&format!("key event: {err}")),
            }
        }
        KeyAction::None
    }

    /// Key handling while the address buffer is being edited.
    fn on_address_key(&mut self, event: &KeyEvent) -> KeyAction {
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.chrome.address_mode = false;
                self.update_title();
            }
            Key::Named(NamedKey::Enter) => {
                self.chrome.address_mode = false;
                let taken = std::mem::take(&mut self.address_buf);
                let target = normalize_address(&taken);
                self.update_title();
                if !target.is_empty() {
                    return KeyAction::Navigate(target);
                }
            }
            Key::Named(NamedKey::Backspace) => {
                self.address_buf.pop();
                self.update_title();
            }
            Key::Character(text) => {
                self.address_buf.push_str(text);
                self.update_title();
            }
            _ => {}
        }
        KeyAction::None
    }

    /// Composites and presents the current display list at the
    /// window's physical size (DPR treated as 1; documented limitation).
    fn present(&mut self) {
        let (Some(window), Some(session)) = (self.window, self.session.as_ref()) else {
            return;
        };
        let (width, height) = window.inner_size();
        #[allow(clippy::cast_precision_loss)]
        let viewport = Size {
            width: width as f32,
            height: height as f32,
        };
        match self.presenter.as_mut() {
            Some(Presenter::Gpu(renderer)) => {
                if let Err(err) = renderer.present(window, session.display_list(), viewport) {
                    Self::fail(&format!("presenting: {err}"));
                }
            }
            Some(Presenter::Software(soft)) => {
                if let Err(err) = soft.present(session.display_list(), viewport) {
                    Self::fail(&format!("presenting (software): {err}"));
                }
            }
            None => {}
        }
    }
}

/// Document-scroll delta for a navigation key, if it is one.
/// The origin key used for storage persistence (ADR-0065):
/// `scheme://host[:port]`, or `None` if the URL has no origin.
fn origin_key(url: &str) -> Option<String> {
    rustium_security::Origin::parse(url)
        .ok()
        .map(|origin| origin.to_string())
}

fn scroll_delta(key: &Key, viewport: Size) -> Option<f32> {
    let page = (viewport.height * 0.9).max(1.0);
    match key {
        Key::Named(NamedKey::ArrowDown) => Some(40.0),
        Key::Named(NamedKey::ArrowUp) => Some(-40.0),
        Key::Named(NamedKey::PageDown | NamedKey::Space) => Some(page),
        Key::Named(NamedKey::PageUp) => Some(-page),
        // Home/End are deltas to the extremes, handled by clamping
        // in scroll_document with a huge step.
        Key::Named(NamedKey::Home) => Some(-f32::INFINITY),
        Key::Named(NamedKey::End) => Some(f32::INFINITY),
        _ => None,
    }
}

/// The `key` string dispatched to the page for one logical key.
fn key_name(key: &Key) -> Option<String> {
    match key {
        Key::Character(text) => Some(text.to_string()),
        Key::Named(named) => Some(match named {
            NamedKey::Enter => "Enter".to_owned(),
            NamedKey::Backspace => "Backspace".to_owned(),
            NamedKey::Escape => "Escape".to_owned(),
            NamedKey::Tab => "Tab".to_owned(),
            NamedKey::ArrowUp => "ArrowUp".to_owned(),
            NamedKey::ArrowDown => "ArrowDown".to_owned(),
            NamedKey::ArrowLeft => "ArrowLeft".to_owned(),
            NamedKey::ArrowRight => "ArrowRight".to_owned(),
            NamedKey::PageUp => "PageUp".to_owned(),
            NamedKey::PageDown => "PageDown".to_owned(),
            NamedKey::Home => "Home".to_owned(),
            NamedKey::End => "End".to_owned(),
            NamedKey::Space => " ".to_owned(),
            NamedKey::Delete => "Delete".to_owned(),
            _ => return None,
        }),
        _ => None,
    }
}

/// Bare hosts typed into the address buffer get `https://`.
fn normalize_address(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let title = match &self.source {
            Source::File(path) => format!("Rustium — {path}"),
            Source::Url(url) => format!("Rustium — {url}"),
        };
        let attributes = WindowAttributes::default()
            .with_title(title)
            .with_inner_size(LogicalSize::new(
                self.requested.width,
                self.requested.height,
            ));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => window,
            Err(err) => Self::fail(&format!("creating the window: {err}")),
        };
        let host: &'static WinitWindow = Box::leak(Box::new(WinitWindow::new(window)));
        let presenter = match GpuRenderer::for_window(host) {
            Ok(renderer) => Presenter::Gpu(Box::new(renderer)),
            Err(gpu_error) => {
                eprintln!(
                    "warning: GPU renderer unavailable ({gpu_error}); \
                     falling back to software presentation"
                );
                match SoftPresenter::new(host) {
                    Ok(soft) => Presenter::Software(soft),
                    Err(err) => Self::fail(&format!(
                        "initializing presentation (gpu: {gpu_error}; software: {err})"
                    )),
                }
            }
        };
        self.presenter = Some(presenter);
        self.window = Some(host);
        self.rerender(self.requested);
        self.present();
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(16),
        ));
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                self.persist();
                event_loop.exit();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.chrome.ctrl = state.control_key();
                self.chrome.alt = state.alt_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    match self.on_key(&event) {
                        KeyAction::Exit => {
                            self.persist();
                            event_loop.exit();
                        }
                        KeyAction::Reload => {
                            self.reload();
                            self.present();
                        }
                        KeyAction::Back => {
                            self.go_back();
                            self.present();
                        }
                        KeyAction::Forward => {
                            self.go_forward();
                            self.present();
                        }
                        KeyAction::Navigate(url) => {
                            self.load_url(&url);
                            self.present();
                        }
                        KeyAction::None => {}
                    }
                }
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
                let viewport = self.current_viewport();
                if let Some(session) = self.session.as_mut() {
                    match session.scroll_at(
                        self.cursor.0,
                        self.cursor.1,
                        delta_x,
                        delta_y,
                        viewport,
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

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Sync the virtual clock with real elapsed time; wake at
        // the next timer deadline instead of busy-polling.
        let now = Instant::now();
        let delta_ms =
            u64::try_from(now.duration_since(self.last_sync).as_millis()).unwrap_or(u64::MAX);
        self.last_sync = now;
        let mut fired = 0usize;
        if let Some(session) = self.session.as_mut()
            && delta_ms > 0
        {
            match session.advance_time(delta_ms) {
                Ok(count) => fired = count,
                Err(err) => Self::fail(&format!("advancing timers: {err}")),
            }
        }
        if fired > 0 {
            self.present();
        }
        let wake_in = self.session.as_ref().and_then(|session| {
            session
                .next_timer_deadline()
                .map(|due| due.saturating_sub(session.virtual_now()))
        });
        match wake_in {
            Some(ms) => event_loop.set_control_flow(ControlFlow::WaitUntil(
                now + Duration::from_millis(ms.max(1)),
            )),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}
