//! The conversation of the Daru companion rail, independent of its views: turn and tool-call types, tool descriptions,
//! the state machine that applies stream events, addon mention matching, and the gradual text reveal.
use std::collections::HashSet;

use cam_core::api::chat::{ChatEvent, Meta};
use cam_ui::icons::{self, Lucide};

// ------------------------------------------------------------------------------------------------ types

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Done,
}

/// The stream only tells us that a tool was invoked, never that it finished, so `status` is inferred from whatever
/// event arrives next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub action: String,
    pub status: ToolStatus,
}

/// One exchange: the user's message, optional attached context, the tools called while answering it, and the reply
/// received so far (or a structured error if the turn failed before a reply arrived).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    /// Clean text displayed as the user's question.
    pub user: String,
    /// Full prompt sent to the backend (including any attached context header), reused on retry.
    pub sent_prompt: String,
    /// Short label of the context chip attached when this turn was sent (e.g. `"Accountant · v2.3.0"`).
    pub context_label: Option<String>,
    pub tools: Vec<ToolCall>,
    pub assistant: String,
    /// Structured error shown in a recovery card with a retry button.
    pub error: Option<String>,
}

/// A part of the conversation that plays its enter animation, addressed by turn index and tool call index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    User(usize),
    Reply(usize),
    Tool(usize, usize),
}

// ------------------------------------------------------------------------------------------------ tool catalog

pub struct ToolMeta {
    /// Shown while the call is still in flight.
    pub running: &'static str,
    /// Shown once the turn has moved past this call.
    pub done: &'static str,
    /// Short domain label used in the compact trace summary (e.g. `"Catalog"`, `"Wiki"`).
    pub domain: &'static str,
    pub icon: Lucide,
}

pub fn tool_meta(action: &str) -> ToolMeta {
    match action {
        "list_addons" => ToolMeta {
            running: "Listing addons...",
            done: "Listed addons",
            domain: "Catalog",
            icon: icons::PACKAGE_SEARCH,
        },
        "get_latest_release" => ToolMeta {
            running: "Checking latest release...",
            done: "Checked latest release",
            domain: "Catalog",
            icon: icons::TAG,
        },
        "get_addon_readme" => ToolMeta {
            running: "Opening addon README...",
            done: "Read addon README",
            domain: "README",
            icon: icons::FILE_TEXT,
        },
        "get_addon_manager_documentation" => ToolMeta {
            running: "Fetching manager docs...",
            done: "Read manager docs",
            domain: "Docs",
            icon: icons::BOOK_TEXT,
        },
        "get_addon_details" => ToolMeta {
            running: "Gathering addon details...",
            done: "Gathered addon details",
            domain: "Catalog",
            icon: icons::INFO,
        },
        "get_addon_safety" => ToolMeta {
            running: "Checking script safety review...",
            done: "Checked script safety review",
            domain: "Safety",
            icon: icons::CIRCLE_CHECK,
        },
        "search_archeage_wiki" => ToolMeta {
            running: "Searching ArcheAge Classic wiki...",
            done: "Searched ArcheAge Classic wiki",
            domain: "Wiki",
            icon: icons::SEARCH,
        },
        "get_archeage_wiki_page_content" => ToolMeta {
            running: "Reading wiki page...",
            done: "Read wiki page",
            domain: "Wiki",
            icon: icons::SCROLL_TEXT,
        },
        _ => ToolMeta { running: "Working on something...", done: "Used a tool", domain: "Tool", icon: icons::WRENCH },
    }
}

/// Unique domain labels of `tool_calls` in order of first appearance, joined with `", "`.
pub fn tool_domains_summary(tool_calls: &[ToolCall]) -> String {
    let mut domains: Vec<&'static str> = Vec::new();
    for call in tool_calls {
        let d = tool_meta(&call.action).domain;
        if !domains.contains(&d) {
            domains.push(d);
        }
    }
    domains.join(", ")
}

// ------------------------------------------------------------------------------------------------ mention matching

