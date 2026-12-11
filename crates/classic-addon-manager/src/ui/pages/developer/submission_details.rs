//! Editorial review view of a standalone submission (open, rejected or approved): tinted hero, 3-tab body
//! (`Review`, `Submitted listing`, `History`), 4-step review progress tracker, and conversational reviewer feedback
//! with collapsible earlier revision rounds.
use std::collections::BTreeMap;

use cam_core::api::developer::{
    declaration::{bool_of, list_of, text_of, values_to_form},
    types::{DeclarationKind, EditorSource, SubmissionDetail, SubmissionMessage, SubmissionStatus},
};
use cam_ui::{
    components::{Button, ButtonSize, ButtonVariant, ScrollArea},
    icons,
    theme::{Tokens, TokensExt, Tw, TwText, alpha, radius, tw},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px,
};

use super::{
    bits::{MetaCell, declaration_card, dot_pill, loading_block, mono_pill, surface_card},
    dialogs::{WITHDRAW_SUBMISSION, Withdrawal},
    edit_panel::{AddonEditPanel, EditPanelEvent, EditPanelProps},
    fmt,
    host::Host,
    owned::{OwnedSubmission, OwnedSubmissionStatus},
    queries::DevQueries,
    review_tracker::{feedback_bubble, review_stepper},
};
use crate::ui::addon_icon::addon_initials;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubmissionTab {
    Review,
    Listing,
    History,
}

impl SubmissionTab {
    const ALL: [Self; 3] = [Self::Review, Self::Listing, Self::History];

    const fn id(self) -> &'static str {
        match self {
            Self::Review => "sub-tab-review",
            Self::Listing => "sub-tab-listing",
            Self::History => "sub-tab-history",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Review => "Review",
            Self::Listing => "Submitted listing",
            Self::History => "History",
        }
    }
}

pub struct SubmissionDetails {
    submission: OwnedSubmission,
    host: Host,
    queries: Entity<DevQueries>,
    tab: SubmissionTab,
    editing: bool,
    show_earlier_comments: bool,
    withdrawal: Entity<Withdrawal>,
    edit_panel: Option<Entity<AddonEditPanel>>,
    scroll: ScrollHandle,
}

impl SubmissionDetails {
    pub fn new(submission: OwnedSubmission, host: Host, cx: &mut Context<Self>) -> Self {
        let queries = host.queries.clone();
        let id = submission.id;
        queries.update(cx, |q, cx| {
            q.ensure_values(&EditorSource::Submission { id }, cx);
            q.ensure_submission(id, cx);
        });
        cx.observe(&queries, |_, _, cx| cx.notify()).detach();
        let withdrawal = cx.new(|_| Withdrawal::new(&WITHDRAW_SUBMISSION, host.clone()));
        cx.observe(&withdrawal, |_, _, cx| cx.notify()).detach();
        Self {
            submission,
            host,
            queries,
            tab: SubmissionTab::Review,
            editing: false,
            show_earlier_comments: false,
            withdrawal,
            edit_panel: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_props(&mut self, submission: OwnedSubmission) {
        self.submission = submission;
    }

    fn select_tab(&mut self, tab: SubmissionTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.editing = false;
        self.edit_panel = None;
        cx.notify();
    }

    fn start_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = true;
        self.edit_panel = None;
        cx.notify();
    }
}

impl Render for SubmissionDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let id = self.submission.id;
        let (loaded, detail_view) = {
            let q = self.queries.read(cx);
            (q.values(Some(&EditorSource::Submission { id }), cx), q.submission(id, cx))
        };
        if loaded.loading || detail_view.loading {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(loading_block("Loading declaration...", cx))
                .into_any_element();
        }
        if let Some(error) = loaded.error.clone().or(detail_view.error.clone()) {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .text_sm_tw()
                .text_color(t.destructive)
                .child(error)
                .into_any_element();
        }

