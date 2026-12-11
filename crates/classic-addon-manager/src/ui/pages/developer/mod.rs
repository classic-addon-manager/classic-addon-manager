//! Developer workspace: urgency-sorted master rail (`Needs action` then `Published`) with inline filter and portfolio
//! footer, an editorial detail pane for the selected entry, and the full-page editor for publishing a new addon,
//! editing a listing or revising a submission.
mod bits;
mod cta;
mod details;
mod dialogs;
mod editor;
mod fields;
mod fmt;
mod form;
mod host;
mod icon_picker;
mod owned;
mod queries;
mod review_status;
mod review_tracker;
mod sign_in_gate;
mod statistics;
mod submission_details;
mod toolbar;

use std::time::Duration;

use cam_ui::{
    components::{Button, Input, InputState, ScrollArea, on_input_change, text_input},
    icons,
    theme::{TokensExt, Tw, TwText, alpha, radius, tw},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, AnyView, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

use self::{
    bits::loading_block,
    details::AddonDetails,
    editor::{AddonEditor, EditorCrumb, EditorEvent, EditorTarget},
    host::Host,
    owned::{OwnedAddon, OwnedAddonsData, OwnedSubmission, OwnedSubmissionStatus, ReviewOutcome, latest_review},
    queries::DevQueries,
    submission_details::SubmissionDetails,
    toolbar::DeveloperToolbar,
};
use crate::{
    state,
    ui::{
        addon_icon::{AddonIcon, AddonIconSize, addon_icon_url, addon_initials},
        shell::titlebar,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    List,
    Form,
}

/// Breadcrumb trail after `</> Developer` in the title bar.
pub(crate) enum Breadcrumb {
    /// A top-level selection: `</> Developer / <label>`.
    Leaf(SharedString),
    /// A submission belonging to a published addon: `</> Developer / <- <parent> / Submission #<id>`.
    SubmissionOf { parent: Selection, parent_label: SharedString, leaf: SharedString },
}

/// The list entry the detail pane shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    /// A published addon, by name.
    Addon(String),
    Submission(i64),
}

impl Selection {
    fn element_id(&self) -> ElementId {
        let name = match self {
            Selection::Addon(name) => format!("addon:{name}"),
            Selection::Submission(id) => format!("submission:{id}"),
        };
        SharedString::from(name).into()
    }
}

/// The detail pane's view, with the entry it was built for.
enum Detail {
    Addon(String, Entity<AddonDetails>),
    Submission(i64, Entity<SubmissionDetails>),
}

impl Detail {
    fn shows(&self, selection: &Selection) -> bool {
        match (self, selection) {
            (Detail::Addon(name, _), Selection::Addon(selected)) => name == selected,
            (Detail::Submission(id, _), Selection::Submission(selected)) => id == selected,
            _ => false,
        }
    }

    fn view(&self) -> AnyView {
        match self {
            Detail::Addon(_, v) => v.clone().into(),
            Detail::Submission(_, v) => v.clone().into(),
        }
    }
}

pub struct DeveloperPage {
    view: View,
    selection: Option<Selection>,
    filter_input: Entity<InputState>,
    filter_query: String,
    /// Last observed Discord id (empty while signed out), used to react once per sign-in/sign-out transition.
    auth_id: String,
    queries: Entity<DevQueries>,
    toolbar: Entity<DeveloperToolbar>,
    editor: Option<Entity<AddonEditor>>,
    /// What the editor opens on its next render (building it needs a window).
    editor_target: Option<EditorTarget>,
    detail: Option<Detail>,
    slot_shown: bool,
}

const POLL_INTERVAL: Duration = Duration::from_secs(60);

impl DeveloperPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let queries = DevQueries::global(cx);
        let auth_id = state::user(cx).read(cx).user.discord_id.clone();
        queries.update(cx, |q, cx| {
            q.begin_session();
            if !auth_id.is_empty() {
                q.fetch_owned(cx);
            }
        });
        let filter_input = text_input(window, cx, "Filter addons...");
        on_input_change(&filter_input, window, cx, |this, text, _, cx| {
            this.filter_query = text.to_string();
            cx.notify();
        });
        let page = cx.entity();
        let toolbar = {
            let queries = queries.clone();
            cx.new(|cx| DeveloperToolbar::new(&page, queries, cx))
        };
        cx.observe(&queries, |this, _, cx| {
            this.sync_slot(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&state::user(cx), |this, _, cx| {
            this.on_auth_change(cx);
            cx.notify();
        })
        .detach();
        // Refetch the list every minute while it is shown.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.view == View::List && state::user(cx).read(cx).is_authenticated() {
                        this.queries.update(cx, |q, cx| q.fetch_owned(cx));
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            view: View::List,
            selection: None,
            filter_input,
            filter_query: String::new(),
            auth_id,
            queries,
            toolbar,
            editor: None,
            editor_target: None,
            detail: None,
            slot_shown: false,
        };
        this.sync_slot(cx);
        this
    }

    /// Reacts to sign-in, sign-out or account switches while the Developer page is open: drops stale forms/detail
    /// views immediately and triggers an owned-addons fetch when a session becomes active.
    fn on_auth_change(&mut self, cx: &mut Context<Self>) {
        let current_id = &state::user(cx).read(cx).user.discord_id;
        if current_id == &self.auth_id {
            self.sync_slot(cx);
            return;
        }
        self.auth_id = current_id.clone();
        self.view = View::List;
        self.selection = None;
        self.filter_query.clear();
        self.editor = None;
        self.editor_target = None;
        self.detail = None;
        if !self.auth_id.is_empty() {
            self.queries.update(cx, |q, cx| {
                q.begin_session();
                q.fetch_owned(cx);
            });
        }
        self.sync_slot(cx);
    }

    fn host(&self, cx: &Context<Self>) -> Host {
        Host { page: cx.entity().downgrade(), queries: self.queries.clone() }
    }

    /// The toolbar lives in the title bar while signed in and either the form is open or owned data is loaded.
    fn sync_slot(&mut self, cx: &mut Context<Self>) {
        let want = state::user(cx).read(cx).is_authenticated()
            && (self.view == View::Form || self.queries.read(cx).owned(cx).data.is_some());
        if want && !self.slot_shown {
            titlebar::set_slot(cx, self.toolbar.clone());
            self.slot_shown = true;
        } else if !want && self.slot_shown {
            titlebar::clear_slot(cx);
            self.slot_shown = false;
        }
    }

    pub(crate) fn is_form_open(&self) -> bool {
        self.view == View::Form
    }

    /// The title-bar breadcrumb of the open editor.
    pub(crate) fn editor_crumb(&self, cx: &gpui_kit::App) -> Option<EditorCrumb> {
        if let Some(editor) = &self.editor {
            return Some(editor.read(cx).crumb(cx));
        }
        let (parent, leaf): (Option<SharedString>, &str) = match self.editor_target.as_ref()? {
            EditorTarget::New => (None, "New addon"),
            EditorTarget::Addon { addon, .. } => (Some(addon.alias.clone().into()), "Edit listing"),
            EditorTarget::Submission(s) => (Some(s.name.clone().into()), "Edit submission"),
        };
        Some(EditorCrumb { parent, leaf: leaf.into(), busy: false })
    }

    /// Breadcrumb trail for the currently selected addon or submission.
    pub(crate) fn breadcrumb(&self, data: &OwnedAddonsData) -> Option<Breadcrumb> {
        let selected = self.resolved_selection(data)?;
        match selected {
            Selection::Addon(name) => {
                data.addons.iter().find(|a| a.name == name).map(|a| Breadcrumb::Leaf(a.alias.clone().into()))
            }
            Selection::Submission(id) => data.submissions.iter().find(|s| s.id == id).map(|s| {
                if let Some((parent, parent_label)) = back_to(data, s) {
                    Breadcrumb::SubmissionOf {
                        parent,
                        parent_label: parent_label.into(),
                        leaf: format!("Submission #{}", s.id).into(),
                    }
                } else {
                    Breadcrumb::Leaf(format!("{} · #{}", s.name, s.id).into())
                }
            }),
        }
    }

    fn resolved_selection(&self, data: &OwnedAddonsData) -> Option<Selection> {
        let standalone = data.standalone_submissions();
        let fallback = standalone
            .first()
            .map(|s| Selection::Submission(s.id))
            .or_else(|| data.addons.first().map(|a| Selection::Addon(a.name.clone())));
        self.selection
            .clone()
            .filter(|s| match s {
                Selection::Addon(name) => data.addons.iter().any(|a| &a.name == name),
                Selection::Submission(id) => data.submissions.iter().any(|sub| sub.id == *id),
            })
            .or(fallback)
    }

    pub(crate) fn request_close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |e, cx| e.request_close(window, cx));
        } else {
            self.close_form(false, cx);
        }
    }

    pub(crate) fn set_selection(&mut self, selection: Option<Selection>, cx: &mut Context<Self>) {
        self.selection = selection;
        cx.notify();
    }

    /// Opens the editor for a new addon.
    pub(crate) fn open_form(&mut self, cx: &mut Context<Self>) {
        self.open_editor(EditorTarget::New, cx);
    }

    /// Opens the full-page editor. It is built on the next render, which has a window.
    pub(crate) fn open_editor(&mut self, target: EditorTarget, cx: &mut Context<Self>) {
        self.view = View::Form;
        self.editor = None;
        self.editor_target = Some(target);
        self.sync_slot(cx);
        cx.notify();
    }

    fn ensure_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        let target = self.editor_target.take().unwrap_or(EditorTarget::New);
        let queries = self.queries.clone();
        let editor = cx.new(|cx| AddonEditor::new(target, queries, window, cx));
        cx.subscribe(&editor, |this, _, event: &EditorEvent, cx| match event {
            EditorEvent::Close { submitted } => this.close_form(*submitted, cx),
        })
        .detach();
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        self.editor = Some(editor);
    }

    /// Back to the workspace, on the entry that was selected. After a submit everything is fetched again (list,
    /// values, review), otherwise only the list.
    fn close_form(&mut self, submitted: bool, cx: &mut Context<Self>) {
        self.view = View::List;
        self.editor = None;
        self.editor_target = None;
        if submitted {
            DevQueries::retry(&self.queries, cx).detach();
        } else {
            self.queries.update(cx, |q, cx| q.fetch_owned(cx));
        }
        self.sync_slot(cx);
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        DevQueries::retry(&self.queries, cx).detach();
    }
}

