//! Analytics pane of an addon and shared chart/metric helpers also used on Overview: daily downloads, subscriber
//! growth and net change, ratings breakdown, and version adoption.
use cam_core::api::developer::types::{AddonRatingStats, AddonVersionStats, SnapshotPoint, VersionLagBucket};
use cam_ui::{
    components::{Button, ButtonVariant, spinner},
    icons,
    theme::{Tokens, TokensExt, TwText, alpha, radius},
};
use chrono::{Duration, NaiveDate};
use gpui_kit::component::{
    Icon, Sizable as _,
    chart::{AreaChart, BarChart, LineChart},
    plot::{
        scale::{Scale, ScaleBand},
        shape::BarAlignment,
    },
};
use gpui_kit::{
    Context, Corners, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
    relative,
};

use super::{bits::surface_card, queries::DevQueries};
use crate::ui::format::format_number;

// ---------------------------------------------------------------------------------------------------------------------
// Series window and formatting
// ---------------------------------------------------------------------------------------------------------------------

/// One day of a chart series. A figure is `None` when it is not available for that day.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartPoint {
    pub taken_on: NaiveDate,
    pub daily_downloads: Option<i64>,
    pub subscribers: Option<i64>,
    pub daily_subscriber_change: Option<i64>,
}

/// The last `days` UTC days ending today. Missing days become all-`None` points (kept on the axis without inventing
/// counts), and the result is empty when no point of the window has a subscriber count.
pub fn series_in_window(series: &[SnapshotPoint], days: u32, today: NaiveDate) -> Vec<ChartPoint> {
    let start = today + Duration::days(1 - i64::from(days));
    let points: Vec<ChartPoint> = (0..i64::from(days))
        .map(|i| {
            let taken_on = start + Duration::days(i);
            match series.iter().find(|p| p.taken_on == taken_on) {
                Some(p) => ChartPoint {
                    taken_on,
                    daily_downloads: p.daily_downloads,
                    subscribers: Some(p.subscribers),
                    daily_subscriber_change: p.daily_subscriber_change,
                },
                None => {
                    ChartPoint { taken_on, daily_downloads: None, subscribers: None, daily_subscriber_change: None }
                }
            }
        })
        .collect();
    if points.iter().any(|p| p.subscribers.is_some()) { points } else { Vec::new() }
}

/// Short day such as `Oct 5`.
pub fn format_snapshot_day(day: NaiveDate) -> String {
    day.format("%b %-d").to_string()
}

/// Ratio as a percentage with at most one decimal, such as `12.5%`.
pub fn format_ratio(value: f64) -> String {
    let tenths = (value * 1000.0 * (1.0 + 1e-12)).round() as i64;
    let (int, frac) = (tenths.abs() / 10, tenths.abs() % 10);
    let sign = if tenths < 0 { "-" } else { "" };
    if frac == 0 { format!("{sign}{}%", format_number(int)) } else { format!("{sign}{}.{frac}%", format_number(int)) }
}

/// Sum of recorded daily downloads in the last `days` UTC days. Returns `None` when no day in the window recorded a
/// daily download delta.
pub(super) fn period_downloads_delta(series: &[SnapshotPoint], days: u32, today: NaiveDate) -> Option<i64> {
    let pts = series_in_window(series, days, today);
    let mut any = false;
    let mut sum = 0i64;
    for p in pts {
        if let Some(d) = p.daily_downloads {
            any = true;
            sum += d;
        }
    }
    any.then_some(sum)
}

/// Net subscriber change across the last `days` UTC days (latest recorded minus earliest recorded in window).
pub(super) fn period_subscriber_delta(series: &[SnapshotPoint], days: u32, today: NaiveDate) -> Option<i64> {
    let pts: Vec<i64> = series_in_window(series, days, today).into_iter().filter_map(|p| p.subscribers).collect();
    if pts.len() < 2 {
        return None;
    }
    Some(*pts.last().unwrap() - *pts.first().unwrap())
}

// ---------------------------------------------------------------------------------------------------------------------
// Charts & shared visual pieces
// ---------------------------------------------------------------------------------------------------------------------

/// Most x labels a chart shows, spread evenly from the first day to the last. A 7-day chart labels every day.
const X_LABELS: usize = 7;

