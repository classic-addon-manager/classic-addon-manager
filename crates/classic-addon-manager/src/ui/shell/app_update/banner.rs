//! Beacon's dashboard and compact sidebar presentations share a single update state.
use cam_core::version::parse_semver;
use cam_ui::{
    components::{Button, ButtonSize, ButtonVariant, spinner},
    icons::{self, Lucide},
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, img, prelude::FluentBuilder as _, px, relative, rgb,
};

use super::super::widgets::TintedButton;
use crate::{
    PageId,
    assets::images,
    state::{
        self, AppInfoState,
        app::{FailureStep, UpdatePhase},
    },
    ui::pages::dashboard::format_bytes,
};

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

struct Notice<'a> {
    info: &'a AppInfoState,
    target: &'a str,
    beta: bool,
    failed: bool,
    manual: bool,
    signal: Hsla,
    background: Hsla,
    border: Hsla,
    art: &'static str,
}

impl<'a> Notice<'a> {
    fn new(info: &'a AppInfoState) -> Self {
        let target = info.update_information.as_ref().map_or("", |r| r.version.trim_start_matches(['v', 'V']));
        let beta = parse_semver(target).is_some_and(|v| !v.pre.is_empty());
        let failed = matches!(info.phase, UpdatePhase::Failed { .. });
        let manual = !info.self_update_supported;
        let (signal, background, border, art) = if failed {
            (0xffac90, 0x281b19, 0x643b32, images::BEACON_FAILURE)
        } else if manual || beta {
            (0xf6cc84, 0x23211b, 0x534535, images::BEACON_AMBER)
        } else {
            (0x63e6b4, 0x0e211e, 0x265046, images::BEACON)
        };
        Self {
            info,
            target,
            beta,
            failed,
            manual,
            signal: color(signal),
            background: color(background),
            border: color(border),
            art,
        }
    }

    fn copy(&self) -> (Lucide, String, String, String) {
        let target = self.target;
        let current = self.info.version.trim_start_matches(['v', 'V']);
        let title = if self.beta { "BETA UPDATE" } else { "APP UPDATE" };
        let label = format!("{title}  ·  {target}");
        match self.info.phase {
            UpdatePhase::Downloading { .. } => (
                icons::DOWNLOAD, label, format!("Downloading… {}", download_label(&self.info.phase)),
                "You can keep browsing. The app will restart after verification.".into(),
            ),
            UpdatePhase::Verifying => (
                icons::REFRESH_CW, label, "Verifying download…".into(),
                "Checking the file against the published SHA-256 checksum.".into(),
            ),
            UpdatePhase::Restarting(seconds) => (
                icons::CIRCLE_CHECK, label, format!("Restarting in {seconds}s…"),
                "Checksum verified. The app will reopen automatically.".into(),
            ),
            UpdatePhase::Failed { step, .. } => {
                let previous = step == FailureStep::PreviousLaunch;
                let heading = match step {
                    FailureStep::Download => "Couldn’t download the update",
                    FailureStep::Verify => "Couldn’t verify the download",
                    FailureStep::Restart => "Couldn’t start the update",
                    FailureStep::PreviousLaunch => "The last update didn’t finish",
                };
                let message = if previous {
                    format!("You’re on {current}. Check the error details before trying again.")
                } else if step == FailureStep::Verify {
                    format!("The update didn’t pass verification. You’re still on {current}.")
                } else {
                    format!("You’re still on {current}. Check the error details or try again.")
                };
                (icons::TRIANGLE_ALERT, if previous { "PREVIOUS UPDATE FAILED" } else { "UPDATE FAILED" }.into(), heading.into(), message)
            }
            _ if self.manual => (
                icons::INFO, "MANUAL UPDATE".into(), format!("Version {target} is available"),
                "Use your package manager or download a fresh copy. Automatic updates require Windows or a Linux AppImage.".into(),
            ),
            _ => (
                if self.beta { icons::lucide("flask") } else { icons::CIRCLE_ARROW_UP },
                title.into(), format!("Classic Addon Manager {target}"),
                if self.beta {
                    format!("You opted into beta updates. This build may be unstable. Updating from {current} restarts the app automatically.")
                } else {
                    format!("You’re on {current}. Updating will restart the app automatically.")
                },
            ),
        }
    }