impl Render for DeveloperPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        if !state::user(cx).read(cx).is_authenticated() {
            return sign_in_gate::render(cx);
        }
        if self.view == View::Form {
            self.ensure_form(window, cx);
            return div().size_full().min_h_0().children(self.editor.clone()).into_any_element();
        }
        let owned = self.queries.read(cx).owned(cx);
        let root = div().flex().flex_col().size_full().min_h_0();

        let Some(data) = owned.data else {
            return match owned.error {
                None => {
                    root.child(loading_block("Loading your addons...", cx).flex_1().py(px(64.0))).into_any_element()
                }
                Some(error) => root
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .py(px(64.0))
                            .text_color(t.muted_foreground)
                            .child(Icon::new(icons::TRIANGLE_ALERT).size(px(32.0)).text_color(t.destructive))
                            .child(div().mt(px(12.0)).text_sm_tw().child(error))
                            .child(
                                Button::new("dev-load-retry")
                                    .mt(px(16.0))
                                    .label("Retry")
                                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                            ),
                    )
                    .into_any_element(),
            };
        };

        if data.addons.is_empty() && data.submissions.is_empty() {
            return root
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .p(px(32.0))
                        .child(
                            div()
                                .mb(px(16.0))
                                .rounded_full()
                                .bg(alpha(t.primary, 0.1))
                                .p(px(16.0))
                                .child(Icon::new(icons::CODE_XML).size(px(32.0)).text_color(t.primary)),
                        )
                        .child(div().mb(px(8.0)).text_xl_tw().font_weight(FontWeight::SEMIBOLD).child("No addons yet"))
                        .child(
                            div()
                                .mb(px(24.0))
                                .max_w(px(384.0))
                                .text_center()
                                .text_sm_tw()
                                .text_color(t.muted_foreground)
                                .child("Publish an addon to list it here."),
                        )
                        .child(
                            Button::new("dev-empty-new")
                                .icon(icons::PLUS)
                                .label("New addon")
                                .on_click(cx.listener(|this, _, _, cx| this.open_form(cx))),
                        ),
                )
                .into_any_element();
        }

        root.child(self.workspace(&data, window, cx)).into_any_element()
    }
}

