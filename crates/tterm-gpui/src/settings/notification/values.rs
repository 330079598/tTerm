//! The saved Notifications choices the page renders, read once per frame.
//!
//! Keeping the snapshot in one struct lets the page compare what the file holds
//! with what a control shows, and the two sound helpers keep the selector and
//! its preview agreeing about what "system" means.

use tterm_core::config::AppConfig;
use tterm_core::config::limits::TOAST_MAX_VISIBLE_RANGE;

/// The value the sound selector stores for a file the user picked.
pub(crate) const CUSTOM_SOUND: &str = "custom";
/// The value the sound selector stores for the system's own notification sound.
const SYSTEM_SOUND: &str = "system";

/// The saved choices the page renders, read once per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotificationValues {
    pub(crate) notifications_enabled: bool,
    pub(crate) notify_sound: bool,
    pub(crate) notify_sound_name: String,
    pub(crate) notify_sound_file: String,
    pub(crate) toast_max_visible: u8,
    pub(crate) notify_command_finished: bool,
    pub(crate) notify_command_min_secs: u16,
    pub(crate) notify_terminal_requests: bool,
    pub(crate) notify_agent_waiting: bool,
    pub(crate) notify_agent_done: bool,
    pub(crate) bell_style: String,
    pub(crate) bell_notify: bool,
}

impl From<&AppConfig> for NotificationValues {
    fn from(config: &AppConfig) -> Self {
        let range = TOAST_MAX_VISIBLE_RANGE;
        Self {
            notifications_enabled: config.notifications_enabled,
            notify_sound: config.notify_sound,
            notify_sound_name: config.notify_sound_name.clone(),
            notify_sound_file: config.notify_sound_file.clone(),
            toast_max_visible: config.toast_max_visible.clamp(*range.start(), *range.end()),
            notify_command_finished: config.notify_command_finished,
            notify_command_min_secs: config.notify_command_min_secs,
            notify_terminal_requests: config.notify_terminal_requests,
            notify_agent_waiting: config.notify_agent_waiting,
            notify_agent_done: config.notify_agent_done,
            bell_style: config.bell_style.clone(),
            bell_notify: config.bell_notify,
        }
    }
}

/// The name the shared shell-marking rule uses for this platform.
pub(crate) fn platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// Whether the selected sound is the system's own, which a preview cannot play.
pub(crate) fn is_system_sound(values: &NotificationValues) -> bool {
    values.notify_sound_name == SYSTEM_SOUND
}
