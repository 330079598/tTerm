//! The SFTP drawer's listing, navigation and transfer models, from
//! `src/components/SftpDrawer/sftpView.ts`, `sftpHistory.ts` and
//! `src/components/TransferManager/`.
//!
//! The WebView still owns the `localStorage` read and write of the view
//! preferences; [`sort::normalize_sftp_view_preferences`] validates the stored
//! text.

pub mod archive;
pub mod format;
pub mod history;
pub mod matcher;
pub mod paths;
pub mod sort;
pub mod transfer;

#[cfg(test)]
mod tests;
