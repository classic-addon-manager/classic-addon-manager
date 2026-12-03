//! The Ko-fi support modal. The shell shows it at startup when no app update is available and the app state says it
//! is due.
use cam_core::app_state;
use cam_ui::{
    components::{Button, ButtonVariant, DialogSpec, DialogTitle, dialog},
    icons::{self, Lucide},
    theme::{TokensExt, Tw, TwText, alpha, radius, shadow_lg_tinted, tw},
};
use gpui_kit::component::Icon;
use gpui_kit::{
    App, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Task, Window, div, hsla, linear_color_stop, linear_gradient, px,
};

use crate::state::{self, run_blocking};

const KOFI_URL: &str = "https://ko-fi.com/gaijindev";

/// Whether the Ko-fi dialog is due, as the app state file says. When it can't be read, logs and answers false.
pub fn is_due(cx: &App) -> Task<bool> {
    let backend = state::backend(cx);
    run_blocking(cx, move || {
        app_state::kofi_modal_due(&backend.paths).unwrap_or_else(|e| {
            log::error!("Failed to check kofi modal eligibility: {e:#}");
            false
        })
    })
}

/// Opens the Ko-fi dialog. However it is closed, the app state records it as shown.
pub fn open(window: &mut Window, cx: &mut App) {
    let content = cx.new(|_| SupportContent { recorded: false });
    let on_close = content.clone();
    dialog::open(
        window,
        cx,
        DialogSpec::new().padded(false).max_width(px(452.0)).content_view(content).on_close(move |_, cx| {
            // Closed with the X, Escape or a click on the overlay.
            on_close.update(cx, |this, cx| this.record_shown(cx));
        }),
    );
}

struct SupportContent {
    recorded: bool,
}

impl SupportContent {
    /// Tells the backend the modal was shown. Only the first call reaches it.
    fn record_shown(&mut self, cx: &mut Context<Self>) {
        if self.recorded {
            return;
        }
        self.recorded = true;
        let backend = state::backend(cx);
        run_blocking(cx, move || {
            if let Err(e) = app_state::record_kofi_modal_shown(&backend.paths) {
                log::error!("Failed to record kofi modal shown: {e:#}");
            }
        })
        .detach();
    }

    fn maybe_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dialog::close(window, cx);
        self.record_shown(cx);
    }

    fn support(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(KOFI_URL);
        dialog::close(window, cx);
        self.record_shown(cx);
    }
}

impl Render for SupportContent {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let rose = |shade| tw(Tw::Rose, shade);
        let amber = |shade| tw(Tw::Amber, shade);
        let white = |a: f32| hsla(0.0, 0.0, 1.0, a);

        let emblem = div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(48.0))
            .rounded(radius::XXL)
            .bg(alpha(rose(500), 0.14))
            .border_1()
            .border_color(alpha(rose(400), 0.25))
            .shadow(shadow_lg_tinted(alpha(rose(600), 0.35)))
            .child(Icon::new(icons::HEART).size(px(22.0)).text_color(rose(400)));

        let hero = div()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.0))
            .pt(px(28.0))
            .pb(px(18.0))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(alpha(rose(600), 0.12), 0.0),
                linear_color_stop(alpha(rose(600), 0.0), 0.85),
            ))
            .child(emblem)
            .child(DialogTitle::new("Enjoying Classic Addon Manager?").text_center().mt(px(16.0)))
            .child(
                div()
                    .mt(px(8.0))
                    .max_w(px(360.0))
                    .text_center()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(t.muted_foreground)
                    .child(
                        "Built independently by Sami for ArcheAge Classic. Always free, supported by players like you.",
                    ),
            );

        let impact_card = |icon: Lucide, tint: Hsla, title: &'static str, detail: &'static str| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(10.0))
                .rounded(radius::MD)
                .bg(white(0.03))
                .border_1()
                .border_color(white(0.06))
                .px(px(12.0))
                .py(px(10.0))
                .child(div().mt(px(2.0)).flex_shrink_0().child(Icon::new(icon).size(px(15.0)).text_color(tint)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(div().text_xs_tw().font_weight(FontWeight::MEDIUM).text_color(t.foreground).child(title))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(15.0))
                                .text_color(t.muted_foreground)
                                .child(detail),
                        ),
                )
        };

        let highlights = div()
            .flex()
            .gap(px(10.0))
            .child(impact_card(icons::GLOBE, rose(400), "Infrastructure", "Servers & addon catalog"))
            .child(impact_card(icons::ZAP, amber(400), "Development", "New features & fixes"));

        let support = div()
            .id("support-kofi")
            .w_full()
            .h(px(36.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .rounded(radius::MD)
            .border_1()
            .border_color(white(0.12))
            .bg(linear_gradient(180.0, linear_color_stop(rose(600), 0.0), linear_color_stop(rose(700), 1.0)))
            .hover(move |s| {
                s.bg(linear_gradient(180.0, linear_color_stop(rose(500), 0.0), linear_color_stop(rose(600), 1.0)))
            })
            .shadow(shadow_lg_tinted(alpha(rose(600), 0.35)))
            .cursor_pointer()
            .text_sm_tw()
            .font_weight(FontWeight::MEDIUM)
            .text_color(white(1.0))
            .on_click(cx.listener(|this, _, window, cx| this.support(window, cx)))
            .child(Icon::new(icons::HEART).size(px(15.0)))
            .child("Support on Ko-fi")
            .child(div().opacity(0.75).child(Icon::new(icons::ARROW_UP_RIGHT).size(px(14.0))));

        let later = Button::new("support-later")
            .variant(ButtonVariant::Ghost)
            .label("Maybe later")
            .w_full()
            .h(px(32.0))
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .on_click(cx.listener(|this, _, window, cx| this.maybe_later(window, cx)));

        let actions = div().mt(px(20.0)).flex().flex_col().gap(px(8.0)).child(support).child(later);

        div().flex().flex_col().child(hero).child(div().px(px(24.0)).pb(px(20.0)).child(highlights).child(actions))
    }
}
