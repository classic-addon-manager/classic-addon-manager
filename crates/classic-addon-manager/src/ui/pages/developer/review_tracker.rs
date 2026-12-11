//! Visual review workflow components: the 4-step review progress stepper, field-level declaration diff comparing live
//! addon values against pending submission values, and conversational moderator feedback bubbles.
use cam_core::api::developer::types::{
    DeclarationValues, SCHEMA_FIELD_KEYS, SubmissionDetail, SubmissionMessage, SubmissionStatus, WireValue,
};
use cam_ui::{
    icons,
    theme::{Tokens, Tw, TwText, alpha, radius, tw},
};
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::FluentBuilder as _,
    px,
};

use super::{bits::short_date, fmt};

// ---------------------------------------------------------------------------------------------------------------------
// 4-step review progress stepper
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Done,
    Current,
    Failed,
    Upcoming,
}

struct StepSpec {
    title: &'static str,
    subtitle: String,
    state: StepState,
    number: &'static str,
    highlight_subtitle: bool,
}

/// 4-step horizontal review tracker built directly from `SubmissionDetail` (`status`, `created_at`, `approved_at`,
/// `rejected_at`). `is_update` adjusts the final step caption ("Replaces current" vs "Public in catalog").
pub fn review_stepper(detail: Option<&SubmissionDetail>, status: SubmissionStatus, is_update: bool, t: &Tokens) -> Div {
    let submitted_sub = detail.and_then(|d| d.created_at.as_ref()).map(short_date).unwrap_or_else(|| "Sent".into());
    let approved_sub = detail.and_then(|d| d.approved_at.as_ref()).map(short_date).unwrap_or_else(|| "—".into());
    let rejected_sub = detail.and_then(|d| d.rejected_at.as_ref()).map(short_date).unwrap_or_else(|| "Reviewed".into());
    let live_idle = if is_update { "Replaces current" } else { "Public in catalog" };

    let steps = match status {
        SubmissionStatus::Open => [
            StepSpec {
                title: "Submitted",
                subtitle: submitted_sub,
                state: StepState::Done,
                number: "1",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "In review",
                subtitle: "Waiting on reviewer".into(),
                state: StepState::Current,
                number: "2",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Approved",
                subtitle: "—".into(),
                state: StepState::Upcoming,
                number: "3",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Live",
                subtitle: live_idle.into(),
                state: StepState::Upcoming,
                number: "4",
                highlight_subtitle: false,
            },
        ],
        SubmissionStatus::Rejected => [
            StepSpec {
                title: "Submitted",
                subtitle: submitted_sub,
                state: StepState::Done,
                number: "1",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Changes req.",
                subtitle: rejected_sub,
                state: StepState::Failed,
                number: "2",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Resubmit",
                subtitle: "Your turn".into(),
                state: StepState::Upcoming,
                number: "3",
                highlight_subtitle: true,
            },
            StepSpec {
                title: "Live",
                subtitle: "—".into(),
                state: StepState::Upcoming,
                number: "4",
                highlight_subtitle: false,
            },
        ],
        SubmissionStatus::Approved => [
            StepSpec {
                title: "Submitted",
                subtitle: submitted_sub,
                state: StepState::Done,
                number: "1",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Reviewed",
                subtitle: "Passed".into(),
                state: StepState::Done,
                number: "2",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Approved",
                subtitle: approved_sub,
                state: StepState::Done,
                number: "3",
                highlight_subtitle: false,
            },
            StepSpec {
                title: "Live",
                subtitle: "In catalog".into(),
                state: StepState::Done,
                number: "4",
                highlight_subtitle: false,
            },
        ],
    };

    let mut row = div().flex().items_start().pt(px(4.0)).pb(px(2.0));
    for (i, step) in steps.into_iter().enumerate() {
        if i > 0 {
            let line_done = match status {
                SubmissionStatus::Approved => true,
                SubmissionStatus::Open | SubmissionStatus::Rejected => i == 1,
            };
            row = row.child(
                div()
                    .flex_1()
                    .h(px(2.0))
                    .mt(px(11.0))
                    .rounded_full()
                    .bg(if line_done { t.primary } else { alpha(t.muted_foreground, 0.28) }),
            );
        }
        row = row.child(step_node(step, t));
    }
    row
}