/// One day of a daily chart: its x label and its figure, `None` when none was recorded.
type Day = (SharedString, Option<i64>);

fn days(points: &[ChartPoint], figure: impl Fn(&ChartPoint) -> Option<i64>) -> Vec<Day> {
    points.iter().map(|p| (format_snapshot_day(p.taken_on).into(), figure(p))).collect()
}

const BAR_GAP: f32 = 0.5;

fn daily_bars(
    id: &'static str,
    days: Vec<Day>,
    name: &'static str,
    color: impl Fn(Option<i64>) -> Hsla + 'static,
) -> BarChart<Day, SharedString, f64> {
    BarChart::new(days)
        .id(id)
        .band(|d: &Day| d.0.clone())
        .value(|d: &Day| d.1.unwrap_or(0) as f64)
        .fill(move |d: &Day, _, _, _| color(d.1))
        .corner_radii(Corners::all(px(2.0)))
        .padding_inner(BAR_GAP)
        .band_tick_count(X_LABELS)
        .name(name)
        .tooltip_value(|d: &Day, _| d.1.map_or_else(|| "No data".into(), |v| format_number(v).into()))
}

struct VersionBar {
    release_id: i64,
    tag: SharedString,
    subscribers: i64,
    share: f64,
    bucket: VersionLagBucket,
    color: Hsla,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct VersionBand(i64, SharedString);

impl From<VersionBand> for SharedString {
    fn from(band: VersionBand) -> Self {
        band.1
    }
}

const VERSION_BAR_MAX: f32 = 26.0;
const VERSION_OUTER_GAP: f32 = 0.2;
const VERSION_TAG_HEIGHT: f32 = 16.0;

fn version_tags(bars: &[VersionBar], height: f32, t: &Tokens) -> Div {
    let scale = ScaleBand::new(0..bars.len(), [0.0, height])
        .padding_inner(BAR_GAP)
        .padding_outer(VERSION_OUTER_GAP)
        .max_band_width(VERSION_BAR_MAX);
    let half_bar = scale.band_width() / 2.0;
    let mut top = 0.0;
    div().flex_none().flex().flex_col().items_end().font_mono_tw().text_xs_tw().text_color(t.muted_foreground).children(
        bars.iter().enumerate().map(|(i, bar)| {
            let tag_top = scale.tick(&i).unwrap_or(0.0) + half_bar - VERSION_TAG_HEIGHT / 2.0;
            let gap = tag_top - top;
            top = tag_top + VERSION_TAG_HEIGHT;
            div().mt(px(gap)).h(px(VERSION_TAG_HEIGHT)).line_height(px(VERSION_TAG_HEIGHT)).child(bar.tag.clone())
        }),
    )
}

pub(super) const LAG_ORDER: [VersionLagBucket; 4] = VersionLagBucket::ALL;

pub(super) fn lag_label(b: VersionLagBucket) -> &'static str {
    match b {
        VersionLagBucket::Latest => "Latest",
        VersionLagBucket::OneBehind => "1 behind",
        VersionLagBucket::TwoBehind => "2+ behind",
        VersionLagBucket::Unavailable => "Unavailable",
    }
}

pub(super) fn lag_color(b: VersionLagBucket, t: &Tokens) -> Hsla {
    match b {
        VersionLagBucket::Latest => t.primary,
        VersionLagBucket::OneBehind => alpha(t.primary, 0.6),
        VersionLagBucket::TwoBehind => alpha(t.primary, 0.35),
        VersionLagBucket::Unavailable => alpha(t.muted_foreground, 0.4),
    }
}

fn chart_box(height: f32, chart: impl IntoElement) -> Div {
    div().w_full().h(px(height)).flex_none().child(chart)
}

fn note(text: &'static str, t: &Tokens) -> Div {
    div().text_xs_tw().text_color(t.muted_foreground).child(text)
}

fn empty(text: &'static str, t: &Tokens) -> Div {
    div().text_xs_tw().text_color(t.muted_foreground).child(text)
}