    fn actions(&self) -> Div {
        let (name, icon) = if self.failed {
            ("Try again", icons::REFRESH_CW)
        } else if self.beta && !self.manual {
            ("Install beta", icons::DOWNLOAD)
        } else {
            ("Update now", icons::DOWNLOAD)
        };
        let amber = !self.failed && (self.beta || self.manual);
        let (bg, hover, ink) = if amber { (0xf2c97e, 0xffda93, 0x241a0c) } else { (0x64e1b4, 0x89edc9, 0x09281f) };
        let primary = TintedButton::new("update-now", color(bg), color(hover), alpha(color(bg), 0.12))
            .disabled(self.manual)
            .has_icon(true)
            .h(px(34.0))
            .px(px(14.0))
            .text_px_tw(13.0)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(ink))
            .child(Icon::new(icon).size(px(15.0)))
            .child(name)
            .on_click(|_, _, cx| super::update_now(cx));
        let later = Button::new("update-later")
            .variant(ButtonVariant::Outline)
            .h(px(34.0))
            .px(px(14.0))
            .text_px_tw(13.0)
            .font_weight(FontWeight::SEMIBOLD)
            .border_color(alpha(Tokens::white(), 0.16))
            .label("Later")
            .on_click(|_, _, cx| super::minimize(cx));
        // What's new appears only with highlights. A release without a summary, or an older server, sends none.
        let extra = if self.failed {
            Some("Error details")
        } else if self.manual {
            Some("Download options")
        } else if self.info.update_information.as_ref().is_some_and(|r| !r.highlights.is_empty()) {
            Some("What’s new")
        } else {
            None
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(!self.target.is_empty(), |d| d.child(primary))
            .child(later)
            .when_some(extra, |d, label| {
                d.child(
                    Button::new("update-more")
                        .variant(ButtonVariant::Ghost)
                        .h(px(34.0))
                        .text_px_tw(13.0)
                        .label(label)
                        .icon_end(if self.info.details_open { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN })
                        .on_click(|_, _, cx| {
                            state::app_info(cx).update(cx, |s, cx| {
                                s.details_open = !s.details_open;
                                cx.notify();
                            })
                        }),
                )
            })
    }

    fn details(&self) -> AnyElement {
        let target = self.target;
        let mut section = div()
            .id("update-details")
            .test_support()
            .max_h(px(132.0))
            .overflow_y_scroll()
            .px(px(22.0))
            .py(px(14.0))
            .border_t_1()
            .border_color(alpha(Tokens::white(), 0.09))
            .bg(alpha(color(0x090c0e), 0.27))
            .text_px_tw(13.0)
            .line_height(px(20.0));
        let heading = |text: String| div().font_weight(FontWeight::SEMIBOLD).mb(px(5.0)).child(text);
        if let UpdatePhase::Failed { details, .. } = &self.info.phase {
            section = section
                .child(heading(if target.is_empty() { "Error details".into() } else { format!("Update to {target}") }))
                .child(div().font_mono_tw().text_xs_tw().child(details.clone()));
        } else if self.manual {
            let url = format!("https://github.com/classic-addon-manager/classic-addon-manager/releases/tag/v{target}");
            section = section.child(heading("Install manually".into()))
                .child("Update through the same package manager you used to install Classic Addon Manager, or download a standalone build for your system.")
                .child(div().child(Button::new("update-download").variant(ButtonVariant::Link)
                    .px_0().text_px_tw(13.0).text_color(self.signal).label(format!("Open releases for {target}"))
                    .icon_end(icons::ARROW_UP_RIGHT).on_click(move |_, _, cx| cx.open_url(&url))));
        } else if let Some(release) = &self.info.update_information {
            section = section.child(heading(format!("What’s new in {target}"))).children(
                release.highlights.iter().map(|line| {
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(div().text_color(self.signal).child("•"))
                        .child(div().flex_1().min_w_0().child(line.trim().to_owned()))
                }),
            );
        }
        section.into_any_element()
    }
}

