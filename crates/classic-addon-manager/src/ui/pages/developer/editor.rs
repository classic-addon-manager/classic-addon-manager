//! Full-page editor for an addon declaration, shared by publishing a new addon, editing a published addon's listing
//! and revising a submission. It takes the whole workspace (the master rail and detail pane give way) and the title bar
//! shows `Developer / <- <addon> / Edit listing`.
//!
//! Layout: a header (icon, title, status pills, the locked name), the form on the left, a side panel on the right
//! (reviewer note, section list with per-section state, listing preview, and once validated what will be submitted),
//! and a footer with the form's state on the left and `Cancel` plus the validate-then-submit button on the right.
//!
//! The editor waits for the values it needs (the addon's live values, the submission being revised and its review
//! messages), then builds one [`DeclarationForm`]. Against a published addon, edited fields are marked relative to the
//! live values, against a submission, relative to the submitted values.
use cam_core::api::developer::{
    declaration::{PublishFormState, is_publish_form_dirty, list_of, text_of, values_to_form},
    types::{DeclarationKind, EditorSource, SubmissionMessage, WireValue},
};
use cam_ui::{
    components::{
        Button, ButtonVariant, ScrollArea,
        alert_dialog::{self, AlertSpec},
    },
    icons,
    theme::{Tokens, TokensExt, Tw, TwText, alpha, radius, tw},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{
    bits::{dot_pill, loading_block, soft_pill, tag_pill},
    cta::{CtaState, cta_button},
    dialogs,
    fields::AddonDeclarationFields,
    form::{Baseline, DeclarationForm, FormEvent, has_error, is_blank},
    owned::{AddonReview, OwnedAddon, OwnedSubmission, OwnedSubmissionStatus, ReviewOutcome},
    queries::DevQueries,
};
use crate::ui::{
    addon_icon::{AddonIcon, AddonIconSize, addon_icon_url},
    format::time_ago,
};

/// Width of the side panel.
const ASIDE_WIDTH: f32 = 248.0;

/// What the editor edits.
#[derive(Clone)]
pub enum EditorTarget {
    /// A new addon.
    New,
    /// A published addon's listing. `review`: its latest review; an in-review or rejected update is revised rather
    /// than a new one created.
    Addon { addon: Box<OwnedAddon>, review: Option<AddonReview> },
    /// A standalone submission, new or an update.
    Submission(OwnedSubmission),
}

impl EditorTarget {
    /// The submission whose values the editor opens with and revises.
    fn pending_id(&self) -> Option<i64> {
        match self {
            EditorTarget::New => None,
            EditorTarget::Addon { review, .. } => review
                .filter(|r| matches!(r.status, ReviewOutcome::InReview | ReviewOutcome::Rejected))
                .map(|r| r.submission_id),
            EditorTarget::Submission(s) => Some(s.id),
        }
    }

    fn rejected(&self) -> bool {
        match self {
            EditorTarget::New => false,
            EditorTarget::Addon { review, .. } => review.is_some_and(|r| r.status == ReviewOutcome::Rejected),
            EditorTarget::Submission(s) => s.status == OwnedSubmissionStatus::Rejected,
        }
    }

    fn submit_label(&self) -> &'static str {
        match self {
            EditorTarget::New => "Submit for review",
            EditorTarget::Addon { review, .. } => match review.map(|r| r.status) {
                Some(ReviewOutcome::InReview) => "Update submission",
                Some(ReviewOutcome::Rejected) => "Resubmit for review",
                _ => "Submit for review",
            },
            EditorTarget::Submission(_) if self.rejected() => "Resubmit for review",
            EditorTarget::Submission(_) => "Update submission",
        }
    }
}

/// The title-bar breadcrumb while the editor is open.
pub struct EditorCrumb {
    /// The addon or submission the editor came from, `None` for a new addon.
    pub parent: Option<SharedString>,
    pub leaf: SharedString,
    pub busy: bool,
}

pub enum EditorEvent {
    /// The editor closed: after a submit (`submitted`), or the user left it.
    Close { submitted: bool },
}

/// The form once its values have loaded.
struct Ready {
    form: Entity<DeclarationForm>,
    fields: Entity<AddonDeclarationFields>,
    /// Validating needs a change first (a published addon's listing, not a rejected submission resubmitted as is).
    require_changes: bool,
    /// The name can't change: an update of a published addon. It shows in the header instead of the form.
    name_locked: bool,
}

