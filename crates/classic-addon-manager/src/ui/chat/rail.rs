//! The redesigned Daru Companion Rail (`AiChatRail`).
//!
//! Hosted by `Shell` once per signed-in session, so the conversation survives page switches and closing/reopening the
//! rail. Adapts automatically to the window width: below [`CHAT_DOCK_MIN_WIDTH`] (including the 985 px minimum window)
//! it opens as a right-edge overlay drawer over the page's right side; at or above [`CHAT_DOCK_MIN_WIDTH`] it docks
//! in-flow beside the active page.
//!
//! Streaming: `cam_core::api::chat::run_stream` reads the server-sent-events response on a dedicated thread and feeds
//! an `async_channel`. A UI-side task applies the events to [`ChatState`]. Dropping that task (close, stop, new
//! conversation) closes the connection at the next event.
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use cam_core::addon::{self, Addon};
use cam_core::api::chat::{StreamMsg, run_stream, stream_path};
use cam_core::api::{AddonManifest, User};
use cam_ui::{
    components::{
        Button, ButtonSize, ButtonVariant, Input, InputState, Markdown, MarkdownStyle, ScrollArea, on_input_enter,
        on_input_focus, spinner, text_input,
    },
    icons,
    theme::{TokensExt, Tw, TwText, alpha, box_shadow, radius, tw},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, Sizable as _, avatar::Avatar, clipboard::Clipboard, shimmer::ShimmerText};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Context, Entity, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, Pixels, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, StyledImage as _, Task, Transformation, Window, div, ease_out_quint, hsla, img, percentage, point,
    prelude::FluentBuilder as _, px, transparent_black,
};

use super::context::{ChatContext, PromptSource, compose_prompt, diagnostics_context, resolve_page_context};
use super::conversation::{
    ChatState, Part, REVEAL_TICK_MS, TextReveal, ToolCall, ToolStatus, Turn, extract_mentioned_addons,
    tool_domains_summary, tool_meta,
};
use crate::{
    assets::images,
    state,
    ui::{
        addon_icon::{AddonIcon, AddonIconSize},
        format::system_ui_language,
        pages::{PageId, addons, dashboard},
        shell,
    },
};

/// Minimum window width at which the Daru rail docks in-flow beside the active page instead of overlaying it.
pub const CHAT_DOCK_MIN_WIDTH: f32 = 1360.0;
/// Width of the Daru rail in both docked and overlay modes so crossing the breakpoint never jumps its size.
pub const CHAT_RAIL_WIDTH: f32 = 432.0;

const PLACEHOLDER: &str = "Ask Daru about addons, updates, or ArcheAge wiki...";

/// One addon card matched client-side from a settled reply.
enum MatchedAddon {
    Installed { addon: Addon, has_update: bool, latest_tag: Option<String>, icon: Option<String> },
    Catalog { manifest: AddonManifest },
}

pub struct AiChatRail {
    st: ChatState,
    reveal: TextReveal,
    /// The replies of the settled turns (all but an active last one), shared by their Markdown and copy button.
    settled_replies: Vec<SharedString>,
    reveal_running: bool,
    reveal_task: Option<Task<()>>,
    stream_task: Option<Task<()>>,
    slow_task: Option<Task<()>>,
    anim_task: Option<Task<()>>,
    scroll_task: Option<Task<()>>,
    /// Indices of turns whose tool activity list is expanded.
    expanded_tools: HashSet<usize>,
    input: Entity<InputState>,
    placeholder_waiting: bool,
    scroll: ScrollHandle,
    /// Scroll to the bottom on the next render.
    force_scroll: bool,
    /// Keep scrolling to new content. Turns off when the user scrolls up and back on at the bottom.
    stick_to_bottom: bool,
    /// Scroll position at the last check, used to notice when the user scrolls up.
    last_scroll_y: Option<Pixels>,
    /// Page currently active in `Shell`.
    active_page: PageId,
    /// Explicit context pinned by an "Ask Daru" action (e.g. a catalog addon dialog or a specific diagnostic addon).
    /// Cleared automatically when the user switches pages or clicks ×.
    pinned_context: Option<ChatContext>,
    /// Context key the user explicitly detached; stays detached until the resolved key changes.
    detached_key: Option<String>,
    /// Whether the rail is currently laid out as an in-flow docked pane (true) or a right-edge overlay drawer (false).
    docked: bool,
}