fn fraction(phase: &UpdatePhase) -> Option<f32> {
    match phase {
        UpdatePhase::Downloading { received, total: Some(total) } if *total > 0 => {
            Some((*received as f32 / *total as f32).min(1.0))
        }
        UpdatePhase::Verifying | UpdatePhase::Restarting(_) => Some(1.0),
        _ => None,
    }
}

fn download_label(phase: &UpdatePhase) -> String {
    if let Some(value) = fraction(phase) {
        format!("{}%", (value * 100.0) as u8)
    } else if let UpdatePhase::Downloading { received, .. } = phase {
        format_bytes(*received)
    } else {
        String::new()
    }
}

fn progress(phase: &UpdatePhase, signal: Hsla) -> Div {
    let current = match phase {
        UpdatePhase::Verifying => 1,
        UpdatePhase::Restarting(_) => 2,
        _ => 0,
    };
    let bar = div()
        .h(px(5.0))
        .rounded_full()
        .bg(alpha(Tokens::white(), 0.13))
        .when_some(fraction(phase), |d, pct| d.child(div().rounded_full().h_full().w(relative(pct)).bg(signal)));
    let steps = ["Download", "Verify", "Restart"].into_iter().enumerate().map(|(i, title)| {
        let glyph = if i == current && i != 2 {
            spinner().with_size(px(13.0)).into_any_element()
        } else {
            let icon = if i < current {
                icons::CIRCLE_CHECK
            } else if i == current {
                icons::CLOCK
            } else {
                icons::CIRCLE
            };
            Icon::new(icon).size(px(13.0)).into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_xs_tw()
            .text_color(if i <= current { signal } else { color(0x9cabaa) })
            .child(glyph)
            .child(title)
    });
    div().w(px(354.0)).child(bar).child(div().flex().justify_between().mt(px(9.0)).children(steps))
}

pub(in crate::ui::shell) fn restart_screen(cx: &App) -> AnyElement {
    let t = cx.tokens();
    div()
        .id("update-restart")
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(t.background)
        .gap(px(26.0))
        .child(img(images::LOGO_WIDE).w(px(180.0)).h(px(50.0)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.0))
                .text_sm_tw()
                .text_color(color(0xc3ccc8))
                .child(spinner().color(color(0x63e6b4)))
                .child("Restarting Classic Addon Manager…"),
        )
        .into_any_element()
}