/// Values the editor opens with.
struct Opening {
    initial: PublishFormState,
    submission_id: Option<i64>,
    baseline: Option<Baseline>,
    kind: DeclarationKind,
}

enum Loading {
    Pending,
    Failed(String),
    Done(Opening),
}

pub struct AddonEditor {
    target: EditorTarget,
    queries: Entity<DevQueries>,
    ready: Option<Ready>,
    scroll: ScrollHandle,
    already_open_shown: bool,
}

impl EventEmitter<EditorEvent> for AddonEditor {}

impl AddonEditor {
    pub fn new(target: EditorTarget, queries: Entity<DevQueries>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pending = target.pending_id();
        queries.update(cx, |q, cx| {
            if let EditorTarget::Addon { addon, .. } = &target {
                q.ensure_values(&EditorSource::Addon { uuid: addon.uuid.clone() }, cx);
            }
            if let Some(id) = pending {
                q.ensure_values(&EditorSource::Submission { id }, cx);
                q.ensure_submission(id, cx);
            }
        });
        cx.observe(&queries, |_, _, cx| cx.notify()).detach();
        let mut this = Self { target, queries, ready: None, scroll: ScrollHandle::new(), already_open_shown: false };
        this.try_build(window, cx);
        this
    }

    fn loading(&self, cx: &App) -> Loading {
        let q = self.queries.read(cx);
        let pending = self.target.pending_id().map(|id| q.values(Some(&EditorSource::Submission { id }), cx));
        match &self.target {
            EditorTarget::New => Loading::Done(Opening {
                initial: PublishFormState::default(),
                submission_id: None,
                baseline: None,
                kind: DeclarationKind::New,
            }),
            EditorTarget::Addon { addon, .. } => {
                let live = q.values(Some(&EditorSource::Addon { uuid: addon.uuid.clone() }), cx);
                if live.loading || pending.as_ref().is_some_and(|p| p.loading) {
                    return Loading::Pending;
                }
                let Some(live_values) = live.values else {
                    return Loading::Failed(live.error.unwrap_or_else(|| "This listing could not be loaded.".into()));
                };
                let pending_values = match pending {
                    Some(p) => match p.values {
                        Some(values) => Some(values),
                        None => {
                            return Loading::Failed(
                                p.error.unwrap_or_else(|| "This submission could not be loaded.".into()),
                            );
                        }
                    },
                    None => None,
                };
                Loading::Done(Opening {
                    initial: values_to_form(pending_values.as_ref().unwrap_or(&live_values)),
                    submission_id: self.target.pending_id(),
                    baseline: Some(Baseline {
                        form: values_to_form(&live_values),
                        label: if addon.public { "Live" } else { "Approved" },
                    }),
                    kind: DeclarationKind::Update,
                })
            }
            EditorTarget::Submission(submission) => {
                let Some(view) = pending else { return Loading::Pending };
                if view.loading {
                    return Loading::Pending;
                }
                let Some(values) = view.values else {
                    return Loading::Failed(
                        view.error.unwrap_or_else(|| "This submission could not be loaded.".into()),
                    );
                };
                let form = values_to_form(&values);
                Loading::Done(Opening {
                    initial: form.clone(),
                    submission_id: Some(submission.id),
                    baseline: Some(Baseline { form, label: "Submitted" }),
                    kind: view.kind.unwrap_or(submission.kind),
                })
            }
        }
    }

