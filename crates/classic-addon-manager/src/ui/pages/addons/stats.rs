//! Small cells shared by the list rows and grid cards: download meter, like ring, tag badges, action button and safety
//! badge.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use cam_core::api::{AddonSafety, SafetyStatus, SafetyVerdict};
use cam_ui::{
    components::{Side, Tooltip},
    icons,
    theme::{Tokens, Tw, TwText, alpha, hue_from_string, lerp, lerp_color, oklch, oklcha, tw},
};
use gpui_kit::component::Icon;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Div, ElementId, FontWeight, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Rgba, Styled, TextRun, Window, div, ease_in_out, img,
    prelude::FluentBuilder as _, px,
};

// ---------------------------------------------------------------------------------------------------------
// numbers
// ---------------------------------------------------------------------------------------------------------

/// Compact English notation with at most one decimal: `999`, `1K`, `1.2K`, `12.3K`, `1.5M`.
pub fn compact_number(n: i64) -> String {
    const UNITS: [(f64, &str); 4] = [(1e3, "K"), (1e6, "M"), (1e9, "B"), (1e12, "T")];
    let abs = n.unsigned_abs() as f64;
    if abs < 1000.0 {
        return n.to_string();
    }
    let mut unit = UNITS.iter().rposition(|(v, _)| abs >= *v).unwrap_or(0);
    let mut scaled = (abs / UNITS[unit].0 * 10.0).round() / 10.0;
    if scaled >= 1000.0 && unit + 1 < UNITS.len() {
        unit += 1;
        scaled = (abs / UNITS[unit].0 * 10.0).round() / 10.0;
    }
    let sign = if n < 0 { "-" } else { "" };
    if scaled.fract() == 0.0 {
        format!("{sign}{}{}", scaled as i64, UNITS[unit].1)
    } else {
        format!("{sign}{scaled:.1}{}", UNITS[unit].1)
    }
}

/// Heights in pixels of the five bars of the download meter.
const BAR_HEIGHTS: [f32; 5] = [4.0, 6.0, 8.0, 10.0, 12.0];

/// Number of filled bars (1 to 5) of the download meter, on a log scale relative to the most downloaded addon.
pub fn download_level(downloads: i64, max_downloads: i64) -> usize {
    if downloads <= 1 || max_downloads <= 1 {
        return 1;
    }
    let level = (1.0 + 4.0 * (downloads as f64).ln() / (max_downloads as f64).ln()).round();
    (level as i64).clamp(1, BAR_HEIGHTS.len() as i64) as usize
}

/// Colour of the like ring: solid red at or below 25%, smoothly interpolating in OKLCH through amber (65%) to full
/// green (95%+).
pub fn ring_color(percentage: i64) -> gpui_kit::Hsla {
    const RED: (f32, f32, f32) = (0.637, 0.215, 25.0);
    const AMBER: (f32, f32, f32) = (0.769, 0.185, 75.0);
    const GREEN: (f32, f32, f32) = (0.723, 0.205, 149.6);

    let p = percentage.clamp(0, 100) as f32;
    let ((l0, c0, h0), (l1, c1, h1), t) = if p <= 25.0 {
        (RED, RED, 0.0)
    } else if p <= 65.0 {
        (RED, AMBER, (p - 25.0) / 40.0)
    } else if p < 95.0 {
        (AMBER, GREEN, (p - 65.0) / 30.0)
    } else {
        (GREEN, GREEN, 0.0)
    };
    oklch(lerp(l0, l1, t), lerp(c0, c1, t), lerp(h0, h1, t))
}

// ---------------------------------------------------------------------------------------------------------
// download meter / like ring
// ---------------------------------------------------------------------------------------------------------

