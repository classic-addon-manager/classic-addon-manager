//! Addons catalog page: title bar toolbar, list or grid of the remote catalog, and the editorial addon detail view.
mod catalog;
mod detail;
mod item;
mod list;
mod stats;
mod toolbar;

use std::{rc::Rc, sync::Arc};

use cam_core::{
    api::AddonManifest,
    config::{AddonSort, AddonViewMode},
};
use cam_ui::{
    anim::{VIEW_FADE_DURATION, fade_in},
    components::{ScrollArea, ScrollbarAxis, floating::window_area, scrollbar_overlay},
    theme::TokensExt,
    toast,
};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, IntoElement, ListAlignment, ListState, ParentElement, Render,
    Styled, Task, Window, div, list, px,
};

pub(crate) use self::catalog::{ALL_TAG, catalog};
pub(crate) use self::detail::{AddonDetailView, DetailTitleBar};

use self::{
    catalog::CatalogState,
    list::{ListLayout, RetryHandler, Row, Snapshot, grid_columns, render_row, rows as build_rows, static_view},
    toolbar::AddonsToolbar,
};
use crate::{
    state,
    ui::shell::{self, DockedChatWidth, titlebar},
};

/// Width of the app's sidebar, which sits next to the page.
const SIDEBAR_WIDTH: f32 = 220.0;

/// Widest the page content may get for a window of this width: the largest of 640, 768, 1024, 1280 and 1536 px that
/// fits in it. `None` for windows narrower than 640 px, where the content uses the full width.
pub fn container_max_width(viewport: f32) -> Option<f32> {
    [1536.0, 1280.0, 1024.0, 768.0, 640.0].into_iter().find(|bp| viewport >= *bp)
}

/// gpui's `list` drops every cached row height when its width changes but, with `measure_all`, only re-measures after
/// a `reset`. Re-arm the measuring (so the scrollbar keeps showing the full length) and stay where we were.
fn remeasure(list_state: &ListState, rows: usize) {
    let top = list_state.logical_scroll_top();
    list_state.reset(rows);
    list_state.scroll_to(top);
}

/// The filtered order for a catalog revision, filter revision and sort. Kept apart from [`ListView`] so an empty result
/// is cached too while the last populated view stays.
struct Filtered {
    rev: u64,
    filter_rev: u64,
    sort: AddonSort,
    indices: Rc<[usize]>,
}

/// What the virtualized list currently shows, and the inputs it was built from.
struct ListView {
    rev: u64,
    indices: Rc<[usize]>,
    view_mode: AddonViewMode,
    sort: AddonSort,
    cols: usize,
    /// Window width the cached row heights were measured at.
    viewport: f32,
    snapshot: Rc<Snapshot>,
    rows: Rc<Vec<Row>>,
}

pub struct AddonsPage {
    catalog: Entity<CatalogState>,
    toolbar: Entity<AddonsToolbar>,
    detail: Option<Entity<AddonDetailView>>,
    /// Waits for the catalog to open the addon of a deeplink ([`AddonsPage::open_detail_named`]). Replaced by a newer
    /// request and dropped (cancelled) by opening any detail view or leaving the page.
    pending_detail: Option<Task<()>>,
    list_state: ListState,
    filtered: Option<Filtered>,
    view: Option<ListView>,
}