    /// Builds the form once its values are there.
    fn try_build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready.is_some() {
            return;
        }
        let Loading::Done(opening) = self.loading(cx) else { return };
        let Opening { initial, submission_id, baseline, kind } = opening;
        let require_changes = matches!(self.target, EditorTarget::Addon { .. }) && !self.target.rejected();
        let name_locked = kind == DeclarationKind::Update;
        let locked = if name_locked { vec!["name".to_string()] } else { Vec::new() };
        let form = cx.new(|cx| DeclarationForm::new(initial, submission_id, baseline, cx));
        let fields = cx.new(|cx| AddonDeclarationFields::new(form.clone(), locked, window, cx));
        fields.update(cx, |f, _| f.set_scroll_handle(self.scroll.clone()));
        cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| {
            let Some(ready) = &mut this.ready else { return };
            match event {
                FormEvent::Submitted => cx.emit(EditorEvent::Close { submitted: true }),
                FormEvent::Resumed(kind) => {
                    ready.name_locked = *kind == DeclarationKind::Update;
                    let locked = if ready.name_locked { vec!["name".to_string()] } else { Vec::new() };
                    ready.fields.update(cx, |f, cx| f.set_locked_fields(locked, cx));
                }
                FormEvent::ScrollToError(key) => {
                    let key = *key;
                    ready.fields.update(cx, |f, cx| f.scroll_to_field(key, window, cx));
                }
            }
        })
        .detach();
        cx.observe_in(&form, window, |this, form, window, cx| {
            let open = form.read(cx).already_open_id.is_some();
            if open && !this.already_open_shown {
                this.already_open_shown = true;
                let (dismiss, resume) = (form.clone(), form.clone());
                dialogs::open_already_open(
                    window,
                    cx,
                    move |_, cx| dismiss.update(cx, |f, cx| f.dismiss_already_open(cx)),
                    move |_, cx| resume.update(cx, |f, cx| f.resume_already_open(cx)),
                );
            } else if !open {
                this.already_open_shown = false;
            }
            cx.notify();
        })
        .detach();
        self.ready = Some(Ready { form, fields, require_changes, name_locked });
        cx.notify();
    }

    pub(crate) fn is_busy(&self, cx: &App) -> bool {
        self.ready.as_ref().is_some_and(|r| r.form.read(cx).busy())
    }

    pub(crate) fn crumb(&self, cx: &App) -> EditorCrumb {
        let busy = self.is_busy(cx);
        let resumed = self.ready.as_ref().is_some_and(|r| r.form.read(cx).submission_id.is_some());
        let (parent, leaf): (Option<SharedString>, &str) = match &self.target {
            EditorTarget::New => (None, if resumed { "Update submission" } else { "New addon" }),
            EditorTarget::Addon { addon, .. } => (Some(addon.alias.clone().into()), "Edit listing"),
            EditorTarget::Submission(s) => (
                Some(s.name.clone().into()),
                if self.target.rejected() { "Revise submission" } else { "Edit submission" },
            ),
        };
        EditorCrumb { parent, leaf: leaf.into(), busy }
    }

    /// Leaves the editor, asking first when there are unsent changes.
    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ready) = &self.ready else {
            cx.emit(EditorEvent::Close { submitted: false });
            return;
        };
        let form = ready.form.read(cx);
        if form.busy() {
            return;
        }
        let dirty = match self.target {
            EditorTarget::New => is_publish_form_dirty(&form.form, &PublishFormState::default()),
            _ => form.dirty(),
        };
        if !dirty {
            cx.emit(EditorEvent::Close { submitted: false });
            return;
        }
        let spec = match self.target {
            EditorTarget::New => {
                AlertSpec::new("Discard this addon?", "Your declaration will be lost.").cancel_label("Stay")
            }
            _ => {
                AlertSpec::new("Discard your changes?", "Your unsent edits will be lost.").cancel_label("Keep editing")
            }
        };
        let this = cx.entity();
        alert_dialog::confirm(
            window,
            cx,
            spec.confirm_label("Discard")
                .destructive(true)
                .on_confirm(move |_, cx| this.update(cx, |_, cx| cx.emit(EditorEvent::Close { submitted: false }))),
        );
    }

    /// The latest review message of a rejected submission.
    fn reviewer_note(&self, cx: &App) -> Option<SubmissionMessage> {
        if !self.target.rejected() {
            return None;
        }
        let id = self.target.pending_id()?;
        let view = self.queries.read(cx).submission(id, cx);
        view.submission?.messages.into_iter().max_by_key(|m| (m.revision, m.created_at))
    }
}

