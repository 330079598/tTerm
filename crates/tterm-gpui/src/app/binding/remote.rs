//! A reused tab replaces its whole remote endpoint, including any SSH secrets.
use super::TabBinding;
use std::sync::PoisonError;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::workspace::tab::{ConnectionType, capabilities::ConnectionCapabilities};

fn kind(options: &PtyConnectionOptions) -> Option<ConnectionType> {
    options
        .connection_type
        .as_deref()
        .and_then(ConnectionType::parse)
}

impl TabBinding {
    pub(super) fn set_remote_connection(&self, connection: &PtyConnectionOptions) {
        *self.remote.lock().unwrap_or_else(PoisonError::into_inner) = kind(connection)
            .is_some_and(|k| k == ConnectionType::Ssh || k.is_plain_tcp())
            .then(|| connection.clone());
    }

    fn remote_for(
        &self,
        accept: impl FnOnce(ConnectionType) -> bool,
    ) -> Option<PtyConnectionOptions> {
        self.remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|options| kind(options).is_some_and(accept))
            .cloned()
    }

    /// Only a file-capable connection can supply the drawer's credentials.
    pub fn sftp_connection(&self) -> Option<PtyConnectionOptions> {
        self.remote_for(|k| k.capabilities().sftp)
    }

    #[cfg(test)]
    pub(crate) fn set_test_sftp_connection(&self, connection: &PtyConnectionOptions) {
        self.set_remote_connection(connection);
    }

    /// Whether the current generation uses SSH.
    pub fn is_ssh(&self) -> bool {
        self.remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(kind)
            == Some(ConnectionType::Ssh)
    }

    /// The plain network connection retained for manual reconnect.
    pub(crate) fn network_connection(&self) -> Option<PtyConnectionOptions> {
        self.remote_for(ConnectionType::is_plain_tcp)
    }

    /// Features of the current generation, including a disconnected tab.
    pub(crate) fn capabilities(&self) -> ConnectionCapabilities {
        self.remote
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(kind)
            .unwrap_or_else(|| {
                if self.is_serial() {
                    ConnectionType::Serial
                } else {
                    ConnectionType::Terminal
                }
            })
            .capabilities()
    }
}
