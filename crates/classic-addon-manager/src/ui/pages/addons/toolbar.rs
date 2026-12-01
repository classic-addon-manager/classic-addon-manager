//! Toolbar of the addons page, shown in the title bar: a centered, consolidated group with a search box (embedding the
//! tag filter), a Display popover (layout + sort order), and an icon-only refresh button.
use std::time::Instant;

use cam_core::config::{AddonSort, AddonSortKey, AddonViewMode};
use cam_ui::{
    components::{
        Align, Button, ButtonSize, ButtonVariant, Input, InputState, Popover, PopoverCtx, ScrollbarAxis, Side, Tooltip,
        on_input_focus, on_input_settled, scrollbar_overlay, spinner, text_input_with_value,
    },
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
    toast::{self, Toast},
};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::catalog::{ALL_TAG, CatalogState};
use crate::{
    state,
    ui::{format::truncate_chars, shell::titlebar::NoDrag as _},
};

/// Text of the sort menu row for `sort`.
const fn sort_label(sort: AddonSort) -> &'static str {
    match sort {
        AddonSort::Default => "New first (default)",
        AddonSort::NameAsc => "Name (A–Z)",
        AddonSort::NameDesc => "Name (Z–A)",
        AddonSort::DownloadsDesc => "Most downloaded",
        AddonSort::DownloadsAsc => "Least downloaded",
        AddonSort::RatingDesc => "Highest rated",
        AddonSort::RatingAsc => "Lowest rated",
    }
}

/// Symbol of a sort key, shown alongside each sort option in the Display popover.
const fn sort_icon(key: AddonSortKey) -> icons::Lucide {
    match key {
        AddonSortKey::Default => icons::CLOCK,
        AddonSortKey::Name => icons::CASE_SENSITIVE,
        AddonSortKey::Downloads => icons::DOWNLOAD,
        AddonSortKey::Rating => icons::HEART,
    }
}

/// Small uppercase section heading inside toolbar popovers.
fn section_heading(label: &'static str, t: &Tokens) -> impl IntoElement {
    div()
        .px(px(8.0))
        .py(px(4.0))
        .text_size(px(10.0))
        .line_height(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.muted_foreground)
        .child(label)
}

/// Single tag row inside the embedded tag filter popover.
fn tag_option(
    index: usize,
    tag: &str,
    active: bool,
    catalog: Entity<CatalogState>,
    ctx: PopoverCtx,
    t: &Tokens,
) -> impl IntoElement {
    let label = SharedString::from(tag.to_owned());
    let hover_bg = alpha(t.accent, 0.7);
    let fg = if active { t.primary } else { t.popover_foreground };
    let selected_bg = alpha(t.accent, 0.45);
    let on_select_tag = label.clone();

    div()
        .id(("addons-tag-item", index))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .pl(px(8.0))
        .pr(px(18.0))
        .py(px(6.0))
        .rounded(radius::SM)
        .text_xs_tw()
        .text_color(fg)
        .cursor_pointer()
        .when(active, |d| d.font_weight(FontWeight::MEDIUM).bg(selected_bg))
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            catalog.update(cx, |c, cx| c.set_selected_tag(on_select_tag.to_string(), cx));
            ctx.close(window, cx);
        })
        .child(div().min_w_0().flex_1().truncate().child(label))
        .when(active, |d| d.child(Icon::new(icons::CHECK).size(px(12.0)).flex_none().text_color(t.primary)))
}

/// Tag filter trigger embedded as the trailing suffix of the search input.
fn tag_selector(
    catalog: Entity<CatalogState>,
    selected_tag: &str,
    scroll: ScrollHandle,
    ready: bool,
    t: &Tokens,
) -> impl IntoElement {
    let is_filtered = selected_tag != ALL_TAG;
    let trigger_label =
        if is_filtered { SharedString::from(selected_tag.to_owned()) } else { SharedString::new_static("All tags") };
    let fg = if is_filtered { t.primary } else { t.muted_foreground };
    let hover_fg = if is_filtered { t.primary } else { t.foreground };
    let hover_bg = alpha(t.accent, 0.6);

    let trigger = div()
        .id("addons-tag-trigger")
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(22.0))
        .px(px(6.0))
        .rounded(radius::SM)
        .text_xs_tw()
        .text_color(fg)
        .when(is_filtered, |d| d.font_weight(FontWeight::MEDIUM))
        .when(ready, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                // Blur any focused element (e.g. the search input) before `Popover` captures `prev_focus`.
                .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
        })
        .child(Icon::new(icons::TAG).size(px(12.0)).flex_none())
        .child(div().max_w(px(84.0)).truncate().child(trigger_label))
        .child(Icon::new(icons::CHEVRON_DOWN).size(px(12.0)).flex_none().text_color(t.muted_foreground));

    let popover = Popover::new()
        .id("addons-tag")
        .side(Side::Bottom)
        .align(Align::End)
        .side_offset(8.0)
        .content_width(px(180.0))
        .content_style(|d| d.p(px(4.0)))
        .when(!ready, |p| p.open(false))
        .trigger(trigger)
        .content_with(move |ctx, _window, cx| {
            let t = cx.tokens();
            let state = catalog.read(cx);
            let current = state.selected_tag();
            let rows = state
                .tags
                .iter()
                .enumerate()
                .map(|(i, tag)| tag_option(i, tag, tag == current, catalog.clone(), ctx.clone(), &t));

            div()
                .flex()
                .flex_col()
                .child(section_heading("FILTER BY TAG", &t))
                .child(
                    div()
                        .relative()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("addons-tag-list")
                                .flex()
                                .flex_col()
                                .max_h(px(260.0))
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .children(rows),
                        )
                        .child(scrollbar_overlay("addons-tag-scrollbar", &scroll, ScrollbarAxis::Vertical)),
                )
        });

    div()
        .flex()
        .flex_none()
        .items_center()
        .pl(px(6.0))
        .border_l_1()
        .border_color(alpha(t.border, 0.8))
        .when(!ready, |d| d.opacity(0.5))
        .child(popover)
}

