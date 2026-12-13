//! The app's window and its state. `main.rs` runs the process around them: the CLI flag, the single instance and the
//! event loop. The dev harness in `tests/` (see AGENTS.md) renders the same window with fixture data.
mod assets;
mod state;
mod ui;

use std::sync::Arc;

use cam_core::{Backend, ipc::Deeplink};
use cam_ui::toast;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Pixels, Size, Task, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowKind, WindowOptions, point, px, size,
};

pub use assets::Assets;
pub use state::app::{FailureStep, UpdatePhase};
pub use ui::{PageId, Shell, navigate};

/// Window logical size in pixels, also the minimum. gpui-kit's `WindowBorder` (hosted by `Root`) draws the
/// client-side shadow margin (Linux only, `SHADOW_SIZE` = 20px in gpui-component 0.9.0) *inside* the window, so the
/// real window is larger by that margin on each side.
const WINDOW_W: f32 = 985.0;
const WINDOW_H: f32 = 640.0;
#[cfg(target_os = "linux")]
const SHADOW_MARGIN: f32 = 20.0;
#[cfg(not(target_os = "linux"))]
const SHADOW_MARGIN: f32 = 0.0;

/// The window's size when it opens, which is also its minimum, shadow margin included.
pub fn window_size() -> Size<Pixels> {
    let margin = SHADOW_MARGIN * 2.0;
    size(px(WINDOW_W + margin), px(WINDOW_H + margin))
}

/// Sets up gpui-kit, the theme, the HTTP client and the stores, then starts restoring the session and loading the
/// settings. Call once, before [`open_window`].
pub fn init(cx: &mut App, backend: Arc<Backend>) {
    gpui_kit::init(cx);
    #[cfg(debug_assertions)]
    ui::inspector::init(cx);
    // Before `cam_ui::init`, which would install the HTTP client without the icon cache.
    ui::install_http_client(cx, &backend.paths.cache);
    // After `gpui_kit::init`: the toast layer is a deferred (priority 50) `Root` plugin.
    cam_ui::init(cx, ui::accent(Default::default()));
    state::init(cx, backend);
    state::bootstrap(cx);
}

/// Makes the app run as `version` instead of [`cam_core::VERSION`]. For the dev harness, whose builds are `dev` and
/// would never see an app update. Call after [`init`], before [`open_window`] starts the update check.
pub fn set_app_version(cx: &mut App, version: &str) {
    state::app_info(cx).update(cx, |info, _| info.version = version.to_owned());
}

/// Lets the dev harness render in-flight updates without replacing the running test executable.
pub fn set_update_phase(cx: &mut App, phase: UpdatePhase, supported: bool) {
    state::app_info(cx).update(cx, |info, cx| {
        info.self_update_supported = supported;
        info.set_phase(phase, cx);
        cx.notify();
    });
}

/// The app window's options at `bounds`: client-side decorations on a transparent background.
pub fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui_kit::TitlebarOptions {
            title: Some("Classic Addon Manager".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(9.0), px(9.0))),
        }),
        window_min_size: Some(window_size()),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::Normal,
        app_id: Some("classic-addon-manager".into()),
        ..Default::default()
    }
}

/// Opens the app window with the [`Shell`] in it. The window exists once the task resolves.
pub fn open_window(options: WindowOptions, cx: &mut App) -> Task<anyhow::Result<AnyWindowHandle>> {
    let opening = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(window, cx)));
    cx.spawn(async move |_| Ok(opening.await?.0))
}

/// Deeplinks (received by the IPC server thread, or the addon link the app was launched with) are passed to the UI
/// thread, which raises the window for each. A sign-in token is saved and the result toasted. An addon link opens
/// that addon's detail view on the Addons page, once the catalog has loaded, without installing anything.
pub fn forward_deeplinks(window: AnyWindowHandle, rx: async_channel::Receiver<Deeplink>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(link) = rx.recv().await {
            match link {
                Deeplink::Auth(token) => sign_in(window, token, cx).await,
                Deeplink::Addon(name) => cx.update(|cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        window.activate_window();
                        ui::open_addon_named(name, window, cx);
                    });
                }),
            }
        }
    })
    .detach();
}

async fn sign_in(window: AnyWindowHandle, token: String, cx: &mut AsyncApp) {
    let save = cx.update(|cx| {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        state::user(cx).update(cx, |u, cx| u.save_token(token, cx))
    });
    let res = save.await;
    cx.update(|cx| match res {
        Ok(()) => {
            toast::success_titled(cx, "Success", "You have successfully signed in.");
        }
        Err(e) => {
            log::error!("Failed to save authentication session: {e:#}");
            toast::error(cx, "Failed to save authentication session.");
        }
    });
}