impl AddonsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let catalog = catalog(cx);
        let toolbar = cx.new(|cx| AddonsToolbar::new(catalog.clone(), window, cx));
        titlebar::set_slot(cx, toolbar.clone());
        cx.observe(&catalog, |_, _, cx| cx.notify()).detach();
        cx.observe(&state::preferences(cx), |_, _, cx| cx.notify()).detach();
        cx.observe_global::<DockedChatWidth>(|_, cx| cx.notify()).detach();
        // Fetch the catalog unless it is recent enough
        state::catalog::ensure(cx);
        // Measure every row on the first layout after a reset (cheap for ~100 rows) so the scrollbar thumb reflects the
        // full content height from the start instead of growing as rows come into view. Elements are still only
        // painted for visible rows; render a few hundred px beyond the viewport so scrolling does not pop in.
        let list_state = ListState::new(0, ListAlignment::Top, px(400.0)).measure_all();
        Self { catalog, toolbar, detail: None, pending_detail: None, list_state, filtered: None, view: None }
    }

    /// Opens the editorial detail view for `manifest`, swapping the titlebar slot to the detail breadcrumb bar.
    pub fn open_detail(&mut self, manifest: AddonManifest, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_detail = None;
        let manifest = Arc::new(manifest);
        if let Some(detail) = &self.detail {
            detail.update(cx, |d, cx| d.open_manifest(manifest, window, cx));
        } else {
            let page = cx.entity().downgrade();
            let on_close = Rc::new(move |_window: &mut Window, cx: &mut App| {
                let _ = page.update(cx, |p, cx| p.close_detail(cx));
            });
            let detail = cx.new(|cx| AddonDetailView::new(manifest, on_close, window, cx));
            let title_bar = cx.new(|cx| DetailTitleBar::new(&detail, cx));
            titlebar::set_slot(cx, title_bar);
            self.detail = Some(detail);
        }
        cx.notify();
    }

    /// Opens the detail view for the catalog addon called `name` (from a deeplink): right away when the catalog at hand
    /// lists it, otherwise once the running or a new catalog fetch finished, so an addon published after the cached
    /// catalog is found too. Toasts when the fetched catalog does not list it.
    pub fn open_detail_named(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = state::catalog::current(cx);
        if let Some(manifest) = current.as_deref().and_then(|c| c.manifest(&name)) {
            self.open_detail(manifest.clone(), window, cx);
            return;
        }
        let fetch = state::catalog::fetch_latest(cx);
        self.pending_detail = Some(cx.spawn_in(window, async move |this, cx| {
            let catalog = fetch.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // This runs inside the task itself, which must not cancel itself by dropping its handle.
                if let Some(task) = this.pending_detail.take() {
                    task.detach();
                }
                match catalog.as_deref().map(|c| c.manifest(&name)) {
                    Ok(Some(manifest)) => this.open_detail(manifest.clone(), window, cx),
                    Ok(None) => {
                        log::warn!("Addon link names {name}, which is not in the catalog");
                        toast::error(cx, "Addon not found");
                    }
                    // A failed fetch proves nothing about the addon. The page already shows the catalog error.
                    Err(e) => log::warn!("Addon link for {name} not opened: {e}"),
                }
            });
        }));
    }

    /// Closes the detail view, dropping its entity and restoring the catalog toolbar and previous scroll position.
    /// Also cancels an addon link still waiting for the catalog: going back wins over it.
    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.pending_detail = None;
        if self.detail.take().is_some() {
            titlebar::set_slot(cx, self.toolbar.clone());
            cx.notify();
        }
    }

    /// Handles Escape while the detail view is active: pops one dependency breadcrumb or returns to the catalog.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(detail) = self.detail.clone() else {
            return false;
        };
        if !detail.update(cx, |d, cx| d.pop_history(cx)) {
            self.close_detail(cx);
        }
        true
    }
}

