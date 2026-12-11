//! Detail pane of a published addon: ambient editorial hero, underline tab bar (`Overview`, `Analytics`, `Listing`,
//! `Activity`), data-first overview (review tracker/notice, 4-card KPI strip, daily downloads, version adoption, and
//! listing health checklist), and inline edit mode.
use std::rc::Rc;

use cam_core::api::developer::{
    declaration::{PublishFormState, bool_of, list_of, text_of, values_to_form},
    types::{AddonDeveloperStats, EditorSource, VersionLagBucket},
};
use cam_ui::{
    components::{Button, ButtonSize, ButtonVariant, ScrollArea, Skeleton},
    icons,
    theme::{Tokens, TokensExt, Tw, TwText, alpha, radius, shadow_lg_tinted, tw},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px,
};

use super::{
    Selection,
    bits::{MetaCell, StatusChip, declaration_card, dot_pill, loading_block, mono_pill, soft_pill, surface_card},
    edit_panel::{AddonEditPanel, EditPanelEvent, EditPanelProps},
    fmt,
    host::Host,
    owned::{AddonReview, OwnedAddon, ReviewHistoryTone, ReviewOutcome, latest_review},
    queries::DevQueries,
    review_status::{ActionCallback, ReviewStatus},
    statistics::{
        AddonStatistics, daily_download_chart, format_ratio, period_downloads_delta, period_subscriber_delta,
        period_toggle, series_in_window, version_adoption_card,
    },
};
use crate::ui::{
    addon_icon::{AddonIcon, AddonIconSize, addon_icon_url},
    format::time_ago,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    View,
    Edit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddonTab {
    Overview,
    Analytics,
    Listing,
    Activity,
}

impl AddonTab {
    const ALL: [Self; 4] = [Self::Overview, Self::Analytics, Self::Listing, Self::Activity];

    const fn id(self) -> &'static str {
        match self {
            Self::Overview => "dev-tab-overview",
            Self::Analytics => "dev-tab-analytics",
            Self::Listing => "dev-tab-listing",
            Self::Activity => "dev-tab-activity",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Analytics => "Analytics",
            Self::Listing => "Listing",
            Self::Activity => "Activity",
        }
    }
}

pub struct AddonDetails {
    addon: OwnedAddon,
    webhook_install_url: String,
    host: Host,
    queries: Entity<DevQueries>,
    tab: AddonTab,
    mode: Mode,
    /// Period for the Overview daily-downloads chart, 7 or 30.
    overview_period: u32,
    edit_panel: Option<Entity<AddonEditPanel>>,
    statistics: Option<Entity<AddonStatistics>>,
    review_view: Option<(AddonReview, Entity<ReviewStatus>)>,
    /// Submission whose values were requested for editing or diffing.
    pending_requested: Option<i64>,
    scroll: ScrollHandle,
}

impl AddonDetails {
    pub fn new(addon: OwnedAddon, webhook_install_url: String, host: Host, cx: &mut Context<Self>) -> Self {
        let queries = host.queries.clone();
        let source = EditorSource::Addon { uuid: addon.uuid.clone() };
        let uuid = addon.uuid.clone();
        let pending_id = Self::pending_id(latest_review(&addon.review_history));
        queries.update(cx, |q, cx| {
            q.ensure_values(&source, cx);
            q.ensure_stats(&uuid, cx);
            if let Some(id) = pending_id {
                q.ensure_submission(id, cx);
                q.ensure_values(&EditorSource::Submission { id }, cx);
            }
        });
        cx.observe(&queries, |this, _, cx| {
            this.sync_pending(cx);
            cx.notify();
        })
        .detach();
        Self {
            addon,
            webhook_install_url,
            host,
            queries,
            tab: AddonTab::Overview,
            mode: Mode::View,
            overview_period: 30,
            edit_panel: None,
            statistics: None,
            review_view: None,
            pending_requested: pending_id,
            scroll: ScrollHandle::new(),
        }
    }

    /// Hands the page's latest data for this addon to the view. Called on every render of the page.
    pub fn set_props(&mut self, addon: OwnedAddon, webhook_install_url: String, cx: &mut Context<Self>) {
        self.addon = addon;
        self.webhook_install_url = webhook_install_url;
        self.sync_pending(cx);
    }

    fn source(&self) -> EditorSource {
        EditorSource::Addon { uuid: self.addon.uuid.clone() }
    }

    /// Submission being revised or diffed: the review is in review or rejected.
    fn pending_id(review: Option<AddonReview>) -> Option<i64> {
        match review {
            Some(r) if matches!(r.status, ReviewOutcome::InReview | ReviewOutcome::Rejected) => Some(r.submission_id),
            _ => None,
        }
    }