impl DeveloperPage {
    /// Master rail on the left (`Needs action` then `Published`), editorial detail canvas on the right.
    fn workspace(&mut self, data: &OwnedAddonsData, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let Some(selected) = self.resolved_selection(data) else { return div().into_any_element() };

        let addon_of = |selection: &Selection| match selection {
            Selection::Addon(name) => data.addons.iter().find(|a| &a.name == name),
            Selection::Submission(_) => None,
        };
        let submission_of = |selection: &Selection| match selection {
            Selection::Submission(id) => data.submissions.iter().find(|s| s.id == *id),
            Selection::Addon(_) => None,
        };

        let host = self.host(cx);
        let selected_addon = addon_of(&selected);
        let selected_submission = submission_of(&selected);

        // Build a new detail entity when the selection changes, otherwise hand the fresh data to the existing one.
        let detail_matches = self.detail.as_ref().is_some_and(|d| d.shows(&selected));
        if !detail_matches {
            self.detail = None;
            if let Some(addon) = selected_addon {
                let (addon, url, host) = (addon.clone(), data.webhook_install_url.clone(), host.clone());
                let name = addon.name.clone();
                let view = cx.new(|cx| AddonDetails::new(addon, url, host, cx));
                self.detail = Some(Detail::Addon(name, view));
            } else if let Some(submission) = selected_submission {
                let (submission, host) = (submission.clone(), host.clone());
                let id = submission.id;
                let view = cx.new(|cx| SubmissionDetails::new(submission, host, cx));
                self.detail = Some(Detail::Submission(id, view));
            }
        } else if let Some(detail) = &self.detail {
            match (detail, selected_addon, selected_submission) {
                (Detail::Addon(_, view), Some(addon), _) => {
                    let (addon, url) = (addon.clone(), data.webhook_install_url.clone());
                    view.update(cx, |v, cx| v.set_props(addon, url, cx));
                }
                (Detail::Submission(_, view), _, Some(submission)) => {
                    let submission = submission.clone();
                    view.update(cx, |v, _| v.set_props(submission));
                }
                _ => {}
            }
        }

        let needle = self.filter_query.trim().to_lowercase();
        let filtered_submissions: Vec<&OwnedSubmission> = data
            .standalone_submissions()
            .iter()
            .filter(|s| needle.is_empty() || s.name.to_lowercase().contains(&needle))
            .collect();
        let filtered_addons: Vec<&OwnedAddon> = data
            .addons
            .iter()
            .filter(|a| {
                needle.is_empty() || a.alias.to_lowercase().contains(&needle) || a.name.to_lowercase().contains(&needle)
            })
            .collect();

        let mut groups = div().flex().flex_col().gap(px(16.0)).px(px(10.0)).py(px(8.0));
        if !filtered_submissions.is_empty() {
            let has_rejected = filtered_submissions.iter().any(|s| s.status == OwnedSubmissionStatus::Rejected);
            groups = groups.child(group_section(
                "Needs action",
                filtered_submissions.len(),
                has_rejected,
                filtered_submissions.iter().map(|s| list_row_submission(s, &selected, cx)).collect(),
                cx,
            ));
        }
        if !filtered_addons.is_empty() {
            groups = groups.child(group_section(
                "Published",
                filtered_addons.len(),
                false,
                filtered_addons.iter().map(|a| list_row_addon(a, &selected, cx)).collect(),
                cx,
            ));
        }
        if filtered_submissions.is_empty() && filtered_addons.is_empty() {
            groups = groups.child(
                div()
                    .py(px(24.0))
                    .text_center()
                    .text_xs_tw()
                    .text_color(t.muted_foreground)
                    .child("No matching addons"),
            );
        }

        let total_downloads: i64 = data.addons.iter().map(|a| a.downloads).sum();
        let sync_label = match self.queries.read(cx).last_synced_at() {
            Some(at) => format!("Synced {}", fmt::local_clock(&at)),
            None => format!("{} published", data.addons.len()),
        };

        let rail = div()
            .flex_none()
            .flex()
            .flex_col()
            .w(px(224.0))
            .h_full()
            .min_h_0()
            .border_r_1()
            .border_color(t.border)
            .bg(alpha(t.card, 0.25))
            .child(div().flex_none().px(px(10.0)).pt(px(10.0)).pb(px(4.0)).child(
                Input::search(&self.filter_input).h(px(30.0)).pl(px(34.0)).pr(px(10.0)).text_xs_tw().cleanable(true),
            ))
            .child(ScrollArea::new("dev-list-scroll").flex_1().min_h_0().child(groups))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .border_t_1()
                    .border_color(t.border)
                    .px(px(12.0))
                    .py(px(9.0))
                    .text_px_tw(11.0)
                    .text_color(t.muted_foreground)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .min_w_0()
                            .truncate()
                            .child(Icon::new(icons::REFRESH_CW).size(px(11.0)).flex_none())
                            .child(sync_label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .font_mono_tw()
                            .text_color(alpha(t.foreground, 0.8))
                            .child(Icon::new(icons::DOWNLOAD).size(px(11.0)).text_color(t.muted_foreground))
                            .child(fmt::number(total_downloads)),
                    ),
            );

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(rail)
            .child(div().flex_1().min_w_0().min_h_0().h_full().children(self.detail.as_ref().map(|d| d.view())))
            .into_any_element()
    }
}

