//! Toolbar of the addons catalog page, shown in the title bar: a 28 px column-locked search + tag rail on the left and
//! a joined `[ List | Grid | Sort | Refresh ]` rail on the right, matching `DetailTitleBar` and `DeveloperToolbar`.
use std::time::Instant;

use cam_core::config::{AddonSort, AddonSortKey, AddonViewMode};
use cam_ui::{
    components::{
        Align, Input, InputState, Popover, PopoverCtx, ScrollbarAxis, Side, Tooltip, on_input_focus, on_input_settled,
        scrollbar_overlay, spinner, text_input_with_value,
    },
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
    toast::{self, Toast},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    Context, Entity, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::catalog::{ALL_TAG, CatalogState};
use crate::{
    state,
    ui::{
        format::truncate_chars,
        shell::{self, titlebar::NoDrag as _},
    },
};

/// Shared `(bg, fg, hover_bg, hover_fg)` palette for a 28 px titlebar segment.
#[inline]
fn segment_colors(active: bool, t: &Tokens) -> (Hsla, Hsla, Hsla, Hsla) {
    if active {
        (alpha(t.primary, 0.14), t.primary, alpha(t.primary, 0.22), t.primary)
    } else {
        (alpha(t.muted, 0.35), t.muted_foreground, alpha(t.accent, 0.55), t.foreground)
    }
}

/// Full text of a sort menu row inside the Sort popover.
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

/// Compact label shown directly on the titlebar Sort segment.
const fn sort_short_label(sort: AddonSort) -> &'static str {
    match sort {
        AddonSort::Default => "Newest",
        AddonSort::NameAsc => "A–Z",
        AddonSort::NameDesc => "Z–A",
        AddonSort::DownloadsDesc => "Popular",
        AddonSort::DownloadsAsc => "Least dl",
        AddonSort::RatingDesc => "Top rated",
        AddonSort::RatingAsc => "Lowest rated",
    }
}

/// Symbol of a sort key, shown on the Sort trigger and alongside each option in the Sort popover.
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

/// Single tag row inside the joined tag filter popover.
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
            catalog.update(cx, |c, cx| c.set_selected_tag(on_select_tag.clone(), cx));
            ctx.close(window, cx);
        })
        .child(div().min_w_0().flex_1().truncate().child(label))
        .when(active, |d| d.child(Icon::new(icons::CHECK).size(px(12.0)).flex_none().text_color(t.primary)))
}

/// Joined tag filter segment attached to the trailing edge of the search input.
fn tag_segment(
    catalog: Entity<CatalogState>,
    selected_tag: &SharedString,
    scroll: ScrollHandle,
    ready: bool,
    t: &Tokens,
) -> impl IntoElement {
    let is_filtered = selected_tag.as_ref() != ALL_TAG;
    let trigger_label = if is_filtered { selected_tag.clone() } else { SharedString::new_static("All tags") };
    let (bg, fg, hover_bg, hover_fg) = segment_colors(is_filtered, t);

    let trigger = div()
        .id("addons-tag-trigger")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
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
        .text_color(fg)
        .when(!ready, |d| d.opacity(0.5))
        .when(ready, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                // Blur any focused element (e.g. the search input) before `Popover` captures `prev_focus`.
                .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
        })
        .child(Icon::new(icons::TAG).size(px(12.0)).flex_none())
        .child(div().max_w(px(88.0)).truncate().child(trigger_label))
        .child(Icon::new(icons::CHEVRON_DOWN).size(px(12.0)).flex_none().text_color(fg))
        .test_support();

    Popover::new()
        .id("addons-tag")
        .side(Side::Bottom)
        .align(Align::End)
        .side_offset(6.0)
        .content_width(px(180.0))
        .content_style(|d| d.p(px(4.0)))
        .when(!ready, |p| p.open(false))
        .trigger(trigger)
        .content_with(move |ctx, _window, cx| {
            let t = cx.tokens();
            let state = catalog.read(cx);
            let current = state.selected_tag().as_ref();
            let rows = state
                .tags
                .iter()
                .enumerate()
                .map(|(i, tag)| tag_option(i, tag, tag == current, catalog.clone(), ctx.clone(), &t));

            div().flex().flex_col().child(section_heading("FILTER BY TAG", &t)).child(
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
        })
}