pub(in crate::ui::shell) fn dashboard(active: PageId, cx: &App) -> Option<AnyElement> {
    let info = state::app_info(cx).read(cx);
    if !info.has_notice() {
        return None;
    }
    if info.phase == UpdatePhase::Updated {
        return Some(
            div()
                .id("update-confirmation")
                .test_support()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.0))
                .m(px(14.0))
                .px(px(14.0))
                .py(px(7.0))
                .rounded(radius::MD)
                .bg(color(0x10261f))
                .border_1()
                .border_color(color(0x21513f))
                .text_color(color(0x63e6b4))
                .text_px_tw(13.0)
                .child(Icon::new(icons::CIRCLE_CHECK).size(px(16.0)))
                .child(div().flex_1().child(format!("Classic Addon Manager updated to {}", info.version)))
                .child(
                    Button::new("update-dismiss")
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Icon)
                        .size_6()
                        .icon(icons::X)
                        .on_click(|_, _, cx| {
                            state::app_info(cx).update(cx, |s, cx| s.set_phase(UpdatePhase::Idle, cx))
                        }),
                )
                .into_any_element(),
        );
    }
    if active != PageId::Dashboard || info.minimized {
        return None;
    }
    let notice = Notice::new(info);
    let (icon, label, heading, description) = notice.copy();
    let running = info.phase.running();
    let landscape = div()
        .relative()
        .h(px(178.0))
        .overflow_hidden()
        .child(
            img(notice.art)
                .absolute()
                .top_0()
                .right(px(-58.0))
                .w(px(500.0))
                .h(px(178.0))
                .rounded_tr(radius::LG)
                .when(!info.details_open, |image| image.rounded_br(radius::LG)),
        )
        .child(img(images::BEACON_DARU).absolute().right(px(78.0)).top(px(8.0)).size(px(184.0)))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .items_start()
                .size_full()
                .py(px(20.0))
                .pl(px(22.0))
                // The heading can reach above the scroll. Give the description more clearance below it.
                .pr(px(224.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .h(px(18.0))
                        .text_px_tw(11.0)
                        .font_weight(FontWeight::BOLD)
                        .text_color(notice.signal)
                        .child(Icon::new(icon).size(px(15.0)))
                        .child(label),
                )
                .child(
                    div()
                        .mt(px(6.0))
                        .mb(px(2.0))
                        .text_px_tw(24.0)
                        .line_height(px(31.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .max_w_full()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(heading),
                )
                .child(
                    div()
                        .text_px_tw(13.0)
                        .line_height(px(19.0))
                        .mr(px(46.0))
                        .max_w(px(414.0))
                        .text_color(if notice.beta || notice.manual || notice.failed {
                            color(0xe0d4c4)
                        } else {
                            color(0xc1d0cc)
                        })
                        .child(description),
                )
                .child(div().flex_1())
                .child(if running { progress(&info.phase, notice.signal) } else { notice.actions() }),
        )
        .when(!matches!(info.phase, UpdatePhase::Restarting(_)), |d| {
            d.child(
                Button::new("update-minimize")
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Icon)
                    .absolute()
                    .right(px(10.0))
                    .top(px(10.0))
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded(radius::SM)
                    .bg(alpha(color(0x0a1618), 0.45))
                    .icon(if running { icons::MINUS } else { icons::X })
                    .on_click(|_, _, cx| super::minimize(cx)),
            )
        });
    Some(
        div()
            .flex_none()
            .p(px(14.0))
            .border_b_1()
            .border_color(cx.tokens().border)
            .child(
                div()
                    .id("update-notice")
                    .test_support()
                    .rounded(radius::LG)
                    .overflow_hidden()
                    .bg(notice.background)
                    .border_1()
                    .border_color(notice.border)
                    .child(landscape)
                    .when(info.details_open, |d| d.child(notice.details())),
            )
            .into_any_element(),
    )
}

pub(in crate::ui::shell) fn sidebar(active: PageId, cx: &App) -> Option<AnyElement> {
    let info = state::app_info(cx).read(cx);
    if !info.has_notice() || info.phase == UpdatePhase::Updated || (active == PageId::Dashboard && !info.minimized) {
        return None;
    }
    let notice = Notice::new(info);
    let (title, trailing) = match info.phase {
        UpdatePhase::Downloading { .. } => ("Downloading", download_label(&info.phase)),
        UpdatePhase::Verifying => ("Verifying…", String::new()),
        UpdatePhase::Restarting(seconds) => ("Restarting", format!("{seconds}s")),
        UpdatePhase::Failed { .. } => ("Update failed", notice.target.to_owned()),
        _ if notice.manual => ("Manual update", notice.target.to_owned()),
        _ if notice.beta => ("Beta", notice.target.to_owned()),
        _ => ("App update", notice.target.to_owned()),
    };
    let signal = notice.signal;
    let icon = if notice.failed { icons::TRIANGLE_ALERT } else { icons::lucide("lighthouse") };
    Some(
        div()
            .id("update-banner")
            .test_support()
            .relative()
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(px(8.0))
            .h(px(41.0))
            .mx(px(8.0))
            .mb(px(8.0))
            .px(px(10.0))
            .rounded(radius::MD)
            .border_1()
            .border_color(notice.border)
            .bg(alpha(signal, 0.10))
            .text_color(signal)
            .text_xs_tw()
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| s.bg(alpha(signal, 0.18)))
            .on_click(|_, window, cx| super::open(window, cx))
            .child(Icon::new(icon).size(px(16.0)))
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_px_tw(11.5)
                    .child(trailing),
            )
            .child(Icon::new(icons::CHEVRON_RIGHT).size(px(15.0)))
            .when_some(fraction(&info.phase), |d, pct| {
                d.child(div().absolute().bottom_0().left_0().h(px(2.0)).w(relative(pct)).bg(signal))
            })
            .into_any_element(),
    )
}