impl AiChatRail {
    pub fn new(active_page: PageId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = text_input(window, cx, PLACEHOLDER);
        on_input_enter(&input, window, cx, |this: &mut Self, _, window, cx| this.submit(window, cx));
        on_input_focus(&input, window, cx, |_, _, _, cx| cx.notify());

        // Stay in sync with the active page's live state (selected Dashboard addon, Addon Browser filter,
        // Troubleshooting log scan, and installed/catalog stores for inline addon cards).
        let dash = dashboard::model(cx);
        let cat = addons::catalog(cx);
        let diag = diagnostics_context(cx);
        cx.observe(&dash, |_, _, cx| cx.notify()).detach();
        cx.observe(&cat, |_, _, cx| cx.notify()).detach();
        cx.observe(&diag, |_, _, cx| cx.notify()).detach();
        cx.observe(&state::addons(cx), |_, _, cx| cx.notify()).detach();
        cx.observe(&state::catalog(cx), |_, _, cx| cx.notify()).detach();

        Self {
            st: ChatState::new(),
            reveal: TextReveal::new("", false),
            settled_replies: Vec::new(),
            reveal_running: false,
            reveal_task: None,
            stream_task: None,
            slow_task: None,
            anim_task: None,
            scroll_task: None,
            expanded_tools: HashSet::new(),
            input,
            placeholder_waiting: false,
            scroll: ScrollHandle::new(),
            force_scroll: true,
            stick_to_bottom: true,
            last_scroll_y: None,
            active_page,
            pinned_context: None,
            detached_key: None,
            docked: false,
        }
    }

    pub fn set_active_page(&mut self, page: PageId, cx: &mut Context<Self>) {
        if self.active_page != page {
            self.active_page = page;
            self.pinned_context = None;
            cx.notify();
        }
    }

    pub fn set_docked(&mut self, docked: bool) {
        self.docked = docked;
    }