/// Compact `7d | 30d` segmented pill toggle used on both Overview and Analytics charts.
pub(super) fn period_toggle(
    id_prefix: &'static str,
    active: u32,
    t: &Tokens,
    on_select: impl Fn(u32, &mut Window, &mut gpui_kit::App) + Clone + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .rounded(radius::MD)
        .border_1()
        .border_color(t.border)
        .bg(alpha(t.background, 0.85))
        .p(px(2.0))
        .children([7u32, 30].map(|days| {
            let is_active = active == days;
            let on_select = on_select.clone();
            let fg = t.foreground;
            let muted = t.muted_foreground;
            div()
                .id((id_prefix, days as usize))
                .rounded(radius::SM)
                .px(px(8.0))
                .py(px(2.0))
                .text_px_tw(11.0)
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .text_color(if is_active { fg } else { muted })
                .when(is_active, |d| d.bg(t.muted))
                .when(!is_active, |d| d.hover(move |s| s.text_color(fg)))
                .on_click(move |_, window, cx| on_select(days, window, cx))
                .child(format!("{days}d"))
        }))
}

pub(super) fn daily_download_chart(id: &'static str, points: &[ChartPoint], height: f32, t: &Tokens) -> Div {
    if points.is_empty() {
        return empty("No snapshots in this period.", t);
    }
    if points.iter().all(|p| p.daily_downloads.is_none()) {
        return empty("No daily download deltas in this period.", t);
    }
    let primary = t.primary;
    let chart = daily_bars(id, days(points, |p| p.daily_downloads), "Downloads", move |_| primary);
    chart_box(height, chart)
}

/// Compact stacked-bar version adoption card for Overview.
pub(super) fn version_adoption_card(versions: &AddonVersionStats, t: &Tokens) -> Div {
    let total: i64 = LAG_ORDER.iter().map(|b| versions.buckets.count(*b)).sum();
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Version adoption"))
        .child(
            div()
                .text_px_tw(11.0)
                .text_color(t.muted_foreground)
                .child(format!("{} subscribers", format_number(total))),
        );
    if total == 0 {
        return surface_card(t).child(header).child(empty("No subscribers yet.", t));
    }

    let bar = div().flex().h(px(9.0)).gap(px(2.0)).overflow_hidden().rounded_full().bg(t.muted).children(
        LAG_ORDER.iter().filter_map(|&b| {
            let count = versions.buckets.count(b);
            (count > 0).then(|| {
                let frac = (count as f32 / total as f32).clamp(0.02, 1.0);
                div().h_full().w(relative(frac)).bg(lag_color(b, t))
            })
        }),
    );

    let row_pair = |a: VersionLagBucket, b: VersionLagBucket| {
        let cell = |bucket: VersionLagBucket| {
            let count = versions.buckets.count(bucket);
            let pct = format_ratio(count as f64 / total as f64);
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .text_px_tw(11.5)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(t.muted_foreground)
                        .child(div().size(px(7.0)).rounded(px(2.0)).bg(lag_color(bucket, t)))
                        .child(lag_label(bucket)),
                )
                .child(div().font_mono_tw().font_weight(FontWeight::MEDIUM).text_color(t.foreground).child(pct))
        };
        div().flex().gap(px(14.0)).child(cell(a)).child(cell(b))
    };

    surface_card(t).child(header).child(bar).child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(2.0))
            .child(row_pair(VersionLagBucket::Latest, VersionLagBucket::OneBehind))
            .child(row_pair(VersionLagBucket::TwoBehind, VersionLagBucket::Unavailable)),
    )
}

fn subscriber_chart(recorded: &[ChartPoint], t: &Tokens) -> Div {
    type Count = (SharedString, i64);
    let counts: Vec<Count> =
        recorded.iter().filter_map(|p| Some((format_snapshot_day(p.taken_on).into(), p.subscribers?))).collect();
    let top = counts.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f64;
    match counts.len() {
        0 => empty("No snapshots in this period.", t),
        1 => chart_box(
            124.0,
            LineChart::new(counts)
                .x(|d: &Count| d.0.clone())
                .y(|d: &Count| d.1 as f64)
                .y_domain(0.0, top)
                .stroke(t.primary)
                .dot()
                .name("Subscribers")
                .tooltip_value(|d: &Count, _| format_number(d.1).into()),
        ),
        _ => chart_box(
            124.0,
            AreaChart::new(counts)
                .x(|d: &Count| d.0.clone())
                .y(|d: &Count| d.1 as f64)
                .y_domain(0.0, top)
                .stroke(t.primary)
                .fill(alpha(t.primary, 0.3))
                .linear()
                .x_tick_count(X_LABELS)
                .name("Subscribers")
                .tooltip_value(|d: &Count, _, _| format_number(d.1).into()),
        ),
    }
}