/// Returns up to `limit` indices into `candidates` whose name or alias appears as a standalone word in `reply`,
/// ordered by earliest mention in `reply`. Pure client-side helper so Daru's answers can surface one-click addon cards
/// without changing the chat API.
pub fn extract_mentioned_addons<'a>(
    reply: &str,
    candidates: impl IntoIterator<Item = (&'a str, &'a str)>,
    limit: usize,
) -> Vec<usize> {
    if reply.trim().is_empty() || limit == 0 {
        return Vec::new();
    }
    let reply_lower = reply.to_ascii_lowercase();
    let bytes = reply_lower.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let mut matches: Vec<(usize, usize, usize)> = Vec::new(); // (pos, neg_len, candidate_idx)
    for (idx, (name, alias)) in candidates.into_iter().enumerate() {
        let mut best: Option<(usize, usize)> = None;
        for term in [name, alias] {
            let term = term.trim();
            if term.len() < 3 {
                continue;
            }
            let needle = term.to_ascii_lowercase();
            let mut offset = 0;
            while let Some(rel) = reply_lower[offset..].find(&needle) {
                let start = offset + rel;
                let end = start + needle.len();
                let left_ok = start == 0 || !is_word(bytes[start - 1]);
                let right_ok = end == bytes.len() || !is_word(bytes[end]);
                if left_ok && right_ok {
                    best = match best {
                        Some((p, l)) if p < start || (p == start && l >= needle.len()) => Some((p, l)),
                        _ => Some((start, needle.len())),
                    };
                    break;
                }
                offset = start + 1;
            }
        }
        if let Some((pos, len)) = best {
            matches.push((pos, len, idx));
        }
    }
    // Earliest mention first; break ties by longer matched name.
    matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    matches.into_iter().take(limit).map(|(_, _, idx)| idx).collect()
}

// ------------------------------------------------------------------------------------------------ chat state

pub const SLOW_RESPONSE_TEXT: &str =
    "Locating the Daru merchants is taking longer than expected. Still waiting on a reply...";
pub const GENERIC_ERROR_TEXT: &str = "Connection to the Daru relay dropped before a reply finished.";

/// The conversation state: turns, whether a reply is pending, conversation id and remaining limit. The connection
/// itself is handled by `AiChatRail`, and stream events always belong to the last turn.
#[derive(Default)]
pub struct ChatState {
    pub turns: Vec<Turn>,
    pub waiting: bool,
    pub conversation_id: Option<u64>,
    pub remaining_limit: i64,
    /// Parts that should play their enter animation.
    pub animating: HashSet<Part>,
    /// The last reply holds the slow-response text, which the first received text replaces.
    slow_text: bool,
}