impl Render for AddonsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(detail) = &self.detail {
            return div().flex().flex_col().size_full().min_h_0().child(detail.clone()).into_any_element();
        }

        let t = cx.tokens();
        let prefs = state::preferences(cx).read(cx);
        let (view_mode, sort) = (prefs.addon_view_mode, prefs.addon_sort);

        // Content width: the page area (window minus sidebar and any docked Daru rail) capped by
        // `container_max_width`, minus 16 px of padding on each side. The grid column count follows from it.
        let viewport: f32 = window_area(window).size.width.into();
        let docked = shell::docked_chat_width(cx);
        let page_width = (viewport - SIDEBAR_WIDTH - docked).max(0.0);
        let container_bp = container_max_width(page_width + SIDEBAR_WIDTH);
        let container = container_bp.map_or(page_width, |max| page_width.min(max));
        let content_width = (container - 32.0).max(0.0);
        let cols = grid_columns(content_width);
        let layout = ListLayout { view_mode, cols, tags_width: item::tags_col_width(content_width) };

        let page = cx.entity().downgrade();
        let on_open: item::OpenHandler = Rc::new(move |manifest, window, cx| {
            let _ = page.update(cx, |p, cx| p.open_detail(manifest, window, cx));
        });
        let on_retry: RetryHandler = Rc::new(|_, cx| state::catalog::refresh(cx).detach());

        let state = self.catalog.read(cx);
        // Filtering and sorting only change with the catalog, the search text, the tag and the sort order.
        let (rev, filter_rev) = (state.rev, state.filter_rev());
        let filtered = match self.filtered.take() {
            Some(f) if f.rev == rev && f.filter_rev == filter_rev && f.sort == sort => f,
            _ => {
                let indices = state.filtered_indices(sort);
                // An unchanged result shares the shown slice, so later draws compare it by identity.
                let indices = match &self.view {
                    Some(v) if *v.indices == *indices => v.indices.clone(),
                    _ => indices.into(),
                };
                Filtered { rev, filter_rev, sort, indices }
            }
        };
        let indices = self.filtered.insert(filtered).indices.clone();

        // skeletons / error / "no addons": small, not worth virtualizing
        if let Some(content) = static_view(state, indices.is_empty(), layout, sort, &on_retry, &t) {
            return div()
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .child(ScrollArea::new("addons-scroll").flex_1().min_h_0().child(
                    div().flex().justify_center().w_full().child(
                        div().w_full().when_some(container_bp, |d, max| d.max_w(px(max))).px(px(16.0)).child(content),
                    ),
                ))
                .into_any_element();
        }

        // Rebuild the row model only when its inputs changed; reset the list (scroll to top, re-measure) only when
        // the rows themselves differ, so a background reload with the same result keeps the scroll position.
        let fresh = self.view.as_ref().is_some_and(|v| {
            v.rev == state.rev && v.view_mode == view_mode && v.sort == sort && v.cols == cols && v.indices == indices
        });
        let width_changed = self.view.as_ref().is_some_and(|v| v.viewport != page_width);
        if !fresh {
            let snapshot = Rc::new(Snapshot::build(state, &indices, sort));
            let rows = Rc::new(build_rows(&snapshot, view_mode, cols));
            // A new order starts from the top even when the layout is the same.
            let resorted = self.view.as_ref().is_some_and(|v| v.sort != sort);
            if resorted || self.view.as_ref().map(|v| &*v.rows) != Some(&*rows) {
                self.list_state.reset(rows.len());
            } else if width_changed {
                remeasure(&self.list_state, rows.len());
            }
            self.view =
                Some(ListView { rev: state.rev, indices, view_mode, sort, cols, viewport: page_width, snapshot, rows });
        } else if width_changed && let Some(v) = self.view.as_mut() {
            v.viewport = page_width;
            remeasure(&self.list_state, v.rows.len());
        }
        let view = self.view.as_ref().expect("list view was just built");
        let (snapshot, rows) = (view.snapshot.clone(), view.rows.clone());

        let rows_list = list(self.list_state.clone(), move |ix, _window, cx| {
            render_row(rows[ix], &snapshot, layout, &on_open, &on_retry, cx)
        })
        .size_full();
        let key = ElementId::from(("addon-list", view_mode as usize));

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div().flex().justify_center().size_full().child(
                            div()
                                .w_full()
                                .h_full()
                                .when_some(container_bp, |d, max| d.max_w(px(max)))
                                .px(px(16.0))
                                .child(fade_in(div().size_full().child(rows_list), key, VIEW_FADE_DURATION)),
                        ),
                    )
                    .child(scrollbar_overlay("addons-scrollbar", &self.list_state, ScrollbarAxis::Vertical)),
            )
            .into_any_element()
    }
}

use gpui_kit::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_breakpoints() {
        assert_eq!(container_max_width(500.0), None);
        assert_eq!(container_max_width(640.0), Some(640.0));
        assert_eq!(container_max_width(985.0), Some(768.0));
        assert_eq!(container_max_width(1024.0), Some(1024.0));
        assert_eq!(container_max_width(1400.0), Some(1280.0));
        assert_eq!(container_max_width(2000.0), Some(1536.0));
    }

    #[test]
    fn grid_columns_follow_auto_fill() {
        // 985px window: 768px container, 32px padding => 736px => 3 columns of >= 220px with 12px gaps
        assert_eq!(grid_columns(736.0), 3);
        assert_eq!(grid_columns(220.0), 1);
        assert_eq!(grid_columns(451.0), 1);
        assert_eq!(grid_columns(452.0), 2);
        assert_eq!(grid_columns(0.0), 1);
    }

    #[test]
    fn tags_column_scales_with_list_width() {
        assert_eq!(item::tags_col_width(500.0), item::COL_TAGS_MIN);
        assert_eq!(item::tags_col_width(736.0), 184.0);
        assert_eq!(item::tags_col_width(1200.0), item::COL_TAGS_MAX);
    }
}