fn signed_change_chart(recorded: &[ChartPoint], t: &Tokens) -> Option<Div> {
    if recorded.iter().all(|p| p.daily_subscriber_change.is_none()) {
        return None;
    }
    let (gain, loss) = (t.primary, t.destructive);
    let color = move |v: Option<i64>| if v.is_some_and(|v| v < 0) { loss } else { gain };
    let chart =
        daily_bars("stats-change", days(recorded, |p| p.daily_subscriber_change), "Change", color).band_tick_count(0);
    Some(chart_box(88.0, chart))
}

fn ratings_card(ratings: &AddonRatingStats, t: &Tokens) -> Div {
    let total = ratings.total_votes;
    let plural = |n: i64| if n == 1 { "" } else { "s" };
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Community ratings"))
        .child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(format!(
            "{} vote{}",
            format_number(total),
            plural(total)
        )));

    let card = surface_card(t).child(header);
    if total == 0 {
        return card.child(empty("No ratings yet.", t));
    }

    let like_frac = (ratings.likes as f32 / total as f32).clamp(0.0, 1.0);
    let dislike_frac = (ratings.dislikes as f32 / total as f32).clamp(0.0, 1.0);
    let pct = format_ratio(ratings.like_percentage.unwrap_or(0.0));
    let bar = div()
        .flex()
        .h(px(8.0))
        .overflow_hidden()
        .rounded_full()
        .bg(t.muted)
        .child(
            div()
                .h_full()
                .w(relative(like_frac))
                .bg(t.primary)
                .rounded_l_full()
                .when(like_frac >= 0.999, |d| d.rounded_r_full()),
        )
        .child(
            div()
                .h_full()
                .w(relative(dislike_frac))
                .bg(alpha(t.muted_foreground, 0.35))
                .rounded_r_full()
                .when(like_frac <= 0.001, |d| d.rounded_l_full()),
        );

    card.child(
        div()
            .flex()
            .items_baseline()
            .gap(px(6.0))
            .child(div().font_mono_tw().text_2xl_tw().font_weight(FontWeight::SEMIBOLD).child(pct))
            .child(div().text_xs_tw().text_color(t.muted_foreground).child("positive")),
    )
    .child(bar)
    .child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_xs_tw()
            .text_color(t.muted_foreground)
            .child(format!("{} like{}", format_number(ratings.likes), plural(ratings.likes)))
            .child(format!("{} dislike{}", format_number(ratings.dislikes), plural(ratings.dislikes))),
    )
    .when(ratings.deleted_accounts > 0, |d| {
        d.child(div().text_px_tw(11.0).text_color(t.muted_foreground).child(format!(
            "Includes {} vote{} from deleted accounts.",
            format_number(ratings.deleted_accounts),
            plural(ratings.deleted_accounts)
        )))
    })
}

