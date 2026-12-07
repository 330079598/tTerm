//! Where the cancel button of one panel row sends its request.
//!
//! The panel knows a row's id, but not which service owns it: an SFTP
//! transfer, an SFTP server command and a ZMODEM transfer each cancel through
//! a different call. The row records the target when it is created, so the
//! click never has to guess from the row's shape.

/// The service call a cancelled row makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CancelTarget {
    /// The SFTP drawer's controller cancels a transfer by id.
    Sftp,
    /// The SFTP drawer's controller cancels a server command by id.
    RemoteOperation,
    /// The window cancels a ZMODEM transfer through the ZMODEM service. The
    /// tab is the session the transfer started on, not the window's tab index.
    Zmodem {
        /// The tab whose ZMODEM session should be cancelled.
        tab_id: String,
    },
}