impl Render for AddonEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        self.try_build(window, cx);
        let Some(ready) = &self.ready else {
            let body = match self.loading(cx) {
                Loading::Failed(error) => {
                    let (queries, target) = (self.queries.clone(), self.target.clone());
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(12.0))
                        .max_w(px(420.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(4.0))
                                .child(Icon::new(icons::CIRCLE_ALERT).size(px(20.0)).text_color(t.destructive))
                                .child(
                                    div()
                                        .text_sm_tw()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Couldn't open the editor"),
                                )
                                .child(div().text_xs_tw().text_color(t.muted_foreground).text_center().child(error)),
                        )
                        .child(Button::new("editor-retry").variant(ButtonVariant::Outline).label("Retry").on_click(
                            move |_, _, cx| {
                                queries.update(cx, |q, cx| {
                                    if let EditorTarget::Addon { addon, .. } = &target {
                                        q.refetch_values(&EditorSource::Addon { uuid: addon.uuid.clone() }, cx);
                                    }
                                    if let Some(id) = target.pending_id() {
                                        q.refetch_values(&EditorSource::Submission { id }, cx);
                                    }
                                })
                            },
                        ))
                        .into_any_element()
                }
                _ => loading_block("Loading declaration...", cx).into_any_element(),
            };
            return div().size_full().flex().items_center().justify_center().child(body).into_any_element();
        };
        let (form, fields, require_changes, name_locked) =
            (ready.form.clone(), ready.fields.clone(), ready.require_changes, ready.name_locked);
        let note = self.reviewer_note(cx);
        let header = self.header(&form, name_locked, &t, cx);
        let aside = self.aside(&form, &fields, note, name_locked, &t, cx);
        let footer = self.footer(&form, require_changes, &t, cx);

        let main = ScrollArea::new("editor-scroll").flex_1().min_w_0().min_h_0().track_scroll(&self.scroll).child(
            div().w_full().max_w(px(720.0)).mx_auto().pl(px(26.0)).pr(px(22.0)).pt(px(20.0)).pb(px(36.0)).child(fields),
        );
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex().flex_1().min_h_0().child(main).child(aside))
            .child(footer)
            .into_any_element()
    }
}

