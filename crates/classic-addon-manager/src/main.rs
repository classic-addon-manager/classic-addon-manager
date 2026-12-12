//! Classic Addon Manager. Bootstrap: CLI flag, single instance, logging, then the window from the library.
// Release builds link as a GUI app on Windows so launching doesn't spawn a console, debug keeps the console for stderr.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::sync::Arc;

use cam_core::{Backend, headless, ipc, logger, paths::Paths, startup};
use cam_ui::components::{ErrorItem, error_dialog};
use classic_addon_manager::{Assets, forward_deeplinks, init, open_window, window_options, window_size};
use gpui_kit::{App, AppContext as _, Bounds};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `--check-updates`: headless addon update check, no window.
    let check_updates = startup::is_check_updates_mode(&args);
    let paths = Paths::from_env();
    logger::init(paths.as_ref().ok().map(|p| p.config.clone()), check_updates);
    install_panic_hook();
    let paths = match paths {
        Ok(paths) => paths,
        Err(e) => {
            log::error!("Cannot start: {e:#}");
            eprintln!("{}: {e:#}", startup::FATAL_ERROR_TITLE);
            std::process::exit(1);
        }
    };
    let backend = Arc::new(Backend::new(paths));

    if check_updates {
        std::process::exit(headless::run(&backend));
    }

    // GUI mode: config bootstrap + single-instance check (a deeplink is forwarded to the running instance).
    let outcome = startup::run_startup(&backend, args.first().map(String::as_str));
    let Some(mut instance) = outcome.instance else {
        for e in &outcome.errors {
            eprintln!("{}: {}: {}", startup::FATAL_ERROR_TITLE, e.title, e.message);
            if let Some(details) = &e.details {
                eprintln!("{details}");
            }
        }
        std::process::exit(0);
    };
    let startup_errors = outcome.errors;

    // Arm the single-instance IPC server right away (before the slow GPU/window init) so a second launch always
    // finds us. Deeplinks, including an addon link this process was launched with, are queued until the UI is up.
    let (deeplink_tx, deeplink_rx) = async_channel::unbounded::<ipc::Deeplink>();
    // Registering the scheme handler writes a .desktop file in $HOME; skip while sandboxed.
    if !backend.paths.sandboxed {
        ipc::register_deeplink();
    }
    instance.start_server(move |link| {
        let _ = deeplink_tx.send_blocking(link);
    });

    gpui_kit::application().with_assets(Assets).run(move |cx: &mut App| {
        init(cx, backend);
        let bounds = Bounds::centered(None, window_size(), cx);
        let opening = open_window(window_options(bounds), cx);
        cx.spawn(async move |cx| {
            let window = opening.await.expect("failed to open window");
            cx.update(|cx| {
                forward_deeplinks(window, deeplink_rx, cx);
                // Startup problems are shown in one in-app error dialog listing every one of them.
                let items: Vec<_> = startup_errors
                    .into_iter()
                    .map(|e| {
                        let item = ErrorItem::new(e.title, e.message);
                        match e.details {
                            Some(details) => item.details(details),
                            None => item,
                        }
                    })
                    .collect();
                if !items.is_empty() {
                    let _ = cx.update_window(window, |_, window, cx| error_dialog::open(window, cx, items));
                }
            })
        })
        .detach();

        cx.on_window_closed(move |cx, _window_id| {
            if cx.windows().is_empty() {
                instance.cleanup();
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Writes every panic to the log. Windows release builds have no console, so stderr alone leaves no trace.
/// Stack overflows abort without running the hook.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        let thread = std::thread::current();
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("panic in thread '{}' at {location}: {payload}\n{backtrace}", thread.name().unwrap_or("<unnamed>"),);
        logger::sync();
        default_hook(info);
    }));
}