fn version_releases_card(versions: &AddonVersionStats, t: &Tokens) -> Div {
    let bucket_total: i64 = LAG_ORDER.iter().map(|b| versions.buckets.count(*b)).sum();
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(div().text_xs_tw().font_weight(FontWeight::SEMIBOLD).child("Releases in use"))
        .child(
            div()
                .text_px_tw(11.0)
                .text_color(t.muted_foreground)
                .child(format!("{} active", format_number(bucket_total))),
        );
    let card = surface_card(t).child(header);
    if bucket_total == 0 || versions.share.is_empty() {
        return card.child(empty("No subscribers yet.", t));
    }

    let legend = div()
        .flex()
        .flex_wrap()
        .gap_x(px(12.0))
        .gap_y(px(4.0))
        .text_px_tw(11.0)
        .text_color(t.muted_foreground)
        .children(LAG_ORDER.iter().map(|b| {
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(div().flex_none().size(px(7.0)).rounded(px(2.0)).bg(lag_color(*b, t)))
                .child(lag_label(*b))
                .child(div().font_mono_tw().text_color(t.foreground).child(format_number(versions.buckets.count(*b))))
        }));

    let bars: Vec<VersionBar> = versions
        .share
        .iter()
        .map(|r| VersionBar {
            release_id: r.release_id,
            tag: r.tag_name.clone().into(),
            subscribers: r.subscribers,
            share: r.share,
            bucket: r.lag_bucket,
            color: lag_color(r.lag_bucket, t),
        })
        .collect();
    let height = (bars.len() as f32 * 32.0).max(72.0);
    let tags = version_tags(&bars, height, t);
    let chart = BarChart::new(bars)
        .alignment(BarAlignment::Left)
        .band(|b: &VersionBar| VersionBand(b.release_id, b.tag.clone()))
        .value(|b: &VersionBar| b.subscribers as f64)
        .fill(|b: &VersionBar, _, _, _| b.color)
        .corner_radii(Corners::all(px(4.0)))
        .padding_inner(BAR_GAP)
        .padding_outer(VERSION_OUTER_GAP)
        .max_band_width(px(VERSION_BAR_MAX))
        .label_axis(false)
        .grid(false)
        .name("Subscribers")
        .tooltip_title(|b: &VersionBar| format!("{} · {}", b.tag, lag_label(b.bucket)).into())
        .tooltip_value(|b: &VersionBar, _| {
            format!("{} ({})", format_number(b.subscribers), format_ratio(b.share)).into()
        });
    let row = div().flex().gap(px(10.0)).child(tags).child(div().flex_1().min_w_0().h(px(height)).child(chart));
    card.child(legend).child(row)
}

// ---------------------------------------------------------------------------------------------------------------------
// Analytics View
// ---------------------------------------------------------------------------------------------------------------------

pub struct AddonStatistics {
    uuid: String,
    queries: Entity<DevQueries>,
    /// Number of days the charts show, 7 or 30.
    period: u32,
    _observe: Subscription,
}

impl AddonStatistics {
    pub fn new(uuid: String, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let queries = DevQueries::global(cx);
        queries.update(cx, |q, cx| q.ensure_stats(&uuid, cx));
        let observe = cx.observe(&queries, |_, _, cx| cx.notify());
        Self { uuid, queries, period: 30, _observe: observe }
    }
}

impl Render for AddonStatistics {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let loaded = self.queries.read(cx).stats(&self.uuid, cx);

        if loaded.loading {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py_16()
                .text_color(t.muted_foreground)
                .child(div().opacity(0.5).child(spinner().with_size(px(32.0))))
                .child(div().mt_3().text_sm_tw().child("Loading analytics..."))
                .into_any_element();
        }
        let Some(stats) = loaded.stats else {
            let uuid = self.uuid.clone();
            let queries = self.queries.clone();
            return div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .py_16()
                .child(
                    div()
                        .text_center()
                        .text_sm_tw()
                        .text_color(t.destructive)
                        .child(loaded.error.unwrap_or_else(|| "These statistics could not be loaded.".to_owned())),
                )
                .child(
                    Button::new("stats-retry")
                        .variant(ButtonVariant::Outline)
                        .label("Retry")
                        .on_click(move |_, _, cx| queries.update(cx, |q, cx| q.refetch_stats(&uuid, cx))),
                )
                .into_any_element();
        };

        let today = cam_core::clock::now().date_naive();
        let download_series = series_in_window(&stats.downloads.series, self.period, today);
        let recorded: Vec<ChartPoint> = series_in_window(&stats.subscribers.series, self.period, today)
            .into_iter()
            .filter(|p| p.subscribers.is_some())
            .collect();