impl AddonEditor {
    fn header(&self, form: &Entity<DeclarationForm>, name_locked: bool, t: &Tokens, cx: &App) -> AnyElement {
        let f = form.read(cx);
        let alias = text_of(&f.form.values, "alias");
        let title = if !alias.trim().is_empty() {
            alias
        } else {
            match &self.target {
                EditorTarget::New => "New addon".to_owned(),
                EditorTarget::Addon { addon, .. } => addon.alias.clone(),
                EditorTarget::Submission(s) => s.name.clone(),
            }
        };
        let icon_url = f.form.icon_url.clone().or_else(|| match &self.target {
            EditorTarget::Addon { addon, .. } if f.form.icon_asset_id.is_none() => {
                addon_icon_url(addon.icon.as_deref(), Some(&addon.repo), addon.branch.as_deref(), true)
            }
            _ => None,
        });
        let icon = match (&self.target, icon_url) {
            (EditorTarget::New, None) => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .rounded(radius::LG)
                .border_1()
                .border_dashed()
                .border_color(alpha(t.muted_foreground, 0.4))
                .text_color(t.muted_foreground)
                .child(Icon::new(icons::IMAGE_PLUS).size(px(16.0)))
                .into_any_element(),
            (_, url) => AddonIcon::new(title.clone(), url).size(AddonIconSize::Md).into_any_element(),
        };

        let emerald = tw(Tw::Emerald, 400);
        let amber = tw(Tw::Amber, 400);
        let mut pills: Vec<gpui_kit::Div> = Vec::new();
        match &self.target {
            EditorTarget::New => pills.push(match f.submission_id {
                Some(_) => soft_pill("Open submission", amber, alpha(amber, 0.12), alpha(amber, 0.3)),
                None => soft_pill("Draft", t.muted_foreground, alpha(t.foreground, 0.06), t.border),
            }),
            EditorTarget::Addon { addon, review } => {
                pills.push(if addon.public {
                    dot_pill("Live", emerald, tw(Tw::Emerald, 300), alpha(emerald, 0.12), alpha(emerald, 0.28))
                } else {
                    dot_pill("Not public yet", t.primary, t.primary, alpha(t.primary, 0.12), alpha(t.primary, 0.3))
                });
                match review.map(|r| r.status) {
                    Some(ReviewOutcome::Rejected) => pills.push(soft_pill(
                        "Edits rejected",
                        t.destructive,
                        alpha(t.destructive, 0.12),
                        alpha(t.destructive, 0.3),
                    )),
                    Some(ReviewOutcome::InReview) => pills.push(soft_pill(
                        "Edits in review",
                        tw(Tw::Amber, 300),
                        alpha(amber, 0.12),
                        alpha(amber, 0.28),
                    )),
                    _ => {}
                }
            }
            EditorTarget::Submission(s) => pills.push(match s.status {
                OwnedSubmissionStatus::Rejected => {
                    soft_pill("Changes requested", t.destructive, alpha(t.destructive, 0.12), alpha(t.destructive, 0.3))
                }
                OwnedSubmissionStatus::Open => soft_pill("In review", amber, alpha(amber, 0.12), alpha(amber, 0.3)),
            }),
        }

        let locked_name = name_locked.then(|| text_of(&f.form.values, "name")).filter(|n| !n.is_empty());
        let note = match &self.target {
            EditorTarget::New if f.submission_id.is_some() => "Nothing goes live until this submission is approved.",
            EditorTarget::New => "Not submitted yet.",
            EditorTarget::Addon { addon, .. } if addon.public => "Your live listing stays unchanged until approved.",
            EditorTarget::Addon { .. } => "Changes apply once approved.",
            EditorTarget::Submission(_) => "Nothing goes live until this submission is approved.",
        };
        let sub = div()
            .mt(px(3.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .min_w_0()
            .overflow_hidden()
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .when_some(locked_name, |d, name| {
                d.child(
                    div().flex_none().font_mono_tw().text_px_tw(11.5).text_color(alpha(t.primary, 0.85)).child(name),
                )
                .child(div().flex_none().text_color(alpha(t.muted_foreground, 0.45)).child("·"))
            })
            .child(div().min_w_0().truncate().child(note));

        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.0))
            .border_b_1()
            .border_color(t.border)
            .bg(alpha(t.card, 0.3))
            .px(px(24.0))
            .py(px(14.0))
            .child(icon)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink(1.0)
                                    .truncate()
                                    .text_lg_tw()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .children(pills),
                    )
                    .child(sub),
            )
            .into_any_element()
    }

    fn aside(
        &self,
        form: &Entity<DeclarationForm>,
        fields: &Entity<AddonDeclarationFields>,
        note: Option<SubmissionMessage>,
        name_locked: bool,
        t: &Tokens,
        cx: &App,
    ) -> AnyElement {
        let f = form.read(cx);
        let validated = f.validated && f.publish_error.is_none();
        let is_new = matches!(self.target, EditorTarget::New);
        let mut content = div().flex().flex_col().gap(px(16.0)).px(px(14.0)).pt(px(16.0)).pb(px(20.0));

        if validated {
            let card = surface(t).border_color(alpha(tw(Tw::Emerald, 500), 0.45)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs_tw()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tw(Tw::Emerald, 400))
                    .child(Icon::new(icons::CIRCLE_CHECK).size(px(13.0)))
                    .child("Checks passed"),
            );
            let card = if is_new { card.child(preview_body(f, t)) } else { card.child(changes_list(f, t)) };
            content = content
                .child(aside_block(if is_new { "Ready to submit" } else { "Will be submitted" }, None, t).child(card));
        }

        if let Some(message) = note {
            let when = message.created_at.as_ref().map(time_ago);
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(alpha(t.destructive, 0.32))
                    .bg(alpha(t.destructive, 0.06))
                    .px(px(12.0))
                    .py(px(11.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs_tw()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.destructive)
                            .child(Icon::new(icons::CIRCLE_ALERT).size(px(13.0)))
                            .child("Changes requested"),
                    )
                    .child(
                        div()
                            .text_px_tw(12.0)
                            .line_height(px(17.0))
                            .text_color(alpha(t.foreground, 0.9))
                            .child(message.body),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_px_tw(11.0)
                            .text_color(t.muted_foreground)
                            .child(format!("Revision {}", message.revision.max(1)))
                            .children(when),
                    ),
            );
        }

        content = content.child(self.sections(f, fields, name_locked, t));
        if !(validated && is_new) {
            content =
                content.child(aside_block("Listing preview", None, t).child(surface(t).child(preview_body(f, t))));
        }

        div()
            .flex_none()
            .w(px(ASIDE_WIDTH))
            .h_full()
            .min_h_0()
            .border_l_1()
            .border_color(t.border)
            .bg(alpha(t.card, 0.25))
            .child(ScrollArea::new("editor-aside-scroll").size_full().child(content))
            .into_any_element()
    }

    /// The schema's sections with their state, each a link to its heading.
    fn sections(
        &self,
        f: &DeclarationForm,
        fields: &Entity<AddonDeclarationFields>,
        name_locked: bool,
        t: &Tokens,
    ) -> AnyElement {
        let Some(schema) = &f.schema else { return div().into_any_element() };
        let mut sections: Vec<(&str, Vec<&str>, bool)> = Vec::new();
        for field in &schema.fields {
            if field.immutable && field.key == "name" && name_locked {
                continue;
            }
            let key = field.key.as_str();
            match sections.iter_mut().find(|(name, ..)| *name == field.section) {
                Some((_, keys, required)) => {
                    keys.push(key);
                    *required |= field.required;
                }
                None => sections.push((field.section.as_str(), vec![key], field.required)),
            }
            if key == "alias"
                && let Some(section) = sections.iter_mut().find(|(name, ..)| *name == field.section)
            {
                section.1.push("icon");
            }
        }
        let changed = f.changed_keys();
        let total_edits = changed.len();
        let rows = sections.into_iter().enumerate().map(|(ix, (title, keys, has_required))| {
            let errors = keys.iter().filter(|k| has_error(&f.field_errors, k)).count();
            let edits = keys.iter().filter(|k| changed.contains(k)).count();
            let missing = keys
                .iter()
                .filter(|k| {
                    schema.fields.iter().any(|sf| sf.key == **k && sf.required) && is_blank(f.form.values.get(**k))
                })
                .count();
            let all_blank = keys.iter().all(|k| is_blank(f.form.values.get(*k)));
            let (state, meta) = if errors > 0 {
                (SectionState::Error, plural(errors, "issue"))
            } else if edits > 0 {
                (SectionState::Edited, plural(edits, "edit"))
            } else if missing > 0 {
                (SectionState::Todo, format!("{missing} left"))
            } else if !has_required && all_blank {
                (SectionState::Optional, "Optional".to_owned())
            } else {
                (SectionState::Done, String::new())
            };
            let (fields, title_owned) = (fields.clone(), title.to_owned());
            let hover = alpha(t.foreground, 0.05);
            div()
                .id(("editor-section", ix))
                .flex()
                .items_center()
                .gap(px(9.0))
                .h(px(32.0))
                .px(px(8.0))
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(move |_, window, cx| {
                    fields.update(cx, |f, cx| f.scroll_to_section(&title_owned, window, cx));
                })
                .child(state.mark(t))
                .child(div().flex_1().min_w_0().truncate().text_px_tw(12.5).child(title.to_owned()))
                .child(div().flex_none().text_px_tw(11.0).text_color(state.meta_color(t)).child(meta))
                .test_support()
        });
        let edits = (total_edits > 0).then(|| {
            div().text_px_tw(11.0).text_color(t.primary).child(plural(total_edits, "edit")).into_any_element()
        });
        aside_block("Sections", edits, t).child(div().flex().flex_col().gap(px(2.0)).children(rows)).into_any_element()
    }

    fn footer(
        &self,
        form: &Entity<DeclarationForm>,
        require_changes: bool,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let f = form.read(cx);
        let (busy, validated, validating, submitting, dirty) =
            (f.busy(), f.validated, f.validating, f.submitting, f.dirty());
        let emerald = tw(Tw::Emerald, 400);
        let error_keys = f.error_keys();
        let left: AnyElement = if !error_keys.is_empty() {
            let form = form.clone();
            status_line(t.destructive)
                .child(Icon::new(icons::CIRCLE_ALERT).size(px(14.0)).flex_none())
                .child(div().flex_none().child(format!(
                    "{} need{} attention",
                    plural(error_keys.len(), "field"),
                    if error_keys.len() == 1 { "s" } else { "" }
                )))
                .child(footer_link(
                    "editor-jump-error",
                    "Jump to first",
                    Some(icons::ARROW_DOWN),
                    alpha(t.destructive, 0.85),
                    move |_, cx| form.update(cx, |f, cx| f.reveal_first_error(cx)),
                ))
                .into_any_element()
        } else if let Some(copy) = f.fail_copy() {
            status_line(t.destructive)
                .child(Icon::new(icons::CIRCLE_ALERT).size(px(14.0)).flex_none())
                .child(div().min_w_0().truncate().child(copy))
                .into_any_element()
        } else if validated {
            status_line(emerald)
                .child(Icon::new(icons::CIRCLE_CHECK).size(px(14.0)).flex_none())
                .child(div().min_w_0().truncate().child("Checks passed."))
                .into_any_element()
        } else if let Some(base) = f.baseline() {
            let edits = f.changed_keys().len();
            // An update in review opens with its values: they count as edits but there is nothing new to submit yet.
            let since = if require_changes && !dirty && edits > 0 {
                "in review. Change a field to update them."
            } else {
                match base.label {
                    "Live" => "since the live version",
                    "Approved" => "since the approved version",
                    _ => "since your submission",
                }
            };
            let form = form.clone();
            status_line(t.muted_foreground)
                .when(edits > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.primary)
                            .child(plural(edits, "edit")),
                    )
                    .child(div().min_w_0().truncate().child(since))
                })
                .when(edits == 0, |d| d.child(div().min_w_0().truncate().child(format!("No edits {since}"))))
                .when(dirty && !busy, |d| {
                    d.child(footer_link(
                        "editor-discard",
                        "Discard changes",
                        Some(icons::UNDO_2),
                        t.muted_foreground,
                        move |_, cx| form.update(cx, |f, cx| f.reset(cx)),
                    ))
                })
                .into_any_element()
        } else {
            let (filled, total) = f.required_progress();
            let frac = if total == 0 { 1.0 } else { filled as f32 / total as f32 };
            status_line(t.muted_foreground)
                .child(
                    div()
                        .flex_none()
                        .w(px(88.0))
                        .h(px(5.0))
                        .rounded_full()
                        .bg(alpha(t.foreground, 0.1))
                        .child(div().h_full().w(px(88.0 * frac)).rounded_full().bg(t.primary)),
                )
                .child(div().flex_none().child(format!("{filled} of {total} required")))
                .into_any_element()
        };

        let cta_disabled = busy || (!validated && require_changes && !dirty);
        let submit_label: SharedString = match (&self.target, f.submission_id) {
            (EditorTarget::New, Some(_)) => "Update submission".into(),
            (target, _) => target.submit_label().into(),
        };
        let cta_form = form.clone();
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(58.0))
            .border_t_1()
            .border_color(t.border)
            .bg(alpha(t.background, 0.95))
            .px(px(24.0))
            .child(div().flex_1().min_w_0().child(left))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new("editor-cancel")
                            .variant(ButtonVariant::Ghost)
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.request_close(window, cx))),
                    )
                    .child(cta_button(
                        "editor-cta",
                        CtaState {
                            validated,
                            validating,
                            submitting,
                            disabled: cta_disabled,
                            submit_label,
                            width: None,
                        },
                        move |_, cx| cta_form.update(cx, |f, cx| f.primary_action(cx)),
                    )),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum SectionState {
    Done,
    Error,
    Edited,
    Todo,
    Optional,
}

