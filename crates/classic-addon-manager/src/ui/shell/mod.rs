//! Root view: title bar, 220 px sidebar, active page, adaptive Daru companion rail and the
//! dialog backdrop. It also owns the sidebar's account area and the dialogs shown at startup (app update, Ko-fi).
mod app_update_dialog;
mod sidebar;
mod support_dialog;
pub mod titlebar;
mod user_bar;
mod widgets;

use std::rc::Rc;

use cam_ui::{
    components::{dialog, floating::window_area},
    theme::TokensExt,
};
use gpui_kit::base::Root;
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, Styled, Window, deferred, div, prelude::FluentBuilder as _, px,
};

pub use self::sidebar::SIDEBAR_WIDTH;
use self::sidebar::{OpenUpdateHandler, PageHandler, SidebarProps, sidebar};
use self::titlebar::{TitleBar, TitleBarSlot, clear_slot};
use self::user_bar::UserBar;
use super::chat::{AiChatRail, CHAT_DOCK_MIN_WIDTH, CHAT_RAIL_WIDTH, ChatContext};
use super::icon_cache;
use super::pages::{self, PageId, addons::AddonsPage};
use crate::state;
use cam_core::api::AddonManifest;

/// Width currently taken in-flow by the docked Daru rail (`0.0` when closed or in overlay mode). Observed by
/// `AddonsPage` so its virtualized grid recalculates column count when the rail docks on wide windows.
#[derive(Clone, Copy, Default)]
pub struct DockedChatWidth(pub f32);
impl Global for DockedChatWidth {}

/// Current width taken in-flow by the docked Daru rail.
pub fn docked_chat_width(cx: &App) -> f32 {
    cx.try_global::<DockedChatWidth>().map_or(0.0, |w| w.0)
}

fn set_docked_chat_width(width: f32, cx: &mut App) {
    let current = docked_chat_width(cx);
    if (current - width).abs() > f32::EPSILON {
        cx.set_global(DockedChatWidth(width));
    }
}

pub struct Shell {
    active: PageId,
    started: bool,
    page: Option<AnyView>,
    user_bar: Option<AnyView>,
    /// The Daru rail entity lives as long as the signed-in session so the conversation survives closing and switching
    /// pages. Dropped on sign-out.
    chat: Option<Entity<AiChatRail>>,
    chat_open: bool,
    /// Addon of a `classicaddonmanager://addon/` link that arrived before [`Shell::start`], opened by it.
    pending_addon: Option<String>,
}