    fn sync_pending(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = Self::pending_id(latest_review(&self.addon.review_history))
            && self.pending_requested != Some(id)
        {
            self.pending_requested = Some(id);
            self.queries.update(cx, |q, cx| {
                q.ensure_submission(id, cx);
                q.ensure_values(&EditorSource::Submission { id }, cx);
            });
        }
    }

    fn select_tab(&mut self, tab: AddonTab, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::View;
        self.edit_panel = None;
        if tab == AddonTab::Analytics && self.statistics.is_none() {
            let uuid = self.addon.uuid.clone();
            self.statistics = Some(cx.new(|cx| AddonStatistics::new(uuid, window, cx)));
        }
        self.tab = tab;
        cx.notify();
    }

    fn start_edit(&mut self, cx: &mut Context<Self>) {
        self.tab = AddonTab::Listing;
        self.mode = Mode::Edit;
        self.edit_panel = None;
        self.sync_pending(cx);
        cx.notify();
    }

    fn leave_edit(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::View;
        self.edit_panel = None;
        cx.notify();
    }

    fn display(&self, form: Option<&PublishFormState>) -> OwnedAddon {
        let Some(form) = form else { return self.addon.clone() };
        let alias = text_of(&form.values, "alias");
        let branch = text_of(&form.values, "branch");
        let repo = text_of(&form.values, "repo");
        let author = text_of(&form.values, "author");
        let description = text_of(&form.values, "description");
        let tags = list_of(&form.values, "tags");
        OwnedAddon {
            alias: if alias.is_empty() { self.addon.alias.clone() } else { alias },
            repo: if repo.is_empty() { self.addon.repo.clone() } else { repo },
            branch: (!branch.is_empty()).then_some(branch).or_else(|| self.addon.branch.clone()),
            author: if author.is_empty() { self.addon.author.clone() } else { author },
            description: if description.is_empty() { self.addon.description.clone() } else { description },
            tags: if tags.is_empty() { self.addon.tags.clone() } else { tags },
            library: bool_of(&form.values, "library"),
            ..self.addon.clone()
        }
    }
}

impl Render for AddonDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let (loaded, stats_view) = {
            let q = self.queries.read(cx);
            (q.values(Some(&self.source()), cx), q.stats(&self.addon.uuid, cx))
        };
        let form = loaded.values.as_ref().map(values_to_form);
        let display = self.display(form.as_ref());
        let review = latest_review(&display.review_history);
        let pending_id = Self::pending_id(review);
        let editing = self.mode == Mode::Edit;
        let pending = match (editing, pending_id) {
            (true, Some(id)) => self.queries.read(cx).values(Some(&EditorSource::Submission { id }), cx),
            _ => Default::default(),
        };
        let pending_form = pending.values.as_ref().map(values_to_form);

        let submit_label = match review.map(|r| r.status) {
            Some(ReviewOutcome::InReview) => "Update submission",
            Some(ReviewOutcome::Rejected) => "Resubmit for review",
            _ => "Submit for review",
        };
        let edit_label = match review.map(|r| r.status) {
            Some(ReviewOutcome::Rejected) => "Revise changes",
            Some(ReviewOutcome::InReview) => "Edit pending",
            _ => "Edit listing",
        };

        let latest_tag: Option<String> = stats_view
            .stats
            .as_ref()
            .and_then(|s| s.versions.share.iter().find(|v| v.lag_bucket == VersionLagBucket::Latest))
            .map(|v| v.tag_name.clone());

        let hero = self.render_hero(
            HeroProps {
                display: &display,
                review,
                latest_tag: latest_tag.as_deref(),
                edit_label,
                edit_disabled: loaded.loading || loaded.error.is_some(),
            },
            &t,
            cx,
        );

        let body: AnyElement =
            if editing {
                if loaded.loading || pending.loading {
                    loading_block("Loading declaration...", cx).py(px(64.0)).into_any_element()
                } else if let Some(error) = loaded.error.clone() {
                    div().text_sm_tw().text_color(t.destructive).child(error).into_any_element()
                } else if let Some(id) = pending_id
                    && pending_form.is_none()
                {
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.0))
                        .py(px(64.0))
                        .child(div().text_center().text_sm_tw().text_color(t.destructive).child(
                            pending.error.clone().unwrap_or_else(|| "This submission could not be loaded.".into()),
                        ))
                        .child(Button::new("pending-retry").variant(ButtonVariant::Outline).label("Retry").on_click({
                            let queries = self.queries.clone();
                            move |_, _, cx| {
                                queries.update(cx, |q, cx| q.refetch_values(&EditorSource::Submission { id }, cx))
                            }
                        }))
                        .into_any_element()
                } else {
                    if self.edit_panel.is_none() {
                        let initial = pending_form.or(form).unwrap_or_default();
                        let props = EditPanelProps {
                            initial,
                            initial_submission_id: pending_id,
                            name_locked: true,
                            require_changes: review.map(|r| r.status) != Some(ReviewOutcome::Rejected),
                            intro_title: EditPanelProps::DEFAULT_TITLE,
                            intro_note: EditPanelProps::DEFAULT_NOTE,
                            submit_label,
                            scroll: Some(self.scroll.clone()),
                        };
                        let panel = cx.new(|cx| AddonEditPanel::new(props, window, cx));
                        cx.subscribe(&panel, |this, _, event: &EditPanelEvent, cx| match event {
                            EditPanelEvent::Cancel => this.leave_edit(cx),
                            EditPanelEvent::Submitted => {
                                this.leave_edit(cx);
                                this.host.refresh(cx).detach();
                            }
                        })
                        .detach();
                        self.edit_panel = Some(panel);
                    }
                    self.edit_panel.clone().unwrap().into_any_element()
                }
            } else {
                match self.tab {
                    AddonTab::Overview => self.overview_pane(
                        &display,
                        form.as_ref(),
                        stats_view.stats.as_ref(),
                        stats_view.loading,
                        review,
                        cx,
                    ),
                    AddonTab::Analytics => match &self.statistics {
                        Some(s) => s.clone().into_any_element(),
                        None => div().into_any_element(),
                    },
                    AddonTab::Listing => {
                        if loaded.loading && display.description.is_empty() && display.repo.is_empty() {
                            loading_block("Loading declaration...", cx).py(px(64.0)).into_any_element()
                        } else if let Some(error) = loaded.error.clone() {
                            div().text_sm_tw().text_color(t.destructive).child(error).into_any_element()
                        } else {
                            self.listing_pane(&display, form.as_ref(), &t)
                        }
                    }
                    AddonTab::Activity => self.activity_pane(&display, cx),
                }
            };

        div().size_full().min_h_0().flex().flex_col().child(hero).child(
            ScrollArea::new("addon-details-scroll")
                .flex_1()
                .min_h_0()
                .track_scroll(&self.scroll)
                .content_style(|d| d.px(px(22.0)).pt(px(16.0)).pb(px(22.0)).flex().flex_col().gap(px(14.0)))
                .child(body),
        )
    }
}

