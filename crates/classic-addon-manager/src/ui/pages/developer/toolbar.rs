//! Title-bar slot for the Developer workspace: a compact `</> Developer / <selection>` breadcrumb aligned to the
//! workspace column, a joined `[ Refresh | + New addon ]` action group matching `DetailTitleBar`, and while the editor
//! is open `<- Developer / New addon` or `</> Developer / <- <addon> / Edit listing`, whose back link leaves it.
use std::time::Instant;

use cam_ui::{
    components::{Side, Tooltip, spinner},
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};

use super::{Breadcrumb, DeveloperPage, editor::EditorCrumb, queries::DevQueries};
use crate::{
    state,
    ui::shell::{self, titlebar::NoDrag as _},
};

/// Horizontal padding matching the master rail search box so the breadcrumb aligns with the rail's inner edge.
const RAIL_PADDING_X: f32 = 12.0;

/// Leading draggable spacer inside the titlebar slot that aligns the toolbar's left edge with the Developer workspace
/// content column.
#[inline]
const fn workspace_left_inset(has_daru: bool) -> f32 {
    let inset = shell::SIDEBAR_WIDTH + RAIL_PADDING_X - shell::titlebar::slot_left_offset(has_daru);
    if inset > 0.0 { inset } else { 0.0 }
}

pub struct DeveloperToolbar {
    page: WeakEntity<DeveloperPage>,
    queries: Entity<DevQueries>,
    show_spinner: bool,
}

impl DeveloperToolbar {
    pub fn new(page: &Entity<DeveloperPage>, queries: Entity<DevQueries>, cx: &mut Context<Self>) -> Self {
        cx.observe(page, |_, _, cx| cx.notify()).detach();
        cx.observe(&queries, |_, _, cx| cx.notify()).detach();
        Self { page: page.downgrade(), queries, show_spinner: false }
    }