        let form = loaded.values.as_ref().map(values_to_form).unwrap_or_default();
        let detail = detail_view.submission;
        let status = detail.as_ref().map(|d| d.status).unwrap_or(match self.submission.status {
            OwnedSubmissionStatus::Open => SubmissionStatus::Open,
            OwnedSubmissionStatus::Rejected => SubmissionStatus::Rejected,
        });
        let kind = detail.as_ref().map(|d| d.kind).unwrap_or(self.submission.kind);
        let created_at = detail.as_ref().and_then(|d| d.created_at).or(self.submission.created_at);
        let messages: &[SubmissionMessage] = detail.as_ref().map_or(&[], |d| d.messages.as_slice());
        let round = detail.as_ref().map(|d| d.revision).unwrap_or(1).max(1);
        let (busy, closed) = {
            let w = self.withdrawal.read(cx);
            (w.busy(), w.closed())
        };
        let open = status == SubmissionStatus::Open;
        let rejected = status == SubmissionStatus::Rejected;
        let editable = open && !closed;
        let can_revise = editable || (rejected && !closed);
        let repo = text_of(&form.values, "repo");
        let branch = text_of(&form.values, "branch");
        let author = text_of(&form.values, "author");
        let title = {
            let alias = text_of(&form.values, "alias");
            if alias.is_empty() { text_of(&form.values, "name") } else { alias }
        };

        let mut by_round: BTreeMap<i64, Vec<&SubmissionMessage>> = BTreeMap::new();
        for m in messages {
            by_round.entry(m.revision.max(1)).or_default().push(m);
        }

        let view = SubmissionView {
            id,
            detail: detail.as_ref(),
            form: &form,
            kind,
            status,
            round,
            by_round: &by_round,
            title: &title,
            author: &author,
            repo: &repo,
            branch: &branch,
            message_count: messages.len(),
            editable,
            can_revise,
            busy,
            closed,
        };

        let hero = self.render_hero(&view, &t, cx);

        let body: AnyElement = if self.editing {
            if self.edit_panel.is_none() {
                let props = EditPanelProps {
                    initial: form.clone(),
                    initial_submission_id: Some(id),
                    name_locked: kind == DeclarationKind::Update,
                    require_changes: false,
                    intro_title: if rejected { "Resubmit for review" } else { "Update submission" },
                    intro_note:
                        "Leaving this form discards unsent edits. Nothing goes live until this submission is approved.",
                    submit_label: if rejected { "Resubmit for review" } else { "Update submission" },
                    scroll: Some(self.scroll.clone()),
                };
                let panel = cx.new(|cx| AddonEditPanel::new(props, window, cx));
                cx.subscribe(&panel, |this, _, event: &EditPanelEvent, cx| match event {
                    EditPanelEvent::Cancel => {
                        this.editing = false;
                        this.edit_panel = None;
                        cx.notify();
                    }
                    EditPanelEvent::Submitted => {
                        this.editing = false;
                        this.edit_panel = None;
                        cx.notify();
                        this.host.refresh(cx).detach();
                    }
                })
                .detach();
                self.edit_panel = Some(panel);
            }
            self.edit_panel.clone().unwrap().into_any_element()
        } else {
            match self.tab {
                SubmissionTab::Review => self.render_review_tab(&view, &t, cx),
                SubmissionTab::Listing => render_submitted_declaration(&form, kind, created_at.as_ref(), &t),
                SubmissionTab::History => render_revision_history(id, &by_round, &t),
            }
        };

        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(
                ScrollArea::new(("submission-scroll", id as usize))
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .content_style(|d| d.px(px(22.0)).pt(px(16.0)).pb(px(22.0)).flex().flex_col().gap(px(14.0)))
                    .child(body),
            )
            .into_any_element()
    }
}

struct SubmissionView<'a> {
    id: i64,
    detail: Option<&'a SubmissionDetail>,
    form: &'a cam_core::api::developer::declaration::PublishFormState,
    kind: DeclarationKind,
    status: SubmissionStatus,
    round: i64,
    by_round: &'a BTreeMap<i64, Vec<&'a SubmissionMessage>>,
    title: &'a str,
    author: &'a str,
    repo: &'a str,
    branch: &'a str,
    message_count: usize,
    editable: bool,
    can_revise: bool,
    busy: bool,
    closed: bool,
}

