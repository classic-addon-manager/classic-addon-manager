//! Application version and app self-update information.
use cam_core::{VERSION, api::ApplicationRelease};
use gpui_kit::Context;

pub struct AppInfoState {
    pub version: String,
    /// The newer release the last update lookup found, if any.
    pub update_information: Option<ApplicationRelease>,
    /// Whether this installation can replace itself (Windows or a Linux AppImage).
    pub self_update_supported: bool,
    /// True while a self update downloads and installs.
    pub self_updating: bool,
    /// Number of the latest update lookup, so the answer of an earlier one that arrives late is dropped.
    update_lookup: u64,
}

impl AppInfoState {
    pub fn new() -> Self {
        Self {
            version: VERSION.to_string(),
            update_information: None,
            self_update_supported: false,
            self_updating: false,
            update_lookup: 0,
        }
    }

    pub fn update_available(&self) -> bool {
        self.update_information.is_some()
    }

    /// Starts an update lookup and returns its number for [`Self::finish_update_lookup`].
    pub fn begin_update_lookup(&mut self) -> u64 {
        self.update_lookup += 1;
        self.update_lookup
    }

    /// Stores what lookup `id` found, `None` clearing a release found before. Does nothing when a later lookup has
    /// started since. Returns whether the result was stored.
    pub fn finish_update_lookup(&mut self, id: u64, found: Option<ApplicationRelease>, cx: &mut Context<Self>) -> bool {
        if id != self.update_lookup {
            return false;
        }
        if self.update_information != found {
            self.update_information = found;
            cx.notify();
        }
        true
    }

    pub fn set_self_update_supported(&mut self, supported: bool, cx: &mut Context<Self>) {
        self.self_update_supported = supported;
        cx.notify();
    }

    pub fn set_self_updating(&mut self, updating: bool, cx: &mut Context<Self>) {
        self.self_updating = updating;
        cx.notify();
    }
}
