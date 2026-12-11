//! Shared UI building blocks for the developer workspace: status chips, editorial cards, metadata grids, tag pills,
//! underline tab bar, and loading states.
use cam_ui::{
    components::{Badge, BadgeVariant, spinner},
    icons,
    theme::{Tokens, TokensExt, Tw, TwText, alpha, radius, tw},
};
use chrono::{DateTime, Local, Utc};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use super::owned::ReviewHistoryTone;

/// One chip per review outcome: colour, icon and word always agree.
#[derive(IntoElement)]
pub struct StatusChip {
    tone: ReviewHistoryTone,
    label: SharedString,
}

impl StatusChip {
    pub fn new(tone: ReviewHistoryTone, label: impl Into<SharedString>) -> Self {
        Self { tone, label: label.into() }
    }
}

impl RenderOnce for StatusChip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.tokens();
        let (icon, fg, bg, border, dashed) = match self.tone {
            ReviewHistoryTone::Review => {
                (icons::CLOCK, tw(Tw::Amber, 300), alpha(tw(Tw::Amber, 500), 0.12), alpha(tw(Tw::Amber, 500), 0.35), false)
            }
            ReviewHistoryTone::Approved => (
                icons::CIRCLE_CHECK,
                tw(Tw::Emerald, 300),
                alpha(tw(Tw::Emerald, 500), 0.12),
                alpha(tw(Tw::Emerald, 500), 0.35),
                false,
            ),
            ReviewHistoryTone::Rejected => {
                (icons::CIRCLE_X, t.destructive, alpha(t.destructive, 0.1), alpha(t.destructive, 0.35), false)
            }
            ReviewHistoryTone::Unknown => (
                icons::CIRCLE_DASHED,
                t.muted_foreground,
                gpui_kit::transparent_black(),
                alpha(t.muted_foreground, 0.4),
                true,
            ),
        };
        Badge::new(self.label)
            .variant(BadgeVariant::Outline)
            .icon(icon)
            .rounded_full()
            .py(px(2.0))
            .text_color(fg)
            .bg(bg)
            .border_color(border)
            .when(dashed, |b| b.border_dashed())
    }
}

/// Compact pill with a status dot.
pub fn dot_pill(label: impl Into<SharedString>, dot: Hsla, fg: Hsla, bg: Hsla, border: Hsla) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(8.0))
        .py(px(2.5))
        .text_px_tw(11.0)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(div().size(px(6.0)).rounded_full().bg(dot))
        .child(label.into())
}

/// Compact text-only status pill (e.g. `Edits in review`, `Library`).
pub fn soft_pill(label: impl Into<SharedString>, fg: Hsla, bg: Hsla, border: Hsla) -> gpui_kit::Div {
    div()
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(8.0))
        .py(px(2.5))
        .text_px_tw(11.0)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(label.into())
}

/// Standard developer card container (`card/55`, 1px border, XL radius).
pub fn surface_card(t: &Tokens) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .rounded(radius::XL)
        .border_1()
        .border_color(alpha(t.border, 0.85))
        .bg(alpha(t.card, 0.55))
        .p(px(14.0))
}

/// Styled pill for tags, keywords, and dependencies.
pub fn tag_pill(label: impl Into<SharedString>, muted: bool, t: &Tokens) -> gpui_kit::Div {
    div()
        .rounded(radius::SM)
        .border_1()
        .border_color(alpha(t.border, 0.9))
        .bg(alpha(t.foreground, 0.05))
        .px(px(8.0))
        .py(px(2.0))
        .text_xs_tw()
        .text_color(if muted { t.muted_foreground } else { alpha(t.foreground, 0.9) })
        .child(label.into())
}