/// A submission reached from an addon's review history returns to that addon.
fn back_to(data: &OwnedAddonsData, submission: &OwnedSubmission) -> Option<(Selection, String)> {
    data.addons.iter().find(|a| a.name == submission.name).map(|a| (Selection::Addon(a.name.clone()), a.alias.clone()))
}

fn group_section(
    title: &'static str,
    count: usize,
    urgent: bool,
    rows: Vec<AnyElement>,
    cx: &Context<DeveloperPage>,
) -> impl IntoElement {
    let t = cx.tokens();
    let label_color = if urgent { alpha(t.destructive, 0.85) } else { alpha(t.muted_foreground, 0.75) };
    div()
        .child(
            div()
                .mb(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .px(px(6.0))
                .text_px_tw(10.5)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(label_color)
                .child(title.to_uppercase())
                .child(div().font_mono_tw().child(count.to_string())),
        )
        .child(div().flex().flex_col().gap(px(3.0)).children(rows))
}

fn avatar_with_dot(avatar: AnyElement, dot_color: Hsla, ring_color: Hsla) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .child(avatar)
        .child(
            div()
                .absolute()
                .right(px(-2.0))
                .bottom(px(-2.0))
                .size(px(9.0))
                .rounded_full()
                .border_2()
                .border_color(ring_color)
                .bg(dot_color),
        )
        .into_any_element()
}