impl SubmissionDetails {
    fn render_hero(&self, view: &SubmissionView<'_>, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let SubmissionView { title, author, kind, status, closed, repo, branch, can_revise, message_count, .. } =
            *view;
        let (accent, status_pill) = if closed {
            (
                t.muted_foreground,
                dot_pill("No longer open", t.muted_foreground, t.muted_foreground, alpha(t.muted, 0.5), t.border),
            )
        } else {
            match status {
                SubmissionStatus::Rejected => (
                    t.destructive,
                    dot_pill(
                        "Changes requested",
                        t.destructive,
                        t.destructive,
                        alpha(t.destructive, 0.12),
                        alpha(t.destructive, 0.3),
                    ),
                ),
                SubmissionStatus::Open => (
                    tw(Tw::Amber, 400),
                    dot_pill(
                        "In review",
                        tw(Tw::Amber, 400),
                        tw(Tw::Amber, 300),
                        alpha(tw(Tw::Amber, 500), 0.12),
                        alpha(tw(Tw::Amber, 500), 0.3),
                    ),
                ),
                SubmissionStatus::Approved => (
                    tw(Tw::Emerald, 400),
                    dot_pill(
                        "Approved",
                        tw(Tw::Emerald, 400),
                        tw(Tw::Emerald, 300),
                        alpha(tw(Tw::Emerald, 500), 0.12),
                        alpha(tw(Tw::Emerald, 500), 0.3),
                    ),
                ),
            }
        };

        let initials = addon_initials(title).to_uppercase();
        let avatar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(44.0))
            .rounded(radius::XL)
            .border_1()
            .border_dashed()
            .border_color(alpha(accent, 0.45))
            .bg(alpha(accent, 0.08))
            .text_base_tw()
            .font_weight(FontWeight::BOLD)
            .text_color(accent)
            .child(initials);

        let kind_label = match kind {
            DeclarationKind::New => "New addon",
            DeclarationKind::Update => "Listing update",
        };
        let repo_slug = repo.rsplit('/').next().unwrap_or(repo).to_string();
        let repo_url = (!repo.is_empty()).then(|| format!("https://github.com/{repo}"));