struct HeroProps<'a> {
    display: &'a OwnedAddon,
    review: Option<AddonReview>,
    latest_tag: Option<&'a str>,
    edit_label: &'static str,
    edit_disabled: bool,
}

impl AddonDetails {
    fn render_hero(&self, props: HeroProps<'_>, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let HeroProps { display, review, latest_tag, edit_label, edit_disabled } = props;
        let submission_count = display.review_history.len();
        let icon_url = addon_icon_url(display.icon.as_deref(), Some(&display.repo), display.branch.as_deref(), true);
        let wash_color = match review.map(|r| r.status) {
            Some(ReviewOutcome::Rejected) => t.destructive,
            Some(ReviewOutcome::InReview) => tw(Tw::Amber, 400),
            _ => t.primary,
        };
        let repo_slug = display.repo.rsplit('/').next().unwrap_or(&display.repo).to_string();
        let repo_url = (!display.repo.is_empty()).then(|| format!("https://github.com/{}", display.repo));
        let review_status = review.map(|r| r.status);

        let status_pill = if display.public {
            dot_pill(
                "Live",
                tw(Tw::Emerald, 400),
                tw(Tw::Emerald, 300),
                alpha(tw(Tw::Emerald, 500), 0.12),
                alpha(tw(Tw::Emerald, 500), 0.28),
            )
        } else {
            dot_pill("Not public yet", t.primary, t.primary, alpha(t.primary, 0.12), alpha(t.primary, 0.3))
        };
        let review_pill = match review.map(|r| r.status) {
            Some(ReviewOutcome::InReview) => Some(soft_pill(
                "Edits in review",
                tw(Tw::Amber, 300),
                alpha(tw(Tw::Amber, 500), 0.12),
                alpha(tw(Tw::Amber, 500), 0.28),
            )),
            Some(ReviewOutcome::Rejected) => {
                Some(soft_pill("Edits rejected", t.destructive, alpha(t.destructive, 0.12), alpha(t.destructive, 0.3)))
            }
            _ => None,
        };

        let mut author_line = div()
            .h(px(20.0))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .overflow_hidden()
            .text_xs_tw()
            .text_color(t.muted_foreground);
        if !display.author.is_empty() {
            author_line = author_line.child(div().flex_none().child("by")).child(
                div()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(alpha(t.foreground, 0.9))
                    .child(display.author.clone()),
            );
        } else if display.library {
            author_line = author_line.child(div().flex_none().child("Shared library"));
        }
        if let Some(pill) = review_pill {
            author_line = author_line.child(pill);
        }

        let mut meta_strip = div()
            .mt(px(10.0))
            .h(px(20.0))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .overflow_hidden()
            .text_xs_tw()
            .text_color(t.muted_foreground);
        let mut has_meta = false;
        if let Some(url) = repo_url {
            let primary = t.primary;
            meta_strip = meta_strip.child(
                div()
                    .id("hero-repo-link")
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .font_mono_tw()
                    .text_px_tw(11.5)
                    .text_color(primary)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(div().min_w_0().flex_shrink(1.0).truncate().child(repo_slug))
                    .child(Icon::new(icons::ARROW_UP_RIGHT).size(px(11.0)).flex_none()),
            );
            has_meta = true;
        }
        if let Some(branch) = &display.branch {
            if has_meta {
                meta_strip = meta_strip.child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("·"));
            }
            meta_strip = meta_strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .min_w_0()
                    .flex_shrink(1.0)
                    .max_w(px(145.0))
                    .overflow_hidden()
                    .child(
                        Icon::new(icons::GIT_BRANCH)
                            .size(px(11.0))
                            .flex_none()
                            .text_color(alpha(t.muted_foreground, 0.75)),
                    )
                    .child(div().min_w_0().truncate().child(branch.clone())),
            );
            has_meta = true;
        }
        if let Some(tag) = latest_tag {
            if has_meta {
                meta_strip = meta_strip.child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("·"));
            }
            meta_strip = meta_strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .min_w_0()
                    .flex_shrink(1.0)
                    .max_w(px(145.0))
                    .overflow_hidden()
                    .font_mono_tw()
                    .text_px_tw(11.5)
                    .child(Icon::new(icons::TAG).size(px(11.0)).flex_none().text_color(alpha(t.muted_foreground, 0.75)))
                    .child(div().min_w_0().truncate().child(tag.to_string())),
            );
        } else if display.library {
            if has_meta {
                meta_strip = meta_strip.child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("·"));
            }
            meta_strip = meta_strip.child(div().flex_none().child("Library"));
        }

        let actions = div().flex().flex_none().items_center().child(
            Button::new("addon-edit")
                .size(ButtonSize::Sm)
                .label(if self.mode == Mode::Edit { "Close editor" } else { edit_label })
                .disabled(edit_disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.mode == Mode::Edit {
                        this.leave_edit(cx);
                    } else {
                        this.start_edit(cx);
                    }
                })),
        );

        let tab_bar =
            div().mt(px(10.0)).flex().items_center().gap(px(20.0)).children(AddonTab::ALL.into_iter().map(|tab| {
                let active = self.tab == tab && self.mode == Mode::View;
                let border_color = if active { t.primary } else { gpui_kit::transparent_black() };
                let label_color = if active { t.foreground } else { t.muted_foreground };
                let fg = t.foreground;
                let activity_badge = (tab == AddonTab::Activity)
                    .then(|| match review_status {
                        Some(ReviewOutcome::Rejected) => Some(
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(alpha(t.destructive, 0.32))
                                .bg(alpha(t.destructive, 0.12))
                                .px(px(6.0))
                                .py(px(1.0))
                                .text_px_tw(10.0)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.destructive)
                                .child("1 rejected"),
                        ),
                        Some(ReviewOutcome::InReview) => Some(
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(alpha(tw(Tw::Amber, 500), 0.32))
                                .bg(alpha(tw(Tw::Amber, 500), 0.12))
                                .px(px(6.0))
                                .py(px(1.0))
                                .text_px_tw(10.0)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tw(Tw::Amber, 300))
                                .child("1 open"),
                        ),
                        _ if submission_count > 0 => Some(
                            div()
                                .rounded_full()
                                .bg(t.muted)
                                .px(px(6.0))
                                .py(px(1.0))
                                .font_mono_tw()
                                .text_px_tw(10.0)
                                .text_color(t.muted_foreground)
                                .child(submission_count.to_string()),
                        ),
                        _ => None,
                    })
                    .flatten();
                div()
                    .id(tab.id())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .pb(px(10.0))
                    .border_b_2()
                    .border_color(border_color)
                    .text_sm_tw()
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .text_color(label_color)
                    .cursor_pointer()
                    .when(!active, |d| d.hover(move |s| s.text_color(fg)))
                    .on_click(cx.listener(move |this, _, window, cx| this.select_tab(tab, window, cx)))
                    .child(tab.label())
                    .children(activity_badge)
                    .test_support()
            }));

        div()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(t.border)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(alpha(wash_color, 0.085), 0.0),
                linear_color_stop(alpha(t.card, 0.22), 1.0),
            ))
            .px(px(22.0))
            .pt(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                AddonIcon::new(display.alias.clone(), icon_url)
                                    .size(AddonIconSize::Md)
                                    .shadow(shadow_lg_tinted(alpha(gpui_kit::black(), 0.35))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .h(px(24.0))
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_shrink(1.0)
                                                    .truncate()
                                                    .text_lg_tw()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(display.alias.clone()),
                                            )
                                            .child(status_pill),
                                    )
                                    .child(author_line),
                            ),
                    )
                    .child(actions),
            )
            .child(meta_strip)
            .child(tab_bar)
    }

    fn overview_pane(
        &mut self,
        display: &OwnedAddon,
        form: Option<&PublishFormState>,
        stats: Option<&AddonDeveloperStats>,
        stats_loading: bool,
        review: Option<AddonReview>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();

        let review_el = review.map(|review| {
            if self.review_view.as_ref().map(|(r, _)| *r) != Some(review) {
                let host = self.host.clone();
                let uuid = display.uuid.clone();
                let this_edit = cx.entity().downgrade();
                let this_act = cx.entity().downgrade();
                let on_edit: ActionCallback = Rc::new(move |_, cx| {
                    let _ = this_edit.update(cx, |this, cx| this.start_edit(cx));
                });
                let on_activity: ActionCallback = Rc::new(move |window, cx| {
                    let _ = this_act.update(cx, |this, cx| this.select_tab(AddonTab::Activity, window, cx));
                });
                self.review_view =
                    Some((review, cx.new(|cx| ReviewStatus::new(uuid, review, host, on_edit, on_activity, cx))));
            }
            self.review_view.as_ref().unwrap().1.clone()
        });
        if review.is_none() {
            self.review_view = None;
        }
        let show_review = review_el.as_ref().is_some_and(|e| !e.read(cx).hidden());
        let has_active_review =
            matches!(review.map(|r| r.status), Some(ReviewOutcome::InReview | ReviewOutcome::Rejected));

        let not_public = (!display.public).then(|| {
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .rounded(radius::XL)
                .border_1()
                .border_color(alpha(t.primary, 0.3))
                .bg(alpha(t.primary, 0.06))
                .px(px(14.0))
                .py(px(11.0))
                .child(Icon::new(icons::EYE_OFF).size(px(15.0)).mt(px(2.0)).flex_none().text_color(t.primary))
                .child(
                    div()
                        .min_w_0()
                        .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Not public yet"))
                        .child(div().mt(px(2.0)).text_xs_tw().text_color(t.muted_foreground).child(
                            "Players can't find or install this addon until a release passes review. Releases with \
                             external scripts wait for moderator approval.",
                        )),
                )
        });

        let today = cam_core::clock::now().date_naive();
        let kpi_strip = render_kpi_strip(display, stats, stats_loading, today, &t);

        let downloads_card = (!has_active_review).then(|| {
            let this = cx.entity().downgrade();
            let toggle = period_toggle("overview-period", self.overview_period, &t, move |days, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.overview_period = days;
                    cx.notify();
                });
            });
            let chart_el: AnyElement = if let Some(stats) = stats {
                let pts = series_in_window(&stats.downloads.series, self.overview_period, today);
                daily_download_chart("overview-downloads", &pts, 94.0, &t).into_any_element()
            } else if stats_loading {
                Skeleton::new().w_full().h(px(94.0)).into_any_element()
            } else {
                div()
                    .text_xs_tw()
                    .text_color(t.muted_foreground)
                    .child("Download trend unavailable.")
                    .into_any_element()
            };
            surface_card(&t)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Daily downloads"))
                        .child(toggle),
                )
                .child(chart_el)
        });

        let adoption_card: Div = if let Some(stats) = stats {
            version_adoption_card(&stats.versions, &t)
        } else if stats_loading {
            surface_card(&t)
                .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Version adoption"))
                .child(Skeleton::new().w_full().h(px(54.0)))
        } else {
            surface_card(&t)
                .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Version adoption"))
                .child(div().text_xs_tw().text_color(t.muted_foreground).child("Statistics unavailable."))
        };

        let health_card = self.listing_health_card(display, form, &t, cx);
        let bottom_row =
            div().flex().gap(px(12.0)).child(adoption_card.flex_1().min_w_0()).child(health_card.flex_1().min_w_0());

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .when(show_review, |d| d.children(review_el))
            .children(not_public)
            .when_some(display.warning.clone(), |d, warning| {
                d.child(
                    div()
                        .rounded(radius::LG)
                        .border_1()
                        .border_color(alpha(t.destructive, 0.3))
                        .bg(alpha(t.destructive, 0.06))
                        .p(px(12.0))
                        .text_xs_tw()
                        .child(warning),
                )
            })
            .child(kpi_strip)
            .children(downloads_card)
            .child(bottom_row)
            .into_any_element()
    }

    fn listing_health_card(
        &self,
        display: &OwnedAddon,
        form: Option<&PublishFormState>,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Div {
        let has_icon_and_desc = display.icon.is_some() && !display.description.trim().is_empty();
        let has_tags = !display.tags.is_empty();
        let kofi = form.map(|f| text_of(&f.values, "kofi")).unwrap_or_default();
        let has_kofi = !kofi.trim().is_empty();

        let done_count = usize::from(display.webhook_enabled)
            + usize::from(has_icon_and_desc)
            + usize::from(has_tags)
            + usize::from(has_kofi);

        let webhook_sub = if display.webhook_enabled {
            display
                .webhook_last_event_at
                .as_ref()
                .map(|at| format!("· last {}", time_ago(at)))
                .unwrap_or_else(|| "· active".into())
        } else {
            String::new()
        };
        let webhook_action = (!display.webhook_enabled && !self.webhook_install_url.is_empty()).then(|| {
            let install = self.webhook_install_url.clone();
            health_action_link("health-webhook", "Enable", t, move |_, _, cx| cx.open_url(&install))
        });

        let desc_action = (!has_icon_and_desc).then(|| {
            let this = cx.entity().downgrade();
            health_action_link("health-desc", "Edit", t, move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.start_edit(cx));
            })
        });
        let tags_sub = if has_tags { format!("· {}", display.tags.join(", ")) } else { String::new() };
        let tags_action = (!has_tags).then(|| {
            let this = cx.entity().downgrade();
            health_action_link("health-tags", "Add", t, move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.start_edit(cx));
            })
        });
        let kofi_action = (!has_kofi).then(|| {
            let this = cx.entity().downgrade();
            health_action_link("health-kofi", "Add", t, move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.start_edit(cx));
            })
        });

        surface_card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Listing health"))
                    .child(
                        div()
                            .font_mono_tw()
                            .text_px_tw(11.0)
                            .text_color(t.muted_foreground)
                            .child(format!("{done_count} of 4")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(health_row(
                        display.webhook_enabled,
                        if display.webhook_enabled { "Instant updates" } else { "Instant updates off" },
                        &webhook_sub,
                        webhook_action,
                        t,
                    ))
                    .child(health_row(
                        has_icon_and_desc,
                        if has_icon_and_desc { "Icon & description set" } else { "Missing icon or description" },
                        "",
                        desc_action,
                        t,
                    ))
                    .child(health_row(
                        has_tags,
                        if has_tags { "Tagged" } else { "No tags set" },
                        &tags_sub,
                        tags_action,
                        t,
                    ))
                    .child(health_row(
                        has_kofi,
                        if has_kofi { "Ko-fi linked" } else { "No Ko-fi link" },
                        "",
                        kofi_action,
                        t,
                    )),
            )
    }

    fn listing_pane(&self, display: &OwnedAddon, form: Option<&PublishFormState>, t: &Tokens) -> AnyElement {
        let keywords = form.map(|f| list_of(&f.values, "keywords")).unwrap_or_default();
        let dependencies = form.map(|f| list_of(&f.values, "dependencies")).unwrap_or_default();
        let kofi = form.map(|f| text_of(&f.values, "kofi")).unwrap_or_default();
        let published_meta =
            display.added_at.as_ref().map(|d| SharedString::from(format!("Published {}", fmt::local_date(d))));

        let mut cells = Vec::new();
        if !display.repo.is_empty() {
            cells.push(MetaCell::link(
                "listing-repo",
                "Repository",
                display.repo.clone(),
                format!("https://github.com/{}", display.repo),
                t,
            ));
        }
        cells.push(MetaCell {
            label: "Branch",
            content: match &display.branch {
                Some(b) => mono_pill(icons::GIT_BRANCH, b.clone(), t).into_any_element(),
                None => div().text_xs_tw().text_color(t.muted_foreground).child("Not specified").into_any_element(),
            },
        });
        cells.push(MetaCell::pills("Tags", &display.tags, false, t));
        cells.push(MetaCell::pills("Keywords", &keywords, true, t));
        if !dependencies.is_empty() {
            cells.push(MetaCell::pills("Dependencies", &dependencies, false, t));
        }
        cells.push(MetaCell::text("Type", if display.library { "Shared library" } else { "Standard addon" }, false, t));
        if !kofi.is_empty() {
            cells.push(MetaCell::link("listing-kofi", "Ko-fi", kofi.clone(), format!("https://ko-fi.com/{kofi}"), t));
        } else {
            cells.push(MetaCell::text("Ko-fi", "Not linked", true, t));
        }

        declaration_card("Published declaration", published_meta, &display.description, cells, t).into_any_element()
    }

    fn activity_pane(&self, display: &OwnedAddon, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        if display.review_history.is_empty() {
            return surface_card(&t)
                .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Review & submission activity"))
                .child(div().text_sm_tw().text_color(t.muted_foreground).child("No submissions yet."))
                .into_any_element();
        }
        let len = display.review_history.len();
        surface_card(&t)
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Review & submission activity"))
                    .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child("Newest first")),
            )
            .child(div().flex().flex_col().children(display.review_history.iter().enumerate().map(|(i, entry)| {
                let host = self.host.clone();
                let selection = Selection::Submission(entry.submission_id);
                let node_color = match entry.tone {
                    ReviewHistoryTone::Approved => tw(Tw::Emerald, 400),
                    ReviewHistoryTone::Review => tw(Tw::Amber, 400),
                    ReviewHistoryTone::Rejected => t.destructive,
                    ReviewHistoryTone::Unknown => t.muted_foreground,
                };
                let line_color = alpha(t.foreground, 0.16);
                let is_first = i == 0;
                let is_last = i + 1 == len;
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(16.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .child(div().flex_1().w(px(1.5)).when(!is_first, |d| d.bg(line_color)))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .border_2()
                                            .border_color(alpha(node_color, 0.35))
                                            .bg(node_color),
                                    )
                                    .child(div().flex_1().w(px(1.5)).when(!is_last, |d| d.bg(line_color))),
                            )
                            .when(!is_last, |d| d.child(div().flex_none().w(px(1.5)).h(px(10.0)).bg(line_color))),
                    )
                    .child(
                        div().flex_1().min_w_0().when(!is_last, |d| d.pb(px(10.0))).child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .rounded(radius::LG)
                                .border_1()
                                .border_color(t.border)
                                .bg(alpha(t.background, 0.55))
                                .px(px(12.0))
                                .py(px(10.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(7.0))
                                                .child(
                                                    div()
                                                        .font_mono_tw()
                                                        .text_xs_tw()
                                                        .text_color(t.muted_foreground)
                                                        .child(format!("#{}", entry.submission_id)),
                                                )
                                                .child(StatusChip::new(entry.tone, entry.status.clone())),
                                        )
                                        .child(
                                            div().mt(px(4.0)).text_xs_tw().text_color(t.muted_foreground).child(
                                                entry
                                                    .date
                                                    .as_ref()
                                                    .map(fmt::local_date)
                                                    .unwrap_or_else(|| "Date unavailable".into()),
                                            ),
                                        ),
                                )
                                .child(
                                    Button::new(("history-view", entry.submission_id as usize))
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Outline)
                                        .label("Inspect")
                                        .on_click(move |_, _, cx| host.select(selection.clone(), cx)),
                                ),
                        ),
                    )
            })))
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Overview KPI strip and health checklist helpers
// ---------------------------------------------------------------------------------------------------------------------

