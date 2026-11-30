//! The Daru Companion Rail, hosted by `ui::shell::Shell`.
mod context;
mod conversation;
mod rail;

pub use context::{ChatContext, DiagnosticIssueSummary, diagnostics_context};
pub use rail::{AiChatRail, CHAT_DOCK_MIN_WIDTH, CHAT_RAIL_WIDTH, user_avatar};
