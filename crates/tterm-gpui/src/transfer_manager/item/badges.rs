//! Direction badges for transfer cards.
//!
//! The tint, status overlay, icons and localized names of a transfer's
//! direction and status.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::sftp::view::transfer::{TransferDirection, TransferStatus};
use tterm_ui::components::icons::{
    ARROW_DOWN_TO_LINE, ARROW_UP_FROM_LINE, CHECK_CIRCLE_2, CLOCK, FILE_ARCHIVE, PACKAGE_OPEN,
    PAUSE, TRASH_2, X_CIRCLE,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::theme::Theme;

use super::super::store::TransferTask;

/// Tailwind's `sky-600` and `sky-400`, used by the WebView's upload badge.
const SKY_600: Hsl = Hsl::new(200.0, 98.0, 39.0);
const SKY_400: Hsl = Hsl::new(198.0, 93.0, 60.0);
/// Tailwind's `violet-600` and `violet-400`, used by the download badge.
const VIOLET_600: Hsl = Hsl::new(262.0, 83.0, 58.0);
const VIOLET_400: Hsl = Hsl::new(258.0, 90.0, 66.0);
/// Tailwind's `amber-600` and `amber-400`, used by compress and extract.
const AMBER_600: Hsl = Hsl::new(32.0, 95.0, 44.0);
const AMBER_400: Hsl = Hsl::new(43.0, 96.0, 56.0);

/// The direction icon data.
pub(super) fn direction_icon(direction: TransferDirection) -> &'static [u8] {
    match direction {
        TransferDirection::Upload => ARROW_UP_FROM_LINE,
        TransferDirection::Download => ARROW_DOWN_TO_LINE,
        TransferDirection::Delete => TRASH_2,
        TransferDirection::Compress => FILE_ARCHIVE,
        TransferDirection::Extract => PACKAGE_OPEN,
    }
}

/// The tint of a direction badge: sky for upload, violet for download,
/// muted for delete and amber for a server command.
pub(super) fn direction_tint(direction: TransferDirection, theme: Theme) -> Hsl {
    let dark = theme.uses_dark_variant();
    match direction {
        TransferDirection::Upload => {
            if dark {
                SKY_400
            } else {
                SKY_600
            }
        }
        TransferDirection::Download => {
            if dark {
                VIOLET_400
            } else {
                VIOLET_600
            }
        }
        TransferDirection::Delete => theme.colors.muted_foreground,
        TransferDirection::Compress | TransferDirection::Extract => {
            if dark {
                AMBER_400
            } else {
                AMBER_600
            }
        }
    }
}

/// The icon and colour on the direction badge's corner, if the status has one.
pub(super) fn status_badge(task: &TransferTask, theme: Theme) -> Option<(&'static [u8], Hsl)> {
    let c = theme.colors;
    match task.status {
        TransferStatus::Pending => Some((CLOCK, c.muted_foreground)),
        TransferStatus::Paused => Some((PAUSE, c.muted_foreground)),
        TransferStatus::Completed => Some((
            CHECK_CIRCLE_2,
            if task.skipped {
                c.muted_foreground
            } else {
                c.success
            },
        )),
        TransferStatus::Failed => Some((X_CIRCLE, c.destructive)),
        TransferStatus::Cancelled => Some((X_CIRCLE, c.muted_foreground)),
        TransferStatus::Transferring => None,
    }
}

/// The catalogue key of a direction's name.
pub(super) fn direction_key(direction: TransferDirection) -> TranslationKey {
    match direction {
        TransferDirection::Upload => keys::transfer::DIRECTION_UPLOAD,
        TransferDirection::Download => keys::transfer::DIRECTION_DOWNLOAD,
        TransferDirection::Delete => keys::transfer::DIRECTION_DELETE,
        TransferDirection::Compress => keys::transfer::DIRECTION_COMPRESS,
        TransferDirection::Extract => keys::transfer::DIRECTION_EXTRACT,
    }
}

/// The catalogue key of a status's name.
pub(super) fn status_key(status: TransferStatus) -> TranslationKey {
    match status {
        TransferStatus::Pending => keys::transfer::STATUS_PENDING,
        TransferStatus::Transferring => keys::transfer::STATUS_TRANSFERRING,
        TransferStatus::Paused => keys::transfer::STATUS_PAUSED,
        TransferStatus::Completed => keys::transfer::STATUS_COMPLETED,
        TransferStatus::Failed => keys::transfer::STATUS_FAILED,
        TransferStatus::Cancelled => keys::transfer::STATUS_CANCELLED,
    }
}