/// One segment of the List / Grid layout switcher inside the Display popover.
fn layout_option(mode: AddonViewMode, active: bool, t: &Tokens) -> impl IntoElement {
    let (id, icon, label) = match mode {
        AddonViewMode::List => ("addons-view-list", icons::LIST, "List"),
        AddonViewMode::Grid => ("addons-view-grid", icons::LAYOUT_GRID, "Grid"),
    };
    let active_bg = t.accent;
    let hover_bg = alpha(t.accent, 0.5);
    let fg = if active { t.foreground } else { t.muted_foreground };
    let hover_fg = t.foreground;

    div()
        .id(id)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(26.0))
        .rounded(radius::SM)
        .text_xs_tw()
        .text_color(fg)
        .cursor_pointer()
        .when(active, |d| d.bg(active_bg).font_weight(FontWeight::MEDIUM))
        .when(!active, |d| d.hover(move |s| s.bg(hover_bg).text_color(hover_fg)))
        .on_click(move |_, _window, cx| {
            state::preferences(cx).update(cx, |p, cx| p.set_addon_view_mode(mode, cx));
        })
        .child(Icon::new(icon).size(px(14.0)).flex_none())
        .child(label)
}

/// One sort row inside the Display popover.
fn sort_option(sort: AddonSort, active: bool, ctx: PopoverCtx, t: &Tokens) -> impl IntoElement {
    let hover_bg = alpha(t.accent, 0.7);
    let selected_bg = alpha(t.accent, 0.45);
    let fg = if active { t.primary } else { t.popover_foreground };
    let icon_fg = if active { t.primary } else { t.muted_foreground };

    div()
        .id(("addons-sort-item", sort as usize))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(radius::SM)
        .text_xs_tw()
        .text_color(fg)
        .cursor_pointer()
        .when(active, |d| d.font_weight(FontWeight::MEDIUM).bg(selected_bg))
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            state::preferences(cx).update(cx, |p, cx| p.set_addon_sort(sort, cx));
            ctx.close(window, cx);
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .flex_1()
                .child(Icon::new(sort_icon(sort.key())).size(px(14.0)).flex_none().text_color(icon_fg))
                .child(sort_label(sort)),
        )
        .when(active, |d| d.child(Icon::new(icons::CHECK).size(px(12.0)).flex_none().text_color(t.primary)))
}

/// Consolidated Display popover combining the List/Grid view toggle and the Sort order menu.
fn display_popover(view_mode: AddonViewMode, sort: AddonSort, ready: bool, t: &Tokens) -> impl IntoElement {
    let non_default_sort = sort != AddonSort::Default;

    let trigger = div()
        .when(ready, |d| d.on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx)))
        .child(
            Button::new("addons-display")
                .variant(ButtonVariant::Outline)
                .size(ButtonSize::Sm)
                .has_icon(true)
                .disabled(!ready)
                .when(non_default_sort, |b| b.border_color(alpha(t.primary, 0.45)))
                .child(Icon::new(icons::SETTINGS_2).size(px(14.0)).text_color(if non_default_sort {
                    t.primary
                } else {
                    t.muted_foreground
                }))
                .child("Display")
                .when(non_default_sort, |b| b.child(div().size(px(5.0)).rounded_full().bg(t.primary)))
                .child(Icon::new(icons::CHEVRON_DOWN).size(px(12.0)).text_color(t.muted_foreground)),
        );

    Popover::new()
        .id("addons-display-popover")
        .side(Side::Bottom)
        .align(Align::End)
        .side_offset(6.0)
        .content_width(px(220.0))
        .content_style(|d| d.p(px(8.0)))
        .when(!ready, |p| p.open(false))
        .trigger(trigger)
        .content_with(move |ctx, _window, cx| {
            let t = cx.tokens();
            let sort_rows = AddonSort::ALL.into_iter().map(|s| sort_option(s, s == sort, ctx.clone(), &t));

            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(section_heading("LAYOUT", &t))
                .child(
                    div()
                        .id("addons-view-mode")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .p(px(3.0))
                        .rounded(radius::MD)
                        .border_1()
                        .border_color(alpha(t.border, 0.8))
                        .bg(alpha(t.muted, 0.4))
                        .child(layout_option(AddonViewMode::List, view_mode == AddonViewMode::List, &t))
                        .child(layout_option(AddonViewMode::Grid, view_mode == AddonViewMode::Grid, &t)),
                )
                .child(div().h(px(1.0)).w_full().my(px(4.0)).bg(alpha(t.border, 0.7)))
                .child(section_heading("SORT BY", &t))
                .child(div().flex().flex_col().gap(px(1.0)).children(sort_rows))
        })
}

