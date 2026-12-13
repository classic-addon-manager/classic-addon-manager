//! Non-blocking startup check and self update. The shell shows one notice, on the dashboard or in the sidebar.
mod banner;

use std::time::{Duration, Instant};

use cam_core::{
    api::{self, ApplicationRelease},
    updater::{self, Progress},
    version::semver_gt,
};
use gpui_kit::{App, Task, Window};

use crate::{
    PageId,
    state::{
        self,
        app::{FailureStep, UpdatePhase},
        hold_spinner, run_blocking,
    },
};

pub(super) use banner::{dashboard, restart_screen, sidebar};

/// Returns whether the update UI takes precedence over the support prompt.
pub(super) fn check(cx: &mut App) -> Task<bool> {
    let backend = state::backend(cx);
    let startup = run_blocking(cx, move || {
        let report = updater::consume_update_failure(&backend.paths).unwrap_or_else(|e| {
            log::error!("Reading the last update failure report failed: {e:#}");
            String::new()
        });
        (updater::self_update_supported(), report, backend.config.general().beta_updates)
    });
    let info = state::app_info(cx);
    let lookup = info.update(cx, |s, _| s.begin_update_lookup());
    cx.spawn(async move |cx| {
        let (supported, report, beta) = startup.await;
        // Only the successful branch of each replacement helper passes this flag to the new executable.
        let updated = std::env::args_os().nth(1).is_some_and(|arg| arg == "--updated");
        let had_result = updated || !report.is_empty();
        cx.update(|cx| {
            info.update(cx, |s, cx| {
                s.self_update_supported = supported;
                if !report.is_empty() {
                    s.set_phase(UpdatePhase::Failed { step: FailureStep::PreviousLaunch, details: report }, cx);
                } else if updated {
                    s.set_phase(UpdatePhase::Updated, cx);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(6500)).await;
                        let _ = this.update(cx, |s, cx| {
                            if s.phase == UpdatePhase::Updated {
                                s.set_phase(UpdatePhase::Idle, cx);
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            });
            look_for_update(lookup, beta, cx)
        })
        .await;
        had_result || cx.update(|cx| info.read(cx).has_notice())
    })
}

/// Recheck on the channel the user just chose in Settings.
pub(crate) fn recheck(beta: bool, cx: &mut App) {
    let info = state::app_info(cx);
    if info.read(cx).phase.running() {
        info.update(cx, |s, _| s.deferred_channel = Some(beta));
        return;
    }
    let lookup = info.update(cx, |s, _| s.begin_update_lookup());
    look_for_update(lookup, beta, cx).detach();
}

fn look_for_update(lookup: u64, beta: bool, cx: &mut App) -> Task<()> {
    let info = state::app_info(cx);
    let latest = run_blocking(cx, move || api::latest_application_release(beta));
    cx.spawn(async move |cx| match latest.await {
        Ok(release) => cx.update(|cx| {
            info.update(cx, |s, cx| {
                let found = semver_gt(&release.version, &s.version).then_some(release);
                s.finish_update_lookup(lookup, found, cx);
            })
        }),
        Err(e) => log::error!("Checking for an app update failed: {e:#}"),
    })
}

fn open(window: &mut Window, cx: &mut App) {
    state::app_info(cx).update(cx, |s, cx| {
        s.minimized = false;
        cx.notify();
    });
    super::navigate(PageId::Dashboard, window, cx);
}

fn minimize(cx: &mut App) {
    state::app_info(cx).update(cx, |s, cx| {
        s.details_open = false;
        s.minimized = true;
        cx.notify();
    });
}

pub(super) fn escape(cx: &mut App) -> bool {
    let info = state::app_info(cx);
    let s = info.read(cx);
    if !s.has_notice() || s.minimized || matches!(s.phase, UpdatePhase::Restarting(_) | UpdatePhase::Updated) {
        return false;
    }
    if s.details_open {
        info.update(cx, |s, cx| {
            s.details_open = false;
            cx.notify();
        });
    } else {
        minimize(cx);
    }
    true
}

fn update_now(cx: &mut App) {
    let info = state::app_info(cx);
    let s = info.read(cx);
    if s.phase.running() || !s.self_update_supported {
        return;
    }
    let Some(ApplicationRelease { url, checksum, .. }) = s.update_information.clone() else { return };
    info.update(cx, |s, cx| s.set_phase(UpdatePhase::Downloading { received: 0, total: None }, cx));

    let backend = state::backend(cx);
    let (tx, rx) = async_channel::unbounded();
    let preparing = run_blocking(cx, move || {
        updater::prepare_update(&url, &checksum, move |event| {
            let _ = tx.try_send(event);
        })
    });
    cx.spawn(async move |cx| {
        let mut verifying = None;
        while let Ok(event) = rx.recv().await {
            let phase = match event {
                Progress::Downloading { received, total } => UpdatePhase::Downloading { received, total },
                Progress::Verifying => {
                    verifying = Some(Instant::now());
                    UpdatePhase::Verifying
                }
            };
            cx.update(|cx| info.update(cx, |s, cx| s.set_phase(phase, cx)));
        }
        let prepared = preparing.await;
        if let Some(start) = verifying {
            hold_spinner(start, cx).await;
        }
        let (step, result) = match prepared {
            Ok(update) => {
                for seconds in (1..=4).rev() {
                    cx.update(|cx| info.update(cx, |s, cx| s.set_phase(UpdatePhase::Restarting(seconds), cx)));
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
                cx.update(|cx| info.update(cx, |s, cx| s.set_phase(UpdatePhase::Installing, cx)));
                hold_spinner(Instant::now(), cx).await;
                (FailureStep::Restart, run_blocking(cx, move || update.install(&backend.paths)).await)
            }
            Err(e) => (if verifying.is_some() { FailureStep::Verify } else { FailureStep::Download }, Err(e)),
        };
        if let Err(e) = result {
            log::error!("Update failed: {e:#}");
            let failure = UpdatePhase::Failed { step, details: format!("{e:#}") };
            cx.update(|cx| {
                let deferred = info.update(cx, |s, cx| {
                    s.set_phase(failure, cx);
                    s.deferred_channel.take()
                });
                if let Some(beta) = deferred {
                    recheck(beta, cx);
                }
            });
        }
    })
    .detach();
}
