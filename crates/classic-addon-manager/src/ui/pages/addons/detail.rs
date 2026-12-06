//! Editorial full-canvas detail view for a catalog addon: ambient hero with optional banner, breadcrumb back-stack
//! across dependencies, inline rating / Ask Daru / install controls, and a tabbed body (Overview, What's New,
//! Dependencies, Safety).
//!
//! Designed for low allocation overhead: the active manifest and dependency history are shared via `Arc<AddonManifest>`,
//! external URLs are computed once per manifest switch, and only the active tab's element tree is constructed on render.
use std::{
    collections::HashSet,
    rc::Rc,
    sync::{Arc, Weak},
    time::Duration,
};

use cam_core::{
    addon::{
        Addon, DependencyInfo, DependencyResolutionResult, InstallError, InstallProgress, resolve_dependencies_with,
    },
    api::{API_URL, AddonManifest, AddonSafety, SafetyStatus, SafetyVerdict, encode_uri_component},
};
use cam_ui::{
    anim::{VIEW_FADE_DURATION, fade_in},
    components::{
        Button, ButtonSize, ButtonVariant, Readme, ScrollbarAxis, Skeleton,
        alert_dialog::{self, AlertSpec},
        floating::window_area,
        scrollbar_overlay,
    },
    icons,
    theme::{Tokens, TokensExt, Tw, TwText, alpha, radius, shadow_lg_tinted, shadow_md, tw},
    toast::{self, Toast},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClipboardItem, Context, ElementId, Entity,
    FocusHandle, Focusable, FontWeight, ImageAssetLoader, ImageSource, InteractiveElement as _, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, RenderImage, Resource, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Task, WeakEntity, Window, div,
    ease_out_quint, img, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, relative,
};

use super::stats::{SafetyTone, compact_number, like_ring_icon, ring_color, safety_notice, tag_badge};
use crate::{
    state::{
        self, Load, Operation,
        catalog::{self, Catalog},
        queries::LatestRelease,
        ratings::RatingModel,
        tasks::error_message,
    },
    ui::{
        addon_icon::{AddonIcon, AddonIconSize},
        chat::ChatContext,
        dependency_notify::notify_dependency_result,
        format::{days_ago, format_to_local_date},
        pages::dashboard,
        rating_buttons::RatingButtons,
        shell::{self, DockedChatWidth, titlebar::NoDrag as _},
    },
};

const RECENT_RELEASE_DAYS: i64 = 14;
const SHOW_SCROLL_TOP_AFTER: f32 = 240.0;
const CONTENT_MAX_WIDTH: f32 = 1024.0;
const CONTENT_PADDING_X: f32 = 28.0;
const BANNER_HEIGHT: f32 = 180.0;
const SHARE_COPIED_DURATION: Duration = Duration::from_secs(2);
/// Every state of the main action (Install, Update, Uninstall, progress) is at least this wide, so switching between
/// them doesn't shift the buttons to its left. Fits `Downloading 100%`.
const ACTION_MIN_WIDTH: f32 = 144.0;

/// Callback that closes the detail view and returns to the catalog list.
pub type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Active tab of the editorial detail page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Overview,
    Changelog,
    Dependencies,
    Safety,
}

impl DetailTab {
    const ALL: [Self; 4] = [Self::Overview, Self::Changelog, Self::Dependencies, Self::Safety];

    const fn id(self) -> &'static str {
        match self {
            Self::Overview => "detail-tab-overview",
            Self::Changelog => "detail-tab-changelog",
            Self::Dependencies => "detail-tab-dependencies",
            Self::Safety => "detail-tab-safety",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Changelog => "What's New",
            Self::Dependencies => "Dependencies",
            Self::Safety => "Safety",
        }
    }
}

/// Text of the changelog block.
pub fn changelog_text(release: &Load<LatestRelease>) -> SharedString {
    match release {
        Load::Idle | Load::Pending => SharedString::default(),
        Load::Failed(_) => SharedString::new_static("Error loading change log"),
        Load::Ready(r) if r.body.is_empty() => SharedString::new_static("No change log was provided"),
        Load::Ready(r) => r.body.clone(),
    }
}

/// Text of the overview README section: the README when it loaded and is not empty, otherwise the manifest description,
/// otherwise "No description provided."
pub fn readme_text(readme: &Load<Option<SharedString>>, manifest: &AddonManifest) -> SharedString {
    match readme {
        Load::Ready(Some(text)) if !text.is_empty() => text.clone(),
        _ if !manifest.description.is_empty() => manifest.description.as_str().into(),
        _ => SharedString::new_static("No description provided."),
    }
}

/// Toast text for an install that failed before the store recorded a per-addon result.
pub fn install_error_message(manifest: &AddonManifest, error: &anyhow::Error) -> String {
    if InstallError::from_error(error) == InstallError::NoRelease {
        format!("No release found for {}", manifest.name)
    } else {
        format!("Failed to install {}: {}", manifest.alias, error_message(error))
    }
}

/// Button text and fill for a running install: `Downloading 49%`, then `Installing 30%` while files are extracted, or
/// `LibCommon 49%` for a dependency. `None` between the download and the extraction.
pub fn progress_label(addon_name: &str, progress: &InstallProgress) -> Option<(String, f32)> {
    let fraction = progress.fraction()?;
    let percent = (fraction * 100.0).floor() as u32;
    let label = if progress.name != addon_name {
        format!("{} {percent}%", progress.alias)
    } else if progress.verified {
        format!("Installing {percent}%")
    } else {
        format!("Downloading {percent}%")
    };
    Some((label, fraction as f32))
}

/// Message copied to the clipboard by the title-bar Share pill: the addon's page on the server
/// (`<API_URL>/addon/<name>`), which offers to open it in the app through a `classicaddonmanager://addon/` link.
pub fn share_message(manifest: &AddonManifest) -> String {
    format!(
        "Check out {} on Classic Addon Manager - {API_URL}/addon/{}",
        manifest.alias,
        encode_uri_component(&manifest.name)
    )
}

/// Precomputed external URLs for a manifest so `render` never allocates URL strings per frame.
struct ManifestUrls {
    banner: Option<SharedString>,
    github: Option<SharedString>,
    issues: Option<SharedString>,
    kofi: Option<SharedString>,
}

impl ManifestUrls {
    fn from_manifest(m: &AddonManifest) -> Self {
        let has_repo = !m.repo.is_empty();
        Self {
            banner: (has_repo && !m.branch.is_empty())
                .then(|| format!("https://raw.githubusercontent.com/{}/{}/banner.png", m.repo, m.branch).into()),
            github: has_repo.then(|| format!("https://github.com/{}", m.repo).into()),
            issues: has_repo.then(|| format!("https://github.com/{}/issues/new", m.repo).into()),
            kofi: m.kofi.as_deref().filter(|k| !k.is_empty()).map(|k| format!("https://ko-fi.com/{k}").into()),
        }
    }
}

/// The dependency tree of the shown addon and the catalog and installed list it was resolved against.
struct ResolvedDependencies {
    catalog: Arc<Catalog>,
    installed: Arc<Vec<Addon>>,
    result: Rc<DependencyResolutionResult>,
}