impl SectionState {
    fn mark(self, t: &Tokens) -> AnyElement {
        let base = div().flex().flex_none().items_center().justify_center().size(px(16.0)).rounded_full();
        match self {
            SectionState::Done => base
                .bg(alpha(tw(Tw::Emerald, 500), 0.16))
                .text_color(tw(Tw::Emerald, 400))
                .child(Icon::new(icons::CHECK).size(px(10.0))),
            SectionState::Error => {
                base.bg(alpha(t.destructive, 0.16)).text_color(t.destructive).child(Icon::new(icons::X).size(px(10.0)))
            }
            SectionState::Edited => {
                base.bg(alpha(t.primary, 0.16)).child(div().size(px(6.0)).rounded_full().bg(t.primary))
            }
            SectionState::Todo => base.border_1().border_color(alpha(t.muted_foreground, 0.5)),
            SectionState::Optional => base.border_1().border_dashed().border_color(alpha(t.muted_foreground, 0.4)),
        }
        .into_any_element()
    }

    fn meta_color(self, t: &Tokens) -> gpui_kit::Hsla {
        match self {
            SectionState::Error => t.destructive,
            SectionState::Edited => t.primary,
            _ => t.muted_foreground,
        }
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

fn surface(t: &Tokens) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .rounded(radius::LG)
        .border_1()
        .border_color(t.border)
        .bg(alpha(t.card, 0.55))
        .p(px(12.0))
}

/// An aside block: an uppercase caption, with something on its right, over its content.
fn aside_block(caption: &'static str, trailing: Option<AnyElement>, t: &Tokens) -> gpui_kit::Div {
    div().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(2.0))
            .text_px_tw(10.5)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(alpha(t.muted_foreground, 0.8))
            .child(caption.to_uppercase())
            .children(trailing),
    )
}

