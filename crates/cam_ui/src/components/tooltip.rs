//! Tooltip: a small rounded bubble in the primary colours (12 px by 6 px padding, extra small text) with a 10 px arrow.
//! It opens on hover (one frame later, once the trigger's position is known) and closes when the pointer leaves or the
//! trigger is pressed.
//!
//! ```ignore
//! Tooltip::new("Delete addon").child(Button::new("del").icon(icons::TRASH_2))            // text
//! Tooltip::new_with(|window, cx| div().child("rich").child("content")).side(Side::Bottom).child(el)  // builder
//! ```
//! `Tooltip` is a wrapper element around the trigger (style it with `.w_full()`, `.flex_1()`... like the trigger
//! would be). Options: `.side(Side::Right)`, `.align(..)`, `.side_offset(6.0)`, `.max_width(px(320.))` (enables
//! wrapping at that width), `.arrow(false)`, `.disabled(true)`. Give `.id(..)` when created in a loop (default id is the
//! constructor call site).
//!
//! Cost: a closed tooltip adds the wrapper and its hover and press listeners. Its state is a small `Rc` kept as element
//! state (no entity, no focus handle), and the trigger bounds are only tracked while the tooltip is open.
use std::{cell::Cell, panic::Location, rc::Rc, time::Duration};

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ElementId, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, PathBuilder, Pixels, RenderOnce, SharedString, Size, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window, canvas, div, point, prelude::FluentBuilder as _, px,
};

use super::floating::{Align, Floating, Placement, Side, TOOLTIP_PRIORITY, element_id};
use super::style_ext::StyleMergeExt as _;
use crate::theme::{TokensExt, TwText, radius};

type BuildFn = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

enum Content {
    Text(SharedString),
    Builder(BuildFn),
}

/// Per-trigger state, kept as element state for as long as the trigger is drawn.
#[derive(Default)]
struct TipState {
    open: Cell<bool>,
    /// Trigger bounds, tracked only while open. `None` until the trigger has been laid out after opening.
    anchor: Cell<Option<Bounds<Pixels>>>,
    /// Bubble size, measured by `Floating` on the first open and reused afterwards.
    measured: Rc<Cell<Option<Size<Pixels>>>>,
}

#[derive(IntoElement)]
pub struct Tooltip {
    id: ElementId,
    content: Content,
    side: Side,
    align: Align,
    side_offset: f32,
    max_width: Option<Pixels>,
    arrow: bool,
    disabled: bool,
    default_open: bool,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl Tooltip {
    /// Tooltip with a text label.
    #[track_caller]
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self::with_content(Location::caller(), Content::Text(text.into()))
    }

    /// Tooltip with custom content (a builder called while the tooltip is open).
    #[track_caller]
    pub fn new_with<E: IntoElement>(content: impl FnOnce(&mut Window, &mut App) -> E + 'static) -> Self {
        Self::with_content(
            Location::caller(),
            Content::Builder(Box::new(move |w, cx| content(w, cx).into_any_element())),
        )
    }