        let mut sub_line = div()
            .h(px(20.0))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .overflow_hidden()
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .child(div().flex_none().child(kind_label));
        if !author.is_empty() {
            sub_line = sub_line
                .child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("·"))
                .child(div().flex_none().child("by"))
                .child(
                    div()
                        .min_w_0()
                        .flex_shrink(1.0)
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(alpha(t.foreground, 0.9))
                        .child(author.to_string()),
                );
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
                    .id("sub-hero-repo")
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
        if !branch.is_empty() {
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
                    .max_w(px(160.0))
                    .overflow_hidden()
                    .child(
                        Icon::new(icons::GIT_BRANCH)
                            .size(px(11.0))
                            .flex_none()
                            .text_color(alpha(t.muted_foreground, 0.75)),
                    )
                    .child(div().min_w_0().truncate().child(branch.to_string())),
            );
        }

        let cta_label = if self.editing {
            "Close editor"
        } else if status == SubmissionStatus::Rejected {
            "Revise"
        } else {
            "Edit"
        };

        let actions = div().flex().flex_none().items_center().when(can_revise, |d| {
            d.child(
                Button::new("submission-revise")
                    .size(ButtonSize::Sm)
                    .label(cta_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.editing {
                            this.editing = false;
                            this.edit_panel = None;
                            cx.notify();
                        } else {
                            this.start_edit(cx);
                        }
                    })),
            )
        });

        let tab_bar = div().mt(px(10.0)).flex().items_center().gap(px(20.0)).children(
            SubmissionTab::ALL.into_iter().map(|tab| {
                let active = self.tab == tab && !self.editing;
                let border_color = if active { t.primary } else { gpui_kit::transparent_black() };
                let label_color = if active { t.foreground } else { t.muted_foreground };
                let fg = t.foreground;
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
                    .on_click(cx.listener(move |this, _, _, cx| this.select_tab(tab, cx)))
                    .child(tab.label())
                    .when(tab == SubmissionTab::History && message_count > 0, |d| {
                        d.child(
                            div()
                                .rounded_full()
                                .bg(t.muted)
                                .px(px(6.0))
                                .py(px(1.0))
                                .font_mono_tw()
                                .text_px_tw(10.0)
                                .text_color(t.muted_foreground)
                                .child(message_count.to_string()),
                        )
                    })
                    .test_support()
            }),
        );

        div()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(t.border)
            .bg(linear_gradient(
                180.0,
                linear_color_stop(alpha(accent, 0.09), 0.0),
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
                            .child(avatar)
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
                                                    .child(title.to_string()),
                                            )
                                            .child(status_pill),
                                    )
                                    .child(sub_line),
                            ),
                    )
                    .child(actions),
            )
            .child(meta_strip)
            .child(tab_bar)
    }

    fn render_review_tab(&self, view: &SubmissionView<'_>, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let SubmissionView {
            id,
            detail,
            kind,
            status,
            round,
            by_round,
            form,
            repo,
            editable,
            can_revise,
            busy,
            ..
        } = *view;
        let is_update = kind == DeclarationKind::Update;
        let progress_caption = match status {
            SubmissionStatus::Approved => "Approved and live in the catalog.",
            SubmissionStatus::Open if is_update => "Published listing remains live until approval.",
            SubmissionStatus::Open => "Not public yet · waiting for a moderator.",
            SubmissionStatus::Rejected if is_update => "None of these changes went live.",
            SubmissionStatus::Rejected => "Not public yet · hidden from catalog.",
        };
        let progress_accent = match status {
            SubmissionStatus::Rejected => Some(t.destructive),
            SubmissionStatus::Open => Some(tw(Tw::Amber, 400)),
            SubmissionStatus::Approved => Some(tw(Tw::Emerald, 400)),
        };

        let progress_card = surface_card(t)
            .when_some(progress_accent, |d, accent| d.border_color(alpha(accent, 0.28)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Review progress"))
                    .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(progress_caption)),
            )
            .child(review_stepper(detail, status, is_update, t));

        // Feedback card: latest revision comments prominently, earlier rounds collapsible.
        let latest_msgs: Vec<&SubmissionMessage> = by_round.get(&round).cloned().unwrap_or_default();
        let earlier_msgs: Vec<(i64, &SubmissionMessage)> = by_round
            .iter()
            .rev()
            .filter(|(r, _)| **r != round)
            .flat_map(|(r, list)| list.iter().map(move |m| (*r, *m)))
            .collect();

        let withdrawal = self.withdrawal.clone();
        let repo_url = (!repo.is_empty()).then(|| format!("https://github.com/{repo}"));

        let feedback_card = surface_card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Reviewer feedback"))
                    .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(format!("Revision {round}"))),
            )
            .child(if !latest_msgs.is_empty() {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .children(latest_msgs.iter().map(|m| feedback_bubble(m, None, false, t)))
                    .into_any_element()
            } else {
                let empty_msg = match status {
                    SubmissionStatus::Open => "Awaiting review, reviewers will leave feedback here.",
                    SubmissionStatus::Rejected => "No reviewer comment was attached to this revision.",
                    SubmissionStatus::Approved => "Approved without additional review comments.",
                };
                div().text_sm_tw().text_color(t.muted_foreground).child(empty_msg).into_any_element()
            })
            .when(!earlier_msgs.is_empty(), |d| {
                let count = earlier_msgs.len();
                let expanded = self.show_earlier_comments;
                let toggle_label = format!(
                    "{count} earlier comment{}",
                    if count == 1 { "" } else { "s" }
                );
                let fg = t.foreground;
                d.child(
                    div()
                        .id("sub-earlier-toggle")
                        .ml(px(38.0))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .text_xs_tw()
                        .text_color(t.muted_foreground)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(fg))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_earlier_comments = !this.show_earlier_comments;
                            cx.notify();
                        }))
                        .child(Icon::new(if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }).size(px(13.0)))
                        .child(toggle_label),
                )
                .when(expanded, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .children(earlier_msgs.iter().map(|(rev, m)| feedback_bubble(m, Some(*rev), true, t))),
                    )
                })
            })
            .when(editable || can_revise, |d| {
                d.child(
                    div()
                        .mt(px(4.0))
                        .border_t_1()
                        .border_color(t.border)
                        .pt(px(10.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(if editable {
                            Button::new("submission-withdraw")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .text_color(t.destructive)
                                .label("Withdraw submission")
                                .disabled(busy)
                                .on_click(move |_, window, cx| Withdrawal::confirm(&withdrawal, id, window, cx))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(repo_url, |d, url| {
                                    d.child(
                                        Button::new("review-open-repo")
                                            .variant(ButtonVariant::Outline)
                                            .size(ButtonSize::Sm)
                                            .icon(icons::GITHUB)
                                            .label("Open repo")
                                            .on_click(move |_, _, cx| cx.open_url(&url)),
                                    )
                                })
                                .when(can_revise, |d| {
                                    d.child(
                                        Button::new("review-resubmit")
                                            .size(ButtonSize::Sm)
                                            .label(if status == SubmissionStatus::Rejected {
                                                "Revise & resubmit"
                                            } else {
                                                "Revise submission"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| this.start_edit(cx))),
                                    )
                                }),
                        ),
                )
            });

        let description = text_of(&form.values, "description");
        let tags = list_of(&form.values, "tags");
        let deps = list_of(&form.values, "dependencies");
        let primary = t.primary;
        let summary_card = surface_card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Submitted summary"))
                    .child(
                        div()
                            .id("sub-view-all-fields")
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_px_tw(11.5)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(primary)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(|this, _, _, cx| this.select_tab(SubmissionTab::Listing, cx)))
                            .child("All fields")
                            .child(Icon::new(icons::ARROW_RIGHT).size(px(12.0))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child("Description"))
                            .child(div().mt(px(3.0)).text_xs_tw().child(if description.is_empty() {
                                "No description provided.".to_string()
                            } else {
                                description
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child("Tags & dependencies"))
                            .child(
                                div()
                                    .mt(px(4.0))
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .children(tags.iter().map(|tag| super::bits::tag_pill(tag.clone(), false, t)))
                                    .children(deps.iter().map(|dep| super::bits::tag_pill(dep.clone(), true, t)))
                                    .when(tags.is_empty() && deps.is_empty(), |d| {
                                        d.child(div().text_xs_tw().text_color(t.muted_foreground).child("None"))
                                    }),
                            ),
                    ),
            );

        div().flex().flex_col().gap(px(12.0)).child(progress_card).child(feedback_card).child(summary_card).into_any_element()
    }
}

fn render_submitted_declaration(
    form: &cam_core::api::developer::declaration::PublishFormState,
    kind: DeclarationKind,
    created_at: Option<&chrono::DateTime<chrono::Utc>>,
    t: &Tokens,
) -> AnyElement {
    let repo = text_of(&form.values, "repo");
    let branch = text_of(&form.values, "branch");
    let kofi = text_of(&form.values, "kofi");
    let description = text_of(&form.values, "description");
    let tags = list_of(&form.values, "tags");
    let keywords = list_of(&form.values, "keywords");
    let deps = list_of(&form.values, "dependencies");
    let right_meta = created_at
        .map(|d| SharedString::from(format!("Submitted {}", fmt::local_date(d))))
        .or_else(|| Some(SharedString::from(if kind == DeclarationKind::New { "New addon" } else { "Listing update" })));

    let mut cells = vec![
        MetaCell::text("Name", text_of(&form.values, "name"), false, t),
        MetaCell::text("Author", text_of(&form.values, "author"), false, t),
    ];
    if !repo.is_empty() {
        cells.push(MetaCell::link("sub-decl-repo", "Repository", repo.clone(), format!("https://github.com/{repo}"), t));
    }
    cells.push(MetaCell {
        label: "Branch",
        content: if branch.is_empty() {
            div().text_xs_tw().text_color(t.muted_foreground).child("Not specified").into_any_element()
        } else {
            mono_pill(icons::GIT_BRANCH, branch, t).into_any_element()
        },
    });
    cells.push(MetaCell::pills("Tags", &tags, false, t));
    cells.push(MetaCell::pills("Keywords", &keywords, true, t));
    if !deps.is_empty() {
        cells.push(MetaCell::pills("Dependencies", &deps, false, t));
    }
    cells.push(MetaCell::text("Library", if bool_of(&form.values, "library") { "Yes" } else { "No" }, false, t));
    if !kofi.is_empty() {
        cells.push(MetaCell::link("sub-decl-kofi", "Ko-fi", kofi.clone(), format!("https://ko-fi.com/{kofi}"), t));
    }

    declaration_card("Submitted declaration", right_meta, &description, cells, t).into_any_element()
}

fn render_revision_history(
    id: i64,
    by_round: &BTreeMap<i64, Vec<&SubmissionMessage>>,
    t: &Tokens,
) -> AnyElement {
    if by_round.is_empty() {
        return surface_card(t)
            .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Revision history"))
            .child(div().text_sm_tw().text_color(t.muted_foreground).child("No review messages recorded yet."))
            .into_any_element();
    }
    let rounds: Vec<(i64, &Vec<&SubmissionMessage>)> = by_round.iter().rev().map(|(r, v)| (*r, v)).collect();
    surface_card(t)
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Revision history"))
                .child(div().font_mono_tw().text_px_tw(11.0).text_color(t.muted_foreground).child(format!("#{id}"))),
        )
        .children(rounds.into_iter().map(|(rev, msgs)| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_px_tw(11.0)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.muted_foreground)
                        .child(format!("Revision {rev}")),
                )
                .children(msgs.iter().map(|m| feedback_bubble(m, None, false, t)))
        }))
        .into_any_element()
}