impl ChatState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the tool calls of the last turn as done. Earlier turns were settled before the next one began.
    fn mark_tools_done(&mut self) {
        if let Some(turn) = self.turns.last_mut() {
            for call in &mut turn.tools {
                call.status = ToolStatus::Done;
            }
        }
    }

    /// Appends received text to the last reply, replacing the slow-response text.
    fn push_reply(&mut self, text: &str) {
        let slow_text = std::mem::take(&mut self.slow_text);
        if let Some(turn) = self.turns.last_mut() {
            if slow_text {
                turn.assistant.clear();
            }
            turn.error = None;
            turn.assistant.push_str(text);
        }
    }

    fn set_error(&mut self, message: String) {
        self.slow_text = false;
        if let Some(turn) = self.turns.last_mut() {
            turn.assistant.clear();
            turn.error = Some(message);
        }
    }

    fn sync_meta(&mut self, meta: &Meta) {
        if let Some(id) = meta.conversation_id {
            self.conversation_id = Some(id);
        }
        if let Some(limit) = meta.remaining_limit {
            self.remaining_limit = limit;
        }
    }

    /// Settles tool calls and stops waiting, after the connection was closed.
    pub fn cleanup(&mut self) {
        self.mark_tools_done();
        self.waiting = false;
    }

    /// Starts a new conversation: settles tool calls and clears the turns and the conversation id.
    pub fn reset(&mut self) {
        self.cleanup();
        self.turns.clear();
        self.slow_text = false;
        self.conversation_id = None;
        self.animating.clear();
    }

    /// Starts a turn with the displayed user message, the actual prompt sent to the API, and an optional context chip
    /// label.
    pub fn begin_send(&mut self, message: &str, sent_prompt: String, context_label: Option<String>) {
        self.cleanup();
        let i = self.turns.len();
        self.turns.push(Turn { user: message.to_string(), sent_prompt, context_label, ..Turn::default() });
        self.animating.extend([Part::User(i), Part::Reply(i)]);
        self.slow_text = false;
        self.waiting = true;
    }

    /// Clears a failed last turn's error and tools so it can be re-sent in place, returning its `sent_prompt`.
    pub fn begin_retry_last(&mut self) -> Option<String> {
        self.cleanup();
        let last = self.turns.last_mut()?;
        last.tools.clear();
        last.assistant.clear();
        last.error = None;
        let prompt = last.sent_prompt.clone();
        self.slow_text = false;
        self.waiting = true;
        Some(prompt)
    }

    /// Applies one stream event to the last turn. Returns `true` when the stream is finished (the connection must be
    /// closed).
    pub fn apply(&mut self, event: ChatEvent) -> bool {
        match event {
            ChatEvent::Message { data, meta } => {
                self.push_reply(&data);
                self.mark_tools_done();
                self.sync_meta(&meta);
                false
            }
            ChatEvent::ToolCall { action, meta } => {
                self.mark_tools_done();
                let n = self.turns.len();
                if let Some(turn) = self.turns.last_mut() {
                    self.animating.insert(Part::Tool(n - 1, turn.tools.len()));
                    turn.tools.push(ToolCall { action, status: ToolStatus::Running });
                }
                self.sync_meta(&meta);
                false
            }
            ChatEvent::Complete { meta } => {
                self.sync_meta(&meta);
                self.cleanup();
                true
            }
            ChatEvent::Error { message } => {
                self.set_error(message.unwrap_or_else(|| "Server returned an unexpected error.".into()));
                self.cleanup();
                true
            }
            ChatEvent::Raw(raw) => {
                self.push_reply(&raw);
                self.mark_tools_done();
                false
            }
            ChatEvent::Ignored => false,
        }
    }

    /// The stream failed or could not be opened: keeps the text received so far, or records a structured error if none.
    pub fn stream_failed(&mut self) {
        if self.slow_text || self.turns.last().is_some_and(|t| t.assistant.is_empty()) {
            self.set_error(GENERIC_ERROR_TEXT.to_string());
        }
        self.cleanup();
    }

    /// The 10 s "slow response" fallback text (only while the reply is still empty).
    pub fn slow_response(&mut self) {
        if let Some(turn) = self.turns.last_mut()
            && turn.assistant.is_empty()
            && turn.error.is_none()
        {
            turn.assistant = SLOW_RESPONSE_TEXT.to_string();
            self.slow_text = true;
        }
    }

    /// Whether the last turn currently shows the slow-response notice rather than real reply text.
    pub fn is_showing_slow_text(&self) -> bool {
        self.slow_text
    }
}

// ------------------------------------------------------------------------------------------------ text reveal

pub const REVEAL_TICK_MS: u64 = 16;
/// How far behind the real content the reveal is allowed to trail.
const CATCHUP_WINDOW_MS: f64 = 1000.0;

fn chars_per_tick(backlog: usize) -> usize {
    let ticks_available = CATCHUP_WINDOW_MS / REVEAL_TICK_MS as f64;
    ((backlog as f64 / ticks_available).ceil() as usize).max(1)
}

/// Reveals streamed text gradually, at a rate that catches up with the real content within about 1 s.
pub struct TextReveal {
    text: String,
    /// Chars revealed, and the byte offset in `text` where they end.
    cursor: usize,
    end: usize,
    /// Chars in `text`.
    len: usize,
    has_streamed: bool,
    step: usize,
}

impl TextReveal {
    pub fn new(text: &str, is_streaming: bool) -> Self {
        let len = text.chars().count();
        let (cursor, end) = if is_streaming { (0, 0) } else { (len, text.len()) };
        Self { text: text.to_string(), cursor, end, len, has_streamed: is_streaming, step: chars_per_tick(len) }
    }

