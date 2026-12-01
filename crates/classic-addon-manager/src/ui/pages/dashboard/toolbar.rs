//! Toolbar of the dashboard, shown in the title bar: a centered, consolidated group with a search box (embedding an
//! interactive update filter chip when updates exist) and icon-only Install ZIP and Refresh buttons.
use cam_ui::{
    components::{
        Button, ButtonSize, ButtonVariant, Input, InputState, Side, Tooltip, on_input_focus, on_input_settled, spinner,
        text_input,
    },
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::{install_zip, model::DashboardModel};
use crate::{
    state::{self, AddonState},
    ui::shell::titlebar::NoDrag as _,
};

/// Embedded update-count chip rendered as the trailing suffix of the search input. Clicking toggles the updates-only
/// filter on the dashboard list.
fn updates_filter_chip(
    updates: usize,
    active: bool,
    disabled: bool,
    model: Entity<DashboardModel>,
    t: &Tokens,
) -> impl IntoElement {
    let label = if updates == 1 {
        SharedString::new_static("1 update")
    } else {
        SharedString::from(format!("{updates} updates"))
    };
    let fg = if active { t.primary_foreground } else { t.primary };
    let dot_bg = if active { t.primary_foreground } else { t.primary };
    let hover_bg = if active { alpha(t.primary, 0.9) } else { alpha(t.primary, 0.14) };
    let tip = if active { "Show all installed addons" } else { "Filter to addons with updates" };

    let trigger = div()
        .id("dashboard-updates-filter")
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(22.0))
        .px(px(7.0))
        .rounded(radius::SM)
        .text_xs_tw()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(active, |d| d.bg(t.primary))
        .when(!disabled, |d| {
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
        .child(div().size(px(6.0)).rounded_full().flex_none().bg(dot_bg))
        .child(label);

    div()
        .flex()
        .flex_none()
        .items_center()
        .pl(px(6.0))
        .border_l_1()
        .border_color(alpha(t.border, 0.8))
        .when(disabled, |d| d.opacity(0.5))
        .child(Tooltip::new(tip).side(Side::Bottom).child(trigger))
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
        let search = text_input(window, cx, "Search installed addons");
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
        let store = self.addons.read(cx);
        let (updates, checking) = (store.updates_available_count, store.is_checking_for_updates);
        let installing = store.is_installing_zip();
        let updates_only = self.model.read(cx).updates_only && updates > 0;
        let search_focused = !checking && self.search.read(cx).focus_handle(cx).is_focused(window);
        let addons = self.addons.clone();

        let refresh_icon = if checking {
            spinner().with_size(px(14.0)).into_any_element()
        } else {
            Icon::new(icons::REFRESH_CW).size(px(14.0)).into_any_element()
        };
        let zip_icon = if installing {
            spinner().with_size(px(14.0)).into_any_element()
        } else {
            Icon::new(icons::UPLOAD).size(px(14.0)).into_any_element()
        };

        // Leave the outer flex container draggable so empty space on both sides of the centered group moves the window.
        div().flex().w_full().min_w_0().items_center().justify_center().child(
            div()
                .no_drag()
                .flex()
                .flex_1()
                .min_w_0()
                .max_w(px(560.0))
                .items_center()
                .gap(px(8.0))
                // Render the update-filter chip as a sibling of `Input` inside a shared bordered frame so clicking it
                // never enters `RawInput`'s focus-tracking subtree.
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .h(px(32.0))
                        .when(updates > 0, |d| d.pr(px(6.0)))
                        .rounded(radius::MD)
                        .border_1()
                        .border_color(if search_focused { t.ring } else { t.input })
                        .bg(alpha(t.input, 0.3))
                        .child(
                            div()
                                .relative()
                                .min_w_0()
                                .flex_1()
                                .when(search_focused, |d| d.on_mouse_down_out(|_, window, cx| window.blur(cx)))
                                .child(
                                    Input::search(&self.search)
                                        .cleanable(true)
                                        .disabled(checking)
                                        .h(px(30.0))
                                        .pr(px(8.0))
                                        .w_full()
                                        .border_0()
                                        .bg(transparent_black())
                                        .shadow(vec![]),
                                ),
                        )
                        .when(updates > 0, |d| {
                            d.child(updates_filter_chip(updates, updates_only, checking, self.model.clone(), &t))
                        }),
                )
                .child(
                    Tooltip::new_with(|_, cx| {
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
                    .child(
                        Button::new("install-zip")
                            .variant(ButtonVariant::Outline)
                            .size(ButtonSize::Icon)
                            .w(px(32.0))
                            .h(px(32.0))
                            .disabled(installing)
                            .child(zip_icon)
                            .on_click(|_, _, cx| install_zip::pick_and_install(cx)),
                    ),
                )
                .child(
                    Tooltip::new("Check for updates").side(Side::Bottom).child(
                        Button::new("refresh")
                            .variant(ButtonVariant::Outline)
                            .size(ButtonSize::Icon)
                            .w(px(32.0))
                            .h(px(32.0))
                            .disabled(checking)
                            .child(refresh_icon)
                            .on_click(move |_, _, cx| {
                                addons.update(cx, |s, cx| s.perform_bulk_update_check(cx))
                            }),
                    ),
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
