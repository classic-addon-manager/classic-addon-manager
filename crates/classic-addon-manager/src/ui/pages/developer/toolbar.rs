//! Title-bar slot for the Developer workspace: a 28 px column-locked scope switcher (`All` / `Addons` / `Submissions`)
//! and joined `[ Refresh | + New addon ]` action group matching `DetailTitleBar`, plus a `<- Developer / New addon`
//! breadcrumb while the publish form is open.
use std::time::{Duration, Instant};

use cam_ui::{
    components::{Side, Tooltip, spinner},
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};

use super::{DeveloperPage, owned::OwnedSubmissionStatus, queries::DevQueries};
use crate::{
    state,
    ui::shell::{self, titlebar::NoDrag as _},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeveloperScope {
    All,
    Addons,
    Submissions,
}

impl DeveloperScope {
    const fn id(self) -> &'static str {
        match self {
            Self::All => "dev-scope-all",
            Self::Addons => "dev-scope-addons",
            Self::Submissions => "dev-scope-submissions",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Addons => "Addons",
            Self::Submissions => "Submissions",
        }
    }
}

const HIGHLIGHT_TIMEOUT: Duration = Duration::from_secs(60);
/// Matches `groups`'s horizontal padding in `DeveloperPage::workspace` so the scope bar aligns with the list cards.
const LIST_PADDING_X: f32 = 12.0;

/// Leading draggable spacer inside the titlebar slot that aligns the toolbar's left edge with the Developer workspace
/// content column.
#[inline]
const fn workspace_left_inset(has_daru: bool) -> f32 {
    let inset = shell::SIDEBAR_WIDTH + LIST_PADDING_X - shell::titlebar::slot_left_offset(has_daru);
    if inset > 0.0 { inset } else { 0.0 }
}

/// Zero-allocation count label for the common single-digit case; falls back to an owned string for `>= 10`.
#[inline]
fn count_label(n: usize) -> SharedString {
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    if let Some(&s) = DIGITS.get(n) { SharedString::new_static(s) } else { SharedString::from(n.to_string()) }
}

pub struct DeveloperToolbar {
    page: WeakEntity<DeveloperPage>,
    queries: Entity<DevQueries>,
    show_spinner: bool,
    highlight_submissions: bool,
    /// Last seen `(submission_id, status)` snapshot used to detect poll updates without string allocations.
    previous: Option<Vec<(i64, OwnedSubmissionStatus)>>,
    highlight_task: Option<Task<()>>,
}

impl DeveloperToolbar {
    pub fn new(page: &Entity<DeveloperPage>, queries: Entity<DevQueries>, cx: &mut Context<Self>) -> Self {
        cx.observe(page, |_, _, cx| cx.notify()).detach();
        cx.observe(&queries, |this, _, cx| {
            this.observe_data(cx);
            cx.notify();
        })
        .detach();
        let mut this = Self {
            page: page.downgrade(),
            queries,
            show_spinner: false,
            highlight_submissions: false,
            previous: None,
            highlight_task: None,
        };
        this.observe_data(cx);
        this
    }