    /// Adopts the latest text. Called on every render and does nothing when nothing changed.
    pub fn sync(&mut self, text: &str, is_streaming: bool) {
        if self.text == text && (!is_streaming || self.has_streamed) {
            return;
        }
        let has_streamed = self.has_streamed || is_streaming;
        let len = text.chars().count();
        let (cursor, end) = if !has_streamed {
            (len, text.len())
        } else if text.starts_with(&self.text) {
            (self.cursor, self.end)
        } else {
            (0, 0)
        };
        self.text = text.to_string();
        self.len = len;
        self.cursor = cursor;
        self.end = end;
        self.has_streamed = has_streamed;
        self.step = chars_per_tick(len.saturating_sub(cursor));
    }

    pub fn complete(&mut self) {
        self.cursor = self.len;
        self.end = self.text.len();
    }

    pub fn is_catching_up(&self) -> bool {
        self.has_streamed && self.cursor < self.len
    }

    /// One 16 ms interval tick. Only the newly revealed chars are walked.
    pub fn tick(&mut self) {
        if self.cursor < self.len {
            let step = self.step.min(self.len - self.cursor);
            let rest = &self.text[self.end..];
            self.end += rest.char_indices().nth(step).map_or(rest.len(), |(i, _)| i);
            self.cursor += step;
        }
    }

    pub fn displayed(&self) -> &str {
        &self.text[..self.end]
    }

