//! Catalogue keys for the ZMODEM transfer UI: the send-files dialog and the
//! banners the manual "Send/Receive Files via ZMODEM" actions show.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The file picker an armed send opens once the peer is ready.
    SEND_FILES_DIALOG_TITLE => "zmodem.actions.sendFilesDialogTitle",
    // The banners saying a manual transfer is armed and waiting for the peer.
    MANUAL_SEND_ARMED_TITLE => "zmodem.manual.sendArmedTitle",
    MANUAL_SEND_ARMED_DESC => "zmodem.manual.sendArmedDescription",
    MANUAL_RECEIVE_ARMED_TITLE => "zmodem.manual.receiveArmedTitle",
    MANUAL_RECEIVE_ARMED_DESC => "zmodem.manual.receiveArmedDescription",
    // The banner shown when arming the manual transfer itself failed.
    MANUAL_ARM_FAILED_TITLE => "zmodem.manual.armFailedTitle",
    // The description naming a tab that has no live session to arm.
    MANUAL_ARM_NO_SESSION_DESC => "zmodem.manual.noSessionDescription",
}
