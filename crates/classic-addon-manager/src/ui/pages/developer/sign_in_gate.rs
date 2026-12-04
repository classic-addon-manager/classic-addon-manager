//! Signed-out view of the Developer page: a soft, abstract wireframe silhouette of the developer workspace
//! behind a centered Discord sign-in card. Uses only static geometry (no hardcoded labels or animations) so
//! it stays evergreen across UI changes and costs zero idle frames or heap allocations.
use cam_ui::{
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, box_shadow, radius, shadow_2xl},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement, Styled, div,
    linear_color_stop, linear_gradient, px, relative,
};

struct RowSpec {
    title_w: f32,
    sub_w: f32,
    selected: bool,
    accent_sub: bool,
}

const PREVIEW_SUBMISSIONS: &[RowSpec] = &[RowSpec { title_w: 88.0, sub_w: 52.0, selected: false, accent_sub: true }];

const PREVIEW_PUBLISHED: &[RowSpec] = &[
    RowSpec { title_w: 96.0, sub_w: 76.0, selected: true, accent_sub: false },
    RowSpec { title_w: 78.0, sub_w: 68.0, selected: false, accent_sub: false },
];

const PREVIEW_TABS: &[(f32, bool)] = &[(62.0, false), (68.0, true), (54.0, false)];

const PREVIEW_METRICS: &[(f32, f32)] = &[(58.0, 82.0), (66.0, 70.0), (52.0, 64.0)];

const PREVIEW_BAR_HEIGHTS: &[f32] = &[0.38, 0.52, 0.44, 0.68, 0.60, 0.74, 0.82, 0.66, 0.90, 0.78, 0.86, 0.95];

/// Renders the signed-out Developer workspace silhouette with a centered Discord sign-in card.
pub fn render(cx: &App) -> AnyElement {
    let t = cx.tokens();
    div()
        .id("dev-sign-in-gate")
        .relative()
        .flex()
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(workspace_preview(&t))
        .child(sign_in_overlay(&t))
        .test_support()
        .into_any_element()
}

/// Soft-edged pill bar that mimics blurred text/content without any literal copy.
fn blurred_bar(width: f32, height: f32, color: Hsla) -> impl IntoElement {
    div().w(px(width)).h(px(height)).rounded_full().bg(alpha(color, 0.32)).shadow(vec![box_shadow(
        alpha(color, 0.14),
        0.0,
        4.0,
        0.0,
    )])
}

/// Soft-edged rounded icon block.
fn blurred_tile(size: f32, r: gpui_kit::Pixels, color: Hsla) -> impl IntoElement {
    div().size(px(size)).flex_none().rounded(r).bg(alpha(color, 0.32)).shadow(vec![box_shadow(
        alpha(color, 0.14),
        0.0,
        6.0,
        0.0,
    )])
}

/// Abstract, out-of-focus silhouette of the Developer split-pane (list rail + detail/chart pane).
fn workspace_preview(t: &Tokens) -> impl IntoElement {
    div().flex().flex_1().size_full().min_w_0().min_h_0().opacity(0.42).child(preview_rail(t)).child(preview_detail(t))
}

fn preview_rail(t: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(220.0))
        .h_full()
        .gap(px(24.0))
        .border_r_1()
        .border_color(alpha(t.border, 0.7))
        .p(px(12.0))
        .child(preview_group(68.0, PREVIEW_SUBMISSIONS, t))
        .child(preview_group(58.0, PREVIEW_PUBLISHED, t))
}

fn preview_group(header_w: f32, rows: &'static [RowSpec], t: &Tokens) -> impl IntoElement {
    div()
        .child(
            div()
                .mb(px(10.0))
                .flex()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .child(blurred_bar(header_w, 7.0, t.muted_foreground))
                .child(blurred_bar(14.0, 7.0, t.muted_foreground)),
        )
        .child(div().flex().flex_col().gap(px(6.0)).children(rows.iter().map(|row| preview_row(row, t))))
}