    pub fn is_revealing(&self, is_streaming: bool) -> bool {
        self.has_streamed && (is_streaming || self.is_catching_up())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(s: &ChatState) -> &str {
        &s.turns.last().unwrap().assistant
    }

    fn err(s: &ChatState) -> Option<&str> {
        s.turns.last().unwrap().error.as_deref()
    }

    fn tool(action: &str) -> ChatEvent {
        ChatEvent::ToolCall { action: action.into(), meta: Meta::default() }
    }

    fn chunk(data: &str) -> ChatEvent {
        ChatEvent::Message { data: data.into(), meta: Meta::default() }
    }

    #[test]
    fn state_flow_with_tools() {
        let mut s = ChatState::new();
        s.begin_send("hi", "hi".into(), Some("Accountant".into()));
        assert!(s.waiting);
        assert!(!s.apply(tool("list_addons")));
        assert!(!s.apply(tool("get_addon_details")));
        // the first tool is settled when the next one arrives
        let statuses = |s: &ChatState| s.turns[0].tools.iter().map(|t| t.status).collect::<Vec<_>>();
        assert_eq!(statuses(&s), [ToolStatus::Done, ToolStatus::Running]);
        assert!(s.animating.contains(&Part::Tool(0, 1)));
        let meta = Meta { conversation_id: Some(8), remaining_limit: Some(4) };
        s.apply(ChatEvent::Message { data: "Hel".into(), meta });
        s.apply(chunk("lo"));
        assert_eq!(reply(&s), "Hello");
        assert_eq!(statuses(&s), [ToolStatus::Done, ToolStatus::Done]);
        assert_eq!(s.conversation_id, Some(8));
        assert_eq!(s.remaining_limit, 4);
        assert!(s.apply(ChatEvent::Complete { meta: Meta::default() }));
        assert!(!s.waiting);

        // the next turn receives the following events, the finished one keeps its reply and tools
        s.begin_send("more", "more".into(), None);
        s.apply(tool("search_archeage_wiki"));
        s.apply(chunk("Bye"));
        assert_eq!(s.turns.len(), 2);
        assert_eq!((s.turns[0].assistant.as_str(), s.turns[0].tools.len()), ("Hello", 2));
        let last = &s.turns[1];
        assert_eq!((last.user.as_str(), last.assistant.as_str(), last.tools.len()), ("more", "Bye", 1));
        assert!(s.animating.contains(&Part::Tool(1, 0)));
    }

    #[test]
    fn state_errors_and_retry() {
        let mut s = ChatState::new();
        s.begin_send("hi", "[ctx]\nhi".into(), None);
        s.apply(chunk("partial"));
        assert!(s.apply(ChatEvent::Error { message: None }));
        assert_eq!(err(&s), Some("Server returned an unexpected error."));
        assert!(reply(&s).is_empty());

        // Retry preserves the original sent_prompt and clears the error.
        assert_eq!(s.begin_retry_last().as_deref(), Some("[ctx]\nhi"));
        assert!(s.waiting);
        assert_eq!(err(&s), None);

        let mut s = ChatState::new();
        s.begin_send("hi", "hi".into(), None);
        s.stream_failed();
        assert_eq!(err(&s), Some(GENERIC_ERROR_TEXT));
        assert!(!s.waiting);

        let mut s = ChatState::new();
        s.begin_send("hi", "hi".into(), None);
        s.apply(chunk("partial"));
        s.stream_failed();
        assert_eq!(reply(&s), "partial");
        assert_eq!(err(&s), None);

        let mut s = ChatState::new();
        s.begin_send("hi", "hi".into(), None);
        s.slow_response();
        assert_eq!(reply(&s), SLOW_RESPONSE_TEXT);
        // a later chunk replaces the fallback text
        s.apply(chunk("ok"));
        s.apply(chunk("!"));
        assert_eq!(reply(&s), "ok!");

        // a failure with only the fallback text shown counts as nothing received
        let mut s = ChatState::new();
        s.begin_send("hi", "hi".into(), None);
        s.slow_response();
        s.stream_failed();
        assert_eq!(err(&s), Some(GENERIC_ERROR_TEXT));
    }

    #[test]
    fn domains_summary_deduplicates_in_order() {
        let calls = vec![
            ToolCall { action: "list_addons".into(), status: ToolStatus::Done },
            ToolCall { action: "get_latest_release".into(), status: ToolStatus::Done },
            ToolCall { action: "get_addon_readme".into(), status: ToolStatus::Done },
            ToolCall { action: "search_archeage_wiki".into(), status: ToolStatus::Done },
        ];
        assert_eq!(tool_domains_summary(&calls), "Catalog, README, Wiki");
    }

    #[test]
    fn extracts_mentioned_addons_by_word_boundary() {
        let candidates = [("Accountant", "Accountant"), ("Questie", "Questie"), ("Bag", "Bagnon"), ("UI", "UI")];
        let reply = "Try updating Questie first, then check Accountant. Don't worry about baggage or UI.";
        assert_eq!(extract_mentioned_addons(reply, candidates, 2), vec![1, 0]);
        // "baggage" does not match "Bag", and 2-char "UI" is skipped.
        assert_eq!(extract_mentioned_addons("Check baggage and UI", candidates, 2), Vec::<usize>::new());
    }

    #[test]
    fn reveal_catches_up() {
        let mut r = TextReveal::new("", true);
        r.sync("hello world", true);
        assert_eq!(r.displayed(), "");
        assert!(r.is_catching_up());
        assert!(r.is_revealing(true));
        r.tick();
        assert_eq!(r.displayed(), "h");
        r.sync("hello world, more", true);
        assert_eq!(r.displayed(), "h"); // prefix kept
        r.complete();
        assert_eq!(r.displayed(), "hello world, more");
        assert!(!r.is_catching_up());
        assert!(r.is_revealing(true));
        assert!(!r.is_revealing(false));
        // content replaced -> restart
        r.sync("other", true);
        assert_eq!(r.displayed(), "");
        // never streamed: shows everything
        let mut r = TextReveal::new("abc", false);
        assert_eq!(r.displayed(), "abc");
        r.sync("abcdef", false);
        assert_eq!(r.displayed(), "abcdef");
        assert!(!r.is_revealing(false));
        // multi-byte
        let mut r = TextReveal::new("", true);
        r.sync("héé🐸", true);
        r.tick();
        r.tick();
        assert_eq!(r.displayed(), "hé");
        // the revealed part survives growing text
        r.sync("héé🐸 ok", true);
        r.tick();
        r.tick();
        assert_eq!(r.displayed(), "héé🐸");
    }

    #[test]
    fn large_backlog_step() {
        assert_eq!(chars_per_tick(0), 1);
        assert_eq!(chars_per_tick(62), 1);
        assert_eq!(chars_per_tick(63), 2);
        assert_eq!(chars_per_tick(625), 10);
    }
}
