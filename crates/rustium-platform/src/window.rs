//! The engine's windowing boundary (ADR-0010).
//!
//! [`WindowHost`] is the only OS surface the renderer sees: a host that
//! can expose raw window/display handles (for GPU surface creation),
//! report its drawable size and request redraws. Engine crates know
//! nothing about GUI toolkits; the winit-backed implementation below is
//! feature-gated and used by the test browser, which owns the event
//! loop itself.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// A host that can own a drawable window surface (ADR-0010).
///
/// Implementations must expose the raw window and display handles that
/// `wgpu`'s safe `create_surface` consumes, so the renderer can present
/// without ever touching platform APIs.
pub trait WindowHost: HasWindowHandle + HasDisplayHandle + Sync {
    /// The drawable size in physical pixels (device pixels).
    fn inner_size(&self) -> (u32, u32);

    /// Requests that the host's event loop schedules a redraw.
    fn request_redraw(&self);
}

#[cfg(feature = "winit")]
mod winit_window {
    use raw_window_handle::{HandleError, HasDisplayHandle, HasWindowHandle};

    use super::WindowHost;

    /// A [`WindowHost`] backed by a `winit` window (ADR-0010). The
    /// application (the test browser) owns the event loop and passes
    /// this to the renderer; the engine only sees the trait.
    #[derive(Debug)]
    pub struct WinitWindow {
        window: winit::window::Window,
    }

    impl WinitWindow {
        /// Wraps a `winit` window created by the application.
        #[must_use]
        pub fn new(window: winit::window::Window) -> Self {
            Self { window }
        }

        /// The wrapped `winit` window (for the event loop owner).
        #[must_use]
        pub fn window(&self) -> &winit::window::Window {
            &self.window
        }
    }

    impl WindowHost for WinitWindow {
        fn inner_size(&self) -> (u32, u32) {
            let size = self.window.inner_size();
            (size.width, size.height)
        }

        fn request_redraw(&self) {
            self.window.request_redraw();
        }
    }

    // Forwarded verbatim: winit's rwh_06 impls are safe to call through
    // this wrapper because the wrapper lives as long as the window.
    impl HasWindowHandle for WinitWindow {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
            self.window.window_handle()
        }
    }

    impl HasDisplayHandle for WinitWindow {
        fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
            self.window.display_handle()
        }
    }

    #[cfg(test)]
    mod tests {
        // Compile-time check: assigning a function that takes a trait
        // object requires `dyn WindowHost` to be constructible, i.e.
        // the trait stays object-safe (it is used as `dyn WindowHost`
        // in `GpuRenderer::present`).
        #[test]
        fn window_host_is_object_safe() {
            // Type-level assertion: naming `dyn WindowHost` as an
            // unsized type argument requires the trait to be
            // dyn-compatible (object-safe), which
            // `GpuRenderer::present` relies on via `&dyn WindowHost`.
            fn assert_object_safe<T: ?Sized>() {}
            assert_object_safe::<dyn super::WindowHost>();
        }
    }
}

#[cfg(feature = "winit")]
pub use winit_window::WinitWindow;
