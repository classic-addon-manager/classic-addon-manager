//! Scenes: a [`World`], the page the window shows and the clicks that lead to the state worth looking at. `shots`
//! renders them and `perf` times their frames. They come from `tests/local/scenes.rs` (see AGENTS.md).
use std::time::Duration;

use classic_addon_manager::PageId;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, Bounds, ScrollDelta, Window, point, px};

use super::Session;
use super::driver::Driver;
use super::world::World;

pub struct Scene {
    /// Lowercase words joined by `-`, also the name of its output folder and baseline.
    pub name: &'static str,
    pub about: &'static str,
    pub world: fn() -> World,
    pub act: fn(&mut Stage),
}

impl Scene {
    /// Opens the scene: a fresh app on its world, its actions played and every resulting task and timer run.
    pub fn open(&self, pixels: bool) -> Session {
        let mut session = Session::open(&(self.world)(), pixels);
        (self.act)(&mut session.stage());
        session
    }
}

/// A perf case: a scene-like starting state and what changes before each timed frame.
pub struct PerfCase {
    pub name: &'static str,
    pub about: &'static str,
    pub world: fn() -> World,
    /// Brings the window into the state the case times, like a scene's actions.
    pub act: fn(&mut Stage),
    /// Runs before frame `n` is drawn.
    pub before_frame: fn(&mut Stage, usize),
    /// Redraws the whole window each frame, as `window.refresh()` does. `false` draws only what `before_frame`
    /// changed, as the running app does for a hover, a keystroke or an animation tick.
    pub refresh: bool,
}

/// The scenes of `tests/local/scenes.rs`.
pub fn all() -> Vec<&'static Scene> {
    let scenes: Vec<&'static Scene> = super::local::scenes().iter().collect();
    for (i, scene) in scenes.iter().enumerate() {
        assert!(!scenes[..i].iter().any(|s| s.name == scene.name), "two scenes are named {}", scene.name);
    }
    scenes
}

/// The scenes whose name contains one of `filters`, all of them without filters.
pub fn matching(filters: &[String]) -> Vec<&'static Scene> {
    all().into_iter().filter(|s| filters.is_empty() || filters.iter().any(|f| s.name.contains(f.as_str()))).collect()
}

/// Test clock a step of the stage lets pass, enough for the app's shortest-visible spinners (500 ms) and transitions.
pub const SETTLE: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_millis(50);

/// Plays user actions on the scene window. Each action is followed by [`Stage::idle`].
pub struct Stage<'a> {
    pub driver: &'a mut Driver,
    pub window: AnyWindowHandle,
}

impl Stage<'_> {
    /// Runs every ready task and lets [`SETTLE`] of test clock pass in small steps, drawing a frame after each, so
    /// loads finish, spinners hide and the element tree is current.
    pub fn idle(&mut self) {
        self.wait(SETTLE);
    }

    /// Lets `time` of test clock pass, drawing a frame every 50 ms of it.
    pub fn wait(&mut self, time: Duration) {
        let mut passed = Duration::ZERO;
        self.driver.run_until_parked();
        while passed < time {
            self.driver.advance_clock(TICK);
            self.driver.draw(self.window);
            passed += TICK;
        }
    }

    /// Switches the shell to `page`, like a click on its sidebar entry.
    pub fn navigate(&mut self, page: PageId) {
        self.window(|window, cx| classic_addon_manager::navigate(page, window, cx));
        self.idle();
    }

    /// Clicks the centre of the element with this id. It must be observed: see `.test_support()` in AGENTS.md.
    pub fn click(&mut self, id: &'static str) {
        self.window(|window, cx| window.click(id, cx));
        self.idle();
    }

    pub fn hover(&mut self, id: &'static str) {
        self.window(|window, cx| window.hover(id, cx));
        self.idle();
    }

    /// Scrolls the element with this id by `lines` (positive scrolls down).
    pub fn scroll(&mut self, id: &'static str, lines: f32) {
        self.window(|window, cx| window.scroll(id, ScrollDelta::Lines(point(0.0, -lines)), cx));
        self.idle();
    }

    /// Presses a key on the focused element, such as `escape`, `enter` or `ctrl-f`.
    pub fn press(&mut self, key: &str) {
        self.window(|window, cx| window.press(key, cx));
        self.idle();
    }

    /// Types `text` into the focused element.
    pub fn input(&mut self, text: &str) {
        self.window(|window, cx| window.input(text, cx));
        self.idle();
    }

    /// Runs `f` on the window, for checks and actions the stage has no method for.
    pub fn window<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.driver.update_window(self.window, f)
    }

    /// The window's content bounds in logical pixels.
    pub fn bounds(&mut self) -> Bounds<gpui_kit::Pixels> {
        self.window(|window, _| Bounds { origin: point(px(0.0), px(0.0)), size: window.viewport_size() })
    }
}