    /// Highlight the Submissions segment when a poll adds a submission or changes its status.
    fn observe_data(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.queries.read(cx).owned(cx).data else { return };
        let signatures: Vec<(i64, OwnedSubmissionStatus)> = data.submissions.iter().map(|s| (s.id, s.status)).collect();
        let Some(previous) = self.previous.replace(signatures) else { return };
        let current = self.previous.as_deref().unwrap_or_default();
        if current.iter().all(|sig| previous.contains(sig)) {
            return;
        }
        self.highlight_submissions = true;
        self.highlight_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIGHLIGHT_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| {
                this.highlight_submissions = false;
                this.highlight_task = None;
                cx.notify();
            });
        }));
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

    fn select_scope(&mut self, scope: DeveloperScope, cx: &mut Context<Self>) {
        self.highlight_task = None;
        self.highlight_submissions = false;
        let _ = self.page.update(cx, |page, cx| page.change_scope(scope, cx));
        cx.notify();
    }

    fn render_form_breadcrumb(&self, left_inset: f32, busy: bool, is_update: bool, t: &Tokens) -> gpui_kit::AnyElement {
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let primary = t.primary;
        let hover_bg = alpha(t.accent, 0.5);
        let page = self.page.clone();
        let leaf = if is_update { "Update submission" } else { "New addon" };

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
                    .child(
                        div()
                            .id("dev-form-back")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.0))
                            .rounded(radius::MD)
                            .px(px(8.0))
                            .py(px(5.0))
                            .ml(px(-8.0))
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
                            .child(Icon::new(icons::ARROW_LEFT).size(px(14.0)))
                            .child("Developer")
                            .test_support(),
                    )
                    .child(div().text_color(alpha(muted, 0.5)).child("/"))
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(primary).child(leaf)),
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
            if p.is_form_open() {
                let busy = p.is_form_busy(cx);
                let is_update = p.is_form_update(cx);
                return self.render_form_breadcrumb(left_inset, busy, is_update, &t);
            }
        }

        let owned = self.queries.read(cx).owned(cx);
        let Some(data) = owned.data else { return div().into_any_element() };
        let scope = self.page.upgrade().map(|p| p.read(cx).scope).unwrap_or(DeveloperScope::All);
        let addons_count = data.addons.len();
        let visible_submissions = data.standalone_submissions().len();
        let failed = owned.last_attempt_failed;
        let busy = self.show_spinner;
        let highlight_sub = self.highlight_submissions && scope != DeveloperScope::Submissions;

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
                            .id("dev-scope")
                            .no_drag()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(28.0))
                            .child(scope_segment(
                                DeveloperScope::All,
                                None,
                                scope == DeveloperScope::All,
                                false,
                                &t,
                                cx,
                            ))
                            .child(scope_segment(
                                DeveloperScope::Addons,
                                Some(addons_count),
                                scope == DeveloperScope::Addons,
                                false,
                                &t,
                                cx,
                            ))
                            .child(scope_segment(
                                DeveloperScope::Submissions,
                                Some(visible_submissions),
                                scope == DeveloperScope::Submissions,
                                highlight_sub,
                                &t,
                                cx,
                            )),
                    )
                    .child(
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

/// One segment of the joined `All | Addons | Submissions` scope switcher. Each segment owns its own border and outer
/// corner radii so hover and active fills clip cleanly against the GPU rounded border.
fn scope_segment(
    target: DeveloperScope,
    count: Option<usize>,
    active: bool,
    highlighted: bool,
    t: &Tokens,
    cx: &mut Context<DeveloperToolbar>,
) -> impl IntoElement {
    let first = target == DeveloperScope::All;
    let last = target == DeveloperScope::Submissions;
    let (bg, text, hover_bg, hover_text) = if active {
        (alpha(t.primary, 0.14), t.primary, alpha(t.primary, 0.2), t.primary)
    } else if highlighted {
        (alpha(t.primary, 0.1), t.primary, alpha(t.primary, 0.18), t.primary)
    } else {
        (alpha(t.muted, 0.35), t.muted_foreground, alpha(t.accent, 0.55), t.foreground)
    };
    let badge_bg = if active || highlighted { alpha(t.primary, 0.2) } else { alpha(t.foreground, 0.07) };
    let badge_fg = if active || highlighted { t.primary } else { t.muted_foreground };

    div()
        .id(target.id())
        .flex()
        .items_center()
        .gap(px(6.0))
        .h_full()
        .px(px(10.0))
        .border_1()
        .border_color(alpha(t.border, 0.85))
        .when(!first, |d| d.border_l_0())
        .when(first, |d| d.rounded_tl(radius::MD).rounded_bl(radius::MD))
        .when(last, |d| d.rounded_tr(radius::MD).rounded_br(radius::MD))
        .bg(bg)
        .text_xs_tw()
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(hover_text))
        .on_click(cx.listener(move |this, _, _, cx| this.select_scope(target, cx)))
        .child(target.label())
        .when_some(count, |d, n| {
            d.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(radius::SM)
                    .bg(badge_bg)
                    .text_size(px(10.0))
                    .line_height(px(12.0))
                    .text_color(badge_fg)
                    .child(count_label(n)),
            )
        })
        .test_support()
}
