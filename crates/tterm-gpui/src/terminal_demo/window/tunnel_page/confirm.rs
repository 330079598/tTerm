//! What the delete and reset-traffic confirmation dialogs act on.

use tterm_core::tunnel::types::TunnelRule;

/// The write a confirmation dialog asks about.
#[derive(Debug, Clone)]
pub(super) enum TunnelConfirmAction {
    Delete(TunnelRule),
    ResetTraffic(TunnelRule),
}

impl TunnelConfirmAction {
    pub(super) fn rule(&self) -> &TunnelRule {
        match self {
            Self::Delete(rule) | Self::ResetTraffic(rule) => rule,
        }
    }

    pub(super) fn is_delete(&self) -> bool {
        matches!(self, Self::Delete(_))
    }
}

/// The open confirmation dialog, kept until its write reports back.
pub(super) struct TunnelConfirmState {
    pub(super) action: TunnelConfirmAction,
    pub(super) busy: bool,
}

impl TunnelConfirmState {
    pub(super) fn new(action: TunnelConfirmAction) -> Self {
        Self {
            action,
            busy: false,
        }
    }
}