impl Shell {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        // re-render when auth/preferences/addon/app state changes (sidebar badge, developer item, ready flag)
        cx.observe(&state::user(cx), |_, _, cx| cx.notify()).detach();
        cx.observe(&state::preferences(cx), |_, _, cx| cx.notify()).detach();
        cx.observe(&state::addons(cx), |_, _, cx| cx.notify()).detach();
        cx.observe(&state::app_info(cx), |_, _, cx| cx.notify()).detach();
        cx.observe_global::<TitleBarSlot>(|_, cx| cx.notify()).detach();
        Self {
            active: PageId::Dashboard,
            started: false,
            page: None,
            user_bar: None,
            chat: None,
            chat_open: false,
            pending_addon: None,
        }
    }

    /// Switches page. The title-bar slot is cleared and the page is created fresh. Clicking `Addons` while already on
    /// an addon detail view returns to the catalog list without discarding filters or scroll position.
    pub fn set_active(&mut self, id: PageId, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_some() && self.active == id {
            if id == PageId::Addons
                && let Some(page) = self.addons_page()
            {
                page.update(cx, |p, cx| p.close_detail(cx));
            }
            return;
        }
        clear_slot(cx);
        self.active = id;
        self.page = Some(pages::build_page(id, window, cx));
        if let Some(chat) = &self.chat {
            chat.update(cx, |c, cx| c.set_active_page(id, cx));
        }
        cx.notify();
    }

    /// Navigates to the Addons page (if not already there) and opens the editorial detail view for `manifest`.
    pub fn open_catalog_addon(&mut self, manifest: AddonManifest, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_none() || self.active != PageId::Addons {
            self.set_active(PageId::Addons, window, cx);
        }
        if let Some(page) = self.addons_page() {
            page.update(cx, |p, cx| p.open_detail(manifest, window, cx));
        }
    }

    /// Navigates to the Addons page (if not already there) and opens the detail view of the catalog addon `name`,
    /// once the catalog has it. Before the shell has started, the Addons page becomes the first page and the addon
    /// opens when it does.
    pub fn open_addon_named(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.started {
            self.active = PageId::Addons;
            self.pending_addon = Some(name);
            return;
        }
        if self.page.is_none() || self.active != PageId::Addons {
            self.set_active(PageId::Addons, window, cx);
        }
        if let Some(page) = self.addons_page() {
            page.update(cx, |p, cx| p.open_detail_named(name, window, cx));
        }
    }

    fn addons_page(&self) -> Option<Entity<AddonsPage>> {
        self.page.as_ref().and_then(|p| p.clone().downcast::<AddonsPage>().ok())
    }

    fn ensure_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<AiChatRail> {
        if let Some(chat) = &self.chat {
            return chat.clone();
        }
        let active = self.active;
        let chat = cx.new(|cx| AiChatRail::new(active, window, cx));
        self.chat = Some(chat.clone());
        chat
    }

    pub fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !state::user(cx).read(cx).is_authenticated() {
            return;
        }
        if self.chat_open {
            self.close_chat(cx);
        } else {
            let chat = self.ensure_chat(window, cx);
            self.chat_open = true;
            chat.update(cx, |c, cx| c.on_open(window, cx));
            cx.notify();
        }
    }

    pub fn close_chat(&mut self, cx: &mut Context<Self>) {
        if !self.chat_open {
            return;
        }
        self.chat_open = false;
        if let Some(chat) = &self.chat {
            chat.update(cx, |c, cx| c.on_closed(cx));
        }
        set_docked_chat_width(0.0, cx);
        cx.notify();
    }

    pub fn open_chat_with_context(
        &mut self,
        context: ChatContext,
        prompt: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !state::user(cx).read(cx).is_authenticated() {
            return;
        }
        let chat = self.ensure_chat(window, cx);
        self.chat_open = true;
        chat.update(cx, |c, cx| c.open_with_context(context, prompt, window, cx));
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.started = true;
        self.page = Some(pages::build_page(self.active, window, cx));
        self.user_bar = Some(cx.new(|cx| UserBar::new(window, cx)).into());
        show_startup_dialogs(window, cx);
        if let Some(name) = self.pending_addon.take() {
            // `start` runs inside `render`: open the addon after this frame.
            cx.defer_in(window, move |this, window, cx| this.open_addon_named(name, window, cx));
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        // Render nothing until the stored session is restored and the preferences are loaded.
        if !state::is_ready(cx) {
            // the startup error alert can open before this
            return div().size_full().bg(t.background).children(dialog::backdrop(window, cx)).into_any_element();
        }
        if !self.started {
            self.start(window, cx);
        }
        let authenticated = state::user(cx).read(cx).is_authenticated();
        // Signing out leaves Developer and discards the Daru session immediately.
        if !authenticated {
            if self.active == PageId::Developer {
                self.set_active(PageId::Dashboard, window, cx);
            }
            self.chat = None;
            self.chat_open = false;
        }

        let viewport: f32 = window_area(window).size.width.into();
        let chat_open = authenticated && self.chat_open;
        let chat_docked = chat_open && viewport >= CHAT_DOCK_MIN_WIDTH;
        set_docked_chat_width(if chat_docked { CHAT_RAIL_WIDTH } else { 0.0 }, cx);

        let chat_view = if chat_open {
            let chat = self.ensure_chat(window, cx);
            chat.update(cx, |c, _| c.set_docked(chat_docked));
            Some(chat)
        } else {
            None
        };

        let addons = state::addons(cx).read(cx);
        let app_info = state::app_info(cx).read(cx);
        let slot = cx.try_global::<TitleBarSlot>().and_then(|s| s.0.clone());

        let this = cx.entity();
        let on_select: PageHandler = {
            let this = this.clone();
            Rc::new(move |id, window, cx| this.update(cx, |s, cx| s.set_active(id, window, cx)))
        };
        let on_open_update: OpenUpdateHandler = Rc::new(app_update_dialog::open);

        let sidebar = sidebar(
            SidebarProps {
                active: self.active,
                authenticated,
                updates_available_count: addons.updates_available_count,
                update_available: app_info.update_available(),
                version: app_info.version.clone(),
                user_bar: self.user_bar.clone().unwrap(),
                on_select,
                on_open_update,
            },
            cx,
        );

        let overlay_w = CHAT_RAIL_WIDTH.min((viewport - SIDEBAR_WIDTH - 24.0).max(320.0));
        let page_area = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .children(self.page.clone())
            // Compact windows (< 1360 px): Daru overlays the right side of the page without covering the sidebar or
            // titlebar, and without squashing Dashboard or Addon Browser layouts. `occlude()` blocks pointer hits and
            // scrolling from passing through to the page underneath.
            .when(!chat_docked, |d| {
                d.when_some(chat_view.clone(), |d, chat| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .bottom_0()
                            .w(px(overlay_w))
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(chat),
                    )
                })
            });

        let workspace = div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(sidebar)
            .child(page_area)
            // Wide windows (>= 1360 px): Daru docks in-flow as a side-by-side companion pane.
            .when(chat_docked, |d| {
                d.when_some(chat_view, |d, chat| {
                    d.child(div().flex_none().w(px(CHAT_RAIL_WIDTH)).h_full().min_h_0().child(chat))
                })
            });

        let shell = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(t.background)
            .text_color(t.foreground)
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if dialog::is_open(window, cx) {
                    return;
                }
                let ks = &ev.keystroke;
                if ks.key == "/" && (ks.modifiers.control || ks.modifiers.platform) {
                    this.toggle_chat(window, cx);
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.chat_open && !chat_docked {
                    this.close_chat(cx);
                    cx.stop_propagation();
                } else if ks.key == "escape"
                    && this.active == PageId::Addons
                    && let Some(page) = this.addons_page()
                    && page.update(cx, |p, cx| p.handle_escape(cx))
                {
                    cx.stop_propagation();
                }
            }))
            .child(TitleBar::new(slot, authenticated.then_some(chat_open)))
            .child(workspace)
            // dims the page while a dialog is open, dialogs draw above it
            .children(dialog::backdrop(window, cx))
            .child(icon_cache::frame_marker());
        // Dialogs, sheets and menus come from gpui-kit's `Root`, which wraps this view. Our toasts are a
        // `Root` plugin (`toast::init`) drawn above dialogs and sheets.
        // gpui-kit also draws empty full-window layers over our page, so the inspector would pick those instead of
        // our elements. While picking, we draw the page last to put it back on top. Dialogs and toasts still draw above.
        if window.is_inspector_picking(cx) {
            return deferred(shell).with_priority(0).into_any_element();
        }
        shell.into_any_element()
    }
}

