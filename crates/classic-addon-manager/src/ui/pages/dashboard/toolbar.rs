//! Toolbar of the dashboard: search box, Refresh and Install ZIP buttons and the update count badge. It is shown in
//! the title bar.
use cam_ui::{
    components::{
        Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Input, InputState, Side, Tooltip, on_input_focus,
        on_input_settled, spinner, text_input,
    },
    icons,
    theme::{TokensExt, alpha},
};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use super::{install_zip, model::DashboardModel};
use crate::{
    state::{self, AddonState},
    ui::shell::titlebar::NoDrag as _,
};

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

        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_3()
            .child(
                div()
                    .no_drag()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .when(search_focused, |d| d.on_mouse_down_out(|_, window, cx| window.blur(cx)))
                    .child(Input::search(&self.search).cleanable(true).disabled(checking).h(px(32.0)).w_full()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Tooltip::new("Refresh").side(Side::Bottom).child(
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
                            )
                            .child(
                                Tooltip::new_with(|_, cx| {
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(Icon::new(icons::TRIANGLE_ALERT).size(px(16.0)))
                                        .child("Only install addons from sources you trust!")
                                        .text_color(cx.tokens().primary_foreground)
                                })
                                .id("install-zip-tip")
                                .side(Side::Bottom)
                                .child(
                                    Button::new("install-zip")
                                        .variant(ButtonVariant::Ghost)
                                        .size(ButtonSize::Sm)
                                        .has_icon(true)
                                        .disabled(installing)
                                        .h(px(32.0))
                                        .child(zip_icon)
                                        .child("Install ZIP")
                                        .on_click(|_, _, cx| install_zip::pick_and_install(cx)),
                                ),
                            ),
                    )
                    .children((updates > 0).then(|| {
                        Badge::new(SharedString::from(format!(
                            "{updates} update{}",
                            if updates != 1 { "s" } else { "" }
                        )))
                        .variant(BadgeVariant::Outline)
                        .icon(icons::REFRESH_CW)
                        .text_color(t.primary)
                        .border_color(alpha(t.primary, 0.2))
                        .bg(alpha(t.primary, 0.1))
                        .px(px(8.0))
                        .py(px(4.0))
                    })),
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