pub struct AddonsToolbar {
    catalog: Entity<CatalogState>,
    search: Entity<InputState>,
    tag_scroll: ScrollHandle,
}

impl AddonsToolbar {
    pub fn new(catalog: Entity<CatalogState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The search text lives in the shared catalog state, which outlives the page, so the box shows the active filter
        // again when you come back.
        let initial = catalog.read(cx).search_query().to_owned();
        let search = text_input_with_value(window, cx, "Search addons...", initial);
        on_input_settled(&search, window, cx, |this: &mut Self, text, cx| {
            this.catalog.update(cx, |c, cx| c.set_search_query(text, cx));
        });
        on_input_focus(&search, window, cx, |_, _, _, cx| cx.notify());
        cx.observe(&catalog, |_, _, cx| cx.notify()).detach();
        cx.observe(&state::preferences(cx), |_, _, cx| cx.notify()).detach();
        Self { catalog, search, tag_scroll: ScrollHandle::default() }
    }

    /// Fetches the catalog from the server, keeping the spinner up for at least [`state::tasks::MIN_SPINNER`], and
    /// toasts the result.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.catalog.read(cx).is_refreshing {
            return;
        }
        let started = Instant::now();
        self.catalog.update(cx, |c, cx| {
            c.is_refreshing = true;
            cx.notify();
        });
        let refresh = state::catalog::refresh(cx);
        let catalog = self.catalog.clone();
        cx.spawn(async move |_, cx| {
            let result = refresh.await;
            let elapsed = started.elapsed();
            state::hold_spinner(started, cx).await;
            cx.update(|cx| {
                catalog.update(cx, |c, cx| {
                    c.is_refreshing = false;
                    cx.notify();
                });
                let toast = match result {
                    Err(e) => {
                        let message = format!("Failed to refresh addons: {}", truncate_chars(&e.message(), 100));
                        Toast::new("Error", message).icon(icons::TRIANGLE_ALERT)
                    }
                    Ok(_) => Toast::new("Completed", format!("Refreshed addons in {}ms", elapsed.as_millis()))
                        .icon(icons::REFRESH_CW),
                };
                toast::show(cx, toast);
            });
        })
        .detach();
    }
}

impl Render for AddonsToolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let catalog = self.catalog.read(cx);
        let ready = catalog.is_ready;
        let refreshing = catalog.is_refreshing;
        let selected_tag = catalog.selected_tag();
        let prefs = state::preferences(cx).read(cx);
        let (view_mode, sort) = (prefs.addon_view_mode, prefs.addon_sort);

        let search_focused = ready && self.search.read(cx).focus_handle(cx).is_focused(window);
        let tag_control = tag_selector(self.catalog.clone(), selected_tag, self.tag_scroll.clone(), ready, &t);

        let refresh_icon = if refreshing {
            spinner().with_size(px(14.0)).into_any_element()
        } else {
            Icon::new(icons::REFRESH_CW).size(px(14.0)).into_any_element()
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
                // Render the tag selector as a sibling of `Input` inside a shared bordered frame so clicking a tag
                // never enters `RawInput`'s focus-tracking subtree.
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .h(px(32.0))
                        .pr(px(6.0))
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
                                        .disabled(!ready)
                                        .h(px(30.0))
                                        .pr(px(8.0))
                                        .w_full()
                                        .border_0()
                                        .bg(transparent_black())
                                        .shadow(vec![]),
                                ),
                        )
                        .child(tag_control),
                )
                .child(display_popover(view_mode, sort, ready, &t))
                .child(
                    Tooltip::new("Refresh catalog").side(Side::Bottom).child(
                        Button::new("addons-refresh")
                            .variant(ButtonVariant::Outline)
                            .size(ButtonSize::Icon)
                            .w(px(32.0))
                            .h(px(32.0))
                            .disabled(!ready || refreshing)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                            .child(refresh_icon),
                    ),
                ),
        )
    }
}