    /// Focuses the input unless it is disabled because a reply is pending.
    pub fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.st.waiting {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// Called right after the rail opens.
    pub fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pin_to_bottom();
        self.focus_input(window, cx);
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |t, cx| t.focus_input(window, cx));
        });
        cx.notify();
    }

    /// Called when the rail closes: stops any running stream and collapses expanded tool traces.
    pub fn on_closed(&mut self, cx: &mut Context<Self>) {
        self.cleanup_connection(cx);
        self.expanded_tools.clear();
    }

    /// Opens the rail with an explicit pinned context (e.g. from `RemoteAddonDialog` or Troubleshooting diagnostics),
    /// optionally sending `prompt` immediately.
    pub fn open_with_context(
        &mut self,
        context: ChatContext,
        prompt: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detached_key = None;
        self.pinned_context = Some(context);
        self.on_open(window, cx);
        if let Some(p) = prompt {
            self.reveal.complete();
            self.send_message(&p, PromptSource::UiPreset, cx);
        }
    }

    // ------------------------------------------------------------------------------------------ context

    fn current_context(&self, cx: &mut App) -> ChatContext {
        if let Some(pinned) = &self.pinned_context {
            return pinned.clone();
        }
        resolve_page_context(self.active_page, cx)
    }

    fn is_context_attached(&self, ctx: &ChatContext) -> bool {
        self.detached_key.as_deref() != Some(ctx.key.as_str())
    }

    fn detach_context(&mut self, key: String, cx: &mut Context<Self>) {
        if self.pinned_context.as_ref().is_some_and(|p| p.key == key) {
            self.pinned_context = None;
        } else {
            self.detached_key = Some(key);
        }
        cx.notify();
    }

    fn attach_context(&mut self, cx: &mut Context<Self>) {
        self.detached_key = None;
        cx.notify();
    }

    // ------------------------------------------------------------------------------------------ connection

    /// Stops the stream and the slow-response timer, settles tool calls and stops waiting.
    pub fn cleanup_connection(&mut self, cx: &mut Context<Self>) {
        self.stream_task = None;
        self.slow_task = None;
        self.st.cleanup();
        cx.notify();
    }

    /// Starts a new conversation: stops any stream and clears the history and the conversation id.
    fn reset_conversation(&mut self, cx: &mut Context<Self>) {
        self.stream_task = None;
        self.slow_task = None;
        self.st.reset();
        self.settled_replies.clear();
        self.pin_to_bottom();
        self.expanded_tools.clear();
        cx.notify();
    }

    /// Stop button: ends the stream and shows the text received so far at once.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cleanup_connection(cx);
        self.reveal.complete();
    }

    /// Sends the typed text and clears the input, unless a reply is pending or the text is blank.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.st.waiting {
            return;
        }
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.reveal.complete();
        self.send_message(&text, PromptSource::Typed, cx);
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
    }

    /// Sends a user prompt (from input or a starter card), attaching the active context chip when enabled and always
    /// including the lightweight OS language hint.
    fn send_message(&mut self, message: &str, source: PromptSource, cx: &mut Context<Self>) {
        let message = message.trim();
        if message.is_empty() || self.st.waiting {
            return;
        }
        let ctx = self.current_context(cx);
        let attached = self.is_context_attached(&ctx);
        let sent_prompt =
            compose_prompt(message, attached.then_some(ctx.prompt_prefix.as_str()), system_ui_language(), source);
        let context_label = attached.then(|| match &ctx.chip_detail {
            Some(detail) => format!("{} · {detail}", ctx.chip_label),
            None => ctx.chip_label.clone(),
        });

        self.cleanup_connection(cx);
        self.st.begin_send(message, sent_prompt.clone(), context_label);
        self.start_stream(sent_prompt, cx);
    }

    /// Retries the failed last turn using its original `sent_prompt`.
    fn retry_last(&mut self, cx: &mut Context<Self>) {
        if self.st.waiting {
            return;
        }
        let Some(prompt) = self.st.begin_retry_last() else {
            return;
        };
        self.reveal.complete();
        self.start_stream(prompt, cx);
    }

    fn start_stream(&mut self, sent_prompt: String, cx: &mut Context<Self>) {
        self.after_history_change(true, cx);

        let version = state::app_info(cx).read(cx).version.clone();
        let path = stream_path(&sent_prompt, &version, self.st.conversation_id);
        let (tx, rx) = async_channel::unbounded::<StreamMsg>();
        std::thread::spawn(move || run_stream(&path, &tx));

        self.stream_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let finished = this.update(cx, |this, cx| this.on_stream_msg(msg, cx));
                if finished.unwrap_or(true) {
                    break;
                }
            }
        }));
        self.slow_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(10)).await;
            let _ = this.update(cx, |this, cx| {
                this.st.slow_response();
                this.after_history_change(false, cx);
            });
        }));
    }

    fn on_stream_msg(&mut self, msg: StreamMsg, cx: &mut Context<Self>) -> bool {
        self.slow_task = None;
        let finished = match msg {
            StreamMsg::Event(ev) => self.st.apply(ev),
            StreamMsg::Failed => {
                self.st.stream_failed();
                true
            }
        };
        self.after_history_change(false, cx);
        finished
    }

    fn after_history_change(&mut self, jump: bool, cx: &mut Context<Self>) {
        if jump {
            self.pin_to_bottom();
        }
        self.scroll_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let _ = this.update(cx, |this, cx| {
                if jump {
                    this.force_scroll = true;
                } else {
                    this.follow_new_content();
                }
                cx.notify();
            });
        }));
        if !self.st.animating.is_empty() {
            self.anim_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1000)).await;
                let _ = this.update(cx, |this, cx| {
                    this.st.animating.clear();
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn ensure_reveal_ticker(&mut self, cx: &mut Context<Self>) {
        if self.reveal_running || !self.reveal.is_catching_up() {
            return;
        }
        self.reveal_running = true;
        self.reveal_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(REVEAL_TICK_MS)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        this.follow_new_content();
                        this.reveal.tick();
                        let keep = this.reveal.is_catching_up();
                        this.reveal_running = keep;
                        cx.notify();
                        keep
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn pin_to_bottom(&mut self) {
        self.force_scroll = true;
        self.stick_to_bottom = true;
        self.last_scroll_y = None;
    }

    fn follow_new_content(&mut self) {
        let y = self.scroll.offset().y;
        if self.last_scroll_y.is_some_and(|last| y > last + px(0.5)) {
            self.stick_to_bottom = false;
        }
        if self.scroll.max_offset().y + y < px(1.0) {
            self.stick_to_bottom = true;
        }
        self.last_scroll_y = Some(y);
        if self.stick_to_bottom {
            self.force_scroll = true;
        }
    }
}

/// The user's Discord avatar at `size`. Without a custom Discord avatar it shows the username's initials.
pub fn user_avatar(user: &User, size: Pixels) -> Avatar {
    let avatar = Avatar::new().with_size(size).name(user.username.clone());
    if user.avatar.is_empty() {
        avatar
    } else {
        avatar.src(format!("https://cdn.discordapp.com/avatars/{}/{}.png", user.discord_id, user.avatar))
    }
}

fn enter_animation(el: gpui_kit::Div, part: Part, duration_ms: u64, from: f32) -> AnyElement {
    let id = match part {
        Part::User(i) => format!("enter-user-{i}"),
        Part::Reply(i) => format!("enter-reply-{i}"),
        Part::Tool(i, j) => format!("enter-tool-{i}-{j}"),
    };
    el.relative()
        .with_animation(
            SharedString::from(id),
            Animation::new(Duration::from_millis(duration_ms)).with_easing(ease_out_quint()),
            move |el, t| el.opacity(t).top(px(from * (1.0 - t))),
        )
        .into_any_element()
}

/// Matches up to 2 installed or catalog addons referenced in `reply`, preferring installed addons first.
fn resolve_mentioned_addons(reply: &str, cx: &App) -> Vec<MatchedAddon> {
    let installed_store = state::addons(cx).read(cx);
    let catalog = state::catalog::current(cx);

    enum Entry<'a> {
        Installed(&'a Addon),
        Catalog(&'a AddonManifest),
    }

    let mut entries: Vec<Entry<'_>> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for a in installed_store.installed_addons.iter() {
        seen.insert(a.name.to_ascii_lowercase());
        entries.push(Entry::Installed(a));
    }
    if let Some(cat) = &catalog {
        for m in cat.addons() {
            if !seen.contains(&m.name.to_ascii_lowercase()) {
                entries.push(Entry::Catalog(m));
            }
        }
    }

    let terms = entries.iter().map(|e| match e {
        Entry::Installed(a) => (a.name.as_str(), a.alias.as_str()),
        Entry::Catalog(m) => (m.name.as_str(), m.alias.as_str()),
    });

    extract_mentioned_addons(reply, terms, 2)
        .into_iter()
        .map(|idx| match entries[idx] {
            Entry::Installed(a) => {
                let latest = installed_store.latest_releases.get(&a.name);
                let has_update = latest.is_some_and(|r| addon::has_update(a, r));
                let latest_tag = latest.map(|r| r.tag_name.clone());
                let icon = catalog.as_deref().and_then(|c| c.icon_url(&a.name)).map(str::to_string);
                MatchedAddon::Installed { addon: a.clone(), has_update, latest_tag, icon }
            }
            Entry::Catalog(m) => MatchedAddon::Catalog { manifest: m.clone() },
        })
        .collect()
}

impl Render for AiChatRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let ctx = self.current_context(cx);
        let context_attached = self.is_context_attached(&ctx);

        // ---- derived state: revealed text and which turn is active
        let waiting = self.st.waiting;
        self.reveal.sync(self.st.turns.last().map_or("", |turn| turn.assistant.as_str()), waiting);
        self.ensure_reveal_ticker(cx);
        let is_revealing = self.reveal.is_revealing(waiting);
        let active_turn = if waiting || is_revealing { self.st.turns.len().checked_sub(1) } else { None };
        self.sync_settled_replies(active_turn.unwrap_or(self.st.turns.len()));
        let has_turns = !self.st.turns.is_empty();

        let status = if waiting {
            if self.st.is_showing_slow_text() { "Waiting for the Daru merchants..." } else { "Daru is thinking..." }
        } else if is_revealing {
            "Daru is responding..."
        } else {
            "Darus are wise, yet sometimes mistaken."
        };
        if self.placeholder_waiting != waiting {
            self.placeholder_waiting = waiting;
            let text = if waiting { status } else { PLACEHOLDER };
            self.input.update(cx, |s, cx| s.set_placeholder(text, window, cx));
            if !waiting {
                self.focus_input(window, cx);
            }
        }

        if has_turns && self.force_scroll {
            self.scroll.scroll_to_bottom();
        }
        self.force_scroll = false;

        // ---- slim rail header (48px)
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(48.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(alpha(t.border, 0.7))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .size(px(22.0))
                            .rounded_full()
                            .overflow_hidden()
                            .border_1()
                            .border_color(alpha(t.border, 0.9))
                            .child(
                                img(images::SUPPORT_DARU_ALT_SM)
                                    .size(px(22.0))
                                    .rounded_full()
                                    .object_fit(ObjectFit::Cover),
                            ),
                    )
                    .child(div().text_sm_tw().font_weight(FontWeight::MEDIUM).text_color(t.foreground).child("Daru")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        Button::new("chat-new")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Icon)
                            .w(px(28.0))
                            .h(px(28.0))
                            .text_color(t.muted_foreground)
                            .icon(icons::MESSAGE_SQUARE_PLUS)
                            .disabled(!has_turns)
                            .on_click(cx.listener(|this, _, _, cx| this.reset_conversation(cx))),
                    )
                    .child(
                        Button::new("chat-close")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Icon)
                            .w(px(28.0))
                            .h(px(28.0))
                            .text_color(t.muted_foreground)
                            .icon(icons::X)
                            .on_click(|_, window, cx| shell::close_chat(window, cx)),
                    ),
            );

        // ---- body: empty state or editorial conversation ledger
        let body: AnyElement = if self.st.turns.is_empty() {
            self.empty_state(&ctx, cx)
        } else {
            let last_index = self.st.turns.len() - 1;
            let mut list = div().flex().flex_col();
            for (i, turn) in self.st.turns.iter().enumerate() {
                let settled = self.settled_replies.get(i);
                let is_last = i == last_index;
                list = list.child(self.turn_block(i, turn, settled, is_revealing, is_last, cx));
            }
            list.into_any_element()
        };

        let scroll_area = ScrollArea::new("chat-scroll")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .content_style(|d| d.px(px(14.0)).py(px(12.0)).flex().flex_col())
            .child(body);

        // ---- unified composer with live context chip + compact quota indicator
        let composer = self.composer(&ctx, context_attached, waiting, status, window, cx);

        // Overlay drawer adds a subtle left directional shadow so it separates cleanly over the Details pane.
        let mut root = div()
            .id("chat-rail")
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .border_l_1()
            .border_color(if self.docked { t.border } else { alpha(t.foreground, 0.14) })
            .bg(t.background)
            .child(header)
            .child(scroll_area)
            .child(composer)
            .test_support();

        if !self.docked {
            root = root.shadow(vec![gpui_kit::BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.65),
                offset: point(px(-16.0), px(0.0)),
                blur_radius: px(40.0),
                spread_radius: px(0.0),
                inset: false,
            }]);
        }

        root
    }
}

