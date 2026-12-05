//! A region of the shell (the page, the Daru rail) that gpui draws again from the last frame until something it shows
//! changes, so a hover in the sidebar or a tick of the rail doesn't rebuild the rest of the window.
//!
//! gpui reuses a cached view's last frame until the view, or a view inside it, is notified. Pages and the rail notify
//! themselves when their own state changes, but some of what they show comes from the app state the shell observes
//! (user, preferences, addons, app info), which used to reach them because the shell rebuilt every page with itself.
//! A pane observes the same state, so it is rebuilt whenever the shell would have rebuilt it for that reason.
//!
//! An icon a reused pane shows was drawn when the pane last rendered: [`icon_cache::pane_rendered`] keeps its pixels
//! loaded until then.
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Render,
    StyleRefinement, Styled as _, Window, div,
};

use crate::state;
use crate::ui::icon_cache;

pub struct Pane {
    content: AnyView,
    /// The pane's root element: the box the content had before it was cached, so it lays out the same.
    root: fn() -> Div,
}

impl Pane {
    pub fn new(content: AnyView, root: fn() -> Div, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(&state::user(cx), |_, _, cx| cx.notify()).detach();
            cx.observe(&state::preferences(cx), |_, _, cx| cx.notify()).detach();
            cx.observe(&state::addons(cx), |_, _, cx| cx.notify()).detach();
            cx.observe(&state::app_info(cx), |_, _, cx| cx.notify()).detach();
            Self { content, root }
        })
    }
}

/// `pane` filling its parent. While `reuse`, it is drawn from the last frame when nothing in it changed. A change
/// gpui doesn't hear of, like state its owner set while rendering, needs a frame with `reuse` off.
pub fn element(pane: &Entity<Pane>, reuse: bool) -> AnyElement {
    if reuse {
        pane.clone().cached(StyleRefinement::default().size_full()).into_any_element()
    } else {
        div().size_full().child(pane.clone()).into_any_element()
    }
}

impl Render for Pane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        icon_cache::pane_rendered(cx.entity_id(), cx);
        (self.root)().child(self.content.clone())
    }
}