/// Compact download count followed by 1 to 5 bars. Fills its parent's width, with the content right-aligned.
pub fn download_meter(downloads: i64, max_downloads: i64, t: &Tokens) -> impl IntoElement {
    let level = download_level(downloads, max_downloads);
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .text_xs_tw()
        .child(div().font_mono_tw().text_color(t.foreground).child(compact_number(downloads)))
        .child(div().flex().h(px(12.0)).items_end().gap(px(2.0)).children(BAR_HEIGHTS.iter().enumerate().map(
            |(i, h)| {
                div().w(px(3.0)).h(px(*h)).rounded(px(1.0)).bg(if i < level { t.muted_foreground } else { t.border })
            },
        )))
}

fn pack_rgba(c: gpui_kit::Hsla) -> u32 {
    let r = Rgba::from(c);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(r.r) << 24) | (byte(r.g) << 16) | (byte(r.b) << 8) | byte(r.a)
}

fn format_hex_rgb(packed: u32) -> (u8, u8, u8, f32) {
    let r = ((packed >> 24) & 0xff) as u8;
    let g = ((packed >> 16) & 0xff) as u8;
    let b = ((packed >> 8) & 0xff) as u8;
    let a = (packed & 0xff) as f32 / 255.0;
    (r, g, b, a)
}

type RingCacheKey = (i64, u32, u32);

/// Builds and caches a crisp resvg-antialiased SVG progress ring for `(pct, arc_color, track_color)`.
fn cached_ring_svg(pct: i64, color: gpui_kit::Hsla, track: gpui_kit::Hsla) -> Arc<Image> {
    static CACHE: OnceLock<Mutex<HashMap<RingCacheKey, Arc<Image>>>> = OnceLock::new();
    let pct = pct.clamp(0, 100);
    let key = (pct, pack_rgba(color), pack_rgba(track));
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = map.lock().unwrap().get(&key) {
        return Arc::clone(hit);
    }

    let (tr, tg, tb, ta) = format_hex_rgb(key.2);
    let (cr, cg, cb, ca) = format_hex_rgb(key.1);
    let r = 7.5_f32;
    let circ = std::f32::consts::TAU * r;
    let dash = circ * (pct as f32 / 100.0);
    let gap = (circ - dash).max(0.0);

    let arc_el = if pct <= 0 {
        String::new()
    } else if pct >= 100 {
        format!(
            r#"<circle cx="10" cy="10" r="{r}" fill="none" stroke="rgb({cr},{cg},{cb})" stroke-opacity="{ca:.3}" stroke-width="2.4"/>"#
        )
    } else {
        format!(
            r#"<circle cx="10" cy="10" r="{r}" fill="none" stroke="rgb({cr},{cg},{cb})" stroke-opacity="{ca:.3}" stroke-width="2.4" stroke-linecap="round" stroke-dasharray="{dash:.3} {gap:.3}" transform="rotate(-90 10 10)"/>"#
        )
    };

    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><circle cx="10" cy="10" r="{r}" fill="none" stroke="rgb({tr},{tg},{tb})" stroke-opacity="{ta:.3}" stroke-width="2.4"/>{arc_el}</svg>"#
    );
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
    let mut guard = map.lock().unwrap();
    Arc::clone(guard.entry(key).or_insert(image))
}

/// 18px circular progress ring filled to `pct`% using [`ring_color`], rendered via `resvg` for full subpixel
/// anti-aliasing and rounded stroke caps.
pub fn like_ring_icon(pct: i64, t: &Tokens) -> AnyElement {
    let image = cached_ring_svg(pct, ring_color(pct), t.border);
    img(image).size(px(18.0)).flex_none().into_any_element()
}

