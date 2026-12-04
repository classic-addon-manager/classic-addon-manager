//! The window: the shell around the pages, the pages themselves, the chat dialog and the parts they share. Widgets that
//! know nothing about addons come from `cam_ui`.
mod accent;
mod addon_filter;
mod addon_icon;
mod chat;
mod dependency_notify;
mod format;
mod icon_cache;
#[cfg(debug_assertions)]
pub mod inspector;
mod pages;
mod rating_buttons;
mod shell;

pub use accent::accent;
pub use icon_cache::install_http_client;
pub use pages::PageId;
pub use shell::{Shell, navigate, open_addon_named};
