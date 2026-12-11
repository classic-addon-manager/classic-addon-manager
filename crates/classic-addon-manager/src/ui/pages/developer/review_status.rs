//! Overview review surface for a published addon: a 1-line dismissible notice once approved, or a tinted 4-step review
//! tracker with inline field-level diff while listing edits are in review or rejected.
use std::rc::Rc;

use cam_core::api::developer::types::{EditorSource, SubmissionStatus};
use cam_ui::{
    components::{Button, ButtonSize, ButtonVariant},
    icons,
    theme::{TokensExt, Tw, TwText, alpha, radius, tw},
};
use gpui_kit::component::Icon;
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _,
    px,
};

use super::{
    Selection,
    bits::short_date,
    dialogs::{WITHDRAW_CHANGES, Withdrawal},
    host::Host,
    owned::{AddonReview, ReviewOutcome},
    review_tracker::{compute_declaration_diff, feedback_bubble, render_declaration_diff, review_stepper},
};
use crate::ui::format::time_ago;

pub type ActionCallback = Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

pub struct ReviewStatus {
    addon_uuid: String,
    review: AddonReview,
    host: Host,
    dismissed: bool,
    withdrawal: Entity<Withdrawal>,
    on_edit: ActionCallback,
    on_view_activity: ActionCallback,
}

impl ReviewStatus {
    pub fn new(
        addon_uuid: String,
        review: AddonReview,
        host: Host,
        on_edit: ActionCallback,
        on_view_activity: ActionCallback,
        cx: &mut Context<Self>,
    ) -> Self {
        let withdrawal = cx.new(|_| Withdrawal::new(&WITHDRAW_CHANGES, host.clone()));
        cx.observe(&withdrawal, |_, _, cx| cx.notify()).detach();
        cx.observe(&host.queries, |_, _, cx| cx.notify()).detach();
        let id = review.submission_id;
        host.queries.update(cx, |q, cx| {
            q.ensure_submission(id, cx);
            if matches!(review.status, ReviewOutcome::InReview | ReviewOutcome::Rejected) {
                q.ensure_values(&EditorSource::Submission { id }, cx);
            }
        });
        Self { addon_uuid, review, host, dismissed: false, withdrawal, on_edit, on_view_activity }
    }

    /// An approved review that was dismissed renders nothing.
    pub fn hidden(&self) -> bool {
        self.dismissed && self.review.status == ReviewOutcome::Approved
    }
}

impl Render for ReviewStatus {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hidden() {
            return div().into_any_element();
        }
        let t = cx.tokens();
        let id = self.review.submission_id;
        let status = self.review.status;
        let detail = self.host.queries.read(cx).submission(id, cx).submission;

        // Approved reviews collapse into a compact 1-line notice.
        if status == ReviewOutcome::Approved {
            let emerald = tw(Tw::Emerald, 400);
            let ago = detail.as_ref().and_then(|d| d.approved_at.as_ref().or(d.created_at.as_ref())).map(time_ago);
            let on_activity = self.on_view_activity.clone();
            return div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .rounded(radius::LG)
                .border_1()
                .border_color(alpha(tw(Tw::Emerald, 500), 0.28))
                .bg(alpha(tw(Tw::Emerald, 500), 0.07))
                .pl(px(12.0))
                .pr(px(8.0))
                .py(px(7.0))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(8.0))
                        .text_xs_tw()
                        .child(Icon::new(icons::CHECK).size(px(14.0)).flex_none().text_color(emerald))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .child(div().font_weight(FontWeight::MEDIUM).child("Listing changes approved and live"))
                                .when_some(ago, |d, a| {
                                    d.child(div().text_color(t.muted_foreground).child(format!("· {a}")))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            Button::new("review-view-changes")
                                .size(ButtonSize::Sm)
                                .variant(ButtonVariant::Ghost)
                                .label("View changes")
                                .on_click(move |_, window, cx| on_activity(window, cx)),
                        )
                        .child(
                            div()
                                .id("review-dismiss")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(24.0))
                                .rounded(radius::SM)
                                .text_color(t.muted_foreground)
                                .cursor_pointer()
                                .hover(|s| s.bg(alpha(t.foreground, 0.08)).text_color(t.foreground))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismissed = true;
                                    cx.notify();
                                }))
                                .child(Icon::new(icons::X).size(px(13.0))),
                        ),
                )
                .into_any_element();
        }

        // Open or rejected update submission -> 4-step review tracker + inline field diff.
        let is_rejected = status == ReviewOutcome::Rejected;
        let accent = if is_rejected { t.destructive } else { tw(Tw::Amber, 400) };
        let sub_status = if is_rejected { SubmissionStatus::Rejected } else { SubmissionStatus::Open };
        let title = if is_rejected { "Listing edits rejected" } else { "Listing edits in review" };
        let revision = detail.as_ref().map(|d| d.revision.max(1)).unwrap_or(1);
        let submitted_meta = match detail.as_ref().and_then(|d| d.created_at.as_ref()) {
            Some(at) => format!("Revision {revision} · submitted {}", short_date(at)),
            None => format!("Revision {revision}"),
        };
        let footer_note = if is_rejected {
            "Your addon stays live. None of these changes went live."
        } else {
            "The current listing stays live until approval."
        };

        let (live_vals, pending_vals) = {
            let q = self.host.queries.read(cx);
            (
                q.values(Some(&EditorSource::Addon { uuid: self.addon_uuid.clone() }), cx).values,
                q.values(Some(&EditorSource::Submission { id }), cx).values,
            )
        };
        let diffs = match (&live_vals, &pending_vals) {
            (Some(live), Some(pending)) => compute_declaration_diff(live, pending),
            _ => Vec::new(),
        };
        let diff_el = render_declaration_diff(&diffs, &t);
        let latest_feedback = is_rejected
            .then(|| detail.as_ref().and_then(|d| d.messages.last()).map(|msg| feedback_bubble(msg, None, false, &t)))
            .flatten();

        let (busy, closed) = {
            let w = self.withdrawal.read(cx);
            (w.busy(), w.closed())
        };
        let withdrawal = self.withdrawal.clone();
        let host = self.host.clone();
        let on_edit = self.on_edit.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(radius::XL)
            .border_1()
            .border_color(alpha(accent, 0.3))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(alpha(accent, 0.065), 0.0),
                linear_color_stop(alpha(t.card, 0.55), 0.45),
            ))
            .p(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .text_xs_tw()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().size(px(7.0)).rounded_full().bg(accent))
                            .child(title),
                    )
                    .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(submitted_meta)),
            )
            .child(review_stepper(detail.as_ref(), sub_status, true, &t))
            .children(latest_feedback)
            .children(diff_el)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(footer_note))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(!is_rejected && !closed, |d| {
                                d.child(
                                    Button::new("review-withdraw")
                                        .variant(ButtonVariant::Ghost)
                                        .size(ButtonSize::Sm)
                                        .text_color(t.destructive)
                                        .label("Withdraw")
                                        .disabled(busy)
                                        .on_click(move |_, window, cx| {
                                            Withdrawal::confirm(&withdrawal, id, window, cx)
                                        }),
                                )
                            })
                            .child(
                                Button::new("review-inspect")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .label("Inspect")
                                    .on_click(move |_, _, cx| host.select(Selection::Submission(id), cx)),
                            )
                            .child(
                                Button::new("review-edit-changes")
                                    .variant(ButtonVariant::Outline)
                                    .size(ButtonSize::Sm)
                                    .label(if is_rejected { "Revise changes" } else { "Edit changes" })
                                    .on_click(move |_, window, cx| on_edit(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}