fn micro_tag(label: &'static str, t: &cam_ui::theme::Tokens) -> gpui_kit::Div {
    div()
        .flex_none()
        .rounded(radius::DEFAULT)
        .bg(alpha(t.foreground, 0.08))
        .px(px(4.0))
        .py(px(2.0))
        .text_px_tw(9.5)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.muted_foreground)
        .child(label)
}

struct RailRow {
    selection: Selection,
    accent: Hsla,
    leading: AnyElement,
    title: String,
    badge: Option<&'static str>,
    subtitle: AnyElement,
    trailing: Option<AnyElement>,
}

fn list_row(row: RailRow, selected: &Selection, cx: &Context<DeveloperPage>) -> AnyElement {
    let RailRow { selection, accent, leading, title, badge, subtitle, trailing } = row;
    let t = cx.tokens();
    let is_selected = &selection == selected;
    div()
        .id(selection.element_id())
        .relative()
        .flex()
        .w_full()
        .items_center()
        .gap(px(10.0))
        .rounded(radius::LG)
        .border_1()
        .border_color(if is_selected { alpha(accent, 0.26) } else { gpui_kit::transparent_black() })
        .when(is_selected, |d| d.bg(alpha(accent, 0.1)))
        .px(px(8.0))
        .py(px(8.0))
        .cursor_pointer()
        .when(!is_selected, |d| d.hover(|s| s.bg(alpha(t.muted, 0.45))))
        .when(is_selected, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(-1.0))
                    .top(px(9.0))
                    .bottom(px(9.0))
                    .w(px(3.0))
                    .rounded_tr(px(3.0))
                    .rounded_br(px(3.0))
                    .bg(accent),
            )
        })
        .child(leading)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .min_w_0()
                        .child(div().truncate().text_sm_tw().font_weight(FontWeight::MEDIUM).child(title))
                        .when_some(badge, |d, b| d.child(micro_tag(b, &t))),
                )
                .child(
                    div()
                        .mt(px(2.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(subtitle)
                        .children(trailing),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.set_selection(Some(selection.clone()), cx)))
        .test_support()
        .into_any_element()
}