fn preview_row(row: &RowSpec, t: &Tokens) -> impl IntoElement {
    let border = if row.selected { alpha(t.primary, 0.25) } else { gpui_kit::transparent_black() };
    let bg = if row.selected { alpha(t.primary, 0.09) } else { gpui_kit::transparent_black() };
    let tile_color = if row.selected { t.primary } else { t.muted_foreground };
    let sub_color = if row.accent_sub { t.primary } else { t.muted_foreground };
    div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(12.0))
        .rounded(radius::LG)
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(8.0))
        .py(px(12.0))
        .child(blurred_tile(28.0, radius::MD, tile_color))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .min_w_0()
                .child(blurred_bar(row.title_w, 9.0, t.foreground))
                .child(blurred_bar(row.sub_w, 7.0, sub_color)),
        )
}

fn preview_detail(t: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .flex_1()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.0))
                .border_b_1()
                .border_color(alpha(t.border, 0.7))
                .px(px(20.0))
                .pt(px(20.0))
                .pb(px(14.0))
                .child(
                    div().flex().items_center().gap(px(14.0)).child(blurred_tile(40.0, radius::LG, t.primary)).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(blurred_bar(136.0, 12.0, t.foreground))
                            .child(blurred_bar(88.0, 8.0, t.muted_foreground)),
                    ),
                )
                .child(div().flex().gap(px(8.0)).children(PREVIEW_TABS.iter().map(|&(w, active)| {
                    let color = if active { t.primary } else { t.muted_foreground };
                    div()
                        .rounded(radius::MD)
                        .px(px(10.0))
                        .py(px(7.0))
                        .bg(if active { alpha(t.primary, 0.14) } else { alpha(t.muted, 0.7) })
                        .child(blurred_bar(w, 7.0, color))
                }))),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .flex_col()
                .gap(px(16.0))
                .p(px(20.0))
                .child(div().flex().gap(px(12.0)).children(PREVIEW_METRICS.iter().map(|&(label_w, value_w)| {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(10.0))
                        .rounded(radius::LG)
                        .border_1()
                        .border_color(alpha(t.border, 0.65))
                        .bg(alpha(t.card, 0.45))
                        .p(px(16.0))
                        .child(blurred_bar(label_w, 7.0, t.muted_foreground))
                        .child(blurred_bar(value_w, 14.0, t.foreground))
                })))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .rounded(radius::XL)
                        .border_1()
                        .border_color(alpha(t.border, 0.65))
                        .bg(alpha(t.card, 0.45))
                        .p(px(16.0))
                        .child(blurred_bar(148.0, 8.0, t.muted_foreground))
                        .child(div().flex().items_end().gap(px(10.0)).h(px(160.0)).children(
                            PREVIEW_BAR_HEIGHTS.iter().map(|&frac| {
                                div()
                                    .flex_1()
                                    .h(relative(frac))
                                    .rounded_t(radius::SM)
                                    .bg(alpha(t.primary, 0.34))
                                    .shadow(vec![box_shadow(alpha(t.primary, 0.14), 0.0, 6.0, 0.0)])
                            }),
                        )),
                ),
        )
}

/// Scrim + centered elevated card prompting the user to sign in with Discord.
fn sign_in_overlay(t: &Tokens) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(alpha(t.background, 0.30), 0.0),
            linear_color_stop(alpha(t.background, 0.72), 1.0),
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .max_w(px(420.0))
                .rounded(radius::XL)
                .border_1()
                .border_color(t.border)
                .bg(t.card)
                .shadow(shadow_2xl())
                .px(px(28.0))
                .py(px(28.0))
                .text_center()
                .child(
                    div()
                        .mb(px(16.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .rounded_full()
                        .border_1()
                        .border_color(alpha(t.primary, 0.24))
                        .bg(alpha(t.primary, 0.12))
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_xs_tw()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.primary)
                        .child(Icon::new(icons::CODE_XML).size(px(13.0)).flex_shrink_0())
                        .child("Addon Developers"),
                )
                .child(
                    div()
                        .text_lg_tw()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.foreground)
                        .child("Sign in to publish and manage addons"),
                )
                .child(div().mt(px(8.0)).text_sm_tw().text_color(t.muted_foreground).child(
                    "Use your Discord account to submit GitHub repositories to the catalog, review submission \
                     status, and monitor downloads.",
                ))
                .child(
                    div()
                        .mt(px(20.0))
                        .w_full()
                        .child(crate::ui::shell::discord_sign_in_button("dev-discord-sign-in").test_support()),
                )
                .child(
                    div()
                        .mt(px(12.0))
                        .text_xs_tw()
                        .text_color(alpha(t.muted_foreground, 0.85))
                        .child("Just installing addons? No account is needed."),
                ),
        )
}