/// One segment of the joined List / Grid switcher on the right toolbar rail.
fn layout_segment(mode: AddonViewMode, active: bool, ready: bool, t: &Tokens) -> impl IntoElement {
    let (id, icon, tip, first) = match mode {
        AddonViewMode::List => ("addons-view-list", icons::LIST, "List view", true),
        AddonViewMode::Grid => ("addons-view-grid", icons::LAYOUT_GRID, "Grid view", false),
    };
    let (bg, fg, hover_bg, hover_fg) = segment_colors(active, t);

    Tooltip::new(tip).side(Side::Bottom).h_full().child(
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(30.0))
            .h(px(28.0))
            .border_1()
            .border_color(alpha(t.border, 0.85))
            .when(!first, |d| d.border_l_0())
            .when(first, |d| d.rounded_tl(radius::MD).rounded_bl(radius::MD))
            .bg(bg)
            .text_color(fg)
            .when(!ready, |d| d.opacity(0.5))
            .when(ready, |d| {
                d.cursor_pointer().hover(move |s| s.bg(hover_bg).text_color(hover_fg)).on_click(
                    move |_, _window, cx| {
                        state::preferences(cx).update(cx, |p, cx| p.set_addon_view_mode(mode, cx));
                    },
                )
            })
            .child(Icon::new(icon).size(px(13.0)).flex_none())
            .test_support(),
    )
}

/// One sort row inside the Sort popover.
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

/// Joined Sort popover segment sitting between the layout switcher and Refresh.
fn sort_segment(sort: AddonSort, ready: bool, t: &Tokens) -> impl IntoElement {
    let non_default = sort != AddonSort::Default;
    let (bg, fg, hover_bg, hover_fg) = segment_colors(non_default, t);

    let trigger = div()
        .id("addons-sort-trigger")
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(28.0))
        .px(px(10.0))
        .border_1()
        .border_l_0()
        .border_color(alpha(t.border, 0.85))
        .bg(bg)
        .text_xs_tw()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(!ready, |d| d.opacity(0.5))
        .when(ready, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
        })
        .child(Icon::new(sort_icon(sort.key())).size(px(13.0)).flex_none())
        .child(sort_short_label(sort))
        .child(Icon::new(icons::CHEVRON_DOWN).size(px(12.0)).flex_none().text_color(fg))
        .test_support();

    Popover::new()
        .id("addons-sort-popover")
        .side(Side::Bottom)
        .align(Align::End)
        .side_offset(6.0)
        .content_width(px(210.0))
        .content_style(|d| d.p(px(4.0)))
        .when(!ready, |p| p.open(false))
        .trigger(trigger)
        .content_with(move |ctx, _window, cx| {
            let t = cx.tokens();
            let sort_rows = AddonSort::ALL.into_iter().map(|s| sort_option(s, s == sort, ctx.clone(), &t));
            div().flex().flex_col().gap(px(1.0)).child(section_heading("SORT BY", &t)).children(sort_rows)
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
        let left_inset = shell::titlebar::content_left_inset(state::user(cx).read(cx).is_authenticated());

        let catalog = self.catalog.read(cx);
        let (ready, refreshing) = (catalog.is_ready, catalog.is_refreshing);
        let selected_tag = catalog.selected_tag();
        let prefs = state::preferences(cx).read(cx);
        let (view_mode, sort) = (prefs.addon_view_mode, prefs.addon_sort);

        let search_focused = ready && self.search.read(cx).focus_handle(cx).is_focused(window);
        let seg_border = alpha(t.border, 0.85);
        let seg_bg = alpha(t.muted, 0.35);
        let hover_bg = alpha(t.accent, 0.55);
        let fg = t.foreground;

        let refresh_disabled = !ready || refreshing;
        let refresh_segment = Tooltip::new("Refresh catalog").side(Side::Bottom).h_full().child(
            div()
                .id("addons-refresh")
                .flex()
                .items_center()
                .justify_center()
                .w(px(30.0))
                .h(px(28.0))
                .border_1()
                .border_l_0()
                .border_color(seg_border)
                .rounded_tr(radius::MD)
                .rounded_br(radius::MD)
                .bg(seg_bg)
                .text_color(t.muted_foreground)
                .when(refresh_disabled, |d| d.opacity(0.5))
                .when(!refresh_disabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                })
                .when(refreshing, |d| d.child(spinner().with_size(px(13.0))))
                .when(!refreshing, |d| d.child(Icon::new(icons::REFRESH_CW).size(px(13.0))))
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
                                    .w(px(224.0))
                                    .items_center()
                                    .gap(px(6.0))
                                    .h_full()
                                    .pl(px(9.0))
                                    .pr(px(4.0))
                                    .border_1()
                                    .border_color(if search_focused { alpha(t.ring, 0.7) } else { seg_border })
                                    .rounded_tl(radius::MD)
                                    .rounded_bl(radius::MD)
                                    .bg(if search_focused { alpha(t.muted, 0.5) } else { seg_bg })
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
                                                    .disabled(!ready)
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
                            .child(tag_segment(self.catalog.clone(), selected_tag, self.tag_scroll.clone(), ready, &t)),
                    )
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(28.0))
                            .child(layout_segment(AddonViewMode::List, view_mode == AddonViewMode::List, ready, &t))
                            .child(layout_segment(AddonViewMode::Grid, view_mode == AddonViewMode::Grid, ready, &t))
                            .child(sort_segment(sort, ready, &t))
                            .child(refresh_segment),
                    ),
            )
    }
}
