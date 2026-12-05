//! One GPUI app on a test dispatcher: its tasks run when the harness says so and its timers fire when the harness
//! advances the clock, so every run of a scene takes the same steps.
//!
//! [`Driver::pixels`] renders like the shipped app. On Windows that is the real platform with its DirectX renderer
//! (see `desktop`), elsewhere GPUI's headless platform with the platform's text system and headless renderer (wgpu on
//! Linux, Metal on macOS). [`Driver::logic`] has no renderer and runs anywhere, for tests that only read state.
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, AppContext as _, AssetSource, HeadlessAppContext, PlatformTextSystem, Window};
use image::RgbaImage;

/// Seed of the dispatcher's task order. `SEED=<n>` picks another one to shake out order-dependent bugs.
fn seed() -> u64 {
    std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// Whether the harness redraws the whole window on each frame. `CAM_DIRTY_FRAMES=1` draws only what changed, as the
/// running app does, so a shot shows what a cached view failed to redraw.
fn full_redraw() -> bool {
    std::env::var_os("CAM_DIRTY_FRAMES").is_none()
}

fn text_system() -> Arc<dyn PlatformTextSystem> {
    thread_local! {
        // One per thread: building a platform for each app would leak its threads on Linux.
        static TEXT_SYSTEM: Arc<dyn PlatformTextSystem> = gpui_kit::platform::current_platform(true).text_system();
    }
    TEXT_SYSTEM.with(Arc::clone)
}

enum Inner {
    Headless(HeadlessAppContext),
    #[cfg(windows)]
    Desktop {
        app: gpui_kit::ApplicationHandle,
        dispatcher: gpui_kit::TestDispatcher,
    },
}

pub struct Driver {
    inner: Inner,
}

impl Driver {
    /// An app that renders and captures frames like the shipped one.
    pub fn pixels(assets: impl AssetSource) -> Self {
        #[cfg(windows)]
        {
            use std::rc::Rc;

            use gpui_kit::{
                Application, BackgroundExecutor, ForegroundExecutor, GraphicalEnvironment, Platform, TestDispatcher,
                WindowingRequest,
            };

            use super::desktop::DesktopTestPlatform;

            thread_local! {
                // One real platform per thread, shared by the apps the harness starts one after another. Its `run`
                // would attach the GPU, the harness never calls it.
                static PLATFORM: Rc<dyn Platform> = {
                    // Windows of a DPI-unaware thread get 96 DPI on any monitor, so captures are 1x on every machine.
                    // SAFETY: plain Win32 call with a predefined context handle.
                    unsafe { win32::SetThreadDpiAwarenessContext(win32::DPI_AWARENESS_CONTEXT_UNAWARE) };
                    let platform = gpui_kit::platform::current_platform(false);
                    let windowed = platform.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()));
                    gpui_kit::block_on(windowed).expect("attach the GPU");
                    platform
                };
            }
            let dispatcher = TestDispatcher::new(seed());
            let shared = Arc::new(dispatcher.clone());
            let platform = DesktopTestPlatform::new(
                PLATFORM.with(Rc::clone),
                BackgroundExecutor::new(shared.clone()),
                ForegroundExecutor::new(shared),
            );
            let app = Application::with_platform(Rc::new(platform)).with_assets(assets).run_embedded(|_| {});
            Self { inner: Inner::Desktop { app, dispatcher } }
        }
        #[cfg(not(windows))]
        {
            Self::headless(assets, true)
        }
    }

    /// An app without a renderer: it lays out and paints scenes, but can't turn them into pixels.
    pub fn logic(assets: impl AssetSource) -> Self {
        Self::headless(assets, false)
    }

    fn headless(assets: impl AssetSource, render: bool) -> Self {
        let cx = HeadlessAppContext::with_platform(text_system(), Arc::new(assets), move || {
            if render { gpui_kit::platform::current_headless_renderer() } else { Ok(None) }
        });
        Self { inner: Inner::Headless(cx) }
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        match &mut self.inner {
            Inner::Headless(cx) => cx.update(f),
            #[cfg(windows)]
            Inner::Desktop { app, .. } => app.update(f),
        }
    }

    pub fn update_window<R>(&mut self, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.update(|cx| cx.update_window(window, |_, window, cx| f(window, cx)).expect("the scene window closed"))
    }

    /// Runs every task that is ready, and the ones those make ready.
    pub fn run_until_parked(&self) {
        match &self.inner {
            Inner::Headless(cx) => cx.run_until_parked(),
            #[cfg(windows)]
            Inner::Desktop { dispatcher, .. } => dispatcher.run_until_parked(),
        }
    }

    /// Moves the test clock on, then runs what became ready. Timers fire, wall-clock time doesn't pass.
    pub fn advance_clock(&self, by: Duration) {
        match &self.inner {
            Inner::Headless(cx) => cx.advance_clock(by),
            #[cfg(windows)]
            Inner::Desktop { dispatcher, .. } => dispatcher.advance_clock(by),
        }
        self.run_until_parked();
    }

    /// Runs what the window asked to do on its next frame (animations, `on_next_frame`), as the platform does before
    /// it draws one. The harness has no frame loop of its own.
    pub fn next_frame(&mut self, window: AnyWindowHandle) {
        self.update_window(window, |window, cx| {
            window.simulate_next_frame(cx);
        });
    }

    /// Lays out and paints a full frame of `window` (see [`full_redraw`]).
    pub fn draw(&mut self, window: AnyWindowHandle) {
        self.next_frame(window);
        self.update_window(window, |window, cx| {
            if full_redraw() {
                window.refresh();
            }
            window.draw(cx).clear(cx);
        });
    }

    /// Draws a full frame of `window` (see [`full_redraw`]) and reads its pixels back.
    pub fn capture(&mut self, window: AnyWindowHandle) -> anyhow::Result<RgbaImage> {
        self.next_frame(window);
        self.update_window(window, |window, cx| {
            if full_redraw() {
                window.refresh();
            }
            window.draw(cx).clear(cx);
            window.render_to_image()
        })
    }

    /// Device pixels per logical pixel of `window`.
    pub fn scale_factor(&mut self, window: AnyWindowHandle) -> f32 {
        self.update_window(window, |window, _| window.scale_factor())
    }

    /// Gives `window` a content area of `size`. A hidden Windows window keeps the size Windows picked until it is
    /// shown, and gpui resizes it from its message loop, which the harness doesn't run. So the harness sets the size
    /// itself, outside any app update: the resize message then reaches gpui at once. It also moves the window far
    /// off-screen: gpui reads the real cursor position, which would otherwise hover whatever lies under it.
    pub fn set_content_size(&mut self, window: AnyWindowHandle, size: gpui_kit::Size<gpui_kit::Pixels>) {
        #[cfg(windows)]
        if let Inner::Desktop { .. } = self.inner {
            use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

            let hwnd = self.update_window(window, |window, _| {
                let RawWindowHandle::Win32(handle) = window.window_handle().unwrap().as_raw() else {
                    unreachable!("a Windows window")
                };
                handle.hwnd.get()
            });
            let flags = win32::SWP_NOSIZE | win32::SWP_NOZORDER | win32::SWP_NOACTIVATE;
            // SAFETY: a live window handle of this thread, the flags keep its size, z-order and focus.
            unsafe { win32::SetWindowPos(hwnd, 0, -20_000, -20_000, 0, 0, flags) };
            self.run_until_parked();

            // The first try sets the window rectangle to the content size, the next adds the frame it measured.
            let mut outer = None;
            for _ in 0..3 {
                let (viewport, scale) =
                    self.update_window(window, |window, _| (window.viewport_size(), window.scale_factor()));
                if viewport == size {
                    return;
                }
                let device = |p: gpui_kit::Pixels| (f32::from(p) * scale).round() as i32;
                let want = (device(size.width), device(size.height));
                let have = (device(viewport.width), device(viewport.height));
                let (w, h) = match outer {
                    None => want,
                    Some((w, h)) => (w + want.0 - have.0, h + want.1 - have.1),
                };
                outer = Some((w, h));
                let flags = win32::SWP_NOMOVE | win32::SWP_NOZORDER | win32::SWP_NOACTIVATE;
                // SAFETY: a live window handle of this thread, the flags keep its position, z-order and focus.
                unsafe { win32::SetWindowPos(hwnd, 0, 0, 0, w, h, flags) };
                self.run_until_parked();
            }
            let viewport = self.update_window(window, |window, _| window.viewport_size());
            panic!("the scene window is {viewport:?}, not {size:?}");
        }
        let _ = (window, size);
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        // The headless context shuts its app down itself.
        #[cfg(windows)]
        if let Inner::Desktop { app, .. } = &self.inner {
            app.update(|cx| {
                for window in cx.windows() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                cx.shutdown();
            });
        }
    }
}

/// Names the renderer the pixels come from, which keys the output folder and its baselines: `windows-dx11`,
/// `linux-vulkan` or `macos-metal`.
pub fn renderer_key() -> &'static str {
    if cfg!(windows) {
        "windows-dx11"
    } else if cfg!(target_os = "macos") {
        "macos-metal"
    } else {
        "linux-vulkan"
    }
}

#[cfg(windows)]
mod win32 {
    pub const DPI_AWARENESS_CONTEXT_UNAWARE: isize = -1;
    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOMOVE: u32 = 0x0002;
    pub const SWP_NOZORDER: u32 = 0x0004;
    pub const SWP_NOACTIVATE: u32 = 0x0010;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn SetThreadDpiAwarenessContext(context: isize) -> isize;
        pub fn SetWindowPos(hwnd: isize, insert_after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
}