/// Like ratio: an 18px progress ring with the percentage, or a dash without ratings. `fixed_width` reserves room for
/// three digits so the rings line up down a column.
pub fn like_ring(percentage: Option<i64>, fixed_width: bool, t: &Tokens) -> impl IntoElement {
    let Some(pct) = percentage else {
        return div()
            .flex()
            .justify_end()
            .font_mono_tw()
            .text_xs_tw()
            .text_color(alpha(t.muted_foreground, 0.6))
            .child("—")
            .into_any_element();
    };

    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(6.0))
        .text_xs_tw()
        .child(like_ring_icon(pct, t))
        .child(
            div().font_mono_tw().text_color(t.foreground).when(fixed_width, |d| d.w(px(21.6))).child(pct.to_string()),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------------------------------------
// tag badges
// ---------------------------------------------------------------------------------------------------------

/// Up to `max_tags` tags as outlined badges tinted by a hue derived from the tag name, plus a `+N` count for the rest.
pub fn tag_dots(tags: &[String], max_tags: usize, t: &Tokens) -> Option<impl IntoElement> {
    if tags.is_empty() {
        return None;
    }
    let visible = &tags[..tags.len().min(max_tags)];
    let hidden = tags.len() - visible.len();
    let muted = t.muted_foreground;
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs_tw()
            .text_color(muted)
            .children(visible.iter().map(|tag| {
                let hue = hue_from_string(tag) as f32;
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded(cam_ui::theme::radius::MD)
                    .border_1()
                    .border_color(oklcha(0.72, 0.14, hue, 0.35))
                    .bg(oklcha(0.72, 0.14, hue, 0.12))
                    .px(px(6.0))
                    .py(px(0.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(oklcha(0.82, 0.1, hue, 1.0))
                    .child(tag.clone())
            }))
            .when(hidden > 0, |d| d.child(div().text_color(alpha(muted, 0.6)).child(format!("+{hidden}")))),
    )
}

// ---------------------------------------------------------------------------------------------------------
// action button
// ---------------------------------------------------------------------------------------------------------

/// Duration of the expand / collapse animation.
const ACTION_TRANSITION: Duration = Duration::from_millis(150);

/// Green "Installed" label, or a muted arrow that expands into a "View" pill while the surrounding row / card is
/// hovered.
///
/// gpui applies hover styles only at paint time: a hover-driven width / padding is ignored by layout, and text and
/// icon colours are baked in during layout. The expansion is therefore driven by the row's hover state instead:
/// `hover` is `None` until the row is first hovered, then `Some(hovered)`. Each flip restarts a 150ms animation that
/// re-lays the button out every frame. `key` must be unique per button.
pub fn action_button(
    installed: bool,
    compact: bool,
    hover: Option<bool>,
    key: ElementId,
    window: &mut Window,
    t: &Tokens,
) -> AnyElement {
    let height = if compact { 24.0 } else { 32.0 };
    let icon_size = if compact { 14.0 } else { 16.0 };
    let text_size = if compact { 11.0 } else { 12.0 };
    let line_height = if compact { 16.5 } else { 16.0 };

    if installed {
        return div()
            .flex()
            .items_center()
            .h(px(height))
            .gap(px(if compact { 4.0 } else { 6.0 }))
            .text_size(px(text_size))
            .line_height(px(line_height))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tw(Tw::Green, 500))
            .child(Icon::new(icons::CHECK).size(px(icon_size)))
            .child("Installed")
            .into_any_element();
    }

    // The label is clipped to its natural width, so measure it and let the animated width end exactly there.
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let label_width = window
        .text_system()
        .shape_line(
            "View".into(),
            px(text_size),
            &[TextRun {
                len: "View".len(),
                font,
                color: t.primary_foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        )
        .width
        .as_f32()
        .ceil();

    let primary = t.primary;
    let primary_fg = t.primary_foreground;
    let idle_fg = alpha(t.muted_foreground, 0.7);
    let radius = if compact { cam_ui::theme::radius::MD } else { cam_ui::theme::radius::LG };
    let (px_idle, px_hover) = if compact { (4.0, 8.0) } else { (8.0, 12.0) };

    // `p`: 0 = collapsed arrow, 1 = expanded "View" pill.
    let build = move |el: Div, p: f32| -> Div {
        el.flex()
            .items_center()
            .h(px(height))
            .rounded(radius)
            .px(px(lerp(px_idle, px_hover, p)))
            .bg(alpha(primary, p))
            .text_size(px(text_size))
            .line_height(px(line_height))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(lerp_color(idle_fg, primary_fg, p))
            .child(
                div()
                    .w(px(label_width * p))
                    .mr(px(6.0 * p))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .opacity(p)
                    .child("View"),
            )
            .child(Icon::new(icons::ARROW_RIGHT).size(px(icon_size)))
    };

    match hover {
        None => build(div(), 0.0).into_any_element(),
        Some(hovered) => div()
            .with_animation(
                (key, if hovered { "expand" } else { "collapse" }),
                Animation::new(ACTION_TRANSITION).with_easing(ease_in_out),
                move |el, t| build(el, if hovered { t } else { 1.0 - t }),
            )
            .into_any_element(),
    }
}

// ---------------------------------------------------------------------------------------------------------
// warning icon
// ---------------------------------------------------------------------------------------------------------

/// How loudly a release's scripts are flagged: reviewed safe, worth a look, or rated dangerous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyTone {
    Safe,
    Caution,
    Dangerous,
}

impl SafetyTone {
    pub fn hue(self) -> Tw {
        match self {
            Self::Safe => Tw::Green,
            Self::Caution => Tw::Amber,
            Self::Dangerous => Tw::Rose,
        }
    }

    pub fn icon(self) -> icons::Lucide {
        match self {
            Self::Safe => icons::CIRCLE_CHECK,
            Self::Caution => icons::TRIANGLE_ALERT,
            Self::Dangerous => icons::CIRCLE_ALERT,
        }
    }

    /// The shield the catalog's security badge wears.
    pub fn badge_icon(self) -> icons::Lucide {
        match self {
            Self::Safe => icons::SHIELD_CHECK,
            Self::Caution => icons::SHIELD_ALERT,
            Self::Dangerous => icons::SHIELD_X,
        }
    }
}

/// The safety notice of a release known to ship scripts: its tone and the sentence the Overview card and the catalog
/// badge share. `None` when the release ships none, or was not scanned yet.
pub fn safety_notice(safety: Option<&AddonSafety>) -> Option<(SafetyTone, &'static str)> {
    let safety = safety.filter(|s| s.status != SafetyStatus::Unscanned)?;
    Some(match safety.approved().map(|(verdict, _)| verdict) {
        None => {
            (SafetyTone::Caution, "This addon runs scripts outside the game. A moderator has not reviewed them yet.")
        }
        Some(SafetyVerdict::Safe) => (
            SafetyTone::Safe,
            "This addon runs scripts outside the game. A moderator reviewed them and found them safe.",
        ),
        Some(SafetyVerdict::Caution) => {
            (SafetyTone::Caution, "This addon runs scripts outside the game. A moderator advises caution.")
        }
        Some(SafetyVerdict::Dangerous) => {
            (SafetyTone::Dangerous, "This addon runs scripts outside the game. A moderator rated them dangerous.")
        }
        // A verdict this client predates is not trusted as safe.
        Some(SafetyVerdict::Unknown) => {
            (SafetyTone::Caution, "This addon runs scripts outside the game. A moderator reviewed them.")
        }
    })
}

/// Compact badge tinted by the notice's tone, a muted green for reviewed-safe scripts so it informs without drawing
/// the eye, with the notice as a hover tooltip. Swallows clicks so clicking the badge does not open the addon row/card.
pub fn safety_badge(safety: Option<&AddonSafety>, id: gpui_kit::ElementId, t: &Tokens) -> Option<impl IntoElement> {
    let (tone, notice) = safety_notice(safety)?;
    let text = format!("{notice} Open the addon's Safety tab for details.");
    let color = match tone {
        SafetyTone::Safe => lerp_color(t.muted_foreground, tw(Tw::Green, 500), 0.5),
        SafetyTone::Caution | SafetyTone::Dangerous => tw(tone.hue(), 500),
    };
    let trigger = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(cam_ui::theme::radius::SM)
        .bg(alpha(color, 0.15))
        .px(px(5.0))
        .py(px(3.0))
        .text_color(color)
        .child(Icon::new(tone.badge_icon()).size(px(12.0)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    Some(Tooltip::new(text).id(id).max_width(px(320.0)).side(Side::Top).flex_none().child(trigger))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safety(status: SafetyStatus, verdict: Option<SafetyVerdict>) -> AddonSafety {
        AddonSafety {
            status,
            verdict,
            summary: verdict.map(|_| "Syncs avatars.".to_owned()),
            release_tag: "1.0".into(),
        }
    }

    #[test]
    fn safety_notice_covers_every_scanned_release_with_scripts() {
        let pending = safety(SafetyStatus::Pending, None);
        let safe = safety(SafetyStatus::Approved, Some(SafetyVerdict::Safe));
        let caution = safety(SafetyStatus::Approved, Some(SafetyVerdict::Caution));
        let dangerous = safety(SafetyStatus::Approved, Some(SafetyVerdict::Dangerous));
        let future_status = safety(SafetyStatus::Unknown, Some(SafetyVerdict::Safe));
        let future_verdict = safety(SafetyStatus::Approved, Some(SafetyVerdict::Unknown));
        let unsummarized = AddonSafety { summary: None, ..safe.clone() };
        let unscanned = safety(SafetyStatus::Unscanned, None);
        let tone = |s: &AddonSafety| safety_notice(Some(s)).map(|(tone, _)| tone);

        // No scripts, or not known yet: no notice.
        assert_eq!(safety_notice(None), None);
        assert_eq!(safety_notice(Some(&unscanned)), None);
        assert_eq!(tone(&safe), Some(SafetyTone::Safe));
        assert_eq!(tone(&caution), Some(SafetyTone::Caution));
        assert_eq!(tone(&dangerous), Some(SafetyTone::Dangerous));
        assert_eq!(
            safety_notice(Some(&pending)),
            Some((
                SafetyTone::Caution,
                "This addon runs scripts outside the game. A moderator has not reviewed them yet."
            ))
        );
        // A status or verdict this client predates, or an approval without a summary, is never read as safe.
        assert_eq!(tone(&future_status), Some(SafetyTone::Caution));
        assert_eq!(tone(&future_verdict), Some(SafetyTone::Caution));
        assert_eq!(tone(&unsummarized), Some(SafetyTone::Caution));
    }

    #[test]
    fn compact_number_matches_intl() {
        assert_eq!(compact_number(0), "0");
        assert_eq!(compact_number(999), "999");
        assert_eq!(compact_number(1000), "1K");
        assert_eq!(compact_number(1234), "1.2K");
        assert_eq!(compact_number(12345), "12.3K");
        assert_eq!(compact_number(123456), "123.5K");
        assert_eq!(compact_number(999_949), "999.9K");
        assert_eq!(compact_number(999_950), "1M");
        assert_eq!(compact_number(1_500_000), "1.5M");
        assert_eq!(compact_number(2_000_000_000), "2B");
    }

    #[test]
    fn download_level_is_log_scaled() {
        assert_eq!(download_level(0, 1000), 1);
        assert_eq!(download_level(1, 1000), 1);
        assert_eq!(download_level(50, 1), 1);
        assert_eq!(download_level(1000, 1000), 5);
        assert_eq!(download_level(32, 1000), 3); // 1 + 4*ln(32)/ln(1000) = 3.0
        assert_eq!(download_level(2000, 1000), 5); // clamped
    }

    #[test]
    fn ring_colour_is_monotonic_from_red_to_green() {
        // Hue in HSLA wraps near 0/1 for pure red, so unwrap values > 0.8 to negative turns.
        let unwrap = |h: f32| if h > 0.8 { h - 1.0 } else { h };
        assert_eq!(ring_color(0), ring_color(25));
        assert_eq!(ring_color(95), ring_color(100));
        let hues: Vec<f32> = [25, 35, 50, 65, 80, 95].into_iter().map(|p| unwrap(ring_color(p).h)).collect();
        for pair in hues.windows(2) {
            assert!(pair[0] < pair[1], "expected hue to increase monotonically: {hues:?}");
        }
        assert_eq!(ring_color(-10), ring_color(0));
        assert_eq!(ring_color(120), ring_color(100));
    }
}
