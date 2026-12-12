//! The dev harness: the app's real window in one GPUI app per scene, fed by fixture data instead of the network and
//! driven by a test dispatcher, so `shots`, `perf` and `ui` see the same app on every run. See AGENTS.md.
#![allow(dead_code, reason = "each test target uses a different part of the harness")]

#[cfg(windows)]
mod desktop;
pub mod diff;
pub mod driver;
pub mod local;
pub mod scenes;
pub mod transport;
pub mod world;

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use classic_addon_manager::{Assets, init, open_window, set_app_version, window_options, window_size};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Bounds, point, px};

pub use driver::Driver;
pub use scenes::Stage;
#[allow(unused_imports, reason = "the API of local scenes and tests, which a target may not use")]
pub use transport::Reply;
#[allow(unused_imports, reason = "the API of local scenes and tests, which a target may not use")]
pub use world::{Listing, World};

use transport::{FixtureHttpClient, Routes};

/// `<workspace>/target/harness/<renderer>`, where reports, captures and the app log go. It stays in the source tree
/// even when `CARGO_TARGET_DIR` points elsewhere, so a container run writes where the host can read it.
pub fn out_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.ancestors().nth(2).unwrap().join("target").join("harness").join(driver::renderer_key())
}

/// Serializes sessions: the fixture server, the session token and the frozen clock belong to the whole process.
fn session_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// A running app with the scene window open. Dropping it closes the app and deletes its files.
pub struct Session {
    pub driver: Driver,
    pub window: AnyWindowHandle,
    routes: Routes,
    _sandbox: tempfile::TempDir,
    _lock: MutexGuard<'static, ()>,
}

impl Session {
    /// Starts a fresh app on `world` and opens its window, then runs the startup until it is idle. `pixels` picks a
    /// renderer that can capture frames (see [`Driver::pixels`]).
    pub fn open(world: &World, pixels: bool) -> Self {
        let lock = session_lock();
        let out = out_dir();
        std::fs::create_dir_all(&out).unwrap();
        cam_core::logger::init(Some(out), false);
        cam_core::clock::freeze(world::frozen_now());

        let routes = transport::routes();
        routes.clear();
        let sandbox = tempfile::tempdir().unwrap();
        let backend = world.install(sandbox.path(), &routes);

        let mut driver = if pixels { Driver::pixels(Assets) } else { Driver::logic(Assets) };
        let http = FixtureHttpClient::new(routes.clone());
        let opening = driver.update(|cx| {
            cam_ui::http_client::install_test_client(cx, http);
            init(cx, backend);
            set_app_version(cx, world::APP_VERSION);
            let mut options = window_options(Bounds { origin: point(px(0.0), px(0.0)), size: window_size() });
            options.show = false;
            options.focus = false;
            open_window(options, cx)
        });
        driver.run_until_parked();
        let window = futures::FutureExt::now_or_never(opening)
            .expect("the window opens once the app is parked")
            .expect("open the app window");
        driver.set_content_size(window, window_size());
        let mut session = Self { driver, window, routes, _sandbox: sandbox, _lock: lock };
        session.stage().idle();
        session
    }

    pub fn stage(&mut self) -> Stage<'_> {
        Stage { driver: &mut self.driver, window: self.window }
    }

    /// Requests no fixture answered, each once: `GET /addon/X/releases`, or the URL of an image.
    pub fn misses(&self) -> Vec<String> {
        self.routes.misses()
    }

    /// Whether the element with `id` was drawn in the last frame and is visible. Elements need `.test_support()`.
    pub fn shows(&mut self, id: &'static str) -> bool {
        self.stage().window(|window, _| window.try_find(id).is_some_and(|e| e.visible()))
    }

    /// Captures the window once it stopped changing: frames are drawn a display frame of real time apart (the
    /// app's animations follow the wall clock) until two in a row are the same. `settled` is false when the window
    /// still moved after a second.
    pub fn capture(&mut self) -> anyhow::Result<Capture> {
        const FRAME: std::time::Duration = std::time::Duration::from_millis(16);
        let scale = self.driver.scale_factor(self.window);
        let mut last = self.driver.capture(self.window)?;
        for _ in 0..60 {
            std::thread::sleep(FRAME);
            self.driver.advance_clock(FRAME);
            let next = self.driver.capture(self.window)?;
            if next == last {
                return Ok(Capture { image: next, settled: true, scale });
            }
            last = next;
        }
        Ok(Capture { image: last, settled: false, scale })
    }
}

pub struct Capture {
    pub image: image::RgbaImage,
    pub settled: bool,
    /// Device pixels per logical pixel.
    pub scale: f32,
}
