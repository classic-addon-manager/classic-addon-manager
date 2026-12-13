//! Application version and app self-update information.
use cam_core::{VERSION, api::ApplicationRelease};
use gpui_kit::Context;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureStep {
    Download,
    Verify,
    Restart,
    PreviousLaunch,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum UpdatePhase {
    #[default]
    Idle,
    Downloading {
        received: u64,
        total: Option<u64>,
    },
    Verifying,
    Restarting(u8),
    Installing,
    Failed {
        step: FailureStep,
        details: String,
    },
    Updated,
}

impl UpdatePhase {
    pub fn running(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Verifying | Self::Restarting(_) | Self::Installing)
    }
}

pub struct AppInfoState {
    pub version: String,
    pub update_information: Option<ApplicationRelease>,
    pub self_update_supported: bool,
    pub phase: UpdatePhase,
    pub minimized: bool,
    pub details_open: bool,
    /// A later lookup wins if a channel change races the startup check.
    update_lookup: u64,
    /// Recheck the latest channel after a failed attempt without changing an in-flight target.
    pub deferred_channel: Option<bool>,
}

impl AppInfoState {
    pub fn new() -> Self {
        Self {
            version: VERSION.to_string(),
            update_information: None,
            self_update_supported: false,
            phase: UpdatePhase::Idle,
            minimized: false,
            details_open: false,
            update_lookup: 0,
            deferred_channel: None,
        }
    }

    pub fn has_notice(&self) -> bool {
        self.update_information.is_some() || self.phase != UpdatePhase::Idle
    }

    pub fn begin_update_lookup(&mut self) -> u64 {
        self.update_lookup += 1;
        self.update_lookup
    }

    pub fn finish_update_lookup(&mut self, id: u64, found: Option<ApplicationRelease>, cx: &mut Context<Self>) {
        // Never change the target underneath an active download or its countdown.
        if id != self.update_lookup || self.phase.running() || self.update_information == found {
            return;
        }
        self.update_information = found;
        self.minimized = false;
        self.details_open = false;
        if let UpdatePhase::Failed { step, .. } = self.phase
            && step != FailureStep::PreviousLaunch
        {
            self.phase = UpdatePhase::Idle;
        }
        cx.notify();
    }

    pub fn set_phase(&mut self, phase: UpdatePhase, cx: &mut Context<Self>) {
        if phase == self.phase {
            return;
        }
        // Keep a minimized download in the sidebar until attention is needed again.
        if matches!(phase, UpdatePhase::Failed { .. } | UpdatePhase::Restarting(_)) {
            self.minimized = false;
        }
        self.details_open = false;
        self.phase = phase;
        cx.notify();
    }
}
