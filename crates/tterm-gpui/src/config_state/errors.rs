//! Shared error messages for configuration saves.

/// The refusal returned while another configuration save is already running.
pub(super) fn pending_save_error() -> String {
    "A settings save is already in progress. Wait for it to finish before changing a setting again."
        .to_string()
}

/// The failure returned when the terminal page saver stops early.
pub(super) fn terminal_page_saver_stopped() -> String {
    "The terminal page saver stopped before it reported a result.".to_string()
}