/// Monospace badge with a leading icon (used for branches and tags).
pub fn mono_pill(icon: icons::Lucide, label: impl Into<SharedString>, t: &Tokens) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .rounded(radius::SM)
        .border_1()
        .border_color(alpha(t.border, 0.9))
        .bg(alpha(t.foreground, 0.05))
        .px(px(8.0))
        .py(px(2.0))
        .font_mono_tw()
        .text_xs_tw()
        .text_color(t.foreground)
        .child(Icon::new(icon).size(px(11.0)).text_color(t.muted_foreground))
        .child(label.into())
}

/// Short local date such as `Dec 9`.
pub fn short_date(dt: &DateTime<Utc>) -> String {
    dt.with_timezone(&Local).format("%b %-d").to_string()
}

/// Metadata cell for the 2-column declaration card.
pub struct MetaCell {
    pub label: &'static str,
    pub content: AnyElement,
}

impl MetaCell {
    pub fn text(label: &'static str, value: impl Into<SharedString>, muted: bool, t: &Tokens) -> Self {
        Self {
            label,
            content: div()
                .text_xs_tw()
                .text_color(if muted { t.muted_foreground } else { t.foreground })
                .child(value.into())
                .into_any_element(),
        }
    }

    pub fn link(id: &'static str, label: &'static str, value: String, href: String, t: &Tokens) -> Self {
        let primary = t.primary;
        let muted = t.muted_foreground;
        Self {
            label,
            content: div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(5.0))
                .min_w_0()
                .cursor_pointer()
                .font_mono_tw()
                .text_xs_tw()
                .text_color(primary)
                .hover(|s| s.underline())
                .on_click(move |_, _, cx| cx.open_url(&href))
                .child(div().truncate().child(value))
                .child(Icon::new(icons::EXTERNAL_LINK).size(px(11.0)).flex_none().text_color(muted))
                .into_any_element(),
        }
    }

    pub fn pills(label: &'static str, items: &[String], muted: bool, t: &Tokens) -> Self {
        let content = if items.is_empty() {
            div().text_xs_tw().text_color(t.muted_foreground).child("None").into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(px(5.0))
                .children(items.iter().map(|it| tag_pill(it.clone(), muted, t)))
                .into_any_element()
        };
        Self { label, content }
    }
}

/// Unified declaration summary card: header + description + 2-column metadata grid.
pub fn declaration_card(
    title: impl Into<SharedString>,
    right_meta: Option<SharedString>,
    description: &str,
    cells: Vec<MetaCell>,
    t: &Tokens,
) -> gpui_kit::Div {
    let mut rows = div().flex().flex_col().gap(px(12.0)).border_t_1().border_color(t.border).pt(px(12.0));
    let mut iter = cells.into_iter();
    while let Some(left) = iter.next() {
        let right = iter.next();
        rows = rows.child(
            div()
                .flex()
                .gap(px(16.0))
                .child(meta_cell_el(left, t))
                .child(match right {
                    Some(r) => meta_cell_el(r, t),
                    None => div().flex_1().into_any_element(),
                }),
        );
    }

    surface_card(t)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .when_some(right_meta, |d, meta| {
                    d.child(div().text_xs_tw().text_color(t.muted_foreground).child(meta))
                }),
        )
        .child(
            div()
                .text_sm_tw()
                .text_color(if description.is_empty() { t.muted_foreground } else { alpha(t.foreground, 0.85) })
                .child(if description.is_empty() {
                    "No description provided.".to_string()
                } else {
                    description.to_string()
                }),
        )
        .child(rows)
}

fn meta_cell_el(cell: MetaCell, t: &Tokens) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(cell.label))
        .child(cell.content)
        .into_any_element()
}

/// Centered 32 px spinner at half opacity with a caption below it.
pub fn loading_block(caption: &str, cx: &App) -> gpui_kit::Div {
    let t = cx.tokens();
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_color(t.muted_foreground)
        .child(div().opacity(0.5).child(spinner().with_size(px(32.0))))
        .child(div().mt(px(12.0)).text_sm_tw().child(caption.to_string()))
}