fn render_kpi_strip(
    display: &OwnedAddon,
    stats: Option<&AddonDeveloperStats>,
    loading: bool,
    today: chrono::NaiveDate,
    t: &Tokens,
) -> Div {
    let dl_total = stats.map(|s| s.downloads.total).unwrap_or(display.downloads);
    let dl_delta = stats.and_then(|s| period_downloads_delta(&s.downloads.series, 30, today));
    let dl_sub = match dl_delta {
        Some(n) if n > 0 => kpi_delta_sub(format!("+{}", fmt::number(n)), "last 30d", tw(Tw::Emerald, 400), t),
        Some(0) => kpi_muted_sub("No change last 30d", t),
        _ => kpi_muted_sub("All-time total", t),
    };

    let (sub_val, sub_sub) = match stats {
        Some(s) => {
            let delta = period_subscriber_delta(&s.subscribers.series, 7, today);
            let sub = match delta {
                Some(n) if n > 0 => kpi_delta_sub(format!("+{}", fmt::number(n)), "this week", tw(Tw::Emerald, 400), t),
                Some(n) if n < 0 => kpi_delta_sub(fmt::number(n), "this week", t.destructive, t),
                Some(0) => kpi_muted_sub("No change this week", t),
                _ => kpi_muted_sub("Active installs", t),
            };
            (fmt::number(s.subscribers.current), sub)
        }
        None => ("—".into(), kpi_muted_sub(if loading { "Loading..." } else { "Unavailable" }, t)),
    };

    let (like_val, like_sub) = match stats {
        Some(s) => match s.ratings.like_percentage {
            Some(pct) => (
                format_ratio(pct),
                kpi_muted_sub(
                    format!("{} of {} votes", fmt::number(s.ratings.likes), fmt::number(s.ratings.total_votes)),
                    t,
                ),
            ),
            None => ("—".into(), kpi_muted_sub("No votes yet", t)),
        },
        None => match display.like_percentage {
            Some(pct) => (format_ratio(pct / 100.0), kpi_muted_sub("Catalog rating", t)),
            None => ("—".into(), kpi_muted_sub(if loading { "Loading..." } else { "No votes yet" }, t)),
        },
    };

    let (latest_val, latest_sub) = match stats {
        Some(s) => {
            let total: i64 = VersionLagBucket::ALL.iter().map(|b| s.versions.buckets.count(*b)).sum();
            if total > 0 {
                let latest_count = s.versions.buckets.count(VersionLagBucket::Latest);
                let tag = s
                    .versions
                    .share
                    .iter()
                    .find(|v| v.lag_bucket == VersionLagBucket::Latest)
                    .map(|v| format!("on {}", v.tag_name))
                    .unwrap_or_else(|| "on latest release".into());
                (format_ratio(latest_count as f64 / total as f64), kpi_muted_sub(tag, t))
            } else {
                ("—".into(), kpi_muted_sub("No installs yet", t))
            }
        }
        None => ("—".into(), kpi_muted_sub(if loading { "Loading..." } else { "Unavailable" }, t)),
    };

    div()
        .flex()
        .gap(px(8.0))
        .child(kpi_card("Downloads", fmt::number(dl_total), dl_sub, false, t))
        .child(kpi_card("Subscribers", sub_val, sub_sub, loading && stats.is_none(), t))
        .child(kpi_card(
            "Liked",
            like_val,
            like_sub,
            loading && stats.is_none() && display.like_percentage.is_none(),
            t,
        ))
        .child(kpi_card("On latest", latest_val, latest_sub, loading && stats.is_none(), t))
}