pub struct AddonDetailView {
    manifest: Arc<AddonManifest>,
    /// Stack of previously visited addons when drilling into dependencies.
    history: Vec<Arc<AddonManifest>>,
    /// README query key of `manifest`: its repo and branch.
    readme_key: (String, String),
    urls: ManifestUrls,
    active_tab: DetailTab,
    focus: FocusHandle,
    rating: Entity<RatingModel>,
    _rating_sub: Subscription,
    _subs: Vec<Subscription>,
    scroll: ScrollHandle,
    show_scroll_top: bool,
    dependencies: Option<ResolvedDependencies>,
    on_close: CloseHandler,
}

impl Focusable for AddonDetailView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AddonDetailView {
    pub fn new(
        manifest: Arc<AddonManifest>,
        on_close: CloseHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rating = cx.new(|cx| RatingModel::new(manifest.name.clone(), manifest.alias.clone(), true, cx));
        let rating_sub = cx.observe(&rating, |_, _, cx| cx.notify());
        let subs = vec![
            cx.observe(&state::queries::release(cx), |_, _, cx| cx.notify()),
            cx.observe(&state::queries::readme(cx), |_, _, cx| cx.notify()),
            cx.observe(&state::catalog(cx), |_, _, cx| cx.notify()),
            cx.observe(&state::addons(cx), |_, _, cx| cx.notify()),
            cx.observe(&state::user(cx), |_, _, cx| cx.notify()),
        ];
        let readme_key = (manifest.repo.clone(), manifest.branch.clone());
        let urls = ManifestUrls::from_manifest(&manifest);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            manifest,
            history: Vec::new(),
            readme_key,
            urls,
            active_tab: DetailTab::Overview,
            focus,
            rating,
            _rating_sub: rating_sub,
            _subs: subs,
            scroll: ScrollHandle::default(),
            show_scroll_top: false,
            dependencies: None,
            on_close,
        };
        this.start_queries(cx);
        this
    }

    /// Replaces the currently shown addon from an external entry point (e.g. clicking another addon in Daru chat),
    /// resetting the dependency breadcrumb stack.
    pub fn open_manifest(&mut self, manifest: Arc<AddonManifest>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.manifest.name == manifest.name {
            return;
        }
        self.history.clear();
        self.switch_manifest(manifest, cx);
    }

    /// Drills into a dependency addon, pushing the current manifest onto the back stack.
    fn push_manifest(&mut self, manifest: Arc<AddonManifest>, cx: &mut Context<Self>) {
        if self.manifest.name == manifest.name {
            return;
        }
        self.history.push(Arc::clone(&self.manifest));
        self.switch_manifest(manifest, cx);
    }

    /// Pops one entry from the dependency stack, returning `true` if a previous addon was restored.
    pub fn pop_history(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(previous) = self.history.pop() else {
            return false;
        };
        self.switch_manifest(previous, cx);
        true
    }

    /// Pops one entry from the dependency stack, or closes the detail view back to the catalog when at the root.
    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pop_history(cx) {
            (self.on_close)(window, cx);
        }
    }

    fn switch_manifest(&mut self, manifest: Arc<AddonManifest>, cx: &mut Context<Self>) {
        self.rating = cx.new(|cx| RatingModel::new(manifest.name.clone(), manifest.alias.clone(), true, cx));
        self._rating_sub = cx.observe(&self.rating, |_, _, cx| cx.notify());
        self.readme_key = (manifest.repo.clone(), manifest.branch.clone());
        self.urls = ManifestUrls::from_manifest(&manifest);
        self.manifest = manifest;
        self.active_tab = DetailTab::Overview;
        self.dependencies = None;
        self.show_scroll_top = false;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.start_queries(cx);
        cx.notify();
    }

    /// Starts the release, README and catalog lookups of the shown addon. A failed release or dependency lookup is
    /// toasted here, while the addon is still shown, so list hover prefetching stays silent. A release the server
    /// doesn't have is not a failure: the install button says so.
    fn start_queries(&mut self, cx: &mut Context<Self>) {
        let manifest = Arc::clone(&self.manifest);
        let release = state::queries::release(cx).update(cx, |q, cx| q.fetch(manifest.name.clone(), cx));
        if !manifest.repo.is_empty() {
            let key = self.readme_key.clone();
            state::queries::readme(cx).update(cx, |q, cx| q.ensure(key, cx));
        }
        let catalog = (!manifest.dependencies.is_empty()).then(|| catalog::fetch(cx));
        cx.spawn(async move |this, cx| {
            let release_failed = release.await.err().is_some_and(|e| !e.is_not_found());
            let catalog = match catalog {
                Some(task) => Some(task.await),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                if this.manifest.name != manifest.name {
                    return;
                }
                if release_failed {
                    toast::show(
                        cx,
                        Toast::new("Error", format!("Failed to fetch release information for {}", manifest.name))
                            .icon(icons::TRIANGLE_ALERT),
                    );
                }
                match catalog {
                    None => {}
                    Some(Err(_)) => {
                        toast::show(
                            cx,
                            Toast::new("Error", format!("Failed to resolve dependencies for {}", manifest.name))
                                .icon(icons::TRIANGLE_ALERT),
                        );
                    }
                    Some(Ok(catalog)) => {
                        let installed = installed_names(cx);
                        let errors = resolve_dependencies_with(&manifest, catalog.addons(), &installed).errors;
                        if let Some(first) = errors.first() {
                            log::warn!("Dependency resolution errors: {errors:?}");
                            toast::show(
                                cx,
                                Toast::new("Dependency resolution warning", first.clone()).icon(icons::TRIANGLE_ALERT),
                            );
                        }
                    }
                }
            });
        })
        .detach();
    }

    fn release<'a>(&self, cx: &'a App) -> &'a Load<LatestRelease> {
        state::queries::release(cx).read(cx).get(&self.manifest.name)
    }

    fn readme<'a>(&self, cx: &'a App) -> &'a Load<Option<SharedString>> {
        state::queries::readme(cx).read(cx).get(&self.readme_key)
    }

    /// The dependency tree against the catalog and the installed addons, `Idle` for an addon without dependencies.
    /// Resolved again only when the shown addon, the catalog or the installed list changed.
    fn dependencies(&mut self, cx: &App) -> Load<Rc<DependencyResolutionResult>> {
        if self.manifest.dependencies.is_empty() {
            return Load::Idle;
        }
        catalog::load(cx).as_ref().map(|catalog| {
            let installed = &state::addons(cx).read(cx).installed_addons;
            if let Some(d) = &self.dependencies
                && Arc::ptr_eq(&d.catalog, catalog)
                && Arc::ptr_eq(&d.installed, installed)
            {
                return d.result.clone();
            }
            let names = installed.iter().map(|a| a.name.clone()).collect();
            let result = Rc::new(resolve_dependencies_with(&self.manifest, catalog.addons(), &names));
            self.dependencies = Some(ResolvedDependencies {
                catalog: Arc::clone(catalog),
                installed: Arc::clone(installed),
                result: Rc::clone(&result),
            });
            result
        })
    }

    fn installed(&self, cx: &App) -> bool {
        state::addons(cx).read(cx).is_installed(&self.manifest.name)
    }

    fn operation<'a>(&self, cx: &'a App) -> Option<&'a Operation> {
        state::addons(cx).read(cx).operation(&self.manifest.name)
    }

    fn is_processing(&self, cx: &App) -> bool {
        self.operation(cx).is_some()
    }

    // -- install / uninstall -------------------------------------------------------------------------------

    fn install(&mut self, cx: &mut Context<Self>) {
        if self.is_processing(cx) {
            return;
        }
        let manifest = Arc::clone(&self.manifest);
        let install =
            state::addons(cx).update(cx, |store, cx| store.install((*manifest).clone(), "latest".to_string(), cx));
        cx.spawn(async move |_, cx| {
            let res = install.await;
            cx.update(|cx| match res {
                Err(e) => {
                    state::log_failure(&format!("Installing {} failed:", manifest.name), &e);
                    let message = install_error_message(&manifest, &e);
                    toast::show(cx, Toast::new("Error", message).icon(icons::TRIANGLE_ALERT));
                }
                Ok(result) => {
                    if !notify_dependency_result(&result, &format!("Failed to install {}", manifest.alias), cx) {
                        return;
                    }
                    let message = format!("{} was installed successfully.", manifest.alias);
                    toast::show(cx, Toast::new("Addon installed", message));
                }
            })
        })
        .detach();
    }

    fn uninstall(&mut self, cx: &mut Context<Self>) {
        if self.is_processing(cx) {
            return;
        }
        let manifest = Arc::clone(&self.manifest);
        let uninstall = state::addons(cx).update(cx, |store, cx| store.uninstall(manifest.name.clone(), cx));
        cx.spawn(async move |_, cx| {
            let res = uninstall.await;
            cx.update(|cx| match res {
                Ok(()) => {
                    toast::show(cx, Toast::new("Uninstalled", format!("{} uninstalled successfully", manifest.alias)));
                }
                Err(e) => {
                    log::error!("Uninstalling {} failed: {e:#}", manifest.name);
                    toast::show(
                        cx,
                        Toast::new("Error", format!("Failed to uninstall {}: {}", manifest.alias, error_message(&e)))
                            .icon(icons::TRIANGLE_ALERT),
                    );
                }
            })
        })
        .detach();
    }

    fn confirm_uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        alert_dialog::confirm(
            window,
            cx,
            AlertSpec::new(
                format!("Uninstall {}?", self.manifest.alias),
                "This deletes its folder from your game's Addon folder, along with anything it saved there. You can \
                 install it again from the catalog.",
            )
            .confirm_label("Uninstall")
            .destructive(true)
            .on_confirm(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.uninstall(cx));
            }),
        );
    }

    fn sync_scroll_top(&mut self, cx: &mut Context<Self>) {
        let y: f32 = (-self.scroll.offset().y).into();
        let visible = y > SHOW_SCROLL_TOP_AFTER;
        if visible != self.show_scroll_top {
            self.show_scroll_top = visible;
            cx.notify();
        }
    }

    fn banner_image(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<(SharedString, Arc<RenderImage>)> {
        let url = self.urls.banner.as_ref()?;
        let loaded = window.use_asset::<ImageAssetLoader>(&Resource::Uri(url.clone().into()), cx);
        loaded.and_then(Result::ok).map(|img| (url.clone(), img))
    }

    // -- rendering sections --------------------------------------------------------------------------------

    fn render_hero(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        t: &Tokens,
        release: &Load<LatestRelease>,
        deps: &Load<Rc<DependencyResolutionResult>>,
        installed: bool,
    ) -> AnyElement {
        let manifest = &self.manifest;
        let banner = self.banner_image(window, cx);
        let has_banner = banner.is_some();
        let icon_url = crate::ui::addon_icon::addon_icon_url(manifest.icon.as_deref(), None, None, false);
        let authenticated = state::user(cx).read(cx).is_authenticated();
        // An installed copy shows its own version, so an outdated one doesn't read as the latest.
        let version: Option<SharedString> = state::addons(cx)
            .read(cx)
            .installed_addons
            .iter()
            .find(|a| a.name == manifest.name && a.is_managed && !a.version.is_empty())
            .map(|a| a.version.clone().into())
            .or_else(|| release.ready().map(|r| r.tag_name.clone()));

        let is_recent_release =
            release.ready().and_then(|r| r.published_at).is_some_and(|dt| days_ago(&dt) < RECENT_RELEASE_DAYS);
        let dep_count = deps.ready().map_or(manifest.dependencies.len(), |r| r.dependencies.len());
        // Only scripts that need a look alert on the tab, reviewed-safe ones get the Overview notice alone.
        let safety_alert =
            safety_notice(manifest.safety.as_ref()).map(|(tone, _)| tone).filter(|tone| *tone != SafetyTone::Safe);

        let banner_backdrop = match banner {
            Some((url, image)) => div()
                .relative()
                .w_full()
                .h(px(BANNER_HEIGHT))
                .overflow_hidden()
                .child(img(ImageSource::Render(image)).absolute().inset_0().size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.0,
                    linear_color_stop(alpha(t.background, 0.2), 0.0),
                    linear_color_stop(t.background, 1.0),
                )))
                .with_animation(
                    ElementId::Name(format!("editorial-banner-{url}").into()),
                    Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()),
                    |el, delta| el.opacity(delta),
                )
                .into_any_element(),
            None => div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(176.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(alpha(t.primary, 0.09), 0.0),
                    linear_color_stop(alpha(t.background, 0.0), 1.0),
                ))
                .into_any_element(),
        };

        let fg = t.foreground;
        let muted = t.muted_foreground;
        let primary = t.primary;

        // Identity stays clean (icon, title + version, author + Ko-fi link), telemetry and tags get their own
        // full-width strip below so they never cramp or wrap awkwardly on the default window width.
        let identity = div()
            .flex()
            .items_center()
            .gap(px(16.0))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .rounded(radius::XL)
                    .shadow(shadow_lg_tinted(alpha(gpui_kit::black(), 0.35)))
                    .child(AddonIcon::new(&manifest.alias, icon_url).size(AddonIconSize::Lg))
                    .when(installed, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(-4.0))
                                .right(px(-4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(20.0))
                                .rounded_full()
                                .border_2()
                                .border_color(t.background)
                                .bg(tw(Tw::Green, 500))
                                .text_color(t.background)
                                .child(Icon::new(icons::CHECK_HEAVY).size(px(10.0))),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_2xl_tw()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(manifest.alias.clone()),
                            )
                            .children(version.map(|version| {
                                div()
                                    .flex_none()
                                    .rounded(radius::MD)
                                    .border_1()
                                    .border_color(alpha(primary, 0.25))
                                    .bg(alpha(primary, 0.12))
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .font_mono_tw()
                                    .text_xs_tw()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(primary)
                                    .child(version)
                            })),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_sm_tw()
                            .text_color(muted)
                            .child("by")
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(manifest.author.clone()),
                            )
                            .when_some(self.urls.kofi.clone(), |d, url| {
                                d.child(div().mx(px(4.0)).text_color(alpha(muted, 0.6)).child("·")).child(
                                    div()
                                        .id("detail-kofi")
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(5.0))
                                        .cursor_pointer()
                                        .hover(move |s| s.text_color(fg))
                                        .on_click(move |_, _, cx| cx.open_url(&url))
                                        .child(Icon::new(icons::HEART).size(px(13.0)).text_color(primary))
                                        .child("Buy a coffee"),
                                )
                            }),
                    ),
            );

        // Full-width telemetry strip: downloads, liked %, updated date, then the tags after a divider
        let downloads_label = if manifest.downloads == 1 {
            SharedString::new_static("1 download")
        } else {
            format!("{} downloads", compact_number(manifest.downloads)).into()
        };
        let updated_text: Option<SharedString> =
            release.ready().and_then(|r| r.published_at).map(|dt| format_to_local_date(&dt, true).into());

        let stat_strip =
            div()
                .mt(px(16.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(20.0))
                .gap_y(px(8.0))
                .text_xs_tw()
                .child(stat_chip(icons::DOWNLOAD, muted, downloads_label, fg))
                .when_some(manifest.like_percent, |d, pct| {
                    let pct_i64 = i64::from(pct);
                    let color = ring_color(pct_i64);
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .whitespace_nowrap()
                            .text_color(color)
                            .child(like_ring_icon(pct_i64, t))
                            .child(format!("{pct}% liked")),
                    )
                })
                .when_some(updated_text, |d, date| {
                    d.child(stat_chip(icons::CALENDAR_DAYS, muted, format!("Updated {date}"), muted))
                })
                .when(release.is_pending(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(Icon::new(icons::CALENDAR_DAYS).size(px(13.0)).text_color(muted))
                            .child(Skeleton::new().h(px(12.0)).w(px(84.0))),
                    )
                })
                .when(!manifest.tags.is_empty(), |d| {
                    d.child(div().w(px(1.0)).h(px(14.0)).bg(t.border)).child(
                        div().flex().flex_wrap().items_center().gap(px(6.0)).children(
                            manifest.tags.iter().map(|tag| tag_badge(tag).px(px(8.0)).py(px(1.0)).text_xs_tw()),
                        ),
                    )
                });

        // Action cluster: Rating + Ask Daru + Install/Uninstall/Progress
        let actions = self.render_action_cluster(cx, t, release, installed, authenticated);

        // Horizontal tab bar anchored to the bottom of the hero (hide Dependencies when there are none)
        let tab_bar = div().mt(px(18.0)).flex().items_center().gap(px(20.0)).children(
            DetailTab::ALL.into_iter().filter(move |tab| *tab != DetailTab::Dependencies || dep_count > 0).map(|tab| {
                let active = self.active_tab == tab;
                let border_color = if active { primary } else { gpui_kit::transparent_black() };
                let label_color = if active { fg } else { muted };
                div()
                    .id(tab.id())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .pb(px(11.0))
                    .border_b_2()
                    .border_color(border_color)
                    .text_sm_tw()
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .text_color(label_color)
                    .cursor_pointer()
                    .when(!active, |d| d.hover(move |s| s.text_color(fg)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.active_tab != tab {
                            this.active_tab = tab;
                            cx.notify();
                        }
                    }))
                    .child(tab.label())
                    .when(tab == DetailTab::Changelog && is_recent_release, |d| {
                        d.child(div().size(px(6.0)).rounded_full().bg(primary))
                    })
                    .when(tab == DetailTab::Dependencies && dep_count > 0, |d| {
                        d.child(
                            div()
                                .rounded_full()
                                .bg(alpha(t.muted, 0.8))
                                .px(px(6.0))
                                .py(px(1.0))
                                .font_mono_tw()
                                .text_px_tw(10.0)
                                .text_color(muted)
                                .child(dep_count.to_string()),
                        )
                    })
                    .when_some(safety_alert.filter(|_| tab == DetailTab::Safety), |d, tone| {
                        d.child(Icon::new(icons::TRIANGLE_ALERT).size(px(13.0)).text_color(tw(tone.hue(), 400)))
                    })
                    .test_support()
            }),
        );

        div()
            .relative()
            .w_full()
            .border_b_1()
            .border_color(alpha(t.border, 0.7))
            .bg(alpha(t.card, 0.35))
            .child(banner_backdrop)
            .child(
                div().flex().justify_center().w_full().child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(CONTENT_MAX_WIDTH))
                        .px(px(CONTENT_PADDING_X))
                        .pt(if has_banner { px(0.0) } else { px(28.0) })
                        .when(has_banner, |d| d.mt(px(-64.0)))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(16.0))
                                .child(identity)
                                .child(actions),
                        )
                        .child(stat_strip)
                        .child(tab_bar),
                ),
            )
            .into_any_element()
    }

    fn render_action_cluster(
        &self,
        cx: &mut Context<Self>,
        t: &Tokens,
        release: &Load<LatestRelease>,
        installed: bool,
        authenticated: bool,
    ) -> AnyElement {
        let rating = self.rating.read(cx);
        let rating_disabled = rating.busy(cx);
        let rating_value = i32::from(rating.rating(cx));
        let model = self.rating.clone();

        let processing = self.is_processing(cx);
        let progress =
            self.operation(cx).and_then(|op| op.progress.as_ref()).and_then(|p| progress_label(&self.manifest.name, p));

        let ask_manifest = Arc::clone(&self.manifest);

        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                RatingButtons::new("detail-rating")
                    .segmented(true)
                    .rating(rating_value)
                    .disabled(rating_disabled)
                    .on_rate(move |value, _window, cx| model.update(cx, |m, cx| m.rate(value, cx))),
            )
            .when(authenticated, |d| {
                d.child(
                    Button::new("detail-ask-daru")
                        .variant(ButtonVariant::Outline)
                        .size(ButtonSize::Sm)
                        .icon(icons::MESSAGE_CIRCLE_QUESTION_MARK)
                        .label("Ask Daru")
                        .on_click(move |_, window, cx| {
                            shell::open_chat_with_context(
                                ChatContext::for_catalog_addon(&ask_manifest),
                                None,
                                window,
                                cx,
                            );
                        }),
                )
            })
            .child(match progress {
                Some((label, fraction)) => div()
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .h(px(32.0))
                    .min_w(px(ACTION_MIN_WIDTH))
                    .px(px(12.0))
                    .overflow_hidden()
                    .rounded(radius::MD)
                    .border_1()
                    .border_color(alpha(t.primary, 0.4))
                    .bg(alpha(t.primary, 0.15))
                    .text_sm_tw()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.primary)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(fraction))
                            .rounded(radius::MD - px(1.0))
                            .bg(alpha(t.primary, 0.45)),
                    )
                    .child(div().relative().whitespace_nowrap().child(SharedString::from(label)))
                    .into_any_element(),
                None if installed => self.render_installed_control(cx, processing),
                None => self.render_install_control(cx, release, processing),
            })
            .into_any_element()
    }

    /// Not installed: Install, or why it can't be yet. A release the server doesn't have reads differently from one
    /// that failed to load, which offers a retry.
    fn render_install_control(
        &self,
        cx: &mut Context<Self>,
        release: &Load<LatestRelease>,
        processing: bool,
    ) -> AnyElement {
        let button = Button::new("detail-install").size(ButtonSize::Sm).min_w(px(ACTION_MIN_WIDTH));
        let button = match release {
            Load::Ready(_) if processing => button.loading(true).label("Installing…"),
            Load::Ready(_) => {
                button.icon(icons::DOWNLOAD).label("Install").on_click(cx.listener(|this, _, _, cx| this.install(cx)))
            }
            Load::Idle | Load::Pending => button.loading(true).label("Checking…"),
            Load::Failed(e) if e.is_not_found() => button.disabled(true).label("No release yet"),
            Load::Failed(_) => button.variant(ButtonVariant::Outline).icon(icons::REFRESH_CW).label("Retry").on_click(
                cx.listener(|this, _, _, cx| {
                    let name = this.manifest.name.clone();
                    state::queries::release(cx).update(cx, |q, cx| q.ensure(name, cx));
                }),
            ),
        };
        button.into_any_element()
    }

    /// Installed: "Update to …" when the last update check found a newer release, else an outline "Uninstall" that
    /// asks first. One control at a time, so uninstalling an outdated addon goes through the Dashboard.
    fn render_installed_control(&self, cx: &mut Context<Self>, processing: bool) -> AnyElement {
        let button = match dashboard::available_update(&self.manifest.name, cx) {
            Some((_, release)) => Button::new("detail-update")
                .icon(icons::DOWNLOAD)
                .label(format!("Update to {}", release.tag_name))
                .on_click(cx.listener(|this, _, window, cx| dashboard::open_update(&this.manifest.name, window, cx))),
            None => Button::new("detail-uninstall")
                .variant(ButtonVariant::Outline)
                .icon(icons::TRASH_2)
                .label("Uninstall")
                .on_click(cx.listener(|this, _, window, cx| this.confirm_uninstall(window, cx))),
        };
        button.size(ButtonSize::Sm).min_w(px(ACTION_MIN_WIDTH)).loading(processing).into_any_element()
    }

    /// Every release known to ship scripts gets a notice on the Overview tab, toned by its review. A release with
    /// none, or not scanned yet, gets none.
    fn render_safety_notice_card(&self, cx: &mut Context<Self>, t: &Tokens, authenticated: bool) -> Option<AnyElement> {
        let (tone, body) = safety_notice(self.manifest.safety.as_ref())?;
        let hue = tone.hue();
        let color = tw(hue, 400);
        let ask_manifest = Arc::clone(&self.manifest);
        let ask_prompt = format!("What does the safety notice on {} mean for me?", self.manifest.alias);

        let card = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(radius::XL)
            .border_1()
            .border_color(alpha(color, 0.34))
            .bg(alpha(color, 0.09))
            .p(px(16.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(div().mt(px(2.0)).flex_none().text_color(color).child(Icon::new(tone.icon()).size(px(16.0))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs_tw()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tw(hue, 200))
                                    .child("Safety Notice"),
                            )
                            .child(div().mt(px(4.0)).text_sm_tw().text_color(alpha(t.foreground, 0.9)).child(body)),
                    ),
            )
            .child(
                div()
                    .pl(px(28.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .when(authenticated, |d| {
                        d.child(
                            Button::new("detail-safety-notice-ask-daru")
                                .variant(ButtonVariant::Outline)
                                .size(ButtonSize::Sm)
                                .icon(icons::MESSAGE_CIRCLE_QUESTION_MARK)
                                .label("Ask Daru about it")
                                .on_click(move |_, window, cx| {
                                    shell::open_chat_with_context(
                                        ChatContext::for_catalog_addon(&ask_manifest),
                                        Some(ask_prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                        )
                    })
                    .child(
                        Button::new("detail-safety-notice-open-safety")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .label("View Safety tab")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_tab = DetailTab::Safety;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();
        Some(card)
    }

    /// The moderator's safety review of the latest release's scripts, or that it ships none.
    fn render_safety_card(&self, t: &Tokens) -> AnyElement {
        let safety = self.manifest.safety.as_ref();
        let (green, amber, rose) = (tw(Tw::Green, 400), tw(Tw::Amber, 400), tw(Tw::Rose, 400));
        let (color, icon, title, body) = match safety_card_kind(safety) {
            SafetyCardKind::NoScripts => (
                green,
                icons::CIRCLE_CHECK,
                "No External Scripts",
                "The latest release ships no scripts or executables that run outside the game.".to_owned(),
            ),
            SafetyCardKind::Unscanned => (
                t.muted_foreground,
                icons::CLOCK,
                "Safety Scan Pending",
                "The latest release has not been checked for scripts that run outside the game yet.".to_owned(),
            ),
            SafetyCardKind::Pending => (
                amber,
                icons::CLOCK,
                "Safety Review Pending",
                "The latest release contains scripts that run outside the game. A moderator has not reviewed them yet."
                    .to_owned(),
            ),
            SafetyCardKind::Reviewed(verdict) => {
                let summary = safety.and_then(AddonSafety::approved).map_or_else(String::new, |(_, s)| s.to_owned());
                let (color, icon, title) = match verdict {
                    SafetyVerdict::Safe => (green, icons::CIRCLE_CHECK, "Scripts Reviewed: Safe"),
                    SafetyVerdict::Caution => (amber, icons::TRIANGLE_ALERT, "Scripts Reviewed: Use Caution"),
                    SafetyVerdict::Dangerous => (rose, icons::CIRCLE_ALERT, "Scripts Reviewed: Dangerous"),
                    SafetyVerdict::Unknown => (t.muted_foreground, icons::CIRCLE_ALERT, "Scripts Reviewed"),
                };
                (color, icon, title, summary)
            }
        };
        let footer = safety.filter(|s| !s.release_tag.is_empty()).map(|s| match s.approved() {
            Some(_) => format!("Reviewed by a moderator for release {}", s.release_tag),
            None => format!("Release {}", s.release_tag),
        });

        div()
            .id("detail-safety-card")
            .rounded(radius::XL)
            .border_1()
            .border_color(alpha(color, 0.3))
            .bg(alpha(color, 0.08))
            .p(px(18.0))
            .flex()
            .items_start()
            .gap(px(12.0))
            .child(div().mt(px(2.0)).flex_none().text_color(color).child(Icon::new(icon).size(px(16.0))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm_tw().font_weight(FontWeight::SEMIBOLD).text_color(t.foreground).child(title))
                    .child(div().mt(px(4.0)).text_sm_tw().text_color(alpha(t.foreground, 0.9)).child(body))
                    .children(footer.map(|f| div().mt(px(6.0)).text_xs_tw().text_color(t.muted_foreground).child(f))),
            )
            .test_support()
            .into_any_element()
    }

    fn render_overview_tab(
        &self,
        cx: &mut Context<Self>,
        t: &Tokens,
        readme: &Load<Option<SharedString>>,
    ) -> AnyElement {
        let authenticated = state::user(cx).read(cx).is_authenticated();

        let body: AnyElement = if readme.is_pending() {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(Skeleton::new().h(px(20.0)).w(relative(0.45)))
                .child(Skeleton::new().h(px(16.0)).w_full())
                .child(Skeleton::new().h(px(16.0)).w_full())
                .child(Skeleton::new().h(px(16.0)).w(relative(0.75)))
                .into_any_element()
        } else {
            let text = readme_text(readme, &self.manifest);
            div()
                .text_sm_tw()
                .child(
                    Readme::new(SharedString::from(format!("detail-readme-{}", self.manifest.name)), text)
                        .repo(self.manifest.repo.clone())
                        .branch(self.manifest.branch.clone()),
                )
                .into_any_element()
        };

        let safety_notice = self.render_safety_notice_card(cx, t, authenticated);

        div().flex().flex_col().gap(px(20.0)).children(safety_notice).child(body).into_any_element()
    }

    fn render_changelog_tab(&self, t: &Tokens, release: &Load<LatestRelease>) -> AnyElement {
        if release.is_pending() {
            return div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(Skeleton::new().h(px(20.0)).w(relative(0.35)))
                .child(Skeleton::new().h(px(16.0)).w_full())
                .child(Skeleton::new().h(px(16.0)).w(relative(0.8)))
                .into_any_element();
        }
        let changelog = changelog_text(release);
        let Some(release) = release.ready() else {
            let load_failed = matches!(release, Load::Failed(_));
            let text = if changelog.is_empty() { SharedString::new_static("No release available") } else { changelog };
            return div()
                .rounded(radius::XL)
                .border_1()
                .border_color(alpha(t.border, 0.6))
                .bg(alpha(t.card, 0.4))
                .p(px(20.0))
                .child(div().text_sm_tw().font_weight(FontWeight::MEDIUM).text_color(t.muted_foreground).child(text))
                .when(load_failed, |d| {
                    d.child(
                        div()
                            .mt(px(4.0))
                            .text_xs_tw()
                            .text_color(t.destructive)
                            .child("Could not fetch release details."),
                    )
                })
                .into_any_element();
        };

        let published = release.published_at.map(|dt| format_to_local_date(&dt, true));
        let readme_id = SharedString::from(format!("detail-changelog-{}-{}", self.manifest.name, release.tag_name));

        div()
            .rounded(radius::XL)
            .border_1()
            .border_color(alpha(t.border, 0.6))
            .bg(alpha(t.card, 0.4))
            .p(px(20.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .pb(px(14.0))
                    .mb(px(16.0))
                    .border_b_1()
                    .border_color(alpha(t.border, 0.5))
                    .child(
                        div().flex().items_center().gap(px(8.0)).child(
                            div()
                                .font_mono_tw()
                                .text_sm_tw()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.primary)
                                .child(format!("Release {}", release.tag_name)),
                        ),
                    )
                    .when_some(published, |d, date| {
                        d.child(div().text_xs_tw().text_color(t.muted_foreground).child(date))
                    }),
            )
            .child(div().text_sm_tw().text_color(alpha(t.foreground, 0.92)).child(Readme::new(readme_id, changelog)))
            .into_any_element()
    }

    fn render_dependencies_tab(
        &self,
        cx: &mut Context<Self>,
        t: &Tokens,
        deps: &Load<Rc<DependencyResolutionResult>>,
    ) -> AnyElement {
        if deps.is_pending() {
            return div()
                .flex()
                .gap(px(8.0))
                .child(Skeleton::new().h(px(44.0)).w(px(180.0)))
                .child(Skeleton::new().h(px(44.0)).w(px(180.0)))
                .into_any_element();
        }
        let Some(resolved) = deps.ready().filter(|r| !r.dependencies.is_empty()) else {
            return div()
                .rounded(radius::XL)
                .border_1()
                .border_color(alpha(t.border, 0.6))
                .bg(alpha(t.card, 0.4))
                .p(px(20.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(Icon::new(icons::PACKAGE).size(px(18.0)).text_color(t.muted_foreground))
                .child(
                    div()
                        .text_sm_tw()
                        .text_color(t.muted_foreground)
                        .child("Standalone addon, no required dependencies."),
                )
                .into_any_element();
        };

        let items: &Vec<DependencyInfo> = &resolved.dependencies;
        let (border, primary, muted_fg) = (alpha(t.border, 0.6), t.primary, t.muted_foreground);
        let (bg, bg_hover) = (alpha(t.card, 0.5), alpha(t.muted, 0.5));

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().text_xs_tw().text_color(muted_fg).child(
                "Dependencies are installed automatically alongside this addon. Click any dependency to inspect it.",
            ))
            .child(div().flex().flex_wrap().gap(px(10.0)).children(items.iter().enumerate().map(|(i, dep)| {
                let resolved = Rc::clone(resolved);
                let green = tw(Tw::Green, 400);
                div()
                    .id(("detail-dep", i))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(14.0))
                    .py(px(10.0))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(alpha(primary, 0.45)).bg(bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = Arc::new(resolved.dependencies[i].manifest.clone());
                        this.push_manifest(next, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.0))
                            .rounded_full()
                            .when(dep.is_installed, |d| d.bg(green))
                            .when(!dep.is_installed, |d| d.border_1().border_color(alpha(muted_fg, 0.5))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_sm_tw().font_weight(FontWeight::MEDIUM).child(dep.manifest.alias.clone()))
                            .child(
                                div()
                                    .text_px_tw(11.0)
                                    .text_color(if dep.is_installed { green } else { muted_fg })
                                    .child(if dep.is_installed { "Installed" } else { "Will install automatically" }),
                            ),
                    )
                    .child(Icon::new(icons::CHEVRON_RIGHT).size(px(14.0)).text_color(muted_fg))
                    .test_support()
            })))
            .into_any_element()
    }

    fn render_safety_tab(&self, t: &Tokens) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(self.render_safety_card(t))
            .when_some(self.urls.github.clone(), |d, url| {
                d.child(
                    div()
                        .rounded(radius::XL)
                        .border_1()
                        .border_color(alpha(t.border, 0.6))
                        .bg(alpha(t.card, 0.35))
                        .p(px(16.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().text_sm_tw().font_weight(FontWeight::MEDIUM).child("Git Repository"))
                                .child(
                                    div()
                                        .mt(px(2.0))
                                        .font_mono_tw()
                                        .text_xs_tw()
                                        .text_color(t.muted_foreground)
                                        .child(self.manifest.repo.clone()),
                                ),
                        )
                        .child(
                            Button::new("detail-safety-github")
                                .variant(ButtonVariant::Outline)
                                .size(ButtonSize::Sm)
                                .icon(icons::EXTERNAL_LINK)
                                .label("Inspect source")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_scroll_to_top(&self, cx: &mut Context<Self>, t: &Tokens) -> Option<AnyElement> {
        if !self.show_scroll_top {
            return None;
        }
        let handle = self.scroll.clone();
        let (accent, border) = (alpha(t.accent, 0.5), t.input);
        Some(
            div()
                .id("detail-scroll-top")
                .absolute()
                .right(px(24.0))
                .bottom(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.0))
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(alpha(t.background, 0.85))
                .shadow(shadow_md())
                .cursor_pointer()
                .hover(move |s| s.bg(accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    handle.set_offset(point(px(0.0), px(0.0)));
                    this.sync_scroll_top(cx);
                }))
                .child(Icon::new(icons::ARROW_UP).size(px(16.0)))
                .into_any_element(),
        )
    }
}

impl Render for AddonDetailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        // Refcounted clones, no text copied.
        let (release, readme) = (self.release(cx).clone(), self.readme(cx).clone());
        let (deps, installed) = (self.dependencies(cx), self.installed(cx));

        let has_deps = deps.ready().map_or(!self.manifest.dependencies.is_empty(), |r| !r.dependencies.is_empty());
        if self.active_tab == DetailTab::Dependencies && !has_deps {
            self.active_tab = DetailTab::Overview;
        }

        let hero = self.render_hero(window, cx, &t, &release, &deps, installed);
        // Only construct the active tab's element tree.
        let tab_body = match self.active_tab {
            DetailTab::Overview => self.render_overview_tab(cx, &t, &readme),
            DetailTab::Changelog => self.render_changelog_tab(&t, &release),
            DetailTab::Dependencies => self.render_dependencies_tab(cx, &t, &deps),
            DetailTab::Safety => self.render_safety_tab(&t),
        };
        let scroll_top = self.render_scroll_to_top(cx, &t);
        let fade_key = ElementId::Name(format!("addon-detail-{}", self.manifest.name).into());

        let page = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .track_focus(&self.focus)
            .text_color(t.foreground)
            .on_scroll(cx.listener(|this, _, _, cx| this.sync_scroll_top(cx)))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.sync_scroll_top(cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.sync_scroll_top(cx)))
            .child(
                div()
                    .id("addon-detail-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div().flex().flex_col().w_full().child(hero).child(
                            div().flex().justify_center().w_full().child(
                                div()
                                    .w_full()
                                    .max_w(px(CONTENT_MAX_WIDTH))
                                    .px(px(CONTENT_PADDING_X))
                                    .py(px(24.0))
                                    .child(tab_body),
                            ),
                        ),
                    ),
            )
            .child(scrollbar_overlay("addon-detail-scrollbar", &self.scroll, ScrollbarAxis::Vertical))
            .children(scroll_top);

        fade_in(page, fade_key, VIEW_FADE_DURATION)
    }
}

/// Horizontal placement of [`DetailTitleBar`] inside the titlebar slot so its breadcrumb and segmented actions align
/// with the editorial hero's [`CONTENT_MAX_WIDTH`] column.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColumnLock {
    /// Leading draggable spacer inside the slot that aligns the breadcrumb with the hero icon's left edge.
    left_inset: f32,
    /// Maximum width of the inner `justify_between` group, matching the hero's inner content width so the right edge
    /// locks above the Install button on wide windows and clamps naturally beside Daru on narrower ones.
    max_width: f32,
}

/// Computes [`ColumnLock`] from the window width, any in-flow docked Daru rail width, and whether the signed-in Daru
/// trigger is present in the titlebar.
#[inline]
fn column_lock(viewport: f32, docked_chat: f32, has_daru: bool) -> ColumnLock {
    let page_width = (viewport - shell::SIDEBAR_WIDTH - docked_chat).max(0.0);
    let col_outer = page_width.min(CONTENT_MAX_WIDTH);
    let inner_width = col_outer - CONTENT_PADDING_X * 2.0;
    if inner_width <= 0.0 {
        return ColumnLock { left_inset: 0.0, max_width: CONTENT_MAX_WIDTH - CONTENT_PADDING_X * 2.0 };
    }
    let col_left = shell::SIDEBAR_WIDTH + (page_width - col_outer) * 0.5 + CONTENT_PADDING_X;
    let slot_left = shell::titlebar::slot_left_offset(has_daru);
    ColumnLock { left_inset: (col_left - slot_left).max(0.0), max_width: inner_width }
}

/// Title bar slot shown while inspecting an addon: back breadcrumb on the left, joined Share / Source / Report
/// segmented control on the right, locked horizontally to the editorial content column while all surrounding and
/// interior gaps remain draggable to move the window.
pub struct DetailTitleBar {
    detail: WeakEntity<AddonDetailView>,
    /// Active reset timer while the Share segment displays its brief "Copied" confirmation. Dropping this cancels any
    /// pending reset on re-click, manifest switch, or view teardown.
    copied_reset: Option<Task<()>>,
    /// Identity of the manifest that was copied so switching addons clears the confirmation without allocating.
    copied_manifest: Option<Weak<AddonManifest>>,
}

impl DetailTitleBar {
    pub fn new(detail: &Entity<AddonDetailView>, cx: &mut Context<Self>) -> Self {
        cx.observe(detail, |this, detail, cx| {
            if let Some(copied) = &this.copied_manifest
                && !std::ptr::eq(copied.as_ptr(), Arc::as_ptr(&detail.read(cx).manifest))
            {
                this.copied_reset = None;
                this.copied_manifest = None;
            }
            cx.notify();
        })
        .detach();
        cx.observe_global::<DockedChatWidth>(|_, cx| cx.notify()).detach();
        Self { detail: detail.downgrade(), copied_reset: None, copied_manifest: None }
    }

    fn copy_share_link(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.upgrade() else {
            return;
        };
        let (message, manifest_weak) = {
            let manifest = &detail.read(cx).manifest;
            (share_message(manifest), Arc::downgrade(manifest))
        };
        cx.write_to_clipboard(ClipboardItem::new_string(message));
        toast::show(cx, Toast::new("Share link copied", "Ready to paste anywhere").icon(icons::CHECK));

        self.copied_manifest = Some(manifest_weak);
        self.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHARE_COPIED_DURATION).await;
            let _ = this.update(cx, |this, cx| {
                this.copied_reset = None;
                this.copied_manifest = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for DetailTitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(detail) = self.detail.upgrade() else {
            return div().into_any_element();
        };
        let t = cx.tokens();
        let (back_label, alias, github_url, issues_url) = {
            let d = detail.read(cx);
            let back: SharedString = match d.history.last() {
                Some(prev) => format!("Back to {}", prev.alias).into(),
                None => SharedString::new_static("Addons"),
            };
            (back, d.manifest.alias.clone(), d.urls.github.clone(), d.urls.issues.clone())
        };
        let copied = self.copied_reset.is_some();
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let primary = t.primary;
        let detail_for_back = detail.downgrade();

        let viewport: f32 = window_area(window).size.width.into();
        let has_daru = state::user(cx).read(cx).is_authenticated();
        let lock = column_lock(viewport, shell::docked_chat_width(cx), has_daru);

        let has_github = github_url.is_some();
        let has_issues = issues_url.is_some();
        let share_is_last = !has_github && !has_issues;
        let github_is_last = !has_issues;

        // Lock left to the hero icon via `left_inset` and cap the flex group at `lock.max_width` so the right edge
        // aligns above the Install button on wide windows and clamps cleanly beside Daru on narrower ones. The
        // leading spacer, interior gap and any trailing space all stay draggable.
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .when(lock.left_inset > 0.0, |d| d.child(div().flex_none().w(px(lock.left_inset))))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(lock.max_width))
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .text_xs_tw()
                            .child(
                                div()
                                    .id("detail-back")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(radius::MD)
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .ml(px(-8.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(alpha(t.accent, 0.5)).text_color(primary))
                                    .on_click(move |_, window, cx| {
                                        let _ = detail_for_back.update(cx, |d, cx| d.go_back(window, cx));
                                    })
                                    .child(Icon::new(icons::ARROW_LEFT).size(px(14.0)))
                                    .child(back_label)
                                    .test_support(),
                            )
                            .child(div().text_color(alpha(muted, 0.5)).child("/"))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(primary).child(alias)),
                    )
                    .child(
                        div()
                            .no_drag()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(28.0))
                            .child(share_segment(copied, share_is_last, &t, cx))
                            .children(github_url.map(|url| {
                                link_segment("detail-github", icons::GITHUB, "Source", url, github_is_last, &t)
                            }))
                            .children(
                                issues_url
                                    .map(|url| link_segment("detail-issues", icons::BUG, "Report", url, true, &t)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn installed_names(cx: &App) -> HashSet<String> {
    state::addons(cx).read(cx).installed_addons.iter().map(|a| a.name.clone()).collect()
}

fn stat_chip(
    icon: icons::Lucide,
    icon_color: gpui_kit::Hsla,
    label: impl Into<SharedString>,
    text_color: gpui_kit::Hsla,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .whitespace_nowrap()
        .text_color(text_color)
        .child(Icon::new(icon).size(px(13.0)).text_color(icon_color))
        .child(label.into())
}

/// Shared base for a segment in the joined titlebar action group. Each segment owns its own border and outer
/// corner radii (matching `ToggleGroupItem`) so hover/active fills clip cleanly against the GPU rounded border
/// instead of bleeding into square `overflow_hidden` corners.
fn title_segment_base(
    id: &'static str,
    icon: icons::Lucide,
    label: &'static str,
    first: bool,
    last: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .h_full()
        .px(px(10.0))
        .border_1()
        .when(!first, |d| d.border_l_0())
        .when(first, |d| d.rounded_tl(radius::MD).rounded_bl(radius::MD))
        .when(last, |d| d.rounded_tr(radius::MD).rounded_br(radius::MD))
        .text_xs_tw()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(Icon::new(icon).size(px(13.0)))
        .child(label)
}

fn share_segment(copied: bool, last: bool, t: &Tokens, cx: &mut Context<DetailTitleBar>) -> impl IntoElement {
    let (icon, label, border, bg, text, hover_bg, hover_text) = if copied {
        let green = tw(Tw::Green, 400);
        (icons::CHECK, "Copied", alpha(green, 0.45), alpha(green, 0.14), green, alpha(green, 0.2), green)
    } else {
        (
            icons::SHARE_2,
            "Share",
            alpha(t.border, 0.85),
            alpha(t.muted, 0.35),
            t.muted_foreground,
            alpha(t.accent, 0.55),
            t.foreground,
        )
    };
    title_segment_base("detail-share", icon, label, true, last)
        .border_color(border)
        .bg(bg)
        .text_color(text)
        .hover(move |s| s.bg(hover_bg).text_color(hover_text))
        .on_click(cx.listener(|this, _, _, cx| this.copy_share_link(cx)))
        .test_support()
}

fn link_segment(
    id: &'static str,
    icon: icons::Lucide,
    label: &'static str,
    url: SharedString,
    last: bool,
    t: &Tokens,
) -> impl IntoElement {
    let fg = t.foreground;
    let hover_bg = alpha(t.accent, 0.55);
    title_segment_base(id, icon, label, false, last)
        .border_color(alpha(t.border, 0.85))
        .bg(alpha(t.muted, 0.35))
        .text_color(t.muted_foreground)
        .hover(move |s| s.bg(hover_bg).text_color(fg))
        .on_click(move |_, _, cx| cx.open_url(&url))
}

/// What the Safety tab says about the scripts of the latest release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SafetyCardKind {
    /// No safety field: the latest release ships no scripts.
    NoScripts,
    /// The latest release has not been checked for scripts yet.
    Unscanned,
    /// Scripts a moderator has not approved yet, or a review status this client predates.
    Pending,
    Reviewed(SafetyVerdict),
}

fn safety_card_kind(safety: Option<&AddonSafety>) -> SafetyCardKind {
    match safety {
        None => SafetyCardKind::NoScripts,
        Some(safety) if safety.status == SafetyStatus::Unscanned => SafetyCardKind::Unscanned,
        Some(safety) => {
            safety.approved().map_or(SafetyCardKind::Pending, |(verdict, _)| SafetyCardKind::Reviewed(verdict))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_card_kind_trusts_only_approved_reviews() {
        let safety = |status, verdict: Option<SafetyVerdict>| AddonSafety {
            status,
            verdict,
            summary: verdict.map(|_| "Syncs avatars.".to_owned()),
            release_tag: "1.0".into(),
        };
        let kind = |s: AddonSafety| safety_card_kind(Some(&s));

        assert_eq!(safety_card_kind(None), SafetyCardKind::NoScripts);
        // Not scanned yet is unknown: neither "no scripts" nor "has scripts".
        assert_eq!(kind(safety(SafetyStatus::Unscanned, None)), SafetyCardKind::Unscanned);
        assert_eq!(kind(safety(SafetyStatus::Pending, None)), SafetyCardKind::Pending);
        // Approved without a summary, or a status this client predates, is not a review.
        assert_eq!(
            kind(AddonSafety { summary: None, ..safety(SafetyStatus::Approved, Some(SafetyVerdict::Safe)) }),
            SafetyCardKind::Pending
        );
        assert_eq!(kind(safety(SafetyStatus::Unknown, Some(SafetyVerdict::Safe))), SafetyCardKind::Pending);
        for verdict in [SafetyVerdict::Safe, SafetyVerdict::Caution, SafetyVerdict::Dangerous, SafetyVerdict::Unknown] {
            assert_eq!(kind(safety(SafetyStatus::Approved, Some(verdict))), SafetyCardKind::Reviewed(verdict));
        }
    }

    fn release(body: &str) -> LatestRelease {
        cam_core::api::Release { body: body.into(), tag_name: "v1".into(), ..Default::default() }.into()
    }

    #[test]
    fn changelog_text_cases() {
        assert_eq!(changelog_text(&Load::Pending), "");
        assert_eq!(changelog_text(&Load::Failed(anyhow::anyhow!("x").into())), "Error loading change log");
        assert_eq!(changelog_text(&Load::Ready(release(""))), "No change log was provided");
        assert_eq!(changelog_text(&Load::Ready(release("notes"))), "notes");
    }

    #[test]
    fn readme_falls_back_to_description() {
        let mut m = AddonManifest::default();
        assert_eq!(readme_text(&Load::Ready(None), &m), "No description provided.");
        m.description = "desc".into();
        assert_eq!(readme_text(&Load::Ready(None), &m), "desc");
        assert_eq!(readme_text(&Load::Ready(Some(SharedString::default())), &m), "desc");
        assert_eq!(readme_text(&Load::Failed(anyhow::anyhow!("e").into()), &m), "desc");
        assert_eq!(readme_text(&Load::Ready(Some("# hi".into())), &m), "# hi");
    }

    #[test]
    fn install_errors_pick_the_no_release_message() {
        let m = AddonManifest { name: "n".into(), alias: "A".into(), ..Default::default() };
        let not_found = anyhow::Error::new(cam_core::api::ApiError::NotFound).context("resolving dependencies");
        assert_eq!(install_error_message(&m, &not_found), "No release found for n");
        assert_eq!(install_error_message(&m, &anyhow::anyhow!("boom")), "Failed to install A: Boom");
    }

    #[test]
    fn manifest_urls_skip_empty_fields() {
        let m = AddonManifest::default();
        let urls = ManifestUrls::from_manifest(&m);
        assert!(urls.banner.is_none());
        assert!(urls.github.is_none());
        assert!(urls.issues.is_none());
        assert!(urls.kofi.is_none());

        let m = AddonManifest {
            repo: "Author/Addon".into(),
            branch: "main".into(),
            kofi: Some("author".into()),
            ..Default::default()
        };
        let urls = ManifestUrls::from_manifest(&m);
        assert_eq!(urls.banner.as_deref(), Some("https://raw.githubusercontent.com/Author/Addon/main/banner.png"));
        assert_eq!(urls.github.as_deref(), Some("https://github.com/Author/Addon"));
        assert_eq!(urls.issues.as_deref(), Some("https://github.com/Author/Addon/issues/new"));
        assert_eq!(urls.kofi.as_deref(), Some("https://ko-fi.com/author"));
    }

    #[test]
    fn share_message_links_the_addon_page() {
        let mut m = AddonManifest { name: "Example_Addon".into(), alias: "Example Addon".into(), ..Default::default() };
        assert_eq!(
            share_message(&m),
            "Check out Example Addon on Classic Addon Manager - https://aac.gaijin.dev/addon/Example_Addon"
        );

        m.name = "Example Addon/2.0".into();
        assert_eq!(
            share_message(&m),
            "Check out Example Addon on Classic Addon Manager - https://aac.gaijin.dev/addon/Example%20Addon%2F2.0"
        );
    }
}