fn list_row_addon(addon: &OwnedAddon, selected: &Selection, cx: &Context<DeveloperPage>) -> AnyElement {
    let t = cx.tokens();
    let icon_url = addon_icon_url(addon.icon.as_deref(), Some(&addon.repo), addon.branch.as_deref(), true);
    let review = latest_review(&addon.review_history).map(|r| r.status);
    let dot_color = match (addon.public, review) {
        (_, Some(ReviewOutcome::Rejected)) => t.destructive,
        (_, Some(ReviewOutcome::InReview)) => tw(Tw::Amber, 400),
        (false, _) => t.primary,
        (true, _) => tw(Tw::Emerald, 400),
    };
    let leading = avatar_with_dot(
        AddonIcon::new(addon.alias.clone(), icon_url).size(AddonIconSize::Sm).into_any_element(),
        dot_color,
        t.background,
    );
    let subtitle = match (addon.public, review) {
        (_, Some(ReviewOutcome::InReview)) => div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .truncate()
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .child(fmt::number(addon.downloads))
            .child("·")
            .child(div().text_color(tw(Tw::Amber, 400)).child("in review"))
            .into_any_element(),
        (_, Some(ReviewOutcome::Rejected)) => {
            div().truncate().text_xs_tw().text_color(t.destructive).child("Changes requested").into_any_element()
        }
        (false, _) => div().truncate().text_xs_tw().text_color(t.primary).child("Not public yet").into_any_element(),
        (true, _) => div()
            .truncate()
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .child(format!("{} downloads", fmt::number(addon.downloads)))
            .into_any_element(),
    };
    let zap = Icon::new(icons::ZAP)
        .size(px(12.0))
        .flex_none()
        .text_color(if addon.webhook_enabled { t.primary } else { alpha(t.muted_foreground, 0.32) })
        .into_any_element();

    list_row(
        RailRow {
            selection: Selection::Addon(addon.name.clone()),
            accent: t.primary,
            leading,
            title: addon.alias.clone(),
            badge: addon.library.then_some("Lib"),
            subtitle,
            trailing: Some(zap),
        },
        selected,
        cx,
    )
}

fn list_row_submission(submission: &OwnedSubmission, selected: &Selection, cx: &Context<DeveloperPage>) -> AnyElement {
    let t = cx.tokens();
    let is_rejected = submission.status == OwnedSubmissionStatus::Rejected;
    let accent = if is_rejected { t.destructive } else { tw(Tw::Amber, 400) };
    let (text, color) =
        if is_rejected { ("Changes requested", t.destructive) } else { ("In review", tw(Tw::Amber, 400)) };
    let initials = addon_initials(&submission.name).to_uppercase();
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(36.0))
        .rounded(radius::LG)
        .border_1()
        .border_dashed()
        .border_color(alpha(accent, 0.45))
        .bg(alpha(accent, 0.08))
        .text_xs_tw()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .child(initials)
        .into_any_element();
    let leading = avatar_with_dot(tile, accent, t.background);
    let badge = match submission.kind {
        cam_core::api::developer::types::DeclarationKind::New => Some("New"),
        cam_core::api::developer::types::DeclarationKind::Update => Some("Update"),
    };
    let subtitle = div().truncate().text_xs_tw().text_color(color).child(text).into_any_element();

    list_row(
        RailRow {
            selection: Selection::Submission(submission.id),
            accent,
            leading,
            title: submission.name.clone(),
            badge,
            subtitle,
            trailing: None,
        },
        selected,
        cx,
    )
}