/// How the listing will show in the catalog.
fn preview_body(f: &DeclarationForm, t: &Tokens) -> AnyElement {
    let values = &f.form.values;
    let alias = text_of(values, "alias");
    let title = if alias.trim().is_empty() { "Untitled addon".to_owned() } else { alias };
    let author = text_of(values, "author");
    let description = text_of(values, "description");
    let tags = list_of(values, "tags");
    let library = cam_core::api::developer::declaration::bool_of(values, "library");
    let repo = text_of(values, "repo");
    let branch = text_of(values, "branch");
    div()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(AddonIcon::new(title.clone(), f.form.icon_url.clone()).size(AddonIconSize::Sm))
                .child(
                    div()
                        .min_w_0()
                        .child(div().truncate().text_sm_tw().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().truncate().text_px_tw(11.0).text_color(t.muted_foreground).child(
                            if author.is_empty() { "No author yet".to_owned() } else { format!("by {author}") },
                        )),
                ),
        )
        .child(
            div()
                .text_px_tw(11.5)
                .line_height(px(16.0))
                .line_clamp(2)
                .text_ellipsis()
                .text_color(if description.is_empty() { t.muted_foreground } else { alpha(t.foreground, 0.75) })
                .child(if description.is_empty() { "No description yet.".to_owned() } else { description }),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .when(tags.is_empty(), |d| d.child(tag_pill("No tags yet", true, t)))
                .children(tags.into_iter().map(|tag| tag_pill(tag, false, t)))
                .when(library && !list_of(values, "tags").iter().any(|t| t == "Library"), |d| {
                    d.child(tag_pill("Lib", true, t))
                }),
        )
        .when(!repo.is_empty(), |d| {
            d.child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(t.border)
                    .truncate()
                    .font_mono_tw()
                    .text_px_tw(10.5)
                    .text_color(t.muted_foreground)
                    .child(if branch.is_empty() {
                        format!("github.com/{repo}")
                    } else {
                        format!("github.com/{repo} · {branch}")
                    }),
            )
        })
        .into_any_element()
}