/// Checks for an app update and opens its dialog when there is one. Otherwise opens the Ko-fi dialog when it is due.
fn show_startup_dialogs(window: &mut Window, cx: &mut Context<Shell>) {
    let update_found = app_update_dialog::check(cx);
    cx.spawn_in(window, async move |_, cx| {
        if update_found.await {
            let _ = cx.update(app_update_dialog::open);
        } else if let Ok(due) = cx.update(|_, cx| support_dialog::is_due(cx))
            && due.await
        {
            let _ = cx.update(support_dialog::open);
        }
    })
    .detach();
}

fn with_shell(window: &mut Window, cx: &mut App, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>)) {
    let Some(Some(root)) = window.root::<Root>() else { return };
    let Ok(shell) = root.read(cx).view().clone().downcast::<Shell>() else { return };
    shell.update(cx, |shell, cx| f(shell, window, cx));
}

/// Switches the shell to `id` from anywhere in the app. The page is created fresh.
pub fn navigate(id: PageId, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, window, cx| shell.set_active(id, window, cx));
}

/// Toggles the Daru companion rail (no-op when signed out).
pub fn toggle_chat(window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, window, cx| shell.toggle_chat(window, cx));
}

/// Closes the Daru companion rail if open.
pub fn close_chat(window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, _, cx| shell.close_chat(cx));
}

/// Opens the Daru companion rail with an explicit context and optional prompt (no-op when signed out).
pub fn open_chat_with_context(context: ChatContext, prompt: Option<String>, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, window, cx| shell.open_chat_with_context(context, prompt, window, cx));
}

/// Switches to the Addons page (if needed) and opens the editorial detail view for `manifest`.
pub fn open_catalog_addon(manifest: AddonManifest, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, window, cx| shell.open_catalog_addon(manifest, window, cx));
}

/// Switches to the Addons page (if needed) and opens the detail view of the catalog addon called `name`, once the
/// catalog has loaded. Toasts when the catalog has no such addon.
pub fn open_addon_named(name: String, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |shell, window, cx| shell.open_addon_named(name, window, cx));
}