fn step_node(step: StepSpec, t: &Tokens) -> Div {
    let amber = tw(Tw::Amber, 400);
    let (circle_bg, circle_border, circle_fg, glyph): (gpui_kit::Hsla, gpui_kit::Hsla, gpui_kit::Hsla, AnyElement) =
        match step.state {
            StepState::Done => (
                t.primary,
                t.primary,
                t.primary_foreground,
                Icon::new(icons::CHECK_HEAVY).size(px(10.0)).into_any_element(),
            ),
            StepState::Current => (
                alpha(amber, 0.14),
                amber,
                amber,
                div().size(px(7.0)).rounded_full().bg(amber).into_any_element(),
            ),
            StepState::Failed => (
                alpha(t.destructive, 0.14),
                t.destructive,
                t.destructive,
                div().text_px_tw(11.0).font_weight(FontWeight::BOLD).child("!").into_any_element(),
            ),
            StepState::Upcoming => (
                alpha(t.background, 0.8),
                t.border,
                t.muted_foreground,
                div().text_px_tw(10.5).font_weight(FontWeight::SEMIBOLD).child(step.number).into_any_element(),
            ),
        };

    let title_color = if step.state == StepState::Upcoming { t.muted_foreground } else { t.foreground };
    let sub_color = if step.highlight_subtitle { t.primary } else { alpha(t.muted_foreground, 0.75) };

    div()
        .flex_none()
        .w(px(90.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded_full()
                .border_1()
                .border_color(circle_border)
                .bg(circle_bg)
                .text_color(circle_fg)
                .child(glyph),
        )
        .child(
            div()
                .text_center()
                .text_px_tw(11.5)
                .font_weight(if step.state == StepState::Upcoming { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD })
                .text_color(title_color)
                .child(step.title),
        )
        .child(div().text_center().text_px_tw(10.5).text_color(sub_color).child(step.subtitle))
}

// ---------------------------------------------------------------------------------------------------------------------
// Field-level declaration diff
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipDiff {
    Unchanged,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldDiffKind {
    Text { old: String, new: String },
    Chips(Vec<(String, ChipDiff)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDiff {
    pub label: &'static str,
    pub kind: FieldDiffKind,
}

fn field_label(key: &str) -> &'static str {
    match key {
        "name" => "Name",
        "alias" => "Alias",
        "description" => "Description",
        "author" => "Author",
        "repo" => "Repository",
        "branch" => "Branch",
        "tags" => "Tags",
        "keywords" => "Keywords",
        "dependencies" => "Dependencies",
        "library" => "Library",
        "kofi" => "Ko-fi",
        _ => "Field",
    }
}

/// Computes the changed fields between a published addon's current declaration values and a pending submission's
/// values, in canonical `SCHEMA_FIELD_KEYS` order.
pub fn compute_declaration_diff(live: &DeclarationValues, pending: &DeclarationValues) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    for key in SCHEMA_FIELD_KEYS {
        let old = live.get(key);
        let new = pending.get(key);
        if old == new {
            continue;
        }
        let label = field_label(key);
        match (old, new) {
            (Some(WireValue::List(a)), Some(WireValue::List(b))) => {
                if a == b {
                    continue;
                }
                let mut chips = Vec::new();
                for item in a {
                    if b.contains(item) {
                        chips.push((item.clone(), ChipDiff::Unchanged));
                    } else {
                        chips.push((item.clone(), ChipDiff::Removed));
                    }
                }
                for item in b {
                    if !a.contains(item) {
                        chips.push((item.clone(), ChipDiff::Added));
                    }
                }
                diffs.push(FieldDiff { label, kind: FieldDiffKind::Chips(chips) });
            }
            (Some(WireValue::List(a)), None) if !a.is_empty() => {
                let chips = a.iter().map(|s| (s.clone(), ChipDiff::Removed)).collect();
                diffs.push(FieldDiff { label, kind: FieldDiffKind::Chips(chips) });
            }
            (None, Some(WireValue::List(b))) if !b.is_empty() => {
                let chips = b.iter().map(|s| (s.clone(), ChipDiff::Added)).collect();
                diffs.push(FieldDiff { label, kind: FieldDiffKind::Chips(chips) });
            }
            _ => {
                let old_s = format_wire(old);
                let new_s = format_wire(new);
                if old_s != new_s {
                    diffs.push(FieldDiff { label, kind: FieldDiffKind::Text { old: old_s, new: new_s } });
                }
            }
        }
    }
    diffs
}

fn format_wire(value: Option<&WireValue>) -> String {
    match value {
        None => String::new(),
        Some(WireValue::Text(s)) => s.trim().to_string(),
        Some(WireValue::Bool(b)) => if *b { "Yes" } else { "No" }.to_string(),
        Some(WireValue::List(items)) => items.join(", "),
    }
}

/// Renders the inline field-level diff table. Returns `None` when there are no differences (e.g. icon-only edit or
/// values not loaded yet).
pub fn render_declaration_diff(diffs: &[FieldDiff], t: &Tokens) -> Option<Div> {
    if diffs.is_empty() {
        return None;
    }
    let emerald = tw(Tw::Emerald, 300);
    let emerald_bg = alpha(tw(Tw::Emerald, 500), 0.12);
    let emerald_bd = alpha(tw(Tw::Emerald, 500), 0.35);
    let del_fg = tw(Tw::Red, 300);
    let del_bg = alpha(t.destructive, 0.1);
    let del_bd = alpha(t.destructive, 0.32);

    Some(
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(radius::LG)
            .border_1()
            .border_color(t.border)
            .bg(alpha(t.background, 0.65))
            .children(diffs.iter().enumerate().map(|(i, diff)| {
                let value: AnyElement = match &diff.kind {
                    FieldDiffKind::Text { old, new } => div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .when(!old.is_empty(), |d| {
                            d.child(
                                div()
                                    .rounded(radius::DEFAULT)
                                    .bg(del_bg)
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .text_xs_tw()
                                    .line_through()
                                    .text_color(del_fg)
                                    .child(old.clone()),
                            )
                        })
                        .when(!new.is_empty(), |d| {
                            d.child(
                                div()
                                    .rounded(radius::DEFAULT)
                                    .bg(emerald_bg)
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .text_xs_tw()
                                    .text_color(emerald)
                                    .child(new.clone()),
                            )
                        })
                        .into_any_element(),
                    FieldDiffKind::Chips(chips) => div()
                        .flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .children(chips.iter().map(|(label, state)| {
                            let (fg, bg, bd, strike) = match state {
                                ChipDiff::Unchanged => (
                                    t.muted_foreground,
                                    alpha(t.foreground, 0.04),
                                    alpha(t.border, 0.9),
                                    false,
                                ),
                                ChipDiff::Added => (emerald, emerald_bg, emerald_bd, false),
                                ChipDiff::Removed => (del_fg, del_bg, del_bd, true),
                            };
                            div()
                                .rounded(radius::SM)
                                .border_1()
                                .border_color(bd)
                                .bg(bg)
                                .px(px(7.0))
                                .py(px(1.5))
                                .text_px_tw(11.0)
                                .text_color(fg)
                                .when(strike, |d| d.line_through())
                                .child(label.clone())
                        }))
                        .into_any_element(),
                };
                div()
                    .when(i > 0, |d| d.border_t_1().border_color(t.border))
                    .flex()
                    .items_stretch()
                    .child(
                        div()
                            .flex_none()
                            .w(px(96.0))
                            .border_r_1()
                            .border_color(t.border)
                            .bg(alpha(t.card, 0.5))
                            .px(px(10.0))
                            .py(px(8.0))
                            .text_xs_tw()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.muted_foreground)
                            .child(diff.label),
                    )
                    .child(div().flex_1().min_w_0().px(px(10.0)).py(px(7.0)).child(value))
            })),
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// Conversational reviewer feedback bubble
// ---------------------------------------------------------------------------------------------------------------------

/// Renders a moderator feedback message as a chat-style bubble with avatar, timestamp, and optional revision tag.
pub fn feedback_bubble(message: &SubmissionMessage, revision_tag: Option<i64>, dimmed: bool, t: &Tokens) -> Div {
    let time = message.created_at.as_ref().map(fmt::local_time);
    let violet_fg = tw(Tw::Violet, 300);
    let violet_bg = alpha(tw(Tw::Violet, 500), 0.16);
    let violet_bd = alpha(tw(Tw::Violet, 400), 0.3);

    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .when(dimmed, |d| d.opacity(0.75))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded_full()
                .border_1()
                .border_color(violet_bd)
                .bg(violet_bg)
                .text_xs_tw()
                .font_weight(FontWeight::BOLD)
                .text_color(violet_fg)
                .child("R"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .rounded(radius::LG)
                .rounded_tl(radius::DEFAULT)
                .border_1()
                .border_color(t.border)
                .bg(alpha(t.card, 0.75))
                .px(px(12.0))
                .py(px(10.0))
                .child(
                    div()
                        .mb(px(4.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .text_px_tw(11.0)
                        .text_color(t.muted_foreground)
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(t.foreground).child("Reviewer"))
                        .when_some(revision_tag, |d, rev| {
                            d.child("·").child(div().font_mono_tw().child(format!("Rev {rev}")))
                        })
                        .when_some(time, |d, ts| d.child("·").child(ts)),
                )
                .child(div().text_sm_tw().text_color(alpha(t.foreground, 0.92)).child(SharedString::from(message.body.clone()))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, WireValue)]) -> DeclarationValues {
        pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
    }

    #[test]
    fn diff_detects_text_list_and_bool_changes() {
        let live = vals(&[
            ("description", WireValue::Text("Old text".into())),
            ("tags", WireValue::List(vec!["Other".into(), "Utility".into()])),
            ("library", WireValue::Bool(false)),
            ("author", WireValue::Text("Aguru".into())),
        ]);
        let pending = vals(&[
            ("description", WireValue::Text("New text".into())),
            ("tags", WireValue::List(vec!["Utility".into(), "Library".into()])),
            ("library", WireValue::Bool(true)),
            ("author", WireValue::Text("Aguru".into())),
        ]);
        let diffs = compute_declaration_diff(&live, &pending);
        assert_eq!(diffs.len(), 3);
        assert_eq!(
            diffs[0],
            FieldDiff {
                label: "Description",
                kind: FieldDiffKind::Text { old: "Old text".into(), new: "New text".into() }
            }
        );
        assert_eq!(
            diffs[1],
            FieldDiff {
                label: "Tags",
                kind: FieldDiffKind::Chips(vec![
                    ("Other".into(), ChipDiff::Removed),
                    ("Utility".into(), ChipDiff::Unchanged),
                    ("Library".into(), ChipDiff::Added),
                ])
            }
        );
        assert_eq!(
            diffs[2],
            FieldDiff { label: "Library", kind: FieldDiffKind::Text { old: "No".into(), new: "Yes".into() } }
        );
    }

    #[test]
    fn diff_is_empty_when_values_match() {
        let v = vals(&[("alias", WireValue::Text("Example".into()))]);
        assert!(compute_declaration_diff(&v, &v).is_empty());
    }
}