    fn with_content(loc: &'static Location<'static>, content: Content) -> Self {
        Self {
            id: element_id(None, loc),
            content,
            side: Side::Top,
            align: Align::Center,
            side_offset: 0.0,
            max_width: None,
            arrow: true,
            disabled: false,
            default_open: false,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Which side of the trigger the tooltip opens on (default `Top`). It flips to the opposite side when it does not
    /// fit.
    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// Gap between the trigger and the tooltip in px (default 0, because the arrow overlaps the trigger by about 5 px).
    pub fn side_offset(mut self, offset: f32) -> Self {
        self.side_offset = offset;
        self
    }

    /// Wrap the text at this width (for example `px(320.)`). By default the tooltip is one line.
    pub fn max_width(mut self, width: Pixels) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn arrow(mut self, arrow: bool) -> Self {
        self.arrow = arrow;
        self
    }

    /// Starts open until the pointer enters/leaves the trigger (visual tests).
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self
    }

    /// Never show (e.g. when the trigger is already explained elsewhere).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for Tooltip {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Tooltip {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// The arrow: a triangle 10px along the tooltip edge and 5px deep, pointing away from the tooltip body.
fn arrow(side: Side, color: gpui_kit::Hsla) -> AnyElement {
    let (w, h) = match side {
        Side::Top | Side::Bottom => (px(10.0), px(5.0)),
        Side::Left | Side::Right => (px(5.0), px(10.0)),
    };
    let tri = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (o, s) = (bounds.origin, bounds.size);
            let mut b = PathBuilder::fill();
            let pts = match side {
                // tooltip above the trigger: arrow at its bottom edge pointing down
                Side::Top => [point(o.x, o.y), point(o.x + s.width, o.y), point(o.x + s.width / 2.0, o.y + s.height)],
                Side::Bottom => {
                    [point(o.x, o.y + s.height), point(o.x + s.width, o.y + s.height), point(o.x + s.width / 2.0, o.y)]
                }
                Side::Left => [point(o.x, o.y), point(o.x, o.y + s.height), point(o.x + s.width, o.y + s.height / 2.0)],
                Side::Right => {
                    [point(o.x + s.width, o.y), point(o.x + s.width, o.y + s.height), point(o.x, o.y + s.height / 2.0)]
                }
            };
            b.move_to(pts[0]);
            b.line_to(pts[1]);
            b.line_to(pts[2]);
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(w)
    .h(h)
    .flex_none();
    let holder = div().absolute().flex();
    match side {
        Side::Top => holder.left_0().right_0().bottom(px(-5.0)).justify_center(),
        Side::Bottom => holder.left_0().right_0().top(px(-5.0)).justify_center(),
        Side::Left => holder.top_0().bottom_0().right(px(-5.0)).items_center(),
        Side::Right => holder.top_0().bottom_0().left(px(-5.0)).items_center(),
    }
    .child(tri)
    .into_any_element()
}

impl RenderOnce for Tooltip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Tooltip {
            id,
            content,
            side,
            align,
            side_offset,
            max_width,
            arrow: has_arrow,
            disabled,
            default_open,
            style,
            children,
        } = self;
        let trigger = div().id(id.clone()).merge_style(&style).children(children);
        if disabled {
            return trigger;
        }

        let state = window.with_global_id(id, |id, window| {
            window.with_element_state(id, |state: Option<Rc<TipState>>, _| {
                let state =
                    state.unwrap_or_else(|| Rc::new(TipState { open: Cell::new(default_open), ..Default::default() }));
                (state.clone(), state)
            })
        });
        let view = window.current_view();
        let open = state.open.get();

        // While open, follow the trigger: a moved trigger (scrolling, relayout) redraws the bubble at its new place.
        let tracker = open.then(|| {
            let state = state.clone();
            canvas(
                move |bounds, window, cx| {
                    if state.anchor.replace(Some(bounds)) != Some(bounds) {
                        cx.notify(view);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        });

        let body = state.anchor.get().filter(|_| open).map(|anchor| {
            let t = cx.tokens();
            let content = match content {
                Content::Text(text) => text.into_any_element(),
                Content::Builder(build) => build(window, cx),
            };
            let bubble = div()
                .relative()
                .bg(t.primary)
                .text_color(t.primary_foreground)
                .rounded(radius::MD)
                .px(px(12.0))
                .py(px(6.0))
                .text_xs_tw()
                .map(|d| match max_width {
                    Some(w) => d.max_w(w),
                    None => d.whitespace_nowrap(),
                })
                .child(content)
                .when(has_arrow, |d| d.child(arrow(side, t.primary)))
                .with_animation(
                    "shadcn-tooltip-fade",
                    Animation::new(Duration::from_millis(150)).with_easing(gpui_kit::ease_out_quint()),
                    |el, delta| el.opacity(delta),
                );
            Floating::new(anchor, state.measured.clone(), Placement::new(side, align, side_offset, 0.0), bubble)
                .priority(TOOLTIP_PRIORITY)
                .occlude(false)
        });

        let press_state = state.clone();
        trigger
            .on_hover(move |hovered, _, cx| {
                if state.open.replace(*hovered) != *hovered {
                    state.anchor.set(None);
                    cx.notify(view);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if press_state.open.replace(false) {
                    press_state.anchor.set(None);
                    cx.notify(view);
                }
            })
            .children(tracker)
            .children(body)
    }
}
