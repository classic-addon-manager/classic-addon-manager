//! Toolbar of the dashboard, shown in the title bar: a 28 px column-locked search + updates rail on the left and a
//! joined `[ Refresh | Install ZIP ]` action group on the right, matching `DetailTitleBar` and `DeveloperToolbar`.
use cam_ui::{
    components::{Input, InputState, Side, Tooltip, on_input_focus, on_input_settled, spinner, text_input},
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::{install_zip, model::DashboardModel};
use crate::{
    state::{self, AddonState},
    ui::shell::{self, titlebar::NoDrag as _},
};

/// Zero-allocation label for the common `1..=9` updates case, falls back to an owned string for `>= 10`.
#[inline]
fn updates_label(n: usize) -> SharedString {
    const LABELS: [&str; 9] = [
        "1 update",
        "2 updates",
        "3 updates",
        "4 updates",
        "5 updates",
        "6 updates",
        "7 updates",
        "8 updates",
        "9 updates",
    ];
    match n.checked_sub(1).and_then(|i| LABELS.get(i)) {
        Some(&s) => SharedString::new_static(s),
        None => SharedString::from(format!("{n} updates")),
    }
}

/// Joined updates-filter segment attached to the trailing edge of the search input. Clicking toggles the updates-only
/// filter on the dashboard list.
fn updates_filter_segment(
    updates: usize,
    active: bool,
    disabled: bool,
    model: &Entity<DashboardModel>,
    t: &Tokens,
) -> impl IntoElement {
    let bg = if active { alpha(t.primary, 0.16) } else { alpha(t.muted, 0.35) };
    let hover_bg = if active { alpha(t.primary, 0.24) } else { alpha(t.accent, 0.55) };
    let tip = if active { "Show all installed addons" } else { "Filter to addons with updates" };

    Tooltip::new(tip).side(Side::Bottom).h_full().child(
        div()
            .id("dashboard-updates-filter")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(10.0))
            .border_1()
            .border_l_0()
            .border_color(alpha(t.border, 0.85))
            .rounded_tr(radius::MD)
            .rounded_br(radius::MD)
            .bg(bg)
            .text_xs_tw()
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.primary)
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                let model = model.clone();
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
                    .on_click(move |_, _, cx| {
                        model.update(cx, |m, cx| {
                            m.updates_only = !m.updates_only;
                            cx.notify();
                        });
                    })
            })
            .child(div().size(px(6.0)).rounded_full().flex_none().bg(t.primary))
            .child(updates_label(updates))
            .test_support(),
    )
}

pub struct DashboardToolbar {
    search: Entity<InputState>,
    model: Entity<DashboardModel>,
    addons: Entity<AddonState>,
}

impl DashboardToolbar {
    pub fn new(model: Entity<DashboardModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let addons = state::addons(cx);
        cx.observe(&addons, |_, _, cx| cx.notify()).detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let search = text_input(window, cx, "Search installed...");
        on_input_settled(&search, window, cx, |this: &mut Self, query, cx| {
            this.model.update(cx, |m, cx| {
                m.search_query = query;
                cx.notify();
            });
        });
        on_input_focus(&search, window, cx, |_, _, _, cx| cx.notify());
        Self { search, model, addons }
    }
}