impl AiChatRail {
    fn sync_settled_replies(&mut self, settled: usize) {
        let turns = &self.st.turns[..settled];
        self.settled_replies.truncate(settled);
        let cached = self.settled_replies.len();
        if let Some(reply) = self.settled_replies.last_mut()
            && reply.as_str() != turns[cached - 1].assistant
        {
            *reply = SharedString::from(turns[cached - 1].assistant.as_str());
        }
        self.settled_replies.extend(turns[cached..].iter().map(|turn| SharedString::from(turn.assistant.as_str())));
    }

    /// Context-aware empty state: compact asymmetric header, 3 clickable starter cards, and a subtle page hint.
    fn empty_state(&self, ctx: &ChatContext, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let hover_bg = alpha(t.muted, 0.55);
        let hover_border = alpha(t.primary, 0.4);
        let primary = t.primary;

        let starters = ctx.starters.iter().enumerate().map(|(i, s)| {
            let prompt = s.prompt.clone();
            let id = SharedString::from(format!("chat-starter-{i}"));
            div()
                .id(id)
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .px(px(11.0))
                .py(px(8.0))
                .rounded(radius::LG)
                .border_1()
                .border_color(alpha(t.border, 0.8))
                .bg(alpha(t.card, 0.55))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg).border_color(hover_border))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reveal.complete();
                    this.send_message(&prompt, PromptSource::UiPreset, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div().font_mono_tw().text_px_tw(10.0).text_color(primary).child(s.category.to_uppercase()),
                        )
                        .child(
                            Icon::new(icons::ARROW_UP_RIGHT).size(px(12.0)).text_color(alpha(t.muted_foreground, 0.7)),
                        ),
                )
                .child(div().text_xs_tw().text_color(alpha(t.foreground, 0.92)).child(s.prompt.clone()))
                .test_support()
        });

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .pt(px(2.0))
            // Asymmetric header
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(44.0))
                            .rounded(radius::LG)
                            .overflow_hidden()
                            .border_1()
                            .border_color(alpha(t.border, 0.9))
                            .bg(t.card)
                            .p(px(2.0))
                            .child(img(images::SUPPORT_DARU).size(px(40.0)).object_fit(ObjectFit::Contain)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm_tw()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.foreground)
                                    .child("Daru Companion"),
                            )
                            .child(
                                div()
                                    .mt(px(2.0))
                                    .text_xs_tw()
                                    .text_color(t.muted_foreground)
                                    .child(ctx.subtitle.clone()),
                            ),
                    ),
            )
            // Starter cards
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_px_tw(11.0)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(alpha(t.muted_foreground, 0.75))
                            .child(format!("Suggested for {}", ctx.chip_label)),
                    )
                    .children(starters),
            )
            // Subtle bottom tip
            .child(
                div()
                    .px(px(2.0))
                    .text_px_tw(11.0)
                    .line_height(px(16.0))
                    .text_color(alpha(t.muted_foreground, 0.7))
                    .child(ctx.empty_hint.clone()),
            )
            .into_any_element()
    }

    /// One editorial ledger exchange: left-accented user prompt, collapsible tool trace, markdown reply, inline matched
    /// addon cards (or error recovery card), and copy action.
    fn turn_block(
        &self,
        i: usize,
        turn: &Turn,
        settled: Option<&SharedString>,
        is_revealing: bool,
        is_last: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();
        let is_active = settled.is_none();
        let full = turn.assistant.as_str();
        let visible = if is_active && is_revealing { self.reveal.displayed() } else { full };
        let has_running_tool = turn.tools.iter().any(|c| c.status == ToolStatus::Running);

        // User prompt header (editorial left-accent bar, no loud bubble)
        let mut user_header = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .mb(px(4.0))
            .child(div().font_mono_tw().text_px_tw(10.5).text_color(alpha(t.muted_foreground, 0.75)).child("You"));
        if let Some(label) = &turn.context_label {
            user_header = user_header.child(
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(radius::SM)
                    .bg(alpha(t.primary, 0.1))
                    .border_1()
                    .border_color(alpha(t.primary, 0.22))
                    .text_px_tw(10.0)
                    .text_color(t.primary)
                    .child(label.clone()),
            );
        }

        let user_el = div().pl(px(12.0)).border_l_2().border_color(t.primary).child(user_header).child(
            div().text_sm_tw().font_weight(FontWeight::MEDIUM).text_color(t.foreground).child(turn.user.clone()),
        );
        let user_part = Part::User(i);
        let user_node = if self.st.animating.contains(&user_part) {
            enter_animation(user_el, user_part, 450, 6.0)
        } else {
            user_el.into_any_element()
        };

        // Assistant body
        let mut answer = div().flex().flex_col().gap(px(8.0)).pl(px(14.0));
        if let Some(tools) = self.tool_activity(i, &turn.tools, is_active, cx) {
            answer = answer.child(tools);
        }

        if let Some(err) = &turn.error {
            answer = answer.child(self.error_card(i, err, is_last, cx));
        } else {
            if is_active && visible.trim().is_empty() && !has_running_tool {
                answer = answer.child(loading_indicator(cx));
            }
            if !visible.trim().is_empty() {
                let source = settled.cloned().unwrap_or_else(|| visible.into());
                answer = answer.child(
                    Markdown::new(SharedString::from(format!("chat-msg-{i}")), source)
                        .style(MarkdownStyle::Chat)
                        .w_full(),
                );
            }
            // Client-side matched addon cards on settled replies
            if let Some(reply) = settled.filter(|_| !full.trim().is_empty()) {
                let matched = resolve_mentioned_addons(reply.as_str(), cx);
                for (j, card) in matched.into_iter().enumerate() {
                    answer = answer.child(self.matched_addon_card(i, j, card, cx));
                }
                answer = answer.child(Self::message_actions(i, reply.clone()));
            }
        }

        let reply_part = Part::Reply(i);
        let answer_node = if self.st.animating.contains(&reply_part) {
            enter_animation(answer, reply_part, 450, 6.0)
        } else {
            answer.into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .when(i > 0, |d| d.mt(px(16.0)).pt(px(16.0)).border_t_1().border_color(alpha(t.border, 0.55)))
            .child(user_node)
            .child(answer_node)
            .into_any_element()
    }

    /// Compact inline addon card surfaced when Daru mentions an installed or catalog addon.
    fn matched_addon_card(&self, turn: usize, idx: usize, card: MatchedAddon, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let hover_border = alpha(t.primary, 0.45);
        let id = SharedString::from(format!("chat-addon-card-{turn}-{idx}"));

        match card {
            MatchedAddon::Installed { addon, has_update, latest_tag, icon } => {
                let display = if addon.alias.is_empty() { addon.name.clone() } else { addon.alias.clone() };
                let version_badge = if !addon.is_managed {
                    "Manual".to_string()
                } else if !addon.version.is_empty() {
                    addon.version.clone()
                } else {
                    "Installed".to_string()
                };
                let subtitle = if has_update && let Some(tag) = &latest_tag {
                    format!("Update available: {tag}")
                } else if !addon.author.is_empty() {
                    format!("by {}", addon.author)
                } else {
                    "Installed addon".to_string()
                };
                let addon_for_click = addon.clone();
                let action_label = if has_update { "Inspect update" } else { "Inspect" };

                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(alpha(t.border, 0.85))
                    .bg(alpha(t.card, 0.7))
                    .px(px(10.0))
                    .py(px(6.0))
                    .hover(move |s| s.border_color(hover_border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .flex_1()
                            .child(AddonIcon::new(display.clone(), icon).size(AddonIconSize::Sm))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_xs_tw()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(t.foreground)
                                                    .child(display),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(radius::SM)
                                                    .bg(alpha(t.muted, 0.65))
                                                    .font_mono_tw()
                                                    .text_px_tw(10.0)
                                                    .text_color(t.muted_foreground)
                                                    .child(version_badge),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .mt(px(2.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_px_tw(11.0)
                                            .text_color(if has_update { t.primary } else { t.muted_foreground })
                                            .child(subtitle),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("chat-addon-open-{turn}-{idx}")))
                            .variant(if has_update { ButtonVariant::Outline } else { ButtonVariant::Ghost })
                            .size(ButtonSize::Sm)
                            .label(action_label)
                            .on_click(move |_, window, cx| {
                                let model = dashboard::model(cx);
                                model.update(cx, |m, cx| m.set_selected(Some(addon_for_click.clone()), cx));
                                shell::navigate(PageId::Dashboard, window, cx);
                            }),
                    )
                    .test_support()
                    .into_any_element()
            }
            MatchedAddon::Catalog { manifest } => {
                let display = manifest.alias.clone();
                let icon = manifest.icon.clone();
                let author = manifest.author.clone();
                let manifest_for_click = Rc::new(manifest);

                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(alpha(t.border, 0.85))
                    .bg(alpha(t.card, 0.7))
                    .px(px(10.0))
                    .py(px(6.0))
                    .hover(move |s| s.border_color(hover_border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .flex_1()
                            .child(AddonIcon::new(display.clone(), icon).size(AddonIconSize::Sm))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_xs_tw()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.foreground)
                                            .child(display),
                                    )
                                    .child(
                                        div()
                                            .mt(px(2.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_px_tw(11.0)
                                            .text_color(t.muted_foreground)
                                            .child(format!("Catalog · by {author}")),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("chat-addon-view-{turn}-{idx}")))
                            .variant(ButtonVariant::Outline)
                            .size(ButtonSize::Sm)
                            .label("View")
                            .on_click(move |_, window, cx| {
                                addons::RemoteAddonDialog::open(manifest_for_click.as_ref().clone(), window, cx);
                            }),
                    )
                    .test_support()
                    .into_any_element()
            }
        }
    }

    /// Structured recovery card for a failed stream or server error, with a Retry button on the last turn.
    fn error_card(&self, turn: usize, message: &str, can_retry: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let amber = tw(Tw::Amber, 400);
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded(radius::LG)
            .border_1()
            .border_color(alpha(amber, 0.3))
            .bg(alpha(amber, 0.08))
            .p(px(12.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(Icon::new(icons::TRIANGLE_ALERT).size(px(14.0)).mt(px(2.0)).text_color(amber))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs_tw()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.foreground)
                                    .child("Daru couldn't finish this reply"),
                            )
                            .child(div().text_xs_tw().text_color(t.muted_foreground).child(message.to_string())),
                    ),
            )
            .when(can_retry, |d| {
                d.child(
                    div().flex().pl(px(22.0)).child(
                        Button::new(SharedString::from(format!("chat-retry-{turn}")))
                            .variant(ButtonVariant::Outline)
                            .size(ButtonSize::Sm)
                            .icon(icons::REFRESH_CW)
                            .label("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_last(cx))),
                    ),
                )
            })
            .into_any_element()
    }

    /// Tool calls of a turn: vertical step trace while active, collapsed hairline summary (`3 lookups · Catalog, Wiki`)
    /// once settled.
    fn tool_activity(
        &self,
        turn: usize,
        tool_calls: &[ToolCall],
        is_turn_active: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if tool_calls.is_empty() {
            return None;
        }
        let t = cx.tokens();
        let steps = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pl(px(10.0))
            .border_l_1()
            .border_color(alpha(t.border, 0.8))
            .children(tool_calls.iter().enumerate().map(|(j, call)| self.tool_step(Part::Tool(turn, j), call, cx)));
        if is_turn_active {
            return Some(steps.into_any_element());
        }

        let open = self.expanded_tools.contains(&turn);
        let n = tool_calls.len();
        let domains = tool_domains_summary(tool_calls);
        let (muted, fg) = (t.muted_foreground, t.foreground);
        let trigger = div()
            .id(SharedString::from(format!("tools-toggle-{turn}")))
            .flex()
            .items_center()
            .gap(px(6.0))
            .py(px(2.0))
            .text_xs_tw()
            .text_color(muted)
            .cursor_pointer()
            .hover(move |s| s.text_color(fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded_tools.remove(&turn) {
                    this.expanded_tools.insert(turn);
                }
                cx.notify();
            }))
            .child(div().size(px(6.0)).rounded_full().bg(alpha(t.primary, 0.8)))
            .child(
                div()
                    .font_mono_tw()
                    .text_px_tw(11.0)
                    .child(format!("{n} {}", if n == 1 { "lookup" } else { "lookups" })),
            )
            .child(div().text_color(alpha(muted, 0.5)).child("·"))
            .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(domains))
            .child(
                Icon::new(icons::CHEVRON_DOWN)
                    .size(px(12.0))
                    .when(open, |i| i.transform(Transformation::rotate(percentage(0.5)))),
            )
            .test_support();

        Some(
            div()
                .flex()
                .flex_col()
                .child(div().flex().child(trigger))
                .when(open, |d| d.child(div().pt(px(6.0)).child(steps)))
                .into_any_element(),
        )
    }

    fn tool_step(&self, part: Part, call: &ToolCall, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let meta = tool_meta(&call.action);
        let running = call.status == ToolStatus::Running;
        let emerald = tw(Tw::Emerald, 400);
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .max_w_full()
            .text_xs_tw()
            .text_color(if running { t.foreground } else { t.muted_foreground })
            .child(if running {
                spinner().with_size(px(12.0)).color(t.primary).into_any_element()
            } else {
                Icon::new(icons::CHECK).size(px(12.0)).text_color(emerald).into_any_element()
            })
            .child(Icon::new(meta.icon).size(px(12.0)).flex_none().text_color(alpha(t.primary, 0.75)))
            .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().child(if running {
                meta.running
            } else {
                meta.done
            }))
            .child(
                div()
                    .flex_none()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(radius::SM)
                    .bg(alpha(t.muted, 0.5))
                    .font_mono_tw()
                    .text_px_tw(10.0)
                    .text_color(alpha(t.muted_foreground, 0.85))
                    .child(meta.domain),
            );
        if self.st.animating.contains(&part) { enter_animation(row, part, 350, 4.0) } else { row.into_any_element() }
    }

    fn message_actions(turn: usize, content: SharedString) -> AnyElement {
        let button = Clipboard::new(SharedString::from(format!("copy-{turn}"))).value(content).small();
        div().flex().items_center().gap(px(4.0)).child(button).into_any_element()
    }

    fn composer(
        &self,
        ctx: &ChatContext,
        context_attached: bool,
        waiting: bool,
        status: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.tokens();
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let remaining = self.st.remaining_limit;

        let ctx_key = ctx.key.clone();
        let chip: AnyElement = if context_attached {
            div()
                .id("chat-context-chip")
                .flex()
                .items_center()
                .gap(px(5.0))
                .max_w(px(260.0))
                .pl(px(7.0))
                .pr(px(4.0))
                .py(px(2.5))
                .rounded(radius::SM)
                .border_1()
                .border_color(alpha(t.primary, 0.28))
                .bg(alpha(t.primary, 0.1))
                .text_px_tw(11.0)
                .text_color(t.primary)
                .child(Icon::new(ctx.icon).size(px(11.0)).flex_none())
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::MEDIUM)
                        .child(ctx.chip_label.clone()),
                )
                .when_some(ctx.chip_detail.clone(), |d, detail| {
                    d.child(
                        div()
                            .flex_none()
                            .font_mono_tw()
                            .text_px_tw(10.0)
                            .text_color(alpha(t.primary, 0.78))
                            .child(detail),
                    )
                })
                .child(
                    div()
                        .id("chat-context-detach")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(16.0))
                        .rounded(radius::DEFAULT)
                        .cursor_pointer()
                        .text_color(alpha(t.primary, 0.7))
                        .hover(move |s| s.bg(alpha(t.primary, 0.2)).text_color(t.primary))
                        .on_click(cx.listener(move |this, _, _, cx| this.detach_context(ctx_key.clone(), cx)))
                        .child(Icon::new(icons::X).size(px(10.0)))
                        .test_support(),
                )
                .test_support()
                .into_any_element()
        } else {
            let fg = t.foreground;
            div()
                .id("chat-context-attach")
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(2.5))
                .rounded(radius::SM)
                .text_px_tw(11.0)
                .text_color(alpha(t.muted_foreground, 0.75))
                .cursor_pointer()
                .hover(move |s| s.text_color(fg))
                .on_click(cx.listener(|this, _, _, cx| this.attach_context(cx)))
                .child(Icon::new(icons::PLUS).size(px(11.0)))
                .child(format!("Attach {}", ctx.chip_label))
                .test_support()
                .into_any_element()
        };

        let quota = (remaining > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .font_mono_tw()
                .text_px_tw(10.5)
                .text_color(alpha(t.muted_foreground, 0.8))
                .child(div().size(px(5.0)).rounded_full().bg(t.primary))
                .child(format!("{remaining} left"))
        });

        let input = Input::new(&self.input)
            .disabled(waiting)
            .flex_1()
            .min_w_0()
            .h(px(34.0))
            .px(px(4.0))
            .bg(transparent_black())
            .border_0()
            .shadow(vec![]);

        let action_button: AnyElement = if waiting {
            div()
                .id("chat-stop")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.0))
                .rounded(radius::MD)
                .bg(alpha(t.muted, 0.9))
                .cursor_pointer()
                .hover(move |s| s.bg(t.accent))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                .child(div().size(px(10.0)).rounded(px(2.0)).bg(t.primary))
                .test_support()
                .into_any_element()
        } else {
            let primary = t.primary;
            div()
                .id("chat-send")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.0))
                .rounded(radius::MD)
                .bg(primary)
                .text_color(t.primary_foreground)
                .cursor_pointer()
                .hover(move |s| s.bg(alpha(primary, 0.88)))
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                .child(Icon::new(icons::ARROW_UP).size(px(15.0)))
                .test_support()
                .into_any_element()
        };

        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(6.0))
            .border_t_1()
            .border_color(alpha(t.border, 0.65))
            .bg(alpha(t.background, 0.95))
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .rounded(radius::XL)
                    .border_1()
                    .border_color(if focused { alpha(t.primary, 0.55) } else { t.border })
                    .bg(alpha(t.card, 0.85))
                    .px(px(10.0))
                    .py(px(8.0))
                    .shadow(vec![box_shadow(hsla(0.0, 0.0, 0.0, 0.16), 2.0, 6.0, 0.0)])
                    .child(div().flex().items_center().justify_between().gap(px(8.0)).child(chip).children(quota))
                    .child(div().flex().items_center().gap(px(6.0)).child(input).child(action_button)),
            )
            .child(div().px(px(4.0)).text_px_tw(10.5).text_color(alpha(t.muted_foreground, 0.65)).child(status))
            .into_any_element()
    }
}

fn loading_indicator(cx: &mut Context<AiChatRail>) -> impl IntoElement {
    let t = cx.tokens();
    div()
        .py(px(4.0))
        .child(ShimmerText::new("Daru is thinking...").text_xs_tw().text_color(alpha(t.muted_foreground, 0.75)))
}