        let this = cx.entity().downgrade();
        let period_ctrl = period_toggle("analytics-period", self.period, &t, move |days, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.period = days;
                cx.notify();
            });
        });

        let download_card = surface_card(&t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .text_xs_tw()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Icon::new(icons::CHART_COLUMN).size(px(14.0)).text_color(t.primary))
                            .child("Daily downloads"),
                    )
                    .child(period_ctrl),
            )
            .child(daily_download_chart("analytics-downloads", &download_series, 140.0, &t))
            .child(note("A missing day means no snapshot was recorded.", &t));

        let subscriber_card = surface_card(&t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs_tw()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Subscriber growth & daily net change"),
                    )
                    .child(
                        div()
                            .font_mono_tw()
                            .text_xs_tw()
                            .text_color(t.muted_foreground)
                            .child(format!("{} current", format_number(stats.subscribers.current))),
                    ),
            )
            .child(subscriber_chart(&recorded, &t))
            .children(signed_change_chart(&recorded, &t))
            .child(note(
                "Subscriber count over time, with daily gains and losses below zero when more people unsubscribed.",
                &t,
            ));

        let bottom_row = div()
            .flex()
            .gap(px(12.0))
            .child(version_releases_card(&stats.versions, &t).flex_1().min_w_0())
            .child(ratings_card(&stats.ratings, &t).flex_1().min_w_0());

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(download_card)
            .child(subscriber_card)
            .child(bottom_row)
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(day: &str, subs: i64, dl: Option<i64>, ch: Option<i64>) -> SnapshotPoint {
        SnapshotPoint {
            taken_on: date(day),
            downloads: 0,
            subscribers: subs,
            daily_downloads: dl,
            daily_subscriber_change: ch,
        }
    }

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn window_fills_missing_days() {
        let series = [snap("2025-10-12", 10, Some(3), Some(1)), snap("2025-10-17", 12, None, Some(-2))];
        let pts = series_in_window(&series, 7, date("2025-10-17"));
        assert_eq!(pts.len(), 7);
        assert_eq!(pts[0].taken_on, date("2025-10-11"));
        assert_eq!(pts[6].taken_on, date("2025-10-17"));
        assert_eq!(
            pts[1],
            ChartPoint {
                taken_on: date("2025-10-12"),
                daily_downloads: Some(3),
                subscribers: Some(10),
                daily_subscriber_change: Some(1)
            }
        );
        assert_eq!(pts[0].subscribers, None);
        assert_eq!(
            pts[2],
            ChartPoint {
                taken_on: date("2025-10-13"),
                daily_downloads: None,
                subscribers: None,
                daily_subscriber_change: None
            }
        );
        assert_eq!(pts[6].daily_downloads, None);
        assert_eq!(pts[6].daily_subscriber_change, Some(-2));
    }

    #[test]
    fn window_is_empty_without_subscribers_and_crosses_months() {
        assert!(series_in_window(&[], 30, date("2025-10-17")).is_empty());
        assert!(series_in_window(&[snap("2025-01-01", 1, None, None)], 7, date("2025-10-17")).is_empty());
        let pts = series_in_window(&[snap("2025-09-20", 5, None, None)], 30, date("2025-10-17"));
        assert_eq!(pts.len(), 30);
        assert_eq!(pts[0].taken_on, date("2025-09-18"));
        assert_eq!(pts[2].subscribers, Some(5));
    }

    #[test]
    fn day_and_ratio_formatting() {
        assert_eq!(format_snapshot_day(date("2025-10-05")), "Oct 5");
        assert_eq!(format_snapshot_day(date("2025-12-31")), "Dec 31");
        assert_eq!(format_ratio(0.8), "80%");
        assert_eq!(format_ratio(0.285), "28.5%");
        assert_eq!(format_ratio(0.2857), "28.6%");
        assert_eq!(format_ratio(0.0), "0%");
        assert_eq!(format_ratio(1.0), "100%");
        assert_eq!(format_ratio(0.5812), "58.1%");
        assert_eq!(format_ratio(0.9999), "100%");
    }

    #[test]
    fn period_deltas_compute_from_snapshots() {
        let series = [
            snap("2025-10-11", 100, Some(4), Some(2)),
            snap("2025-10-14", 105, Some(7), Some(3)),
            snap("2025-10-17", 108, Some(5), Some(1)),
        ];
        assert_eq!(period_downloads_delta(&series, 7, date("2025-10-17")), Some(16));
        assert_eq!(period_subscriber_delta(&series, 7, date("2025-10-17")), Some(8));
    }
}