/// Each changed field with its new value: text cut short, lists as `+added −removed`.
fn changes_list(f: &DeclarationForm, t: &Tokens) -> AnyElement {
    let Some(base) = f.baseline() else { return div().into_any_element() };
    let label_of = |key: &str| -> String {
        if key == "icon" {
            return "Icon".into();
        }
        f.schema
            .as_ref()
            .and_then(|s| s.fields.iter().find(|sf| sf.key == key))
            .map_or_else(|| key.to_owned(), |sf| sf.label.clone())
    };
    let changed = f.changed_keys();
    if changed.is_empty() {
        return div()
            .text_px_tw(11.5)
            .text_color(t.muted_foreground)
            .child("No edits. The submission is sent again as it is.")
            .into_any_element();
    }
    let emerald = tw(Tw::Emerald, 400);
    let rows = changed.into_iter().map(|key| {
        let value: AnyElement = match (key, f.form.values.get(key)) {
            ("icon", _) => {
                div().child(if f.form.icon_url.is_some() { "New icon" } else { "Icon removed" }).into_any_element()
            }
            (_, Some(WireValue::List(now))) => {
                let was = list_of(&base.form.values, key);
                let added =
                    now.iter().filter(|x| !was.contains(x)).map(|x| div().text_color(emerald).child(format!("+{x}")));
                let removed = was
                    .iter()
                    .filter(|x| !now.contains(x))
                    .map(|x| div().text_color(t.destructive).child(format!("−{x}")));
                div().flex().flex_wrap().gap_x(px(6.0)).children(added).children(removed).into_any_element()
            }
            (_, Some(WireValue::Bool(on))) => div().child(if *on { "On" } else { "Off" }).into_any_element(),
            (_, Some(WireValue::Text(text))) if !text.is_empty() => {
                div().line_clamp(2).child(text.replace('\n', " ")).into_any_element()
            }
            _ => div().text_color(t.muted_foreground).child("Cleared").into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .min_w_0()
            .child(
                div()
                    .text_px_tw(10.5)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.muted_foreground)
                    .child(label_of(key)),
            )
            .child(div().text_px_tw(11.5).line_height(px(16.0)).text_color(alpha(t.foreground, 0.85)).child(value))
    });
    div().flex().flex_col().gap(px(8.0)).children(rows).into_any_element()
}

fn status_line(color: gpui_kit::Hsla) -> gpui_kit::Div {
    div().flex().items_center().gap(px(8.0)).min_w_0().text_px_tw(12.5).text_color(color)
}

fn footer_link(
    id: &'static str,
    label: &'static str,
    icon: Option<icons::Lucide>,
    color: gpui_kit::Hsla,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .ml(px(4.0))
        .text_px_tw(12.0)
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(move |_, window, cx| on_click(window, cx))
        .children(icon.map(|i| Icon::new(i).size(px(12.0))))
        .child(label)
        .test_support()
}