fn kpi_card(label: &'static str, value: String, subtitle: AnyElement, skeleton: bool, t: &Tokens) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .rounded(radius::XL)
        .border_1()
        .border_color(alpha(t.border, 0.85))
        .bg(alpha(t.card, 0.55))
        .px(px(12.0))
        .py(px(10.0))
        .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(label))
        .child(if skeleton {
            Skeleton::new().h(px(24.0)).w(px(56.0)).into_any_element()
        } else {
            div().font_mono_tw().text_xl_tw().font_weight(FontWeight::SEMIBOLD).child(value).into_any_element()
        })
        .child(subtitle)
}

fn kpi_delta_sub(delta: String, rest: &'static str, color: gpui_kit::Hsla, t: &Tokens) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(4.0))
        .text_px_tw(11.0)
        .text_color(t.muted_foreground)
        .child(div().flex_none().font_mono_tw().font_weight(FontWeight::MEDIUM).text_color(color).child(delta))
        .child(div().min_w_0().truncate().child(rest))
        .into_any_element()
}

fn kpi_muted_sub(text: impl Into<SharedString>, t: &Tokens) -> AnyElement {
    div().min_w_0().truncate().text_px_tw(11.0).text_color(t.muted_foreground).child(text.into()).into_any_element()
}

fn health_row(ok: bool, label: &'static str, detail: &str, action: Option<AnyElement>, t: &Tokens) -> Div {
    let icon = if ok {
        Icon::new(icons::CHECK).size(px(13.0)).flex_none().text_color(tw(Tw::Emerald, 400))
    } else {
        Icon::new(icons::CIRCLE).size(px(13.0)).flex_none().text_color(alpha(t.muted_foreground, 0.5))
    };
    let has_detail = !detail.is_empty();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_xs_tw()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(7.0))
                .child(icon)
                .child(
                    div()
                        .when(has_detail, |d| d.flex_none())
                        .when(!has_detail, |d| d.min_w_0().truncate())
                        .text_color(if ok { t.foreground } else { t.muted_foreground })
                        .child(label),
                )
                .when(has_detail, |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_px_tw(11.0)
                            .text_color(t.muted_foreground)
                            .child(detail.to_string()),
                    )
                }),
        )
        .children(action)
}

fn health_action_link(
    id: &'static str,
    label: &'static str,
    t: &Tokens,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let primary = t.primary;
    div()
        .id(id)
        .flex_none()
        .rounded(radius::SM)
        .px(px(5.0))
        .py(px(1.0))
        .text_px_tw(11.0)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(primary)
        .cursor_pointer()
        .hover(move |s| s.bg(alpha(primary, 0.12)))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}