impl Render for DashboardToolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let left_inset = shell::titlebar::content_left_inset(state::user(cx).read(cx).is_authenticated());

        let store = self.addons.read(cx);
        let (updates, checking, installing) =
            (store.updates_available_count, store.is_checking_for_updates, store.is_installing_zip());
        let updates_only = updates > 0 && self.model.read(cx).updates_only;
        let search_focused = !checking && self.search.read(cx).focus_handle(cx).is_focused(window);

        let hover_bg = alpha(t.accent, 0.55);
        let fg = t.foreground;
        let seg_border = alpha(t.border, 0.85);
        let seg_bg = alpha(t.muted, 0.35);

        let refresh_segment = Tooltip::new("Check for updates").side(Side::Bottom).h_full().child(
            div()
                .id("refresh")
                .flex()
                .items_center()
                .justify_center()
                .w(px(30.0))
                .h(px(28.0))
                .border_1()
                .border_color(seg_border)
                .rounded_tl(radius::MD)
                .rounded_bl(radius::MD)
                .bg(seg_bg)
                .text_color(t.muted_foreground)
                .when(checking, |d| d.opacity(0.6).child(spinner().with_size(px(13.0))))
                .when(!checking, |d| {
                    let addons = self.addons.clone();
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .on_click(move |_, _, cx| addons.update(cx, |s, cx| s.perform_bulk_update_check(cx)))
                        .child(Icon::new(icons::REFRESH_CW).size(px(13.0)))
                })
                .test_support(),
        );

        let zip_segment = Tooltip::new_with(|_, cx| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Icon::new(icons::TRIANGLE_ALERT).size(px(14.0)))
                .child("Install ZIP - Only install addons from sources you trust!")
                .text_color(cx.tokens().primary_foreground)
        })
        .id("install-zip-tip")
        .side(Side::Bottom)
        .h_full()
        .child(
            div()
                .id("install-zip")
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .border_1()
                .border_l_0()
                .border_color(seg_border)
                .rounded_tr(radius::MD)
                .rounded_br(radius::MD)
                .bg(seg_bg)
                .text_xs_tw()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.muted_foreground)
                .when(installing, |d| d.opacity(0.6).child(spinner().with_size(px(13.0))))
                .when(!installing, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .on_click(|_, _, cx| install_zip::pick_and_install(cx))
                        .child(Icon::new(icons::UPLOAD).size(px(13.0)))
                })
                .child("Install ZIP")
                .test_support(),
        );

        // Leading spacer, interior gap, and any slack stay draggable so the title bar still moves the window.
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .when(left_inset > 0.0, |d| d.child(div().flex_none().w(px(left_inset))))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .h(px(28.0))
                            .child(
                                div()
                                    .flex()
                                    .min_w(px(140.0))
                                    .w(if updates > 0 { px(224.0) } else { px(264.0) })
                                    .items_center()
                                    .gap(px(6.0))
                                    .h_full()
                                    .pl(px(9.0))
                                    .pr(px(4.0))
                                    .border_1()
                                    .border_color(if search_focused { alpha(t.ring, 0.7) } else { seg_border })
                                    .bg(if search_focused { alpha(t.muted, 0.5) } else { seg_bg })
                                    .when(updates > 0, |d| d.rounded_tl(radius::MD).rounded_bl(radius::MD))
                                    .when(updates == 0, |d| d.rounded(radius::MD))
                                    .child(
                                        Icon::new(icons::SEARCH)
                                            .size(px(13.0))
                                            .flex_none()
                                            .text_color(t.muted_foreground),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .min_w_0()
                                            .flex_1()
                                            .when(search_focused, |d| {
                                                d.on_mouse_down_out(|_, window, cx| window.blur(cx))
                                            })
                                            .child(
                                                Input::new(&self.search)
                                                    .cleanable(true)
                                                    .disabled(checking)
                                                    .h(px(26.0))
                                                    .px(px(2.0))
                                                    .py(px(0.0))
                                                    .w_full()
                                                    .border_0()
                                                    .bg(transparent_black())
                                                    .shadow(vec![])
                                                    .text_xs_tw(),
                                            ),
                                    ),
                            )
                            .when(updates > 0, |d| {
                                d.child(updates_filter_segment(updates, updates_only, checking, &self.model, &t))
                            }),
                    )
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(28.0))
                            .child(refresh_segment)
                            .child(zip_segment),
                    ),
            )
    }
}

/// Creates the toolbar view (put it into the title bar with `titlebar::set_slot`).
pub fn new_toolbar(
    model: Entity<DashboardModel>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Entity<DashboardToolbar> {
    cx.new(|cx| DashboardToolbar::new(model, window, cx))
}