    fn handle_refresh(&mut self, cx: &mut Context<Self>) {
        if self.show_spinner {
            return;
        }
        self.show_spinner = true;
        cx.notify();
        let started = Instant::now();
        let retry = DevQueries::retry(&self.queries, cx);
        cx.spawn(async move |this, cx| {
            retry.await;
            state::hold_spinner(started, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.show_spinner = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn render_form_breadcrumb(&self, left_inset: f32, crumb: EditorCrumb, t: &Tokens) -> gpui_kit::AnyElement {
        let EditorCrumb { parent, leaf, busy } = crumb;
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let primary = t.primary;
        let hover_bg = alpha(t.accent, 0.5);
        let page = self.page.clone();
        // The back link leaves the editor: `<- Developer` for a new addon, `<- <addon>` when editing one.
        let has_parent = parent.is_some();
        let back_label = parent.unwrap_or_else(|| "Developer".into());

        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .when(left_inset > 0.0, |d| d.child(div().flex_none().w(px(left_inset))))
            .child(
                div()
                    .no_drag()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .text_xs_tw()
                    .when(has_parent, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(primary)
                                .child(Icon::new(icons::CODE_XML).size(px(13.0)))
                                .child("Developer"),
                        )
                        .child(div().flex_none().text_color(alpha(muted, 0.5)).child("/"))
                    })
                    .child(
                        div()
                            .id("dev-form-back")
                            .flex()
                            .min_w_0()
                            .flex_shrink(1.0)
                            .max_w(px(220.0))
                            .items_center()
                            .gap(px(6.0))
                            .rounded(radius::MD)
                            .px(px(8.0))
                            .py(px(5.0))
                            .when(!has_parent, |d| d.ml(px(-8.0)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if busy { muted } else { fg })
                            .when(busy, |d| d.opacity(0.5))
                            .when(!busy, |d| {
                                d.cursor_pointer().hover(move |s| s.bg(hover_bg).text_color(primary)).on_click(
                                    move |_, window, cx| {
                                        let _ = page.update(cx, |p, cx| p.request_close_form(window, cx));
                                    },
                                )
                            })
                            .child(Icon::new(icons::ARROW_LEFT).size(px(14.0)).flex_none())
                            .child(div().min_w_0().truncate().child(back_label))
                            .test_support(),
                    )
                    .child(div().text_color(alpha(muted, 0.5)).child("/"))
                    .child(div().flex_none().text_color(alpha(muted, 0.5)).child("/"))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(primary).child(leaf)),
            )
            .into_any_element()
    }
}

impl Render for DeveloperToolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let has_daru = state::user(cx).read(cx).is_authenticated();
        let left_inset = workspace_left_inset(has_daru);

        if let Some(page) = self.page.upgrade() {
            let p = page.read(cx);
            if p.is_form_open()
                && let Some(crumb) = p.editor_crumb(cx)
            {
                return self.render_form_breadcrumb(left_inset, crumb, &t);
            }
        }

        let owned = self.queries.read(cx).owned(cx);
        let Some(data) = owned.data else { return div().into_any_element() };
        let breadcrumb = self.page.upgrade().and_then(|p| p.read(cx).breadcrumb(&data));
        let failed = owned.last_attempt_failed;
        let busy = self.show_spinner;

        let refresh_tip = if failed { "Refresh failed — click to retry" } else { "Refresh" };
        let (refresh_border, refresh_bg, refresh_fg, refresh_hover_bg, refresh_hover_fg) = if failed {
            (
                alpha(t.destructive, 0.45),
                alpha(t.destructive, 0.12),
                t.destructive,
                alpha(t.destructive, 0.2),
                t.destructive,
            )
        } else {
            (alpha(t.border, 0.85), alpha(t.muted, 0.35), t.muted_foreground, alpha(t.accent, 0.55), t.foreground)
        };
        let refresh_icon = if busy {
            spinner().with_size(px(13.0)).into_any_element()
        } else {
            Icon::new(icons::REFRESH_CW).size(px(13.0)).into_any_element()
        };

        let refresh_segment = Tooltip::new(refresh_tip).side(Side::Bottom).h_full().child(
            div()
                .id("dev-refresh")
                .flex()
                .items_center()
                .justify_center()
                .w(px(30.0))
                .h(px(28.0))
                .border_1()
                .border_color(refresh_border)
                .rounded_tl(radius::MD)
                .rounded_bl(radius::MD)
                .bg(refresh_bg)
                .text_color(refresh_fg)
                .when(busy, |d| d.opacity(0.6))
                .when(!busy, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(refresh_hover_bg).text_color(refresh_hover_fg))
                        .on_click(cx.listener(|this, _, _, cx| this.handle_refresh(cx)))
                })
                .child(refresh_icon)
                .test_support(),
        );

        let new_addon_hover_bg = alpha(t.primary, 0.22);
        let page_for_new = self.page.clone();
        let new_addon_segment = div()
            .id("dev-new-addon")
            .flex()
            .items_center()
            .gap(px(5.0))
            .h_full()
            .px(px(10.0))
            .border_1()
            .border_l_0()
            .border_color(alpha(t.border, 0.85))
            .rounded_tr(radius::MD)
            .rounded_br(radius::MD)
            .bg(alpha(t.primary, 0.12))
            .text_xs_tw()
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.primary)
            .cursor_pointer()
            .hover(move |s| s.bg(new_addon_hover_bg))
            .on_click(move |_, _, cx| {
                let _ = page_for_new.update(cx, |page, cx| page.open_form(cx));
            })
            .child(Icon::new(icons::PLUS).size(px(13.0)))
            .child("New addon")
            .test_support();

        let page_for_back = self.page.clone();
        let primary = t.primary;
        let back_hover_bg = alpha(t.primary, 0.2);
        let crumb = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(7.0))
            .min_w_0()
            .overflow_hidden()
            .text_xs_tw()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.primary)
                    .child(Icon::new(icons::CODE_XML).size(px(13.0)))
                    .child("Developer"),
            )
            .when_some(breadcrumb, |d, trail| match trail {
                Breadcrumb::Leaf(label) => {
                    d.child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("/")).child(
                        div()
                            .min_w_0()
                            .flex_shrink(1.0)
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.muted_foreground)
                            .child(label),
                    )
                }
                Breadcrumb::SubmissionOf { parent, parent_label, leaf } => d
                    .child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("/"))
                    .child(
                        div()
                            .id("submission-back")
                            .no_drag()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .min_w_0()
                            .flex_shrink(1.0)
                            .max_w(px(180.0))
                            .overflow_hidden()
                            .rounded(radius::MD)
                            .border_1()
                            .border_color(alpha(t.primary, 0.28))
                            .bg(alpha(t.primary, 0.1))
                            .px(px(8.0))
                            .py(px(3.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.foreground)
                            .cursor_pointer()
                            .hover(move |s| s.bg(back_hover_bg).text_color(primary))
                            .on_click(move |_, _, cx| {
                                let _ = page_for_back.update(cx, |p, cx| p.set_selection(Some(parent.clone()), cx));
                            })
                            .child(Icon::new(icons::ARROW_LEFT).size(px(12.0)).flex_none())
                            .child(div().min_w_0().flex_shrink(1.0).truncate().child(parent_label))
                            .test_support(),
                    )
                    .child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("/"))
                    .child(
                        div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.muted_foreground).child(leaf),
                    ),
            });

        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .when(left_inset > 0.0, |d| d.child(div().flex_none().w(px(left_inset))))
            .child(
                div().flex().flex_1().min_w_0().items_center().justify_between().gap(px(12.0)).child(crumb).child(
                    div()
                        .no_drag()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(28.0))
                        .child(refresh_segment)
                        .child(new_addon_segment),
                ),
            )
            .into_any_element()
    }
}
